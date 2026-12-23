//! 제출 전 오래된 snapshot 감지 (XI.1.6).
//!
//! 오래된 렌더 결과는 세대 번호([`SceneRevision`])로 폐기합니다(아키텍처 §9.3).
//! [`LatestSceneRevision`]은 document thread와 render thread가 공유하는 atomic 최신 세대 번호입니다.
//!
//! - document thread는 snapshot을 render thread에 넘기기 **전에** [`LatestSceneRevision::publish`]로
//!   그 세대를 알립니다. 값은 단조 증가하며(`fetch_max`), 늦게 도착한 더 작은 값은 무시됩니다.
//! - render thread는 GPU 명령을 제출하기 **직전**에 [`LatestSceneRevision::check`]를 호출합니다.
//!   그 사이 더 새로운 세대가 알려졌으면 [`PresentCheck::Discard`]를 받고 제출하지 않습니다.
//!
//! 두 연산 모두 lock 없이 atomic 하나만 씁니다. document thread는 render thread를 기다리지 않습니다.
//! present 대기열 깊이 제한(최대 1)은 frame scheduler(XI.5.5)가 이 판정을 써서 구현합니다.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use stellar_core_types::revision::SceneRevision;

use crate::handle::SnapshotHandle;

/// 제출 직전 판정.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentCheck {
    /// 알려진 최신 세대입니다. 제출(present 후보)해도 됩니다.
    Present {
        /// 후보 세대.
        revision: SceneRevision,
    },
    /// 더 새로운 세대가 알려져 이 결과는 오래되었습니다. 제출하지 않고 폐기합니다.
    Discard {
        /// 폐기할 세대.
        stale: SceneRevision,
        /// 판정 시점의 최신 세대.
        latest: SceneRevision,
    },
}

impl PresentCheck {
    /// 제출해도 되면 참입니다.
    pub const fn is_present(&self) -> bool {
        matches!(self, PresentCheck::Present { .. })
    }
}

/// document thread와 render thread가 공유하는 최신 scene 세대 번호.
///
/// 복제하면 같은 값을 공유합니다. 0은 "아직 없음"입니다(scene revision은 1부터, XI.1.3).
#[derive(Debug, Clone, Default)]
pub struct LatestSceneRevision(Arc<AtomicU64>);

impl LatestSceneRevision {
    /// 아직 알려진 세대가 없는 상태.
    pub fn new() -> LatestSceneRevision {
        LatestSceneRevision(Arc::new(AtomicU64::new(0)))
    }

    /// 새 세대를 알립니다. 반환값은 알림 후의 최신 세대입니다(더 작은 값이면 기존 값 유지).
    pub fn publish(&self, revision: SceneRevision) -> SceneRevision {
        let previous = self.0.fetch_max(revision.0, Ordering::AcqRel);
        SceneRevision(previous.max(revision.0))
    }

    /// 지금까지 알려진 최신 세대.
    pub fn latest(&self) -> Option<SceneRevision> {
        match self.0.load(Ordering::Acquire) {
            0 => None,
            value => Some(SceneRevision(value)),
        }
    }

    /// `candidate` 세대 결과를 제출해도 되는지 판정합니다.
    ///
    /// 알려진 최신 세대보다 작으면 폐기, 같거나 크면(아직 알리기 전 세대 포함) 제출입니다.
    pub fn check(&self, candidate: SceneRevision) -> PresentCheck {
        let latest = self.0.load(Ordering::Acquire);
        if candidate.0 < latest {
            PresentCheck::Discard {
                stale: candidate,
                latest: SceneRevision(latest),
            }
        } else {
            PresentCheck::Present {
                revision: candidate,
            }
        }
    }

    /// handle이 가리키는 snapshot 세대로 [`LatestSceneRevision::check`]를 호출합니다.
    pub fn check_handle(&self, handle: &SnapshotHandle) -> PresentCheck {
        self.check(handle.scene_revision())
    }
}
