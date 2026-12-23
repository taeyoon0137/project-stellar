//! Git worktree 목록 (XXVI.3.1~).
//!
//! `git worktree list --porcelain -z`(Git 2.36+)를 해석합니다. 속성 줄은 NUL로 끝나고 worktree 레코드는
//! 빈 줄(연속 NUL)로 구분됩니다. 속성: `worktree <path>`, `HEAD <oid>`, `branch <ref>`, `detached`,
//! `bare`, `locked [<reason>]`, `prunable [<reason>]`. 첫 레코드가 주 worktree입니다. 경로는 원시 바이트로
//! 보존하고, 모르는 속성은 Git 문서대로 무시하되 보존합니다.

use std::path::{Path, PathBuf};

use crate::decode::path_from_git_bytes;
use crate::object::ObjectId;
use crate::ops::{run_ok, GitOpError, ParseFailure};
use crate::runner::argv;
use crate::trust::GatedGitRunner;

/// lock·prunable 표시(이유는 선택).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Annotation {
    /// 표시 없음.
    No,
    /// 표시 있음(이유가 있으면 텍스트).
    Yes {
        /// 이유.
        reason: Option<String>,
    },
}

impl Annotation {
    /// 표시가 있는지.
    pub fn is_set(&self) -> bool {
        matches!(self, Annotation::Yes { .. })
    }
}

/// worktree 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeEntry {
    /// worktree 경로.
    pub path: PathBuf,
    /// 주 worktree인지(목록 첫 항목).
    pub is_main: bool,
    /// HEAD commit(bare·unborn이면 `None`).
    pub head: Option<ObjectId>,
    /// branch ref(`refs/heads/...`).
    pub branch: Option<String>,
    /// detached HEAD.
    pub detached: bool,
    /// bare 저장소.
    pub bare: bool,
    /// lock 상태.
    pub locked: Annotation,
    /// prune 대상 여부.
    pub prunable: Annotation,
    /// 해석하지 않은 속성 원문.
    pub unknown: Vec<String>,
}

const COMMAND: &str = "worktree list --porcelain -z";

fn annotation(rest: Option<&str>) -> Annotation {
    Annotation::Yes {
        reason: rest.filter(|r| !r.is_empty()).map(str::to_string),
    }
}

/// `git worktree list --porcelain -z` 출력을 해석합니다.
pub fn parse_worktree_list(stdout: &[u8]) -> Result<Vec<WorktreeEntry>, ParseFailure> {
    if stdout.is_empty() {
        return Ok(Vec::new());
    }
    if !stdout.ends_with(b"\0\0") {
        return Err(ParseFailure::new(
            COMMAND,
            "레코드가 빈 줄로 끝나지 않음",
            stdout,
        ));
    }
    let body = &stdout[..stdout.len() - 2];
    let mut out = Vec::new();
    for record in body
        .split(|b| *b == 0)
        .collect::<Vec<_>>()
        .split(|l| l.is_empty())
    {
        let bad = |d: &str| ParseFailure::new(COMMAND, d, record.concat().as_slice());
        let (first, rest) = record.split_first().ok_or_else(|| bad("빈 레코드"))?;
        let path = first
            .strip_prefix(b"worktree ")
            .filter(|p| !p.is_empty())
            .and_then(path_from_git_bytes)
            .ok_or_else(|| bad("worktree 줄 없음"))?;
        let mut entry = WorktreeEntry {
            path,
            is_main: out.is_empty(),
            head: None,
            branch: None,
            detached: false,
            bare: false,
            locked: Annotation::No,
            prunable: Annotation::No,
            unknown: Vec::new(),
        };
        for line in rest {
            let text = String::from_utf8_lossy(line);
            let (key, value) = match text.split_once(' ') {
                Some((k, v)) => (k, Some(v)),
                None => (text.as_ref(), None),
            };
            match (key, value) {
                ("HEAD", Some(oid)) => {
                    entry.head = Some(ObjectId::parse(oid).ok_or_else(|| bad("잘못된 HEAD"))?)
                }
                ("branch", Some(r)) if r.starts_with("refs/") => entry.branch = Some(r.to_string()),
                ("detached", None) => entry.detached = true,
                ("bare", None) => entry.bare = true,
                ("locked", reason) => entry.locked = annotation(reason),
                ("prunable", reason) => entry.prunable = annotation(reason),
                ("worktree", _) => return Err(bad("레코드 안의 두 번째 worktree 줄")),
                _ => entry.unknown.push(text.into_owned()),
            }
        }
        out.push(entry);
    }
    Ok(out)
}

/// worktree 목록을 읽습니다(trust gate 적용, 읽기 전용).
pub fn list_worktrees(git: &GatedGitRunner, cwd: &Path) -> Result<Vec<WorktreeEntry>, GitOpError> {
    let out = run_ok(git, cwd, &argv(["worktree", "list", "--porcelain", "-z"]))?;
    Ok(parse_worktree_list(&out.stdout)?)
}
