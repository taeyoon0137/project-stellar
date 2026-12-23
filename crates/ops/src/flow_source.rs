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

/// Import one local file. With no expected hash only a new identity can be created.
/// An existing Flow keeps its current path even when renamed in the editor.
pub fn put(
    root: &Path,
    input: &Path,
    expected: Option<&str>,
) -> Result<(Library, StableId), Error> {
    let expected: Option<ContentHash> = expected
        .map(str::parse)
        .transpose()
        .map_err(|_| Error::Invalid("Invalid expected content hash".into()))?;
    let bytes = stellar_storage::source_file::read(input, MAX_INPUT_BYTES as u64)
        .map_err(|e| Error::Io(e.kind()))?;
    let flow = model::Flow::decode(
        std::str::from_utf8(&bytes)
            .map_err(|_| Error::Invalid("Expected UTF-8 Flow source".into()))?,
    )?;
    let canonical = flow.encode()?.into_bytes();
    let hash = ContentHash::compute(&canonical);
    let id = flow.id();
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
    if expected != Some(hash) {
        project::check_write_sizes(
            &root.join(session::DESIGN_DIR),
            &BTreeMap::from([(path.clone(), canonical.len() as u64)]),
            &BTreeSet::new(),
        )?;
        let change = JournalChange::write(
            format!("{}/{path}", session::DESIGN_DIR),
            canonical,
            expected,
        );
        journal::commit(&root, &[change], MAX_INPUT_BYTES as u64).map_err(journal_error)?;
    }
    Ok((library, id))
}
