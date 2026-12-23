//! 같은 부모 안에서 선택한 레이어 하나의 저장 OrderKey를 바꿉니다.
use super::*;
use stellar_commands::{
    command::Command, id::CommandOrigin, node_ops::MoveNode, transaction::CommandTransaction,
};
use stellar_document::{model::SiblingOrder, records::NodePayload};

pub(super) const CAN_FORWARD: u32 = 1;
pub(super) const CAN_BACKWARD: u32 = 2;
pub(super) const FLOW_PARENT: u32 = 4;

struct Target {
    node: StableId,
    parent: StableId,
    flags: u32,
}

fn target(window: &ProjectWindowSession) -> Option<Target> {
    let [node] = window.view().selection().ids() else {
        return None;
    };
    let view = window.tabs().active_view()?;
    let model = window.document()?.model();
    let root = model
        .definition()
        .pages
        .iter()
        .flat_map(|p| &p.views)
        .find(|v| v.id == view)?
        .root_frame;
    let mut current = model.runtime_id(*node)?;
    let parent = model.stable_id(model.columns().parent(current)?)?;
    loop {
        let item = model.columns().get(current)?;
        if item.locked {
            return None;
        }
        if item.stable_id == root {
            break;
        }
        current = item.parent?;
    }
    let (back, front) = model.child_order_ends(parent)?;
    let mut flags = 0;
    if *node != front {
        flags |= CAN_FORWARD;
    }
    if *node != back {
        flags |= CAN_BACKWARD;
    }
    if matches!(model.payload(parent), Some(NodePayload::Frame(frame)) if frame.layout_mode.is_some())
    {
        flags |= FLOW_PARENT;
    }
    Some(Target {
        node: *node,
        parent,
        flags,
    })
}

pub(super) fn capabilities(window: &ProjectWindowSession) -> u32 {
    target(window).map_or(0, |t| t.flags)
}

pub(super) fn reorder(
    window: &mut ProjectWindowSession,
    request: RequestId,
    direction: SiblingOrder,
) -> Result<(), Failure> {
    let invalid = || {
        Failure::new(
            RequestFailure::UnknownView,
            "같은 부모 안에서 순서를 바꿀 수 있는 레이어 하나를 선택해야 합니다",
        )
    };
    let target = target(window).ok_or_else(invalid)?;
    let key = window
        .document()
        .ok_or_else(invalid)?
        .model()
        .reordered_child_key(target.parent, target.node, direction)
        .ok_or_else(invalid)?;
    let tx = CommandTransaction::new(
        super::frame_move::command_id(window.window(), request),
        CommandOrigin::User,
    )
    .with_command(
        window.revision(),
        Command::MoveNode(MoveNode {
            node: target.node,
            new_parent: target.parent,
            order_key: key,
        }),
    );
    window
        .apply(&tx, crate::window_session::history_label::REORDER)
        .map_err(view_failure)?;
    Ok(())
}
