//! reflog 조회와 선택 항목 복구 (XXVI.2.4).
//!
//! - 조회: `git log -g --format=%H%x00%gD%x00%gs <ref> --`(commit·selector·reflog subject, 줄 단위 + NUL 필드).
//!   `<ref>`는 `HEAD` 또는 안전한 branch 이름만 받습니다.
//! - 복구: 선택한 reflog 항목의 commit에 **새 branch**를 만듭니다(`git branch --no-track -- <name> <oid>`).
//!   기존 branch·작업 트리를 바꾸지 않는 비파괴 복구라 [`DestructiveLevel::Safe`]입니다. 현재 branch를 그
//!   commit으로 되돌리려면 XXVI.2.3 reset plan(확인 필요)을 씁니다.

use std::path::Path;

use super::{execute_plan, CommandPlan, DestructiveLevel, PlanError};
use crate::object::ObjectId;
use crate::ops::{run_ok, GitOpError, ParseFailure};
use crate::refname::is_valid_ref_body;
use crate::runner::argv;
use crate::trust::GatedGitRunner;

/// reflog 항목.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReflogEntry {
    /// 그 시점의 commit.
    pub commit: ObjectId,
    /// selector(`HEAD@{2}`, `refs/heads/main@{0}` 등).
    pub selector: String,
    /// reflog subject(`commit: …`, `reset: moving to …` 등).
    pub subject: String,
}

const COMMAND: &str = "log -g";

/// reflog 출력을 해석합니다.
pub fn parse_reflog(stdout: &[u8]) -> Result<Vec<ReflogEntry>, ParseFailure> {
    let text = String::from_utf8_lossy(stdout);
    let mut out = Vec::new();
    for line in text.lines() {
        let bad = |d: &str| ParseFailure::new(COMMAND, d, line.as_bytes());
        let mut fields = line.splitn(3, '\0');
        let (Some(oid), Some(selector), Some(subject)) =
            (fields.next(), fields.next(), fields.next())
        else {
            return Err(bad("필드 수가 3개가 아님"));
        };
        if !selector.contains("@{") {
            return Err(bad("selector 형식 아님"));
        }
        out.push(ReflogEntry {
            commit: ObjectId::parse(oid).ok_or_else(|| bad("잘못된 object ID"))?,
            selector: selector.to_string(),
            subject: subject.to_string(),
        });
    }
    Ok(out)
}

/// `HEAD` 또는 branch의 reflog(최신 먼저). reflog가 없으면 Git 오류를 그대로 돌려줍니다.
pub fn read_reflog(
    git: &GatedGitRunner,
    worktree: &Path,
    reference: &str,
) -> Result<Vec<ReflogEntry>, PlanError> {
    if reference != "HEAD" && !is_valid_ref_body(reference) {
        return Err(PlanError::InvalidInput("reflog 대상"));
    }
    let out = run_ok(
        git,
        worktree,
        &argv(["log", "-g", "--format=%H%x00%gD%x00%gs", reference, "--"]),
    )?;
    Ok(parse_reflog(&out.stdout).map_err(GitOpError::Parse)?)
}

/// 선택한 reflog 항목에 새 branch를 만드는 복구 계획(비파괴).
pub fn plan_recover_branch(
    entry: &ReflogEntry,
    new_branch: &str,
) -> Result<CommandPlan, PlanError> {
    if !is_valid_ref_body(new_branch) {
        return Err(PlanError::InvalidInput("branch 이름"));
    }
    Ok(CommandPlan::new(
        argv([
            "branch",
            "--no-track",
            "--",
            new_branch,
            entry.commit.as_str(),
        ]),
        DestructiveLevel::Safe,
    ))
}

/// 복구 계획을 실행합니다(같은 이름의 branch가 있으면 Git이 거부).
pub fn recover_branch(
    git: &GatedGitRunner,
    worktree: &Path,
    plan: &CommandPlan,
) -> Result<(), PlanError> {
    execute_plan(git, worktree, plan, None)?;
    Ok(())
}
