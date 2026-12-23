//! 저장소 bootstrap 연산 (IV.4.4~).
//!
//! 프로젝트 생성·clone 흐름의 Git 명령(`git init -b main`, `git add --all`, identity 확인, 최초
//! commit, `git clone`)을 제공합니다. 모든 함수는 [`GitExec`]를 받아 trust gate가 적용된
//! [`GatedGitRunner`](crate::trust::GatedGitRunner)로도 실행할 수 있습니다. 아직 신뢰 상태가 없는
//! 생성·clone 단계의 호출자는 [`GitRunner`](crate::runner::GitRunner)를 직접 넘기며, 이 경로는
//! gate를 거치지 않습니다([`crate::trust`] 모듈 문서의 bootstrap 경로). 기존 저장소 연산은 이
//! 모듈이 아니라 [`GatedGitRunner`](crate::trust::GatedGitRunner)만 받는 모듈을 사용합니다.
//!
//! `-b`는 Git 2.28+에서만 지원하므로, 구버전에서는 **대체 명령을 추측하지 않고** 지원 오류를
//! 반환합니다.

use std::ffi::OsString;
use std::path::Path;

use crate::command::{GitCommandFailure, GitCommandResult};
use crate::identity::{resolve_commit_identity, IdentityReadError};
use crate::runner::{argv, GitOutput, GitRunError};
use crate::trust::{GatedRunError, GitExec};
use crate::version::GitVersion;

/// 저장소 연산 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoError {
    /// Git 실행 실패(spawn·timeout 등).
    Run(GitRunError),
    /// trust gate가 적용된 실행 경로에서 신뢰되지 않은 프로젝트라 실행하지 않음(프로세스 생성 0).
    NotTrusted,
    /// Git 명령 비영 종료.
    Git(GitCommandFailure),
    /// `git init -b`를 지원하지 않는 버전(2.28 미만).
    InitBranchFlagUnsupported {
        /// major.
        major: u32,
        /// minor.
        minor: u32,
    },
}

impl std::fmt::Display for RepoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RepoError::Run(e) => write!(f, "Git 실행 실패: {e}"),
            RepoError::NotTrusted => write!(f, "{}", GatedRunError::ProjectNotTrusted),
            RepoError::Git(e) => write!(f, "{e}"),
            RepoError::InitBranchFlagUnsupported { major, minor } => write!(
                f,
                "이 Git 버전({major}.{minor})은 'git init -b'를 지원하지 않습니다(2.28+ 필요)"
            ),
        }
    }
}

impl std::error::Error for RepoError {}

impl From<GatedRunError> for RepoError {
    fn from(e: GatedRunError) -> RepoError {
        match e {
            GatedRunError::ProjectNotTrusted => RepoError::NotTrusted,
            GatedRunError::Run(run) => RepoError::Run(run),
        }
    }
}

/// 실행 후 성공을 요구합니다.
fn run_ok<G: GitExec + ?Sized>(
    git: &G,
    args: &[OsString],
    dir: &Path,
) -> Result<GitOutput, RepoError> {
    let output = git.exec(args, dir, None)?;
    let result = GitCommandResult::from(output)
        .require_success()
        .map_err(RepoError::Git)?;
    Ok(GitOutput {
        exit_code: result.exit_code(),
        stdout: result.stdout().to_vec(),
        stderr: result.stderr().to_vec(),
    })
}

/// `-b` 플래그를 지원하는 최소 Git 버전.
const INIT_BRANCH_MIN: (u32, u32) = (2, 28);

/// 주어진 디렉터리에서 `git init -b main`을 실행합니다.
///
/// Git 버전이 2.28 미만이면 `-b`를 지원하지 않으므로 **대체 명령을 추측하지 않고**
/// [`RepoError::InitBranchFlagUnsupported`]를 반환합니다(Git을 실행하지도 않음).
pub fn git_init_main<G: GitExec + ?Sized>(
    runner: &G,
    version: &GitVersion,
    dir: &Path,
) -> Result<(), RepoError> {
    if (version.major, version.minor) < INIT_BRANCH_MIN {
        return Err(RepoError::InitBranchFlagUnsupported {
            major: version.major,
            minor: version.minor,
        });
    }
    run_ok(runner, &argv(["init", "-b", "main"]), dir)?;
    Ok(())
}

/// 사용자 identity(`user.name`/`user.email`) 존재 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdentityStatus {
    /// 이름·이메일 모두 있음.
    Present,
    /// 일부 누락.
    Missing {
        /// `user.name` 누락.
        name_missing: bool,
        /// `user.email` 누락.
        email_missing: bool,
    },
}

/// staging 후 커밋 준비 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitReadiness {
    /// 커밋 진행 가능.
    Ready,
    /// identity 누락으로 커밋 단계 중단(파일은 그대로 둠).
    HaltedMissingIdentity {
        /// `user.name` 누락.
        name_missing: bool,
        /// `user.email` 누락.
        email_missing: bool,
    },
}

/// `git add --all`로 모든 변경을 stage 합니다.
pub fn git_add_all<G: GitExec + ?Sized>(runner: &G, dir: &Path) -> Result<(), RepoError> {
    run_ok(runner, &argv(["add", "--all"]), dir)?;
    Ok(())
}

/// commit identity가 명시적으로 설정되어 있는지 검사합니다(읽기 전용).
///
/// 커밋 흐름의 [`check_commit_identity`](crate::commit::check_commit_identity)와 같은 해석
/// ([`crate::identity`]: `GIT_AUTHOR_*`/`GIT_COMMITTER_*` 환경 → `author.*`/`committer.*` →
/// `user.*` → `EMAIL`)을 씁니다. 손상된 config처럼 `git config`가 종료 코드 1 이외로 실패하면
/// 누락으로 숨기지 않고 [`RepoError::Git`]을 반환합니다.
pub fn check_user_identity<G: GitExec + ?Sized>(
    runner: &G,
    dir: &Path,
) -> Result<IdentityStatus, RepoError> {
    match resolve_commit_identity(runner, dir) {
        Ok(None) => Ok(IdentityStatus::Present),
        Ok(Some(missing)) => Ok(IdentityStatus::Missing {
            name_missing: missing.name_missing,
            email_missing: missing.email_missing,
        }),
        Err(IdentityReadError::Gate(e)) => Err(e.into()),
        Err(IdentityReadError::Git(failure)) => Err(RepoError::Git(failure)),
    }
}

/// `git clone -- <url> <dest>`를 실행합니다(argv, shell 없음).
///
/// `--`로 URL이 플래그로 해석되지 않게 하고, `dest`를 명시합니다. cwd는 `dest`의 부모입니다.
pub fn git_clone<G: GitExec + ?Sized>(runner: &G, url: &str, dest: &Path) -> Result<(), RepoError> {
    let cwd = dest.parent().unwrap_or(dest);
    run_ok(runner, &clone_args(url, dest), cwd)?;
    Ok(())
}

fn clone_args(url: &str, dest: &Path) -> [OsString; 4] {
    [
        OsString::from("clone"),
        OsString::from("--"),
        OsString::from(url),
        dest.as_os_str().to_os_string(),
    ]
}

/// 새 checkout을 만드는 동안 취소하면 Git 프로세스 트리까지 종료합니다.
pub fn git_clone_cancellable(
    runner: &crate::runner::GitRunner,
    url: &str,
    dest: &Path,
    cancel: &crate::cancel::GitCancelToken,
) -> Result<(), RepoError> {
    let output = runner
        .run_cancellable(
            &clone_args(url, dest),
            dest.parent().unwrap_or(dest),
            cancel,
        )
        .map_err(RepoError::Run)?;
    GitCommandResult::from(output)
        .require_success()
        .map_err(RepoError::Git)?;
    Ok(())
}

/// 최초 커밋 메시지(고정).
pub const INITIAL_COMMIT_MESSAGE: &str = "New Stellar project initialized";

/// 주어진 메시지로 커밋합니다(argv). identity는 호출 전에 보장되어야 합니다.
pub fn git_commit<G: GitExec + ?Sized>(
    runner: &G,
    dir: &Path,
    message: &str,
) -> Result<(), RepoError> {
    run_ok(runner, &argv(["commit", "-m", message]), dir)?;
    Ok(())
}

/// 최초 커밋([`INITIAL_COMMIT_MESSAGE`])을 생성합니다.
pub fn create_initial_commit<G: GitExec + ?Sized>(runner: &G, dir: &Path) -> Result<(), RepoError> {
    git_commit(runner, dir, INITIAL_COMMIT_MESSAGE)
}

/// 기본 파일을 `git add --all` 한 뒤 identity를 검사해 커밋 준비 상태를 반환합니다.
///
/// identity가 누락되면 **파일은 그대로 두고**(롤백하지 않음) `HaltedMissingIdentity`를
/// 반환합니다. 실제 커밋(IV.4.6)은 `Ready`일 때만 진행합니다.
pub fn stage_and_check_identity<G: GitExec + ?Sized>(
    runner: &G,
    dir: &Path,
) -> Result<CommitReadiness, RepoError> {
    git_add_all(runner, dir)?;
    match check_user_identity(runner, dir)? {
        IdentityStatus::Present => Ok(CommitReadiness::Ready),
        IdentityStatus::Missing {
            name_missing,
            email_missing,
        } => Ok(CommitReadiness::HaltedMissingIdentity {
            name_missing,
            email_missing,
        }),
    }
}
