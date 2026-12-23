//! stash list/create/apply/pop/drop (XXVI.2.1).
//!
//! - 목록: `git stash list --format=%gd%x00%H%x00%gs`(selector·commit·subject, 줄 단위 + NUL 필드).
//! - 만들기: `git stash push [--include-untracked] [-m <message>]`. message는 argv로 넘기며(shell 없음) NUL은 거부합니다.
//! - 적용: `git stash apply <stash@{n}>`(stash 유지), `git stash pop <stash@{n}>`(적용 성공 시에만 Git이 제거).
//!   conflict·작업 트리 충돌은 Git 결과를 그대로 돌려줍니다.
//! - 삭제: `git stash drop <stash@{n}>`은 [`DestructiveLevel::DiscardsRefs`](reflog·dangling commit으로만
//!   복구 가능)이라 사용자 확인이 필요합니다. 확인한 뒤 stash 목록이 바뀌어 같은 selector가 다른 stash를
//!   가리키면 지우지 않습니다([`StashError::StashChanged`]).

use std::path::Path;

use super::{execute_plan, CommandPlan, Confirmation, DestructiveLevel, PlanError};
use crate::object::ObjectId;
use crate::ops::{run_ok, GitOpError, ParseFailure};
use crate::runner::argv;
use crate::trust::GatedGitRunner;

/// stash 항목.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StashEntry {
    /// 위치(0이 최신).
    pub index: usize,
    /// selector(`stash@{n}`).
    pub selector: String,
    /// stash commit.
    pub commit: ObjectId,
    /// reflog subject(`On main: message` 등).
    pub subject: String,
}

/// stash 만들기 옵션.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StashOptions {
    /// 메시지.
    pub message: Option<String>,
    /// untracked 파일 포함.
    pub include_untracked: bool,
}

/// stash 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StashError {
    /// plan 실행 실패(확인 필요·입력 오류·Git 결과).
    Plan(PlanError),
    /// 확인 후 stash 목록이 바뀌어 대상이 달라짐(삭제 안 함).
    StashChanged,
}

impl std::fmt::Display for StashError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StashError::Plan(e) => write!(f, "{e}"),
            StashError::StashChanged => {
                f.write_str("stash 목록이 바뀌었습니다. 다시 확인한 뒤 삭제하세요")
            }
        }
    }
}

impl std::error::Error for StashError {}

impl From<PlanError> for StashError {
    fn from(e: PlanError) -> StashError {
        StashError::Plan(e)
    }
}

impl From<GitOpError> for StashError {
    fn from(e: GitOpError) -> StashError {
        StashError::Plan(PlanError::Op(e))
    }
}

const COMMAND: &str = "stash list";

/// stash 목록 출력을 해석합니다.
pub fn parse_stash_list(stdout: &[u8]) -> Result<Vec<StashEntry>, ParseFailure> {
    let text = String::from_utf8_lossy(stdout);
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let bad = |d: &str| ParseFailure::new(COMMAND, d, line.as_bytes());
        let mut fields = line.splitn(3, '\0');
        let (Some(selector), Some(oid), Some(subject)) =
            (fields.next(), fields.next(), fields.next())
        else {
            return Err(bad("필드 수가 3개가 아님"));
        };
        if selector != format!("stash@{{{n}}}") {
            return Err(bad("selector 순서 불일치"));
        }
        out.push(StashEntry {
            index: n,
            selector: selector.to_string(),
            commit: ObjectId::parse(oid).ok_or_else(|| bad("잘못된 object ID"))?,
            subject: subject.to_string(),
        });
    }
    Ok(out)
}

/// stash 목록(최신 먼저).
pub fn list_stashes(git: &GatedGitRunner, worktree: &Path) -> Result<Vec<StashEntry>, GitOpError> {
    let out = run_ok(
        git,
        worktree,
        &argv(["stash", "list", "--format=%gd%x00%H%x00%gs"]),
    )?;
    Ok(parse_stash_list(&out.stdout)?)
}

/// stash를 만듭니다. 저장할 변경이 없으면 `None`.
pub fn create_stash(
    git: &GatedGitRunner,
    worktree: &Path,
    options: &StashOptions,
) -> Result<Option<StashEntry>, StashError> {
    let mut args = argv(["stash", "push"]);
    if options.include_untracked {
        args.extend(argv(["--include-untracked"]));
    }
    if let Some(message) = &options.message {
        if message.contains('\0') {
            return Err(PlanError::InvalidInput("stash 메시지에 NUL").into());
        }
        args.extend(argv(["-m", message.as_str()]));
    }
    let before = list_stashes(git, worktree)?;
    execute_plan(
        git,
        worktree,
        &CommandPlan::new(args, DestructiveLevel::Safe),
        None,
    )?;
    let after = list_stashes(git, worktree)?;
    Ok(if after.len() > before.len() {
        after.into_iter().next()
    } else {
        None
    })
}

fn selector(index: usize) -> String {
    format!("stash@{{{index}}}")
}

/// stash를 적용합니다(stash 유지).
pub fn apply_stash(git: &GatedGitRunner, worktree: &Path, index: usize) -> Result<(), StashError> {
    let sel = selector(index);
    let plan = CommandPlan::new(
        argv(["stash", "apply", sel.as_str()]),
        DestructiveLevel::Safe,
    );
    execute_plan(git, worktree, &plan, None)?;
    Ok(())
}

/// stash를 적용하고 성공하면 제거합니다(Git `stash pop`, 적용 실패 시 Git이 stash를 남김).
pub fn pop_stash(git: &GatedGitRunner, worktree: &Path, index: usize) -> Result<(), StashError> {
    let sel = selector(index);
    let plan = CommandPlan::new(argv(["stash", "pop", sel.as_str()]), DestructiveLevel::Safe);
    execute_plan(git, worktree, &plan, None)?;
    Ok(())
}

/// stash 삭제 계획(확인 대상 commit에 묶임).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StashDropPlan {
    /// 확인 대상 plan(`git stash drop <selector>`, `DiscardsRefs`).
    pub plan: CommandPlan,
    /// 사용자가 본 stash.
    pub expected: StashEntry,
}

/// stash 삭제 계획을 만듭니다.
pub fn plan_drop_stash(entry: &StashEntry) -> StashDropPlan {
    StashDropPlan {
        plan: CommandPlan::new(
            argv(["stash", "drop", entry.selector.as_str()]),
            DestructiveLevel::DiscardsRefs,
        ),
        expected: entry.clone(),
    }
}

/// 확인된 계획으로 stash를 지웁니다. 확인이 없으면 프로세스를 만들지 않습니다.
pub fn drop_stash(
    git: &GatedGitRunner,
    worktree: &Path,
    drop: &StashDropPlan,
    confirmation: Option<&Confirmation>,
) -> Result<(), StashError> {
    let confirmed = confirmation.is_some_and(|c| *c == Confirmation::confirm(&drop.plan));
    if !confirmed {
        return Err(PlanError::ConfirmationRequired {
            level: drop.plan.level(),
            preview: drop.plan.preview(),
        }
        .into());
    }
    let current = list_stashes(git, worktree)?;
    if current.get(drop.expected.index) != Some(&drop.expected) {
        return Err(StashError::StashChanged);
    }
    execute_plan(git, worktree, &drop.plan, confirmation)?;
    Ok(())
}
