//! Slot content 삽입·삭제·재정렬 command (IX.3.3).
//!
//! scene 인스턴스의 slot content를 바꾸는 closed enum command입니다. 각 command는 적용 전에
//! 전부 검증하고(실패 시 scene 불변), 적용하면 정확히 되돌리는 **inverse command**를
//! 돌려줍니다.
//!
//! - [`SlotContentCommand::Insert`]: content subtree를 인스턴스 소유 node로 만들고(부모 =
//!   인스턴스) slot의 지정 위치에 투영합니다. root 종류는 slot 허용 종류여야 합니다.
//! - [`SlotContentCommand::Remove`]: content subtree를 scene에서 지우고 투영에서 뺍니다.
//!   `restore_default`면 마지막 content를 뺄 때 override entry를 지워 default content로
//!   돌아갑니다(개수 검사 대신 default가 유효함).
//! - [`SlotContentCommand::Reorder`]: 투영 순서를 바꿉니다.
//!
//! 개수(cardinality)와 가림 규칙(nested slot host, IX.3.1)은 **적용 후 투영**에 대해
//! 검사합니다. default content를 보이던 slot에 처음 삽입하면 override가 1개짜리로 바뀌므로,
//! 최소 개수가 2 이상인 slot에는 단일 삽입이 거부됩니다. override된 바깥 slot에 가려진 slot에
//! 넣거나, 안쪽 slot에 content가 있는데 바깥 slot에 넣는 것도 적용 전에 거부합니다.
//!
//! Phase VII command 계층이 생기면 이 enum을 그 closed enum의 한 갈래로 등록합니다.

use std::collections::{BTreeSet, HashMap};
use std::fmt;

use stellar_core_types::ids::{RuntimeEntityId, StableId};

use super::definition::{ComponentEntry, ComponentLibrary, ComponentSlotId};
use super::detach::SceneNodeRecord;
use super::expansion::{ExpansionError, SceneIndex, ScenePayloads};
use super::instance::{ComponentInstancePayload, InstancePayloadError, SlotOverride};
use super::slot::{ComponentSlot, SlotError};
use super::slot_override::{
    check_hidden_slot_content, validate_record_slot_overrides, SlotOverrideError,
};
use crate::node_columns::{NodeColumns, NodeFields};
use crate::node_kind::NodeKind;
use crate::validate::can_have_children;

/// 삽입·복원할 scene node 하나(필드 + payload).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotNodeRecord {
    /// 공통 필드(부모는 StableId).
    pub record: SceneNodeRecord,
    /// 종류별 payload bytes(없으면 `None`).
    pub payload: Option<Vec<u8>>,
}

/// slot content command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotContentCommand {
    /// content subtree를 만들어 slot `index` 위치에 투영합니다.
    ///
    /// `nodes[0]`이 content root(부모 = 인스턴스)이고, 나머지는 부모가 앞선 record인 자손입니다.
    /// 자손의 부모는 자식을 가질 수 있는 종류(Frame·Fragment, 또는 slot content를 소유하는
    /// ComponentInstance)여야 하고, 같은 부모의 형제끼리 OrderKey가 달라야 합니다. subtree 안
    /// ComponentInstance의 slot override는 그 subtree 안 자식만 투영 규칙(IX.3.2)대로 가리켜야
    /// 합니다 — `Remove`의 inverse가 nested 인스턴스와 그 slot content를 그대로 되살립니다.
    /// library에 없는 컴포넌트를 참조하는 nested 인스턴스(미해결 참조, III.2.4)는 library
    /// 디코딩과 같이 투영 검사를 건너뜁니다.
    Insert {
        /// scene 인스턴스.
        instance: StableId,
        /// slot.
        slot: ComponentSlotId,
        /// 투영 위치(0..=현재 개수).
        index: usize,
        /// content subtree(전위 순서).
        nodes: Vec<SlotNodeRecord>,
    },
    /// content subtree를 지우고 투영에서 뺍니다.
    Remove {
        /// scene 인스턴스.
        instance: StableId,
        /// slot.
        slot: ComponentSlotId,
        /// content root.
        node: StableId,
        /// 마지막 content를 빼면 override entry를 지워 default content로 복귀.
        restore_default: bool,
    },
    /// 투영 순서를 바꿉니다.
    Reorder {
        /// scene 인스턴스.
        instance: StableId,
        /// slot.
        slot: ComponentSlotId,
        /// 옮길 content.
        node: StableId,
        /// 새 위치(0..개수).
        new_index: usize,
    },
}

/// slot content command 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotCommandError {
    /// 인스턴스를 해석할 수 없습니다.
    Expansion(ExpansionError),
    /// 인스턴스 컴포넌트에 없는 slot입니다.
    UnknownSlot {
        /// slot.
        slot: ComponentSlotId,
    },
    /// slot 종류·개수 규칙 위반.
    Rule(SlotError),
    /// 삽입할 node가 없습니다.
    EmptyInsert,
    /// record의 부모가 잘못됐습니다(content root는 인스턴스, 자손은 앞선 record).
    InvalidParent {
        /// node.
        node: StableId,
    },
    /// 이미 있는 StableId입니다.
    DuplicateId {
        /// id.
        id: StableId,
    },
    /// 삽입 record의 부모가 자식을 가질 수 없는 종류입니다(leaf: Shape·Path·Text·Image).
    ParentNotContainer {
        /// 자식 record.
        node: StableId,
        /// 부모 record.
        parent: StableId,
        /// 부모 종류.
        parent_kind: NodeKind,
    },
    /// 형제 사이 OrderKey가 중복됩니다(인스턴스 자식, 또는 삽입 subtree 안 같은 부모의 자식).
    DuplicateOrderKey {
        /// node.
        node: StableId,
    },
    /// node가 그 slot에 투영돼 있지 않습니다.
    NotInSlot {
        /// node.
        node: StableId,
    },
    /// 위치가 범위를 벗어납니다.
    IndexOutOfRange {
        /// 요청 위치.
        index: usize,
        /// 현재 개수.
        len: usize,
    },
    /// payload가 잘못됐습니다.
    Payload(InstancePayloadError),
    /// 적용 후 투영이 slot override 규칙(가려진 slot content 등)을 어깁니다.
    Projection(SlotOverrideError),
}

impl fmt::Display for SlotCommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SlotCommandError::Expansion(err) => write!(f, "{err}"),
            SlotCommandError::UnknownSlot { slot } => {
                write!(
                    f,
                    "slot {}이 인스턴스 컴포넌트에 없습니다",
                    slot.stable_id()
                )
            }
            SlotCommandError::Rule(err) => write!(f, "{err}"),
            SlotCommandError::EmptyInsert => f.write_str("삽입할 node가 없습니다"),
            SlotCommandError::InvalidParent { node } => {
                write!(f, "삽입 record {node}의 부모가 잘못됐습니다")
            }
            SlotCommandError::DuplicateId { id } => write!(f, "이미 있는 StableId: {id}"),
            SlotCommandError::ParentNotContainer {
                node,
                parent,
                parent_kind,
            } => write!(
                f,
                "삽입 record {node}의 부모 {parent}({})는 자식을 가질 수 없습니다",
                parent_kind.name()
            ),
            SlotCommandError::DuplicateOrderKey { node } => {
                write!(f, "형제 OrderKey가 중복됩니다({node})")
            }
            SlotCommandError::NotInSlot { node } => {
                write!(f, "node {node}는 이 slot에 투영돼 있지 않습니다")
            }
            SlotCommandError::IndexOutOfRange { index, len } => {
                write!(f, "위치 {index}가 범위(개수 {len})를 벗어납니다")
            }
            SlotCommandError::Payload(err) => write!(f, "{err}"),
            SlotCommandError::Projection(err) => write!(f, "적용 후 투영 규칙 위반: {err}"),
        }
    }
}

impl std::error::Error for SlotCommandError {}

impl From<ExpansionError> for SlotCommandError {
    fn from(err: ExpansionError) -> SlotCommandError {
        SlotCommandError::Expansion(err)
    }
}

/// command 대상 해석 결과.
struct Target<'l> {
    payload: ComponentInstancePayload,
    entry: &'l ComponentEntry,
    slot: &'l ComponentSlot,
    content: Option<Vec<StableId>>,
}

impl Target<'_> {
    /// slot content를 `content`로 바꾼(`None`이면 override 제거) **적용 후** 투영이 개수·가림
    /// 규칙을 지키는지 검사합니다. override를 지우면 default content가 보이며 그 유효성은 정의
    /// 등록 때 이미 검증됐습니다.
    fn check_result(
        &self,
        instance: StableId,
        content: Option<&[StableId]>,
    ) -> Result<(), SlotCommandError> {
        let mut result = self.payload.clone();
        match content {
            Some(list) => {
                if !self.slot.cardinality.allows(list.len()) {
                    return Err(SlotCommandError::Rule(SlotError::CardinalityViolation {
                        slot: self.slot.id,
                        count: list.len(),
                    }));
                }
                let over = SlotOverride::new(list.to_vec()).map_err(SlotCommandError::Payload)?;
                result.set_slot_override(self.slot.id, over);
            }
            None => {
                result.remove_slot_override(self.slot.id);
            }
        }
        check_hidden_slot_content(self.entry, &result, instance)
            .map_err(SlotCommandError::Projection)
    }
}

fn resolve<'l>(
    library: &'l ComponentLibrary,
    index: &SceneIndex<'_>,
    instance: StableId,
    slot: ComponentSlotId,
) -> Result<Target<'l>, SlotCommandError> {
    let payload = index.instance_payload(instance)?;
    let entry = library.get(payload.component()).ok_or_else(|| {
        ExpansionError::UnresolvedComponent(payload.component().unresolved_at(
            stellar_core_types::property::PropertyPath::with_keys(
                instance,
                vec![super::instance::keys::COMPONENT_REF],
            ),
        ))
    })?;
    let slot_record = entry
        .slot(slot)
        .ok_or(SlotCommandError::UnknownSlot { slot })?;
    let content = payload.slot_override(slot).map(|o| o.content().to_vec());
    Ok(Target {
        payload,
        entry,
        slot: slot_record,
        content,
    })
}

fn handles(columns: &NodeColumns) -> HashMap<StableId, RuntimeEntityId> {
    columns
        .iter_live()
        .filter_map(|handle| columns.get(handle).map(|f| (f.stable_id, handle)))
        .collect()
}

/// node subtree를 전위 순서 record로 캡처합니다.
fn capture_subtree(index: &SceneIndex<'_>, root: StableId) -> Vec<SlotNodeRecord> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if let Some(fields) = index.fields(id) {
            out.push(SlotNodeRecord {
                record: SceneNodeRecord {
                    stable_id: id,
                    kind: fields.kind,
                    parent: index.parent(id),
                    order_key: fields.order_key,
                    visible: fields.visible,
                    locked: fields.locked,
                    display_name: fields.display_name,
                },
                payload: index.payload(id).map(<[u8]>::to_vec),
            });
        }
        stack.extend(index.children(id).iter().rev().copied());
    }
    out
}

fn store_override(
    payloads: &mut ScenePayloads,
    instance: StableId,
    mut payload: ComponentInstancePayload,
    slot: ComponentSlotId,
    content: Option<Vec<StableId>>,
) -> Result<(), SlotCommandError> {
    match content {
        Some(list) => {
            let over = SlotOverride::new(list).map_err(SlotCommandError::Payload)?;
            payload.set_slot_override(slot, over);
        }
        None => {
            payload.remove_slot_override(slot);
        }
    }
    payloads.insert(instance, payload.encode());
    Ok(())
}

impl SlotContentCommand {
    /// 적용 가능 여부를 검증합니다. 상태를 바꾸지 않습니다.
    pub fn validate(
        &self,
        library: &ComponentLibrary,
        columns: &NodeColumns,
        payloads: &ScenePayloads,
    ) -> Result<(), SlotCommandError> {
        let index = SceneIndex::build(columns, payloads);
        match self {
            SlotContentCommand::Insert {
                instance,
                slot,
                index: at,
                nodes,
            } => {
                let target = resolve(library, &index, *instance, *slot)?;
                let root = nodes.first().ok_or(SlotCommandError::EmptyInsert)?;
                let len = target.content.as_ref().map_or(0, Vec::len);
                if *at > len {
                    return Err(SlotCommandError::IndexOutOfRange { index: *at, len });
                }
                // 앞선 record의 종류(부모 판정)와 부모별 형제 OrderKey(중복 판정).
                let mut kinds: HashMap<StableId, NodeKind> = HashMap::new();
                let mut sibling_keys: HashMap<StableId, BTreeSet<&[u8]>> = HashMap::new();
                for (i, node) in nodes.iter().enumerate() {
                    let id = node.record.stable_id;
                    if index.fields(id).is_some() || kinds.contains_key(&id) {
                        return Err(SlotCommandError::DuplicateId { id });
                    }
                    if i == 0 {
                        if node.record.parent != Some(*instance) {
                            return Err(SlotCommandError::InvalidParent { node: id });
                        }
                    } else {
                        let parent = node
                            .record
                            .parent
                            .filter(|p| *p != id)
                            .ok_or(SlotCommandError::InvalidParent { node: id })?;
                        let parent_kind = *kinds
                            .get(&parent)
                            .ok_or(SlotCommandError::InvalidParent { node: id })?;
                        if !can_have_children(parent_kind)
                            && parent_kind != NodeKind::ComponentInstance
                        {
                            return Err(SlotCommandError::ParentNotContainer {
                                node: id,
                                parent,
                                parent_kind,
                            });
                        }
                        if !sibling_keys
                            .entry(parent)
                            .or_default()
                            .insert(node.record.order_key.as_bytes())
                        {
                            return Err(SlotCommandError::DuplicateOrderKey { node: id });
                        }
                    }
                    if node.record.kind == NodeKind::ComponentInstance {
                        ComponentInstancePayload::decode(node.payload.as_deref().unwrap_or(&[]))
                            .map_err(SlotCommandError::Payload)?;
                    }
                    kinds.insert(id, node.record.kind);
                }
                // subtree 안 인스턴스: slot override가 subtree 안 자기 자식만 투영해야 합니다.
                let records: HashMap<StableId, (NodeKind, Option<StableId>)> = nodes
                    .iter()
                    .map(|n| (n.record.stable_id, (n.record.kind, n.record.parent)))
                    .collect();
                for node in nodes
                    .iter()
                    .filter(|n| n.record.kind == NodeKind::ComponentInstance)
                {
                    let id = node.record.stable_id;
                    let payload =
                        ComponentInstancePayload::decode(node.payload.as_deref().unwrap_or(&[]))
                            .map_err(SlotCommandError::Payload)?;
                    let children: Vec<StableId> = nodes
                        .iter()
                        .filter(|n| n.record.parent == Some(id))
                        .map(|n| n.record.stable_id)
                        .collect();
                    if children.is_empty() && payload.slot_overrides().next().is_none() {
                        // 투영할 것이 없습니다(참조 컴포넌트가 미해결이어도 허용, III.2.4).
                        continue;
                    }
                    if library.get(payload.component()).is_none() {
                        // library에 없는 컴포넌트(외부·미해결 참조, III.2.4)는 오류가 아니라 진단
                        // 대상입니다. library 디코딩([`ComponentLibrary::decode`])과 같은 규칙으로
                        // 투영 검사를 건너뜁니다 — 그래야 그런 인스턴스를 담은 subtree를 지운
                        // `Remove`의 inverse가 그대로 다시 적용됩니다.
                        continue;
                    }
                    validate_record_slot_overrides(
                        library,
                        &payload,
                        id,
                        |n| records.get(&n).copied(),
                        &children,
                    )
                    .map_err(SlotCommandError::Projection)?;
                }
                let root_id = root.record.stable_id;
                if index
                    .children(*instance)
                    .iter()
                    .filter_map(|c| index.fields(*c))
                    .any(|f| f.order_key == root.record.order_key)
                {
                    return Err(SlotCommandError::DuplicateOrderKey { node: root_id });
                }
                if !target.slot.allows_kind(root.record.kind) {
                    return Err(SlotCommandError::Rule(SlotError::DisallowedKind {
                        slot: *slot,
                        node: root_id,
                        kind: root.record.kind,
                    }));
                }
                // 적용 후 투영: default를 보이던 slot이면 1개짜리 override가 됩니다.
                let mut result = target.content.clone().unwrap_or_default();
                result.insert(*at, root_id);
                target.check_result(*instance, Some(&result))
            }
            SlotContentCommand::Remove {
                instance,
                slot,
                node,
                restore_default,
            } => {
                let target = resolve(library, &index, *instance, *slot)?;
                let content = target.content.clone().unwrap_or_default();
                if !content.contains(node) {
                    return Err(SlotCommandError::NotInSlot { node: *node });
                }
                let remaining: Vec<StableId> =
                    content.iter().copied().filter(|c| c != node).collect();
                let back_to_default = *restore_default && remaining.is_empty();
                target.check_result(*instance, (!back_to_default).then_some(&remaining[..]))
            }
            SlotContentCommand::Reorder {
                instance,
                slot,
                node,
                new_index,
            } => {
                let target = resolve(library, &index, *instance, *slot)?;
                let content = target.content.unwrap_or_default();
                if !content.contains(node) {
                    return Err(SlotCommandError::NotInSlot { node: *node });
                }
                if *new_index >= content.len() {
                    return Err(SlotCommandError::IndexOutOfRange {
                        index: *new_index,
                        len: content.len(),
                    });
                }
                Ok(())
            }
        }
    }

    /// 검증 후 적용하고 inverse command를 반환합니다. 검증 실패 시 scene은 바뀌지 않습니다.
    pub fn apply(
        &self,
        library: &ComponentLibrary,
        columns: &mut NodeColumns,
        payloads: &mut ScenePayloads,
    ) -> Result<SlotContentCommand, SlotCommandError> {
        self.validate(library, columns, payloads)?;
        match self {
            SlotContentCommand::Insert {
                instance,
                slot,
                index: at,
                nodes,
            } => {
                let (payload, content) = {
                    let index = SceneIndex::build(columns, payloads);
                    let target = resolve(library, &index, *instance, *slot)?;
                    (target.payload, target.content)
                };
                let existed = content.is_some();
                let mut list = content.unwrap_or_default();
                let mut map = handles(columns);
                for node in nodes {
                    let parent = node.record.parent.and_then(|p| map.get(&p).copied());
                    let handle = columns.insert(NodeFields {
                        stable_id: node.record.stable_id,
                        kind: node.record.kind,
                        parent,
                        order_key: node.record.order_key.clone(),
                        visible: node.record.visible,
                        locked: node.record.locked,
                        display_name: node.record.display_name.clone(),
                    });
                    map.insert(node.record.stable_id, handle);
                    if let Some(bytes) = &node.payload {
                        payloads.insert(node.record.stable_id, bytes.clone());
                    }
                }
                let root = nodes[0].record.stable_id;
                list.insert(*at, root);
                store_override(payloads, *instance, payload, *slot, Some(list))?;
                Ok(SlotContentCommand::Remove {
                    instance: *instance,
                    slot: *slot,
                    node: root,
                    restore_default: !existed,
                })
            }
            SlotContentCommand::Remove {
                instance,
                slot,
                node,
                restore_default,
            } => {
                let (payload, content, captured) = {
                    let index = SceneIndex::build(columns, payloads);
                    let target = resolve(library, &index, *instance, *slot)?;
                    (
                        target.payload,
                        target.content,
                        capture_subtree(&index, *node),
                    )
                };
                let mut list = content.unwrap_or_default();
                let old_index = list.iter().position(|n| n == node).unwrap_or(0);
                list.retain(|n| n != node);
                let map = handles(columns);
                for record in captured.iter().rev() {
                    if let Some(handle) = map.get(&record.record.stable_id) {
                        columns.remove(*handle);
                    }
                    payloads.remove(&record.record.stable_id);
                }
                let content = if *restore_default && list.is_empty() {
                    None
                } else {
                    Some(list)
                };
                store_override(payloads, *instance, payload, *slot, content)?;
                Ok(SlotContentCommand::Insert {
                    instance: *instance,
                    slot: *slot,
                    index: old_index,
                    nodes: captured,
                })
            }
            SlotContentCommand::Reorder {
                instance,
                slot,
                node,
                new_index,
            } => {
                let (payload, content) = {
                    let index = SceneIndex::build(columns, payloads);
                    let target = resolve(library, &index, *instance, *slot)?;
                    (target.payload, target.content)
                };
                let mut list = content.unwrap_or_default();
                let old_index = list.iter().position(|n| n == node).unwrap_or(0);
                let moved = list.remove(old_index);
                list.insert(*new_index, moved);
                store_override(payloads, *instance, payload, *slot, Some(list))?;
                Ok(SlotContentCommand::Reorder {
                    instance: *instance,
                    slot: *slot,
                    node: *node,
                    new_index: old_index,
                })
            }
        }
    }
}
