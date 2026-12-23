//! branch 목록·전환·생성·삭제 (XXVI.1.1).
//!
//! - 목록: `git for-each-ref --format=<NUL 구분 필드> refs/heads`(branch 이름·commit·HEAD 여부·upstream·
//!   ahead/behind). ref 이름에는 개행·NUL이 올 수 없으므로 줄 단위 + NUL 필드 해석이 안전합니다.
//! - 전환: `git switch --no-guess <branch>`. 같은 이름의 remote branch로 새 branch를 자동 생성하지 않으며,
//!   작업 트리 변경과 충돌하면 Git이 거부한 결과를 그대로 돌려줍니다(`--discard-changes` 미제공).
//! - 생성: `git branch --no-track -- <name> [<start>]`.
//! - 삭제: 기본은 `git branch -d`(병합되지 않은 branch는 Git이 거부, [`DestructiveLevel::Safe`]). 강제
//!   삭제(`-D`)는 [`DestructiveLevel::DiscardsRefs`] plan으로만 만들며 사용자 확인 후 실행합니다.
//!
//! branch 이름은 [`is_valid_ref_body`](crate::refname::is_valid_ref_body)로 먼저 검증합니다(위반 시 Git 미실행).

use std::path::Path;

use super::{execute_plan, CommandPlan, Confirmation, DestructiveLevel, PlanError};
use crate::object::ObjectId;
use crate::ops::{run_ok, GitOpError, ParseFailure};
use crate::refname::is_valid_ref_body;
use crate::runner::argv;
use crate::trust::GatedGitRunner;

/// upstream 대비 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackState {
    /// upstream 없음.
    NoUpstream,
    /// upstream과 같음.
    InSync,
    /// 앞섬·뒤처짐.
    Diverged {
        /// 앞선 commit 수.
        ahead: u64,
        /// 뒤처진 commit 수.
        behind: u64,
    },
    /// upstream이 사라짐.
    Gone,
}

/// local branch 정보.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchInfo {
    /// branch 이름(`refs/heads/` 제외).
    pub name: String,
    /// 가리키는 commit.
    pub commit: ObjectId,
    /// 현재 HEAD branch인지.
    pub is_head: bool,
    /// upstream 짧은 이름.
    pub upstream: Option<String>,
    /// upstream 대비 상태.
    pub track: TrackState,
}

const FORMAT: &str =
    "--format=%(refname)%00%(objectname)%00%(HEAD)%00%(upstream:short)%00%(upstream:track,nobracket)";
const COMMAND: &str = "for-each-ref refs/heads";

fn parse_track(raw: &str, has_upstream: bool) -> Option<TrackState> {
    if !has_upstream {
        return raw.is_empty().then_some(TrackState::NoUpstream);
    }
    match raw {
        "" => Some(TrackState::InSync),
        "gone" => Some(TrackState::Gone),
        _ => {
            let (mut ahead, mut behind) = (0, 0);
            for part in raw.split(", ") {
                let (key, n) = part.split_once(' ')?;
                let n: u64 = n.parse().ok()?;
                match key {
                    "ahead" => ahead = n,
                    "behind" => behind = n,
                    _ => return None,
                }
            }
            Some(TrackState::Diverged { ahead, behind })
        }
    }
}

/// branch 목록 출력을 해석합니다.
pub fn parse_branch_list(stdout: &[u8]) -> Result<Vec<BranchInfo>, ParseFailure> {
    let text = std::str::from_utf8(stdout)
        .map_err(|_| ParseFailure::new(COMMAND, "UTF-8 아님", stdout))?;
    let mut out = Vec::new();
    for line in text.lines() {
        let bad = |d: &str| ParseFailure::new(COMMAND, d, line.as_bytes());
        let fields: Vec<&str> = line.split('\0').collect();
        let [refname, oid, head, upstream, track] = fields[..] else {
            return Err(bad("필드 수가 5개가 아님"));
        };
        let name = refname
            .strip_prefix("refs/heads/")
            .filter(|n| !n.is_empty())
            .ok_or_else(|| bad("refs/heads/ 아님"))?;
        let commit = ObjectId::parse(oid).ok_or_else(|| bad("잘못된 object ID"))?;
        let is_head = match head {
            "*" => true,
            " " | "" => false,
            _ => return Err(bad("잘못된 HEAD 표시")),
        };
        let upstream = (!upstream.is_empty()).then(|| upstream.to_string());
        let track = parse_track(track, upstream.is_some()).ok_or_else(|| bad("잘못된 track"))?;
        out.push(BranchInfo {
            name: name.to_string(),
            commit,
            is_head,
            upstream,
            track,
        });
    }
    Ok(out)
}

/// local branch 목록(이름 순).
pub fn list_branches(git: &GatedGitRunner, worktree: &Path) -> Result<Vec<BranchInfo>, GitOpError> {
    let out = run_ok(git, worktree, &argv(["for-each-ref", FORMAT, "refs/heads"]))?;
    Ok(parse_branch_list(&out.stdout)?)
}

fn require_name(name: &str) -> Result<(), PlanError> {
    if is_valid_ref_body(name) {
        Ok(())
    } else {
        Err(PlanError::InvalidInput("branch 이름"))
    }
}

/// branch로 전환합니다(`git switch --no-guess`, 작업 트리 충돌 시 Git 거부 결과 반환).
pub fn switch_branch(git: &GatedGitRunner, worktree: &Path, name: &str) -> Result<(), PlanError> {
    require_name(name)?;
    let plan = CommandPlan::new(argv(["switch", "--no-guess", name]), DestructiveLevel::Safe);
    execute_plan(git, worktree, &plan, None)?;
    Ok(())
}

/// branch를 만듭니다(`git branch --no-track -- <name> [<start>]`). `start`는 branch 이름 또는 commit ID.
pub fn create_branch(
    git: &GatedGitRunner,
    worktree: &Path,
    name: &str,
    start: Option<&str>,
) -> Result<(), PlanError> {
    require_name(name)?;
    let mut args = argv(["branch", "--no-track", "--", name]);
    if let Some(start) = start {
        if !(is_valid_ref_body(start) || ObjectId::parse(start).is_some()) {
            return Err(PlanError::InvalidInput("시작 지점"));
        }
        args.extend(argv([start]));
    }
    execute_plan(
        git,
        worktree,
        &CommandPlan::new(args, DestructiveLevel::Safe),
        None,
    )?;
    Ok(())
}

/// branch 삭제 plan. `force`면 병합되지 않은 branch도 지우는 `-D`(확인 필요).
pub fn plan_delete_branch(name: &str, force: bool) -> Result<CommandPlan, PlanError> {
    require_name(name)?;
    let (flag, level) = if force {
        ("-D", DestructiveLevel::DiscardsRefs)
    } else {
        ("-d", DestructiveLevel::Safe)
    };
    Ok(CommandPlan::new(argv(["branch", flag, "--", name]), level))
}

/// branch 삭제 plan을 실행합니다(강제 삭제는 확인 필요).
pub fn delete_branch(
    git: &GatedGitRunner,
    worktree: &Path,
    plan: &CommandPlan,
    confirmation: Option<&Confirmation>,
) -> Result<(), PlanError> {
    execute_plan(git, worktree, plan, confirmation)?;
    Ok(())
}
