//! reset/restore — 파괴 수준별 확인과 명령 미리보기 (XXVI.2.3).
//!
//! reset·restore는 모두 [`CommandPlan`]으로 먼저 만들어 미리보기(`git reset --hard HEAD~1` 등)와 파괴 수준을
//! 보여 주고, 사용자 확인([`Confirmation`]) 없이는 실행하지 않습니다(프로세스 생성 0).
//!
//! | 명령 | 수준 | 이유 |
//! |---|---|---|
//! | `reset --soft <target>` | [`DestructiveLevel::DiscardsRefs`] | branch를 옮김(이후 commit은 reflog로만 복구) |
//! | `reset --mixed <target>` | [`DestructiveLevel::DiscardsRefs`] | branch 이동 + staging 내용 폐기 |
//! | `reset --hard <target>` | [`DestructiveLevel::DiscardsWork`] | 커밋되지 않은 작업 트리·index 변경 폐기 |
//! | `restore --staged <paths>` | [`DestructiveLevel::DiscardsRefs`] | staged 내용 폐기(작업 트리 유지) |
//! | `restore --worktree <paths>` | [`DestructiveLevel::DiscardsWork`] | 작업 트리 변경 폐기 |
//!
//! 대상(target·source)은 `HEAD`, `HEAD~<n>`, `HEAD^`, 안전한 ref 이름, object ID만 받습니다. 경로는
//! `:(literal)` pathspec으로 넘겨 glob로 해석되지 않게 합니다.

use std::ffi::OsString;

use super::{CommandPlan, DestructiveLevel, PlanError};
use crate::decode::GitPath;
use crate::object::ObjectId;
use crate::refname::is_valid_ref_body;
use crate::runner::argv;

/// reset 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResetMode {
    /// `--soft`.
    Soft,
    /// `--mixed`.
    Mixed,
    /// `--hard`.
    Hard,
}

impl ResetMode {
    fn flag(self) -> &'static str {
        match self {
            ResetMode::Soft => "--soft",
            ResetMode::Mixed => "--mixed",
            ResetMode::Hard => "--hard",
        }
    }

    /// 파괴 수준.
    pub fn level(self) -> DestructiveLevel {
        match self {
            ResetMode::Soft | ResetMode::Mixed => DestructiveLevel::DiscardsRefs,
            ResetMode::Hard => DestructiveLevel::DiscardsWork,
        }
    }
}

/// reset·restore 대상 revision을 검증합니다.
pub fn is_valid_target(rev: &str) -> bool {
    if rev == "HEAD" || rev == "HEAD^" || ObjectId::parse(rev).is_some() {
        return true;
    }
    if let Some(n) = rev.strip_prefix("HEAD~") {
        return !n.is_empty() && n.len() <= 6 && n.bytes().all(|b| b.is_ascii_digit());
    }
    is_valid_ref_body(rev)
}

/// reset 계획을 만듭니다.
pub fn plan_reset(mode: ResetMode, target: &str) -> Result<CommandPlan, PlanError> {
    if !is_valid_target(target) {
        return Err(PlanError::InvalidInput("reset 대상"));
    }
    Ok(CommandPlan::new(
        argv(["reset", "-q", mode.flag(), target, "--"]),
        mode.level(),
    ))
}

/// restore 범위.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RestoreScope {
    /// index만(unstage).
    Staged,
    /// 작업 트리만.
    Worktree,
    /// index와 작업 트리 모두.
    Both,
}

#[cfg(unix)]
fn literal_pathspec(path: &GitPath) -> OsString {
    use std::os::unix::ffi::OsStrExt;
    let mut bytes = b":(literal)".to_vec();
    bytes.extend_from_slice(path.as_bytes());
    std::ffi::OsStr::from_bytes(&bytes).to_os_string()
}

#[cfg(not(unix))]
fn literal_pathspec(path: &GitPath) -> OsString {
    OsString::from(format!(":(literal){}", path.text().display()))
}

/// restore 계획을 만듭니다(`source`가 없으면 Git 기본: staged는 HEAD, worktree는 index).
pub fn plan_restore(
    paths: &[GitPath],
    scope: RestoreScope,
    source: Option<&str>,
) -> Result<CommandPlan, PlanError> {
    if paths.is_empty()
        || paths
            .iter()
            .any(|p| p.as_bytes().is_empty() || p.as_bytes().contains(&0))
    {
        return Err(PlanError::InvalidInput("restore 경로"));
    }
    let mut args = argv(["restore"]);
    let level = match scope {
        RestoreScope::Staged => {
            args.extend(argv(["--staged"]));
            DestructiveLevel::DiscardsRefs
        }
        RestoreScope::Worktree => {
            args.extend(argv(["--worktree"]));
            DestructiveLevel::DiscardsWork
        }
        RestoreScope::Both => {
            args.extend(argv(["--staged", "--worktree"]));
            DestructiveLevel::DiscardsWork
        }
    };
    if let Some(source) = source {
        if !is_valid_target(source) {
            return Err(PlanError::InvalidInput("restore source"));
        }
        args.push(OsString::from(format!("--source={source}")));
    }
    args.push(OsString::from("--"));
    args.extend(paths.iter().map(literal_pathspec));
    Ok(CommandPlan::new(args, level))
}
