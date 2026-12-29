//! Review saved Flow fields by stable identity. A return belongs to its
//! caller and call site, even when several results lead to the same screen.

use crate::core_types::ids::StableId;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use stellar_project::document_io::flow_source::{self, Library};
use stellar_project::yaml::YamlValue as Y;

/// Keep user-provided keys separate from field names. Neither dots nor slashes
/// in a location, outcome or input name can change the meaning of the path.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Field {
    /// Owner of the field, regardless of the current filename.
    pub caller: StableId,
    /// Invocation site within the caller, when applicable.
    pub call: Option<StableId>,
    /// The exact declared outcome or handled return.
    pub outcome: Option<String>,
    /// Schema field, independent of its localized display label.
    pub property: &'static str,
    /// Input name, screen location or stable design record ID.
    pub key: Option<String>,
}

/// Only project-owned saved values appear here. No transient preview state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Change {
    /// Current display name, or the last known one for a deletion.
    pub caller_name: std::sync::Arc<str>,
    /// Stable address of the affected property.
    pub field: Field,
    /// Missing is distinct from a present empty string or list.
    pub before: Option<Y>,
    /// Missing means the property was removed.
    pub after: Option<Y>,
}

impl Change {
    /// Review operation, never a stage request.
    pub fn kind(&self) -> &'static str {
        match (&self.before, &self.after) {
            (None, _) => "add",
            (_, None) => "remove",
            _ => "change",
        }
    }
}

type Fields = BTreeMap<Field, Y>;

fn pairs(value: Option<&Y>) -> impl Iterator<Item = (&str, &Y)> {
    value
        .and_then(Y::as_mapping)
        .unwrap_or_default()
        .iter()
        .filter_map(|(key, value)| key.as_scalar().map(|name| (name, value)))
}

/// The order of mapping fields has no meaning. The order of a sequence does.
fn sorted(value: &Y) -> Y {
    match value {
        Y::Scalar(_) => value.clone(),
        Y::Sequence(items) => Y::Sequence(items.iter().map(sorted).collect()),
        Y::Mapping(pairs) => {
            let mut pairs: Vec<_> = pairs.iter().map(|(k, v)| (k.clone(), sorted(v))).collect();
            pairs.sort_by(|a, b| a.0.as_scalar().cmp(&b.0.as_scalar()));
            Y::Mapping(pairs)
        }
    }
}

fn project(library: &Library, other: &Library) -> Result<Fields, String> {
    let mut fields = BTreeMap::new();
    for (&caller, entry) in library {
        if other
            .get(&caller)
            .is_some_and(|previous| previous.hash == entry.hash)
        {
            continue;
        }
        let root = entry.flow.source();
        let mut add = |call, outcome: Option<&str>, property, key: Option<&str>, value: Y| {
            fields.insert(
                Field {
                    caller,
                    call,
                    outcome: outcome.map(str::to_owned),
                    property,
                    key: key.map(str::to_owned),
                },
                sorted(&value),
            );
        };
        for property in ["name", "feature", "entry"] {
            add(
                None,
                None,
                property,
                None,
                root.get(property).ok_or("Incomplete Flow")?.clone(),
            );
        }
        for (key, value) in pairs(root.get("screens")) {
            let id = stable_id(value)?;
            add(None, None, "screens", Some(key), Y::scalar(id.to_string()));
        }
        if let Some(targets) = root.get("handoffs") {
            add(None, None, "handoffs", None, targets.clone());
        }
        for (key, value) in pairs(root.get("inputs")) {
            add(None, None, "inputs", Some(key), value.clone());
        }
        for section in ["actions", "routes", "scenarios"] {
            let mut order = Vec::new();
            for record in root
                .get(section)
                .and_then(Y::as_sequence)
                .unwrap_or_default()
            {
                let id = stable_id(record.get("id").ok_or("Missing design identity")?)?.to_string();
                let properties: &[(&str, &str)] = match section {
                    "actions" => {
                        order.push(Y::scalar(&id));
                        for (key, property) in [
                            ("interaction", "action.interaction"),
                            ("changes", "action.changes"),
                        ] {
                            if let Some(value) = record.get(key) {
                                add(None, None, property, Some(&id), value.clone());
                            }
                        }
                        &[("name", "action.name"), ("kind", "action.kind")]
                    }
                    "routes" => &[("steps", "route.steps")],
                    _ => {
                        if let Some(task) = record.get("task") {
                            add(None, None, "scenario.task", Some(&id), task.clone());
                        }
                        &[
                            ("name", "scenario.name"),
                            ("route", "scenario.route"),
                            ("expected", "scenario.expected"),
                        ]
                    }
                };
                for &(key, property) in properties {
                    let source = record.get(key).ok_or("Incomplete design record")?;
                    add(None, None, property, Some(&id), source.clone());
                }
            }
            if !order.is_empty() {
                add(None, None, "actions", None, Y::Sequence(order));
            }
        }
        for (outcome, value) in pairs(root.get("outcomes")) {
            add(None, Some(outcome), "outcomes", None, value.clone());
        }
        let calls = root
            .get("calls")
            .and_then(Y::as_sequence)
            .ok_or("Missing calls")?;
        let mut order = Vec::new();
        for call in calls {
            let id = stable_id(call.get("id").ok_or("Missing call identity")?)?;
            order.push(Y::scalar(id.to_string()));
            let target = stable_id(call.get("target").ok_or("Missing Flow target")?)?;
            add(
                Some(id),
                None,
                "target",
                None,
                Y::scalar(target.to_string()),
            );
            add(
                Some(id),
                None,
                "at",
                None,
                call.get("at").ok_or("Missing call location")?.clone(),
            );
            for (key, value) in pairs(call.get("input")) {
                add(Some(id), None, "input", Some(key), value.clone());
            }
            for (outcome, result) in pairs(call.get("on")) {
                for property in ["to", "retain", "notice", "retry"] {
                    if let Some(value) = result.get(property) {
                        add(Some(id), Some(outcome), property, None, value.clone());
                    }
                }
            }
        }
        // Keep identity independent of order. Inserting a call must not move
        // all the fields of the calls below it to a different owner.
        if !order.is_empty() {
            add(None, None, "calls", None, Y::Sequence(order));
        }
    }
    Ok(fields)
}

fn stable_id(value: &Y) -> Result<StableId, String> {
    value
        .as_scalar()
        .ok_or("Missing identity")?
        .parse()
        .map_err(|_| "Invalid identity".into())
}

/// Compare complete, validated libraries. Mapping order and file placement
/// have no effect. Never represent a read error as a deletion.
pub fn compare(base: &Library, target: &Library) -> Result<Vec<Change>, String> {
    let left = project(base, target)?;
    let right = project(target, base)?;
    let mut names = BTreeMap::<StableId, std::sync::Arc<str>>::new();
    let keys: BTreeSet<_> = left.keys().chain(right.keys()).collect();
    Ok(keys
        .into_iter()
        .filter_map(|field| {
            let before = left.get(field);
            let after = right.get(field);
            (before != after).then(|| Change {
                caller_name: names
                    .entry(field.caller)
                    .or_insert_with(|| {
                        let source = target
                            .get(&field.caller)
                            .unwrap_or_else(|| &base[&field.caller]);
                        std::sync::Arc::from(source.flow.name())
                    })
                    .clone(),
                field: field.clone(),
                before: before.cloned(),
                after: after.cloned(),
            })
        })
        .collect())
}

/// Read the saved Flows of a project folder. A save that has not finished is an
/// error, so half of it never looks like a change.
pub fn saved(root: &Path) -> Result<Library, String> {
    let settled = || {
        if stellar_storage::journal::has_pending(root) {
            Err("a project save is in progress".to_string())
        } else {
            Ok(())
        }
    };
    settled()?;
    let library = flow_source::read(root).map_err(|error| error.to_string())?;
    settled()?;
    Ok(library)
}

/// Flow changes between HEAD, the index and the working tree. A source that
/// cannot be read removes only the comparisons that need it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Review {
    /// HEAD to index.
    pub staged: Vec<Change>,
    /// Index to working tree.
    pub unstaged: Vec<Change>,
    /// Which side could not be read and why.
    pub errors: Vec<String>,
}

type Read = Result<Library, String>;

impl Review {
    /// `index` is absent when it holds the same files as HEAD.
    pub(crate) fn new(head: &Read, index: Option<&Read>, working: &Read) -> Self {
        let mut review = Self::default();
        for (name, side) in [
            ("HEAD", Some(head)),
            ("Index", index),
            ("WorkingTree", Some(working)),
        ] {
            if let Some(Err(error)) = side {
                review.errors.push(format!("{name}: {error}"));
            }
        }
        let mut changes = |base: &Read, target: &Read| match (base, target) {
            (Ok(base), Ok(target)) => compare(base, target).unwrap_or_else(|error| {
                review.errors.push(error);
                Vec::new()
            }),
            _ => Vec::new(),
        };
        let staged = index.map_or_else(Vec::new, |index| changes(head, index));
        let unstaged = changes(index.unwrap_or(head), working);
        review.staged = staged;
        review.unstaged = unstaged;
        review
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stellar_project::document_io::flow_source::{Flow, Source};
    use stellar_storage::hash::ContentHash;

    fn library(path: &str, notice: &str) -> Read {
        let text = format!(
            "format: stellar-flow
schema_version: \"1\"
id: 0195c530-3acd-7bc1-8414-c213f61cb952
name: Sign up
feature: account
entry: form
outcomes: {{}}
calls:
  - id: 0195c530-3acd-7bc1-8414-c213f61cb953
    target: 0195c530-3acd-7bc1-8414-c213f61cb954
    at: form
    input: {{}}
    on:
      cancelled: {{to: form, retain: [], notice: {notice}}}
      expired: {{to: form, retain: [], notice: Expired}}
"
        );
        let flow = Flow::decode(&text).unwrap();
        let hash = ContentHash::compute(format!("{path}{text}").as_bytes());
        let path = path.to_string();
        Ok(BTreeMap::from([(flow.id(), Source { path, hash, flow })]))
    }

    #[test]
    fn an_unreadable_head_keeps_the_unstaged_change_and_a_move_is_not_a_change() {
        let index = library("flows/a.stellar.yaml", "Old");
        let working = library("flows/moved.stellar.yaml", "New");
        let review = Review::new(&Err("broken".into()), Some(&index), &working);
        assert_eq!(review.errors, ["HEAD: broken"]);
        assert!(review.staged.is_empty());
        let [change] = review.unstaged.as_slice() else {
            panic!("{:?}", review.unstaged);
        };
        assert_eq!(change.field.outcome.as_deref(), Some("cancelled"));
        assert_eq!(change.field.property, "notice");
    }
}
