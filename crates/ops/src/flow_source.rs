//! Inspect screenless Flow sources, or replace exactly one by identity.
use crate::apply::ApplyError;
use crate::core_types::ids::StableId;
use crate::lock::{default_lock_dir, SaveLock};
use crate::text_source::TextSourceOperationError as Error;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
pub use stellar_project::document_io::flow_source::{trace, Library, Source};
use stellar_project::document_io::{flow_source as model, session, source_v4::project};
use stellar_project::yaml::loader::MAX_INPUT_BYTES;
use stellar_project::yaml::{write_canonical_checked, YamlValue as Y};
use stellar_storage::hash::ContentHash;
use stellar_storage::journal::{self, JournalChange, JournalError};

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

fn check_screens(root: &Path, mut missing: BTreeSet<StableId>) -> Result<(), Error> {
    if missing.is_empty() {
        return Ok(());
    }
    let snapshot = crate::snapshot::open_snapshot(root).map_err(Error::Open)?;
    // An unreadable document would look like a project without screens.
    if let Some(problem) = snapshot.source_diagnostic() {
        return Err(Error::Invalid(problem.to_string()));
    }
    for page in snapshot.documents().iter().flat_map(|d| &d.pages) {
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

/// Write one Flow under the project lock if its saved hash still matches.
fn change_one<T>(
    root: &Path,
    id: StableId,
    expected: Option<ContentHash>,
    edit: impl FnOnce(Option<&Source>) -> Result<(model::Flow, T), Error>,
) -> Result<(Library, T), Error> {
    let root = root.canonicalize().map_err(|e| Error::Io(e.kind()))?;
    let project_id_before = project_id(&root)?;
    let lock_dir = default_lock_dir().map_err(ApplyError::Lock)?;
    let _guard =
        SaveLock::try_acquire(&lock_dir, project_id_before, &root).map_err(ApplyError::Lock)?;
    session::recover_interrupted_saves(&root).map_err(journal_error)?;
    if project_id(&root)? != project_id_before {
        return Err(Error::Changed);
    }

    let mut library = model::read(&root)?;
    let old = library.get(&id);
    if old.map(|source| source.hash) != expected {
        return Err(Error::Changed);
    }
    let (mut flow, result) = edit(old)?;
    let screens = new_screens(old.map(|saved| saved.flow.source()), flow.source());
    if let Some(saved) = old {
        let mut ordered = flow.source().clone();
        keep_saved_order(saved.flow.source(), &mut ordered);
        if &ordered == saved.flow.source() {
            return Ok((library, result));
        }
        let text = write_canonical_checked(&ordered).map_err(|e| Error::Invalid(e.to_string()))?;
        flow = model::Flow::decode(&text)?;
    }
    let canonical = flow.encode()?.into_bytes();
    let hash = ContentHash::compute(&canonical);
    let path = old.map_or_else(
        || format!("{}{id}.stellar.yaml", model::PREFIX),
        |source| source.path.clone(),
    );
    library.insert(
        id,
        Source {
            path: path.clone(),
            hash,
            flow,
        },
    );
    model::check_ids(&library)?;
    project::check_write_sizes(
        &root.join(session::DESIGN_DIR),
        &BTreeMap::from([(path.clone(), canonical.len() as u64)]),
        &BTreeSet::new(),
    )?;
    check_screens(&root, screens)?;
    let change = JournalChange::write(
        format!("{}/{path}", session::DESIGN_DIR),
        canonical,
        expected,
    );
    journal::commit(&root, &[change], MAX_INPUT_BYTES as u64).map_err(journal_error)?;
    Ok((library, result))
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
