//! Optional design records in the Flow envelope. Reference resolution is a
//! separate operation so a missing target remains inspectable after a move.
use super::{
    field, fields, identity, invalid, mapping, nonempty, text, Error, Flow, Library, StableId, Y,
};
use std::collections::BTreeSet;

/// A reference or outcome declaration that needs repair.
#[derive(Debug, PartialEq, Eq)]
pub struct BrokenReference {
    /// JSON pointer to the field in the Flow that holds the reference.
    pub pointer: String,
    /// The missing reference kind or `invalid-direct-outcome`.
    pub code: &'static str,
    /// Referenced text, normally a StableId.
    pub reference: String,
}

fn items<'a>(source: &'a Y, key: &str) -> &'a [Y] {
    source.get(key).and_then(Y::as_sequence).unwrap_or_default()
}

/// A contract can name successors before any route uses them. Without
/// a declaration, older sources describe successors in the routes alone.
pub(super) fn handoffs(source: &Y) -> impl Iterator<Item = StableId> + '_ {
    items(source, "handoffs")
        .iter()
        .filter_map(|target| target.as_scalar()?.parse().ok())
        .chain(
            items(source, "routes")
                .iter()
                .flat_map(|route| items(route, "steps"))
                .filter_map(|step| identity(step, "handoff").ok()),
        )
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
        for (i, target) in items(source, "handoffs").iter().enumerate() {
            let Some(id) = target.as_scalar() else {
                continue;
            };
            if !id.parse().is_ok_and(|id| flows.contains(&id)) {
                broken.push(BrokenReference {
                    pointer: format!("/handoffs/{i}"),
                    code: "missing-target",
                    reference: id.to_owned(),
                });
            }
        }
        if source
            .get("outcomes")
            .and_then(|map| map.get("crash"))
            .is_some()
        {
            broken.push(BrokenReference {
                pointer: "/outcomes/crash".into(),
                code: "invalid-direct-outcome",
                reference: "crash".into(),
            });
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
    if !expectation && value.get("complete").is_some() {
        nonempty(value, "complete")?;
        let mut keys = vec!["complete"];
        if let Some(payload) = value.get("value") {
            text(payload)?;
            keys.push("value");
        }
        return fields(value, &keys);
    }
    if !expectation && value.get("handoff").is_some() {
        identity(value, "handoff")?;
        return route_choice(value, "handoff");
    }
    if !expectation && value.get("call").is_some() {
        identity(value, "call")?;
        return route_choice(value, "call");
    }
    let mut keys = vec!["action"];
    identity(value, "action")?;
    if let Some(notice) = value.get("notice") {
        text(notice)?;
        keys.push("notice");
    }
    if expectation {
        if let Some(retry) = value.get("retry") {
            if !matches!(text(retry)?, "same-call" | "none") {
                return Err(invalid("Expected retry to be same-call or none"));
            }
            keys.push("retry");
        }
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

fn route_choice(value: &Y, kind: &str) -> Result<(), Error> {
    let mut keys = vec![kind];
    if kind == "call" || value.get("outcome").is_some() {
        nonempty(value, "outcome")?;
        keys.push("outcome");
        if let Some(payload) = value.get("value") {
            text(payload)?;
            keys.push("value");
        }
    }
    if kind == "handoff" && value.get("forward").is_some() {
        nonempty(value, "forward")?;
        keys.push("forward");
    }
    if value.get("route").is_some() {
        identity(value, "route")?;
        keys.push("route");
    }
    fields(value, &keys)
}

fn action(item: &Y) -> Result<(), Error> {
    let mut keys = vec!["id", "name", "kind"];
    nonempty(item, "name")?;
    let interactions: &[&str] = match text(field(item, "kind")?)? {
        "view" => &["screen", "sheet", "dialog"],
        "system" => &["network", "local", "external"],
        _ => return Err(invalid("Expected a view or system Action")),
    };
    if let Some(interaction) = item.get("interaction") {
        if !interactions.contains(&text(interaction)?) {
            return Err(invalid("Interaction does not match the Action kind"));
        }
        keys.push("interaction");
    }
    if item.get("changes").is_some() {
        for (name, state) in mapping(item, "changes")? {
            if text(name)?.trim().is_empty() {
                return Err(invalid("A state change needs a name"));
            }
            text(state)?;
        }
        keys.push("changes");
    }
    fields(item, &keys)
}

pub(super) fn validate(source: &Y, ids: &mut BTreeSet<StableId>) -> Result<Vec<StableId>, Error> {
    let mut owned = Vec::new();
    if source.get("inputs").is_some() {
        for (name, description) in mapping(source, "inputs")? {
            if text(name)?.trim().is_empty() {
                return Err(invalid("Input names cannot be empty"));
            }
            if description.as_mapping().is_some() {
                fields(description, &["type", "description"])?;
                nonempty(description, "type")?;
                text(field(description, "description")?)?;
            } else {
                text(description)?;
            }
        }
    }
    let mut allowed = BTreeSet::new();
    if source.get("handoffs").is_some() {
        for target in sequence(source, "handoffs")? {
            let id: StableId = text(target)?
                .parse()
                .map_err(|_| invalid("Invalid handoff ID"))?;
            if id == StableId::NIL || !allowed.insert(id) {
                return Err(invalid("Handoff IDs must be distinct and non-nil"));
            }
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
                "actions" => action(item)?,
                "routes" => {
                    fields(item, &["id", "steps"])?;
                    for item in sequence(item, "steps")? {
                        step(item, false)?;
                        if item.get("handoff").is_some()
                            && source.get("handoffs").is_some()
                            && !allowed.contains(&identity(item, "handoff")?)
                        {
                            return Err(invalid("Route hands off to a Flow outside its contract"));
                        }
                    }
                }
                _ => {
                    let mut keys = vec!["id", "name", "route", "expected"];
                    if item.get("task").is_some() {
                        nonempty(item, "task")?;
                        keys.push("task");
                    }
                    fields(item, &keys)?;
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
