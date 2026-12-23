//! 기존 remote로 push (XIV.9.5).
//!
//! 사용자가 선택한 **이미 등록된 remote**와 refspec으로 시스템 Git `git push`를 실행합니다.
//!
//! - **force push API 없음**: [`PushRequest`]에는 force·force-with-lease·mirror·delete 옵션이 없고,
//!   [`PushRefspec`]은 force 표기(`+`), 삭제 표기(빈 src, `:dst`), wildcard(`*`)를 거부합니다.
//!   non-fast-forward는 Git이 거부하며 그 결과를 그대로 돌려줍니다([`PushError::Rejected`]).
//! - remote 이름은 `git remote -v`에 있는 것만 받습니다(URL 직접 push 불가).
//! - hook(`pre-push`)은 Git이 그대로 실행하며 우회 옵션(`--no-verify`)을 쓰지 않습니다.
//! - 결과는 `--porcelain` 출력(`<flag> TAB <from>:<to> TAB <summary>`)으로 ref별로 해석합니다.
//!   `To <url>` 줄은 민감값(URL)이므로 보존하지 않습니다. 실패 stderr는 자격 증명을 가린 텍스트만 남깁니다.
//! - 인증은 Git(credential helper·SSH agent)에 위임합니다(XIV.9.6).

use std::path::Path;

use super::{list_remotes, redact_credentials, redacted_failure, RemoteError};
use crate::repo_status::{read_repository_status, RepositoryStatus};
use crate::runner::argv;
use crate::trust::GatedGitRunner;

/// push할 ref 쌍(`<src>:<dst>`, force·삭제·wildcard 불가).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushRefspec {
    src: String,
    dst: String,
}

/// refspec 거부 이유.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefspecProblem {
    /// `+`로 시작(force).
    Force,
    /// 빈 src(원격 ref 삭제).
    Delete,
    /// `refs/heads/`·`refs/tags/` 밖의 ref 또는 이름 규칙 위반.
    InvalidRef,
}

fn valid_ref(name: &str) -> bool {
    crate::refname::is_valid_branch_or_tag_ref(name)
}

impl PushRefspec {
    /// `src:dst`로 만듭니다. 둘 다 `refs/heads/…` 또는 `refs/tags/…` 전체 이름이어야 합니다.
    pub fn new(src: &str, dst: &str) -> Result<PushRefspec, RefspecProblem> {
        if src.starts_with('+') {
            return Err(RefspecProblem::Force);
        }
        if src.is_empty() {
            return Err(RefspecProblem::Delete);
        }
        if !valid_ref(src) || !valid_ref(dst) {
            return Err(RefspecProblem::InvalidRef);
        }
        Ok(PushRefspec {
            src: src.to_string(),
            dst: dst.to_string(),
        })
    }

    /// 같은 이름의 branch를 push하는 refspec(`refs/heads/<b>:refs/heads/<b>`).
    pub fn branch(name: &str) -> Result<PushRefspec, RefspecProblem> {
        let full = format!("refs/heads/{name}");
        PushRefspec::new(&full, &full)
    }

    /// Git 인자 형식(`src:dst`).
    pub fn as_arg(&self) -> String {
        format!("{}:{}", self.src, self.dst)
    }

    /// src ref.
    pub fn src(&self) -> &str {
        &self.src
    }

    /// dst ref.
    pub fn dst(&self) -> &str {
        &self.dst
    }
}

/// push 요청(force 관련 옵션 없음).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushRequest {
    /// 등록된 remote 이름.
    pub remote: String,
    /// refspec.
    pub refspec: PushRefspec,
    /// 성공 시 upstream 설정(`--set-upstream`).
    pub set_upstream: bool,
}

/// ref 갱신 결과 flag(`git push --porcelain`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefUpdateFlag {
    /// ` ` fast-forward.
    FastForward,
    /// `+` 강제 갱신(이 API는 요청하지 않지만 Git 결과를 그대로 표현).
    Forced,
    /// `-` 삭제.
    Deleted,
    /// `*` 새 ref.
    New,
    /// `!` 거부.
    Rejected,
    /// `=` 이미 최신.
    UpToDate,
}

impl RefUpdateFlag {
    fn from_byte(b: u8) -> Option<RefUpdateFlag> {
        Some(match b {
            b' ' => RefUpdateFlag::FastForward,
            b'+' => RefUpdateFlag::Forced,
            b'-' => RefUpdateFlag::Deleted,
            b'*' => RefUpdateFlag::New,
            b'!' => RefUpdateFlag::Rejected,
            b'=' => RefUpdateFlag::UpToDate,
            _ => return None,
        })
    }
}

/// ref별 push 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushedRef {
    /// flag.
    pub flag: RefUpdateFlag,
    /// local ref.
    pub from: String,
    /// remote ref.
    pub to: String,
    /// Git 요약(`[new branch]`, `abc..def`, `[rejected] (non-fast-forward)` 등).
    pub summary: String,
}

/// push 성공 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushOutcome {
    /// ref별 결과.
    pub refs: Vec<PushedRef>,
}

/// push 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushError {
    /// 등록되지 않은 remote(Git push 미실행).
    UnknownRemote {
        /// 요청한 이름.
        name: String,
    },
    /// Git이 ref 갱신을 거부함(non-fast-forward·hook 실패 등, 결과 그대로).
    Rejected {
        /// ref별 결과(거부 포함).
        refs: Vec<PushedRef>,
        /// 자격 증명을 가린 stderr.
        stderr_redacted: String,
    },
    /// Git 실행·해석 실패.
    Remote(RemoteError),
}

impl std::fmt::Display for PushError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PushError::UnknownRemote { name } => write!(f, "등록되지 않은 remote: {name}"),
            PushError::Rejected {
                refs,
                stderr_redacted,
            } => {
                let rejected: Vec<String> = refs
                    .iter()
                    .filter(|r| r.flag == RefUpdateFlag::Rejected)
                    .map(|r| format!("{} {}", r.to, r.summary))
                    .collect();
                write!(
                    f,
                    "push가 거부되었습니다: {} {}",
                    rejected.join(", "),
                    stderr_redacted.trim()
                )
            }
            PushError::Remote(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for PushError {}

impl From<RemoteError> for PushError {
    fn from(e: RemoteError) -> PushError {
        PushError::Remote(e)
    }
}

/// `git push --porcelain` stdout에서 ref 결과 줄을 해석합니다(`To <url>`·`Done` 줄은 무시).
pub fn parse_push_porcelain(stdout: &[u8]) -> Result<Vec<PushedRef>, RemoteError> {
    let text = String::from_utf8_lossy(stdout);
    let bad = |detail: &str| RemoteError::Parse {
        command: "push --porcelain",
        detail: detail.to_string(),
    };
    let mut refs = Vec::new();
    for line in text.lines() {
        let bytes = line.as_bytes();
        // ref 결과 줄은 `<flag> TAB …` 형식입니다. `To <url>`, `Done`, upstream 설정 안내 같은
        // 정보 줄은 건너뜁니다(URL이 담길 수 있어 보존하지 않음).
        if bytes.get(1) != Some(&b'\t') {
            continue;
        }
        let flag = RefUpdateFlag::from_byte(bytes[0]).ok_or_else(|| bad("알 수 없는 flag"))?;
        let rest = line[1..]
            .strip_prefix('\t')
            .ok_or_else(|| bad("flag 뒤 TAB 없음"))?;
        let (pair, summary) = rest.split_once('\t').ok_or_else(|| bad("요약 TAB 없음"))?;
        let (from, to) = pair.split_once(':').ok_or_else(|| bad("from:to 아님"))?;
        refs.push(PushedRef {
            flag,
            from: from.to_string(),
            to: to.to_string(),
            summary: summary.to_string(),
        });
    }
    Ok(refs)
}

/// 등록된 remote로 push합니다(force 없음, hook 우회 없음).
pub fn push(
    git: &GatedGitRunner,
    worktree: &Path,
    request: &PushRequest,
) -> Result<PushOutcome, PushError> {
    let remotes = list_remotes(git, worktree).map_err(RemoteError::from)?;
    // Without a URL, Git would treat the name as a repository path.
    if !remotes
        .iter()
        .any(|r| r.name == request.remote && !r.push_urls.is_empty())
    {
        return Err(PushError::UnknownRemote {
            name: request.remote.clone(),
        });
    }
    let mut args = argv(["push", "--porcelain"]);
    if request.set_upstream {
        args.extend(argv(["--set-upstream"]));
    }
    let refspec = request.refspec.as_arg();
    args.extend(argv(["--", request.remote.as_str(), refspec.as_str()]));
    let output = git.run(&args, worktree).map_err(RemoteError::Gate)?;
    let refs = parse_push_porcelain(&output.stdout)?;
    if output.success() {
        return Ok(PushOutcome { refs });
    }
    if refs.is_empty() {
        return Err(PushError::Remote(redacted_failure(&output)));
    }
    Err(PushError::Rejected {
        refs,
        stderr_redacted: redact_credentials(&String::from_utf8_lossy(&output.stderr)),
    })
}

/// push 성공 후 다시 읽은 저장소 상태(XIV.9.7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushReport {
    /// ref별 push 결과.
    pub outcome: PushOutcome,
    /// push 직후 status(remote tracking ahead/behind 갱신 반영).
    pub status: RepositoryStatus,
}

/// push 후 remote tracking 상태를 다시 읽습니다(XIV.9.7).
///
/// 성공하면 [`read_repository_status`]로 upstream ahead/behind를 갱신해 돌려줍니다. 실패하면 오류만
/// 돌려주고 **그 밖의 Git 명령을 실행하지 않습니다**(fetch·pull·reset·rollback 없음). 그래서 거부된 push가
/// local commit·index·ref를 바꾸지 않습니다(Git push 자체도 local 상태를 바꾸지 않음).
pub fn push_and_refresh(
    git: &GatedGitRunner,
    worktree: &Path,
    request: &PushRequest,
) -> Result<PushReport, PushError> {
    let outcome = push(git, worktree, request)?;
    let status = read_repository_status(git, worktree).map_err(RemoteError::from)?;
    Ok(PushReport { outcome, status })
}
