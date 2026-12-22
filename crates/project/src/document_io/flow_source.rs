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

/// Relative to the tracked design directory.
pub const PREFIX: &str = "flows/";

/// Match just the independent source directory. Other unknown paths still fail.
pub fn is_flow_path(relative: &str) -> bool {
    relative.strip_prefix(PREFIX).is_some_and(|name| {
        name.strip_suffix(".stellar.yaml")
            .is_some_and(|stem| !stem.is_empty() && !stem.contains('/') && !stem.contains('\\'))
    })
}

/// A validated Flow with the original source value for lossless tool queries.
#[derive(Debug)]
pub struct Flow {
    id: StableId,
    name: String,
    source: Y,
    outcomes: BTreeSet<String>,
    calls: Vec<Call>,
}

#[derive(Debug)]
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

impl Flow {
    /// Parse the restricted YAML before exposing or saving any field.
    pub fn decode(input: &str) -> Result<Self, Error> {
        let source = load_restricted(input).map_err(invalid)?;
        fields(
            &source,
            &[
                "format",
                "schema_version",
                "id",
                "name",
                "feature",
                "entry",
                "outcomes",
                "calls",
            ],
        )?;
        if text(field(&source, "format")?)? != "stellar-flow"
            || text(field(&source, "schema_version")?)? != "1"
        {
            return Err(Error::Unsupported(
                "Unsupported Flow source format or version".into(),
            ));
        }
        let id = identity(&source, "id")?;
        let name = nonempty(&source, "name")?;
        nonempty(&source, "feature")?;
        nonempty(&source, "entry")?;
        let mut outcomes = BTreeSet::new();
        for (key, value) in mapping(&source, "outcomes")? {
            let code = text(key)?;
            if code.trim().is_empty()
                || code == "cancelled"
                || !matches!(text(value)?, "completion" | "failure")
            {
                return Err(invalid(format!("Invalid direct outcome {code:?}")));
            }
            outcomes.insert(code.to_owned());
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
        Ok(Self {
            id,
            name,
            source,
            outcomes,
            calls,
        })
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
        write_canonical_checked(&self.source).map_err(invalid)
    }

    /// Check links separately so a missing Flow does not erase an unfinished design.
    pub fn issues(&self, library: &Library) -> Vec<Issue> {
        let mut issues = Vec::new();
        for call in &self.calls {
            let issue = |outcome| Issue {
                call: call.id,
                target: call.target,
                outcome,
            };
            if let Some(other) = library.get(&call.target) {
                for code in &call.handled {
                    if code != "cancelled" && !other.flow.outcomes.contains(code) {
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

/// Reject collisions among definitions and call sites, including across files.
pub fn check_ids(library: &Library) -> Result<(), Error> {
    let mut ids = BTreeMap::new();
    for entry in library.values() {
        let flow = &entry.flow;
        for id in std::iter::once(flow.id).chain(flow.calls.iter().map(|call| call.id)) {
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
    for (name, input) in project::read_dir(&dir)? {
        let path = format!("{PREFIX}{name}");
        if !is_flow_path(&path) {
            return Err(invalid("Unexpected Flow path").at(path, None, None));
        }
        let flow = Flow::decode(&input).map_err(|e| e.at(&path, None, None))?;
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
