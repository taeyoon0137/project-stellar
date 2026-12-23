//! pull 전략 선택 (XXVI.1.3).
//!
//! pull은 사용자가 **명시적으로 고른 전략**으로만 실행합니다. 전략은 명령 인자로 전달하므로 사용자 Git
//! config(`pull.rebase`, `pull.ff` 등)를 바꾸지 않고, config 기본값에 기대지도 않습니다.
//!
//! | 전략 | 인자 |
//! |---|---|
//! | [`PullStrategy::Merge`] | `--no-rebase --ff --no-edit`(가능하면 fast-forward, 아니면 merge commit, 편집기 미실행) |
//! | [`PullStrategy::Rebase`] | `--rebase` |
//! | [`PullStrategy::FastForwardOnly`] | `--ff-only`(갈라졌으면 Git이 거부) |
//!
//! 등록된 remote만 받고 submodule 재귀를 끕니다(`--no-recurse-submodules`). conflict·거부는 Git 결과를
//! 그대로 돌려주며(stderr는 자격 증명을 가린 텍스트), 자동 continue·abort·reset을 하지 않습니다.

use std::path::Path;

use crate::cancel::GitCancelToken;
use crate::object::ObjectId;
use crate::refname::is_valid_ref_body;
use crate::remote::{list_remotes, redacted_failure, RemoteError};
use crate::runner::{argv, GitOutput};
use crate::trust::GatedGitRunner;

/// pull 전략(사용자 선택).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PullStrategy {
    /// merge(가능하면 fast-forward).
    Merge,
    /// rebase.
    Rebase,
    /// fast-forward만.
    FastForwardOnly,
}

impl PullStrategy {
    /// 전략 인자.
    pub fn args(self) -> &'static [&'static str] {
        match self {
            PullStrategy::Merge => &["--no-rebase", "--ff", "--no-edit"],
            PullStrategy::Rebase => &["--rebase"],
            PullStrategy::FastForwardOnly => &["--ff-only"],
        }
    }
}

/// pull 요청.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequest {
    /// 등록된 remote 이름.
    pub remote: String,
    /// 가져올 remote branch 이름.
    pub branch: String,
    /// 사용자가 고른 전략.
    pub strategy: PullStrategy,
}

/// pull 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullOutcome {
    /// pull 전 HEAD(unborn이면 `None`).
    pub head_before: Option<ObjectId>,
    /// pull 후 HEAD.
    pub head_after: Option<ObjectId>,
}

/// pull 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PullError {
    /// 등록되지 않은 remote 또는 잘못된 branch 이름(Git pull 미실행).
    InvalidRequest(&'static str),
    /// Git 실행·취소·비영 종료(fast-forward 불가, conflict 등).
    Remote(RemoteError),
}

impl std::fmt::Display for PullError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PullError::InvalidRequest(what) => write!(f, "잘못된 pull 요청: {what}"),
            PullError::Remote(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for PullError {}

impl From<RemoteError> for PullError {
    fn from(e: RemoteError) -> PullError {
        PullError::Remote(e)
    }
}

fn head(git: &GatedGitRunner, worktree: &Path) -> Result<Option<ObjectId>, RemoteError> {
    let out: GitOutput = git.run(&argv(["rev-parse", "-q", "--verify", "HEAD"]), worktree)?;
    Ok(if out.success() {
        ObjectId::from_hex_bytes(out.stdout.trim_ascii())
    } else {
        None
    })
}

/// pull argv(전략·remote·branch).
pub fn pull_args(request: &PullRequest) -> Vec<std::ffi::OsString> {
    let mut args = argv(["pull", "--no-recurse-submodules"]);
    args.extend(argv(request.strategy.args().iter().copied()));
    args.extend(argv([
        "--",
        request.remote.as_str(),
        request.branch.as_str(),
    ]));
    args
}

/// 고른 전략으로 pull합니다(config 미변경, 자동 continue 없음).
pub fn pull(
    git: &GatedGitRunner,
    worktree: &Path,
    request: &PullRequest,
    cancel: &GitCancelToken,
) -> Result<PullOutcome, PullError> {
    if !is_valid_ref_body(&request.branch) {
        return Err(PullError::InvalidRequest("branch 이름"));
    }
    let remotes = list_remotes(git, worktree).map_err(RemoteError::from)?;
    // Without a URL, Git would treat the name as a repository path.
    if !remotes
        .iter()
        .any(|r| r.name == request.remote && r.fetch_url.is_some())
    {
        return Err(PullError::InvalidRequest("등록되지 않은 remote"));
    }
    let head_before = head(git, worktree)?;
    let output = git
        .run_cancellable(&pull_args(request), worktree, cancel)
        .map_err(RemoteError::Gate)?;
    if !output.success() {
        return Err(PullError::Remote(redacted_failure(&output)));
    }
    Ok(PullOutcome {
        head_before,
        head_after: head(git, worktree)?,
    })
}
