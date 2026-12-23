//! Optional design records in the Flow envelope. Reference resolution is a
//! separate operation so a missing target remains inspectable after a move.
use super::{
    field, fields, identity, invalid, mapping, nonempty, text, Error, Flow, Library, StableId, Y,
};
use std::collections::BTreeSet;

/// A saved design record that points at nothing in the current library.
#[derive(Debug, PartialEq, Eq)]
pub struct BrokenReference {
    /// JSON pointer to the field in the Flow that holds the reference.
    pub pointer: String,
    /// `missing-action`, `missing-call`, `missing-route` or `missing-target`.
    pub code: &'static str,
    /// Referenced text, normally a StableId.
    pub reference: String,
}

fn items<'a>(source: &'a Y, key: &str) -> &'a [Y] {
    source.get(key).and_then(Y::as_sequence).unwrap_or_default()
}

/// Successors named by any saved route.
pub(super) fn handoffs(source: &Y) -> impl Iterator<Item = StableId> + '_ {
    items(source, "routes")
        .iter()
        .flat_map(|route| items(route, "steps"))
        .filter_map(|step| identity(step, "handoff").ok())
}

impl Flow {
    /// Report references that a rename or deletion left behind. Saving stays
    /// possible, because an unfinished design is valid. A Scenario's expected
    /// Actions are not checked: they record the original intent.
    pub fn broken_references(&self, library: &Library) -> Vec<BrokenReference> {
        let ids = |source: &Y, key: &str| -> BTreeSet<StableId> {
            items(source, key)
                .iter()
                .filter_map(|item| identity(item, "id").ok())
                .collect()
        };
        let source = &self.source;
        let (actions, routes, calls) = (
            ids(source, "actions"),
            ids(source, "routes"),
            ids(source, "calls"),
        );
        let mut broken = Vec::new();
        let mut check = |value: &Y, key: &str, pointer: String, code, known: &BTreeSet<_>| {
            let Some(reference) = value.get(key).and_then(Y::as_scalar) else {
                return;
            };
            if !reference.parse().is_ok_and(|id| known.contains(&id)) {
                broken.push(BrokenReference {
                    pointer: format!("{pointer}/{key}"),
                    code,
                    reference: reference.to_owned(),
                });
            }
        };
        // Without Actions, locations are free names such as `joinForm`.
        if !actions.is_empty() {
            check(source, "entry", String::new(), "missing-action", &actions);
            for (i, call) in items(source, "calls").iter().enumerate() {
                check(
                    call,
                    "at",
                    format!("/calls/{i}"),
                    "missing-action",
                    &actions,
                );
                for (code, handler) in call.get("on").and_then(Y::as_mapping).unwrap_or_default() {
                    let code = code.as_scalar().unwrap_or_default();
                    let code = code.replace('~', "~0").replace('/', "~1");
                    let pointer = format!("/calls/{i}/on/{code}");
                    check(handler, "to", pointer, "missing-action", &actions);
                }
            }
        }
        let flows: BTreeSet<_> = library.keys().copied().collect();
        for (i, route) in items(source, "routes").iter().enumerate() {
            for (j, step) in items(route, "steps").iter().enumerate() {
                let at = || format!("/routes/{i}/steps/{j}");
                check(step, "action", at(), "missing-action", &actions);
                check(step, "call", at(), "missing-call", &calls);
                check(step, "handoff", at(), "missing-target", &flows);
                let target = match identity(step, "call") {
                    Ok(id) => self.calls.iter().find(|c| c.id == id).map(|c| c.target),
                    Err(_) => identity(step, "handoff").ok(),
                };
                if let Some(target) = target.and_then(|id| library.get(&id)) {
                    let routes = ids(&target.flow.source, "routes");
                    check(step, "route", at(), "missing-route", &routes);
                }
            }
        }
        for (i, scenario) in items(source, "scenarios").iter().enumerate() {
            check(
                scenario,
                "route",
                format!("/scenarios/{i}"),
                "missing-route",
                &routes,
            );
        }
        broken
    }
}

fn sequence<'a>(value: &'a Y, key: &str) -> Result<&'a [Y], Error> {
    field(value, key)?
        .as_sequence()
        .ok_or_else(|| invalid(format!("{key} must be a sequence")))
}

fn step(value: &Y, expectation: bool) -> Result<(), Error> {
    if !expectation && value.get("handoff").is_some() {
        identity(value, "handoff")?;
        return route_choice(value, vec!["handoff"]);
    }
    if !expectation && value.get("call").is_some() {
        identity(value, "call")?;
        nonempty(value, "outcome")?;
        return route_choice(value, vec!["call", "outcome"]);
    }
    let mut keys = vec!["action"];
    identity(value, "action")?;
    if let Some(notice) = value.get("notice") {
        text(notice)?;
        keys.push("notice");
    }
    if value.get("retain").is_some() {
        keys.push("retain");
        let mut names = BTreeSet::new();
        for name in sequence(value, "retain")? {
            let name = text(name)?;
            if name.trim().is_empty() || !names.insert(name) {
                return Err(invalid("Retained inputs need distinct, nonempty names"));
            }
        }
    }
    fields(value, &keys)
}

fn route_choice(value: &Y, mut keys: Vec<&str>) -> Result<(), Error> {
    if value.get("route").is_some() {
        identity(value, "route")?;
        keys.push("route");
    }
    fields(value, &keys)
}

pub(super) fn validate(source: &Y, ids: &mut BTreeSet<StableId>) -> Result<Vec<StableId>, Error> {
    let mut owned = Vec::new();
    if source.get("inputs").is_some() {
        for (name, description) in mapping(source, "inputs")? {
            if text(name)?.trim().is_empty() {
                return Err(invalid("Input names cannot be empty"));
            }
            text(description)?;
        }
    }
    for section in ["actions", "routes", "scenarios"] {
        if source.get(section).is_none() {
            continue;
        }
        for item in sequence(source, section)? {
            let id = identity(item, "id")?;
            if !ids.insert(id) {
                return Err(invalid(format!("Duplicate design ID {id}")));
            }
            owned.push(id);
            match section {
                "actions" => {
                    fields(item, &["id", "name", "kind"])?;
                    nonempty(item, "name")?;
                    if !matches!(nonempty(item, "kind")?.as_str(), "view" | "system") {
                        return Err(invalid("Expected a view or system Action"));
                    }
                }
                "routes" => {
                    fields(item, &["id", "steps"])?;
                    for item in sequence(item, "steps")? {
                        step(item, false)?;
                    }
                }
                _ => {
                    fields(item, &["id", "name", "route", "expected"])?;
                    nonempty(item, "name")?;
                    identity(item, "route")?;
                    for item in sequence(item, "expected")? {
                        step(item, true)?;
                    }
                }
            }
        }
    }
    Ok(owned)
}
