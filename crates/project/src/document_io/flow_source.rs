//! Screen-independent, versioned Flow definitions. Each file owns one Flow.
//! The document encoder never owns these files or their hashes.

use super::session::DESIGN_DIR;
use super::source_v4::project;
use super::text_codec::{field, fields, invalid, text, unknown_key};
use super::text_source::TextSourceError as Error;
use crate::yaml::{load_restricted, write_canonical_checked, YamlValue as Y};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;
use stellar_core_types::ids::StableId;
use stellar_storage::hash::ContentHash;

mod design;
pub use design::BrokenReference;
/// Compare a saved Scenario with the route it selects.
pub mod trace;

/// Relative to the tracked design directory.
pub const PREFIX: &str = "flows/";

/// A Flow can be moved within the Flow library without changing its identity.
pub fn is_flow_path(relative: &str) -> bool {
    relative.strip_prefix(PREFIX).is_some_and(|path| {
        path.rsplit('/')
            .next()
            .and_then(|name| name.strip_suffix(".stellar.yaml"))
            .is_some_and(|stem| !stem.is_empty())
            && crate::path_resolver::split_project_path(path).is_ok()
    })
}

/// Use the same cross-platform component rules as a project folder. Remember the
/// spelling of parent folders too, so Foo/a and foo/b do not diverge across disks.
fn validate_path<'a>(
    name: &'a str,
    seen: &mut BTreeMap<(&'a str, String), &'a str>,
) -> Result<(), Error> {
    let mut offset = 0;
    for segment in name.split('/') {
        crate::folder_name::validate_folder_name(segment).map_err(invalid)?;
        let key = crate::folder_name::collision_key(segment);
        if matches!(key.as_str(), ".git" | ".stellar") {
            return Err(invalid("Reserved directory in Flow source path"));
        }
        if let Some(old) = seen.insert((&name[..offset], key), segment) {
            if old != segment {
                return Err(invalid(format!(
                    "Ambiguous Flow path elements {old} and {segment}"
                )));
            }
        }
        offset += segment.len() + 1;
    }
    Ok(())
}

/// A validated Flow with the original source value for lossless tool queries.
#[derive(Debug, Clone)]
pub struct Flow {
    id: StableId,
    name: String,
    source: Y,
    outcomes: BTreeMap<String, String>,
    calls: Vec<Call>,
    design_ids: Vec<StableId>,
}

#[derive(Debug, Clone)]
struct Call {
    id: StableId,
    target: StableId,
    handled: Vec<String>,
}

/// A definition at its current project-relative path.
#[derive(Debug)]
pub struct Source {
    /// Path relative to the design directory.
    pub path: String,
    /// Hash of the bytes on disk, including noncanonical formatting.
    pub hash: ContentHash,
    /// Checked source definition.
    pub flow: Flow,
}

/// A link to another Flow that needs the designer's attention.
#[derive(Debug, PartialEq, Eq)]
pub struct Issue {
    /// Zero-based position in the saved calls sequence, for locating the field.
    pub index: usize,
    /// Caller-owned invocation site.
    pub call: StableId,
    /// Intended Flow definition.
    pub target: StableId,
    /// An unknown outcome, or None for an absent target.
    pub outcome: Option<String>,
}

/// Definitions indexed by stable identity, independent of filenames.
pub type Library = BTreeMap<StableId, Source>;

fn nonempty(value: &Y, key: &str) -> Result<String, Error> {
    let s = text(field(value, key)?)?;
    if s.trim().is_empty() {
        return Err(invalid(format!("{key} cannot be empty")));
    }
    Ok(s.to_owned())
}

fn identity(value: &Y, key: &str) -> Result<StableId, Error> {
    let id: StableId = nonempty(value, key)?
        .parse()
        .map_err(|_| invalid(format!("Invalid {key}")))?;
    if id == StableId::NIL {
        return Err(invalid(format!("{key} cannot be nil")));
    }
    Ok(id)
}

fn mapping<'a>(v: &'a Y, key: &str) -> Result<&'a [(Y, Y)], Error> {
    field(v, key)?
        .as_mapping()
        .ok_or_else(|| invalid(format!("{key} must be a mapping")))
}

fn read_call(v: &Y) -> Result<Call, Error> {
    fields(v, &["id", "at", "target", "input", "on"])?;
    let id = identity(v, "id")?;
    let target = identity(v, "target")?;
    nonempty(v, "at")?;
    for (key, value) in mapping(v, "input")? {
        if text(key)?.trim().is_empty() {
            return Err(invalid("Empty input name"));
        }
        text(value)?;
    }
    let mut handled = Vec::new();
    for (key, path) in mapping(v, "on")? {
        let outcome = text(key)?;
        if outcome.trim().is_empty() {
            return Err(invalid("Empty outcome name"));
        }
        nonempty(path, "to")?;
        for (field_name, value) in path
            .as_mapping()
            .ok_or_else(|| invalid("Expected a return path"))?
        {
            match text(field_name)? {
                "to" => {}
                "retain" => {
                    let mut seen = BTreeSet::new();
                    for name in value
                        .as_sequence()
                        .ok_or_else(|| invalid("retain must be a sequence"))?
                    {
                        let name = text(name)?;
                        if name.trim().is_empty() || !seen.insert(name) {
                            return Err(invalid("Invalid retained input name"));
                        }
                    }
                }
                // An absent notice means no message. An empty one is undecided.
                "notice" => {
                    text(value)?;
                }
                "retry" if matches!(text(value)?, "same-call" | "none") => {}
                "retry" => return Err(invalid("Expected retry to be same-call or none")),
                other => return Err(unknown_key(other)),
            }
        }
        handled.push(outcome.to_owned());
    }
    Ok(Call {
        id,
        target,
        handled,
    })
}

fn child<'a>(value: &'a mut Y, key: &str) -> Option<&'a mut Y> {
    let Y::Mapping(pairs) = value else {
        return None;
    };
    pairs
        .iter_mut()
        .find(|(name, _)| name.as_scalar() == Some(key))
        .map(|(_, value)| value)
}

impl Flow {
    /// Parse the restricted YAML before exposing or saving any field.
    pub fn decode(input: &str) -> Result<Self, Error> {
        Self::parse(input, false)
    }

    fn parse(input: &str, saved: bool) -> Result<Self, Error> {
        let source = load_restricted(input).map_err(invalid)?;
        // Inspect the version envelope before requiring the body fields used by
        // this reader. A future version may have renamed or removed those fields.
        if text(field(&source, "format")?)? != "stellar-flow" {
            return Err(Error::Unsupported(
                "Expected a stellar-flow definition".into(),
            ));
        }
        let version = text(field(&source, "schema_version")?)?;
        if version != "1" {
            return Err(Error::Unsupported(format!(
                "Unsupported Flow schema version {:.64} (supported version: 1)",
                version.escape_debug()
            )));
        }
        let mut keys = vec![
            "format",
            "schema_version",
            "id",
            "name",
            "feature",
            "entry",
            "outcomes",
            "calls",
        ];
        if source.get("screens").is_some() {
            keys.push("screens");
            for (location, value) in mapping(&source, "screens")? {
                if text(location)?.trim().is_empty() {
                    return Err(invalid("Screen references need a named Flow location"));
                }
                let view: StableId = text(value)?
                    .parse()
                    .map_err(|_| invalid("Invalid screen ID"))?;
                if view == StableId::NIL {
                    return Err(invalid("Screen ID cannot be nil"));
                }
            }
        }
        for key in ["actions", "routes", "scenarios", "inputs", "handoffs"] {
            if source.get(key).is_some() {
                keys.push(key);
            }
        }
        fields(&source, &keys)?;
        let id = identity(&source, "id")?;
        let name = nonempty(&source, "name")?;
        nonempty(&source, "feature")?;
        nonempty(&source, "entry")?;
        let mut outcomes = BTreeMap::new();
        for (key, value) in mapping(&source, "outcomes")? {
            let code = text(key)?;
            let kind = if value.as_mapping().is_some() {
                fields(value, &["kind", "type"])?;
                nonempty(value, "type")?;
                text(field(value, "kind")?)?
            } else {
                text(value)?
            };
            if code.trim().is_empty()
                || code == "cancelled"
                || (code == "crash" && (!saved || value.as_scalar().is_none()))
                || !matches!(kind, "completion" | "failure")
            {
                return Err(invalid(format!("Invalid direct outcome {code:?}")));
            }
            // Older readers accepted crash as a direct result. Keep the
            // source inspectable for repair, but never resolve it as one.
            if code != "crash" {
                outcomes.insert(code.to_owned(), kind.to_owned());
            }
        }
        let mut calls = Vec::new();
        let mut ids = BTreeSet::from([id]);
        for (i, value) in field(&source, "calls")?
            .as_sequence()
            .ok_or_else(|| invalid("calls must be a sequence"))?
            .iter()
            .enumerate()
        {
            let call = read_call(value).map_err(|e| e.context(format!("calls[{i}]")))?;
            if !ids.insert(call.id) {
                return Err(invalid(format!("Duplicate call ID {}", call.id)));
            }
            calls.push(call);
        }
        let design_ids = design::validate(&source, &mut ids)?;
        Ok(Self {
            design_ids,
            id,
            name,
            source,
            outcomes,
            calls,
        })
    }

    /// Replace the message that one result of one call shows, and return the previous
    /// text. A handler without a notice shows no message, so it is left alone.
    pub fn replace_notice(
        &mut self,
        call: StableId,
        outcome: &str,
        notice: &str,
    ) -> Result<String, Error> {
        let index = self
            .calls
            .iter()
            .position(|site| site.id == call)
            .ok_or_else(|| invalid(format!("Call {call} is not in this Flow")))?;
        let saved = match child(&mut self.source, "calls") {
            Some(Y::Sequence(calls)) => child(&mut calls[index], "on")
                .and_then(|on| child(on, outcome))
                .and_then(|handler| child(handler, "notice")),
            _ => None,
        };
        match saved {
            Some(Y::Scalar(text)) => Ok(std::mem::replace(text, notice.to_owned())),
            _ => Err(invalid(format!(
                "Call {call} has no notice for {outcome:?}. Add one with put first"
            ))),
        }
    }

    /// Rename the shared Action without changing any route or handler.
    pub fn replace_action_name(&mut self, action: StableId, name: &str) -> Result<String, Error> {
        if name.trim().is_empty() {
            return Err(invalid("Action name cannot be empty"));
        }
        if let Some(Y::Sequence(actions)) = child(&mut self.source, "actions") {
            for item in actions {
                if identity(item, "id")? == action {
                    if let Some(Y::Scalar(saved)) = child(item, "name") {
                        return Ok(std::mem::replace(saved, name.to_owned()));
                    }
                }
            }
        }
        Err(invalid(format!("Missing Action {action}")))
    }

    /// Stable design identity.
    pub fn id(&self) -> StableId {
        self.id
    }

    /// User-facing name, which can be shared by several definitions.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The restricted YAML tree, including undecided fields and handler order.
    pub fn source(&self) -> &Y {
        &self.source
    }

    /// Canonical UTF-8 source, checked against the restricted reader.
    pub fn encode(&self) -> Result<String, Error> {
        if field(&self.source, "outcomes")?.get("crash").is_some() {
            return Err(invalid(
                "Remove crash from outcomes. Handle it at the call site instead",
            ));
        }
        write_canonical_checked(&self.source).map_err(invalid)
    }

    /// Resolve direct references by ID in deterministic order. Include each target
    /// once even if the same definition is called repeatedly or recursively.
    pub fn targets<'a>(&self, library: &'a Library) -> Vec<&'a Source> {
        let ids: BTreeSet<_> = self.calls.iter().map(|call| call.target).collect();
        ids.into_iter().filter_map(|id| library.get(&id)).collect()
    }

    /// Every Flow that this one starts, by a call or by a handoff.
    pub fn references(&self) -> impl Iterator<Item = StableId> + '_ {
        let calls = self.calls.iter().map(|call| call.target);
        calls.chain(design::handoffs(&self.source))
    }

    /// Check links separately so a missing Flow does not erase an unfinished design.
    pub fn issues(&self, library: &Library) -> Vec<Issue> {
        let mut issues = Vec::new();
        for (index, call) in self.calls.iter().enumerate() {
            let issue = |outcome| Issue {
                index,
                call: call.id,
                target: call.target,
                outcome,
            };
            if let Some(other) = library.get(&call.target) {
                for code in &call.handled {
                    if !other.flow.accepts_outcome(library, code) {
                        issues.push(issue(Some(code.clone())));
                    }
                }
            } else {
                issues.push(issue(None));
            }
        }
        issues
    }
}

/// Definitions and call sites have distinct IDs. A shared failure code
/// has one value type wherever a Flow gives it an explicit type.
pub fn check_ids(library: &Library) -> Result<(), Error> {
    let mut ids = BTreeMap::new();
    let mut failure_types = BTreeMap::new();
    for entry in library.values() {
        let flow = &entry.flow;
        for (code, result) in mapping(&flow.source, "outcomes")? {
            if result.get("kind").and_then(Y::as_scalar) == Some("failure") {
                let code = text(code)?;
                let ty = text(field(result, "type")?)?;
                if let Some((previous, path)) = failure_types.insert(code, (ty, &entry.path)) {
                    if previous != ty {
                        return Err(invalid(format!(
                            "Failure {code} has a different type in {path}"
                        ))
                        .at(&entry.path, None, None));
                    }
                }
            }
        }
        for id in std::iter::once(flow.id)
            .chain(flow.calls.iter().map(|call| call.id))
            .chain(flow.design_ids.iter().copied())
        {
            if let Some(previous) = ids.insert(id, &entry.path) {
                return Err(invalid(format!("ID {id} already used in {previous}")).at(
                    &entry.path,
                    None,
                    None,
                ));
            }
        }
    }
    Ok(())
}

/// Read just the Flow sources. Neither a screen document nor a cache is required.
pub fn read(root: &Path) -> Result<Library, Error> {
    let design = root.join(DESIGN_DIR);
    let dir = design.join("flows");
    for path in [&design, &dir] {
        match std::fs::symlink_metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Library::new()),
            Err(e) => return Err(e.into()),
            Ok(meta) if !meta.is_dir() => {
                return Err(invalid("Expected a real directory for Flow sources"))
            }
            Ok(_) => {}
        }
    }
    let mut entries = Library::new();
    let inputs = project::read_dir(&dir)?;
    let mut seen = BTreeMap::new();
    for (name, input) in &inputs {
        let path = format!("{PREFIX}{name}");
        if !is_flow_path(&path) {
            return Err(invalid("Unexpected Flow path").at(path, None, None));
        }
        validate_path(name, &mut seen).map_err(|e| e.at(&path, None, None))?;
        let flow = Flow::parse(input, true).map_err(|e| e.at(&path, None, None))?;
        let hash = ContentHash::compute(input.as_bytes());
        let id = flow.id();
        if let Some(old) = entries.insert(
            id,
            Source {
                path: path.clone(),
                hash,
                flow,
            },
        ) {
            return Err(
                invalid(format!("Duplicate Flow ID {id} in {}", old.path)).at(path, None, None)
            );
        }
    }
    check_ids(&entries)?;
    Ok(entries)
}
