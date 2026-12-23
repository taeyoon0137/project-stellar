//! Slot override 투영 규칙 (IX.3.2).
//!
//! slot override는 **인스턴스가 소유한 node**를 slot host 아래에 **투영**합니다. 정의 tree
//! 안으로 parent를 바꾸지 않습니다:
//!
//! - scene 인스턴스의 slot content는 scene에서 부모가 인스턴스 node 그대로인 node입니다.
//!   expansion(IX.2.2)에서만 [`ExpandedNodeId::Owned`](super::expansion::ExpandedNodeId)로
//!   slot host 아래에 나타납니다. 정의 tree는 바뀌지 않습니다.
//! - 정의 tree 안 nested 인스턴스의 slot content는 그 정의 tree에서 부모가 nested 인스턴스
//!   node인 node입니다.
//! - override가 없으면 slot host의 default content(정의 tree 자식)가 보입니다.
//! - nested slot host(IX.3.1): 바깥 slot이 override되면 그 default content 안의 안쪽 slot은
//!   가려집니다. 가려진 slot의 override는 비어 있어야 합니다 — content가 있으면 보이지 않는
//!   소유 node가 생기고 detach(IX.2.6)가 그 node를 둘 곳이 없습니다.
//!
//! 저장되는 것은 payload의 node 참조 목록뿐이라 save/load 후에도 소유 관계(부모 = 인스턴스)와
//! 투영이 그대로 유지됩니다. 이 모듈의 validator는 그 불변식을 검사합니다.

use std::collections::BTreeSet;
use std::fmt;

use stellar_core_types::ids::StableId;
use stellar_core_types::reference::ComponentRef;

use super::definition::{
    ComponentDefinitionError, ComponentEntry, ComponentLibrary, ComponentSlotId,
};
use super::expansion::{ExpansionError, SceneIndex};
use super::instance::{ComponentInstancePayload, InstancePayloadError};
use super::slot::{ComponentSlot, SlotError};
use crate::node_kind::NodeKind;

/// slot override 투영 규칙 위반.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotOverrideError {
    /// 인스턴스 컴포넌트에 없는 slot을 override했습니다.
    UnknownSlot {
        /// 인스턴스.
        instance: StableId,
        /// slot.
        slot: ComponentSlotId,
    },
    /// content node가 인스턴스와 같은 tree(scene 또는 정의 tree)에 없습니다.
    ContentNotFound {
        /// 인스턴스.
        instance: StableId,
        /// node.
        node: StableId,
    },
    /// content node의 부모가 인스턴스가 아닙니다(인스턴스 소유가 아님).
    NotOwnedByInstance {
        /// 인스턴스.
        instance: StableId,
        /// node.
        node: StableId,
        /// 실제 부모.
        parent: Option<StableId>,
    },
    /// 같은 node가 두 slot(또는 한 slot에 두 번)에 투영됩니다.
    ProjectedTwice {
        /// 인스턴스.
        instance: StableId,
        /// node.
        node: StableId,
    },
    /// 인스턴스 소유 node가 어떤 slot에도 투영되지 않았습니다.
    UnprojectedOwnedNode {
        /// 인스턴스.
        instance: StableId,
        /// node.
        node: StableId,
    },
    /// slot의 종류·개수 규칙 위반.
    Rule {
        /// 인스턴스.
        instance: StableId,
        /// 원인.
        error: SlotError,
    },
    /// override된 바깥 slot에 가려진 안쪽 slot(nested slot host)이 content를 가집니다.
    HiddenSlotContent {
        /// 인스턴스.
        instance: StableId,
        /// 가려진 slot.
        slot: ComponentSlotId,
        /// 가린 바깥 slot(가장 가까운 override된 slot).
        hidden_by: ComponentSlotId,
    },
    /// 인스턴스·정의를 해석할 수 없습니다.
    Expansion(ExpansionError),
}

impl fmt::Display for SlotOverrideError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SlotOverrideError::UnknownSlot { instance, slot } => write!(
                f,
                "인스턴스 {instance}가 없는 slot {}을 override했습니다",
                slot.stable_id()
            ),
            SlotOverrideError::ContentNotFound { instance, node } => {
                write!(f, "인스턴스 {instance}의 slot content {node}가 없습니다")
            }
            SlotOverrideError::NotOwnedByInstance {
                instance,
                node,
                parent,
            } => match parent {
                Some(parent) => write!(
                    f,
                    "slot content {node}의 부모는 {parent}입니다(인스턴스 {instance} 소유가 아님)"
                ),
                None => write!(
                    f,
                    "slot content {node}는 root node입니다(인스턴스 {instance} 소유가 아님)"
                ),
            },
            SlotOverrideError::ProjectedTwice { instance, node } => {
                write!(f, "인스턴스 {instance}에서 node {node}가 두 번 투영됩니다")
            }
            SlotOverrideError::UnprojectedOwnedNode { instance, node } => write!(
                f,
                "인스턴스 {instance} 소유 node {node}가 어떤 slot에도 투영되지 않았습니다"
            ),
            SlotOverrideError::Rule { instance, error } => {
                write!(f, "인스턴스 {instance} slot 규칙 위반: {error}")
            }
            SlotOverrideError::HiddenSlotContent {
                instance,
                slot,
                hidden_by,
            } => write!(
                f,
                "인스턴스 {instance}의 slot {}은 override된 slot {}에 가려져 content를 가질 수 없습니다",
                slot.stable_id(),
                hidden_by.stable_id()
            ),
            SlotOverrideError::Expansion(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for SlotOverrideError {}

impl From<ExpansionError> for SlotOverrideError {
    fn from(err: ExpansionError) -> SlotOverrideError {
        SlotOverrideError::Expansion(err)
    }
}

/// `payload` 기준으로 `slot`을 가리는 바깥 slot(가장 가까운 override된 enclosing slot).
///
/// `None`이면 slot host가 투영 결과에 보입니다. override 자체(빈 목록 포함)가 default content를
/// 대체하므로, override가 있기만 하면 가립니다.
pub fn hiding_slot(
    entry: &ComponentEntry,
    payload: &ComponentInstancePayload,
    slot: &ComponentSlot,
) -> Option<ComponentSlotId> {
    entry
        .enclosing_slots(slot.host.id())
        .into_iter()
        .find(|outer| payload.slot_override(outer.id).is_some())
        .map(|outer| outer.id)
}

/// `payload`가 가려진 slot에 content를 두지 않는지 검사합니다(nested slot host 규칙).
///
/// 투영 validator와 slot command·구조 편집 validator가 **적용 후** payload에 같은 규칙을
/// 적용합니다. 정의에 없는 slot은 건너뜁니다(그 검사는 [`validate_scene_slot_overrides`]의
/// 몫입니다).
pub fn check_hidden_slot_content(
    entry: &ComponentEntry,
    payload: &ComponentInstancePayload,
    instance: StableId,
) -> Result<(), SlotOverrideError> {
    for (slot_id, content) in payload.slot_overrides() {
        if content.is_empty() {
            continue;
        }
        let Some(slot) = entry.slot(slot_id) else {
            continue;
        };
        if let Some(hidden_by) = hiding_slot(entry, payload, slot) {
            return Err(SlotOverrideError::HiddenSlotContent {
                instance,
                slot: slot_id,
                hidden_by,
            });
        }
    }
    Ok(())
}

/// 공통 투영 검사. `lookup`은 인스턴스와 같은 tree에서 node의 (종류, 부모)를 찾고,
/// `owned_children`은 그 tree에서 인스턴스의 자식 전체입니다.
fn check_projection(
    entry: &ComponentEntry,
    payload: &ComponentInstancePayload,
    instance: StableId,
    lookup: impl Fn(StableId) -> Option<(NodeKind, Option<StableId>)>,
    owned_children: &[StableId],
) -> Result<(), SlotOverrideError> {
    let mut projected = BTreeSet::new();
    for (slot_id, content) in payload.slot_overrides() {
        let slot = entry.slot(slot_id).ok_or(SlotOverrideError::UnknownSlot {
            instance,
            slot: slot_id,
        })?;
        let mut checked = Vec::with_capacity(content.len());
        for node in content.content() {
            let (kind, parent) = lookup(*node).ok_or(SlotOverrideError::ContentNotFound {
                instance,
                node: *node,
            })?;
            if parent != Some(instance) {
                return Err(SlotOverrideError::NotOwnedByInstance {
                    instance,
                    node: *node,
                    parent,
                });
            }
            if !projected.insert(*node) {
                return Err(SlotOverrideError::ProjectedTwice {
                    instance,
                    node: *node,
                });
            }
            checked.push((*node, kind));
        }
        slot.check_content(checked)
            .map_err(|error| SlotOverrideError::Rule { instance, error })?;
    }
    check_hidden_slot_content(entry, payload, instance)?;
    if let Some(node) = owned_children.iter().find(|c| !projected.contains(*c)) {
        return Err(SlotOverrideError::UnprojectedOwnedNode {
            instance,
            node: *node,
        });
    }
    Ok(())
}

/// scene 인스턴스의 slot override가 투영 규칙을 지키는지 검사합니다.
///
/// content는 scene에서 부모가 인스턴스인 node여야 하고(정의 tree node나 다른 부모의 node는
/// 거부), 각 slot의 종류·개수 규칙을 지켜야 하며, override된 바깥 slot에 가려진 slot은
/// content를 가질 수 없고([`SlotOverrideError::HiddenSlotContent`]), 인스턴스의 자식은 모두
/// 보이는 slot에 정확히 한 번 투영돼야 합니다.
pub fn validate_scene_slot_overrides(
    library: &ComponentLibrary,
    scene: &SceneIndex<'_>,
    instance: StableId,
) -> Result<(), SlotOverrideError> {
    let payload = scene.instance_payload(instance)?;
    let entry = library
        .get(payload.component())
        .ok_or(ExpansionError::UnresolvedComponent(
            payload.component().unresolved_at(
                stellar_core_types::property::PropertyPath::with_keys(
                    instance,
                    vec![super::instance::keys::COMPONENT_REF],
                ),
            ),
        ))?;
    check_projection(
        entry,
        &payload,
        instance,
        |node| {
            scene
                .fields(node)
                .map(|fields| (fields.kind, scene.parent(node)))
        },
        &scene.children(instance),
    )
}

/// 아직 scene에 없는 record 집합(slot command 삽입 subtree) 안 인스턴스의 slot override를
/// 검사합니다. `lookup`은 그 집합에서 node의 (종류, 부모)를, `owned_children`은 그 집합에서
/// 인스턴스의 자식 전체를 줍니다.
pub(crate) fn validate_record_slot_overrides(
    library: &ComponentLibrary,
    payload: &ComponentInstancePayload,
    instance: StableId,
    lookup: impl Fn(StableId) -> Option<(NodeKind, Option<StableId>)>,
    owned_children: &[StableId],
) -> Result<(), SlotOverrideError> {
    let entry = library
        .get(payload.component())
        .ok_or(ExpansionError::UnresolvedComponent(
            payload.component().unresolved_at(
                stellar_core_types::property::PropertyPath::with_keys(
                    instance,
                    vec![super::instance::keys::COMPONENT_REF],
                ),
            ),
        ))?;
    check_projection(entry, payload, instance, lookup, owned_children)
}

/// 컴포넌트 정의 tree 안 nested 인스턴스들의 slot override를 검사합니다.
///
/// nested 인스턴스의 content는 같은 정의 tree에서 부모가 그 인스턴스인 node여야 합니다.
pub fn validate_definition_slot_overrides(
    library: &ComponentLibrary,
    component: ComponentRef,
) -> Result<(), SlotOverrideError> {
    check_definition_slot_overrides(library, component, false)
}

/// [`validate_definition_slot_overrides`] 본체. `skip_unresolved`면 library에 없는 컴포넌트를
/// 참조하는 nested 인스턴스(외부·미해결 참조)는 건너뜁니다.
fn check_definition_slot_overrides(
    library: &ComponentLibrary,
    component: ComponentRef,
    skip_unresolved: bool,
) -> Result<(), SlotOverrideError> {
    let entry = library
        .get(component)
        .ok_or(ExpansionError::NodeNotFound { id: component.id() })?;
    let tree = entry.tree();
    for node in tree.iter() {
        if node.kind != NodeKind::ComponentInstance {
            continue;
        }
        let payload = ComponentInstancePayload::decode_for(node.kind, &node.payload).map_err(
            |error: InstancePayloadError| ExpansionError::Payload {
                node: node.id,
                error,
            },
        )?;
        let Some(nested) = library.get(payload.component()) else {
            if skip_unresolved {
                continue;
            }
            return Err(
                ExpansionError::UnresolvedComponent(payload.component().unresolved_at(
                    stellar_core_types::property::PropertyPath::with_keys(
                        node.id,
                        vec![super::instance::keys::COMPONENT_REF],
                    ),
                ))
                .into(),
            );
        };
        check_projection(
            nested,
            &payload,
            node.id,
            |id| tree.node(id).map(|n| (n.kind, n.parent)),
            tree.children(node.id),
        )?;
    }
    Ok(())
}

impl ComponentLibrary {
    /// 로드된 library 전체의 slot 불변식을 검사합니다(library 디코딩 경로).
    ///
    /// 모든 컴포넌트가 들어온 뒤에 실행해야 합니다 — nested 인스턴스가 StableId 순서상 뒤에
    /// 오는 컴포넌트를 참조할 수 있습니다.
    pub(super) fn validate_loaded_slots(&self) -> Result<(), ComponentDefinitionError> {
        for entry in self.iter() {
            self.validate_slots(entry.definition().reference())?;
        }
        for entry in self.iter() {
            check_definition_slot_overrides(self, entry.definition().reference(), true)
                .map_err(ComponentDefinitionError::SlotOverride)?;
        }
        Ok(())
    }
}
