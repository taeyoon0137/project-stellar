//! 프로젝트 저장소 open과 읽기 전용 recovery (V.4.6).
//!
//! open 흐름:
//!
//! 1. current generation 로드(V.4.4)를 시도합니다. 성공하면 정상 open입니다.
//! 2. 실패하면 fallback scanner(V.4.5)로 최신 정상 세대를 찾습니다. 찾으면
//!    **읽기 전용 recovery** 결과를 반환합니다 — current pointer를 자동으로
//!    바꾸지 않습니다(복구 확정은 사용자 결정·저장 경로 소관).
//! 3. 정상 세대가 하나도 없으면 오류입니다.
//!
//! open은 어떤 경로로도 디스크 bytes를 변경하지 않습니다.

use std::fmt;
use std::path::Path;

use stellar_core_types::ids::StableId;

use super::loader::{load_current_generation, LoadError, LoadedGeneration};
use super::scanner::{scan_latest_valid_generation, ScanError};

/// open 결과.
#[derive(Debug)]
pub enum OpenOutcome {
    /// current generation이 정상입니다.
    Current(LoadedGeneration),
    /// current가 손상되어 정상 세대로 fallback했습니다. **읽기 전용**입니다 —
    /// current pointer는 변경되지 않았습니다.
    ReadOnlyRecovery {
        /// fallback으로 선택된 정상 세대.
        fallback: LoadedGeneration,
        /// current 로드가 실패한 원인.
        current_error: LoadError,
    },
}

/// open 실패.
#[derive(Debug)]
pub enum OpenError {
    /// current도 손상이고 정상 fallback 세대도 없습니다.
    NoValidGeneration {
        /// current 로드가 실패한 원인.
        current_error: LoadError,
    },
    /// fallback scan 자체가 실패했습니다(디렉터리 접근 오류).
    Scan(ScanError),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpenError::NoValidGeneration { current_error } => {
                write!(
                    f,
                    "정상 세대를 찾을 수 없습니다 (current 오류: {current_error})"
                )
            }
            OpenError::Scan(e) => write!(f, "fallback scan 실패: {e}"),
        }
    }
}

impl std::error::Error for OpenError {}

/// 프로젝트 저장소를 엽니다. 디스크 bytes를 변경하지 않습니다.
pub fn open_project_storage(
    root: &Path,
    expected_project_id: StableId,
) -> Result<OpenOutcome, OpenError> {
    let current_error = match load_current_generation(root, expected_project_id) {
        Ok(loaded) => return Ok(OpenOutcome::Current(loaded)),
        Err(e) => e,
    };
    match scan_latest_valid_generation(root, expected_project_id) {
        Ok(Some(fallback)) => Ok(OpenOutcome::ReadOnlyRecovery {
            fallback,
            current_error,
        }),
        Ok(None) => Err(OpenError::NoValidGeneration { current_error }),
        Err(e) => Err(OpenError::Scan(e)),
    }
}
