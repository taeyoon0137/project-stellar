//! 외부 변경 겹침·분할 test (XIX.7.1, XIX.7.3).

use super::*;
use crate::command::test_fixtures::{sid, small_model};
use crate::command::Command;
use crate::id::{CommandId, CommandOrigin};
use crate::request::CommandRequest;
use crate::state::DocumentState;

fn renamed(model: &DocumentModel, node: u64, name: &str) -> DocumentModel {
    let mut copy = DocumentModel::from_records(model.to_records().unwrap())
        .unwrap()
        .0;
    copy.replace_context(model.context().clone());
    let mut state = DocumentState::new(copy);
    state
        .execute(&CommandRequest::at(
            &state,
            Command::rename_node(sid(node), name),
        ))
        .unwrap();
    state.into_model()
}

#[test]
fn partition_keeps_local_agent_changes_and_applies_independent_external_changes() {
    let base = small_model();
    // 창: 에이전트가 13 이름을 바꿈(저장 전).
    let current = renamed(&base, 13, "agent");
    // 외부: 12 이름을 바꿈.
    let incoming = renamed(&base, 12, "external");
    let partition = partition_external(&base, &current, &incoming).unwrap();
    assert_eq!(partition.applicable.changes.len(), 1);
    assert!(partition.divergent.is_empty());
    assert_eq!(partition.local_only, vec![RecordTarget::Node(sid(13))]);

    let mut state = DocumentState::new(current);
    let tx = partition
        .applicable
        .clone()
        .into_transaction(CommandId::from_stable_id(sid(7000)), state.revision());
    assert_eq!(tx.origin, CommandOrigin::System);
    state.execute_transaction(&tx).unwrap();
    assert_eq!(
        state.model().record(sid(12)).unwrap().display_name,
        "external"
    );
    assert_eq!(state.model().record(sid(13)).unwrap().display_name, "agent");

    // 외부도 13을 바꾸면 덮어쓰지 않고 reconciliation 대상입니다.
    let both = renamed(&renamed(&base, 12, "external"), 13, "external");
    let current = renamed(&base, 13, "agent");
    let partition = partition_external(&base, &current, &both).unwrap();
    assert_eq!(partition.divergent, vec![RecordTarget::Node(sid(13))]);
    assert_eq!(partition.applicable.changes.len(), 1);
}
