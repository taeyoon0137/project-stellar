//! lease 판정 test (XIX.4.2~XIX.4.4, XIX.4.6, XIX.5.2, XIX.5.3).

use super::*;
use crate::command::test_fixtures::{definition, frame, sid};
use crate::command::Command;
use crate::id::{AgentProvenance, CommandId};
use crate::node_ops::{DeleteSubtree, InsertNode, MoveNode};
use crate::request::CommandRequest;
use stellar_core_types::order_key::OrderKey;

/// root(10) ─ 11 ─ 13 ─ 14, root ─ 12.
fn state() -> DocumentState {
    let mut model = DocumentModel::new(definition());
    for (id, parent, key) in [
        (10, None, 0x10),
        (11, Some(10), 0x10),
        (12, Some(10), 0x20),
        (13, Some(11), 0x10),
        (14, Some(13), 0x10),
    ] {
        model.insert_node(frame(id, parent, key)).expect("node");
    }
    DocumentState::with_revision(model, stellar_core_types::revision::DocumentRevision(7))
}

fn lease(id: u64, model: &DocumentModel, roots: &[u64]) -> Lease {
    Lease {
        id: LeaseId(sid(id)),
        subtrees: roots
            .iter()
            .map(|root| SubtreeLock::capture(model, sid(*root)).expect("root"))
            .collect(),
        externals: Vec::new(),
    }
}

fn table(state: &DocumentState, roots: &[u64]) -> LeaseTable {
    let mut table = LeaseTable::new();
    table.insert(lease(900, state.model(), roots)).unwrap();
    table
}

fn user() -> CommandOrigin {
    CommandOrigin::User
}

fn agent(id: u64) -> CommandOrigin {
    CommandOrigin::FutureAgent(AgentProvenance::new(sid(id)))
}

fn tx(state: &DocumentState, origin: CommandOrigin, command: Command) -> CommandTransaction {
    CommandTransaction::single(
        CommandId::from_stable_id(sid(5000)),
        origin,
        CommandRequest::at(state, command),
    )
}

fn key(byte: u8) -> OrderKey {
    OrderKey::from_bytes(vec![byte]).unwrap()
}

fn rename(node: u64) -> Command {
    Command::rename_node(sid(node), "바뀐 이름")
}

fn insert(id: u64, parent: u64) -> Command {
    Command::InsertNode(InsertNode::single(frame(id, Some(parent), 0x30)))
}

fn delete(root: u64) -> Command {
    Command::DeleteSubtree(DeleteSubtree { root: sid(root) })
}

fn move_to(node: u64, parent: u64, byte: u8) -> Command {
    Command::MoveNode(MoveNode {
        node: sid(node),
        new_parent: sid(parent),
        order_key: key(byte),
    })
}

fn records(state: &DocumentState) -> stellar_document::records::DocumentRecords {
    let mut records = state.model().to_records().unwrap();
    records.sort_canonical();
    records
}

/// 실행 결과의 위반 이유(성공이면 `None`). 거부면 문서·revision이 실행 전과 같은지도 확인합니다.
fn run(
    state: &mut DocumentState,
    table: &LeaseTable,
    origin: CommandOrigin,
    command: Command,
) -> Option<ViolationReason> {
    let transaction = tx(state, origin, command);
    let before = records(state);
    let revision = state.revision();
    match execute_leased(state, &transaction, table) {
        Ok(applied) => {
            assert_eq!(applied.changes.new_revision().0, revision.0 + 1);
            None
        }
        Err(LeasedExecutionError::Lease(violation)) => {
            assert_eq!(
                records(state),
                before,
                "거부 뒤 문서가 실행 전과 같아야 합니다"
            );
            assert_eq!(
                state.revision(),
                revision,
                "거부 뒤 revision이 같아야 합니다"
            );
            Some(violation.reason)
        }
        Err(other) => panic!("예상하지 않은 실패: {other}"),
    }
}

#[test]
fn user_operation_matrix_on_leased_subtree() {
    // 검증 기준(XIX.4.3): 잠긴 subtree(13 ─ 14)의 속성 변경, 자식 추가·삭제·이동, 상위(11) 삭제·이동을 거부합니다.
    let leased = ViolationReason::Leased(LeaseId(sid(900)));
    let ancestor = ViolationReason::AncestorOfLease(LeaseId(sid(900)));
    let cases: Vec<(&str, Command, Option<ViolationReason>)> = vec![
        ("root 속성", rename(13), Some(leased)),
        ("자손 속성", rename(14), Some(leased)),
        (
            "자손 표시",
            Command::set_visibility(sid(14), false),
            Some(leased),
        ),
        (
            "root 잠금 토글",
            Command::set_locked(sid(13), true),
            Some(leased),
        ),
        ("root에 자식 추가", insert(20, 13), Some(leased)),
        ("자손에 자식 추가", insert(20, 14), Some(leased)),
        ("자손 삭제", delete(14), Some(leased)),
        ("root 삭제", delete(13), Some(leased)),
        ("자손을 밖으로 이동", move_to(14, 12, 0x10), Some(leased)),
        (
            "밖의 node를 안으로 이동",
            move_to(12, 13, 0x20),
            Some(leased),
        ),
        ("root 이동", move_to(13, 12, 0x10), Some(leased)),
        ("상위 삭제", delete(11), Some(leased)),
        ("상위 이동", move_to(11, 12, 0x10), Some(ancestor)),
        ("상위 순서 변경", move_to(11, 10, 0x30), Some(ancestor)),
        ("상위 이름", rename(11), None),
        ("상위에 다른 자식 추가", insert(21, 11), None),
        ("밖의 node 속성", rename(12), None),
        ("밖의 node 삭제", delete(12), None),
    ];
    for (name, command, expected) in cases {
        let mut state = state();
        let table = table(&state, &[13]);
        assert_eq!(run(&mut state, &table, user(), command), expected, "{name}");
    }
}

#[test]
fn agent_scope_escape_is_rejected() {
    // 검증 기준(XIX.5.2): lease 범위 밖 StableId를 바꾸는 proposal은 거부합니다.
    let cases: Vec<(&str, Command, Option<ViolationReason>)> = vec![
        ("범위 안 속성", rename(14), None),
        ("범위 안 추가", insert(20, 13), None),
        ("범위 안 자손 삭제", delete(14), None),
        (
            "범위 밖 속성",
            rename(12),
            Some(ViolationReason::OutsideLease),
        ),
        (
            "범위 밖 조상",
            rename(11),
            Some(ViolationReason::OutsideLease),
        ),
        (
            "범위 밖으로 이동",
            move_to(14, 12, 0x10),
            Some(ViolationReason::OutsideLease),
        ),
        (
            "범위 안으로 끌어옴",
            move_to(12, 13, 0x20),
            Some(ViolationReason::OutsideLease),
        ),
        (
            "자기 root 삭제",
            delete(13),
            Some(ViolationReason::RemovesLeaseRoot),
        ),
        (
            "범위 밖 추가",
            insert(20, 12),
            Some(ViolationReason::OutsideLease),
        ),
        (
            "자기 root를 밖으로 이동",
            move_to(13, 12, 0x10),
            Some(ViolationReason::OutsideLease),
        ),
        (
            "자기 root 순서 변경",
            move_to(13, 11, 0x30),
            Some(ViolationReason::OutsideLease),
        ),
        ("범위 안 자손 순서 변경", move_to(14, 13, 0x30), None),
    ];
    for (name, command, expected) in cases {
        let mut state = state();
        let table = table(&state, &[13]);
        assert_eq!(
            run(&mut state, &table, agent(900), command),
            expected,
            "{name}"
        );
    }
    // 다른 lease 안, 없는 lease.
    let mut state = state();
    let mut table = table(&state, &[13]);
    table.insert(lease(901, state.model(), &[12])).unwrap();
    assert_eq!(
        run(&mut state, &table, agent(901), rename(14)),
        Some(ViolationReason::Leased(LeaseId(sid(900))))
    );
    // 자기 root를 옮기면 root의 옛 부모(lease 밖)가 바뀐 node라 거부합니다. 다른 lease subtree 안으로도 못 옮깁니다.
    assert_eq!(
        run(&mut state, &table, agent(901), move_to(12, 14, 0x20)),
        Some(ViolationReason::OutsideLease)
    );
    assert_eq!(
        run(&mut state, &table, agent(999), rename(12)),
        Some(ViolationReason::UnknownLease(LeaseId(sid(999))))
    );
}
