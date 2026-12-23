//! 설치 후 재탐지·재probe (IV.3.8).
//!
//! 설치 프로세스 종료 후([`GitInstallationState::ReprobeRequired`]) Git executable을 **다시
//! 탐지**(IV.3.1)하고 **버전을 재probe**(IV.3.2)해 상태를 전이합니다. 재탐지·재probe는 모두
//! in-process로 수행하므로 **앱 재시작을 요구하지 않습니다**.

use crate::discovery::{discover_git, GitDiscoveryConfig};
use crate::install_state::{GitInstallEvent, GitInstallationState, TransitionError};
use crate::version::{probe_git_version, GitVersion};

/// probe 결과(주입)를 받아 상태를 전이합니다.
///
/// `probe`가 `Some(version)`이면 `is_supported`로 지원 여부를 판정해 Available/UnsupportedVersion
/// 으로, `None`이면 Missing으로 전이합니다. 전이는 [`GitInstallationState::apply`]를 따릅니다.
pub fn reprobe_into_state(
    state: &GitInstallationState,
    probe: impl FnOnce() -> Option<GitVersion>,
    is_supported: impl FnOnce(&GitVersion) -> bool,
) -> Result<GitInstallationState, TransitionError> {
    let event = match probe() {
        Some(version) => {
            let supported = is_supported(&version);
            GitInstallEvent::ProbeFound { version, supported }
        }
        None => GitInstallEvent::ProbeMissing,
    };
    state.apply(event)
}

/// 실제 파일시스템으로 재탐지·재probe 합니다(앱 재시작 불요).
///
/// Git을 탐지·probe해서 성공하면 `is_supported`로 지원 여부를 판정해 상태를 전이합니다.
pub fn reprobe_with_filesystem(
    state: &GitInstallationState,
    config: &GitDiscoveryConfig,
    is_supported: impl FnOnce(&GitVersion) -> bool,
) -> Result<GitInstallationState, TransitionError> {
    reprobe_into_state(
        state,
        || discover_git(config).and_then(|path| probe_git_version(&path).ok()),
        is_supported,
    )
}
