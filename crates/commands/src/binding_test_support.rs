#![cfg(any(test, feature = "test-support"))]
//! **테스트 전용** Binding 편집 command 생성기(ADR-0166, VII.6.1). property test·fuzz가 [`crate::test_support`]를 거쳐
//! 씁니다. 프로덕션 경로는 이 모듈을 호출하지 않습니다.

use stellar_core_types::ids::StableId;
use stellar_core_types::property::{PropertyKey, PropertyPath};
use stellar_core_types::typed_value::TypedValue;
use stellar_document::binding_record::{BindingOwner, BindingRecord};
use stellar_document::expressions::ast::{ExprNode, ExprNodeId, ExpressionAst, ReferenceTarget};
use stellar_document::expressions::types::{ExpressionType, TypeSpec};
use stellar_document::model::DocumentModel;
use stellar_document::test_support::random_document::SplitMix64;

use crate::binding_edit::{BindingEdit, EditBinding};

/// 모든 node 종류에 있는 `visible`(boolean 포트) 속성 key.
const VISIBLE: PropertyKey = PropertyKey(0x0001);

fn pick<T: Copy>(rng: &mut SplitMix64, items: &[T]) -> Option<T> {
    (!items.is_empty()).then(|| items[rng.below(items.len() as u64) as usize])
}

/// 불리언 리터럴 하나, 또는 다른 node의 `visible` 읽기 하나.
fn source(
    model: &DocumentModel,
    node: StableId,
    rng: &mut SplitMix64,
    ids: &mut crate::test_support::FreshIds,
) -> Option<ExpressionAst> {
    let root = ExprNodeId::new(ids.fresh());
    let others: Vec<StableId> = crate::tree::node_ids(model)
        .into_iter()
        .filter(|id| *id != node)
        .collect();
    let payload = match (rng.below(3), pick(rng, &others)) {
        (0, Some(other)) => ExprNode::reference(
            root,
            ReferenceTarget::Property(PropertyPath::with_keys(other, vec![VISIBLE])),
        ),
        _ => ExprNode::literal(root, TypedValue::Boolean(rng.below(2) == 0)),
    };
    ExpressionAst::new(root, vec![payload]).ok()
}

/// 무작위 문서에 대한 Binding 편집 하나(command 생성기, VII.6.1). binding이 없으면 node 하나의 `visible`에 binding을
/// 만들고, 있으면 만들기·바꾸기·지우기 가운데 하나를 고릅니다.
pub(crate) fn random_edit(
    model: &DocumentModel,
    rng: &mut SplitMix64,
    ids: &mut crate::test_support::FreshIds,
) -> Option<crate::command::Command> {
    let boolean = TypeSpec::required(ExpressionType::Boolean);
    let bound: Vec<StableId> = model.all_bindings().map(|binding| binding.id).collect();
    let edit = if bound.is_empty() || rng.below(3) == 0 {
        let free: Vec<StableId> = crate::tree::node_ids(model)
            .into_iter()
            .filter(|node| model.node_bindings(*node).next().is_none())
            .collect();
        let node = pick(rng, &free)?;
        BindingEdit::Create(BindingRecord {
            id: ids.fresh(),
            target: PropertyPath::with_keys(node, vec![VISIBLE]),
            value_type: boolean,
            owner: BindingOwner::Node(node),
            source: source(model, node, rng, ids)?,
        })
    } else {
        let binding = pick(rng, &bound)?;
        let node = model.binding(binding)?.node();
        match rng.below(2) {
            0 => BindingEdit::Replace {
                binding,
                value_type: boolean,
                source: source(model, node, rng, ids)?,
            },
            _ => BindingEdit::Delete { binding },
        }
    };
    let command = EditBinding { edit };
    command.validate(model).ok()?;
    Some(crate::command::Command::EditBinding(Box::new(command)))
}
