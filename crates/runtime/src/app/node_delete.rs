//! Delete selected subtrees through the owning window's document history.
use super::frame_move::command_id;
use super::*;
use stellar_commands::{
    command::Command, id::CommandOrigin, node_ops::DeleteSubtree, transaction::CommandTransaction,
};

/// 창의 확정 선택에 적용할 문서 편집.
#[derive(Clone, Copy, Debug)]
pub enum SelectionEdit {
    /// 선택한 subtree를 함께 삭제합니다.
    Delete,
    /// 클립보드 복사 뒤 선택 subtree를 삭제합니다.
    Cut,
    /// 단일 선택 subtree를 복제합니다.
    Duplicate,
    /// 같은 부모 안에서 단일 선택의 저장 순서를 바꿉니다.
    Reorder(stellar_document::model::SiblingOrder),
    /// 선택이 모두 보이면 숨기고, 하나라도 숨겨져 있으면 모두 보입니다.
    ToggleVisibility,
    /// 선택이 모두 잠겨 있으면 풀고, 하나라도 풀려 있으면 모두 잠급니다.
    ToggleLock,
    /// 활성 View root의 보이고 잠기지 않은 직계 자식을 고릅니다.
    SelectAll,
}

/// 하나의 게시 시점에 읽은 창·뷰·문서·선택 history 위치.
#[derive(Clone, Copy, Debug)]
pub struct SelectionEditTarget {
    /// 창 handle.
    pub session: WindowSessionHandle,
    /// 활성 View.
    pub view: StableId,
    /// 표시한 문서 revision.
    pub revision: DocumentRevision,
    /// 표시한 창의 Undo 스택 끝 sequence.
    pub history_sequence: u64,
}

impl SelectionEditTarget {
    pub(super) fn verify(self, window: &ProjectWindowSession) -> Result<(), Failure> {
        if window.history_sequence() != self.history_sequence
            || window.tabs().active_view() != Some(self.view)
            || window.revision() != self.revision
        {
            return Err(Failure::new(
                RequestFailure::UnknownView,
                "표시한 선택이 변경되었습니다",
            ));
        }
        Ok(())
    }
}

impl AppRuntime {
    /// 표시된 선택을 편집합니다. Layers가 명시한 ID는 실행 시점의 선택 전체와 일치해야 합니다.
    pub fn edit_selection(
        &self,
        target: SelectionEditTarget,
        edit: SelectionEdit,
        ids: Option<Vec<StableId>>,
    ) -> Result<RequestId, RequestError> {
        self.submit(move |ctx, request| {
            let window = window_mut(ctx, target.session)?;
            let selected = window.view().selection().ids();
            target.verify(window)?;
            if ids
                .as_ref()
                .is_some_and(|ids| !same_selection(ids, selected))
            {
                return Err(Failure::new(
                    RequestFailure::UnknownView,
                    "표시한 선택이 변경되었습니다",
                ));
            }
            match edit {
                SelectionEdit::SelectAll => select_all(window, target.view)?,
                SelectionEdit::Reorder(direction) => {
                    super::node_order::reorder(window, request, direction)?
                }
                SelectionEdit::Delete | SelectionEdit::Cut => {
                    // Cut은 셸의 Copy 다음에 오는 삭제이며, 삭제와 같은 판정에 Cut 이름표만 다릅니다.
                    let label = if matches!(edit, SelectionEdit::Cut) {
                        crate::window_session::history_label::CUT
                    } else {
                        crate::window_session::history_label::DELETE
                    };
                    delete_selected(window, request, target.view, target.revision, label)?;
                }
                SelectionEdit::Duplicate => {
                    super::node_duplicate::duplicate_selected(
                        window,
                        request,
                        target.view,
                        target.revision,
                    )?;
                }
                SelectionEdit::ToggleVisibility | SelectionEdit::ToggleLock => {
                    let flag = if matches!(edit, SelectionEdit::ToggleLock) {
                        super::sidebar::LayerFlag::Locked
                    } else {
                        super::sidebar::LayerFlag::Visible
                    };
                    let nodes = window.view().selection().ids().to_vec();
                    super::sidebar::set_flags(
                        window,
                        request,
                        target.view,
                        target.revision,
                        &nodes,
                        flag,
                    )?;
                }
            }
            Ok(RuntimeEvent::WindowViewChanged {
                request,
                session: target.session,
            })
        })
    }
}

// Layers의 행 순서는 선택 순서와 다를 수 있습니다. 일부만 표시된 페이지와 중복 ID는 거부합니다.
fn same_selection(ids: &[StableId], selected: &[StableId]) -> bool {
    if ids.len() != selected.len() {
        return false;
    }
    if ids == selected {
        return true;
    }
    let targets: std::collections::HashSet<_> = ids.iter().collect();
    selected.iter().all(|id| targets.contains(id))
}

/// 활성 View root의 보이고 잠기지 않은 직계 자식을 고릅니다(UX.3.13, 영역 선택과 같은 필터). 고를 자식이 없으면
/// 지금 선택을 그대로 두고, 지금 선택과 같으면 history에 새 항목을 만들지 않습니다(`select`의 같은 선택 규칙).
fn select_all(window: &mut ProjectWindowSession, view: StableId) -> Result<(), Failure> {
    let invalid = || Failure::new(RequestFailure::UnknownView, "활성 View를 찾을 수 없습니다");
    let model = window.document().ok_or_else(invalid)?.model();
    let root = super::sidebar::view_root(model, view).ok_or_else(invalid)?;
    let nodes = super::canvas_gesture::selectable_root_children(model, root);
    if nodes.is_empty() {
        return Ok(());
    }
    window
        .select(stellar_commands::selection::Selection::new(nodes, None))
        .map_err(view_failure)?;
    Ok(())
}

fn delete_selected(
    window: &mut ProjectWindowSession,
    request: RequestId,
    view: StableId,
    revision: DocumentRevision,
    label: u8,
) -> Result<(), Failure> {
    let roots = editable_selected_roots(window, view, revision)?;
    let mut tx = CommandTransaction::new(command_id(window.window(), request), CommandOrigin::User);
    for node in roots {
        tx = tx.with_command(
            revision,
            Command::DeleteSubtree(DeleteSubtree { root: node }),
        );
    }
    window.apply(&tx, label).map_err(view_failure)?;
    Ok(())
}

/// 선택한 subtree와 조상의 편집 가능 여부를 document thread에서 확인합니다. 삭제·잘라내기용이라
/// subtree 안에 잠긴 자손이 있어도 거부합니다(잠긴 자손이 부모와 함께 사라지면 안 됨).
pub(super) fn editable_selected_roots(
    window: &ProjectWindowSession,
    view: StableId,
    revision: DocumentRevision,
) -> Result<Vec<StableId>, Failure> {
    let roots = unlocked_selected_roots(window, view, revision)?;
    let invalid = || {
        Failure::new(
            RequestFailure::UnknownView,
            "편집할 선택·뷰·잠금 상태가 변경되었습니다",
        )
    };
    let model = window.document().ok_or_else(invalid)?.model();
    for &node in &roots {
        stellar_commands::lock::edit_permission(
            model,
            node,
            stellar_commands::lock::EditIntent::Delete,
        )
        .map_err(|_| invalid())?;
    }
    Ok(roots)
}

/// 선택 root와 그 조상(자기 자신 포함)이 잠기지 않았는지만 확인합니다. 복제(⌘D)·복사용입니다.
/// 원본 subtree를 바꾸지 않으므로 잠긴 자손은 막지 않습니다. 캔버스 Option 드래그 복제
/// (`editable_ancestry`)와 CLI `duplicate-subtree`도 자손을 보지 않습니다(ADR-0070 결정 5, D8).
pub(super) fn unlocked_selected_roots(
    window: &ProjectWindowSession,
    view: StableId,
    revision: DocumentRevision,
) -> Result<Vec<StableId>, Failure> {
    let invalid = || {
        Failure::new(
            RequestFailure::UnknownView,
            "편집할 선택·뷰·잠금 상태가 변경되었습니다",
        )
    };
    if window.revision() != revision || window.tabs().active_view() != Some(view) {
        return Err(invalid());
    }
    let model = window.document().ok_or_else(invalid)?.model();
    let root = model
        .definition()
        .pages
        .iter()
        .flat_map(|p| &p.views)
        .find(|v| v.id == view)
        .ok_or_else(invalid)?
        .root_frame;
    let selected = window.view().selection();
    if selected.is_empty() {
        return Err(invalid());
    }
    let mut roots = Vec::new();
    for &node in selected.ids() {
        if node == root {
            return Err(invalid());
        }
        stellar_commands::lock::edit_permission(
            model,
            node,
            stellar_commands::lock::EditIntent::Duplicate,
        )
        .map_err(|_| invalid())?;
        let mut current = node;
        let mut covered = false;
        loop {
            let id = model.runtime_id(current).ok_or_else(invalid)?;
            if current == root {
                break;
            }
            current = model
                .columns()
                .parent(id)
                .and_then(|parent| model.stable_id(parent))
                .ok_or_else(invalid)?;
            covered |= selected.contains(current);
        }
        if !covered {
            roots.push(node);
        }
    }
    Ok(roots)
}
