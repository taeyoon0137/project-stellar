//! 단일 선택 subtree를 같은 부모 아래에 복제하고 한 history 항목으로 선택합니다.
use super::frame_move::{command_id, FreshIds};
use super::node_delete::unlocked_selected_roots;
use super::*;
use stellar_commands::{
    command::Command, duplicate::DuplicateSubtree, id::CommandOrigin,
    transaction::CommandTransaction,
};

pub(super) fn duplicate_selected(
    window: &mut ProjectWindowSession,
    request: RequestId,
    view: StableId,
    revision: DocumentRevision,
) -> Result<StableId, Failure> {
    let invalid = || Failure::new(RequestFailure::UnknownView, "복제할 노드 하나를 선택하세요");
    if window.view().selection().ids().len() != 1 {
        return Err(invalid());
    }
    let roots = unlocked_selected_roots(window, view, revision)?;
    let source = roots[0];
    let model = window.document().ok_or_else(invalid)?.model();
    let parent = model
        .record(source)
        .and_then(|r| r.parent)
        .ok_or_else(invalid)?;
    let id = command_id(window.window(), request);
    let mut ids = FreshIds::default();
    // 복제본은 원본 바로 위에 놓습니다. 흐름 컨테이너에서도 원본 다음 자리가 됩니다.
    let order = model.order_key_above(parent, source).ok_or_else(invalid)?;
    let command = DuplicateSubtree::plan_with(model, source, parent, order, &mut || ids.next());
    ids.finish()?;
    let command = command.map_err(|_| invalid())?;
    let copy = command.copy_root().ok_or_else(invalid)?;
    let tx = CommandTransaction::new(id, CommandOrigin::User)
        .with_command(revision, Command::DuplicateSubtree(command));
    window
        .insert_and_select(&tx, copy, crate::window_session::history_label::DUPLICATE)
        .map_err(view_failure)?;
    Ok(copy)
}
