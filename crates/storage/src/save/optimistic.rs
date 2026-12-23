//! 저장 전 optimistic base check (V.5.2).
//!
//! SavePlan은 특정 base generation 위에서 계산된 결과입니다. 계획 수립과 실행
//! 사이에 current pointer가 다른 세대로 바뀌었으면(다른 창·프로세스의 저장,
//! Git 조작 등) 그 계획은 무효입니다. 실행기(V.5.3)는 **어떤 write도 시작하기
//! 전에** 이 검사를 통과해야 합니다 — stale base에서는 chunk 파일이 하나도
//! 생기지 않습니다.

use std::fmt;
use std::path::Path;

use crate::generation::current::{read_current_pointer, CurrentPointerError};
use crate::hash::ContentHash;

use super::plan::SavePlan;

/// optimistic check 실패.
#[derive(Debug)]
pub enum BaseCheckError {
    /// current pointer가 계획의 base와 다른 세대를 가리킵니다.
    StaleBase {
        /// 계획이 가정한 base manifest hash(첫 저장은 `None`).
        expected: Option<ContentHash>,
        /// 실제 current pointer(파일 없음은 `None`).
        found: Option<ContentHash>,
    },
    /// current pointer 읽기 실패(형식 위반·I/O).
    CurrentPointer(CurrentPointerError),
}

impl fmt::Display for BaseCheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BaseCheckError::StaleBase { expected, found } => {
                let show =
                    |h: &Option<ContentHash>| h.map_or("(없음)".to_string(), |h| h.to_string());
                write!(
                    f,
                    "base generation이 오래되었습니다: 계획 base {}, 현재 current {}",
                    show(expected),
                    show(found)
                )
            }
            BaseCheckError::CurrentPointer(e) => write!(f, "current pointer 오류: {e}"),
        }
    }
}

impl std::error::Error for BaseCheckError {}

/// current pointer가 계획의 base generation과 일치하는지 검사합니다.
///
/// - 계획 base가 있으면: current pointer가 정확히 그 hash여야 합니다.
/// - 첫 저장(base 없음)이면: current pointer 파일이 없어야 합니다.
///
/// 일치하지 않으면 [`BaseCheckError::StaleBase`] — 호출자는 write를 시작하면
/// 안 됩니다.
pub fn check_base_generation(root: &Path, plan: &SavePlan) -> Result<(), BaseCheckError> {
    check_base_manifest(root, plan.base_manifest_hash)
}

/// 열린 문서가 기억하는 manifest hash를 현재 포인터와 대조합니다.
pub fn check_base_manifest(
    root: &Path,
    expected: Option<ContentHash>,
) -> Result<(), BaseCheckError> {
    let found = match read_current_pointer(root) {
        Ok(hash) => Some(hash),
        Err(CurrentPointerError::Missing { .. }) => None,
        Err(e) => return Err(BaseCheckError::CurrentPointer(e)),
    };
    if found != expected {
        return Err(BaseCheckError::StaleBase { expected, found });
    }
    Ok(())
}
