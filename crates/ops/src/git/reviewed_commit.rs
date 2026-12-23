//! Review everything staged, then commit exactly that review.
//!
//! The commit uses a private copy of the index, so files staged after the review stay staged. Unstaged work and other
//! branches are never touched. Nothing is pushed.

use super::{
    put, read_tree_snapshot, ContentHash, GitError, GitSession, HeadState, IndexSnapshot,
    SnapshotEntry, SnapshotSource, StagedFinding,
};
use std::collections::BTreeMap;
use std::time::Duration;
use stellar_git_porcelain::commit::CommitError;
use stellar_git_porcelain::commit_reviewed::{FrozenIndex, ReviewedCommit, ReviewedCommitError};
use stellar_git_porcelain::object::ObjectId;
use stellar_git_porcelain::remote::credentials::CredentialDelegation;
use stellar_git_porcelain::remote::redact_credentials;
use stellar_git_porcelain::repo_status::read_repository_status;
use stellar_git_porcelain::trust::GatedGitRunner;
use stellar_project::private_temp::PrivateTempDir;

/// Hooks can run linters and tests, so a commit gets more time than other Git commands.
const COMMIT_TIMEOUT: Duration = Duration::from_secs(600);

/// Longest Git or hook message passed on to the user.
const REASON_MAX: usize = 3000;

const CHANGED: &str =
    "The staged files or the branch changed. Nothing was committed. Review again.";
const UNREADABLE: &str = "Could not read the staged files.";

/// One staged path. A rename appears as a removal and an addition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedPath {
    /// Path from the repository root.
    pub path: String,
    /// Entry in the parent commit.
    pub before: Option<SnapshotEntry>,
    /// Entry that will be committed.
    pub after: Option<SnapshotEntry>,
}

/// Everything the next commit would record.
#[derive(Debug, Clone)]
pub struct CommitReview {
    /// Identifies the project branch, parent and staged content. Pass it to [`GitSession::commit_reviewed`].
    pub revision: String,
    /// Branch that receives the commit.
    pub branch: String,
    /// Parent commit. A branch without commits has none.
    pub head: Option<ObjectId>,
    /// Staged paths in order, including files that do not belong to the design.
    pub files: Vec<StagedPath>,
    /// Changed tracked files that stay out of the commit.
    pub unstaged: u64,
    /// Untracked files that stay out of the commit.
    pub untracked: u64,
    /// Validation of the staged project. An error blocks the commit.
    pub findings: Vec<StagedFinding>,
}

struct Frozen {
    review: CommitReview,
    index: FrozenIndex,
    _dir: PrivateTempDir,
}

impl GitSession {
    /// Lists what is staged without changing the index, files or history.
    pub fn review_commit(&self) -> Result<CommitReview, String> {
        Ok(self.freeze()?.review)
    }

    /// Commits the index only if it still matches `revision`. `authorized` runs last, right before the commit starts.
    ///
    /// All of the user's hooks run. A hook that changes the staged files stops the commit.
    pub fn commit_reviewed(
        &self,
        revision: &str,
        message: &str,
        authorized: impl FnOnce() -> bool,
    ) -> Result<ReviewedCommit, String> {
        if message.trim().is_empty() {
            return Err("Enter a commit message.".into());
        }
        let Frozen {
            review,
            index,
            _dir,
        } = self.freeze()?;
        if review.revision != revision {
            return Err(CHANGED.into());
        }
        if review.files.is_empty() {
            return Err("Nothing is staged.".into());
        }
        if let Some(problem) = review.findings.iter().find(|f| f.error) {
            return Err(format!(
                "The staged project is not valid ({}).",
                problem.code
            ));
        }
        if !authorized() {
            return Err("The window closed or the project changed. Nothing was committed.".into());
        }
        let message = format!("{}\n", message.trim_end());
        index
            .commit(&self.root, &review.branch, review.head.as_ref(), &message)
            .map_err(|error| match error {
                // The review can look the same again after a hook, so reviewing alone would not help.
                ReviewedCommitError::Changed => {
                    "A Git hook or another program changed the staged files or the branch. Nothing was committed. \
                     Stage the changes you want and review again."
                        .into()
                }
                ReviewedCommitError::Refused(CommitError::MissingIdentity(_)) => {
                    "Set your Git name and email before committing.".into()
                }
                ReviewedCommitError::Refused(CommitError::Git(failure)) => refusal(&failure.stderr),
                ReviewedCommitError::Refused(_) => {
                    "Git did not finish the commit. Nothing was committed.".into()
                }
                ReviewedCommitError::Unverified => {
                    "The branch changed during the commit. Check its history before trying again."
                        .into()
                }
            })
    }

    fn freeze(&self) -> Result<Frozen, String> {
        let status = read_repository_status(&self.git, &self.root)
            .map_err(|_| "Could not read the Git status of this project.")?;
        if status.conflict.is_active() {
            return Err("Finish the current merge or other Git operation first.".into());
        }
        let branch = match &status.head {
            HeadState::Branch { name, .. } | HeadState::Unborn { branch: name } => name.clone(),
            HeadState::Detached { .. } => return Err("Switch to a branch first.".into()),
        };
        let branch = String::from_utf8(branch).map_err(|_| "This branch name is not UTF-8.")?;
        let runner = self
            .git
            .runner()
            .map_err(|e| GitError::from(e).to_string())?;
        // Hooks and commit signing need the same user environment as remote commands.
        let git = GatedGitRunner::new(
            CredentialDelegation::system_git()
                .apply(runner)
                .with_timeout(COMMIT_TIMEOUT),
            self.git.trust(),
        );
        let dir = self.temp().map_err(|e| e.to_string())?;
        let index = FrozenIndex::copy(&git, &self.root, &self.location.git_dir, dir.path())
            .map_err(|_| UNREADABLE)?;
        let entries = |source| {
            read_tree_snapshot(&self.git, &self.root, &source)
                .map(|tree| tree.entries)
                .map_err(|_| UNREADABLE)
        };
        let head = status.head.commit().cloned();
        let old = match &head {
            Some(commit) => entries(SnapshotSource::Commit(commit.clone()))?,
            None => Vec::new(),
        };
        let new = entries(SnapshotSource::Tree(index.tree.clone()))?;
        let files = staged_paths(&old, &new)?;
        let findings = self
            .validate_index(IndexSnapshot {
                entries: new,
                unmerged: Vec::new(),
            })
            .map_err(|_| "Could not check the staged project.")?
            .findings;
        let mut key = b"stellar-commit-review/1".to_vec();
        for part in [
            branch.as_str(),
            head.as_ref().map_or("", ObjectId::as_str),
            index.tree.as_str(),
        ] {
            put(&mut key, part.as_bytes());
        }
        Ok(Frozen {
            review: CommitReview {
                revision: ContentHash::compute(&key).to_string(),
                branch,
                head,
                files,
                unstaged: status.counts.unstaged,
                untracked: status.counts.untracked,
                findings,
            },
            index,
            _dir: dir,
        })
    }
}

fn staged_paths(old: &[SnapshotEntry], new: &[SnapshotEntry]) -> Result<Vec<StagedPath>, String> {
    let mut paths: BTreeMap<_, (Option<&SnapshotEntry>, Option<&SnapshotEntry>)> = BTreeMap::new();
    for entry in old {
        paths.entry(&entry.path).or_default().0 = Some(entry);
    }
    for entry in new {
        paths.entry(&entry.path).or_default().1 = Some(entry);
    }
    paths
        .into_iter()
        .filter(|(_, (before, after))| before != after)
        .map(|(path, (before, after))| {
            Ok(StagedPath {
                path: String::from_utf8(path.as_bytes().to_vec())
                    .map_err(|_| "A staged file name is not UTF-8. Commit it with Git.")?,
                before: before.cloned(),
                after: after.cloned(),
            })
        })
        .collect()
}

/// The end of the output holds the reason a hook gave.
fn refusal(stderr: &[u8]) -> String {
    let text = redact_credentials(String::from_utf8_lossy(stderr).trim());
    let start = (text.len().saturating_sub(REASON_MAX)..text.len())
        .find(|i| text.is_char_boundary(*i))
        .unwrap_or(0);
    format!(
        "Git refused the commit. Nothing was committed.\n{}",
        &text[start..]
    )
}
