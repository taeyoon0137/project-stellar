//! HEAD·commit·tree 파일 목록 provider (XIV.2.4).
//!
//! tree의 파일 목록과 mode·blob ID를 `git ls-tree -r -z --full-tree <tree>`로 읽습니다. 출력 레코드는
//! `<mode> SP <type> SP <oid> TAB <path>` + NUL이며 경로는 quote 없는 원시 바이트입니다.
//! `--full-tree`로 cwd와 무관하게 root 기준 전체 목록을 받습니다.
//!
//! 원천 해석([`resolve_tree`]):
//! - [`SnapshotSource::Head`]: `git rev-parse -q --verify HEAD^{commit}`. 실패(종료 코드 1)는 unborn
//!   branch로 보고 빈 snapshot을 돌려줍니다.
//! - [`SnapshotSource::Commit`]: `<oid>^{commit}`가 같은 ID로 해석되어야 합니다.
//! - [`SnapshotSource::Tree`]: `<oid>^{tree}`가 같은 ID로 해석되어야 합니다(commit ID를 tree로 쓰는
//!   실수를 거부).
//!
//! mode와 object 종류가 맞지 않는 레코드(예: `100644 commit`)는 해석 오류입니다. 모든 실행은 trust
//! gate를 거칩니다.

use std::path::Path;

use super::{SnapshotEntry, SnapshotError, SnapshotSource, SnapshotSourceKind};
use crate::decode::{split_nul_terminated, GitPath};
use crate::object::{FileMode, FileModeKind, ObjectId, ObjectKind};
use crate::ops::{failure_of, run_ok, GitOpError, ParseFailure};
use crate::runner::argv;
use crate::trust::GatedGitRunner;

const COMMAND: &str = "ls-tree -r -z";

/// tree 원천 해석 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedTree {
    /// HEAD가 아직 commit을 가리키지 않음(빈 snapshot).
    Unborn,
    /// 해석된 tree.
    Tree {
        /// 원천이 commit이면 그 commit.
        commit: Option<ObjectId>,
        /// tree ID.
        tree: ObjectId,
    },
}

/// tree snapshot(파일 목록).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeSnapshot {
    /// 읽은 원천.
    pub source: SnapshotSource,
    /// 해석 결과.
    pub resolved: ResolvedTree,
    /// 파일 항목(Git tree 순서).
    pub entries: Vec<SnapshotEntry>,
}

/// `git rev-parse -q --verify <rev>`: 있으면 ID, 없으면(종료 코드 1) `None`.
pub(crate) fn verify_rev(
    git: &GatedGitRunner,
    worktree: &Path,
    rev: &str,
) -> Result<Option<ObjectId>, GitOpError> {
    let output = git.run(&argv(["rev-parse", "-q", "--verify", rev]), worktree)?;
    match output.exit_code {
        Some(0) => {
            let raw = output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout);
            ObjectId::from_hex_bytes(raw).map(Some).ok_or_else(|| {
                GitOpError::Parse(ParseFailure::new(
                    "rev-parse --verify",
                    "object ID 아님",
                    &output.stdout,
                ))
            })
        }
        Some(1) => Ok(None),
        _ => Err(GitOpError::Git(failure_of(output))),
    }
}

/// 현재 HEAD의 commit ID. unborn이면 None이며 replace/lazy fetch 정책은 runner를 따릅니다.
pub fn head_commit(git: &GatedGitRunner, worktree: &Path) -> Result<Option<ObjectId>, GitOpError> {
    verify_rev(git, worktree, "HEAD^{commit}")
}

/// Head·Commit·Tree 원천을 tree ID로 해석합니다.
pub fn resolve_tree(
    git: &GatedGitRunner,
    worktree: &Path,
    source: &SnapshotSource,
) -> Result<ResolvedTree, SnapshotError> {
    let not_found = || SnapshotError::ObjectNotFound {
        source: source.clone(),
    };
    let commit = match source {
        SnapshotSource::Head => match head_commit(git, worktree)? {
            Some(commit) => commit,
            None => return Ok(ResolvedTree::Unborn),
        },
        SnapshotSource::Commit(oid) => {
            let peeled = verify_rev(git, worktree, &format!("{oid}^{{commit}}"))?;
            if peeled.as_ref() != Some(oid) {
                return Err(not_found());
            }
            oid.clone()
        }
        SnapshotSource::Tree(oid) => {
            let peeled = verify_rev(git, worktree, &format!("{oid}^{{tree}}"))?;
            if peeled.as_ref() != Some(oid) {
                return Err(not_found());
            }
            return Ok(ResolvedTree::Tree {
                commit: None,
                tree: oid.clone(),
            });
        }
        SnapshotSource::Index | SnapshotSource::WorkingTree => {
            return Err(SnapshotError::WrongSourceKind {
                expected: SnapshotSourceKind::GitTree,
                source: source.clone(),
            })
        }
    };
    let tree = verify_rev(git, worktree, &format!("{commit}^{{tree}}"))?.ok_or_else(not_found)?;
    Ok(ResolvedTree::Tree {
        commit: Some(commit),
        tree,
    })
}

/// mode에 맞는 object 종류.
fn expected_kind(mode: FileMode) -> Option<ObjectKind> {
    match mode.kind()? {
        FileModeKind::Regular | FileModeKind::Executable | FileModeKind::Symlink => {
            Some(ObjectKind::Blob)
        }
        FileModeKind::Gitlink => Some(ObjectKind::Commit),
        FileModeKind::Tree => Some(ObjectKind::Tree),
        FileModeKind::Absent => None,
    }
}

/// `git ls-tree -r -z` 출력을 해석합니다.
pub fn parse_ls_tree(stdout: &[u8]) -> Result<Vec<SnapshotEntry>, ParseFailure> {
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
        let (Some(mode), Some(kind), Some(oid), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return Err(bad("필드 수가 3개가 아님"));
        };
        let mode = FileMode::from_octal_bytes(mode).ok_or_else(|| bad("잘못된 mode"))?;
        let kind = ObjectKind::from_name(kind).ok_or_else(|| bad("잘못된 object 종류"))?;
        let oid = ObjectId::from_hex_bytes(oid).ok_or_else(|| bad("잘못된 object ID"))?;
        if expected_kind(mode) != Some(kind) {
            return Err(bad("mode와 object 종류 불일치"));
        }
        entries.push(SnapshotEntry {
            path: GitPath::from_bytes(path),
            mode,
            oid,
        });
    }
    Ok(entries)
}

/// tree의 전체 파일 목록을 읽습니다(`git ls-tree -r -z --full-tree <tree>`).
pub fn read_tree_entries(
    git: &GatedGitRunner,
    worktree: &Path,
    tree: &ObjectId,
) -> Result<Vec<SnapshotEntry>, GitOpError> {
    let output = run_ok(
        git,
        worktree,
        &argv(["ls-tree", "-r", "-z", "--full-tree", tree.as_str()]),
    )?;
    Ok(parse_ls_tree(&output.stdout)?)
}

/// Head·Commit·Tree 원천의 snapshot을 읽습니다(unborn HEAD는 빈 목록).
pub fn read_tree_snapshot(
    git: &GatedGitRunner,
    worktree: &Path,
    source: &SnapshotSource,
) -> Result<TreeSnapshot, SnapshotError> {
    let resolved = resolve_tree(git, worktree, source)?;
    let entries = match &resolved {
        ResolvedTree::Unborn => Vec::new(),
        ResolvedTree::Tree { tree, .. } => read_tree_entries(git, worktree, tree)?,
    };
    Ok(TreeSnapshot {
        source: source.clone(),
        resolved,
        entries,
    })
}
