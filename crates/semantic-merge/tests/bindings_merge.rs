//! node 속성 Binding 병합(ADR-0162).
//!
//! snapshot 투영은 Binding 하나를 target node 객체의 `[0xED20] + binding id` 속성 하나로 둡니다(값 = binding canonical
//! bytes). 그래서 서로 다른 binding의 동시 편집은 conflict 없이 합쳐지고, 같은 binding을 양쪽이 다르게 바꾸거나 한쪽이
//! 바꾸고 다른 쪽이 지우면 그 binding 경로 하나만 conflict입니다. 여기서는 경로 단위 3-way만 보므로 값은 해석하지 않는
//! 자리 bytes입니다. 값 bytes의 해석과 문서 역투영은 semantic-diff가 하고(`stellar_semantic_diff::bindings`), 실제
//! binding bytes로 같은 속성의 두 binding이 invalid-result conflict가 되는지는 통합 시험(`binding_semantic_merge`)이
//! 봅니다.

mod common;

use common::*;
use stellar_semantic_diff::bindings::NODE_BINDING;
use stellar_semantic_diff::core_types::property::PropertyPath;
use stellar_semantic_diff::snapshot::SemanticSnapshot;
use stellar_semantic_diff::value::SemanticValue;
use stellar_semantic_merge::model::ConflictTarget;

const BINDING_A: u64 = 100;
const BINDING_B: u64 = 101;

fn binding_path(binding: u64) -> PropertyPath {
    PropertyPath::with_keys(sid(ROOT), vec![NODE_BINDING])
        .with_key_segment(&sid(binding).to_string())
}

fn bytes(tag: u8) -> SemanticValue {
    SemanticValue::Bytes(vec![1, 0, tag])
}

fn base() -> SemanticSnapshot {
    let root = node(ROOT, None, 0x80, "root");
    let base = snapshot(vec![root]);
    let base = put(&base, &binding_path(BINDING_A), bytes(1));
    put(&base, &binding_path(BINDING_B), bytes(2))
}

fn without(snapshot: &SemanticSnapshot, path: &PropertyPath) -> SemanticSnapshot {
    let mut out = snapshot.clone();
    let mut object = out.remove(path.root()).unwrap();
    object.remove_property(path).unwrap();
    out.insert(object).unwrap();
    out
}

fn value(snapshot: &SemanticSnapshot, path: &PropertyPath) -> Option<SemanticValue> {
    snapshot.get(path.root()).unwrap().property(path).cloned()
}

#[test]
fn different_bindings_merge_cleanly() {
    let base = base();
    let ours = put(&base, &binding_path(BINDING_A), bytes(3));
    let theirs = without(&base, &binding_path(BINDING_B));
    let added = put(&base, &binding_path(102), bytes(4));
    for (a, b) in [(&ours, &theirs), (&theirs, &ours), (&ours, &added)] {
        let result = run(&base, a, b);
        assert!(result.is_clean(), "{:?}", result.conflicts);
    }
    let result = run(&base, &ours, &theirs);
    assert_eq!(
        value(&result.merged, &binding_path(BINDING_A)),
        Some(bytes(3))
    );
    assert_eq!(value(&result.merged, &binding_path(BINDING_B)), None);
}

#[test]
fn same_binding_changed_twice_or_changed_and_removed_conflicts_on_that_binding() {
    let base = base();
    let ours = put(&base, &binding_path(BINDING_A), bytes(3));
    let theirs = put(&base, &binding_path(BINDING_A), bytes(4));
    let removed = without(&base, &binding_path(BINDING_A));
    for other in [&theirs, &removed] {
        let result = run(&base, &ours, other);
        assert_eq!(result.conflicts.len(), 1, "{:?}", result.conflicts);
        assert_eq!(
            result.conflicts[0].target,
            ConflictTarget::Property(binding_path(BINDING_A))
        );
    }
    assert!(run(&base, &ours, &ours).is_clean());
}
