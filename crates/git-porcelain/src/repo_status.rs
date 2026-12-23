//! `RepositoryStatus` — HEAD·upstream·변경 수·conflict 상태 (XIV.2.2).
//!
//! [`StatusReport`](XIV.2.1)의 branch header와 항목에서 저장소 요약 상태를 만듭니다.
//!
//! - **HEAD**: branch(commit 있음), detached(commit), unborn(아직 commit 없는 branch)을 구분합니다.
//! - **upstream**: 없음, 추적 중(ahead/behind), 사라짐(설정은 있으나 Git이 `branch.ab`를 생략)을
//!   구분합니다.
//! - **변경 수**: staged(HEAD→index 변경), unstaged(index→worktree 변경), untracked, ignored,
//!   conflicted(unmerged 경로). `MM`처럼 양쪽이 바뀐 항목은 staged와 unstaged에 모두 셉니다.
//! - **conflict 상태**: unmerged 경로 수와 진행 중인 merge·cherry-pick·revert·rebase·am. 진행 상태는
//!   pseudo-ref를 `git rev-parse -q --verify`로, rebase·am 상태 디렉터리는 Git이 알려 주는
//!   `--git-path` 경로로 확인합니다(`.git` 경로를 추측하지 않음, 읽기만 함).
//!
//! 이 상태는 **저장된 파일 기준**입니다(Git status는 디스크의 파일만 봅니다, XIV.2.7).

use std::path::{Path, PathBuf};

use crate::decode::path_from_git_bytes;
use crate::location::{absolute_path, output_lines};
use crate::object::ObjectId;
use crate::ops::{failure_of, run_ok, GitOpError, ParseFailure};
use crate::runner::argv;
use crate::status::{read_status, BranchHead, BranchOid, StatusEntry, StatusOptions, StatusReport};
use crate::trust::GatedGitRunner;

/// HEAD 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeadState {
    /// branch가 commit을 가리킴.
    Branch {
        /// branch 이름(원시 바이트).
        name: Vec<u8>,
        /// 현재 commit.
        commit: ObjectId,
    },
    /// detached HEAD.
    Detached {
        /// 현재 commit.
        commit: ObjectId,
    },
    /// 아직 commit이 없는 branch(unborn).
    Unborn {
        /// branch 이름.
        branch: Vec<u8>,
    },
}

impl HeadState {
    /// 현재 commit(unborn이면 `None`).
    pub fn commit(&self) -> Option<&ObjectId> {
        match self {
            HeadState::Branch { commit, .. } | HeadState::Detached { commit } => Some(commit),
            HeadState::Unborn { .. } => None,
        }
    }
}

/// upstream 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpstreamState {
    /// upstream 미설정(또는 detached).
    None,
    /// upstream 추적 중.
    Tracking {
        /// upstream 이름(예: `origin/main`).
        name: Vec<u8>,
        /// upstream보다 앞선 commit 수.
        ahead: u64,
        /// upstream보다 뒤처진 commit 수.
        behind: u64,
    },
    /// upstream이 설정되어 있으나 ref가 사라짐.
    Gone {
        /// 설정된 upstream 이름.
        name: Vec<u8>,
    },
}

/// 변경 수.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ChangeCounts {
    /// HEAD→index 변경 경로 수.
    pub staged: u64,
    /// index→worktree 변경 경로 수.
    pub unstaged: u64,
    /// untracked 파일 수.
    pub untracked: u64,
    /// ignored 파일 수(ignored를 요청했을 때만).
    pub ignored: u64,
    /// unmerged 경로 수.
    pub conflicted: u64,
}

/// 진행 중인 Git 작업.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum InProgressOperation {
    /// merge(`MERGE_HEAD`).
    Merge,
    /// cherry-pick(`CHERRY_PICK_HEAD`).
    CherryPick,
    /// revert(`REVERT_HEAD`).
    Revert,
    /// rebase(`rebase-merge` 또는 `rebase-apply` 상태).
    Rebase,
    /// `git am`(`rebase-apply/applying`).
    ApplyMailbox,
}

/// conflict 상태.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConflictState {
    /// unmerged 경로 수.
    pub unmerged_paths: u64,
    /// 진행 중인 작업(고정 순서).
    pub operations: Vec<InProgressOperation>,
}

impl ConflictState {
    /// unmerged 경로가 있거나 작업이 진행 중인지.
    pub fn is_active(&self) -> bool {
        self.unmerged_paths > 0 || !self.operations.is_empty()
    }
}

/// 저장소 요약 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryStatus {
    /// HEAD.
    pub head: HeadState,
    /// upstream.
    pub upstream: UpstreamState,
    /// 변경 수.
    pub counts: ChangeCounts,
    /// conflict 상태.
    pub conflict: ConflictState,
}

const COMMAND: &str = "status --porcelain=v2 --branch";

/// HEAD 상태를 branch header에서 만듭니다.
fn head_state(oid: &BranchOid, head: &BranchHead) -> Result<HeadState, ParseFailure> {
    match (oid, head) {
        (BranchOid::Commit(commit), BranchHead::Branch(name)) => Ok(HeadState::Branch {
            name: name.clone(),
            commit: commit.clone(),
        }),
        (BranchOid::Commit(commit), BranchHead::Detached) => Ok(HeadState::Detached {
            commit: commit.clone(),
        }),
        (BranchOid::Initial, BranchHead::Branch(name)) => Ok(HeadState::Unborn {
            branch: name.clone(),
        }),
        (BranchOid::Initial, BranchHead::Detached) => {
            Err(ParseFailure::new(COMMAND, "commit 없는 detached HEAD", b""))
        }
    }
}

/// status 항목에서 변경 수를 셉니다.
pub fn count_changes(entries: &[StatusEntry]) -> ChangeCounts {
    let mut counts = ChangeCounts::default();
    for entry in entries {
        let changed = match entry {
            StatusEntry::Ordinary(e) => Some(e),
            StatusEntry::Renamed(e) => Some(&e.entry),
            StatusEntry::Unmerged(_) => {
                counts.conflicted += 1;
                None
            }
            StatusEntry::Untracked(_) => {
                counts.untracked += 1;
                None
            }
            StatusEntry::Ignored(_) => {
                counts.ignored += 1;
                None
            }
        };
        if let Some(e) = changed {
            if e.index.is_changed() {
                counts.staged += 1;
            }
            if e.worktree.is_changed() {
                counts.unstaged += 1;
            }
        }
    }
    counts
}

impl RepositoryStatus {
    /// 이 상태의 기준: 디스크에 **저장된** 파일(편집기 저장 대기 상태 제외, XIV.2.7).
    pub fn basis(&self) -> crate::snapshot::SnapshotBasis {
        crate::snapshot::SnapshotBasis::SavedFilesOnDisk
    }

    /// `--branch`로 얻은 [`StatusReport`]와 진행 중 작업 목록에서 상태를 만듭니다.
    pub fn from_report(
        report: &StatusReport,
        operations: Vec<InProgressOperation>,
    ) -> Result<RepositoryStatus, ParseFailure> {
        let branch = report
            .branch
            .as_ref()
            .ok_or_else(|| ParseFailure::new(COMMAND, "branch header 없음(--branch 필요)", b""))?;
        let head = head_state(&branch.oid, &branch.head)?;
        let upstream = match (&branch.upstream, branch.ahead_behind) {
            (None, _) => UpstreamState::None,
            (Some(name), Some(ab)) => UpstreamState::Tracking {
                name: name.clone(),
                ahead: ab.ahead,
                behind: ab.behind,
            },
            (Some(name), None) => UpstreamState::Gone { name: name.clone() },
        };
        let counts = count_changes(&report.entries);
        let mut operations = operations;
        operations.sort();
        operations.dedup();
        Ok(RepositoryStatus {
            head,
            upstream,
            counts,
            conflict: ConflictState {
                unmerged_paths: counts.conflicted,
                operations,
            },
        })
    }
}

/// pseudo-ref가 존재하는지(`git rev-parse -q --verify <ref>`: 0=있음, 1=없음).
fn pseudo_ref_exists(
    git: &GatedGitRunner,
    worktree: &Path,
    name: &str,
) -> Result<bool, GitOpError> {
    let output = git.run(&argv(["rev-parse", "-q", "--verify", name]), worktree)?;
    match output.exit_code {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(GitOpError::Git(failure_of(output))),
    }
}

/// Git이 알려 주는 Git dir 내부 경로(`--git-path`, 절대 경로).
fn git_path(git: &GatedGitRunner, worktree: &Path, name: &str) -> Result<PathBuf, GitOpError> {
    let out = run_ok(
        git,
        worktree,
        &argv(["rev-parse", "--path-format=absolute", "--git-path", name]),
    )?;
    let bytes = out.stdout.strip_suffix(b"\n").unwrap_or(&out.stdout);
    path_from_git_bytes(bytes)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| {
            GitOpError::Parse(ParseFailure::new(
                "rev-parse --git-path",
                "절대 경로 아님",
                &out.stdout,
            ))
        })
}

/// 진행 중 작업을 나타내는 경로(MERGE_HEAD·CHERRY_PICK_HEAD·REVERT_HEAD·rebase-merge·rebase-apply)를 한 번에 묻습니다.
/// 출력을 줄로 나눌 수 없거나 저장소 설정에 ref 저장 방식(`extensions.refStorage`)이 있으면 `None`이고, 호출자가 하나씩
/// 묻습니다. 그런 저장소는 ref를 Git dir의 파일로 두지 않을 수 있습니다.
fn operation_paths(
    git: &GatedGitRunner,
    worktree: &Path,
) -> Result<Option<[PathBuf; 5]>, GitOpError> {
    let output = git.run(
        &argv([
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "MERGE_HEAD",
            "--git-path",
            "CHERRY_PICK_HEAD",
            "--git-path",
            "REVERT_HEAD",
            "--git-path",
            "rebase-merge",
            "--git-path",
            "rebase-apply",
            "--git-path",
            "config",
        ]),
        worktree,
    )?;
    if !output.success() {
        return Ok(None);
    }
    let Some([paths @ .., config]) = output_lines::<6>(&output.stdout) else {
        return Ok(None);
    };
    let default_refs = absolute_path(config)
        .and_then(|config| std::fs::read(config).ok())
        .is_some_and(|config| {
            !config
                .to_ascii_lowercase()
                .windows(10)
                .any(|w| w == b"refstorage")
        });
    if !default_refs {
        return Ok(None);
    }
    let paths: Option<Vec<PathBuf>> = paths.into_iter().map(absolute_path).collect();
    Ok(paths.and_then(|paths| paths.try_into().ok()))
}

/// 진행 중인 merge·cherry-pick·revert·rebase·am을 확인합니다(읽기 전용).
pub fn read_in_progress_operations(
    git: &GatedGitRunner,
    worktree: &Path,
) -> Result<Vec<InProgressOperation>, GitOpError> {
    let paths = operation_paths(git, worktree)?;
    let mut ops = Vec::new();
    for (i, (name, op)) in [
        ("MERGE_HEAD", InProgressOperation::Merge),
        ("CHERRY_PICK_HEAD", InProgressOperation::CherryPick),
        ("REVERT_HEAD", InProgressOperation::Revert),
    ]
    .into_iter()
    .enumerate()
    {
        // 파일이 확실히 없을 때만 건너뜁니다. 있거나 확인하지 못하면 Git에 묻습니다.
        let absent = paths.as_ref().is_some_and(|paths| {
            std::fs::symlink_metadata(&paths[i])
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        });
        if !absent && pseudo_ref_exists(git, worktree, name)? {
            ops.push(op);
        }
    }
    let (merge, apply) = match paths {
        Some([_, _, _, merge, apply]) => (merge, apply),
        None => (
            git_path(git, worktree, "rebase-merge")?,
            git_path(git, worktree, "rebase-apply")?,
        ),
    };
    if merge.is_dir() {
        ops.push(InProgressOperation::Rebase);
    }
    if apply.is_dir() {
        ops.push(if apply.join("applying").exists() {
            InProgressOperation::ApplyMailbox
        } else {
            InProgressOperation::Rebase
        });
    }
    Ok(ops)
}

/// status와 진행 중 작업을 읽어 [`RepositoryStatus`]를 만듭니다(trust gate 적용).
pub fn read_repository_status(
    git: &GatedGitRunner,
    worktree: &Path,
) -> Result<RepositoryStatus, GitOpError> {
    let report = read_status(git, worktree, StatusOptions::default())?;
    let operations = read_in_progress_operations(git, worktree)?;
    Ok(RepositoryStatus::from_report(&report, operations)?)
}
