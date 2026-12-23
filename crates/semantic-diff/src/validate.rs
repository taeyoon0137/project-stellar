//! semantic snapshot 무결성 validator (XIV.5.3).
//!
//! 선택 staging(XIV.5)·unstage(XIV.7)는 Index snapshot에 변경 일부만 적용합니다. 그 결과가 참조·구조
//! 무결성을 깨는지 이 validator로 확인합니다(아키텍처 §26.3 "참조·스키마·컴포넌트·토큰 무결성 검증").
//!
//! | 검사 | 위반 |
//! |---|---|
//! | parent 존재 | [`SnapshotViolation::MissingParent`](expression node·Variant의 owner는 binding 등 객체가 아닐 수 있어 제외) |
//! | parent cycle | [`SnapshotViolation::ParentCycle`] |
//! | 형제 OrderKey 유일(modifier stack은 별도 sequence) | [`SnapshotViolation::DuplicateOrderKey`] |
//! | 참조 대상 존재(View root, 문서 페이지·페이지 View·Slot 목록, clip·mask·boolean 대상, image asset, 컴포넌트 참조, token expression, AST child 등) | [`SnapshotViolation::DanglingReference`] |
//! | Page·View·Slot이 소속 목록에 있음 | [`SnapshotViolation::UnlistedMember`] |
//! | 부모 없는 node는 View root·컴포넌트 root | [`SnapshotViolation::OrphanRoot`] |
//! | instance override의 Property·Slot이 컴포넌트 interface에 있음 | [`SnapshotViolation::UnknownInterfaceMember`] |
//! | node 속성 하나에 Binding 하나(ADR-0162) | [`SnapshotViolation::DuplicateBindingTarget`] |
//!
//! 결과는 정렬된 집합이라 결정론적입니다. 입력 snapshot에 이미 있던 위반(예: snapshot에 담지 않은 asset을
//! 가리키는 image)은 호출자가 [`introduced_violations`]로 걸러 **변경 적용이 새로 만든 위반**만 봅니다. parent
//! 사슬은 반복문으로 따라가며 방문 집합으로 끝을 보장합니다(재귀 없음).

use std::collections::{BTreeMap, BTreeSet};

use stellar_core_types::ids::StableId;
use stellar_core_types::order_key::OrderKey;
use stellar_core_types::property::{PathSegment, PropertyKey, PropertyPath};
use stellar_document::binding_record::BindingRecord;

use crate::dependency::sibling_class;
use crate::keys;
use crate::snapshot::{NodeKind, ObjectKind, SemanticObject, SemanticSnapshot};
use crate::value::SemanticValue;

/// snapshot 무결성 위반.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SnapshotViolation {
    /// parent가 snapshot에 없음.
    MissingParent {
        /// 객체.
        object: StableId,
        /// 없는 parent.
        parent: StableId,
    },
    /// parent 사슬이 순환함(cycle 구성원 중 가장 작은 id).
    ParentCycle {
        /// cycle 대표 객체.
        object: StableId,
    },
    /// 같은 parent·sequence의 형제가 같은 OrderKey를 가짐.
    DuplicateOrderKey {
        /// parent.
        parent: StableId,
        /// 중복 key.
        key: OrderKey,
        /// 그 key를 가진 형제(오름차순).
        objects: Vec<StableId>,
    },
    /// 참조 대상이 snapshot에 없음.
    DanglingReference {
        /// 참조 속성 경로.
        path: PropertyPath,
        /// 없는 대상.
        target: StableId,
    },
    /// Page·View·Slot이 소속 목록에 없음.
    UnlistedMember {
        /// 객체.
        object: StableId,
        /// 목록 owner.
        owner: StableId,
        /// 목록 key.
        list: PropertyKey,
    },
    /// 부모 없는 node가 어떤 View root·컴포넌트 root도 아님.
    OrphanRoot {
        /// node.
        node: StableId,
    },
    /// instance override가 컴포넌트 interface에 없는 Property·Slot을 가리킴.
    UnknownInterfaceMember {
        /// override 경로.
        path: PropertyPath,
        /// interface에 없는 member id.
        member: StableId,
    },
    /// 같은 node 속성에 Binding이 둘 이상(ADR-0162). 서로 다른 binding id는 snapshot 경로가 달라 3-way 병합이 둘 다
    /// 받아들일 수 있으므로 결과 검증이 봅니다.
    DuplicateBindingTarget {
        /// 값을 받는 속성(root = binding이 붙은 node).
        target: PropertyPath,
        /// 그 속성의 binding(오름차순).
        bindings: Vec<StableId>,
    },
}

/// 값이 단일 객체 참조인 key.
const ID_REFERENCES: [PropertyKey; 9] = [
    keys::frame::CLIPPING,
    keys::IMAGE_ASSET,
    keys::VIEW_ROOT_FRAME,
    keys::COMPONENT_ROOT,
    keys::SLOT_HOST,
    keys::instance::COMPONENT_REF,
    keys::TOKEN_EXPRESSION,
    keys::modifier::MASK_SOURCE,
    keys::modifier::CLIP_SOURCE,
];

/// 값이 객체 참조 목록인 key.
const IDS_REFERENCES: [PropertyKey; 7] = [
    keys::DOCUMENT_PAGES,
    keys::PAGE_VIEWS,
    keys::COMPONENT_SLOTS,
    keys::COMPONENT_LOCAL_TOKENS,
    keys::SLOT_DEFAULT_CONTENT,
    keys::modifier::BOOLEAN_OPERANDS,
    keys::instance::SLOT_OVERRIDES,
];

/// 속성이 가리키는 객체 id(알려진 참조 key만, NIL 제외).
fn referenced_objects(path: &PropertyPath, value: &SemanticValue) -> Vec<StableId> {
    let Some(first) = path.keys().first().copied() else {
        return Vec::new();
    };
    let ids = match value {
        SemanticValue::Id(id) if ID_REFERENCES.contains(&first) => vec![*id],
        SemanticValue::Ids(ids) if IDS_REFERENCES.contains(&first) => ids.clone(),
        SemanticValue::Bytes(bytes) if first == keys::EXPR_CHILDREN => expression_children(bytes),
        _ => Vec::new(),
    };
    ids.into_iter().filter(|id| *id != StableId::NIL).collect()
}

/// `EXPR_CHILDREN` bytes(`u32` 개수 + (`u32` slot + 16바이트 id)*)의 대상 id. 형식이 어긋나면 읽은 데까지.
fn expression_children(bytes: &[u8]) -> Vec<StableId> {
    let Some(count) = bytes
        .get(..4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    else {
        return Vec::new();
    };
    bytes[4..]
        .chunks_exact(20)
        .take(count as usize)
        .map(|entry| {
            let mut id = [0u8; 16];
            id.copy_from_slice(&entry[4..20]);
            StableId::from_bytes(id)
        })
        .collect()
}

fn ids(object: &SemanticObject, key: PropertyKey) -> BTreeSet<StableId> {
    match object.property(&object.path(&[key])) {
        Some(SemanticValue::Ids(ids)) => ids.iter().copied().collect(),
        _ => BTreeSet::new(),
    }
}

fn id(object: &SemanticObject, key: PropertyKey) -> Option<StableId> {
    match object.property(&object.path(&[key])) {
        Some(SemanticValue::Id(id)) => Some(*id),
        _ => None,
    }
}

/// override 경로 segment의 마지막 부분(Property·Slot id)과 nested 여부(경로에 `/`가 있음).
///
/// semantic-merge의 interface member 삭제 대 사용 분류(XIV.10.7)도 같은 해석을 씁니다.
pub fn override_member(path: &PropertyPath) -> Option<(bool, StableId)> {
    let Some(PathSegment::Key(text)) = path.tail() else {
        return None;
    };
    let nested = text.contains('/');
    let last = text.rsplit('/').next()?;
    last.parse::<StableId>().ok().map(|id| (nested, id))
}

/// snapshot을 검증합니다(위반 집합, 정렬됨).
pub fn validate_snapshot(snapshot: &SemanticSnapshot) -> BTreeSet<SnapshotViolation> {
    let mut out = BTreeSet::new();
    let mut siblings: BTreeMap<(StableId, u8, &OrderKey), Vec<StableId>> = BTreeMap::new();
    let mut roots: BTreeSet<StableId> = BTreeSet::new();
    let mut all_properties: BTreeSet<StableId> = BTreeSet::new();
    for object in snapshot.objects() {
        if object.kind() == ObjectKind::View {
            roots.extend(id(object, keys::VIEW_ROOT_FRAME));
        }
        if object.kind() == ObjectKind::Component {
            roots.extend(id(object, keys::COMPONENT_ROOT));
            all_properties.extend(ids(object, keys::COMPONENT_PROPERTIES));
        }
    }

    for object in snapshot.objects() {
        // parent 존재.
        if let Some(parent) = object.parent() {
            let owner_may_be_record = matches!(
                object.kind(),
                ObjectKind::ExpressionNode | ObjectKind::Variant
            );
            if !owner_may_be_record && !snapshot.contains(parent) {
                out.insert(SnapshotViolation::MissingParent {
                    object: object.id(),
                    parent,
                });
            }
            if let Some(key) = object.order_key() {
                siblings
                    .entry((parent, sibling_class(object), key))
                    .or_default()
                    .push(object.id());
            }
        }
        // 참조 대상 존재.
        for (path, value) in object.properties() {
            for target in referenced_objects(path, value) {
                if !snapshot.contains(target) {
                    out.insert(SnapshotViolation::DanglingReference {
                        path: path.clone(),
                        target,
                    });
                }
            }
        }
        // 소속 목록.
        let membership = match (object.kind(), object.origin()) {
            (ObjectKind::Page, _) => object.parent().map(|p| (p, keys::DOCUMENT_PAGES)),
            (ObjectKind::View, _) => object.parent().map(|p| (p, keys::PAGE_VIEWS)),
            (ObjectKind::ComponentSlot, origin) => {
                origin.component().map(|id| (id, keys::COMPONENT_SLOTS))
            }
            _ => None,
        };
        if let Some((owner, list)) = membership {
            if let Some(container) = snapshot.get(owner) {
                if !ids(container, list).contains(&object.id()) {
                    out.insert(SnapshotViolation::UnlistedMember {
                        object: object.id(),
                        owner,
                        list,
                    });
                }
            }
        }
        // 부모 없는 node.
        if matches!(object.kind(), ObjectKind::Node(_))
            && object.parent().is_none()
            && !roots.contains(&object.id())
        {
            out.insert(SnapshotViolation::OrphanRoot { node: object.id() });
        }
        // node 속성 하나에 Binding 하나. 해석할 수 없는 값은 문서 역투영이 거부하므로 여기서는 건너뜁니다.
        if matches!(object.kind(), ObjectKind::Node(_)) {
            let mut targets: BTreeMap<PropertyPath, Vec<StableId>> = BTreeMap::new();
            for (path, value) in object.properties() {
                if path.keys() != [crate::bindings::NODE_BINDING] {
                    continue;
                }
                if let SemanticValue::Bytes(bytes) = value {
                    if let Ok(binding) = BindingRecord::decode(bytes) {
                        targets.entry(binding.target).or_default().push(binding.id);
                    }
                }
            }
            for (target, mut bindings) in targets {
                if bindings.len() > 1 {
                    bindings.sort();
                    out.insert(SnapshotViolation::DuplicateBindingTarget { target, bindings });
                }
            }
        }
        // instance override member.
        if object.kind() == ObjectKind::Node(NodeKind::ComponentInstance) {
            let component = id(object, keys::instance::COMPONENT_REF).and_then(|c| snapshot.get(c));
            for path in object.properties().keys() {
                let first = path.keys().first().copied();
                let Some((nested, member)) = override_member(path) else {
                    continue;
                };
                let known = if first == Some(keys::instance::PROPERTY_OVERRIDES) {
                    match (nested, component) {
                        (false, Some(component)) => {
                            Some(ids(component, keys::COMPONENT_PROPERTIES).contains(&member))
                        }
                        // nested 경로의 Property는 안쪽 컴포넌트 것이라 전체 interface에서 찾습니다.
                        (true, _) => Some(all_properties.contains(&member)),
                        (false, None) => None,
                    }
                } else if first == Some(keys::instance::SLOT_OVERRIDES) {
                    component.map(|c| ids(c, keys::COMPONENT_SLOTS).contains(&member))
                } else {
                    None
                };
                if known == Some(false) {
                    out.insert(SnapshotViolation::UnknownInterfaceMember {
                        path: path.clone(),
                        member,
                    });
                }
            }
        }
    }

    for ((parent, _, key), mut objects) in siblings {
        if objects.len() > 1 {
            objects.sort();
            out.insert(SnapshotViolation::DuplicateOrderKey {
                parent,
                key: key.clone(),
                objects,
            });
        }
    }

    // parent cycle(반복, 방문 집합).
    let mut settled: BTreeSet<StableId> = BTreeSet::new();
    for start in snapshot.objects().map(SemanticObject::id) {
        if settled.contains(&start) {
            continue;
        }
        let mut chain: Vec<StableId> = Vec::new();
        let mut on_chain: BTreeSet<StableId> = BTreeSet::new();
        let mut current = Some(start);
        while let Some(id) = current {
            if settled.contains(&id) {
                break;
            }
            if !on_chain.insert(id) {
                let first = chain.iter().position(|c| *c == id).unwrap_or(0);
                if let Some(min) = chain[first..].iter().min() {
                    out.insert(SnapshotViolation::ParentCycle { object: *min });
                }
                break;
            }
            chain.push(id);
            current = snapshot.get(id).and_then(SemanticObject::parent);
        }
        settled.extend(chain);
    }
    out
}

/// `candidate`의 위반 중 기준 snapshot들(`baselines`) 어디에도 없던 위반 — 변경 적용이 새로 만든 위반.
pub fn introduced_violations(
    candidate: &SemanticSnapshot,
    baselines: &[&SemanticSnapshot],
) -> BTreeSet<SnapshotViolation> {
    let mut violations = validate_snapshot(candidate);
    for baseline in baselines {
        if violations.is_empty() {
            break;
        }
        for existing in validate_snapshot(baseline) {
            violations.remove(&existing);
        }
    }
    violations
}
