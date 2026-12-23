//! Git 명령 결과 (IV.3.4).
//!
//! [`GitCommandResult`]는 Git 실행의 **exit code, stdout, stderr를 모두 보존**합니다. 비영
//! 종료를 자동으로 "문자열 성공"으로 바꾸지 않습니다 — 성공이 필요한 호출자는
//! [`GitCommandResult::require_success`]로 **명시적으로** 실패를 다뤄야 합니다.
//!
//! [`GitOutput`](crate::runner::GitOutput)(원시 캡처)을 감싸 의미 계층을 더합니다.

use std::borrow::Cow;

use crate::decode::GitText;
use crate::runner::GitOutput;

/// Git 명령 결과(exit code·stdout·stderr 보존).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCommandResult {
    output: GitOutput,
}

impl GitCommandResult {
    /// 원시 [`GitOutput`]에서 명령 결과를 만듭니다.
    pub fn new(output: GitOutput) -> GitCommandResult {
        GitCommandResult { output }
    }

    /// 종료 코드(시그널 종료면 `None`).
    pub fn exit_code(&self) -> Option<i32> {
        self.output.exit_code
    }

    /// stdout 원시 바이트.
    pub fn stdout(&self) -> &[u8] {
        &self.output.stdout
    }

    /// stderr 원시 바이트.
    pub fn stderr(&self) -> &[u8] {
        &self.output.stderr
    }

    /// 종료 코드가 정확히 0이면 성공.
    pub fn succeeded(&self) -> bool {
        self.output.exit_code == Some(0)
    }

    /// stdout을 UTF-8 lossy 문자열로 봅니다(편의용; 원시 바이트가 정본).
    pub fn stdout_lossy(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.output.stdout)
    }

    /// stderr를 UTF-8 lossy 문자열로 봅니다.
    pub fn stderr_lossy(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.output.stderr)
    }

    /// stdout을 UTF-8 우선 디코딩합니다(원시 바이트 보존, 대체 문자 여부 구분, XIV.1.5).
    pub fn stdout_text(&self) -> GitText {
        GitText::from_bytes(&self.output.stdout)
    }

    /// stderr를 UTF-8 우선 디코딩합니다(원시 바이트 보존, 대체 문자 여부 구분, XIV.1.5).
    pub fn stderr_text(&self) -> GitText {
        GitText::from_bytes(&self.output.stderr)
    }

    /// 성공이면 결과를, 비영 종료면 [`GitCommandFailure`]를 반환합니다.
    ///
    /// 비영 종료를 자동으로 성공으로 바꾸지 않으므로, 호출자는 실패를 무시할 수 없습니다.
    pub fn require_success(self) -> Result<GitCommandResult, GitCommandFailure> {
        if self.succeeded() {
            Ok(self)
        } else {
            Err(GitCommandFailure {
                exit_code: self.output.exit_code,
                stdout: self.output.stdout,
                stderr: self.output.stderr,
            })
        }
    }
}

impl From<GitOutput> for GitCommandResult {
    fn from(output: GitOutput) -> GitCommandResult {
        GitCommandResult::new(output)
    }
}

/// 비영 종료한 Git 명령의 보존된 실패 정보.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCommandFailure {
    /// 종료 코드(시그널 종료면 `None`).
    pub exit_code: Option<i32>,
    /// stdout 원시 바이트(보존).
    pub stdout: Vec<u8>,
    /// stderr 원시 바이트(보존).
    pub stderr: Vec<u8>,
}

impl std::fmt::Display for GitCommandFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Git 명령 비영 종료(code={:?}): {}",
            self.exit_code,
            String::from_utf8_lossy(&self.stderr).trim()
        )
    }
}

impl std::error::Error for GitCommandFailure {}
