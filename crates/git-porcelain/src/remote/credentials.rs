//! 자격 증명 위임 (XIV.9.6).
//!
//! HTTPS 자격 증명은 시스템 Git credential helper(macOS Keychain 등), SSH는 사용자 SSH agent와 Git
//! 설정에 **위임**합니다(아키텍처 §24.5·§37.3). Stellar는 token·암호·개인 키를 저장하지 않습니다.
//!
//! - [`CredentialDelegation`]은 remote 명령 실행기에 필요한 환경만 더합니다: helper·ssh·agent가 쓰는
//!   `PATH`·`HOME`·`USER`·`LOGNAME`·`TMPDIR`·`SSH_AUTH_SOCK`(allowlist, 값은 사용자 환경 그대로)과
//!   `GIT_TERMINAL_PROMPT=0`(GUI에는 terminal이 없으므로 Git이 terminal prompt로 멈추지 않게 함).
//!   `credential.helper` 같은 Git config는 설정하지 않으며 token 환경 변수를 만들지 않습니다.
//! - askpass bridge가 필요할 때만 `GIT_ASKPASS`·`SSH_ASKPASS`(+`SSH_ASKPASS_REQUIRE=force`)로 bridge
//!   실행 파일을 지정합니다. bridge가 사용자 입력을 Git에 넘길 때는 [`AskpassSecret`]을 써서 한 번 쓰고
//!   즉시 메모리를 0으로 덮어씁니다(`Debug`·`Display`로 값이 나가지 않음).
//! - remote URL에 자격 증명이 든 경우는 연결 단계(XIV.9.2)에서 거부하고, 오류 텍스트는
//!   [`redact_credentials`](super::redact_credentials)로 가립니다.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::runner::GitRunner;

/// credential helper·SSH agent가 쓰는 환경 변수(값은 사용자 환경에서 그대로 전달).
pub const DELEGATED_ENV: [&str; 6] = ["PATH", "HOME", "USER", "LOGNAME", "TMPDIR", "SSH_AUTH_SOCK"];

/// 자격 증명 위임 정책.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CredentialDelegation {
    askpass_bridge: Option<PathBuf>,
}

impl CredentialDelegation {
    /// 시스템 Git(credential helper·SSH agent)에만 위임합니다.
    pub fn system_git() -> CredentialDelegation {
        CredentialDelegation::default()
    }

    /// prompt가 필요할 때 Git·ssh가 호출할 askpass bridge 실행 파일을 지정합니다.
    pub fn with_askpass_bridge(path: PathBuf) -> CredentialDelegation {
        CredentialDelegation {
            askpass_bridge: Some(path),
        }
    }

    /// 실행기에 더할 allowlist 이름.
    pub fn env_allowlist(&self) -> Vec<OsString> {
        DELEGATED_ENV.iter().map(OsString::from).collect()
    }

    /// 실행기에 더할 명시 환경.
    pub fn env_overrides(&self) -> Vec<(OsString, OsString)> {
        let mut env = vec![(OsString::from("GIT_TERMINAL_PROMPT"), OsString::from("0"))];
        if let Some(bridge) = &self.askpass_bridge {
            for key in ["GIT_ASKPASS", "SSH_ASKPASS"] {
                env.push((OsString::from(key), bridge.as_os_str().to_os_string()));
            }
            env.push((
                OsString::from("SSH_ASKPASS_REQUIRE"),
                OsString::from("force"),
            ));
        }
        env
    }

    /// remote 명령용 실행기를 만듭니다(spawn 계측 카운터 공유).
    pub fn apply(&self, runner: &GitRunner) -> GitRunner {
        runner
            .clone()
            .with_allowed_env(self.env_allowlist())
            .with_added_env(self.env_overrides())
    }
}

/// askpass bridge가 Git에 넘길 비밀값(한 번 쓰고 즉시 0으로 덮어씀).
pub struct AskpassSecret {
    bytes: Vec<u8>,
}

impl AskpassSecret {
    /// 비밀값을 받습니다(호출자는 원본 버퍼를 따로 남기지 않아야 합니다).
    pub fn new(bytes: Vec<u8>) -> AskpassSecret {
        AskpassSecret { bytes }
    }

    /// 값을 `out`(askpass stdout)에 한 번 쓰고 메모리를 덮어씁니다.
    pub fn write_once_to(mut self, out: &mut impl std::io::Write) -> std::io::Result<()> {
        let result = out.write_all(&self.bytes).and_then(|()| out.flush());
        self.wipe();
        result
    }

    /// 메모리를 0으로 덮어씁니다(최적화로 제거되지 않도록 volatile write).
    fn wipe(&mut self) {
        for b in self.bytes.iter_mut() {
            // SAFETY: `b`는 `self.bytes`가 소유한 유효한 `u8` 위치에 대한 고유 참조입니다.
            unsafe { std::ptr::write_volatile(b, 0) };
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
        self.bytes.clear();
    }
}

impl Drop for AskpassSecret {
    fn drop(&mut self) {
        self.wipe();
    }
}

impl std::fmt::Debug for AskpassSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AskpassSecret(<redacted>)")
    }
}
