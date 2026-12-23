//! 프로젝트 신뢰 gate (XIV.1.1).
//!
//! 저장소 내부에서의 Git 실행은 hooks·filters·fsmonitor·외부 driver 같은 **저장소가 지정한
//! 프로그램**을 실행할 수 있습니다. 그래서 **신뢰된(trusted) 프로젝트에서만** [`GitRunner`]를
//! 활성화하고, 신뢰되지 않은 상태에서는 모든 Git command request를 프로세스 생성 **전에**
//! [`GatedRunError::ProjectNotTrusted`]로 거부합니다.
//!
//! 신뢰 상태의 원본은 project crate의 trust store(IV.5.2)입니다. git-porcelain은 project crate에
//! 의존할 수 없으므로, 호출자가 그 상태를 [`GitTrust`]로 변환해 공급합니다.
//!
//! 이 crate의 Git 실행 경로는 다음 세 가지뿐이며, 모두 [`GitRunner`](argv, 환경 allowlist,
//! timeout, 취소)를 거칩니다.
//!
//! 1. **기존 저장소 연산**(위치 판별·status·snapshot·commit·remote 등 XIV.* 이후 연산): 공개 API가
//!    [`GatedGitRunner`]만 받으므로 trust gate를 거치지 않고는 실행할 수 없습니다.
//! 2. **bootstrap 연산**([`repo`](crate::repo)의 init·add·최초 commit·clone): [`GitExec`]를 받아
//!    [`GatedGitRunner`]로도 호출할 수 있습니다. 다만 프로젝트 생성·clone 흐름(project crate)은
//!    아직 신뢰 상태가 없는 단계라 [`GitRunner`]를 직접 넘깁니다. 대상은 Stellar가 방금 만든 빈
//!    디렉터리이거나 새로 clone하는 경로이므로 저장소가 지정한 config·hooks가 아직 없습니다.
//!    **즉 gate를 거치지 않는 경로가 존재하며**, 기존 저장소에 이 경로를 쓰면 안 됩니다.
//! 3. **환경 probe**(버전·capability·LFS): 저장소 밖 중립 디렉터리에서
//!    [`GitRunner::isolated_from_repositories`]로 저장소 탐색을 끈 채 실행하므로 gate 대상이
//!    아닙니다.
//!
//! 신뢰 등록은 Git 전역 설정을 변경하지 않습니다(gate는 메모리 상태만 가집니다).

use std::ffi::OsString;
use std::path::Path;

use crate::cancel::GitCancelToken;
use crate::runner::{GitOutput, GitRunError, GitRunner};

mod sealed {
    /// [`super::GitExec`] 외부 구현 차단.
    pub trait Sealed {}
    impl Sealed for crate::runner::GitRunner {}
    impl Sealed for super::GatedGitRunner {}
}

/// bootstrap 연산이 받는 Git 실행 경로([`GatedGitRunner`] 또는 [`GitRunner`]).
///
/// 외부에서 구현할 수 없습니다(sealed). [`GatedGitRunner`] 구현은 trust gate를 적용하고,
/// [`GitRunner`] 구현은 gate 없이 실행합니다(모듈 문서의 bootstrap 경로).
pub trait GitExec: sealed::Sealed {
    /// argv·cwd로 Git을 실행합니다. `input`이 있으면 stdin으로 전달합니다.
    fn exec(
        &self,
        args: &[OsString],
        cwd: &Path,
        input: Option<&[u8]>,
    ) -> Result<GitOutput, GatedRunError>;

    /// 자식 Git 프로세스가 보게 될 환경 변수 값([`GitRunner::child_env_var`]).
    fn child_env_var(&self, name: &str) -> Option<OsString>;
}

impl GitExec for GitRunner {
    fn exec(
        &self,
        args: &[OsString],
        cwd: &Path,
        input: Option<&[u8]>,
    ) -> Result<GitOutput, GatedRunError> {
        match input {
            Some(bytes) => self.run_with_input(args, cwd, bytes),
            None => self.run(args, cwd),
        }
        .map_err(GatedRunError::Run)
    }

    fn child_env_var(&self, name: &str) -> Option<OsString> {
        GitRunner::child_env_var(self, name)
    }
}

impl GitExec for GatedGitRunner {
    fn exec(
        &self,
        args: &[OsString],
        cwd: &Path,
        input: Option<&[u8]>,
    ) -> Result<GitOutput, GatedRunError> {
        match input {
            Some(bytes) => self.run_with_input(args, cwd, bytes),
            None => self.run(args, cwd),
        }
    }

    fn child_env_var(&self, name: &str) -> Option<OsString> {
        self.runner.child_env_var(name)
    }
}

/// Git 실행 관점의 프로젝트 신뢰 상태(호출자가 project trust store에서 변환해 공급).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitTrust {
    /// 사용자가 신뢰한 프로젝트: Git 실행 허용.
    Trusted,
    /// 신뢰되지 않은 프로젝트(기본값): 모든 Git 실행 거부.
    NotTrusted,
}

/// gate를 거친 Git 실행 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GatedRunError {
    /// 신뢰되지 않은 프로젝트라 Git을 실행하지 않음(프로세스 생성 0).
    ProjectNotTrusted,
    /// 신뢰된 상태에서 Git 실행 자체가 실패함.
    Run(GitRunError),
}

impl std::fmt::Display for GatedRunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GatedRunError::ProjectNotTrusted => {
                f.write_str("신뢰되지 않은 프로젝트에서는 Git 명령을 실행하지 않습니다")
            }
            GatedRunError::Run(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for GatedRunError {}

/// 신뢰 상태에 따라 [`GitRunner`]를 활성화·비활성화하는 gate.
#[derive(Debug, Clone)]
pub struct GatedGitRunner {
    runner: GitRunner,
    trust: GitTrust,
}

impl GatedGitRunner {
    /// 실행기와 현재 신뢰 상태로 gate를 만듭니다.
    pub fn new(runner: GitRunner, trust: GitTrust) -> GatedGitRunner {
        GatedGitRunner { runner, trust }
    }

    /// 현재 신뢰 상태.
    pub fn trust(&self) -> GitTrust {
        self.trust
    }

    /// 신뢰 상태를 갱신합니다(사용자가 신뢰를 부여·철회한 뒤 호출).
    pub fn set_trust(&mut self, trust: GitTrust) {
        self.trust = trust;
    }

    /// Git 실행이 활성화되어 있는지(= trusted).
    pub fn is_enabled(&self) -> bool {
        self.trust == GitTrust::Trusted
    }

    /// trusted일 때만 내부 실행기를 빌려줍니다. untrusted면 [`GatedRunError::ProjectNotTrusted`].
    pub fn runner(&self) -> Result<&GitRunner, GatedRunError> {
        match self.trust {
            GitTrust::Trusted => Ok(&self.runner),
            GitTrust::NotTrusted => Err(GatedRunError::ProjectNotTrusted),
        }
    }

    /// trusted일 때만 Git을 실행합니다. untrusted면 **프로세스를 만들지 않고** 거부합니다.
    pub fn run(&self, args: &[OsString], cwd: &Path) -> Result<GitOutput, GatedRunError> {
        self.runner()?.run(args, cwd).map_err(GatedRunError::Run)
    }

    /// trusted일 때만 stdin 입력과 함께 실행합니다(XIV.8.2). untrusted면 프로세스를 만들지 않습니다.
    pub fn run_with_input(
        &self,
        args: &[OsString],
        cwd: &Path,
        input: &[u8],
    ) -> Result<GitOutput, GatedRunError> {
        self.runner()?
            .run_with_input(args, cwd, input)
            .map_err(GatedRunError::Run)
    }

    /// trusted일 때만 stdout buffer를 미리 잡고 stdin 입력과 함께 실행합니다
    /// ([`GitRunner::run_with_input_sized`]). untrusted면 프로세스를 만들지 않습니다.
    pub fn run_with_input_sized(
        &self,
        args: &[OsString],
        cwd: &Path,
        input: &[u8],
        stdout_capacity: usize,
    ) -> Result<GitOutput, GatedRunError> {
        self.runner()?
            .run_with_input_sized(args, cwd, input, stdout_capacity)
            .map_err(GatedRunError::Run)
    }

    /// trusted일 때만 취소 가능한 실행을 합니다(XIV.1.4). untrusted면 프로세스를 만들지 않습니다.
    pub fn run_cancellable(
        &self,
        args: &[OsString],
        cwd: &Path,
        cancel: &GitCancelToken,
    ) -> Result<GitOutput, GatedRunError> {
        self.runner()?
            .run_cancellable(args, cwd, cancel)
            .map_err(GatedRunError::Run)
    }

    /// trusted일 때만 stderr를 streaming하며 취소 가능하게 실행합니다(XXVI.1.2). untrusted면 프로세스를
    /// 만들지 않습니다.
    pub fn run_streaming_stderr(
        &self,
        args: &[OsString],
        cwd: &Path,
        cancel: &GitCancelToken,
        on_stderr: &mut dyn FnMut(&[u8]),
    ) -> Result<GitOutput, GatedRunError> {
        self.runner()?
            .run_streaming_stderr(args, cwd, cancel, on_stderr)
            .map_err(GatedRunError::Run)
    }

    pub(crate) fn run_with_checked_input(
        &self,
        args: &[OsString],
        cwd: &Path,
        input: &[u8],
        cancel: &GitCancelToken,
        check: crate::runner::InputCheck<'_>,
    ) -> Result<GitOutput, GatedRunError> {
        self.runner()?
            .run_with_checked_input(args, cwd, input, cancel, check)
            .map_err(GatedRunError::Run)
    }

    /// 내부 실행기의 프로세스 생성 시도 횟수(gate 거부는 세지 않음).
    pub fn spawn_count(&self) -> u64 {
        self.runner.spawn_count()
    }
}
