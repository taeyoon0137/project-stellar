//! 저장소 위치 판별 (XIV.1.2).
//!
//! worktree root, 개별 Git dir, common Git dir를 **`git rev-parse` 결과로만** 판별합니다.
//! `<root>/.git`이 Git dir라고 가정하거나 gitfile 내용을 직접 해석하지 않습니다(경로 추측 금지).
//!
//! - `--is-inside-work-tree`: worktree 내부인지(`true`/`false`). 실패하면 Git이 저장소로 인식하지
//!   못한 것입니다.
//! - `--show-toplevel`: worktree root.
//! - `--git-dir`: 이 worktree의 Git dir(linked worktree면 `<common>/worktrees/<name>`).
//! - `--git-common-dir`: 저장소 공통 Git dir.
//!
//! 경로 질의에는 `--path-format=absolute`를 붙여 Git이 절대·canonical 경로를 출력하게 합니다.
//! 네 질의와 index 경로는 `rev-parse` 한 번으로 묻습니다. 출력이 질의 수만큼의 줄이 아니면(실패, 개행을 포함한 경로)
//! 질의마다 따로 실행해 stdout 전체(끝의 개행 1개 제외)를 한 값으로 읽습니다. 그래서 개행을 포함한 경로도 그대로
//! 보존하고 실패 종류도 구분합니다. 모든 실행은 trust gate(XIV.1.1)를 거칩니다.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::command::{GitCommandFailure, GitCommandResult};
use crate::decode::path_from_git_bytes;
use crate::runner::argv;
use crate::trust::{GatedGitRunner, GatedRunError};

/// worktree 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreeKind {
    /// 주 worktree(Git dir == common Git dir).
    Main,
    /// `git worktree add`로 만든 linked worktree(Git dir != common Git dir).
    Linked,
}

/// worktree root의 `.git` 항목 구조(Git dir 위치 판별에는 쓰지 않는 관찰값).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DotGitEntry {
    /// `.git` 디렉터리.
    Directory,
    /// `.git` gitfile(linked worktree·submodule 등에서 Git dir를 가리키는 파일).
    GitFile,
    /// `.git`이 symlink.
    Symlink,
    /// `.git` 항목 없음.
    Missing,
}

/// `git rev-parse`로 판별한 저장소 위치.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryLocation {
    /// worktree root(`--show-toplevel`).
    pub worktree_root: PathBuf,
    /// 이 worktree의 Git dir(`--git-dir`).
    pub git_dir: PathBuf,
    /// 공통 Git dir(`--git-common-dir`).
    pub common_dir: PathBuf,
    /// worktree 종류(Git dir와 common Git dir 비교).
    pub kind: WorktreeKind,
    /// worktree root의 `.git` 항목 구조.
    pub dot_git: DotGitEntry,
}

/// 위치 판별 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocationError {
    /// trust gate 거부 또는 Git 실행 실패.
    Gate(GatedRunError),
    /// Git이 cwd를 저장소로 인식하지 못함(`--is-inside-work-tree` 비영 종료, stderr 보존).
    NotARepository(GitCommandFailure),
    /// 저장소이지만 worktree 내부가 아님(bare repo·Git dir 내부 등).
    NotInsideWorkTree,
    /// 경로 질의가 비영 종료.
    Git(GitCommandFailure),
    /// 질의 결과가 기대 형식이 아님(원시 출력 보존).
    UnexpectedOutput {
        /// 질의 플래그.
        query: &'static str,
        /// 원시 stdout.
        raw: Vec<u8>,
    },
}

impl std::fmt::Display for LocationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LocationError::Gate(e) => write!(f, "{e}"),
            LocationError::NotARepository(e) => write!(f, "Git 저장소로 인식되지 않음: {e}"),
            LocationError::NotInsideWorkTree => f.write_str("Git worktree 내부가 아닙니다"),
            LocationError::Git(e) => write!(f, "{e}"),
            LocationError::UnexpectedOutput { query, raw } => write!(
                f,
                "git rev-parse {query} 출력 형식 오류: {:?}",
                String::from_utf8_lossy(raw)
            ),
        }
    }
}

impl std::error::Error for LocationError {}

/// cwd가 속한 저장소의 worktree root·Git dir·common Git dir를 판별합니다.
pub fn locate_repository(
    git: &GatedGitRunner,
    cwd: &Path,
) -> Result<RepositoryLocation, LocationError> {
    if let Some(location) = locate_at_once(git, cwd)? {
        return Ok(location);
    }
    let inside = rev_parse(git, cwd, &["--is-inside-work-tree"]).map_err(|e| match e {
        LocationError::Git(failure) => LocationError::NotARepository(failure),
        other => other,
    })?;
    if !parse_bool_output("--is-inside-work-tree", &inside)? {
        return Err(LocationError::NotInsideWorkTree);
    }

    let worktree_root = worktree_root(git, cwd)?;
    let git_dir = query_path(git, cwd, "--git-dir")?;
    let common_dir = query_path(git, cwd, "--git-common-dir")?;

    Ok(location_of(worktree_root, git_dir, common_dir))
}

/// 한 번의 실행으로 위치를 읽고 index 경로를 실행기에 기록합니다. 출력을 줄로 나눌 수 없으면 `None`입니다.
fn locate_at_once(
    git: &GatedGitRunner,
    cwd: &Path,
) -> Result<Option<RepositoryLocation>, LocationError> {
    let output = git
        .run(
            &argv([
                "rev-parse",
                "--path-format=absolute",
                "--is-inside-work-tree",
                "--show-toplevel",
                "--git-dir",
                "--git-common-dir",
                "--git-path",
                "index",
            ]),
            cwd,
        )
        .map_err(LocationError::Gate)?;
    if !output.success() {
        return Ok(None);
    }
    let Some([b"true", root, git_dir, common_dir, index]) = output_lines::<5>(&output.stdout)
    else {
        return Ok(None);
    };
    let (Some(root), Some(git_dir), Some(common_dir), Some(index)) = (
        absolute_path(root),
        absolute_path(git_dir),
        absolute_path(common_dir),
        absolute_path(index),
    ) else {
        return Ok(None);
    };
    let runner = git.runner().map_err(LocationError::Gate)?;
    runner.index_cache().locate(runner, &root, index);
    Ok(Some(location_of(root, git_dir, common_dir)))
}

/// 정확히 `N`줄(각 줄이 LF로 끝남)인 출력의 줄. 값에 개행이 있으면 줄 수가 달라 `None`입니다.
pub(crate) fn output_lines<const N: usize>(stdout: &[u8]) -> Option<[&[u8]; N]> {
    let lines: Vec<&[u8]> = stdout.strip_suffix(b"\n")?.split(|b| *b == b'\n').collect();
    lines.try_into().ok()
}

/// 비어 있지 않은 절대 경로.
pub(crate) fn absolute_path(raw: &[u8]) -> Option<PathBuf> {
    path_from_git_bytes(raw).filter(|path| path.is_absolute())
}

fn location_of(
    worktree_root: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
) -> RepositoryLocation {
    // `--path-format=absolute`는 canonical 경로이므로 그대로 비교합니다.
    let kind = if git_dir == common_dir {
        WorktreeKind::Main
    } else {
        WorktreeKind::Linked
    };
    let dot_git = dot_git_entry(&worktree_root);
    RepositoryLocation {
        worktree_root,
        git_dir,
        common_dir,
        kind,
        dot_git,
    }
}

/// `git rev-parse <flags>`를 실행해 성공 stdout을 반환합니다.
fn rev_parse(git: &GatedGitRunner, cwd: &Path, flags: &[&str]) -> Result<Vec<u8>, LocationError> {
    let mut args: Vec<OsString> = argv(["rev-parse"]);
    args.extend(argv(flags));
    let output = git.run(&args, cwd).map_err(LocationError::Gate)?;
    let result = GitCommandResult::from(output)
        .require_success()
        .map_err(LocationError::Git)?;
    Ok(result.stdout().to_vec())
}

/// 현재 디렉터리가 속한 실제 작업 트리 최상위 경로. bare 또는 Git 디렉터리이면 실패합니다.
pub fn worktree_root(git: &GatedGitRunner, cwd: &Path) -> Result<PathBuf, LocationError> {
    query_path(git, cwd, "--show-toplevel")
}

/// 절대 경로 질의(`--path-format=absolute <query>`).
fn query_path(
    git: &GatedGitRunner,
    cwd: &Path,
    query: &'static str,
) -> Result<PathBuf, LocationError> {
    let raw = rev_parse(git, cwd, &["--path-format=absolute", query])?;
    parse_path_output(query, &raw)
}

/// 단일 값 출력에서 끝의 개행 1개만 제거합니다.
fn strip_one_newline(raw: &[u8]) -> &[u8] {
    raw.strip_suffix(b"\n").unwrap_or(raw)
}

/// `true`/`false` 출력을 해석합니다.
pub fn parse_bool_output(query: &'static str, raw: &[u8]) -> Result<bool, LocationError> {
    match strip_one_newline(raw) {
        b"true" => Ok(true),
        b"false" => Ok(false),
        _ => Err(LocationError::UnexpectedOutput {
            query,
            raw: raw.to_vec(),
        }),
    }
}

/// 경로 질의 출력을 절대 경로로 해석합니다. 비어 있거나 절대 경로가 아니면 오류입니다.
///
/// `--path-format`을 모르는 구버전 Git은 플래그를 그대로 출력하므로(`--path-format=...` 줄이
/// 섞임) 절대 경로 검사에서 걸러집니다.
pub fn parse_path_output(query: &'static str, raw: &[u8]) -> Result<PathBuf, LocationError> {
    let bytes = strip_one_newline(raw);
    let unexpected = || LocationError::UnexpectedOutput {
        query,
        raw: raw.to_vec(),
    };
    if bytes.is_empty() {
        return Err(unexpected());
    }
    let path = path_from_git_bytes(bytes).ok_or_else(unexpected)?;
    if !path.is_absolute() {
        return Err(unexpected());
    }
    Ok(path)
}

/// worktree root의 `.git` 항목 구조를 관찰합니다(symlink를 따르지 않음).
fn dot_git_entry(worktree_root: &Path) -> DotGitEntry {
    match std::fs::symlink_metadata(worktree_root.join(".git")) {
        Ok(meta) if meta.file_type().is_symlink() => DotGitEntry::Symlink,
        Ok(meta) if meta.is_dir() => DotGitEntry::Directory,
        Ok(meta) if meta.is_file() => DotGitEntry::GitFile,
        _ => DotGitEntry::Missing,
    }
}
