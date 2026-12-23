//! Platform clipboard bytes enter the owning window's ordinary document history.
use super::frame_move::{command_id, FreshIds};
use super::*;
use stellar_commands::{
    command::Command, id::CommandOrigin, paste::ClipboardSubtree, transaction::CommandTransaction,
};

impl AppRuntime {
    /// 요청한 창이 표시한 선택만 복사합니다. 셸 worker 전용이며 UI thread에서 ticket을 기다리지 않습니다.
    pub fn copy_displayed_subtree(
        &self,
        target: SelectionEditTarget,
    ) -> Result<crate::document_thread::JobTicket<Option<Vec<u8>>>, SubmitError> {
        self.sender.submit(move |ctx| {
            let window = window_mut(ctx, target.session).ok()?;
            target.verify(window).ok()?;
            copy_from(window, target.view, target.revision)
        })
    }

    /// 같은 문서의 clipboard subtree를 붙여넣습니다. 목적지는 실행 시점의 선택에서 정합니다:
    /// 선택한 컨테이너 안, 그 외 단일 선택의 부모 아래, 선택이 없으면 활성 View root 아래입니다.
    /// 표시한 선택·revision과 조상 잠금은 document thread에서 다시 확인합니다.
    pub fn paste_displayed_subtree(
        &self,
        target: SelectionEditTarget,
        bytes: Vec<u8>,
    ) -> Result<RequestId, RequestError> {
        self.submit(move |ctx, request| {
            let window = window_mut(ctx, target.session)?;
            target.verify(window)?;
            paste_into(window, request, target.view, target.revision, &bytes)?;
            Ok(RuntimeEvent::WindowViewChanged {
                request,
                session: target.session,
            })
        })
    }
}

fn copy_from(
    window: &ProjectWindowSession,
    view: StableId,
    revision: DocumentRevision,
) -> Option<Vec<u8>> {
    let roots = super::node_delete::unlocked_selected_roots(window, view, revision).ok()?;
    if roots.len() != 1 || window.view().selection().ids().len() != 1 {
        return None;
    }
    let bytes = ClipboardSubtree::capture(window.document()?.model(), roots[0])
        .ok()?
        .encode();
    (bytes.len() <= 16 * 1024 * 1024).then_some(bytes)
}

fn paste_into(
    window: &mut ProjectWindowSession,
    request: RequestId,
    view: StableId,
    revision: DocumentRevision,
    bytes: &[u8],
) -> Result<StableId, Failure> {
    let invalid = || {
        Failure::new(
            RequestFailure::UnknownView,
            "붙여넣을 View·부모·잠금 상태를 확인하세요",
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
        .flat_map(|page| &page.views)
        .find(|candidate| candidate.id == view)
        .ok_or_else(invalid)?
        .root_frame;
    // 목적지는 현재 문서 상태의 선택에서 정합니다.
    let parent = paste_parent(model, root, window.view().selection().ids()).ok_or_else(invalid)?;
    let clipboard = ClipboardSubtree::decode(bytes).map_err(|_| invalid())?;
    let id = command_id(window.window(), request);
    let mut ids = FreshIds::default();
    let order = model.next_child_order_key(parent);
    let insert = clipboard.plan_with(model, parent, order, &mut || ids.next());
    ids.finish()?;
    let insert =
        insert.map_err(|error| Failure::new(RequestFailure::UnknownView, error.to_string()))?;
    let inserted = insert.nodes[0].id;
    let transaction = CommandTransaction::new(id, CommandOrigin::User)
        .with_command(revision, Command::InsertNode(insert));
    window
        .insert_and_select(
            &transaction,
            inserted,
            crate::window_session::history_label::PASTE,
        )
        .map_err(view_failure)?;
    Ok(inserted)
}

/// 붙여넣을 부모. 선택에서 정합니다(없으면 View root, 컨테이너 하나면 그 안, 아니면 그 부모).
/// 부모는 자식을 가질 수 있고 그부터 root까지 잠기지 않아야 합니다. 메뉴 활성(선택 능력 mask)도 이 규칙을 씁니다.
pub(super) fn paste_parent(
    model: &stellar_document::model::DocumentModel,
    root: StableId,
    selected: &[StableId],
) -> Option<StableId> {
    // 선택이 없으면 root, 자식을 가질 수 있는 노드 하나면 그 노드, 아니면 그 부모입니다.
    let parent = match selected {
        [] => root,
        [selected] => {
            let payload = model.payload(*selected)?;
            if stellar_document::validate::can_have_children(payload.kind()) {
                *selected
            } else {
                model
                    .runtime_id(*selected)
                    .and_then(|id| model.columns().parent(id))
                    .and_then(|id| model.stable_id(id))?
            }
        }
        _ => return None,
    };
    let target = model.payload(parent)?;
    if !stellar_document::validate::can_have_children(target.kind()) {
        return None;
    }
    super::sidebar::in_view(model, parent, root)?;
    stellar_commands::lock::edit_permission(model, parent, stellar_commands::lock::EditIntent::Edit)
        .is_ok()
        .then_some(parent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window_session::test_fixtures::{
        identity, sample_document, saved_project_with, sid, window,
    };
    use stellar_commands::selection::Selection;

    #[test]
    fn copy_selection_then_automatic_paste_preserves_history_and_destination() {
        let model = sample_document();
        let dir = saved_project_with("clipboard-auto", &[&model]);
        let mut session = ProjectWindowSession::load(identity(dir.path()), window(1)).unwrap();
        assert!(copy_from(&session, sid(3), session.revision()).is_none());
        session.select(Selection::new([sid(11)], None)).unwrap();
        let revision = session.revision();
        let history = session.history().history().len();
        let bytes = copy_from(&session, sid(3), revision).unwrap();
        assert_eq!(session.revision(), revision);
        assert_eq!(session.history().history().len(), history);
        assert!(!session.has_unsaved_changes());
        let pasted = paste_into(&mut session, RequestId(1), sid(3), revision, &bytes)
            .unwrap_or_else(|e| panic!("{}", e.message));
        assert_eq!(
            session
                .document()
                .unwrap()
                .model()
                .record(pasted)
                .unwrap()
                .parent,
            Some(sid(11))
        );
        assert!(session.undo().unwrap());
        assert_eq!(session.view().selection().ids(), [sid(11)]);
        assert!(session.redo().unwrap());
        session.select(Selection::default()).unwrap();
        let revision = session.revision();
        let at_root = paste_into(&mut session, RequestId(2), sid(3), revision, &bytes)
            .unwrap_or_else(|e| panic!("{}", e.message));
        assert_eq!(
            session
                .document()
                .unwrap()
                .model()
                .record(at_root)
                .unwrap()
                .parent,
            Some(sid(10))
        );
        session
            .save_with_lock_dir(|| Ok(dir.path().join("locks")))
            .unwrap();
        let reopened = ProjectWindowSession::load(identity(dir.path()), window(2)).unwrap();
        assert_eq!(
            reopened.document().unwrap().model().payload(pasted),
            model.payload(sid(11))
        );
        assert_eq!(
            reopened.document().unwrap().model().payload(at_root),
            model.payload(sid(11))
        );
    }
}
