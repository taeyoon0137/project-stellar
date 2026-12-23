//! 저장 취소 token과 전체 저장 파이프라인 (V.5.5).
//!
//! 취소 정책:
//!
//! - prepare(V.5.3)의 **각 단계 직전**과 pointer 전환 **직전**에 취소를 확인합니다.
//! - pointer 전환(V.5.4)이 시작된 이후에는 취소를 **무시**하고 완료 또는 실패까지
//!   진행합니다 — 전환은 atomic replace 하나이므로 중간 취소가 의미상 불가능하고,
//!   "절반 전환" 상태를 만들지 않기 위함입니다.

use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::atomic_file::WriteObserver;

use super::commit::{commit_save_observed, CommitError, SavedGenerationState};
use super::executor::{prepare_save, SaveExecError, SaveObserver, SaveStage};
use super::plan::SavePlan;

/// 저장 취소 token. 복제해 다른 스레드에서 `cancel()` 할 수 있습니다.
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    flag: Arc<AtomicBool>,
}

impl CancelToken {
    /// 새 token(미취소 상태).
    pub fn new() -> CancelToken {
        CancelToken::default()
    }

    /// 취소를 요청합니다.
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::Release);
    }

    /// 취소 여부.
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }
}

/// 취소가 확인된 지점.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CancelPoint {
    /// prepare 단계 직전.
    BeforeStage(SaveStage),
    /// pointer 전환 직전(마지막 취소 지점).
    BeforePointerSwitch,
}

impl fmt::Display for CancelPoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CancelPoint::BeforeStage(stage) => write!(f, "{stage} 직전"),
            CancelPoint::BeforePointerSwitch => f.write_str("pointer 전환 직전"),
        }
    }
}

/// 전체 저장 파이프라인 오류.
#[derive(Debug)]
pub enum SaveRunError {
    /// 취소되었습니다. current generation은 그대로입니다.
    Cancelled {
        /// 취소가 확인된 지점.
        point: CancelPoint,
    },
    /// prepare 실패(V.5.3).
    Exec(SaveExecError),
    /// commit 실패(V.5.4). 메모리 상태는 갱신되지 않았습니다.
    Commit(CommitError),
}

impl fmt::Display for SaveRunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SaveRunError::Cancelled { point } => write!(f, "저장이 취소되었습니다: {point}"),
            SaveRunError::Exec(e) => write!(f, "저장 준비 실패: {e}"),
            SaveRunError::Commit(e) => write!(f, "저장 commit 실패: {e}"),
        }
    }
}

impl std::error::Error for SaveRunError {}

/// prepare 관찰자에 취소 검사를 끼워 넣는 wrapper.
struct CancelCheck<'a> {
    token: &'a CancelToken,
    inner: &'a mut dyn SaveObserver,
    cancelled_at: Option<SaveStage>,
}

impl SaveObserver for CancelCheck<'_> {
    fn before(&mut self, stage: &SaveStage) -> std::io::Result<()> {
        if self.token.is_cancelled() {
            self.cancelled_at = Some(stage.clone());
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "저장 취소",
            ));
        }
        self.inner.before(stage)
    }

    fn before_file_stage(
        &mut self,
        op: &SaveStage,
        stage: crate::atomic_file::WriteStage,
    ) -> std::io::Result<()> {
        // 파일 내부 단계에서는 취소를 새로 확인하지 않고(원자 단위 유지)
        // 내부 관찰자의 주입만 전달합니다.
        self.inner.before_file_stage(op, stage)
    }
}

/// 저장 전체를 실행합니다: prepare(각 단계 취소 확인) → 취소 최종 확인 →
/// pointer 전환(취소 무시).
pub fn run_save(
    root: &Path,
    plan: &SavePlan,
    memory: &mut SavedGenerationState,
    cancel: &CancelToken,
) -> Result<(), SaveRunError> {
    let mut noop_prepare = super::executor::NoopSaveObserver;
    let mut noop_pointer = crate::atomic_file::NoopObserver;
    run_save_observed(
        root,
        plan,
        memory,
        cancel,
        &mut noop_prepare,
        &mut noop_pointer,
    )
}

/// [`run_save`]에 prepare·pointer 관찰자를 주입한 버전(fault/취소 fixture 테스트용).
pub fn run_save_observed(
    root: &Path,
    plan: &SavePlan,
    memory: &mut SavedGenerationState,
    cancel: &CancelToken,
    prepare_observer: &mut dyn SaveObserver,
    pointer_observer: &mut dyn WriteObserver,
) -> Result<(), SaveRunError> {
    let mut check = CancelCheck {
        token: cancel,
        inner: prepare_observer,
        cancelled_at: None,
    };
    let prepared = match prepare_save(root, plan, &mut check) {
        Ok(prepared) => prepared,
        Err(e) => {
            if let Some(stage) = check.cancelled_at {
                return Err(SaveRunError::Cancelled {
                    point: CancelPoint::BeforeStage(stage),
                });
            }
            return Err(SaveRunError::Exec(e));
        }
    };

    // pointer 전환 직전 마지막 취소 지점.
    if cancel.is_cancelled() {
        return Err(SaveRunError::Cancelled {
            point: CancelPoint::BeforePointerSwitch,
        });
    }

    // 이 지점부터 취소는 무시됩니다 — 완료 또는 실패까지 진행.
    commit_save_observed(root, plan, &prepared, memory, pointer_observer)
        .map_err(SaveRunError::Commit)
}
