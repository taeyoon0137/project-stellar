//! 새 GitHub remote 최초 연결 검사 (XIV.9.3).
//!
//! 기존 빈 GitHub 저장소만 최초 업로드 대상으로 연결합니다(아키텍처 §25.3). 연결 전에
//! `git ls-remote <url>`로 원격 refs를 확인하고, ref가 **하나라도** 있으면 최초 연결을 거부하고
//! Clone 안내 상태([`InitialConnectionCheck::UseCloneInstead`])를 돌려줍니다. 원격 저장소를 만들거나
//! 바꾸지 않으며 GitHub API를 호출하지 않습니다.
//!
//! - URL은 먼저 [`classify_github_url`](XIV.9.2)로 canonical GitHub 형식인지 확인합니다. 아니면 Git을
//!   실행하지 않습니다.
//! - `-`로 시작하는 URL은 option으로 해석될 수 있으므로 거부하고, `--end-of-options` 뒤에 넘깁니다.
//! - 인증은 Git(credential helper·SSH agent)에 위임합니다. 실패 stderr는 자격 증명을 가린 텍스트만
//!   보존합니다.

use std::path::Path;

use super::github::{classify_github_url, GitHubRepo, GitHubUrlCheck, GitHubUrlProblem};
use super::{redacted_failure, RemoteError, RemoteUrl};
use crate::runner::argv;
use crate::trust::{GatedGitRunner, GatedRunError};

/// 원격 refs 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteRefsState {
    /// ref 없음(빈 저장소).
    Empty,
    /// ref가 있음.
    HasRefs {
        /// `ls-remote`가 보고한 ref 수(HEAD 포함).
        ref_count: usize,
    },
}

/// 최초 연결 검사 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InitialConnectionCheck {
    /// 빈 GitHub 저장소: 최초 업로드 연결 가능.
    ReadyForFirstUpload {
        /// 검증된 저장소.
        repo: GitHubRepo,
    },
    /// 기존 이력이 있음: 최초 연결 거부, Clone 안내.
    UseCloneInstead {
        /// 검증된 저장소.
        repo: GitHubRepo,
        /// 원격 ref 수.
        ref_count: usize,
    },
}

/// 최초 연결 검사 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectError {
    /// GitHub URL이 아님(외부 터미널에서 등록, Git 미실행).
    NotGitHub,
    /// GitHub URL 형식 오류(Git 미실행).
    InvalidGitHubUrl(GitHubUrlProblem),
    /// Git 실행·해석 실패.
    Remote(RemoteError),
    /// 같은 이름의 remote가 이미 있음(덮어쓰지 않음, 호출자가 다른 이름을 제공해야 함).
    RemoteNameTaken {
        /// 이미 있는 이름.
        name: String,
    },
    /// remote 이름 규칙 위반(Git 미실행).
    InvalidRemoteName,
    /// 원격에 기존 이력이 있어 최초 연결을 거부함(Clone 안내, remote 미등록).
    RemoteHasHistory {
        /// 원격 ref 수.
        ref_count: usize,
    },
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConnectError::NotGitHub => f.write_str(
                "GitHub 저장소 URL이 아닙니다. 다른 remote는 외부 터미널에서 등록하세요",
            ),
            ConnectError::InvalidGitHubUrl(p) => write!(f, "GitHub URL 형식 오류: {p:?}"),
            ConnectError::Remote(e) => write!(f, "{e}"),
            ConnectError::RemoteNameTaken { name } => write!(
                f,
                "remote '{name}'이(가) 이미 있습니다. 다른 이름을 지정하세요"
            ),
            ConnectError::InvalidRemoteName => f.write_str("사용할 수 없는 remote 이름입니다"),
            ConnectError::RemoteHasHistory { ref_count } => write!(
                f,
                "원격 저장소에 기존 이력({ref_count}개 ref)이 있습니다. Clone해서 사용하세요"
            ),
        }
    }
}

impl std::error::Error for ConnectError {}

impl From<RemoteError> for ConnectError {
    fn from(e: RemoteError) -> ConnectError {
        ConnectError::Remote(e)
    }
}

/// `git ls-remote` 출력(`<oid> TAB <ref> LF`)의 ref 수를 셉니다.
pub fn count_ls_remote_refs(stdout: &[u8]) -> Result<usize, RemoteError> {
    let bad = |detail: &str| RemoteError::Parse {
        command: "ls-remote",
        detail: detail.to_string(),
    };
    if stdout.is_empty() {
        return Ok(0);
    }
    let body = stdout
        .strip_suffix(b"\n")
        .ok_or_else(|| bad("LF로 끝나지 않음"))?;
    let mut count = 0;
    for line in body.split(|b| *b == b'\n') {
        let tab = line
            .iter()
            .position(|b| *b == b'\t')
            .ok_or_else(|| bad("TAB 없음"))?;
        if crate::object::ObjectId::from_hex_bytes(&line[..tab]).is_none() || tab + 1 == line.len()
        {
            return Err(bad("잘못된 ref 줄"));
        }
        count += 1;
    }
    Ok(count)
}

/// 원격 refs 존재 여부를 확인합니다(`git ls-remote --end-of-options <url>`, 원격 변경 없음).
pub fn probe_remote_refs(
    git: &GatedGitRunner,
    worktree: &Path,
    url: &RemoteUrl,
) -> Result<RemoteRefsState, RemoteError> {
    if url.expose().starts_with('-') || url.expose().is_empty() {
        return Err(RemoteError::Parse {
            command: "ls-remote",
            detail: "option처럼 보이거나 빈 URL".to_string(),
        });
    }
    let output = git.run(
        &argv(["ls-remote", "--end-of-options", url.expose()]),
        worktree,
    )?;
    if !output.success() {
        return Err(redacted_failure(&output));
    }
    Ok(match count_ls_remote_refs(&output.stdout)? {
        0 => RemoteRefsState::Empty,
        ref_count => RemoteRefsState::HasRefs { ref_count },
    })
}

/// URL을 canonical GitHub 형식으로 확인합니다(Git 미실행).
pub(crate) fn require_github(url: &RemoteUrl) -> Result<GitHubRepo, ConnectError> {
    match classify_github_url(url.expose()) {
        GitHubUrlCheck::GitHub(repo) => Ok(repo),
        GitHubUrlCheck::NotGitHub => Err(ConnectError::NotGitHub),
        GitHubUrlCheck::Invalid(problem) => Err(ConnectError::InvalidGitHubUrl(problem)),
    }
}

/// 새 GitHub remote를 최초 업로드용으로 연결해도 되는지 검사합니다.
pub fn check_initial_github_connection(
    git: &GatedGitRunner,
    worktree: &Path,
    url: &RemoteUrl,
) -> Result<InitialConnectionCheck, ConnectError> {
    let repo = require_github(url)?;
    Ok(match probe_remote_refs(git, worktree, url)? {
        RemoteRefsState::Empty => InitialConnectionCheck::ReadyForFirstUpload { repo },
        RemoteRefsState::HasRefs { ref_count } => {
            InitialConnectionCheck::UseCloneInstead { repo, ref_count }
        }
    })
}

/// 기본 remote 이름(XIV.9.4).
pub const DEFAULT_REMOTE_NAME: &str = "origin";

/// 빈 GitHub remote 등록 요청.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectRemoteRequest {
    /// remote 이름(없으면 [`DEFAULT_REMOTE_NAME`]).
    pub name: Option<String>,
    /// GitHub URL.
    pub url: RemoteUrl,
}

/// 등록된 remote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectedRemote {
    /// 등록한 이름.
    pub name: String,
    /// 검증된 저장소.
    pub repo: GitHubRepo,
}

/// remote 이름 규칙(영숫자·`.`·`_`·`-`, `-`·`.`로 시작 불가, `..`·`.lock` 끝 불가, 1~100자).
///
/// Git의 ref 이름 규칙보다 좁은 부분집합입니다. 최종 검증은 `git remote add`가 합니다.
pub fn is_valid_remote_name(name: &str) -> bool {
    (1..=100).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && !name.starts_with('-')
        && !name.starts_with('.')
        && !name.contains("..")
        && !name.ends_with(".lock")
}

/// **빈** GitHub 저장소만 `git remote add -- <name> <url>`로 등록합니다(XIV.9.4).
///
/// 순서: GitHub URL 검증 → 이름 검증 → 기존 remote 이름 확인(있으면 덮어쓰지 않고
/// [`ConnectError::RemoteNameTaken`]) → `ls-remote`(ref가 있으면 [`ConnectError::RemoteHasHistory`])
/// → `authorized` → 등록. 실패한 단계 이후는 실행하지 않으며 Git config를 바꾸지 않습니다.
///
/// `authorized` runs after the network round trip, which can outlast the window or the trust that allowed the request.
/// When it returns `false`, nothing is written.
pub fn connect_empty_github_remote(
    git: &GatedGitRunner,
    worktree: &Path,
    request: &ConnectRemoteRequest,
    authorized: impl FnOnce() -> bool,
) -> Result<ConnectedRemote, ConnectError> {
    let repo = require_github(&request.url)?;
    let name = request
        .name
        .clone()
        .unwrap_or_else(|| DEFAULT_REMOTE_NAME.to_string());
    if !is_valid_remote_name(&name) {
        return Err(ConnectError::InvalidRemoteName);
    }
    let existing = super::list_remotes(git, worktree).map_err(RemoteError::from)?;
    if existing.iter().any(|r| r.name == name) {
        return Err(ConnectError::RemoteNameTaken { name });
    }
    if let RemoteRefsState::HasRefs { ref_count } = probe_remote_refs(git, worktree, &request.url)?
    {
        return Err(ConnectError::RemoteHasHistory { ref_count });
    }
    if !authorized() {
        return Err(RemoteError::Gate(GatedRunError::ProjectNotTrusted).into());
    }
    let output = git
        .run(
            &argv(["remote", "add", "--", name.as_str(), request.url.expose()]),
            worktree,
        )
        .map_err(RemoteError::Gate)?;
    if !output.success() {
        return Err(ConnectError::Remote(redacted_failure(&output)));
    }
    Ok(ConnectedRemote { name, repo })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::GitFixture;

    /// Only an empty, reachable repository may become `origin`, and an existing `origin` always stays.
    #[test]
    fn connects_only_an_empty_repository_and_never_replaces_origin() {
        let fixture = GitFixture::with_system_git("connect")
            .unwrap()
            .expect("system Git");
        let url = "https://github.com/stellar/design.git";
        let point_at = |target: &str| {
            let key = format!("url.{target}.insteadOf");
            fixture.git(["config", &key, url]).unwrap();
        };
        let connect = |authorized: bool| {
            let request = ConnectRemoteRequest {
                name: None,
                url: RemoteUrl::new(url),
            };
            connect_empty_github_remote(&fixture.gated(), fixture.work(), &request, || authorized)
        };
        let origin = || {
            let output = fixture.git(["config", "--default", "", "remote.origin.url"]);
            String::from_utf8(output.unwrap().stdout).unwrap()
        };

        let original = origin();
        assert!(matches!(
            connect(true),
            Err(ConnectError::RemoteNameTaken { .. })
        ));
        assert_eq!(origin(), original);
        fixture.git(["remote", "remove", "origin"]).unwrap();

        let missing = fixture.root().join("missing.git");
        point_at(missing.to_str().unwrap());
        assert!(matches!(connect(true), Err(ConnectError::Remote(_))));
        let key = format!("url.{}.insteadOf", missing.display());
        fixture.git(["config", "--unset", &key]).unwrap();

        point_at(fixture.bare().to_str().unwrap());
        assert!(matches!(connect(false), Err(ConnectError::Remote(_))));
        fixture.commit_all("first").unwrap();
        let bare = fixture.bare().to_str().unwrap();
        fixture.git(["push", "-q", bare, "HEAD:main"]).unwrap();
        assert!(matches!(
            connect(true),
            Err(ConnectError::RemoteHasHistory { .. })
        ));
        assert_eq!(origin().trim(), "");

        fixture
            .git(["--git-dir", bare, "update-ref", "-d", "refs/heads/main"])
            .unwrap();
        connect(true).unwrap();
        assert_eq!(origin().trim(), url);
    }
}
