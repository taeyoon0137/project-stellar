//! 인스턴스 가상 subtree 구조 편집 validator (IX.2.5).
//!
//! 인스턴스 안에서는 **자유 구조 편집을 금지**합니다(기술 아키텍처 15.1). 허용되는 구조
//! 변경은 정의가 공개한 Slot에 대한 것뿐입니다:
//!
//! - 정의에서 온 가상 node(`ExpandedNodeId::Virtual`)는 삭제·이동할 수 없습니다. nested
//!   인스턴스 내부(그 slot 포함)는 바깥 인스턴스에서 직접 편집할 수 없습니다.
//! - 새 node 삽입·이동 목적지는 이 인스턴스(또는 slot에 놓인 실제 인스턴스)의 **공개 slot
//!   host**이거나, 이미 인스턴스가 소유한 실제 node(자유 구조) 아래여야 합니다.
//! - slot 목적지에는 허용 종류가, 출발지·목적지 모두에는 **적용 후 투영**의 개수 범위
//!   (최소·최대)가 적용됩니다. default content를 보이던 slot에 처음 넣으면 1개짜리 override가
//!   되므로 최소 개수가 2 이상이면 거부됩니다.
//! - 적용 후 투영은 가림 규칙(nested slot host, IX.3.1)도 지켜야 합니다: override된 바깥
//!   slot에 가려진 slot에 넣거나, 안쪽 slot에 content가 있는데 바깥 slot에 넣는 편집은
//!   거부합니다.
//!
//! 자유 편집이 필요하면 명시적 detach(IX.2.6)를 사용합니다. 이 validator는 적용 전 검사만
//! 하며 상태를 바꾸지 않습니다.

use std::fmt;

use stellar_core_types::ids::StableId;

use super::definition::{ComponentEntry, ComponentSlotId};
use super::expansion::{ExpandedNodeId, ExpansionError, InstanceExpansion};
use super::instance::{ComponentInstancePayload, InstancePayloadError, SlotOverride};
use super::slot::{ComponentSlot, SlotError};
use super::slot_override::{check_hidden_slot_content, SlotOverrideError};
use crate::node_kind::NodeKind;

/// 가상 subtree에 대한 구조 편집 요청.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VirtualMutation {
    /// node(와 subtree)를 삭제합니다.
    Delete {
        /// 대상.
        target: ExpandedNodeId,
    },
    /// node를 새 부모 아래로 옮깁니다(같은 부모면 재정렬).
    Move {
        /// 대상.
        target: ExpandedNodeId,
        /// 새 부모.
        new_parent: ExpandedNodeId,
    },
    /// 새 node를 삽입합니다.
    Insert {
        /// 부모.
        parent: ExpandedNodeId,
        /// 새 node 종류.
        kind: NodeKind,
    },
}

/// 구조 편집 거부 사유.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VirtualMutationError {
    /// 정의에서 온 node는 구조가 고정되어 삭제·이동할 수 없습니다.
    DefinitionNodeImmutable {
        /// 대상.
        target: ExpandedNodeId,
    },
    /// nested 인스턴스 내부는 바깥 인스턴스에서 직접 편집할 수 없습니다.
    NestedInstanceInternal {
        /// 대상 또는 목적지.
        node: ExpandedNodeId,
    },
    /// 목적지가 공개 Slot도, 인스턴스 소유 node도 아닙니다.
    NotASlot {
        /// 목적지.
        parent: ExpandedNodeId,
    },
    /// 자기 자신이나 자손 아래로 옮기려 합니다.
    CycleMove,
    /// slot 종류·개수 규칙 위반.
    Slot(SlotError),
    /// 적용 후 투영이 slot override 규칙(가려진 slot content 등)을 어깁니다.
    Projection(SlotOverrideError),
    /// 대상·목적지를 해석할 수 없습니다.
    Expansion(ExpansionError),
}

impl fmt::Display for VirtualMutationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VirtualMutationError::DefinitionNodeImmutable { target } => write!(
                f,
                "정의에서 온 node {target:?}는 삭제·이동할 수 없습니다. 필요하면 detach하세요"
            ),
            VirtualMutationError::NestedInstanceInternal { node } => write!(
                f,
                "nested 인스턴스 내부 {node:?}는 직접 편집할 수 없습니다. 공개 Property·Slot을 사용하세요"
            ),
            VirtualMutationError::NotASlot { parent } => {
                write!(f, "{parent:?}는 공개 Slot이 아니라 자식을 둘 수 없습니다")
            }
            VirtualMutationError::CycleMove => {
                f.write_str("자기 자신이나 자손 아래로 옮길 수 없습니다")
            }
            VirtualMutationError::Slot(err) => write!(f, "{err}"),
            VirtualMutationError::Projection(err) => write!(f, "적용 후 투영 규칙 위반: {err}"),
            VirtualMutationError::Expansion(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for VirtualMutationError {}

impl From<ExpansionError> for VirtualMutationError {
    fn from(err: ExpansionError) -> VirtualMutationError {
        VirtualMutationError::Expansion(err)
    }
}

/// 구조 편집 위치.
enum Position<'e> {
    /// 실제 인스턴스의 공개 slot host. `payload`는 그 인스턴스의 현재 payload입니다.
    Slot {
        instance: StableId,
        entry: &'e ComponentEntry,
        slot: &'e ComponentSlot,
        payload: ComponentInstancePayload,
    },
    /// 인스턴스 소유 실제 node 아래(자유 구조).
    Free,
}

impl Position<'_> {
    fn slot_key(&self) -> Option<(StableId, ComponentSlotId)> {
        match self {
            Position::Slot { instance, slot, .. } => Some((*instance, slot.id)),
            Position::Free => None,
        }
    }
}

/// slot 위치의 현재 override content(override가 없으면 빈 목록 — default content 표시 중).
fn current_content(slot: &ComponentSlot, payload: &ComponentInstancePayload) -> Vec<StableId> {
    payload
        .slot_override(slot.id)
        .map(|content| content.content().to_vec())
        .unwrap_or_default()
}

/// `payload`의 `slot` content를 `content`로 바꾼 **적용 후** payload가 개수 범위와 가림 규칙을
/// 지키는지 검사합니다. 새 node는 아직 id가 없어 NIL 자리표시자로 셉니다.
fn check_result(
    instance: StableId,
    entry: &ComponentEntry,
    slot: &ComponentSlot,
    payload: &mut ComponentInstancePayload,
    content: Vec<StableId>,
) -> Result<(), VirtualMutationError> {
    if !slot.cardinality.allows(content.len()) {
        return Err(VirtualMutationError::Slot(
            SlotError::CardinalityViolation {
                slot: slot.id,
                count: content.len(),
            },
        ));
    }
    let over = SlotOverride::new(content).map_err(|error| match error {
        InstancePayloadError::DuplicateSlotContent { node } => {
            VirtualMutationError::Slot(SlotError::DuplicateContent {
                slot: slot.id,
                node,
            })
        }
        other => VirtualMutationError::Expansion(ExpansionError::Payload {
            node: instance,
            error: other,
        }),
    })?;
    payload.set_slot_override(slot.id, over);
    check_hidden_slot_content(entry, payload, instance).map_err(VirtualMutationError::Projection)
}

/// `parent` 아래에 자식을 둘 수 있는 위치인지 분류합니다.
fn insertion_position<'e>(
    expansion: &InstanceExpansion<'e>,
    parent: &ExpandedNodeId,
) -> Result<Position<'e>, VirtualMutationError> {
    match parent {
        ExpandedNodeId::Virtual { instances, source } => {
            if instances.len() > 1 {
                return Err(VirtualMutationError::NestedInstanceInternal {
                    node: parent.clone(),
                });
            }
            let entry = expansion.resolve_chain(instances)?;
            entry
                .tree()
                .node(*source)
                .ok_or(ExpansionError::NotInExpansion { id: parent.clone() })?;
            let slot = entry
                .slot_for_host(*source)
                .ok_or(VirtualMutationError::NotASlot {
                    parent: parent.clone(),
                })?;
            let payload = expansion.chain_payload(instances)?.into_owned();
            Ok(Position::Slot {
                instance: instances[0],
                entry,
                slot,
                payload,
            })
        }
        ExpandedNodeId::Owned(_) => {
            let node = expansion.node(parent)?;
            if node.kind() == NodeKind::ComponentInstance {
                // 실제 인스턴스 아래에는 slot을 거쳐서만 둘 수 있습니다.
                return Err(VirtualMutationError::NotASlot {
                    parent: parent.clone(),
                });
            }
            Ok(Position::Free)
        }
    }
}

/// `target`을 현재 위치에서 떼어낼 수 있는지 분류합니다.
fn removal_position<'e>(
    expansion: &InstanceExpansion<'e>,
    target: &ExpandedNodeId,
) -> Result<Position<'e>, VirtualMutationError> {
    match target {
        ExpandedNodeId::Virtual { instances, .. } => {
            expansion.node(target)?;
            if instances.len() > 1 {
                Err(VirtualMutationError::NestedInstanceInternal {
                    node: target.clone(),
                })
            } else {
                Err(VirtualMutationError::DefinitionNodeImmutable {
                    target: target.clone(),
                })
            }
        }
        ExpandedNodeId::Owned(_) => {
            let parent = expansion
                .parent(target)?
                .ok_or(ExpansionError::NotInExpansion { id: target.clone() })?;
            insertion_position(expansion, &parent)
        }
    }
}

/// `node`가 `ancestor`(자신 포함)의 expansion 자손인지.
fn is_within(
    expansion: &InstanceExpansion<'_>,
    node: &ExpandedNodeId,
    ancestor: &ExpandedNodeId,
) -> Result<bool, VirtualMutationError> {
    let mut current = Some(node.clone());
    while let Some(id) = current {
        if &id == ancestor {
            return Ok(true);
        }
        current = expansion.parent(&id)?;
    }
    Ok(false)
}

fn check_slot_kind(slot: &ComponentSlot, node: StableId, kind: NodeKind) -> Result<(), SlotError> {
    if slot.allows_kind(kind) {
        Ok(())
    } else {
        Err(SlotError::DisallowedKind {
            slot: slot.id,
            node,
            kind,
        })
    }
}

/// slot에서 `node`를 뺀 적용 후 개수가 범위 안인지(빼기만으로는 가림이 생기지 않음).
fn check_leave(
    slot: &ComponentSlot,
    payload: &ComponentInstancePayload,
    node: StableId,
) -> Result<(), VirtualMutationError> {
    let remaining = current_content(slot, payload)
        .into_iter()
        .filter(|c| *c != node)
        .count();
    if slot.cardinality.allows(remaining) {
        Ok(())
    } else {
        Err(VirtualMutationError::Slot(
            SlotError::CardinalityViolation {
                slot: slot.id,
                count: remaining,
            },
        ))
    }
}

fn target_stable_id(id: &ExpandedNodeId) -> StableId {
    match id {
        ExpandedNodeId::Virtual { source, .. } => *source,
        ExpandedNodeId::Owned(node) => *node,
    }
}

/// 가상 subtree 구조 편집을 적용 전에 검증합니다. 통과해야만 적용할 수 있습니다.
pub fn validate_virtual_mutation(
    expansion: &InstanceExpansion<'_>,
    mutation: &VirtualMutation,
) -> Result<(), VirtualMutationError> {
    match mutation {
        VirtualMutation::Delete { target } => {
            if let Position::Slot { slot, payload, .. } = removal_position(expansion, target)? {
                check_leave(slot, &payload, target_stable_id(target))?;
            }
            Ok(())
        }
        VirtualMutation::Move { target, new_parent } => {
            let from = removal_position(expansion, target)?;
            let to = insertion_position(expansion, new_parent)?;
            if is_within(expansion, new_parent, target)? {
                return Err(VirtualMutationError::CycleMove);
            }
            let moved = target_stable_id(target);
            let same_slot = from.slot_key().is_some() && from.slot_key() == to.slot_key();
            if let Position::Slot {
                instance,
                entry,
                slot,
                payload,
            } = &to
            {
                let kind = expansion.node(target)?.kind();
                check_slot_kind(slot, moved, kind).map_err(VirtualMutationError::Slot)?;
                if same_slot {
                    // 같은 slot 안 재정렬: 개수·가림이 바뀌지 않습니다.
                    return Ok(());
                }
                let mut result = payload.clone();
                // 같은 인스턴스의 다른 slot에서 오면 출발 slot에서 뺀 상태까지 함께 봅니다.
                if let Position::Slot {
                    instance: from_instance,
                    slot: from_slot,
                    ..
                } = &from
                {
                    if from_instance == instance {
                        let remaining: Vec<StableId> = current_content(from_slot, &result)
                            .into_iter()
                            .filter(|c| *c != moved)
                            .collect();
                        let over = SlotOverride::new(remaining).map_err(|error| {
                            ExpansionError::Payload {
                                node: *instance,
                                error,
                            }
                        })?;
                        result.set_slot_override(from_slot.id, over);
                    }
                }
                let mut content = current_content(slot, &result);
                content.push(moved);
                check_result(*instance, entry, slot, &mut result, content)?;
            }
            if let Position::Slot { slot, payload, .. } = &from {
                if !same_slot {
                    check_leave(slot, payload, moved)?;
                }
            }
            Ok(())
        }
        VirtualMutation::Insert { parent, kind } => {
            if let Position::Slot {
                instance,
                entry,
                slot,
                mut payload,
            } = insertion_position(expansion, parent)?
            {
                check_slot_kind(slot, StableId::NIL, *kind).map_err(VirtualMutationError::Slot)?;
                // 적용 후 투영: default를 보이던 slot이면 1개짜리 override가 됩니다.
                let mut content = current_content(slot, &payload);
                content.push(StableId::NIL);
                check_result(instance, entry, slot, &mut payload, content)?;
            }
            Ok(())
        }
    }
}
