//! Source A·B·Base snapshot materialize (XXIII.1.3).
//!
//! 해석한 source([`ResolvedSource`])를 SnapshotProvider(XIV.2.4~XIV.2.7)로 읽어 **새 임시 디렉터리**에
//! materialize합니다. 원본 worktree·index·ref·object database를 바꾸지 않습니다.
//!
//! | snapshot 원천 | 읽기 | 내용 지문(`entries`) |
//! |---|---|---|
//! | commit·tree | `ls-tree` + `cat-file --batch`(XIV.2.4·XIV.2.6) | Git tree의 path·mode·blob ID |
//! | index | `ls-files --stage`(XIV.2.5) + `cat-file --batch` | index stage 0의 path·mode·blob ID |
//! | 작업 트리 | `ls-files` 목록 + 디스크 읽기(XIV.2.7, symlink 비추적) | `hash-object --no-filters`로 계산한 blob ID |
//!
//! - 쓰기 전용 명령을 쓰지 않습니다. `git status`(index stat 갱신)·`hash-object -w`(object 쓰기)를 실행하지
//!   않으며, 작업 트리 hash는 `-w` 없이 계산합니다.
//! - 출력 디렉터리(`parent`)가 source worktree 안이면 그 worktree를 바꾸게 되므로 거부합니다.
//! - unmerged index는 materialize하지 않습니다(Semantic Conflict 경로 사용).
//! - Base는 [`ComparisonMode::ThreeWay`]일 때만 만듭니다(criss-cross·2-way는 `None`).
//! - `entries`는 materialize한 내용의 지문이며 이후 source 변경 검사(XXIII.3.4)의 기준입니다.

use std::path::{Path, PathBuf};

use super::base::{comparison_mode, ComparisonMode};
use super::source::{ResolvedSource, SourceRef};
use crate::decode::GitPath;
use crate::object::{FileMode, FileModeKind, ObjectId};
use crate::ops::{run_ok_with_input, GitOpError, ParseFailure};
use crate::runner::argv;
use crate::snapshot::materialize::{create_unique_root, materialize_with};
use crate::snapshot::working_tree::{
    list_working_tree_files, read_working_tree_file, WorkingTreeFile, WorkingTreeFileKind,
};
use crate::snapshot::{
    materialize_snapshot, read_index_snapshot, read_tree_snapshot, MaterializeError,
    MaterializedSnapshot, SnapshotEntry, SnapshotError, SnapshotSource,
};
use crate::trust::GatedGitRunner;

/// materialize한 source 하나.
#[derive(Debug)]
pub struct SourceSnapshot {
    /// 해석된 source.
    pub resolved: ResolvedSource,
    /// 내용 지문(path·mode·blob ID).
    pub entries: Vec<SnapshotEntry>,
    /// materialize하지 않은 항목(submodule gitlink, 작업 트리의 디렉터리·특수 파일).
    pub skipped: Vec<GitPath>,
    /// 임시 프로젝트 디렉터리(drop 시 삭제).
    pub materialized: MaterializedSnapshot,
}

/// Source A·B와 Base snapshot.
#[derive(Debug)]
pub struct ComposerSnapshots {
    /// 비교 방식(XXIII.1.2).
    pub mode: ComparisonMode,
    /// Source A.
    pub a: SourceSnapshot,
    /// Source B.
    pub b: SourceSnapshot,
    /// Base(3-way일 때만).
    pub base: Option<SourceSnapshot>,
}

/// snapshot materialize 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposerSnapshotError {
    /// 출력 디렉터리가 source worktree 안(원본 변경 방지, 아무것도 만들지 않음).
    ParentInsideWorktree {
        /// 출력 디렉터리.
        parent: PathBuf,
        /// 겹치는 worktree.
        worktree: PathBuf,
    },
    /// 출력 디렉터리를 확인할 수 없음.
    InvalidParent(std::io::ErrorKind),
    /// index에 unmerged 항목이 있음.
    UnmergedIndex {
        /// worktree root.
        worktree: PathBuf,
    },
    /// 작업 트리 파일 읽기 실패.
    Read {
        /// 경로.
        path: GitPath,
        /// io 오류 종류.
        kind: std::io::ErrorKind,
    },
    /// snapshot provider 실패.
    Snapshot(SnapshotError),
    /// materialize 실패.
    Materialize(MaterializeError),
    /// Git 실행·해석 실패.
    Op(GitOpError),
}

impl std::fmt::Display for ComposerSnapshotError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ComposerSnapshotError::ParentInsideWorktree { parent, worktree } => write!(
                f,
                "snapshot 출력 위치 {}가 worktree {} 안에 있습니다",
                parent.display(),
                worktree.display()
            ),
            ComposerSnapshotError::InvalidParent(kind) => {
                write!(f, "snapshot 출력 위치를 확인할 수 없음: {kind:?}")
            }
            ComposerSnapshotError::UnmergedIndex { worktree } => {
                write!(
                    f,
                    "unmerged index는 snapshot으로 읽지 않습니다: {}",
                    worktree.display()
                )
            }
            ComposerSnapshotError::Read { path, kind } => {
                write!(
                    f,
                    "작업 트리 파일 읽기 실패 {:?}: {kind:?}",
                    path.text().display()
                )
            }
            ComposerSnapshotError::Snapshot(e) => write!(f, "{e}"),
            ComposerSnapshotError::Materialize(e) => write!(f, "{e}"),
            ComposerSnapshotError::Op(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ComposerSnapshotError {}

impl From<SnapshotError> for ComposerSnapshotError {
    fn from(e: SnapshotError) -> ComposerSnapshotError {
        ComposerSnapshotError::Snapshot(e)
    }
}

impl From<MaterializeError> for ComposerSnapshotError {
    fn from(e: MaterializeError) -> ComposerSnapshotError {
        ComposerSnapshotError::Materialize(e)
    }
}

impl From<GitOpError> for ComposerSnapshotError {
    fn from(e: GitOpError) -> ComposerSnapshotError {
        ComposerSnapshotError::Op(e)
    }
}

/// `parent`가 어떤 worktree 안에도 있지 않은지 확인합니다(실경로 비교).
fn check_parent(parent: &Path, worktrees: &[&Path]) -> Result<(), ComposerSnapshotError> {
    // hash 입력은 줄 단위 경로이므로 개행이 든 출력 위치는 받지 않습니다.
    if parent.as_os_str().as_encoded_bytes().contains(&b'\n') {
        return Err(ComposerSnapshotError::InvalidParent(
            std::io::ErrorKind::InvalidInput,
        ));
    }
    let parent_real = std::fs::canonicalize(parent)
        .map_err(|e| ComposerSnapshotError::InvalidParent(e.kind()))?;
    for worktree in worktrees {
        let real = std::fs::canonicalize(worktree)
            .map_err(|e| ComposerSnapshotError::InvalidParent(e.kind()))?;
        if parent_real.starts_with(&real) {
            return Err(ComposerSnapshotError::ParentInsideWorktree {
                parent: parent.to_path_buf(),
                worktree: worktree.to_path_buf(),
            });
        }
    }
    Ok(())
}

/// 임시 디렉터리(drop 시 삭제).
struct ScratchDir(PathBuf);

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn mode_of(kind: WorkingTreeFileKind) -> (FileMode, FileModeKind) {
    match kind {
        WorkingTreeFileKind::Regular => (FileMode::REGULAR, FileModeKind::Regular),
        WorkingTreeFileKind::Executable => (FileMode::EXECUTABLE, FileModeKind::Executable),
        WorkingTreeFileKind::Symlink => (FileMode::SYMLINK, FileModeKind::Symlink),
    }
}

/// `git hash-object --no-filters --stdin-paths` 출력(줄마다 ID)을 해석합니다.
fn parse_hashes(stdout: &[u8], expected: usize) -> Result<Vec<ObjectId>, ParseFailure> {
    const COMMAND: &str = "hash-object --stdin-paths";
    let mut out = Vec::with_capacity(expected);
    if expected > 0 {
        let body = stdout
            .strip_suffix(b"\n")
            .ok_or_else(|| ParseFailure::new(COMMAND, "LF로 끝나지 않음", stdout))?;
        for line in body.split(|b| *b == b'\n') {
            out.push(
                ObjectId::from_hex_bytes(line)
                    .ok_or_else(|| ParseFailure::new(COMMAND, "object ID 아님", line))?,
            );
        }
    }
    if out.len() != expected {
        return Err(ParseFailure::new(COMMAND, "ID 수가 요청과 다름", stdout));
    }
    Ok(out)
}

/// 작업 트리 source를 materialize하고 blob ID를 계산합니다(object database 쓰기 없음).
fn materialize_working_tree(
    git: &GatedGitRunner,
    worktree: &Path,
    parent: &Path,
) -> Result<(Vec<SnapshotEntry>, Vec<GitPath>, MaterializedSnapshot), ComposerSnapshotError> {
    let listing = list_working_tree_files(git, worktree)?;
    let kinds: Vec<(GitPath, FileModeKind)> = listing
        .files
        .iter()
        .map(|f| (f.path.clone(), mode_of(f.kind).1))
        .collect();
    // 한 번 읽은 바이트를 materialize 사본과 hash용 번호 파일에 같이 씁니다(경로 이름과 무관한 hash 입력).
    let scratch = ScratchDir(create_unique_root(parent)?);
    let by_index: &[WorkingTreeFile] = &listing.files;
    let mut read_failure: Option<(GitPath, std::io::ErrorKind)> = None;
    let materialized = materialize_with(&kinds, parent, |index, path, _| {
        let file = by_index.get(index).ok_or(MaterializeError::Io {
            path: Some(path.clone()),
            kind: std::io::ErrorKind::InvalidInput,
        })?;
        let bytes = read_working_tree_file(worktree, file).map_err(|kind| {
            read_failure = Some((path.clone(), kind));
            MaterializeError::Io {
                path: Some(path.clone()),
                kind,
            }
        })?;
        std::fs::write(scratch.0.join(index.to_string()), &bytes).map_err(|e| {
            MaterializeError::Io {
                path: Some(path.clone()),
                kind: e.kind(),
            }
        })?;
        Ok(bytes)
    });
    let materialized = match (materialized, read_failure) {
        (Ok(m), _) => m,
        (Err(_), Some((path, kind))) => return Err(ComposerSnapshotError::Read { path, kind }),
        (Err(e), None) => return Err(ComposerSnapshotError::Materialize(e)),
    };

    let mut entries = Vec::with_capacity(listing.files.len());
    if !listing.files.is_empty() {
        let mut input = Vec::new();
        for index in 0..listing.files.len() {
            input.extend_from_slice(
                scratch
                    .0
                    .join(index.to_string())
                    .as_os_str()
                    .as_encoded_bytes(),
            );
            input.push(b'\n');
        }
        let output = run_ok_with_input(
            git,
            worktree,
            &argv(["hash-object", "--no-filters", "--stdin-paths"]),
            &input,
        )?;
        let oids = parse_hashes(&output.stdout, listing.files.len()).map_err(GitOpError::Parse)?;
        for (file, oid) in listing.files.iter().zip(oids) {
            entries.push(SnapshotEntry {
                path: file.path.clone(),
                mode: mode_of(file.kind).0,
                oid,
            });
        }
    }
    Ok((entries, listing.skipped, materialized))
}

/// source 하나를 `parent` 아래 새 임시 디렉터리에 materialize합니다.
pub fn materialize_source(
    git: &GatedGitRunner,
    source: &ResolvedSource,
    parent: &Path,
) -> Result<SourceSnapshot, ComposerSnapshotError> {
    check_parent(parent, &[&source.worktree])?;
    let worktree = &source.worktree;
    let (entries, skipped, materialized) = match &source.snapshot {
        SnapshotSource::WorkingTree => materialize_working_tree(git, worktree, parent)?,
        SnapshotSource::Index => {
            let index = read_index_snapshot(git, worktree)?;
            if index.has_conflicts() {
                return Err(ComposerSnapshotError::UnmergedIndex {
                    worktree: worktree.clone(),
                });
            }
            let materialized = materialize_snapshot(git, worktree, &index.entries, parent)?;
            let skipped = materialized.skipped_gitlinks().to_vec();
            (index.entries, skipped, materialized)
        }
        tree_source => {
            let tree = read_tree_snapshot(git, worktree, tree_source)?;
            let materialized = materialize_snapshot(git, worktree, &tree.entries, parent)?;
            let skipped = materialized.skipped_gitlinks().to_vec();
            (tree.entries, skipped, materialized)
        }
    };
    Ok(SourceSnapshot {
        resolved: source.clone(),
        entries,
        skipped,
        materialized,
    })
}

/// Source A·B와 (3-way면) Base를 materialize합니다. `current_worktree`는 Merge Composer를 연 worktree
/// root이며 merge-base 실행과 Base 읽기에 씁니다.
pub fn materialize_sources(
    git: &GatedGitRunner,
    current_worktree: &Path,
    a: &ResolvedSource,
    b: &ResolvedSource,
    parent: &Path,
) -> Result<ComposerSnapshots, ComposerSnapshotError> {
    check_parent(parent, &[current_worktree, &a.worktree, &b.worktree])?;
    let mode = comparison_mode(git, current_worktree, a, b)?;
    let base_source = mode.base().map(|oid| ResolvedSource {
        source: SourceRef::Commit(oid.clone()),
        worktree: current_worktree.to_path_buf(),
        snapshot: SnapshotSource::Commit(oid.clone()),
        commit: Some(oid.clone()),
    });
    let a = materialize_source(git, a, parent)?;
    let b = materialize_source(git, b, parent)?;
    let base = match &base_source {
        Some(source) => Some(materialize_source(git, source, parent)?),
        None => None,
    };
    Ok(ComposerSnapshots { mode, a, b, base })
}
