//! 문서 Binding record와 bindings 계층 `ValueBinding`의 canonical bytes 대조(ADR-0162 결정 2).
//!
//! document는 bindings crate에 의존하지 않으므로 같은 ADR-0026 배치를 따로 구현합니다. 두 구현이 byte 단위로 같아야
//! 문서에 저장한 binding을 bindings 계층(`BindingStore`)이 `ValueBinding::from_bytes`로 그대로 읽습니다.

use stellar_bindings::binding::{BindingId, ScopeOwner, ValueBinding};
use stellar_core_types::ids::StableId;
use stellar_core_types::property::{PropertyKey, PropertyPath};
use stellar_core_types::reference::{ComponentRef, NodeRef, TokenRef};
use stellar_core_types::typed_value::TypedValue;
use stellar_document::binding_record::{BindingOwner, BindingRecord};
use stellar_expressions::ast::{
    EnvironmentKey, ExprNode, ExprNodeId, ExpressionAst, ReferenceTarget,
};
use stellar_expressions::ops::BinaryOp;
use stellar_expressions::types::{EnumTypeId, ExpressionType, TypeSpec};

fn sid(n: u64) -> StableId {
    StableId::new_v7(1_700_000_000_000 + n, 0x0b1, n)
}

fn source(seed: u64) -> ExpressionAst {
    let root = ExprNodeId::new(sid(seed));
    let lhs = ExprNodeId::new(sid(seed + 1));
    let rhs = ExprNodeId::new(sid(seed + 2));
    ExpressionAst::new(
        root,
        vec![
            ExprNode::binary(root, BinaryOp::Add, lhs, rhs),
            ExprNode::reference(lhs, ReferenceTarget::Token(TokenRef::new(sid(90)))),
            ExprNode::reference(rhs, ReferenceTarget::Environment(EnvironmentKey::new(7))),
        ],
    )
    .unwrap()
}

#[test]
fn document_binding_bytes_equal_value_binding_bytes() {
    let cases = [
        (
            PropertyPath::with_keys(sid(10), vec![PropertyKey(0x0104)]),
            TypeSpec::required(ExpressionType::Length),
            BindingOwner::Node(sid(10)),
        ),
        (
            PropertyPath::with_keys(sid(11), vec![PropertyKey(0x0A02)]).with_key_segment("가/나"),
            TypeSpec::optional(ExpressionType::Enum(EnumTypeId::new(0x0d01))),
            BindingOwner::Component(sid(12)),
        ),
        (
            PropertyPath::with_keys(sid(13), vec![PropertyKey(1), PropertyKey(2)]).with_index(4),
            TypeSpec::required(ExpressionType::Color),
            BindingOwner::Node(sid(14)),
        ),
    ];
    for (n, (target, value_type, owner)) in cases.into_iter().enumerate() {
        let record = BindingRecord {
            id: sid(100 + n as u64),
            target: target.clone(),
            value_type,
            owner,
            source: source(200 + 10 * n as u64),
        };
        let scope = match owner {
            BindingOwner::Node(id) => ScopeOwner::Node(NodeRef::new(id)),
            BindingOwner::Component(id) => ScopeOwner::Component(ComponentRef::new(id)),
        };
        let binding = ValueBinding::new(
            BindingId::new(record.id),
            target,
            record.source.clone(),
            value_type,
            scope,
        );
        let bytes = binding.to_bytes().unwrap();
        assert_eq!(record.encode(), bytes, "case {n}");
        assert_eq!(BindingRecord::decode(&bytes).unwrap(), record);
        assert_eq!(ValueBinding::from_bytes(&record.encode()).unwrap(), binding);
    }
    // 리터럴 source도 같습니다.
    let root = ExprNodeId::new(sid(300));
    let literal = ExpressionAst::new(
        root,
        vec![ExprNode::literal(root, TypedValue::Boolean(true))],
    )
    .unwrap();
    let record = BindingRecord {
        id: sid(301),
        target: PropertyPath::with_keys(sid(10), vec![PropertyKey(0x0110)]),
        value_type: TypeSpec::required(ExpressionType::Boolean),
        owner: BindingOwner::Node(sid(10)),
        source: literal,
    };
    assert!(ValueBinding::from_bytes(&record.encode()).is_ok());
}
