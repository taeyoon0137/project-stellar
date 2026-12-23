//! Save several Flows, alone or with the open screen, in one journal transaction.
use super::*;
use stellar_document::records::DocumentRecords;
use stellar_project::document_io::session::{SourceCommit, SourceCommitError, SourcePlan};
use stellar_project::document_io::text_source::TextSourceError;
use stellar_project::identity::ProjectIdentity;
use stellar_storage::journal::ChangeKind;

/// One complete Flow to save. Only a new Flow has no expected hash.
#[derive(Debug)]
pub struct FlowEdit {
    /// The new content.
    pub flow: model::Flow,
    /// Hash of the file that the edit started from.
    pub expected: Option<ContentHash>,
}

/// Edits and removals that are saved together or not at all.
#[derive(Debug, Default)]
pub struct FlowBatch {
    edits: Vec<FlowEdit>,
    removals: Vec<(StableId, ContentHash)>,
    changes: Vec<JournalChange>,
    hashes: BTreeMap<StableId, ContentHash>,
}

impl FlowBatch {
    /// A removal needs the hash of the file that it deletes.
    pub fn new(edits: Vec<FlowEdit>, removals: Vec<(StableId, ContentHash)>) -> Self {
        Self {
            edits,
            removals,
            ..Self::default()
        }
    }

    /// Save the Flows without touching the document.
    pub fn save(mut self, identity: &ProjectIdentity) -> Result<Hashes, Error> {
        let dir = default_lock_dir().map_err(ApplyError::Lock)?;
        let lock = SaveLock::for_identity(&dir, identity).map_err(ApplyError::Lock)?;
        self.stage(identity, &lock, None)?;
        write(identity.canonical_target(), Vec::new(), self.changes).map_err(commit_error)?;
        Ok(self.hashes)
    }

    /// Check every edit against the files on disk, writing nothing. `document` is the
    /// open document that is about to be saved with these Flows.
    pub fn stage(
        &mut self,
        identity: &ProjectIdentity,
        _lock: &SaveLock,
        document: Option<&DocumentRecords>,
    ) -> Result<(), Error> {
        let root = identity.canonical_target();
        session::recover_interrupted_saves(root).map_err(journal_error)?;
        if project_id(root)? != identity.project_id() {
            return Err(Error::Changed);
        }
        let edits = std::mem::take(&mut self.edits);
        let ids: Vec<_> = edits.iter().map(|edit| edit.flow.id()).collect();
        let (library, changes) = plan(root, model::read(root)?, edits, &self.removals, document)?;
        self.hashes = ids.iter().map(|id| (*id, library[id].hash)).collect();
        self.changes = changes;
        Ok(())
    }

    /// Write the staged Flows and the document changes of `plan` in one transaction,
    /// under the lock that [`FlowBatch::stage`] used.
    pub fn commit(
        &mut self,
        root: &Path,
        plan: &SourcePlan,
    ) -> Result<SourceCommit, SourceCommitError> {
        let changes = std::mem::take(&mut self.changes);
        let (written, deleted) =
            write(root, plan.changes.clone(), changes).map_err(|error| match error {
                // The document itself is not out of date.
                SourceCommitError::Stale { paths }
                    if paths.iter().all(|path| path.starts_with(model::PREFIX)) =>
                {
                    SourceCommitError::Encode(TextSourceError::Changed)
                }
                other => other,
            })?;
        let layout_error = plan
            .layout_changed
            .then(|| session::write_layout(root, &plan.layout).err())
            .flatten()
            .map(|error| error.to_string());
        Ok(SourceCommit {
            base: plan.next.clone(),
            written,
            deleted,
            layout_error,
        })
    }

    /// Hashes of the edited Flows, for the next edit.
    pub fn into_hashes(self) -> Hashes {
        self.hashes
    }
}

/// Saved hash of each edited Flow.
pub type Hashes = BTreeMap<StableId, ContentHash>;

/// Apply the edits to `library` and list the files to write. An edit that changes
/// nothing but key order keeps the file as it is.
pub(super) fn plan(
    root: &Path,
    mut library: Library,
    edits: Vec<FlowEdit>,
    removals: &[(StableId, ContentHash)],
    document: Option<&DocumentRecords>,
) -> Result<(Library, Vec<JournalChange>), Error> {
    let mut changes = Vec::new();
    let mut touched = BTreeSet::new();
    let mut screens = BTreeSet::new();
    let mut once = |id| {
        if touched.insert(id) {
            Ok(())
        } else {
            Err(Error::Invalid(format!("Flow {id} is in this save twice")))
        }
    };
    for &(id, expected) in removals {
        once(id)?;
        let saved = library.remove(&id).ok_or(Error::Changed)?;
        if saved.hash != expected {
            return Err(Error::Changed);
        }
        let path = format!("{}/{}", session::DESIGN_DIR, saved.path);
        changes.push(JournalChange::delete(path, expected));
    }
    for FlowEdit { mut flow, expected } in edits {
        let id = flow.id();
        once(id)?;
        let old = library.get(&id);
        if old.map(|source| source.hash) != expected {
            return Err(Error::Changed);
        }
        screens.extend(new_screens(
            old.map(|saved| saved.flow.source()),
            flow.source(),
        ));
        if let Some(saved) = old {
            let mut ordered = flow.source().clone();
            keep_saved_order(saved.flow.source(), &mut ordered);
            if &ordered == saved.flow.source() {
                continue;
            }
            let text =
                write_canonical_checked(&ordered).map_err(|e| Error::Invalid(e.to_string()))?;
            flow = model::Flow::decode(&text)?;
        }
        let canonical = flow.encode()?.into_bytes();
        let hash = ContentHash::compute(&canonical);
        let path = old.map_or_else(
            || format!("{}{id}.stellar.yaml", model::PREFIX),
            |source| source.path.clone(),
        );
        changes.push(JournalChange::write(
            format!("{}/{path}", session::DESIGN_DIR),
            canonical,
            expected,
        ));
        library.insert(id, Source { path, hash, flow });
    }
    model::check_ids(&library)?;
    for (removed, _) in removals {
        let user = library
            .values()
            .find(|entry| entry.flow.references().any(|id| id == *removed));
        if let Some(user) = user {
            return Err(Error::Invalid(format!(
                "Flow {removed} is still used by {}. Change that Flow first.",
                user.flow.name()
            )));
        }
    }
    check_screens(root, screens, document)?;
    Ok((library, changes))
}

/// Commit document and Flow changes as one transaction, and count the written and
/// deleted files. The result must still fit the limits of the reader.
pub(super) fn write(
    root: &Path,
    mut changes: Vec<JournalChange>,
    flows: Vec<JournalChange>,
) -> Result<(usize, usize), SourceCommitError> {
    changes.extend(flows);
    if changes.is_empty() {
        return Ok((0, 0));
    }
    let prefix = format!("{}/", session::DESIGN_DIR);
    let relative = |path: &str| path.strip_prefix(&prefix).unwrap_or(path).to_owned();
    let (mut written, mut deleted) = (BTreeMap::new(), BTreeSet::new());
    for change in &changes {
        match change.kind() {
            ChangeKind::Write(bytes) => {
                written.insert(relative(change.path()), bytes.len() as u64);
            }
            ChangeKind::Delete => {
                deleted.insert(relative(change.path()));
            }
        }
    }
    project::check_write_sizes(&root.join(session::DESIGN_DIR), &written, &deleted)
        .map_err(SourceCommitError::Encode)?;
    let limit = MAX_INPUT_BYTES as u64;
    match journal::commit(root, &changes, limit) {
        Ok(report) => Ok((report.written, report.deleted)),
        Err(JournalError::Stale { paths }) => Err(SourceCommitError::Stale {
            paths: paths.iter().map(|path| relative(path)).collect(),
        }),
        // The files can be complete although a later step failed.
        Err(error @ JournalError::Io { .. }) => {
            match journal::recover_and_confirm(root, &changes, limit) {
                Ok(true) => Ok((written.len(), deleted.len())),
                _ => Err(SourceCommitError::Journal(error)),
            }
        }
        Err(error) => Err(SourceCommitError::Journal(error)),
    }
}

pub(super) fn commit_error(error: SourceCommitError) -> Error {
    match error {
        SourceCommitError::Encode(error) => error.into(),
        SourceCommitError::Stale { .. } => Error::Changed,
        SourceCommitError::Journal(error) => journal_error(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{scaffold_project, TempDir};

    #[test]
    fn a_batch_changes_every_flow_or_none_and_a_handoff_keeps_its_target() {
        const ID: &str = "0195c530-3acd-7bc1-8414-c213f61cb95";
        let dir = TempDir::new("flow-batch");
        let root = dir.path.join("project");
        scaffold_project(&root);
        let flow = |n: u32, name: &str, routes: &str| {
            model::Flow::decode(&format!(
                "format: stellar-flow
schema_version: \"1\"
id: {ID}{n}
name: {name}
feature: account
entry: form
outcomes: {{}}
calls: []
routes: [{routes}]
"
            ))
            .unwrap()
        };
        let handoff = format!("{{id: {ID}8, steps: [{{handoff: {ID}2}}]}}");
        let edit = |flow, expected| FlowEdit { flow, expected };
        let identity = ProjectIdentity::new(project_id(&root).unwrap(), &root).unwrap();
        let first = vec![
            edit(flow(1, "Upload", &handoff), None),
            edit(flow(2, "Reader", ""), None),
        ];
        let saved = FlowBatch::new(first, Vec::new()).save(&identity).unwrap();
        let [upload, reader] = [1, 2].map(|n| flow(n, "x", "").id());

        let stale = ContentHash::compute(b"stale");
        let mixed = vec![
            edit(flow(1, "New", &handoff), Some(saved[&upload])),
            edit(flow(2, "New", ""), Some(stale)),
        ];
        assert!(matches!(
            FlowBatch::new(mixed, Vec::new()).save(&identity),
            Err(Error::Changed)
        ));
        assert_eq!(read(&root).unwrap()[&upload].hash, saved[&upload]);

        let removal = || vec![(reader, saved[&reader])];
        assert!(matches!(
            FlowBatch::new(Vec::new(), removal()).save(&identity),
            Err(Error::Invalid(_))
        ));
        let released = vec![edit(flow(1, "Upload", ""), Some(saved[&upload]))];
        FlowBatch::new(released, removal()).save(&identity).unwrap();
        assert_eq!(read(&root).unwrap().len(), 1);
    }
}
