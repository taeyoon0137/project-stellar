//! Inspect screenless Flow sources, or save them by identity.
use crate::apply::ApplyError;
use crate::core_types::ids::StableId;
use crate::lock::{default_lock_dir, SaveLock};
use crate::text_source::TextSourceOperationError as Error;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use stellar_document::records::DocumentRecords;
pub use stellar_project::document_io::flow_source::{trace, Flow, Library, Source};
use stellar_project::document_io::{flow_source as model, session, source_v4::project};
use stellar_project::yaml::loader::MAX_INPUT_BYTES;
use stellar_project::yaml::{write_canonical_checked, YamlValue as Y};
use stellar_storage::hash::ContentHash;
use stellar_storage::journal::{self, JournalChange, JournalError};

mod batch;
pub use batch::{FlowBatch, FlowEdit, Hashes};

fn project_id(root: &Path) -> Result<StableId, Error> {
    let manifest = crate::snapshot::probe(root).map_err(Error::Open)?.manifest;
    if manifest.schema_version != stellar_project::manifest::CURRENT_SCHEMA_VERSION {
        return Err(Error::Unsupported("Unsupported project version".into()));
    }
    stellar_project::identity::parse_project_id(&manifest.project.id)
        .ok_or_else(|| Error::Invalid("Invalid project ID".into()))
}

fn journal_error(error: JournalError) -> Error {
    match error {
        JournalError::Busy | JournalError::Stale { .. } => Error::Changed,
        JournalError::Io { source, .. } => Error::Io(source.kind()),
        other => Error::Invalid(other.to_string()),
    }
}

/// Inspect saved definitions without creating caches, locks, or a document.
pub fn read(root: &Path) -> Result<Library, Error> {
    let root = root.canonicalize().map_err(|e| Error::Io(e.kind()))?;
    project_id(&root)?;
    if journal::has_pending(&root) {
        return Err(Error::Changed);
    }
    let definitions = model::read(&root)?;
    if journal::has_pending(&root) {
        return Err(Error::Changed);
    }
    Ok(definitions)
}

/// Mapping order carries no meaning, so ignore it when matching saved items.
fn unordered(value: &Y) -> Y {
    match value {
        Y::Mapping(pairs) => {
            let mut pairs: Vec<_> = pairs
                .iter()
                .map(|(key, value)| (key.clone(), unordered(value)))
                .collect();
            pairs.sort_by(|(a, _), (b, _)| a.as_scalar().cmp(&b.as_scalar()));
            Y::Mapping(pairs)
        }
        Y::Sequence(items) => Y::Sequence(items.iter().map(unordered).collect()),
        Y::Scalar(_) => value.clone(),
    }
}

/// Tools may reorder keys. Reuse the saved positions so that a Git diff shows only
/// what changed. Sequence order has meaning and stays as submitted.
fn keep_saved_order(saved: &Y, next: &mut Y) {
    match (saved, next) {
        (Y::Mapping(old), Y::Mapping(new)) => {
            let index: BTreeMap<_, _> = old
                .iter()
                .enumerate()
                .filter_map(|(i, (key, value))| Some((key.as_scalar()?, (i, value))))
                .collect();
            new.sort_by_key(|(key, _)| {
                key.as_scalar()
                    .and_then(|key| index.get(key))
                    .map_or(usize::MAX, |(i, _)| *i)
            });
            for (key, value) in new {
                if let Some((_, old)) = key.as_scalar().and_then(|key| index.get(key)) {
                    keep_saved_order(old, value);
                }
            }
        }
        (Y::Sequence(old), Y::Sequence(new)) => {
            let id = |item: &Y| Some(item.get("id")?.as_scalar()?.to_owned());
            let text = |item: &Y| format!("{:?}", unordered(item));
            let by_id: BTreeMap<_, _> = old.iter().filter_map(|v| Some((id(v)?, v))).collect();
            let by_text: BTreeMap<_, _> = old.iter().map(|v| (text(v), v)).collect();
            for (i, item) in new.iter_mut().enumerate() {
                // Route steps and expected steps have no ID. An unchanged step may
                // have moved. Otherwise the step at the same position was edited.
                let saved = match id(item) {
                    Some(id) => by_id.get(&id).copied(),
                    None => by_text.get(&text(item)).copied().or_else(|| old.get(i)),
                };
                if let Some(saved) = saved {
                    keep_saved_order(saved, item);
                }
            }
        }
        _ => {}
    }
}

/// Screens that this edit links to for the first time from some location. Older
/// broken links do not block an unrelated edit.
fn new_screens(saved: Option<&Y>, next: &Y) -> BTreeSet<StableId> {
    let links = |source: &Y| -> BTreeMap<String, StableId> {
        source
            .get("screens")
            .and_then(Y::as_mapping)
            .unwrap_or_default()
            .iter()
            .filter_map(|(at, view)| {
                Some((at.as_scalar()?.to_owned(), view.as_scalar()?.parse().ok()?))
            })
            .collect()
    };
    let old = saved.map(links).unwrap_or_default();
    links(next)
        .into_iter()
        .filter(|(at, view)| old.get(at) != Some(view))
        .map(|(_, view)| view)
        .collect()
}

/// An open document replaces its saved version here, because both are about to be saved.
fn check_screens(
    root: &Path,
    mut missing: BTreeSet<StableId>,
    open: Option<&DocumentRecords>,
) -> Result<(), Error> {
    for view in open.into_iter().flat_map(DocumentRecords::views) {
        missing.remove(&view.id);
    }
    if missing.is_empty() {
        return Ok(());
    }
    let snapshot = crate::snapshot::open_snapshot(root).map_err(Error::Open)?;
    // An unreadable document would look like a project without screens.
    if let Some(problem) = snapshot.source_diagnostic() {
        return Err(Error::Invalid(problem.to_string()));
    }
    let saved = snapshot
        .documents()
        .iter()
        .filter(|saved| open.is_none_or(|open| open.definition.id != saved.id));
    for page in saved.flat_map(|document| &document.pages) {
        for view in &page.views {
            missing.remove(&view.id);
        }
    }
    match missing.first() {
        None => Ok(()),
        Some(view) => Err(Error::Invalid(format!(
            "Screen {view} is not in the saved project. Save the screen first, or link another one."
        ))),
    }
}

/// Import one local file. With no expected hash only a new identity can be created.
/// An existing Flow keeps its current path even when renamed in the editor, and its
/// exact bytes when nothing but key order differs.
pub fn put(
    root: &Path,
    input: &Path,
    expected: Option<&str>,
) -> Result<(Library, StableId), Error> {
    let expected = expected
        .map(str::parse)
        .transpose()
        .map_err(|_| Error::Invalid("Invalid expected content hash".into()))?;
    let bytes = stellar_storage::source_file::read(input, MAX_INPUT_BYTES as u64)
        .map_err(|e| Error::Io(e.kind()))?;
    let flow = model::Flow::decode(
        std::str::from_utf8(&bytes)
            .map_err(|_| Error::Invalid("Expected UTF-8 Flow source".into()))?,
    )?;
    let id = flow.id();
    let (library, ()) = change_one(root, id, expected, |_| Ok((flow, ())))?;
    Ok((library, id))
}

/// The message that one result of one call shows in its caller. The inverse edit has
/// the same shape.
#[derive(Debug)]
pub struct NoticeEdit {
    /// Flow that owns the call.
    pub caller: StableId,
    /// Full hash of the caller before this edit.
    pub expected: String,
    /// Call site, independent of its position.
    pub call: StableId,
    /// Result whose handler shows the message.
    pub outcome: String,
    /// New message. Empty text leaves the wording undecided.
    pub text: String,
}

/// Change one existing notice, and return the edit that restores the previous text.
pub fn edit_notice(root: &Path, edit: NoticeEdit) -> Result<(Library, NoticeEdit), Error> {
    let expected = edit
        .expected
        .parse()
        .map_err(|_| Error::Invalid("Invalid expected content hash".into()))?;
    let (library, text) = change_one(root, edit.caller, Some(expected), |saved| {
        let mut flow = saved.ok_or(Error::Changed)?.flow.clone();
        let previous = flow.replace_notice(edit.call, &edit.outcome, &edit.text)?;
        Ok((flow, previous))
    })?;
    let inverse = NoticeEdit {
        expected: library[&edit.caller].hash.to_string(),
        text,
        ..edit
    };
    Ok((library, inverse))
}

/// A visit is editable only against the exact route that was inspected.
pub struct VisitEdit {
    /// Scenario owner.
    pub flow: StableId,
    /// Selected Scenario.
    pub scenario: StableId,
    /// Zero-based visible visit.
    pub visit: usize,
    /// Revision from the comparison, including every participating Flow.
    pub revision: String,
    /// Explicit shared or branch property.
    pub scope: String,
    /// Replacement text.
    pub text: String,
}

impl VisitEdit {
    fn resolve(&self, library: &Library) -> Result<(Y, String), Error> {
        let result = trace::compare(library, self.flow, self.scenario, Some(self.visit))?;
        let edit = result.get("edit").ok_or(Error::Changed)?;
        let revision = edit
            .get("revision")
            .and_then(Y::as_scalar)
            .ok_or(Error::Changed)?;
        let scopes = edit
            .get("scopes")
            .and_then(Y::as_sequence)
            .ok_or(Error::Changed)?;
        if !scopes.iter().any(|s| s.as_scalar() == Some(&self.scope)) {
            return Err(Error::Invalid(
                "Select an available edit scope from the visit comparison".into(),
            ));
        }
        let row = result
            .get("actual")
            .and_then(Y::as_sequence)
            .and_then(|rows| rows.first())
            .ok_or(Error::Changed)?;
        Ok((row.clone(), revision.to_owned()))
    }
}

/// Apply one selected property and return a revision-bound inverse for undo or redo.
pub fn edit_visit(root: &Path, edit: VisitEdit) -> Result<(Source, VisitEdit), Error> {
    with_library(root, |root, library| {
        let (row, revision) = edit.resolve(&library)?;
        if revision != edit.revision {
            return Err(Error::Changed);
        }
        let property = |key| row.get(key).and_then(Y::as_scalar).ok_or(Error::Changed);
        let id = |key| {
            property(key)?
                .parse::<StableId>()
                .map_err(|_| Error::Changed)
        };
        let owner = id("flow")?;
        let saved = library.get(&owner).ok_or(Error::Changed)?;
        let mut flow = saved.flow.clone();
        let text = match edit.scope.as_str() {
            "action-name" => flow.replace_action_name(id("action")?, &edit.text)?,
            "branch-notice" => {
                flow.replace_notice(id("call")?, property("outcome")?, &edit.text)?
            }
            _ => return Err(Error::Invalid("Unknown edit scope".into())),
        };
        let change = FlowEdit {
            flow,
            expected: Some(saved.hash),
        };
        let (mut planned, changes) = batch::plan(root, library, vec![change], &[], None)?;
        let (_, revision) = edit.resolve(&planned)?;
        let source = planned.remove(&owner).ok_or(Error::Changed)?;
        batch::write(root, Vec::new(), changes).map_err(batch::commit_error)?;
        Ok((
            source,
            VisitEdit {
                text,
                revision,
                ..edit
            },
        ))
    })
}

fn with_library<T>(
    root: &Path,
    operation: impl FnOnce(&Path, Library) -> Result<T, Error>,
) -> Result<T, Error> {
    let root = root.canonicalize().map_err(|e| Error::Io(e.kind()))?;
    let project_id_before = project_id(&root)?;
    let lock_dir = default_lock_dir().map_err(ApplyError::Lock)?;
    let _guard =
        SaveLock::try_acquire(&lock_dir, project_id_before, &root).map_err(ApplyError::Lock)?;
    session::recover_interrupted_saves(&root).map_err(journal_error)?;
    if project_id(&root)? != project_id_before {
        return Err(Error::Changed);
    }
    let library = model::read(&root)?;
    operation(&root, library)
}

/// Write one Flow under the project lock if its saved hash still matches.
fn change_one<T>(
    root: &Path,
    id: StableId,
    expected: Option<ContentHash>,
    edit: impl FnOnce(Option<&Source>) -> Result<(model::Flow, T), Error>,
) -> Result<(Library, T), Error> {
    with_library(root, |root, library| {
        let old = library.get(&id);
        if old.map(|source| source.hash) != expected {
            return Err(Error::Changed);
        }
        let (flow, result) = edit(old)?;
        let edits = vec![FlowEdit { flow, expected }];
        let (library, changes) = batch::plan(root, library, edits, &[], None)?;
        batch::write(root, Vec::new(), changes).map_err(batch::commit_error)?;
        Ok((library, result))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{save_text_document, scaffold_project, text_document, TempDir};

    fn flow(screen: StableId, step: &str) -> String {
        format!(
            "format: stellar-flow
schema_version: \"1\"
id: 0195c530-3acd-7bc1-8414-c213f61cb952
name: Sign up
feature: account
entry: form
screens: {{form: {screen}}}
outcomes: {{}}
calls: []
scenarios:
  - id: 0195c530-3acd-7bc1-8414-c213f61cb962
    name: Cancel
    route: 0195c530-3acd-7bc1-8414-c213f61cb961
    expected: [{{{step}}}]
"
        )
    }

    #[test]
    fn a_refused_edit_leaves_the_file_and_an_accepted_one_keeps_its_key_order() {
        const ACTION: &str = "action: 0195c530-3acd-7bc1-8414-c213f61cb960";
        let dir = TempDir::new("flow-source-put");
        let root = dir.path.join("project");
        let input = dir.path.join("input.yaml");
        scaffold_project(&root);
        let model = text_document();
        save_text_document(&root, &model);
        let screen = model.definition().pages[0].views[0].id;
        let save = |text: String, hash: Option<&str>| {
            std::fs::write(&input, text).unwrap();
            put(&root, &input, hash).map(|(library, id)| {
                let saved = &library[&id];
                let text = std::fs::read_to_string(root.join("design").join(&saved.path)).unwrap();
                (saved.hash.to_string(), text)
            })
        };
        let step = format!("{ACTION}, retain: [name], notice: Old");
        let (hash, before) = save(flow(screen, &step), None).unwrap();

        let missing = StableId::new_v7(1, 0, 1);
        assert!(matches!(
            save(flow(missing, &step), Some(&hash)),
            Err(Error::Invalid(_))
        ));
        let sorted = format!("{ACTION}, notice: New, retain: [name]");
        let stale = ContentHash::compute(b"stale").to_string();
        assert!(matches!(
            save(flow(screen, &sorted), Some(&stale)),
            Err(Error::Changed)
        ));
        let (_, after) = save(flow(screen, &sorted), Some(&hash)).unwrap();
        assert_eq!(after, before.replace("Old", "New"));
    }
}
