//! Commits a frozen copy of the index, so nothing staged after a review can enter the commit.
//!
//! `git commit` runs normally, with every hook the user configured. A hook may reject the commit or change its message.
//! It cannot change the reviewed files: after `pre-commit` and before the commit exists, Git starts the message editor,
//! and [`CHECK`] stops there unless the tree, parent and branch are still the reviewed ones.

use std::path::Path;

use crate::commit::{check_commit_identity, CommitError};
use crate::object::ObjectId;
use crate::ops::{run_ok, GitOpError, ParseFailure};
use crate::runner::argv;
use crate::trust::{GatedGitRunner, GatedRunError};

/// Shell command that Git runs in place of an editor.
const CHECK: &str = r#"{ test "$(git write-tree)" = "$STELLAR_TREE" &&
test "$(git rev-parse -q --verify HEAD)" = "$STELLAR_PARENT" &&
test "$(git symbolic-ref -q HEAD)" = "$STELLAR_BRANCH"; } ||
{ echo stellar-review-changed >&2; exit 1; }; :"#;
const CHANGED_MARK: &[u8] = b"stellar-review-changed";

/// Private copy of an index. `git` reads and writes only the copy.
#[derive(Debug)]
pub struct FrozenIndex {
    git: GatedGitRunner,
    /// Tree that a commit of this index records. Intent-to-add entries are not part of it.
    pub tree: ObjectId,
}

/// Commit found on the branch after [`FrozenIndex::commit`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewedCommit {
    /// New commit.
    pub commit: ObjectId,
    /// A hook changed the message.
    pub message_changed: bool,
}

/// Why no verified commit exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewedCommitError {
    /// A hook or another process changed the files, parent or branch. Nothing was committed.
    Changed,
    /// Git or a hook refused. Nothing was committed.
    Refused(CommitError),
    /// A commit may exist, but the branch does not point to a commit of the reviewed tree and parent.
    Unverified,
}

fn oid(stdout: &[u8], command: &'static str) -> Result<ObjectId, ParseFailure> {
    ObjectId::from_hex_bytes(stdout.trim_ascii_end())
        .ok_or_else(|| ParseFailure::new(command, "invalid object ID", stdout))
}

impl FrozenIndex {
    /// Copies the index of `git_dir` into `private_dir`, a new folder outside the worktree owned by the caller.
    pub fn copy(
        git: &GatedGitRunner,
        worktree: &Path,
        git_dir: &Path,
        private_dir: &Path,
    ) -> Result<FrozenIndex, FreezeError> {
        let file = private_dir.join("index");
        match std::fs::copy(git_dir.join("index"), &file) {
            // A new repository has no index file until something is staged.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            result => {
                result.map_err(|e| FreezeError::Copy(e.kind()))?;
            }
        }
        let runner = git
            .runner()
            .map_err(GitOpError::Gate)?
            .clone()
            .with_added_env(vec![("GIT_INDEX_FILE".into(), file.into_os_string())]);
        let git = GatedGitRunner::new(runner, git.trust());
        let output = run_ok(&git, worktree, &argv(["write-tree"]))?;
        let tree = oid(&output.stdout, "write-tree").map_err(GitOpError::Parse)?;
        Ok(FrozenIndex { git, tree })
    }

    /// Commits the copy on `branch`, whose current commit is `parent`, and reads the result back.
    pub fn commit(
        &self,
        worktree: &Path,
        branch: &str,
        parent: Option<&ObjectId>,
        message: &str,
    ) -> Result<ReviewedCommit, ReviewedCommitError> {
        use ReviewedCommitError::{Changed, Refused, Unverified};
        if message.contains('\0') {
            return Err(Refused(CommitError::MessageContainsNul));
        }
        if let Some(missing) = check_commit_identity(&self.git, worktree).map_err(Refused)? {
            return Err(Refused(CommitError::MissingIdentity(missing)));
        }
        let reference = format!("refs/heads/{branch}");
        let parent = parent.map_or("", ObjectId::as_str);
        let runner = self
            .git
            .runner()
            .map_err(|e| Refused(CommitError::Gate(e)))?
            .clone()
            .with_added_env(vec![
                ("GIT_EDITOR".into(), CHECK.into()),
                ("STELLAR_TREE".into(), self.tree.as_str().into()),
                ("STELLAR_PARENT".into(), parent.into()),
                ("STELLAR_BRANCH".into(), reference.as_str().into()),
            ]);
        let args = argv([
            "commit",
            "--file=-",
            "--cleanup=verbatim",
            "--edit",
            "--no-status",
            "--no-verbose",
        ]);
        let run = runner.run_with_input(&args, worktree, message.as_bytes());

        // The exit status alone is not enough: a slow post-commit hook can time out after the commit exists.
        let head = self
            .git
            .run(
                &argv(["rev-parse", "-q", "--verify", reference.as_str()]),
                worktree,
            )
            .map_err(|_| Unverified)?;
        let head = head.stdout.trim_ascii_end();
        if head == parent.as_bytes() {
            return Err(match run {
                Ok(output)
                    if output
                        .stderr
                        .windows(CHANGED_MARK.len())
                        .any(|w| w == CHANGED_MARK) =>
                {
                    Changed
                }
                // The branch was switched after CHECK, so the commit went to another branch.
                Ok(output) if output.success() => Unverified,
                Ok(output) => Refused(CommitError::Git(crate::ops::failure_of(output))),
                Err(e) => Refused(CommitError::Gate(GatedRunError::Run(e))),
            });
        }
        let commit = ObjectId::from_hex_bytes(head).ok_or(Unverified)?;
        let object = run_ok(
            &self.git,
            worktree,
            &argv(["cat-file", "commit", commit.as_str()]),
        )
        .map_err(|_| Unverified)?
        .stdout;
        let end = object
            .windows(2)
            .position(|w| w == b"\n\n")
            .ok_or(Unverified)?;
        let field = |name: &[u8]| -> Vec<&[u8]> {
            object[..end]
                .split(|b| *b == b'\n')
                .filter_map(|line| line.strip_prefix(name))
                .collect()
        };
        let parents: Vec<&[u8]> = [parent.as_bytes()]
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect();
        if field(b"tree ") != [self.tree.as_str().as_bytes()] || field(b"parent ") != parents {
            return Err(Unverified);
        }
        Ok(ReviewedCommit {
            commit,
            message_changed: object[end + 2..] != *message.as_bytes(),
        })
    }
}

/// The index could not be copied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FreezeError {
    /// Copying the file failed.
    Copy(std::io::ErrorKind),
    /// Git could not read the copy, for example because it has unmerged paths.
    Git(GitOpError),
}

impl From<GitOpError> for FreezeError {
    fn from(e: GitOpError) -> FreezeError {
        FreezeError::Git(e)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::fixture::GitFixture;
    use std::os::unix::fs::PermissionsExt;

    /// A hook that stages more files must stop the commit. Hooks that leave the files alone must still run.
    #[test]
    fn commits_only_the_frozen_files_and_runs_hooks() {
        let fixture = GitFixture::with_system_git("reviewed-commit")
            .unwrap()
            .expect("system Git");
        let git_dir = fixture.work().join(".git");
        fixture.write("a", b"1").unwrap();
        let first = fixture.commit_all("first").unwrap();
        fixture.write("a", b"2").unwrap();
        fixture.git(["add", "a"]).unwrap();
        let frozen = |name: &str| {
            let dir = fixture.root().join(name);
            std::fs::create_dir(&dir).unwrap();
            FrozenIndex::copy(&fixture.gated(), fixture.work(), &git_dir, &dir).unwrap()
        };
        let hook = |name: &str, body: &str| {
            let path = git_dir.join("hooks").join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };

        hook("pre-commit", "echo hook > b && git add b");
        let commit =
            |index: &FrozenIndex| index.commit(fixture.work(), "main", Some(&first), "second\n");
        assert_eq!(commit(&frozen("one")), Err(ReviewedCommitError::Changed));
        assert_eq!(fixture.rev_parse("HEAD").unwrap(), first);

        hook("pre-commit", "exit 0");
        hook("commit-msg", "echo 'Id: 1' >> \"$1\"");
        hook("post-commit", "echo ran > .git/post; exit 2");
        let index = frozen("two");
        // Staged after the review: stays staged and out of the commit.
        fixture.write("late", b"late").unwrap();
        fixture.git(["add", "late"]).unwrap();
        let done = commit(&index).unwrap();
        assert!(done.message_changed && git_dir.join("post").exists());
        assert_eq!(fixture.rev_parse("HEAD^{tree}").unwrap(), index.tree);
        let staged = fixture.git(["diff", "--cached", "--name-only"]).unwrap();
        assert_eq!(staged.stdout, b"late\n");
    }
}
