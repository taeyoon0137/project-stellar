//! 두 [`SemanticSnapshot`]의 의미 diff (XIV.3.3~).
//!
//! **객체 대응은 StableId로만 합니다(XIV.3.3).** 이름·geometry·내용 유사도로 rename이나
//! 이동을 추정하지 않습니다. 따라서 같은 이름·같은 모양이라도 StableId가 다르면 삭제 +
//! 추가입니다. 같은 StableId라도 종류나 범위(`Origin`)가 다르면 속성 단위로 비교할 수 없는
//! 다른 객체이므로 역시 삭제 + 추가로 냅니다.
//!
//! **위치는 parent와 OrderKey로 분류합니다(XIV.3.5).** parent가 바뀌면 MoveObject(새 OrderKey
//! 포함), 같은 parent에서 OrderKey가 바뀌면 ReorderObject입니다. 순서는 OrderKey의 의미 순서
//! (byte 사전순)이며 레코드 배열 순서·chunk·파일 배치는 snapshot에 없으므로 저장 chunk 이동만
//! 있는 경우 변경이 0입니다. 위치 변경은 같은 객체의 속성 변경보다 앞에 둡니다.
//!
//! **출처(XIV.3.6)**: 컴포넌트 정의(정의 resource·정의 tree·Slot) 변경은 ComponentDefinition,
//! scene 인스턴스의 Property·Slot override 변경은 InstanceOverride 출처를 가집니다. 같은 값
//! 변화라도 어디서 바뀌었는지 구분됩니다([`property_provenance`]).
//!
//! **속성 비교는 `StableId + PropertyPath` 단위입니다(XIV.3.4).** 같은 정체성 객체의 속성 map을
//! 경로 오름차순으로 merge-join해 값이 다른 경로마다 변경 하나를 냅니다. 값 비교는
//! canonical 비교([`SemanticValue::canonical_eq`])이며 float은 bit 단위입니다 — epsilon
//! diff를 쓰지 않으므로 bit가 다른 유한 float은 항상 변경입니다. 한쪽에만 있는 경로는
//! `None` ↔ 값 변경입니다.
//!
//! **결정론(XIV.3.8)**: 결과는 [`canonical_order`](문서, 객체, 속성 경로, 변경 종류)로 정렬된
//! [`SemanticDiff`]이며 canonical bytes를 가집니다. snapshot이 StableId map이라 입력 레코드·
//! builder 호출 순서와 무관하게 같은 bytes가 나옵니다.
//!
//! 두 snapshot을 StableId 오름차순으로 한 번 merge-join하므로 비용은 객체·속성 수에 선형입니다.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use stellar_core_types::property::PropertyPath;

use crate::change::{Position, PositionChange, PropertyChange, Provenance, SemanticChange};
use crate::codec::{self, DecodeError};
use crate::keys;
use crate::snapshot::{NodeKind, ObjectKind, Origin, SemanticObject, SemanticSnapshot};
use crate::value::SemanticValue;

/// 객체의 기본 출처(범위에서 유도).
pub fn object_provenance(object: &SemanticObject) -> Provenance {
    match object.origin() {
        Origin::Project => Provenance::Project,
        Origin::ProjectComponent(component) => Provenance::ProjectComponentDefinition(component),
        Origin::Document(document) => Provenance::Document { document },
        Origin::Component {
            document,
            component,
        } => Provenance::ComponentDefinition {
            document,
            component,
        },
    }
}

/// `base`에서 `target`으로 가는 의미 변경 목록.
///
/// StableId 대응에 따른 객체 추가·삭제(XIV.3.3), 같은 정체성 객체의 속성 변경(XIV.3.4),
/// 이동·재정렬(XIV.3.5)을 계산하고 [`canonical_order`]로 정렬해 반환합니다(XIV.3.8).
pub fn diff(base: &SemanticSnapshot, target: &SemanticSnapshot) -> SemanticDiff {
    let mut changes = Vec::new();
    let mut left = base.objects().peekable();
    let mut right = target.objects().peekable();
    loop {
        let order = match (left.peek(), right.peek()) {
            (None, None) => break,
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (Some(a), Some(b)) => a.id().cmp(&b.id()),
        };
        match order {
            Ordering::Less => {
                if let Some(a) = left.next() {
                    changes.push(SemanticChange::removed(object_provenance(a), a.clone()));
                }
            }
            Ordering::Greater => {
                if let Some(b) = right.next() {
                    changes.push(SemanticChange::added(object_provenance(b), b.clone()));
                }
            }
            Ordering::Equal => {
                if let (Some(a), Some(b)) = (left.next(), right.next()) {
                    diff_matched(a, b, &mut changes);
                }
            }
        }
    }
    SemanticDiff::new(changes)
}

/// 변경의 결정론적 정렬 순서(XIV.3.8).
///
/// key: (문서 — 프로젝트 범위(`None`)가 먼저, 객체 StableId, 속성 경로 — 객체 단위 변경
/// (`None`)이 먼저, 변경 종류 code). 남은 동률(예: 같은 객체를 두 번 다루는 비정상 목록)은
/// 변경 canonical bytes로 깨므로 전순서입니다. 객체 경로는 diff 양쪽에서 바뀔 수 있는 tree
/// 경로 대신 불변 StableId를 씁니다.
pub fn canonical_order(a: &SemanticChange, b: &SemanticChange) -> Ordering {
    a.document()
        .cmp(&b.document())
        .then_with(|| a.object_id().cmp(&b.object_id()))
        .then_with(|| a.property_path().cmp(&b.property_path()))
        .then_with(|| a.kind().code().cmp(&b.kind().code()))
        .then_with(|| codec::change_bytes(a).cmp(&codec::change_bytes(b)))
}

/// canonical 순서로 정렬된 변경 목록(XIV.3.8).
///
/// 만드는 방법과 무관하게 같은 변경 집합은 같은 순서·같은 bytes가 됩니다. 슬라이스로
/// 역참조됩니다.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SemanticDiff {
    changes: Vec<SemanticChange>,
}

impl SemanticDiff {
    /// 변경 목록을 canonical 순서로 정렬해 만듭니다.
    pub fn new(mut changes: Vec<SemanticChange>) -> SemanticDiff {
        changes.sort_by(canonical_order);
        SemanticDiff { changes }
    }

    /// 변경 목록(canonical 순서).
    pub fn changes(&self) -> &[SemanticChange] {
        &self.changes
    }

    /// 변경 목록을 꺼냅니다.
    pub fn into_changes(self) -> Vec<SemanticChange> {
        self.changes
    }

    /// canonical bytes([`codec`] 형식, 헤더 `SDIF`).
    pub fn to_canonical_bytes(&self) -> Vec<u8> {
        codec::diff_to_bytes(&self.changes)
    }

    /// canonical bytes를 읽습니다. canonical 순서가 아니면 거부합니다.
    pub fn from_canonical_bytes(bytes: &[u8]) -> Result<SemanticDiff, DecodeError> {
        let changes = codec::diff_from_bytes(bytes)?;
        if changes
            .windows(2)
            .any(|pair| canonical_order(&pair[0], &pair[1]) != Ordering::Less)
        {
            return Err(DecodeError::NonCanonicalOrder {
                field: "diff.changes",
            });
        }
        Ok(SemanticDiff { changes })
    }
}

impl std::ops::Deref for SemanticDiff {
    type Target = [SemanticChange];

    fn deref(&self) -> &[SemanticChange] {
        &self.changes
    }
}

/// 같은 StableId 객체 한 쌍을 비교합니다.
fn diff_matched(base: &SemanticObject, target: &SemanticObject, out: &mut Vec<SemanticChange>) {
    if !base.same_identity(target) {
        out.push(SemanticChange::removed(
            object_provenance(base),
            base.clone(),
        ));
        out.push(SemanticChange::added(
            object_provenance(target),
            target.clone(),
        ));
        return;
    }
    let provenance = object_provenance(target);
    let (from, to) = (Position::of(base), Position::of(target));
    if from.parent != to.parent {
        out.push(SemanticChange::MoveObject(PositionChange {
            provenance,
            object: target.id(),
            from,
            to,
        }));
    } else if from.order_key != to.order_key {
        out.push(SemanticChange::ReorderObject(PositionChange {
            provenance,
            object: target.id(),
            from,
            to,
        }));
    }
    for (path, old, new) in changed_properties(base.properties(), target.properties()) {
        out.push(SemanticChange::property(
            target.kind(),
            PropertyChange {
                provenance: property_provenance(base, target, path),
                path: path.clone(),
                old: old.cloned(),
                new: new.cloned(),
            },
        ));
    }
}

/// 속성 변경의 출처(XIV.3.6).
///
/// 문서 scene의 ComponentInstance node에서 `PROPERTY_OVERRIDES`·`SLOT_OVERRIDES` 아래 경로는
/// 인스턴스 override이고, 출처에 인스턴스와 참조 컴포넌트(이후 값 우선, 없으면 이전 값)를
/// 담습니다. 정의 참조 교체(`COMPONENT_REF`)와 공통 필드는 scene 변경입니다. 컴포넌트 정의
/// tree 안 nested instance의 override는 정의의 일부이므로 ComponentDefinition입니다.
pub fn property_provenance(
    base: &SemanticObject,
    target: &SemanticObject,
    path: &PropertyPath,
) -> Provenance {
    let default = object_provenance(target);
    let (Origin::Document(document), ObjectKind::Node(NodeKind::ComponentInstance)) =
        (target.origin(), target.kind())
    else {
        return default;
    };
    let first = path.keys().first().copied();
    if first != Some(keys::instance::PROPERTY_OVERRIDES)
        && first != Some(keys::instance::SLOT_OVERRIDES)
    {
        return default;
    }
    let reference = PropertyPath::with_keys(target.id(), vec![keys::instance::COMPONENT_REF]);
    let component =
        [target, base]
            .into_iter()
            .find_map(|object| match object.property(&reference) {
                Some(SemanticValue::Id(component)) => Some(*component),
                _ => None,
            });
    match component {
        Some(component) => Provenance::InstanceOverride {
            document,
            instance: target.id(),
            component,
        },
        None => default,
    }
}

/// 두 속성 map에서 canonical 값이 다른 경로(경로 오름차순)와 이전·이후 값.
fn changed_properties<'a>(
    base: &'a BTreeMap<PropertyPath, SemanticValue>,
    target: &'a BTreeMap<PropertyPath, SemanticValue>,
) -> Vec<(
    &'a PropertyPath,
    Option<&'a SemanticValue>,
    Option<&'a SemanticValue>,
)> {
    let mut out = Vec::new();
    let mut left = base.iter().peekable();
    let mut right = target.iter().peekable();
    loop {
        let order = match (left.peek(), right.peek()) {
            (None, None) => break,
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (Some((a, _)), Some((b, _))) => a.cmp(b),
        };
        match order {
            Ordering::Less => {
                if let Some((path, value)) = left.next() {
                    out.push((path, Some(value), None));
                }
            }
            Ordering::Greater => {
                if let Some((path, value)) = right.next() {
                    out.push((path, None, Some(value)));
                }
            }
            Ordering::Equal => {
                if let (Some((path, a)), Some((_, b))) = (left.next(), right.next()) {
                    if !a.canonical_eq(b) {
                        out.push((path, Some(a), Some(b)));
                    }
                }
            }
        }
    }
    out
}
