//! 종단 시나리오를 한 테스트 프로그램으로 실행합니다.

mod e2e_autosave_crash_recovery;
mod e2e_common;
mod e2e_new_project_reopen;
mod e2e_two_windows_stale_save;
#[cfg(unix)] // Windows 경로는 보류 상태라 검증하지 않습니다(ADR-0006).
mod git_trust_gate;
mod library_common;
mod library_lock_integrity;
#[cfg(unix)] // Windows 경로는 보류 상태라 검증하지 않습니다(ADR-0006).
mod library_product_open;
mod style_defaults_layout;
