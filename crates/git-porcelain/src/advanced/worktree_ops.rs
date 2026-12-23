//! worktree add/remove/move/lock/unlock/prune/repair (XXVI.3.2).
//!
//! 모든 연산은 시스템 Git `git worktree <sub>`를 [`CommandPlan`]으로 실행합니다. Git의 일반 worktree 동작을
//! 그대로 쓰며 `.git` 내부 파일을 직접 고치지 않습니다.
//!
//! | 연산 | 명령 | 수준 |
//! |---|---|---|
//! | add | `worktree add [-b <new> \| --detach] -- <path> [<commit-ish>]` | Safe |
//! | remove | `worktree remove -- <worktree>`(**force 없음**) | [`DestructiveLevel::DiscardsWork`](ignore된 파일과 디렉터리를 지움) |
//! | move | `worktree move -- <worktree> <new-path>` | Safe |
//! | lock | `worktree lock [--reason <r>] -- <worktree>` | Safe |
//! | unlock | `worktree unlock -- <worktree>` | Safe |
//! | prune | `worktree prune` | [`DestructiveLevel::DiscardsRefs`](사라진 worktree 관리 정보 삭제) |
//! | repair | `worktree repair [<path>...]` | Safe |
//!
//! `remove`는 변경·untracked 파일이 있으면 Git이 거부하고, Stellar는 `--force`를 제공하지 않습니다(XXVI.3.4).
//! `prune`은 먼저 [`preview_prune`](`--dry-run --verbose`)로 지울 대상을 보여 줄 수 있습니다.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::{CommandPlan, DestructiveLevel, PlanError};
use crate::object::ObjectId;
use crate::ops::{run_ok, GitOpError};
use crate::refname::is_valid_ref_body;
use crate::runner::argv;
use crate::trust::GatedGitRunner;

/// 새 worktree가 checkout할 대상.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddTarget {
    /// 새 branch를 만들어 checkout(`-b <name> [<start>]`).
    NewBranch {
        /// 새 branch 이름.
        name: String,
        /// 시작 지점(없으면 HEAD).
        start: Option<String>,
    },
    /// 기존 branch checkout.
    ExistingBranch(String),
    /// detached HEAD(`--detach <commit-ish>`).
    Detached(String),
}

fn path_arg(path: &Path) -> Result<OsString, PlanError> {
    if path.as_os_str().is_empty() {
        return Err(PlanError::InvalidInput("worktree 경로"));
    }
    Ok(path.as_os_str().to_os_string())
}

fn rev_ok(rev: &str) -> bool {
    rev == "HEAD" || is_valid_ref_body(rev) || ObjectId::parse(rev).is_some()
}

/// worktree add 계획.
pub fn plan_add(path: &Path, target: &AddTarget) -> Result<CommandPlan, PlanError> {
    let mut args = argv(["worktree", "add"]);
    let mut tail: Vec<OsString> = Vec::new();
    match target {
        AddTarget::NewBranch { name, start } => {
            if !is_valid_ref_body(name) {
                return Err(PlanError::InvalidInput("branch 이름"));
            }
            args.extend(argv(["-b", name.as_str()]));
            if let Some(start) = start {
                if !rev_ok(start) {
                    return Err(PlanError::InvalidInput("시작 지점"));
                }
                tail.push(OsString::from(start));
            }
        }
        AddTarget::ExistingBranch(name) => {
            if !is_valid_ref_body(name) {
                return Err(PlanError::InvalidInput("branch 이름"));
            }
            tail.push(OsString::from(name));
        }
        AddTarget::Detached(rev) => {
            if !rev_ok(rev) {
                return Err(PlanError::InvalidInput("commit"));
            }
            args.extend(argv(["--detach"]));
            tail.push(OsString::from(rev));
        }
    }
    args.push(OsString::from("--"));
    args.push(path_arg(path)?);
    args.extend(tail);
    Ok(CommandPlan::new(args, DestructiveLevel::Safe))
}

/// worktree remove 계획(force 없음, 확인 필요).
pub fn plan_remove(worktree: &Path) -> Result<CommandPlan, PlanError> {
    let mut args = argv(["worktree", "remove", "--"]);
    args.push(path_arg(worktree)?);
    Ok(CommandPlan::new(args, DestructiveLevel::DiscardsWork))
}

/// worktree move 계획.
pub fn plan_move(worktree: &Path, new_path: &Path) -> Result<CommandPlan, PlanError> {
    let mut args = argv(["worktree", "move", "--"]);
    args.push(path_arg(worktree)?);
    args.push(path_arg(new_path)?);
    Ok(CommandPlan::new(args, DestructiveLevel::Safe))
}

/// worktree lock 계획.
pub fn plan_lock(worktree: &Path, reason: Option<&str>) -> Result<CommandPlan, PlanError> {
    let mut args = argv(["worktree", "lock"]);
    if let Some(reason) = reason {
        if reason.contains('\0') || reason.contains('\n') {
            return Err(PlanError::InvalidInput("lock 이유"));
        }
        args.extend(argv(["--reason", reason]));
    }
    args.push(OsString::from("--"));
    args.push(path_arg(worktree)?);
    Ok(CommandPlan::new(args, DestructiveLevel::Safe))
}

/// worktree unlock 계획.
pub fn plan_unlock(worktree: &Path) -> Result<CommandPlan, PlanError> {
    let mut args = argv(["worktree", "unlock", "--"]);
    args.push(path_arg(worktree)?);
    Ok(CommandPlan::new(args, DestructiveLevel::Safe))
}

/// worktree prune 계획(확인 필요).
pub fn plan_prune() -> CommandPlan {
    CommandPlan::new(argv(["worktree", "prune"]), DestructiveLevel::DiscardsRefs)
}

/// worktree repair 계획(경로가 없으면 현재 저장소의 모든 worktree).
pub fn plan_repair(paths: &[PathBuf]) -> Result<CommandPlan, PlanError> {
    let mut args = argv(["worktree", "repair"]);
    if !paths.is_empty() {
        args.push(OsString::from("--"));
        for p in paths {
            args.push(path_arg(p)?);
        }
    }
    Ok(CommandPlan::new(args, DestructiveLevel::Safe))
}

/// worktree 제거 실패(XXVI.3.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoveError {
    /// 확인 필요·입력 오류·실행 실패.
    Plan(PlanError),
    /// Git이 제거를 거부함(변경·untracked 파일, lock 등). Git 메시지를 그대로 보여 주며 force는 제공하지 않습니다.
    RefusedByGit {
        /// 종료 코드.
        exit_code: Option<i32>,
        /// Git stderr(UTF-8 우선 표시 텍스트).
        message: String,
    },
}

impl std::fmt::Display for RemoveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RemoveError::Plan(e) => write!(f, "{e}"),
            RemoveError::RefusedByGit { message, .. } => {
                write!(f, "Git이 worktree 제거를 거부했습니다: {}", message.trim())
            }
        }
    }
}

impl std::error::Error for RemoveError {}

/// [`plan_remove`]가 만드는 모양(`worktree remove -- <path>`)과 **정확히** 같은지(allowlist).
///
/// Git parse-options는 모호하지 않은 long option 약어(`--forc`)와 반복 short flag(`-ff`)도
/// `--force`로 받아들이므로, force 플래그 이름을 찾는 denylist로는 막을 수 없습니다. 그래서 argv
/// 전체가 허용 모양과 일치할 때만 실행합니다. `--` 뒤의 경로는 option으로 해석되지 않습니다.
fn is_plain_remove(plan: &CommandPlan) -> bool {
    matches!(
        plan.args(),
        [worktree, remove, separator, path]
            if worktree == "worktree"
                && remove == "remove"
                && separator == "--"
                && !path.is_empty()
    )
}

/// 확인된 remove plan을 실행합니다. Git이 거부하면 그 결과를 [`RemoveError::RefusedByGit`]로 그대로 돌려줍니다.
///
/// 이 API에는 force 경로가 없습니다. untracked·변경 파일이 있는 worktree는 사용자가 직접 정리한 뒤 다시
/// 시도하거나 외부 터미널에서 Git을 사용합니다.
pub fn remove_worktree(
    git: &GatedGitRunner,
    cwd: &Path,
    plan: &CommandPlan,
    confirmation: Option<&super::Confirmation>,
) -> Result<(), RemoveError> {
    if !is_plain_remove(plan) {
        return Err(RemoveError::Plan(PlanError::InvalidInput(
            "remove plan 아님",
        )));
    }
    match super::execute_plan(git, cwd, plan, confirmation) {
        Ok(_) => Ok(()),
        Err(PlanError::Op(GitOpError::Git(failure))) => Err(RemoveError::RefusedByGit {
            exit_code: failure.exit_code,
            message: crate::decode::GitText::from_bytes(&failure.stderr)
                .display()
                .to_string(),
        }),
        Err(other) => Err(RemoveError::Plan(other)),
    }
}

/// prune이 지울 대상을 미리 봅니다(`git worktree prune --dry-run --verbose`, 변경 없음).
pub fn preview_prune(git: &GatedGitRunner, cwd: &Path) -> Result<Vec<String>, GitOpError> {
    let out = run_ok(
        git,
        cwd,
        &argv(["worktree", "prune", "--dry-run", "--verbose"]),
    )?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok(text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect())
}
