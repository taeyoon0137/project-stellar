//! node 속성 Binding의 semantic snapshot 투영 (ADR-0162).
//!
//! Binding 하나 = target root node 객체의 `[0xED20] + binding id` 속성 하나이고, 값은 binding canonical bytes
//! (`BindingRecord::encode`, ADR-0026 배치)입니다. 그래서 서로 다른 binding의 동시 편집은 다른 경로라 충돌하지 않고,
//! 같은 binding을 양쪽이 다르게 바꾸거나 한쪽이 바꾸고 한쪽이 지우면 그 경로의 충돌입니다(속성 단위 3-way 규칙 그대로).
//! 두 쪽이 같은 속성에 서로 다른 binding을 두면 경로는 달라도 결과가 "속성 하나에 binding 하나"를 어기므로, snapshot
//! validator(`SnapshotViolation::DuplicateBindingTarget`)가 결과 검증에서 잡아 invalid-result conflict가 됩니다.
//! binding이 없는 node 객체에는 속성이 없으므로 binding이 없는 문서의 snapshot은 그대로입니다. [`restore`]가 같은
//! 속성에서 record를 다시 만듭니다(merge 결과 반영).
//!
//! 컴포넌트 정의 tree node의 Binding(owner는 그 컴포넌트, ADR-0165 결정 1)도 같은 속성으로 정의 node 객체에 투영하고
//! ([`project_all`]), 컴포넌트 역투영이 같은 속성에서 되살립니다([`restore_origin`]). 그래서 컴포넌트 원본 병합이 정의
//! node Binding을 버리지 않습니다.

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
    project_all(&records.bindings, objects)
}

/// Binding을 target root node 객체(`objects` 안)에 투영합니다. 문서 Binding과 정의 node Binding이 같이 씁니다.
pub(crate) fn project_all<'a>(
    bindings: impl IntoIterator<Item = &'a BindingRecord>,
    objects: &mut [SemanticObject],
) -> Result<(), SnapshotError> {
    let mut bindings = bindings.into_iter().peekable();
    if bindings.peek().is_none() {
        return Ok(());
    }
    let index: BTreeMap<StableId, usize> = objects
        .iter()
        .enumerate()
        .filter(|(_, object)| matches!(object.kind(), ObjectKind::Node(_)))
        .map(|(at, object)| (object.id(), at))
        .collect();
    for binding in bindings {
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
    restore_origin(snapshot, Origin::Document(document), &mut records.bindings)
}

/// snapshot에서 출처 `origin`의 node 객체에 투영된 Binding을 `out`에 되살립니다(객체 id 순, 한 객체 안에서는 binding id
/// 순). 값은 canonical bytes이고 경로 tail·target root가 값과 같아야 합니다(고쳐 넣지 않고 거부).
pub(crate) fn restore_origin(
    snapshot: &SemanticSnapshot,
    origin: Origin,
    out: &mut Vec<BindingRecord>,
) -> Result<(), ProjectionError> {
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
            out.push(binding);
        }
    }
    Ok(())
}
