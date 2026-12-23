//! 표시한 선택에 대한 코어 능력 mask와 문맥 메뉴를 열 때의 선택(UX.3.2·3.4).
//!
//! 메뉴 막대·캔버스 문맥 메뉴·레이어 문맥 메뉴는 이 mask 하나로 활성과 제목(Show·Unlock)을 정합니다. 실행 경로와 같은
//! 규칙 함수(`editable_selected_roots`, `unlocked_selected_roots`, `flag_targets`, `paste_parent`)를 쓰므로 활성인 항목은 코어가 받습니다.
use super::node_delete::{editable_selected_roots, unlocked_selected_roots, SelectionEditTarget};
use super::sidebar::{flag_targets, in_view, view_root, LayerFlag};
use super::*;

/// 선택 subtree를 삭제할 수 있습니다(View root가 아니고, 자신·조상·자손이 잠기지 않음).
pub const CAN_DELETE: u32 = 1;
/// 단일 선택 subtree를 복제할 수 있습니다(View root가 아니고 자신·조상이 잠기지 않음. 잠긴 자손은 막지 않음).
pub const CAN_DUPLICATE: u32 = 2;
/// 단일 선택 subtree를 클립보드로 복사할 수 있습니다(복제와 같은 규칙).
pub const CAN_COPY: u32 = 4;
/// 지금 선택에서 정한 부모에 붙여 넣을 수 있습니다(클립보드 내용은 셸이 확인).
pub const CAN_PASTE: u32 = 8;
/// 선택의 표시를 토글할 수 있습니다(D8).
pub const CAN_HIDE: u32 = 16;
/// 선택의 잠금을 토글할 수 있습니다(D8).
pub const CAN_LOCK: u32 = 32;
/// 표시 토글이 선택을 보이게 합니다(하나라도 숨겨져 있음). 메뉴 제목 Show.
pub const HIDE_SHOWS: u32 = 64;
/// 잠금 토글이 선택을 풉니다(모두 잠겨 있음). 메뉴 제목 Unlock.
pub const LOCK_UNLOCKS: u32 = 128;

/// 마지막으로 계산한 mask. 문서 revision·활성 View·선택이 같으면 다시 계산하지 않습니다(삭제 검사는 subtree를 훑음).
#[derive(Debug, Default)]
pub(crate) struct SelectionCapsCache {
    key: Option<(DocumentRevision, StableId, Vec<StableId>)>,
    flags: u32,
}

impl SelectionCapsCache {
    pub(crate) fn get(&mut self, window: &ProjectWindowSession) -> u32 {
        let Some(view) = window.tabs().active_view() else {
            self.key = None;
            return 0;
        };
        let revision = window.revision();
        let selected = window.view().selection().ids();
        if let Some((cached_revision, cached_view, cached)) = &self.key {
            if *cached_revision == revision && *cached_view == view && cached == selected {
                return self.flags;
            }
        }
        self.flags = capabilities(window, view, revision);
        self.key = Some((revision, view, selected.to_vec()));
        self.flags
    }
}

fn capabilities(window: &ProjectWindowSession, view: StableId, revision: DocumentRevision) -> u32 {
    let Some(model) = window.document().map(|document| document.model()) else {
        return 0;
    };
    let Some(root) = view_root(model, view) else {
        return 0;
    };
    let selected = window.view().selection().ids();
    let mut flags = 0;
    if super::node_paste::paste_parent(model, root, selected).is_some() {
        flags |= CAN_PASTE;
    }
    if selected.is_empty() {
        return flags;
    }
    if editable_selected_roots(window, view, revision).is_ok() {
        flags |= CAN_DELETE;
    }
    // 복제·복사는 원본을 바꾸지 않으므로 잠긴 자손을 막지 않습니다(ADR-0070 결정 5).
    if selected.len() == 1
        && unlocked_selected_roots(window, view, revision).is_ok_and(|roots| roots.len() == 1)
    {
        flags |= CAN_DUPLICATE | CAN_COPY;
    }
    if let Ok(targets) = flag_targets(model, root, selected, LayerFlag::Visible) {
        flags |= CAN_HIDE;
        if !targets.iter().all(|(_, visible)| *visible) {
            flags |= HIDE_SHOWS;
        }
    }
    if let Ok(targets) = flag_targets(model, root, selected, LayerFlag::Locked) {
        flags |= CAN_LOCK;
        if targets.iter().all(|(_, locked)| *locked) {
            flags |= LOCK_UNLOCKS;
        }
    }
    flags
}

impl AppRuntime {
    /// 캔버스 문맥 메뉴를 열기 전의 선택. 누른 노드나 그 조상(View root 제외)이 이미 선택에 있으면 선택을 그대로 두고,
    /// 아니면 그 노드만 선택합니다. `node`가 없으면(빈 곳) 선택을 비웁니다. 판단은 실행 시점의 전체 선택으로 합니다.
    pub fn context_select(
        &self,
        target: SelectionEditTarget,
        node: Option<StableId>,
    ) -> Result<RequestId, RequestError> {
        self.submit(move |ctx, request| {
            let window = window_mut(ctx, target.session)?;
            target.verify(window)?;
            if let Some(ids) = context_selection(window, target.view, node)? {
                window
                    .select(stellar_commands::selection::Selection::new(ids, None))
                    .map_err(view_failure)?;
            }
            Ok(RuntimeEvent::WindowViewChanged {
                request,
                session: target.session,
            })
        })
    }
}

/// 바꿀 선택. 그대로 두면 `None`입니다.
fn context_selection(
    window: &ProjectWindowSession,
    view: StableId,
    node: Option<StableId>,
) -> Result<Option<Vec<StableId>>, Failure> {
    let stale = || {
        Failure::new(
            RequestFailure::UnknownView,
            "누른 노드가 활성 View에 없습니다",
        )
    };
    let selected = window.view().selection().ids();
    let Some(node) = node else {
        return Ok((!selected.is_empty()).then(Vec::new));
    };
    let model = window.document().ok_or_else(stale)?.model();
    let root = view_root(model, view).ok_or_else(stale)?;
    // 활성 View 트리 안의 노드인지 확인합니다.
    in_view(model, node, root).ok_or_else(stale)?;
    if selected.contains(&node) {
        return Ok(None);
    }
    let mut cursor = node;
    while cursor != root {
        cursor = model
            .runtime_id(cursor)
            .and_then(|id| model.columns().parent(id))
            .and_then(|id| model.stable_id(id))
            .ok_or_else(stale)?;
        if cursor != root && selected.contains(&cursor) {
            return Ok(None);
        }
    }
    // 선택 밖을 우클릭하면 왼쪽 클릭과 같은 규칙(⌘·더블클릭 없는 누름)으로 고릅니다. 그래서 가장 안쪽 node가 아니라
    // 지금 선택과 같은 단계, 선택이 없으면 root의 직계 자식이 선택됩니다(UX 명세 5.3).
    let target = super::canvas_gesture::point_target(model, root, selected, node, false, false)
        .ok_or_else(stale)?;
    Ok(Some(vec![target]))
}
