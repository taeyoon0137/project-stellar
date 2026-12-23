//! Git index provider (XIV.2.5).
//!
//! index의 파일 목록과 blob ID를 `git ls-files --stage -z --full-name -- :/`로 읽습니다. 레코드는
//! `<mode> SP <oid> SP <stage> TAB <path>` + NUL입니다. `--full-name`과 root pathspec(`:/`)으로 cwd가
//! 하위 디렉터리여도 저장소 root 기준 전체 index를 받습니다.
//!
//! - **stage 0**: 일반 index 항목 → [`IndexSnapshot::entries`](Index snapshot의 원본).
//! - **stage 1·2·3**: 병합되지 않은(unmerged) 항목 → [`IndexSnapshot::unmerged`]. Index snapshot에
//!   섞지 않고 별도 conflict provider(XIV.11)로 넘깁니다. unmerged 경로는 stage 0 목록에 없습니다.
//!
//! Git index가 staged 상태의 유일한 원본입니다. 이 provider는 index를 읽기만 합니다. index 파일의 bytes가 앞서 읽은 때와
//! 같으면 Git을 다시 실행하지 않습니다([`super::index_cache`]).

use std::path::Path;

use super::SnapshotEntry;
use crate::decode::{split_nul_terminated, GitPath};
use crate::object::{FileMode, ObjectId};
use crate::ops::{run_ok, GitOpError, ParseFailure};
use crate::runner::{argv, GitOutput, GitRunError};
use crate::trust::{GatedGitRunner, GatedRunError};

const COMMAND: &str = "ls-files --stage -z";

/// index stage 번호가 붙은 항목.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StagedEntry {
    /// 경로.
    pub path: GitPath,
    /// mode.
    pub mode: FileMode,
    /// blob ID(gitlink면 commit ID).
    pub oid: ObjectId,
    /// stage(0 = 일반, 1 = base, 2 = ours, 3 = theirs).
    pub stage: u8,
}

/// Index snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IndexSnapshot {
    /// stage 0 항목(Git index 순서).
    pub entries: Vec<SnapshotEntry>,
    /// stage 1·2·3 항목(conflict provider로 넘길 항목, Git index 순서).
    pub unmerged: Vec<StagedEntry>,
}

impl IndexSnapshot {
    /// unmerged 항목이 있는지.
    pub fn has_conflicts(&self) -> bool {
        !self.unmerged.is_empty()
    }
}

/// `git ls-files --stage -z`(또는 `-u -z`) 출력을 해석합니다.
pub fn parse_ls_files_stage(stdout: &[u8]) -> Result<Vec<StagedEntry>, ParseFailure> {
    let records = split_nul_terminated(stdout)
        .map_err(|e| ParseFailure::new(COMMAND, e.to_string(), stdout))?;
    let mut entries = Vec::with_capacity(records.len());
    for record in records {
        let bad = |detail: &str| ParseFailure::new(COMMAND, detail, record);
        let tab = record
            .iter()
            .position(|b| *b == b'\t')
            .ok_or_else(|| bad("TAB 구분자 없음"))?;
        let (meta, path) = (&record[..tab], &record[tab + 1..]);
        if path.is_empty() {
            return Err(bad("빈 경로"));
        }
        let mut fields = meta.split(|b| *b == b' ');
        let (Some(mode), Some(oid), Some(stage), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return Err(bad("필드 수가 3개가 아님"));
        };
        let mode = FileMode::from_octal_bytes(mode)
            .filter(|m| *m != FileMode::ABSENT && *m != FileMode::TREE)
            .ok_or_else(|| bad("잘못된 mode"))?;
        let oid = ObjectId::from_hex_bytes(oid).ok_or_else(|| bad("잘못된 object ID"))?;
        let stage = match stage {
            [d @ b'0'..=b'3'] => d - b'0',
            _ => return Err(bad("잘못된 stage")),
        };
        entries.push(StagedEntry {
            path: GitPath::from_bytes(path),
            mode,
            oid,
            stage,
        });
    }
    Ok(entries)
}

/// stage 항목을 stage 0 snapshot과 unmerged 목록으로 나눕니다.
pub fn split_index_entries(staged: Vec<StagedEntry>) -> IndexSnapshot {
    let mut snapshot = IndexSnapshot::default();
    for entry in staged {
        if entry.stage == 0 {
            snapshot.entries.push(SnapshotEntry {
                path: entry.path,
                mode: entry.mode,
                oid: entry.oid,
            });
        } else {
            snapshot.unmerged.push(entry);
        }
    }
    snapshot
}

/// 현재 index를 읽습니다(trust gate 적용, 읽기 전용).
pub fn read_index_snapshot(
    git: &GatedGitRunner,
    worktree: &Path,
) -> Result<IndexSnapshot, GitOpError> {
    read_unless_same(git, worktree, || {
        run_ok(
            git,
            worktree,
            &argv(["ls-files", "--stage", "-z", "--full-name", "--", ":/"]),
        )
    })
}

/// `root`가 [`crate::location::locate_repository`]로 확인한 worktree root면 index를 읽습니다. 확인하지 않은 경로(하위
/// 폴더 등)면 `None`입니다.
pub fn read_located_index(
    git: &GatedGitRunner,
    root: &Path,
) -> Result<Option<IndexSnapshot>, GitOpError> {
    let runner = git.runner()?;
    if !runner.index_cache().knows(runner, root) {
        return Ok(None);
    }
    read_index_snapshot(git, root).map(Some)
}

/// index 파일이 앞서 읽은 때와 같으면 그 결과를, 아니면 `read`로 Git을 실행한 결과를 돌려줍니다.
fn read_unless_same(
    git: &GatedGitRunner,
    worktree: &Path,
    read: impl FnOnce() -> Result<GitOutput, GitOpError>,
) -> Result<IndexSnapshot, GitOpError> {
    let runner = git.runner()?;
    let cache = runner.index_cache();
    let before = cache.observe(runner, worktree);
    if let Some(snapshot) = before.as_ref().and_then(|w| cache.get(worktree, w)) {
        return Ok(snapshot);
    }
    let snapshot = split_index_entries(parse_ls_files_stage(&read()?.stdout)?);
    if let Some(before) = before {
        cache.put(runner, worktree, before, &snapshot);
    }
    Ok(snapshot)
}

/// 동일 provider를 취소 가능한 Git 읽기로 실행합니다.
pub fn read_index_snapshot_cancellable(
    git: &GatedGitRunner,
    worktree: &Path,
    cancel: &crate::cancel::GitCancelToken,
) -> Result<IndexSnapshot, GitOpError> {
    if cancel.is_cancelled() {
        return Err(GatedRunError::Run(GitRunError::Cancelled).into());
    }
    read_unless_same(git, worktree, || {
        crate::ops::require_success(git.run_cancellable(
            &argv(["ls-files", "--stage", "-z", "--full-name", "--", ":/"]),
            worktree,
            cancel,
        )?)
    })
}
