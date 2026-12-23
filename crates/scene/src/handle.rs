//! render thread용 읽기 전용 snapshot handle (XI.1.5).
//!
//! document thread가 만든 [`SceneSnapshot`]은 [`SnapshotHandle`](`Arc<SceneSnapshot>`)로 render
//! thread에 넘어갑니다. 읽기 규칙은 다음과 같습니다(아키텍처 §9.3).
//!
//! - **잠금 없음**: snapshot은 생성 후 바뀌지 않고 내부 가변성(`Cell`·`Mutex` 등)이 없습니다.
//!   handle을 가진 thread는 `&SceneSnapshot`으로 바로 읽으며 어떤 lock도 잡지 않습니다.
//! - **가변 참조 없음**: handle은 `Deref`만 구현하고 `DerefMut`·`get_mut`을 제공하지 않습니다.
//!   scene API에는 `&mut self` 메서드가 없고, 갱신은 항상 새 snapshot을 만듭니다(XI.1.4).
//! - **수명은 참조 카운트**: 마지막 handle이 drop될 때 snapshot이 회수됩니다. 이전 snapshot을
//!   읽는 중인 render thread가 있으면 document thread가 새 snapshot을 만들어도 이전 값이 유효합니다.
//!   [`SnapshotLifetime`]으로 회수 여부를 관찰할 수 있습니다.
//!
//! 최신 handle을 render thread에 전달하는 lock-free handoff는 RenderThread(XII.1.3)가 구현합니다.
//!
//! handle로는 가변 참조를 얻을 수 없습니다(`DerefMut` 없음, 컴파일 실패 E0596).
//!
//! ```compile_fail,E0596
//! use stellar_scene::handle::SnapshotHandle;
//! use stellar_scene::SceneSnapshot;
//!
//! fn mutate(handle: &mut SnapshotHandle) {
//!     let _snapshot: &mut SceneSnapshot = &mut *handle;
//! }
//! ```
//!
//! 같은 코드에서 읽기 전용 참조는 허용됩니다.
//!
//! ```
//! use stellar_scene::handle::SnapshotHandle;
//! use stellar_scene::SceneSnapshot;
//!
//! fn read(handle: &mut SnapshotHandle) -> u64 {
//!     let snapshot: &SceneSnapshot = &*handle;
//!     snapshot.node_count()
//! }
//! ```

use std::ops::Deref;
use std::sync::{Arc, Weak};

use stellar_core_types::revision::SceneRevision;

use crate::snapshot::SceneSnapshot;

/// 공유 읽기 전용 snapshot handle. 복제는 참조 카운트 증가뿐입니다.
#[derive(Debug, Clone)]
pub struct SnapshotHandle(Arc<SceneSnapshot>);

impl SnapshotHandle {
    /// snapshot을 handle로 감쌉니다. 이후 snapshot은 handle을 통해서만 읽습니다.
    pub fn new(snapshot: SceneSnapshot) -> SnapshotHandle {
        SnapshotHandle(Arc::new(snapshot))
    }

    /// snapshot 읽기.
    pub fn snapshot(&self) -> &SceneSnapshot {
        &self.0
    }

    /// scene revision(세대 번호).
    pub fn scene_revision(&self) -> SceneRevision {
        self.0.scene_revision()
    }

    /// 같은 snapshot을 가리키면 참입니다.
    pub fn ptr_eq(&self, other: &SnapshotHandle) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// snapshot 회수 여부를 관찰하는 약한 참조. snapshot 수명을 늘리지 않습니다.
    pub fn lifetime(&self) -> SnapshotLifetime {
        SnapshotLifetime(Arc::downgrade(&self.0))
    }
}

impl Deref for SnapshotHandle {
    type Target = SceneSnapshot;

    fn deref(&self) -> &SceneSnapshot {
        &self.0
    }
}

/// snapshot 회수 관찰자(약한 참조).
#[derive(Debug, Clone)]
pub struct SnapshotLifetime(Weak<SceneSnapshot>);

impl SnapshotLifetime {
    /// 아직 handle이 하나라도 남아 있으면 참입니다.
    pub fn is_alive(&self) -> bool {
        self.0.strong_count() > 0
    }
}
