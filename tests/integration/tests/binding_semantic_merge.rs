//! node 속성 Binding의 의미 병합 종단 시험(ADR-0162 결정 5).
//!
//! 실제 문서 레코드의 Binding(`BindingRecord::encode` bytes)을 snapshot에 투영해 병합하고, 결과를 문서 레코드로 되돌려
//! 문서 validator까지 확인합니다. 서로 다른 속성의 binding은 충돌 없이 합쳐지고, 두 쪽이 같은 속성에 서로 다른 binding을
//! 더하면 결과가 "속성 하나에 binding 하나" 규칙을 어기므로 clean이 아니라 invalid-result conflict입니다.

use stellar_core_types::property::{PropertyKey, PropertyPath};
use stellar_core_types::typed_value::TypedValue;
use stellar_document::binding_record::{BindingOwner, BindingRecord};
use stellar_document::context::fixtures::{sid, SceneBuilder};
use stellar_document::records::DocumentRecords;
use stellar_document::validate::validate_document;
use stellar_expressions::ast::{ExprNode, ExprNodeId, ExpressionAst};
use stellar_expressions::types::{ExpressionType, TypeSpec};
use stellar_semantic_diff::bindings::NODE_BINDING;
use stellar_semantic_diff::build::SnapshotBuilder;
use stellar_semantic_diff::records::document_records;
use stellar_semantic_diff::snapshot::SemanticSnapshot;
use stellar_semantic_merge::merge::merge;
use stellar_semantic_merge::model::{ConflictKind, ConflictTarget, MergeInput};

const NODE: u64 = 11;

fn binding(id: u64, key: u32, value: bool) -> BindingRecord {
    let root = ExprNodeId::new(sid(id + 1_000));
    BindingRecord {
        id: sid(id),
        target: PropertyPath::with_keys(sid(NODE), vec![PropertyKey(key)]),
        value_type: TypeSpec::required(ExpressionType::Boolean),
        owner: BindingOwner::Node(sid(NODE)),
        source: ExpressionAst::new(
            root,
            vec![ExprNode::literal(root, TypedValue::Boolean(value))],
        )
        .unwrap(),
    }
}

fn snapshot(bindings: Vec<BindingRecord>) -> SemanticSnapshot {
    let mut model = SceneBuilder::new(sid(1), sid(2), sid(3), sid(10))
        .frame(sid(NODE), sid(10))
        .build();
    for record in bindings {
        model.set_binding(record).unwrap();
    }
    let mut builder = SnapshotBuilder::new();
    builder.add_document(&model.to_records().unwrap()).unwrap();
    builder.finish()
}

fn merged_records(
    base: &SemanticSnapshot,
    ours: &SemanticSnapshot,
    theirs: &SemanticSnapshot,
) -> (
    DocumentRecords,
    Vec<stellar_semantic_merge::model::SemanticConflict>,
) {
    let result = merge(&MergeInput {
        base: base.clone(),
        ours: ours.clone(),
        theirs: theirs.clone(),
    })
    .unwrap();
    let records = document_records(&result.merged, sid(1)).unwrap().records;
    (records, result.conflicts)
}

fn binding_path(id: u64) -> PropertyPath {
    PropertyPath::with_keys(sid(NODE), vec![NODE_BINDING]).with_key_segment(&sid(id).to_string())
}

#[test]
fn different_bindings_merge_into_a_valid_document() {
    let base = snapshot(vec![binding(500, 0x0104, true)]);
    let ours = snapshot(vec![binding(500, 0x0104, false)]);
    let theirs = snapshot(vec![binding(500, 0x0104, true), binding(501, 0x0105, true)]);
    let (records, conflicts) = merged_records(&base, &ours, &theirs);
    assert!(conflicts.is_empty(), "{conflicts:?}");
    validate_document(&records).unwrap();
    assert_eq!(
        records.bindings,
        vec![binding(500, 0x0104, false), binding(501, 0x0105, true)]
    );
}

#[test]
fn both_sides_binding_the_same_property_is_an_invalid_result_conflict() {
    // 검증 기준(ADR-0162 결정 5 개정): 예전에는 경로가 달라 clean으로 합쳐졌고, 결과 문서는 validator가 거부했습니다.
    let base = snapshot(Vec::new());
    let ours = snapshot(vec![binding(500, 0x0104, true)]);
    let theirs = snapshot(vec![binding(501, 0x0104, false)]);
    let (records, conflicts) = merged_records(&base, &ours, &theirs);
    let targets: Vec<(ConflictKind, ConflictTarget)> = conflicts
        .iter()
        .map(|conflict| (conflict.kind, conflict.target.clone()))
        .collect();
    assert_eq!(
        targets,
        vec![
            (
                ConflictKind::InvalidResult,
                ConflictTarget::Property(binding_path(500))
            ),
            (
                ConflictKind::InvalidResult,
                ConflictTarget::Property(binding_path(501))
            ),
        ]
    );
    // conflict를 남긴 candidate는 두 binding을 모두 되돌려 문서 규칙을 지킵니다.
    validate_document(&records).unwrap();
    assert!(records.bindings.is_empty());
    // 같은 binding을 양쪽이 같게 더하면 conflict가 아닙니다.
    let (records, conflicts) = merged_records(&base, &ours, &ours);
    assert!(conflicts.is_empty(), "{conflicts:?}");
    assert_eq!(records.bindings, vec![binding(500, 0x0104, true)]);
}
