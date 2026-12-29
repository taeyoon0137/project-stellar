//! VariantOverrideSet (IX.7.3).
//!
//! View Variant 하나가 base View 위에 덧씌우는 **희소(sparse) patch 묶음**입니다(기술
//! 아키텍처 16장). 모든 구조 override는 StableId 기반 patch입니다.
//!
//! - **property patch**: `PropertyPath` → `TypedValue`. 지정한 속성만 덮어씁니다.
//! - **구조 patch**: node별 하나(`StableId` → [`StructurePatch`]): 추가·삭제·이동·교체.
//! - **slot change**: (인스턴스, slot) → [`SlotChange`]. 인스턴스 slot override를 설정하거나
//!   default로 되돌립니다. nested 컴포넌트 내부는 Property·Drilling·Slot으로만 바꿉니다.
//!
//! [`VariantOverrideSet::validate_references`]가 base View 구조(scene)와 컴포넌트 library에
//! 대해 모든 참조를 검사합니다. 조건(VariantCondition, IX.7.2)과 적용 순서(IX.7.4~IX.7.6),
//! ComponentInstance 캡슐화 연결(IX.7.7)은 별도 작업입니다.
//!
//! slot change가 컴포넌트 Slot 모델에 의존하므로 component 모듈에 둡니다.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;

use stellar_core_types::ids::StableId;
use stellar_core_types::order_key::OrderKey;
use stellar_core_types::property::{PathSegment, PropertyKey, PropertyPath};
use stellar_core_types::typed_value::{TypedValue, ValueDecodeError};

use super::codec::{
    capacity_hint, put_bool, put_bytes, put_count, put_id, put_kind, put_order_key, put_str,
    put_u32, put_u8, Malformed, Reader,
};
use super::definition::{ComponentLibrary, ComponentSlotId};
use super::expansion::SceneIndex;
use super::instance::{ComponentInstancePayload, InstancePayloadError, SlotOverride};
use super::slot_override::{validate_record_slot_overrides, SlotOverrideError};
use crate::css::bundle::{bundle_key_reference, BundleKeyReference};
use crate::node_kind::NodeKind;
use crate::records::NodePayload;
use crate::validate::MAX_NODE_DEPTH;

/// variant가 새로 만드는 node 내용(위치 제외).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariantNode {
    /// 새 StableId.
    pub id: StableId,
    /// 종류.
    pub kind: NodeKind,
    /// 표시 여부.
    pub visible: bool,
    /// 잠금 여부.
    pub locked: bool,
    /// 표시 이름.
    pub display_name: String,
    /// 종류별 payload bytes.
    pub payload: Vec<u8>,
}

/// node 하나에 대한 구조 patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StructurePatch {
    /// 새 node를 `parent` 아래 `order_key` 위치에 추가합니다(map key = 새 node id).
    Add {
        /// 새 node.
        node: VariantNode,
        /// 부모(base node 또는 같은 set이 추가한 node).
        parent: StableId,
        /// 형제 순서 키.
        order_key: OrderKey,
    },
    /// base node(와 subtree)를 숨깁니다.
    Delete,
    /// base node를 새 부모·순서로 옮깁니다.
    Move {
        /// 새 부모.
        parent: StableId,
        /// 새 순서 키.
        order_key: OrderKey,
    },
    /// base node(와 subtree)를 같은 위치의 새 node로 교체합니다.
    Replace {
        /// 교체 node(새 id).
        node: VariantNode,
    },
}

/// slot 하나에 대한 변경.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotChange {
    /// slot override를 이 content로 설정합니다.
    Set(SlotOverride),
    /// slot override를 지워 default content로 되돌립니다.
    Reset,
}

/// Slot assignments for the current View. An instance changes atomically so content can move
/// between its Slots without observing a missing or duplicated child in the middle.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SlotProjection {
    pub(super) payloads: BTreeMap<StableId, NodePayload>,
    rejected: Vec<RejectedSlots>,
}

/// Source locations for a rejected group of changes on one instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejectedSlots {
    /// Target instance.
    pub instance: StableId,
    /// Every Slot that kept its stored assignment.
    pub slots: Vec<ComponentSlotId>,
    /// The first violated ownership, definition or projection rule.
    pub reason: String,
}

impl SlotProjection {
    /// Resolve assignments on existing instances. Structural patches are accounted for separately.
    pub fn resolve(
        variant: Option<&VariantOverrideSet>,
        scene: &SceneIndex<'_>,
        library: Option<&ComponentLibrary>,
        members: &HashSet<StableId>,
    ) -> Self {
        let mut projection = Self::default();
        let Some(variant) = variant else {
            return projection;
        };
        let mut changes = variant.slot_changes().peekable();
        while let Some((instance, slot, change)) = changes.next() {
            let mut batch = vec![(slot, change)];
            while let Some((_, slot, change)) = changes.next_if(|&(owner, _, _)| owner == instance)
            {
                batch.push((slot, change));
            }
            match resolve_slots(scene, library, members, instance, &batch) {
                Ok(payload) => {
                    projection
                        .payloads
                        .insert(instance, NodePayload::ComponentInstance(payload));
                }
                Err(reason) => projection.rejected.push(RejectedSlots {
                    instance,
                    slots: batch.iter().map(|(slot, _)| *slot).collect(),
                    reason,
                }),
            }
        }
        projection
    }

    /// The instance that owns a new, removed or reordered projection must be re-expanded.
    pub fn changed_instances<'a>(&'a self, next: &'a Self) -> impl Iterator<Item = StableId> + 'a {
        self.payloads
            .iter()
            .filter_map(|(id, value)| (next.payloads.get(id) != Some(value)).then_some(*id))
            .chain(
                next.payloads
                    .keys()
                    .copied()
                    .filter(|id| !self.payloads.contains_key(id)),
            )
    }

    /// Instances whose Slot assignments could not be applied, in document ID order.
    pub fn rejected(&self) -> &[RejectedSlots] {
        &self.rejected
    }
}

fn resolve_slots(
    scene: &SceneIndex<'_>,
    library: Option<&ComponentLibrary>,
    members: &HashSet<StableId>,
    instance: StableId,
    changes: &[(ComponentSlotId, &SlotChange)],
) -> Result<ComponentInstancePayload, String> {
    if !members.contains(&instance) {
        return Err("instance is outside the View".into());
    }
    let library = library.ok_or("component library unavailable")?;
    let mut payload = scene
        .instance_payload(instance)
        .map_err(|error| error.to_string())?;
    let entry = library
        .get(payload.component())
        .ok_or("component definition unavailable")?;
    for &(slot, change) in changes {
        if entry.slot(slot).is_none() {
            return Err(SlotOverrideError::UnknownSlot { instance, slot }.to_string());
        }
        match change {
            SlotChange::Set(content) => {
                payload.set_slot_override(slot, content.clone());
            }
            SlotChange::Reset => {
                payload.remove_slot_override(slot);
            }
        }
    }
    validate_record_slot_overrides(
        library,
        &payload,
        instance,
        |id| Some((scene.kind(id)?, scene.parent(id))),
        &scene.children(instance),
    )
    .map_err(|error| error.to_string())?;
    Ok(payload)
}

const PATCH_ADD: u8 = 1;
const PATCH_DELETE: u8 = 2;
const PATCH_MOVE: u8 = 3;
const PATCH_REPLACE: u8 = 4;
const SLOT_SET: u8 = 1;
const SLOT_RESET: u8 = 2;
const TAIL_NONE: u8 = 0;
const TAIL_INDEX: u8 = 1;
const TAIL_KEY: u8 = 2;

/// VariantOverrideSet 오류(직렬화·참조 검증).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VariantOverrideError {
    /// Add patch의 map key와 새 node id가 다릅니다.
    KeyMismatch {
        /// map key.
        key: StableId,
    },
    /// 새 node id가 base 또는 다른 patch와 겹칩니다.
    DuplicateNodeId {
        /// id.
        id: StableId,
    },
    /// patch 대상이 base View에 없습니다.
    UnknownTarget {
        /// 대상.
        target: StableId,
    },
    /// View root는 삭제·이동·교체할 수 없습니다.
    RootStructureChange {
        /// root.
        root: StableId,
    },
    /// 부모가 최종 구조에 없습니다(삭제·교체됐거나 존재하지 않음).
    DanglingParent {
        /// node.
        node: StableId,
        /// 부모.
        parent: StableId,
    },
    /// 자식을 가질 수 없는 종류를 부모로 지정했습니다.
    InvalidParentKind {
        /// 부모.
        parent: StableId,
        /// 종류.
        kind: NodeKind,
    },
    /// 추가·이동 결과 부모 관계에 cycle이 생깁니다.
    Cycle {
        /// cycle에 걸린 node.
        node: StableId,
    },
    /// 최종 구조의 node depth가 문서 상한([`MAX_NODE_DEPTH`], View root depth 0 기준)을 넘습니다.
    DepthExceeded {
        /// 처음으로 상한을 넘은 node.
        node: StableId,
        /// 그 node의 최종 depth.
        depth: u32,
    },
    /// property patch 대상이 최종 구조에 없습니다.
    DanglingPatch {
        /// patch 경로 root.
        target: StableId,
    },
    /// property patch가 decode 전용 묶음 key를 가리킵니다(`bundle-key-reference`, ADR-0075 결정 1). 자동 변환하지
    /// 않습니다. View Variant와 Component variant override가 같은 patch 묶음이라 둘 다 이 검사를 거칩니다.
    BundleKeyPatch(BundleKeyReference),
    /// slot change 대상이 ComponentInstance가 아닙니다(또는 최종 구조에 없음).
    NotAnInstance {
        /// 대상.
        instance: StableId,
    },
    /// 인스턴스 컴포넌트에 없는 slot입니다.
    UnknownSlot {
        /// 인스턴스.
        instance: StableId,
        /// slot.
        slot: ComponentSlotId,
    },
    /// slot content가 최종 구조에서 그 인스턴스 소유(부모 = 인스턴스)가 아닙니다.
    SlotContentNotOwned {
        /// 인스턴스.
        instance: StableId,
        /// content.
        node: StableId,
    },
    /// 인스턴스 payload를 해석할 수 없습니다.
    Payload(InstancePayloadError),
    /// property 값 bytes가 잘못됐습니다.
    Value(ValueDecodeError),
    /// 입력이 부족하거나 형식이 아닙니다.
    Malformed {
        /// 원인.
        reason: &'static str,
    },
}

impl fmt::Display for VariantOverrideError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VariantOverrideError::KeyMismatch { key } => {
                write!(f, "Add patch key {key}와 새 node id가 다릅니다")
            }
            VariantOverrideError::DuplicateNodeId { id } => {
                write!(f, "새 node id {id}가 이미 쓰입니다")
            }
            VariantOverrideError::UnknownTarget { target } => {
                write!(f, "patch 대상 {target}가 base View에 없습니다")
            }
            VariantOverrideError::RootStructureChange { root } => {
                write!(f, "View root {root}는 삭제·이동·교체할 수 없습니다")
            }
            VariantOverrideError::DanglingParent { node, parent } => {
                write!(f, "node {node}의 부모 {parent}가 최종 구조에 없습니다")
            }
            VariantOverrideError::InvalidParentKind { parent, kind } => {
                write!(f, "{} node {parent}는 자식을 가질 수 없습니다", kind.name())
            }
            VariantOverrideError::Cycle { node } => {
                write!(f, "node {node}의 부모 관계에 cycle이 생깁니다")
            }
            VariantOverrideError::DepthExceeded { node, depth } => write!(
                f,
                "node {node}의 최종 depth {depth}가 최대 {MAX_NODE_DEPTH}를 넘습니다"
            ),
            VariantOverrideError::DanglingPatch { target } => {
                write!(f, "property patch 대상 {target}가 최종 구조에 없습니다")
            }
            VariantOverrideError::BundleKeyPatch(reference) => {
                write!(f, "property patch {:?}: {reference}", reference.path)
            }
            VariantOverrideError::NotAnInstance { instance } => {
                write!(
                    f,
                    "slot change 대상 {instance}가 ComponentInstance가 아닙니다"
                )
            }
            VariantOverrideError::UnknownSlot { instance, slot } => write!(
                f,
                "인스턴스 {instance}의 컴포넌트에 slot {}이 없습니다",
                slot.stable_id()
            ),
            VariantOverrideError::SlotContentNotOwned { instance, node } => write!(
                f,
                "slot content {node}가 인스턴스 {instance} 소유가 아닙니다"
            ),
            VariantOverrideError::Payload(err) => write!(f, "{err}"),
            VariantOverrideError::Value(err) => write!(f, "property 값 디코드 실패: {err}"),
            VariantOverrideError::Malformed { reason } => {
                write!(f, "VariantOverrideSet binary 형식 위반: {reason}")
            }
        }
    }
}

impl std::error::Error for VariantOverrideError {}

impl From<Malformed> for VariantOverrideError {
    fn from(err: Malformed) -> VariantOverrideError {
        VariantOverrideError::Malformed { reason: err.0 }
    }
}

/// View Variant 하나의 희소 patch 묶음.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VariantOverrideSet {
    property_patches: BTreeMap<PropertyPath, TypedValue>,
    structure: BTreeMap<StableId, StructurePatch>,
    slot_changes: BTreeMap<(StableId, ComponentSlotId), SlotChange>,
}

/// 최종 구조에서 node 정보: (종류, 부모).
type FinalNode = (NodeKind, Option<StableId>);

/// 최종 구조에서 node 하나의 상태(memo 값).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Liveness {
    /// 제거된 조상 없이 View root에 닿습니다. 값은 View root depth 0 기준 depth입니다.
    Live(u32),
    /// 제거됐거나(조상 포함) View root에 닿지 않습니다.
    Dead,
}

/// depth가 문서 상한을 넘으면 오류입니다.
fn check_depth(node: StableId, depth: u32) -> Result<(), VariantOverrideError> {
    if depth > MAX_NODE_DEPTH {
        Err(VariantOverrideError::DepthExceeded { node, depth })
    } else {
        Ok(())
    }
}

/// [`VariantOverrideSet::validate_references`]의 최종 구조 조회(추가 node → 이동 → base 순).
///
/// base 부모 chain의 View 소속과 최종 구조의 생존·depth를 node별로 memo합니다. 한 번 판정한 node는
/// 다시 걷지 않으므로 깊은 chain을 patch마다 root까지 다시 걷는 이차 비용이 없습니다.
struct FinalStructure<'s, 'a> {
    base: &'s SceneIndex<'a>,
    view_root: StableId,
    /// 추가·교체 node → (종류, 부모).
    added: HashMap<StableId, FinalNode>,
    /// 이동 node → 새 부모.
    moved: HashMap<StableId, StableId>,
    /// 삭제·교체된 base node.
    removed: BTreeSet<StableId>,
    in_view: HashMap<StableId, bool>,
    liveness: HashMap<StableId, Liveness>,
}

impl<'s, 'a> FinalStructure<'s, 'a> {
    fn new(base: &'s SceneIndex<'a>, view_root: StableId) -> FinalStructure<'s, 'a> {
        FinalStructure {
            base,
            view_root,
            added: HashMap::new(),
            moved: HashMap::new(),
            removed: BTreeSet::new(),
            in_view: HashMap::new(),
            liveness: HashMap::new(),
        }
    }

    /// base 부모 chain이 `view_root`에 닿는지(memo). base cycle이면 `false`입니다.
    fn in_view(&mut self, id: StableId) -> bool {
        let mut path = Vec::new();
        let mut current = Some(id);
        let result = loop {
            let Some(node) = current else {
                break false;
            };
            if let Some(&known) = self.in_view.get(&node) {
                break known;
            }
            if node == self.view_root {
                break true;
            }
            path.push(node);
            if path.len() > self.base.len() {
                break false;
            }
            current = self.base.parent(node);
        };
        for node in path {
            self.in_view.insert(node, result);
        }
        result
    }

    /// View 안 base node의 (종류, base 부모).
    fn base_node(&mut self, id: StableId) -> Option<FinalNode> {
        if !self.in_view(id) {
            return None;
        }
        self.base.fields(id).map(|f| (f.kind, self.base.parent(id)))
    }

    /// 최종 구조의 (종류, 부모).
    fn final_node(&mut self, id: StableId) -> Option<FinalNode> {
        if let Some(node) = self.added.get(&id) {
            return Some(*node);
        }
        let (kind, parent) = self.base_node(id)?;
        Some((kind, self.moved.get(&id).copied().or(parent)))
    }

    /// node가 최종 구조에서 살아 있는지와 depth(memo). 부모 관계에 cycle이 있으면 `Err`입니다.
    fn liveness(&mut self, id: StableId) -> Result<Liveness, VariantOverrideError> {
        let mut path: Vec<StableId> = Vec::new();
        let mut on_path: HashSet<StableId> = HashSet::new();
        let mut current = Some(id);
        let resolved = loop {
            let Some(node) = current else {
                break Liveness::Dead;
            };
            if let Some(&known) = self.liveness.get(&node) {
                break known;
            }
            if self.removed.contains(&node) {
                break Liveness::Dead;
            }
            if node == self.view_root {
                break Liveness::Live(0);
            }
            if !on_path.insert(node) {
                return Err(VariantOverrideError::Cycle { node: id });
            }
            path.push(node);
            match self.final_node(node) {
                Some((_, parent)) => current = parent,
                None => break Liveness::Dead,
            }
        };
        // path[i]는 resolved 상태를 낸 node(또는 끊긴 지점)에서 `path.len() - i` 단계 아래입니다.
        let len = path.len();
        for (i, node) in path.into_iter().enumerate() {
            let status = match resolved {
                Liveness::Live(depth) => {
                    let below = u32::try_from(len - i).unwrap_or(u32::MAX);
                    Liveness::Live(depth.saturating_add(below))
                }
                Liveness::Dead => Liveness::Dead,
            };
            self.liveness.insert(node, status);
        }
        Ok(self.liveness.get(&id).copied().unwrap_or(resolved))
    }

    /// node가 최종 구조에서 살아 있는지(제거된 조상 없이 root에 닿는지). cycle이면 `Err`.
    fn live(&mut self, id: StableId) -> Result<bool, VariantOverrideError> {
        Ok(matches!(self.liveness(id)?, Liveness::Live(_)))
    }

    /// 이동한 base node `node`(최종 depth `depth`)와, 그 아래에서 따로 이동·삭제되지 않아 함께 따라오는
    /// base 자손의 최종 depth를 검사합니다. 따로 이동한 자손은 자기 patch에서 검사하므로 이동 subtree들은
    /// 서로 겹치지 않고, 전체 비용은 이동한 subtree 크기의 합에 선형입니다.
    fn check_moved_subtree(&self, node: StableId, depth: u32) -> Result<(), VariantOverrideError> {
        check_depth(node, depth)?;
        let base = self.base;
        let mut stack = vec![(node, depth)];
        while let Some((current, current_depth)) = stack.pop() {
            for &child in base.children(current).iter() {
                if self.moved.contains_key(&child) || self.removed.contains(&child) {
                    continue;
                }
                let child_depth = current_depth.saturating_add(1);
                check_depth(child, child_depth)?;
                stack.push((child, child_depth));
            }
        }
        Ok(())
    }
}

impl VariantOverrideSet {
    /// 빈 set.
    pub fn new() -> VariantOverrideSet {
        VariantOverrideSet::default()
    }

    /// patch가 하나도 없는지.
    pub fn is_empty(&self) -> bool {
        self.property_patches.is_empty()
            && self.structure.is_empty()
            && self.slot_changes.is_empty()
    }

    /// property patch를 설정하고 이전 값을 반환합니다.
    pub fn set_property(&mut self, path: PropertyPath, value: TypedValue) -> Option<TypedValue> {
        self.property_patches.insert(path, value)
    }

    /// property patch를 지웁니다(base·일반 variant 값 상속으로 복귀).
    pub fn remove_property(&mut self, path: &PropertyPath) -> Option<TypedValue> {
        self.property_patches.remove(path)
    }

    /// property patch(경로 오름차순).
    pub fn property_patches(&self) -> impl Iterator<Item = (&PropertyPath, &TypedValue)> + '_ {
        self.property_patches.iter()
    }

    /// node에 구조 patch를 설정하고 이전 patch를 반환합니다. Add는 key가 새 node id입니다.
    pub fn set_structure(
        &mut self,
        node: StableId,
        patch: StructurePatch,
    ) -> Option<StructurePatch> {
        self.structure.insert(node, patch)
    }

    /// 구조 patch를 지웁니다.
    pub fn remove_structure(&mut self, node: StableId) -> Option<StructurePatch> {
        self.structure.remove(&node)
    }

    /// 구조 patch(node id 오름차순).
    pub fn structure_patches(&self) -> impl Iterator<Item = (StableId, &StructurePatch)> + '_ {
        self.structure.iter().map(|(id, patch)| (*id, patch))
    }

    /// slot change를 설정하고 이전 값을 반환합니다.
    pub fn set_slot(
        &mut self,
        instance: StableId,
        slot: ComponentSlotId,
        change: SlotChange,
    ) -> Option<SlotChange> {
        self.slot_changes.insert((instance, slot), change)
    }

    /// slot change를 지웁니다.
    pub fn remove_slot(&mut self, instance: StableId, slot: ComponentSlotId) -> Option<SlotChange> {
        self.slot_changes.remove(&(instance, slot))
    }

    /// slot change((인스턴스, slot) 오름차순).
    pub fn slot_changes(
        &self,
    ) -> impl Iterator<Item = (StableId, ComponentSlotId, &SlotChange)> + '_ {
        self.slot_changes
            .iter()
            .map(|((instance, slot), change)| (*instance, *slot, change))
    }

    // --- 참조 검증 ---

    /// base View 구조와 library에 대해 모든 참조를 검사합니다.
    ///
    /// base node는 `view_root` subtree 안에 있어야 합니다. 검사 순서는 구조 patch(node id
    /// 순) → 최종 depth → property patch(경로 순) → slot change 순이며 첫 위반을 반환합니다.
    ///
    /// 최종 구조에서 추가·교체·이동한 node(이동을 따라가는 base 자손 포함)의 depth는 문서 상한
    /// [`MAX_NODE_DEPTH`](crate::validate::MAX_NODE_DEPTH)(View root depth 0 기준)을 넘을 수 없습니다.
    /// node별 생존·depth와 View 소속을 memo하므로 전체 검사는 patch·조회 수(와 이동한 subtree 크기)에
    /// 선형입니다(posthoc DOC-VARIANT-QUADRATIC).
    pub fn validate_references(
        &self,
        base: &SceneIndex<'_>,
        view_root: StableId,
        library: &ComponentLibrary,
    ) -> Result<(), VariantOverrideError> {
        let mut tree = FinalStructure::new(base, view_root);

        // 1) 구조 patch 대상·새 id 검사, 최종 부모 관계 구성.
        let mut new_ids: BTreeSet<StableId> = BTreeSet::new();
        let mut added_payloads: HashMap<StableId, &[u8]> = HashMap::new();
        for (key, patch) in &self.structure {
            match patch {
                StructurePatch::Add {
                    node,
                    parent,
                    order_key: _,
                } => {
                    if node.id != *key {
                        return Err(VariantOverrideError::KeyMismatch { key: *key });
                    }
                    if base.fields(node.id).is_some() || !new_ids.insert(node.id) {
                        return Err(VariantOverrideError::DuplicateNodeId { id: node.id });
                    }
                    tree.added.insert(node.id, (node.kind, Some(*parent)));
                    added_payloads.insert(node.id, node.payload.as_slice());
                }
                StructurePatch::Delete
                | StructurePatch::Move { .. }
                | StructurePatch::Replace { .. } => {
                    let (_, base_parent) = tree
                        .base_node(*key)
                        .ok_or(VariantOverrideError::UnknownTarget { target: *key })?;
                    if *key == view_root {
                        return Err(VariantOverrideError::RootStructureChange { root: view_root });
                    }
                    match patch {
                        StructurePatch::Move { parent, .. } => {
                            tree.moved.insert(*key, *parent);
                        }
                        StructurePatch::Replace { node } => {
                            if base.fields(node.id).is_some() || !new_ids.insert(node.id) {
                                return Err(VariantOverrideError::DuplicateNodeId { id: node.id });
                            }
                            tree.removed.insert(*key);
                            tree.added.insert(node.id, (node.kind, base_parent));
                            added_payloads.insert(node.id, node.payload.as_slice());
                        }
                        _ => {
                            tree.removed.insert(*key);
                        }
                    }
                }
            }
        }

        // 2) Add·Move의 부모 검사.
        for (key, patch) in &self.structure {
            let parent = match patch {
                StructurePatch::Add { parent, .. } | StructurePatch::Move { parent, .. } => *parent,
                _ => continue,
            };
            if !tree.live(parent)? {
                return Err(VariantOverrideError::DanglingParent { node: *key, parent });
            }
            let (kind, _) = tree
                .final_node(parent)
                .ok_or(VariantOverrideError::DanglingParent { node: *key, parent })?;
            if !matches!(
                kind,
                NodeKind::Frame | NodeKind::Fragment | NodeKind::ComponentInstance
            ) {
                return Err(VariantOverrideError::InvalidParentKind { parent, kind });
            }
            // 이동·추가 node 자신이 최종 구조에서 root에 닿아야 합니다(cycle 아님).
            tree.live(*key)?;
        }

        // 2b) 최종 depth 상한.
        for (key, patch) in &self.structure {
            match patch {
                StructurePatch::Add { node, .. } | StructurePatch::Replace { node } => {
                    if let Liveness::Live(depth) = tree.liveness(node.id)? {
                        check_depth(node.id, depth)?;
                    }
                }
                StructurePatch::Move { .. } => {
                    if let Liveness::Live(depth) = tree.liveness(*key)? {
                        tree.check_moved_subtree(*key, depth)?;
                    }
                }
                StructurePatch::Delete => {}
            }
        }

        // 3) property patch 대상. 묶음 key 참조는 진단합니다(css::bundle, ADR-0075 결정 1).
        for path in self.property_patches.keys() {
            if let Some(reference) = bundle_key_reference(path) {
                return Err(VariantOverrideError::BundleKeyPatch(reference));
            }
            if !tree.live(path.root())? {
                return Err(VariantOverrideError::DanglingPatch {
                    target: path.root(),
                });
            }
        }

        // 4) slot change.
        for ((instance, slot), change) in &self.slot_changes {
            let kind = if tree.live(*instance)? {
                tree.final_node(*instance).map(|(kind, _)| kind)
            } else {
                None
            };
            if kind != Some(NodeKind::ComponentInstance) {
                return Err(VariantOverrideError::NotAnInstance {
                    instance: *instance,
                });
            }
            // 이 set이 추가·교체한 node의 payload가 base보다 우선합니다.
            let payload = match added_payloads
                .get(instance)
                .copied()
                .or_else(|| base.payload(*instance))
            {
                Some(bytes) => ComponentInstancePayload::decode(bytes)
                    .map_err(VariantOverrideError::Payload)?,
                None => base.instance_payload(*instance).map_err(|_| {
                    VariantOverrideError::NotAnInstance {
                        instance: *instance,
                    }
                })?,
            };
            let declared = library
                .get(payload.component())
                .is_some_and(|entry| entry.slot(*slot).is_some());
            if !declared {
                return Err(VariantOverrideError::UnknownSlot {
                    instance: *instance,
                    slot: *slot,
                });
            }
            if let SlotChange::Set(content) = change {
                for node in content.content() {
                    let owned = tree.live(*node)?
                        && tree
                            .final_node(*node)
                            .is_some_and(|(_, parent)| parent == Some(*instance));
                    if !owned {
                        return Err(VariantOverrideError::SlotContentNotOwned {
                            instance: *instance,
                            node: *node,
                        });
                    }
                }
            }
        }
        Ok(())
    }

    // --- 직렬화 ---

    /// canonical binary bytes로 인코딩합니다(각 map은 key 오름차순).
    pub fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        put_count(&mut buf, self.property_patches.len());
        for (path, value) in &self.property_patches {
            put_path(&mut buf, path);
            put_bytes(&mut buf, &value.to_bytes());
        }
        put_count(&mut buf, self.structure.len());
        for (id, patch) in &self.structure {
            put_id(&mut buf, *id);
            match patch {
                StructurePatch::Add {
                    node,
                    parent,
                    order_key,
                } => {
                    put_u8(&mut buf, PATCH_ADD);
                    put_node(&mut buf, node);
                    put_id(&mut buf, *parent);
                    put_order_key(&mut buf, order_key);
                }
                StructurePatch::Delete => put_u8(&mut buf, PATCH_DELETE),
                StructurePatch::Move { parent, order_key } => {
                    put_u8(&mut buf, PATCH_MOVE);
                    put_id(&mut buf, *parent);
                    put_order_key(&mut buf, order_key);
                }
                StructurePatch::Replace { node } => {
                    put_u8(&mut buf, PATCH_REPLACE);
                    put_node(&mut buf, node);
                }
            }
        }
        put_count(&mut buf, self.slot_changes.len());
        for ((instance, slot), change) in &self.slot_changes {
            put_id(&mut buf, *instance);
            put_id(&mut buf, slot.stable_id());
            match change {
                SlotChange::Set(content) => {
                    put_u8(&mut buf, SLOT_SET);
                    put_count(&mut buf, content.len());
                    for node in content.content() {
                        put_id(&mut buf, *node);
                    }
                }
                SlotChange::Reset => put_u8(&mut buf, SLOT_RESET),
            }
        }
        buf
    }

    /// binary bytes에서 디코딩합니다. 오름차순 위반·알 수 없는 tag·trailing bytes는 거부합니다.
    pub fn decode(bytes: &[u8]) -> Result<VariantOverrideSet, VariantOverrideError> {
        let mut reader = Reader::new(bytes);
        let mut set = VariantOverrideSet::new();

        let count = reader.count()?;
        let mut previous: Option<PropertyPath> = None;
        for _ in 0..count {
            let path = take_path(&mut reader)?;
            if previous.as_ref().is_some_and(|p| *p >= path) {
                return Err(VariantOverrideError::Malformed {
                    reason: "property patch 경로가 오름차순이 아님",
                });
            }
            let value =
                TypedValue::from_bytes(reader.bytes()?).map_err(VariantOverrideError::Value)?;
            previous = Some(path.clone());
            set.property_patches.insert(path, value);
        }

        let count = reader.count()?;
        let mut previous: Option<StableId> = None;
        for _ in 0..count {
            let id = reader.id()?;
            if previous.is_some_and(|p| p >= id) {
                return Err(VariantOverrideError::Malformed {
                    reason: "구조 patch node가 오름차순이 아님",
                });
            }
            previous = Some(id);
            let patch = match reader.u8()? {
                PATCH_ADD => StructurePatch::Add {
                    node: take_node(&mut reader)?,
                    parent: reader.id()?,
                    order_key: reader.order_key()?,
                },
                PATCH_DELETE => StructurePatch::Delete,
                PATCH_MOVE => StructurePatch::Move {
                    parent: reader.id()?,
                    order_key: reader.order_key()?,
                },
                PATCH_REPLACE => StructurePatch::Replace {
                    node: take_node(&mut reader)?,
                },
                _ => {
                    return Err(VariantOverrideError::Malformed {
                        reason: "알 수 없는 구조 patch tag",
                    })
                }
            };
            set.structure.insert(id, patch);
        }

        let count = reader.count()?;
        let mut previous: Option<(StableId, ComponentSlotId)> = None;
        for _ in 0..count {
            let key = (reader.id()?, ComponentSlotId::new(reader.id()?));
            if previous.is_some_and(|p| p >= key) {
                return Err(VariantOverrideError::Malformed {
                    reason: "slot change가 오름차순이 아님",
                });
            }
            previous = Some(key);
            let change = match reader.u8()? {
                SLOT_SET => {
                    let len = reader.count()?;
                    let mut content = Vec::with_capacity(capacity_hint(len));
                    for _ in 0..len {
                        content.push(reader.id()?);
                    }
                    SlotChange::Set(
                        SlotOverride::new(content).map_err(VariantOverrideError::Payload)?,
                    )
                }
                SLOT_RESET => SlotChange::Reset,
                _ => {
                    return Err(VariantOverrideError::Malformed {
                        reason: "알 수 없는 slot change tag",
                    })
                }
            };
            set.slot_changes.insert(key, change);
        }
        reader.expect_end()?;
        Ok(set)
    }
}

fn put_path(buf: &mut Vec<u8>, path: &PropertyPath) {
    put_id(buf, path.root());
    put_count(buf, path.keys().len());
    for key in path.keys() {
        put_u32(buf, key.0);
    }
    match path.tail() {
        None => put_u8(buf, TAIL_NONE),
        Some(PathSegment::Index(index)) => {
            put_u8(buf, TAIL_INDEX);
            put_u32(buf, *index);
        }
        Some(PathSegment::Key(key)) => {
            put_u8(buf, TAIL_KEY);
            put_str(buf, key);
        }
    }
}

fn take_path(reader: &mut Reader<'_>) -> Result<PropertyPath, VariantOverrideError> {
    let root = reader.id()?;
    let count = reader.count()?;
    let mut keys = Vec::with_capacity(capacity_hint(count));
    for _ in 0..count {
        keys.push(PropertyKey(reader.u32()?));
    }
    let path = PropertyPath::with_keys(root, keys);
    Ok(match reader.u8()? {
        TAIL_NONE => path,
        TAIL_INDEX => path.with_index(reader.u32()?),
        TAIL_KEY => path.with_key_segment(&reader.string()?),
        _ => {
            return Err(VariantOverrideError::Malformed {
                reason: "알 수 없는 PropertyPath tail tag",
            })
        }
    })
}

fn put_node(buf: &mut Vec<u8>, node: &VariantNode) {
    put_id(buf, node.id);
    put_kind(buf, node.kind);
    put_bool(buf, node.visible);
    put_bool(buf, node.locked);
    put_str(buf, &node.display_name);
    put_bytes(buf, &node.payload);
}

fn take_node(reader: &mut Reader<'_>) -> Result<VariantNode, VariantOverrideError> {
    Ok(VariantNode {
        id: reader.id()?,
        kind: reader.kind()?,
        visible: reader.bool()?,
        locked: reader.bool()?,
        display_name: reader.string()?,
        payload: reader.bytes()?.to_vec(),
    })
}
