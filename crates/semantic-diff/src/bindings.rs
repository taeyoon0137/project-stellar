//! node 속성 Binding의 semantic snapshot 투영 (ADR-0162).
//!
//! Binding 하나 = target root node 객체의 `[0xED20] + binding id` 속성 하나이고, 값은 binding canonical bytes
//! (`BindingRecord::encode`, ADR-0026 배치)입니다. 그래서 서로 다른 binding의 동시 편집은 다른 경로라 충돌하지 않고,
//! 같은 binding을 양쪽이 다르게 바꾸거나 한쪽이 바꾸고 한쪽이 지우면 그 경로의 충돌입니다(속성 단위 3-way 규칙 그대로).
//! 두 쪽이 같은 속성에 서로 다른 binding을 두면 경로는 달라도 결과가 "속성 하나에 binding 하나"를 어기므로, snapshot
//! validator(`SnapshotViolation::DuplicateBindingTarget`)가 결과 검증에서 잡아 invalid-result conflict가 됩니다.
//! binding이 없는 node 객체에는 속성이 없으므로 binding이 없는 문서의 snapshot은 그대로입니다. [`restore`]가 같은
//! 속성에서 record를 다시 만듭니다(merge 결과 반영).

use std::collections::BTreeMap;

use stellar_core_types::ids::StableId;
use stellar_core_types::property::{PathSegment, PropertyKey, PropertyPath};
use stellar_core_types::reserved::guides::SNAPSHOT_NODE_BINDING;
use stellar_document::binding_record::BindingRecord;
use stellar_document::records::DocumentRecords;

use crate::records::{ProjectionError, ProjectionFailure};
use crate::snapshot::{ObjectKind, Origin, SemanticObject, SemanticSnapshot, SnapshotError};
use crate::value::SemanticValue;

/// Binding 하나(경로 tail = binding id).
pub const NODE_BINDING: PropertyKey = PropertyKey(SNAPSHOT_NODE_BINDING);

/// 변경 경로의 Semantic Diff 범주: Binding이면 `bindings`, 그 밖은 `None`.
pub fn category(path: &PropertyPath) -> Option<&'static str> {
    (path.keys().first() == Some(&NODE_BINDING)).then_some("bindings")
}

/// 문서 레코드의 Binding을 target root node 객체에 투영합니다.
pub(crate) fn project(
    records: &DocumentRecords,
    objects: &mut [SemanticObject],
) -> Result<(), SnapshotError> {
    if records.bindings.is_empty() {
        return Ok(());
    }
    let index: BTreeMap<StableId, usize> = objects
        .iter()
        .enumerate()
        .filter(|(_, object)| matches!(object.kind(), ObjectKind::Node(_)))
        .map(|(at, object)| (object.id(), at))
        .collect();
    for binding in &records.bindings {
        let at = *index
            .get(&binding.node())
            .ok_or(SnapshotError::BindingTargetMissing {
                binding: binding.id,
            })?;
        let object = &mut objects[at];
        let path = object
            .path(&[NODE_BINDING])
            .with_key_segment(&binding.id.to_string());
        object.insert_property(path, SemanticValue::Bytes(binding.encode()))?;
    }
    Ok(())
}

fn fail(object: StableId, detail: impl ToString) -> ProjectionError {
    ProjectionError {
        object,
        reason: ProjectionFailure::InvalidValue {
            key: NODE_BINDING,
            detail: detail.to_string(),
        },
    }
}

/// snapshot에서 문서 `document`의 Binding을 `records`에 되살립니다. 값은 canonical bytes이고 경로 tail·target root가
/// 값과 같아야 합니다(고쳐 넣지 않고 거부).
pub(crate) fn restore(
    snapshot: &SemanticSnapshot,
    document: StableId,
    records: &mut DocumentRecords,
) -> Result<(), ProjectionError> {
    let origin = Origin::Document(document);
    for object in snapshot
        .objects()
        .filter(|o| o.origin() == origin && matches!(o.kind(), ObjectKind::Node(_)))
    {
        for (path, value) in object.properties() {
            if path.keys() != [NODE_BINDING] {
                continue;
            }
            let Some(PathSegment::Key(tail)) = path.tail() else {
                return Err(fail(object.id(), "Binding 경로 tail이 없습니다"));
            };
            let SemanticValue::Bytes(bytes) = value else {
                return Err(fail(object.id(), "Binding 값이 bytes가 아닙니다"));
            };
            let binding = BindingRecord::decode(bytes).map_err(|e| fail(object.id(), e))?;
            if binding.id.to_string() != *tail || binding.node() != object.id() {
                return Err(fail(
                    object.id(),
                    "Binding id·target node가 경로와 다릅니다",
                ));
            }
            records.bindings.push(binding);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::SnapshotBuilder;
    use crate::diff::diff;
    use crate::records::document_records;
    use stellar_core_types::order_key::OrderKey;
    use stellar_core_types::typed_value::TypedValue;
    use stellar_document::binding_record::BindingOwner;
    use stellar_document::definitions::{DocumentDefinition, PageDefinition, ViewDefinition};
    use stellar_document::expressions::ast::{ExprNode, ExprNodeId, ExpressionAst};
    use stellar_document::expressions::types::{ExpressionType, TypeSpec};
    use stellar_document::frame::FramePayload;
    use stellar_document::records::{NodePayload, NodeRecord};

    fn sid(n: u64) -> StableId {
        StableId::new_v7(n, 0x0e2, n)
    }

    fn records() -> DocumentRecords {
        let mut definition = DocumentDefinition::new(sid(1), "doc".into());
        let mut page = PageDefinition::new(sid(2), "page".into());
        page.add_view(ViewDefinition::new(sid(3), "view".into(), sid(10)))
            .unwrap();
        definition.add_page(page).unwrap();
        let mut records = DocumentRecords::new(definition);
        records.nodes.push(NodeRecord {
            id: sid(10),
            parent: None,
            order_key: OrderKey::between(None, None),
            visible: true,
            locked: false,
            display_name: "root".into(),
            payload: NodePayload::Frame(FramePayload::default()),
        });
        records
    }

    fn binding(id: u64, key: u32, value: bool) -> BindingRecord {
        let root = ExprNodeId::new(sid(id + 100));
        BindingRecord {
            id: sid(id),
            target: PropertyPath::with_keys(sid(10), vec![PropertyKey(key)]),
            value_type: TypeSpec::required(ExpressionType::Boolean),
            owner: BindingOwner::Node(sid(10)),
            source: ExpressionAst::new(
                root,
                vec![ExprNode::literal(root, TypedValue::Boolean(value))],
            )
            .unwrap(),
        }
    }

    fn snapshot(records: &DocumentRecords) -> SemanticSnapshot {
        let mut builder = SnapshotBuilder::new();
        builder.add_document(records).unwrap();
        builder.finish()
    }

    /// 검증 기준(ADR-0162, S17): binding 하나는 target node 객체의 속성 하나이고, 문서 → snapshot → 문서 왕복이
    /// 무손실입니다. 한 binding의 변경은 그 경로 하나만 바꾸며 범주는 `bindings`입니다.
    #[test]
    fn bindings_project_per_binding_and_round_trip() {
        let mut working = records();
        working.bindings = vec![binding(500, 0x0104, true), binding(501, 0x0105, false)];
        let projected = snapshot(&working);
        let root = projected.get(sid(10)).unwrap();
        let path = root
            .path(&[NODE_BINDING])
            .with_key_segment(&sid(500).to_string());
        assert_eq!(
            root.property(&path),
            Some(&SemanticValue::Bytes(working.bindings[0].encode()))
        );
        let back = document_records(&projected, sid(1)).unwrap().records;
        assert_eq!(back, working);
        let plain = snapshot(&records());
        assert_eq!(
            plain.get(sid(10)).unwrap().properties().len() + 2,
            root.properties().len()
        );

        let mut changed = working.clone();
        changed.bindings[0] = binding(500, 0x0104, false);
        let changes = diff(&projected, &snapshot(&changed));
        let paths: Vec<_> = changes
            .changes()
            .iter()
            .map(|change| match change {
                crate::change::SemanticChange::SetProperty(property) => Some(property.path.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(paths, vec![Some(path.clone())], "{changes:?}");
        assert_eq!(category(&path), Some("bindings"));

        // 경로 tail·target이 값과 다른 snapshot은 고쳐 넣지 않고 거부합니다.
        let mut broken = projected.clone();
        let mut object = broken.remove(sid(10)).unwrap();
        object
            .set_property(path, SemanticValue::Bytes(working.bindings[1].encode()))
            .unwrap();
        broken.insert(object).unwrap();
        assert!(document_records(&broken, sid(1)).is_err());
    }

    /// 검증 기준(ADR-0162 결정 5 개정): 같은 속성에 binding이 둘이면 snapshot validator가 그 속성과 binding들을 알립니다.
    #[test]
    fn two_bindings_on_one_property_are_a_snapshot_violation() {
        use crate::validate::{validate_snapshot, SnapshotViolation};
        let mut working = records();
        working.bindings = vec![binding(500, 0x0104, true), binding(501, 0x0105, true)];
        assert!(validate_snapshot(&snapshot(&working)).is_empty());
        working.bindings[1] = binding(501, 0x0104, false);
        assert_eq!(
            validate_snapshot(&snapshot(&working)),
            [SnapshotViolation::DuplicateBindingTarget {
                target: PropertyPath::with_keys(sid(10), vec![PropertyKey(0x0104)]),
                bindings: vec![sid(500), sid(501)],
            }]
            .into()
        );
    }
}
