//! 저장 commit: current pointer 전환 (V.5.4).
//!
//! prepare(V.5.3)가 끝난 뒤 **마지막 단계**로 current pointer를 새 manifest
//! hash로 전환합니다. in-memory saved generation은 pointer 전환이 **성공한
//! 뒤에만** 갱신합니다 — 전환 실패 시 메모리 상태는 base generation을 그대로
//! 유지합니다.

use std::fmt;
use std::path::Path;

use crate::atomic_file::{NoopObserver, WriteObserver};
use crate::generation::current::{write_current_pointer_observed, CurrentPointerError};
use crate::hash::ContentHash;

use super::executor::PreparedSave;
use super::plan::SavePlan;

/// in-memory saved generation 상태.
///
/// 마지막으로 **디스크 전환까지 성공한** 세대를 추적합니다. 문서 dirty 판정과
/// 다음 SavePlan의 base가 이 값을 사용합니다.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SavedGenerationState {
    saved: Option<(u64, ContentHash)>,
}

impl SavedGenerationState {
    /// 열린 세대로 초기화합니다(저장 이력이 없으면 `None`).
    pub fn new(saved: Option<(u64, ContentHash)>) -> SavedGenerationState {
        SavedGenerationState { saved }
    }

    /// 마지막으로 저장 성공한 (generation number, manifest hash).
    pub fn saved(&self) -> Option<(u64, ContentHash)> {
        self.saved
    }
}

/// commit 실패.
#[derive(Debug)]
pub enum CommitError {
    /// current pointer 전환 실패. 메모리 상태는 갱신되지 않았습니다.
    PointerSwitch(CurrentPointerError),
}

impl fmt::Display for CommitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CommitError::PointerSwitch(e) => write!(f, "current pointer 전환 실패: {e}"),
        }
    }
}

impl std::error::Error for CommitError {}

/// current pointer를 새 manifest로 전환하고, 성공 시에만 메모리 상태를 갱신합니다.
pub fn commit_save(
    root: &Path,
    plan: &SavePlan,
    prepared: &PreparedSave,
    memory: &mut SavedGenerationState,
) -> Result<(), CommitError> {
    commit_save_observed(root, plan, prepared, memory, &mut NoopObserver)
}

/// [`commit_save`]에 pointer 쓰기 단계 관찰자를 주입한 버전(fault injection 테스트용).
pub fn commit_save_observed(
    root: &Path,
    plan: &SavePlan,
    prepared: &PreparedSave,
    memory: &mut SavedGenerationState,
    observer: &mut dyn WriteObserver,
) -> Result<(), CommitError> {
    write_current_pointer_observed(root, &prepared.manifest_hash, observer)
        .map_err(CommitError::PointerSwitch)?;
    // pointer 전환 성공 후에만 in-memory saved generation 갱신.
    memory.saved = Some((plan.target_generation, prepared.manifest_hash));
    Ok(())
}
