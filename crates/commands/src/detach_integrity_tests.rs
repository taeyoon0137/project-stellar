//! 인스턴스 구조 무결성 fixture (IX.3.3·IX.2.6, ADR-0133 결정 1·2·3).
//!
//! - 구조 command(`delete-subtree`·`move-node`)는 Slot content를 slot override 없이 지우거나 꺼내지 않습니다.
//! - Slot content 지우기는 `place-slot-content` 하나이고 undo가 정확합니다.
//! - 인스턴스 subtree를 지운 뒤의 undo, 복제, 붙여넣기는 인스턴스 자식(투영된 Slot content)을 그대로 옮깁니다.
//! - Detach는 공개 Property override 값을 연결된 복제 node 속성에 씁니다.
#![cfg(test)]

use super::tests::modal_state;
use super::*;
use crate::command::test_fixtures::{frame, sid};
use crate::command::Command;
use crate::node_ops::{DeleteSubtree, InsertNode, MoveNode};
use crate::request::CommandRequest;
use crate::state::DocumentState;
use stellar_document::test_support::semantic_snapshot::model_snapshot_json;

fn run(state: &mut DocumentState, command: Command) -> Result<Command, CommandError> {
    state
        .execute(&CommandRequest::at(state, command))
        .map(|outcome| outcome.inverse)
}

fn valid(state: &DocumentState) -> bool {
    validate_document(&state.model().to_records().unwrap()).is_ok()
}

#[test]
fn structure_commands_refuse_to_drop_slot_content_out_of_its_projection() {
    let mut state = modal_state();
    let before = model_snapshot_json(state.model()).unwrap();
    assert_eq!(slot_content_owner(state.model(), sid(31)), Some(sid(30)));
    assert_eq!(slot_content_owner(state.model(), sid(11)), None);
    // Slot content를 root로 지우거나 인스턴스 밖으로 옮기면 투영이 자식이 아닌 node를 가리키게 됩니다.
    assert!(run(
        &mut state,
        Command::DeleteSubtree(DeleteSubtree { root: sid(31) })
    )
    .is_err());
    assert!(run(
        &mut state,
        Command::MoveNode(MoveNode {
            node: sid(31),
            new_parent: sid(10),
            order_key: OrderKey::from_bytes(vec![0x90]).unwrap(),
        })
    )
    .is_err());
    // 인스턴스 아래로 투영 없이 옮기거나 넣는 것도 거부합니다(자유 자식 판정).
    assert!(run(
        &mut state,
        Command::MoveNode(MoveNode {
            node: sid(12),
            new_parent: sid(30),
            order_key: OrderKey::from_bytes(vec![0x90]).unwrap(),
        })
    )
    .is_err());
    assert!(run(
        &mut state,
        Command::InsertNode(InsertNode::single(frame(50, Some(30), 0x90)))
    )
    .is_err());
    assert_eq!(model_snapshot_json(state.model()).unwrap(), before);
    // 같은 인스턴스 안 순서 key 변경은 투영 순서와 무관해 받습니다.
    let undo = run(
        &mut state,
        Command::MoveNode(MoveNode {
            node: sid(31),
            new_parent: sid(30),
            order_key: OrderKey::from_bytes(vec![0x70]).unwrap(),
        }),
    )
    .unwrap();
    assert!(valid(&state));
    run(&mut state, undo).unwrap();
    assert_eq!(model_snapshot_json(state.model()).unwrap(), before);
}
