//! ComponentDefinition resource (IX.1.1).
//!
//! 컴포넌트 정의는 scene node가 아니라 문서 resource(ComponentLibrary chunk, V.6.1)입니다
//! (VI.2.1). 정의는 자신이 **소유한** node tree([`DefinitionTree`])의 root Frame을 가리키고,
//! 공개 Property 목록, Slot 목록, local token scope를 갖습니다.
//!
//! - root는 이 컴포넌트 정의 tree 안의 **parent 없는 Frame**이어야 합니다. 다른 컴포넌트의
//!   node, View(scene) node처럼 컴포넌트 밖 node를 가리키면 거부합니다.
//! - 한 node는 정확히 하나의 컴포넌트 정의에만 속합니다([`ComponentLibrary`]가 강제).
//! - Property·Slot 목록은 interface 선언(StableId 목록)입니다. 상세 record는 각각
//!   ComponentProperty(IX.1.2)·ComponentSlot(IX.3.1)이 정의합니다.
//! - local token scope는 이 컴포넌트 안에서만 보이는 token 참조 집합입니다. token 정의 자체는
//!   token 계층(Phase VIII)이 소유하며 여기서는 참조(`TokenRef`)만 보관합니다.
//! - 정의 tree node의 속성 Binding(ADR-0162 결정 7, ADR-0165 결정 1)은 그 컴포넌트가 소유하고(owner `Component`)
//!   target root가 정의 tree node인 [`BindingRecord`]입니다. 문서 node Binding과 같은 record 형식이고 library
//!   bytes에는 entry 뒤 확장 절로 둡니다([`ComponentLibrary::encode`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use stellar_core_types::ids::StableId;
use stellar_core_types::order_key::OrderKey;
use stellar_core_types::property::PropertyPath;
use stellar_core_types::reference::{ComponentRef, NodeRef, TokenRef};

use super::codec::{
    capacity_hint, put_bool, put_bytes, put_count, put_id, put_kind, put_opt_id, put_order_key,
    put_str, put_u8, Malformed, Reader,
};
use super::override_rules::{check_definition_overrides, PropertyOverrideError};
use super::property::{ComponentProperty, ComponentPropertyError};
use super::slot::{ComponentSlot, SlotError};
use super::slot_override::SlotOverrideError;
use super::state_machine::{StateMachine, StateMachineError};
use crate::binding_record::{BindingOwner, BindingRecord, BindingViolation};
use crate::node_kind::NodeKind;

/// component library bytes의 확장 절 tag: 정의 tree node Binding(ADR-0165 결정 1).
const SECTION_DEFINITION_BINDINGS: u8 = 0x01;

/// Component Property의 안정 식별자. node·slot 식별자와 타입이 섞이지 않습니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ComponentPropertyId(StableId);

impl ComponentPropertyId {
    /// `StableId`로부터 만듭니다.
    pub const fn new(id: StableId) -> ComponentPropertyId {
        ComponentPropertyId(id)
    }

    /// 내부 `StableId`.
    pub const fn stable_id(&self) -> StableId {
        self.0
    }
}

/// Component Slot의 안정 식별자. node·property 식별자와 타입이 섞이지 않습니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ComponentSlotId(StableId);

impl ComponentSlotId {
    /// `StableId`로부터 만듭니다.
    pub const fn new(id: StableId) -> ComponentSlotId {
        ComponentSlotId(id)
    }

    /// 내부 `StableId`.
    pub const fn stable_id(&self) -> StableId {
        self.0
    }
}

/// 컴포넌트 정의·정의 tree·library 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComponentDefinitionError {
    /// root가 이 컴포넌트 정의 tree 밖 node를 가리킵니다.
    RootOutsideComponent {
        /// 컴포넌트 id.
        component: StableId,
        /// root가 가리킨 node.
        root: StableId,
    },
    /// root node가 Frame이 아닙니다.
    RootNotFrame {
        /// root node.
        root: StableId,
        /// 실제 종류.
        kind: NodeKind,
    },
    /// root가 정의 tree의 최상위(parent 없는) node가 아닙니다.
    RootNotTreeTop {
        /// root node.
        root: StableId,
    },
    /// 정의 tree의 소유 컴포넌트가 정의와 다릅니다.
    TreeOwnerMismatch {
        /// 정의 id.
        definition: StableId,
        /// tree가 속한 컴포넌트 id.
        tree_owner: StableId,
    },
    /// 같은 id가 이미 있습니다(node·property·slot·component).
    DuplicateId {
        /// 중복 id.
        id: StableId,
    },
    /// 대상 id를 찾을 수 없습니다.
    NotFound {
        /// 요청 id.
        id: StableId,
    },
    /// 정의 tree node의 부모가 tree에 없습니다.
    ParentNotInTree {
        /// node.
        node: StableId,
        /// 지정된 부모.
        parent: StableId,
    },
    /// 정의 tree에 parent 없는 node가 둘 이상입니다.
    MultipleTreeRoots {
        /// 두 번째 root 후보.
        node: StableId,
    },
    /// 같은 부모 아래 OrderKey가 중복됩니다(순서 모호).
    DuplicateOrderKey {
        /// 부모 node.
        parent: StableId,
    },
    /// node가 이미 다른 컴포넌트 정의에 속합니다.
    NodeOwnedByOtherComponent {
        /// node.
        node: StableId,
        /// 기존 소유 컴포넌트.
        owner: StableId,
    },
    /// 입력이 부족하거나 형식이 아닙니다.
    Malformed {
        /// 원인.
        reason: &'static str,
    },
    /// slot record가 잘못됐습니다(IX.3.1, library 디코딩 경로).
    Slot(SlotError),
    /// 정의 tree 안 nested 인스턴스의 slot override가 투영 규칙을 어깁니다(IX.3.2, library
    /// 디코딩 경로).
    SlotOverride(SlotOverrideError),
    /// property record가 잘못됐습니다(IX.1.2, library 디코딩 경로).
    Property(ComponentPropertyError),
    /// 정의 tree 안 nested 인스턴스의 PropertyOverride가 규칙을 어깁니다(IX.2.3, library 디코딩
    /// 경로).
    PropertyOverride(PropertyOverrideError),
    /// 상태 머신 정의가 잘못됐습니다(IX.5, library 디코딩 경로).
    StateMachine(StateMachineError),
    /// 정의 tree node Binding이 record 제약을 어깁니다(id 중복, target node가 정의 tree에 없음, key 없는 target, 같은
    /// target 속성의 두 binding, ADR-0165 결정 1).
    Binding(BindingViolation),
    /// 정의 tree node Binding의 owner가 그 컴포넌트가 아닙니다(ADR-0162 결정 7).
    BindingOwner {
        /// binding.
        binding: StableId,
        /// 저장된 owner.
        owner: BindingOwner,
    },
}

impl From<StateMachineError> for ComponentDefinitionError {
    fn from(err: StateMachineError) -> ComponentDefinitionError {
        ComponentDefinitionError::StateMachine(err)
    }
}

impl From<ComponentPropertyError> for ComponentDefinitionError {
    fn from(err: ComponentPropertyError) -> ComponentDefinitionError {
        ComponentDefinitionError::Property(err)
    }
}

impl From<SlotError> for ComponentDefinitionError {
    fn from(err: SlotError) -> ComponentDefinitionError {
        ComponentDefinitionError::Slot(err)
    }
}

impl fmt::Display for ComponentDefinitionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ComponentDefinitionError::RootOutsideComponent { component, root } => write!(
                f,
                "컴포넌트 {component}의 root {root}가 정의 tree 밖 node를 가리킵니다"
            ),
            ComponentDefinitionError::RootNotFrame { root, kind } => {
                write!(f, "root {root}는 Frame이어야 합니다({})", kind.name())
            }
            ComponentDefinitionError::RootNotTreeTop { root } => {
                write!(f, "root {root}가 정의 tree의 최상위 node가 아닙니다")
            }
            ComponentDefinitionError::TreeOwnerMismatch {
                definition,
                tree_owner,
            } => write!(
                f,
                "정의 {definition}에 다른 컴포넌트({tree_owner})의 tree를 연결할 수 없습니다"
            ),
            ComponentDefinitionError::DuplicateId { id } => write!(f, "중복 StableId: {id}"),
            ComponentDefinitionError::NotFound { id } => write!(f, "찾을 수 없는 StableId: {id}"),
            ComponentDefinitionError::ParentNotInTree { node, parent } => {
                write!(f, "node {node}의 부모 {parent}가 정의 tree에 없습니다")
            }
            ComponentDefinitionError::MultipleTreeRoots { node } => {
                write!(f, "정의 tree root가 둘 이상입니다(추가 root {node})")
            }
            ComponentDefinitionError::DuplicateOrderKey { parent } => {
                write!(f, "부모 {parent} 아래 OrderKey가 중복됩니다")
            }
            ComponentDefinitionError::NodeOwnedByOtherComponent { node, owner } => {
                write!(f, "node {node}는 이미 컴포넌트 {owner}에 속합니다")
            }
            ComponentDefinitionError::Malformed { reason } => {
                write!(f, "컴포넌트 정의 binary 형식 위반: {reason}")
            }
            ComponentDefinitionError::Slot(err) => write!(f, "slot 오류: {err}"),
            ComponentDefinitionError::SlotOverride(err) => {
                write!(f, "nested 인스턴스 slot override 오류: {err}")
            }
            ComponentDefinitionError::Property(err) => write!(f, "property 오류: {err}"),
            ComponentDefinitionError::PropertyOverride(err) => {
                write!(f, "nested 인스턴스 property override 오류: {err}")
            }
            ComponentDefinitionError::StateMachine(err) => write!(f, "상태 머신 오류: {err}"),
            ComponentDefinitionError::Binding(err) => write!(f, "정의 node binding 오류: {err}"),
            ComponentDefinitionError::BindingOwner { binding, owner } => write!(
                f,
                "정의 node binding {binding}의 owner {}가 그 컴포넌트가 아닙니다",
                owner.id()
            ),
        }
    }
}

impl std::error::Error for ComponentDefinitionError {}

impl From<Malformed> for ComponentDefinitionError {
    fn from(err: Malformed) -> ComponentDefinitionError {
        ComponentDefinitionError::Malformed { reason: err.0 }
    }
}

/// 컴포넌트 안에서만 보이는 token 참조 집합(local token scope).
///
/// 항상 `TokenRef` 오름차순·중복 없음으로 유지되어 canonical 직렬화가 입력 순서와
/// 무관합니다.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LocalTokenScope {
    tokens: BTreeSet<TokenRef>,
}

impl LocalTokenScope {
    /// 빈 scope.
    pub fn new() -> LocalTokenScope {
        LocalTokenScope::default()
    }

    /// token을 scope에 추가합니다. 이미 있으면 `false`.
    pub fn insert(&mut self, token: TokenRef) -> bool {
        self.tokens.insert(token)
    }

    /// token을 scope에서 제거합니다. 없으면 `false`.
    pub fn remove(&mut self, token: TokenRef) -> bool {
        self.tokens.remove(&token)
    }

    /// token이 scope에 있는지.
    pub fn contains(&self, token: TokenRef) -> bool {
        self.tokens.contains(&token)
    }

    /// 오름차순 token 목록.
    pub fn iter(&self) -> impl Iterator<Item = TokenRef> + '_ {
        self.tokens.iter().copied()
    }

    /// token 수.
    pub fn len(&self) -> usize {
        self.tokens.len()
    }

    /// 비어 있는지.
    pub fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }
}

/// 컴포넌트 정의 tree의 node 한 개.
///
/// 공통 필드는 scene node column(VI.2.2)과 같고, 부모는 런타임 핸들이 아니라 `StableId`로
/// 가리킵니다(정의 tree는 resource라 런타임 arena와 독립). `payload`는 종류별 canonical
/// payload bytes(Frame·Text·ComponentInstance 등)이며 이 계층은 해석하지 않습니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinitionNode {
    /// 안정 식별자.
    pub id: StableId,
    /// node 종류.
    pub kind: NodeKind,
    /// 부모 node(`None`이면 정의 tree root).
    pub parent: Option<StableId>,
    /// 형제 순서 키.
    pub order_key: OrderKey,
    /// 표시 여부.
    pub visible: bool,
    /// 잠금 여부.
    pub locked: bool,
    /// 표시 이름(식별에 사용 금지).
    pub display_name: String,
    /// 종류별 canonical payload bytes.
    pub payload: Vec<u8>,
}

/// 한 컴포넌트 정의가 소유한 node tree.
///
/// 삽입은 부모가 먼저 있어야 하므로(root 제외) cycle이 생길 수 없고, parent 없는 node는
/// 하나뿐입니다. 자식 목록은 OrderKey(동일 시 StableId) 순으로 유지합니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinitionTree {
    component: ComponentRef,
    nodes: BTreeMap<StableId, DefinitionNode>,
    children: BTreeMap<StableId, Vec<StableId>>,
    root: Option<StableId>,
}

impl DefinitionTree {
    /// 컴포넌트의 빈 정의 tree.
    pub fn new(component: ComponentRef) -> DefinitionTree {
        DefinitionTree {
            component,
            nodes: BTreeMap::new(),
            children: BTreeMap::new(),
            root: None,
        }
    }

    /// 소유 컴포넌트.
    pub fn component(&self) -> ComponentRef {
        self.component
    }

    /// node를 추가합니다. 중복 id, 없는 부모, 두 번째 root, 형제 OrderKey 중복은 거부합니다.
    pub fn insert(&mut self, node: DefinitionNode) -> Result<(), ComponentDefinitionError> {
        if self.nodes.contains_key(&node.id) {
            return Err(ComponentDefinitionError::DuplicateId { id: node.id });
        }
        match node.parent {
            None => {
                if self.root.is_some() {
                    return Err(ComponentDefinitionError::MultipleTreeRoots { node: node.id });
                }
                self.root = Some(node.id);
            }
            Some(parent) => {
                if !self.nodes.contains_key(&parent) {
                    return Err(ComponentDefinitionError::ParentNotInTree {
                        node: node.id,
                        parent,
                    });
                }
                // 형제는 OrderKey 오름차순으로 유지하고 같은 키는 거부하므로, 위치는 OrderKey만으로
                // 정해집니다(StableId로 순서를 가르지 않습니다).
                let siblings = self.children.entry(parent).or_default();
                match siblings.binary_search_by(|id| self.nodes[id].order_key.cmp(&node.order_key))
                {
                    Ok(_) => return Err(ComponentDefinitionError::DuplicateOrderKey { parent }),
                    Err(at) => siblings.insert(at, node.id),
                }
            }
        }
        self.nodes.insert(node.id, node);
        Ok(())
    }

    /// id로 node를 찾습니다.
    pub fn node(&self, id: StableId) -> Option<&DefinitionNode> {
        self.nodes.get(&id)
    }

    /// node가 이 정의 tree에 속하는지.
    pub fn contains(&self, id: StableId) -> bool {
        self.nodes.contains_key(&id)
    }

    /// 자식 목록(OrderKey 순). 자식이 없거나 node가 없으면 빈 목록.
    pub fn children(&self, id: StableId) -> &[StableId] {
        self.children.get(&id).map(Vec::as_slice).unwrap_or(&[])
    }

    /// parent 없는 최상위 node.
    pub fn tree_root(&self) -> Option<StableId> {
        self.root
    }

    /// node 수.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// 비어 있는지.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// StableId 오름차순 node 순회.
    pub fn iter(&self) -> impl Iterator<Item = &DefinitionNode> + '_ {
        self.nodes.values()
    }

    /// root부터 자식 순서대로 전위 순회한 node id 목록.
    pub fn preorder(&self) -> Vec<StableId> {
        let mut out = Vec::with_capacity(self.nodes.len());
        let mut stack: Vec<StableId> = self.root.into_iter().collect();
        while let Some(id) = stack.pop() {
            out.push(id);
            for child in self.children(id).iter().rev() {
                stack.push(*child);
            }
        }
        out
    }

    fn encode_into(&self, buf: &mut Vec<u8>) {
        put_id(buf, self.component.id());
        put_count(buf, self.nodes.len());
        // 전위 순서: 디코딩 시 부모가 항상 먼저 나오고, 같은 tree는 항상 같은 bytes.
        for id in self.preorder() {
            let Some(node) = self.nodes.get(&id) else {
                continue;
            };
            put_id(buf, node.id);
            put_kind(buf, node.kind);
            put_opt_id(buf, node.parent);
            put_order_key(buf, &node.order_key);
            put_bool(buf, node.visible);
            put_bool(buf, node.locked);
            put_str(buf, &node.display_name);
            put_bytes(buf, &node.payload);
        }
    }

    fn decode_from(reader: &mut Reader<'_>) -> Result<DefinitionTree, ComponentDefinitionError> {
        let component = ComponentRef::new(reader.id()?);
        let count = reader.count()?;
        let mut tree = DefinitionTree::new(component);
        for _ in 0..count {
            let node = DefinitionNode {
                id: reader.id()?,
                kind: reader.kind()?,
                parent: reader.opt_id()?,
                order_key: reader.order_key()?,
                visible: reader.bool()?,
                locked: reader.bool()?,
                display_name: reader.string()?,
                payload: reader.bytes()?.to_vec(),
            };
            tree.insert(node)?;
        }
        Ok(tree)
    }

    /// canonical binary bytes(전위 순서)로 인코딩합니다.
    pub fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        self.encode_into(&mut buf);
        buf
    }

    /// binary bytes에서 디코딩합니다. 전위 순서가 아닌(비canonical) 입력도 거부합니다.
    pub fn decode(bytes: &[u8]) -> Result<DefinitionTree, ComponentDefinitionError> {
        let mut reader = Reader::new(bytes);
        let tree = DefinitionTree::decode_from(&mut reader)?;
        reader.expect_end()?;
        if tree.encode() != bytes {
            return Err(ComponentDefinitionError::Malformed {
                reason: "정의 tree node 순서가 canonical 전위 순서가 아님",
            });
        }
        Ok(tree)
    }
}

/// 정의 tree 하나를 기준으로 정의 node Binding `binding` 하나를 검사합니다(ADR-0165 결정 1).
///
/// 거부: id가 NIL이거나 컴포넌트·정의 node id와 같음, target root가 이 tree에 없음, target 경로에 key 없음, owner가 이
/// 컴포넌트(`tree`의 소유 컴포넌트)가 아님. 같은 target 속성의 두 Binding과 다른 컴포넌트와의 id 충돌은 여러 Binding을
/// 함께 보는 호출자가 봅니다([`ComponentLibrary::set_binding`]).
pub fn check_definition_binding(
    tree: &DefinitionTree,
    binding: &BindingRecord,
) -> Result<(), ComponentDefinitionError> {
    let id = binding.id;
    let component = tree.component().id();
    let violation = |violation| Err(ComponentDefinitionError::Binding(violation));
    if id == StableId::NIL || id == component || tree.contains(id) {
        return violation(BindingViolation::DuplicateId { id });
    }
    if !tree.contains(binding.node()) {
        return violation(BindingViolation::TargetMissing {
            id,
            node: binding.node(),
        });
    }
    if binding.target.keys().is_empty() {
        return violation(BindingViolation::EmptyTarget { id });
    }
    if binding.owner != BindingOwner::Component(component) {
        return Err(ComponentDefinitionError::BindingOwner {
            binding: id,
            owner: binding.owner,
        });
    }
    Ok(())
}

/// 컴포넌트 정의 resource.
///
/// 표시 이름은 식별에 사용하지 않습니다(VI.1.3과 같은 정책). Property·Slot 목록은 선언
/// 순서를 유지하며 중복을 허용하지 않습니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentDefinition {
    /// 고유 StableId.
    pub id: StableId,
    display_name: String,
    /// 정의 tree의 root Frame.
    pub root: NodeRef,
    properties: Vec<ComponentPropertyId>,
    slots: Vec<ComponentSlotId>,
    local_tokens: LocalTokenScope,
}

impl ComponentDefinition {
    /// 비어 있는 interface(Property·Slot·token 없음)의 정의를 만듭니다.
    pub fn new(id: StableId, display_name: String, root: NodeRef) -> ComponentDefinition {
        ComponentDefinition {
            id,
            display_name,
            root,
            properties: Vec::new(),
            slots: Vec::new(),
            local_tokens: LocalTokenScope::new(),
        }
    }

    /// 이 정의를 가리키는 참조.
    pub fn reference(&self) -> ComponentRef {
        ComponentRef::new(self.id)
    }

    /// 표시 이름(식별에 사용 금지).
    pub fn display_name(&self) -> &str {
        &self.display_name
    }

    /// 표시 이름을 바꿉니다. id·root·참조에는 영향이 없습니다.
    pub fn rename(&mut self, display_name: String) {
        self.display_name = display_name;
    }

    /// 공개 Property 목록(선언 순서).
    pub fn properties(&self) -> &[ComponentPropertyId] {
        &self.properties
    }

    /// Property를 목록 끝에 선언합니다. 중복은 거부합니다.
    pub fn add_property(
        &mut self,
        property: ComponentPropertyId,
    ) -> Result<(), ComponentDefinitionError> {
        if self.properties.contains(&property) {
            return Err(ComponentDefinitionError::DuplicateId {
                id: property.stable_id(),
            });
        }
        self.properties.push(property);
        Ok(())
    }

    /// Property를 선언 목록 `index` 위치에 선언합니다. 중복은 `DuplicateId`, 범위 밖 위치는 `Malformed`로
    /// 거부합니다.
    pub fn insert_property_at(
        &mut self,
        index: usize,
        property: ComponentPropertyId,
    ) -> Result<(), ComponentDefinitionError> {
        if self.properties.contains(&property) {
            return Err(ComponentDefinitionError::DuplicateId {
                id: property.stable_id(),
            });
        }
        if index > self.properties.len() {
            return Err(ComponentDefinitionError::Malformed {
                reason: "property 선언 위치가 범위를 벗어남",
            });
        }
        self.properties.insert(index, property);
        Ok(())
    }

    /// Property 선언을 제거합니다. 없으면 오류입니다.
    pub fn remove_property(
        &mut self,
        property: ComponentPropertyId,
    ) -> Result<(), ComponentDefinitionError> {
        let index = self.properties.iter().position(|p| *p == property).ok_or(
            ComponentDefinitionError::NotFound {
                id: property.stable_id(),
            },
        )?;
        self.properties.remove(index);
        Ok(())
    }

    /// Slot 목록(선언 순서).
    pub fn slots(&self) -> &[ComponentSlotId] {
        &self.slots
    }

    /// Slot을 목록 끝에 선언합니다. 중복은 거부합니다.
    pub fn add_slot(&mut self, slot: ComponentSlotId) -> Result<(), ComponentDefinitionError> {
        if self.slots.contains(&slot) {
            return Err(ComponentDefinitionError::DuplicateId {
                id: slot.stable_id(),
            });
        }
        self.slots.push(slot);
        Ok(())
    }

    /// Slot 선언을 제거합니다. 없으면 오류입니다.
    pub fn remove_slot(&mut self, slot: ComponentSlotId) -> Result<(), ComponentDefinitionError> {
        let index = self.slots.iter().position(|s| *s == slot).ok_or(
            ComponentDefinitionError::NotFound {
                id: slot.stable_id(),
            },
        )?;
        self.slots.remove(index);
        Ok(())
    }

    /// local token scope.
    pub fn local_tokens(&self) -> &LocalTokenScope {
        &self.local_tokens
    }

    /// local token scope(가변).
    pub fn local_tokens_mut(&mut self) -> &mut LocalTokenScope {
        &mut self.local_tokens
    }

    /// 정의를 자신의 정의 tree에 대해 검증합니다.
    ///
    /// - tree가 이 정의 소유여야 합니다.
    /// - root가 tree 안에 있어야 합니다(컴포넌트 밖 node 거부).
    /// - root는 Frame이고 tree 최상위(parent 없음) node여야 합니다.
    pub fn validate(&self, tree: &DefinitionTree) -> Result<(), ComponentDefinitionError> {
        if tree.component().id() != self.id {
            return Err(ComponentDefinitionError::TreeOwnerMismatch {
                definition: self.id,
                tree_owner: tree.component().id(),
            });
        }
        let root = self.root.id();
        let node = tree
            .node(root)
            .ok_or(ComponentDefinitionError::RootOutsideComponent {
                component: self.id,
                root,
            })?;
        if node.kind != NodeKind::Frame {
            return Err(ComponentDefinitionError::RootNotFrame {
                root,
                kind: node.kind,
            });
        }
        if node.parent.is_some() {
            return Err(ComponentDefinitionError::RootNotTreeTop { root });
        }
        Ok(())
    }

    fn encode_into(&self, buf: &mut Vec<u8>) {
        put_id(buf, self.id);
        put_str(buf, &self.display_name);
        put_id(buf, self.root.id());
        put_count(buf, self.properties.len());
        for property in &self.properties {
            put_id(buf, property.stable_id());
        }
        put_count(buf, self.slots.len());
        for slot in &self.slots {
            put_id(buf, slot.stable_id());
        }
        put_count(buf, self.local_tokens.len());
        for token in self.local_tokens.iter() {
            put_id(buf, token.id());
        }
    }

    fn decode_from(
        reader: &mut Reader<'_>,
    ) -> Result<ComponentDefinition, ComponentDefinitionError> {
        let id = reader.id()?;
        let display_name = reader.string()?;
        let root = NodeRef::new(reader.id()?);
        let mut definition = ComponentDefinition::new(id, display_name, root);
        let property_count = reader.count()?;
        definition.properties.reserve(capacity_hint(property_count));
        for _ in 0..property_count {
            definition.add_property(ComponentPropertyId::new(reader.id()?))?;
        }
        let slot_count = reader.count()?;
        definition.slots.reserve(capacity_hint(slot_count));
        for _ in 0..slot_count {
            definition.add_slot(ComponentSlotId::new(reader.id()?))?;
        }
        let token_count = reader.count()?;
        let mut previous: Option<TokenRef> = None;
        for _ in 0..token_count {
            let token = TokenRef::new(reader.id()?);
            if previous.is_some_and(|p| p >= token) {
                return Err(ComponentDefinitionError::Malformed {
                    reason: "local token scope가 오름차순이 아님",
                });
            }
            previous = Some(token);
            definition.local_tokens.insert(token);
        }
        Ok(definition)
    }

    /// canonical binary bytes로 인코딩합니다.
    pub fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        self.encode_into(&mut buf);
        buf
    }

    /// binary bytes에서 디코딩합니다. 중복·정렬 위반·trailing bytes는 거부합니다.
    pub fn decode(bytes: &[u8]) -> Result<ComponentDefinition, ComponentDefinitionError> {
        let mut reader = Reader::new(bytes);
        let definition = ComponentDefinition::decode_from(&mut reader)?;
        reader.expect_end()?;
        Ok(definition)
    }
}

/// library에 등록된 컴포넌트 한 개: 정의 + 정의 tree + Slot record(IX.3.1) + Property
/// record(IX.1.2) + 상태 머신(IX.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentEntry {
    definition: ComponentDefinition,
    tree: DefinitionTree,
    slots: BTreeMap<ComponentSlotId, ComponentSlot>,
    properties: BTreeMap<ComponentPropertyId, ComponentProperty>,
    state_machine: StateMachine,
    bindings: BTreeMap<StableId, BindingRecord>,
    /// 정의 node Binding target 속성 → binding id(같은 속성의 두 Binding 검사).
    binding_targets: BTreeMap<PropertyPath, StableId>,
}

impl ComponentEntry {
    /// 정의.
    pub fn definition(&self) -> &ComponentDefinition {
        &self.definition
    }

    /// 정의 tree.
    pub fn tree(&self) -> &DefinitionTree {
        &self.tree
    }

    /// slot record.
    pub fn slot(&self, slot: ComponentSlotId) -> Option<&ComponentSlot> {
        self.slots.get(&slot)
    }

    /// slot record(slot id 오름차순).
    pub fn slots(&self) -> impl Iterator<Item = &ComponentSlot> + '_ {
        self.slots.values()
    }

    /// host node에 붙은 slot.
    pub fn slot_for_host(&self, host: StableId) -> Option<&ComponentSlot> {
        self.slots.values().find(|slot| slot.host.id() == host)
    }

    /// 정의 tree node Binding(binding StableId 순, ADR-0165 결정 1).
    pub fn bindings(&self) -> impl Iterator<Item = &BindingRecord> + '_ {
        self.bindings.values()
    }

    /// id로 정의 tree node Binding을 찾습니다.
    pub fn binding(&self, id: StableId) -> Option<&BindingRecord> {
        self.bindings.get(&id)
    }

    /// target root가 정의 node `node`인 Binding(binding StableId 순).
    pub fn node_bindings(&self, node: StableId) -> impl Iterator<Item = &BindingRecord> + '_ {
        self.bindings
            .values()
            .filter(move |binding| binding.node() == node)
    }

    /// 정의(가변). root·tree 소유 관계를 바꾸지 않는 interface 편집(Property 선언 등)에만 씁니다.
    pub(super) fn definition_mut(&mut self) -> &mut ComponentDefinition {
        &mut self.definition
    }

    pub(super) fn insert_slot(&mut self, slot: ComponentSlot) {
        self.slots.insert(slot.id, slot);
    }

    pub(super) fn properties_map(&self) -> &BTreeMap<ComponentPropertyId, ComponentProperty> {
        &self.properties
    }

    pub(super) fn properties_map_mut(
        &mut self,
    ) -> &mut BTreeMap<ComponentPropertyId, ComponentProperty> {
        &mut self.properties
    }

    pub(super) fn state_machine_ref(&self) -> &StateMachine {
        &self.state_machine
    }

    pub(super) fn state_machine_mut(&mut self) -> &mut StateMachine {
        &mut self.state_machine
    }
}

/// 문서의 컴포넌트 정의 모음(ComponentLibrary chunk resource).
///
/// 등록 시 정의를 tree에 대해 검증하고, 한 node가 두 컴포넌트에 동시에 속하지 않게
/// 합니다. 순회·직렬화는 컴포넌트 StableId 오름차순입니다.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ComponentLibrary {
    entries: BTreeMap<StableId, ComponentEntry>,
    node_owner: BTreeMap<StableId, StableId>,
    /// 정의 tree node Binding id → 소유 컴포넌트.
    binding_owner: BTreeMap<StableId, StableId>,
}

impl ComponentLibrary {
    /// 빈 library.
    pub fn new() -> ComponentLibrary {
        ComponentLibrary::default()
    }

    /// 정의와 정의 tree를 등록합니다.
    ///
    /// 정의 검증([`ComponentDefinition::validate`]) 실패, 중복 컴포넌트 id, 다른 컴포넌트가
    /// 이미 소유한 node를 포함한 tree는 거부하며 이때 library는 변경되지 않습니다.
    pub fn insert(
        &mut self,
        definition: ComponentDefinition,
        tree: DefinitionTree,
    ) -> Result<(), ComponentDefinitionError> {
        if self.entries.contains_key(&definition.id)
            || self.node_owner.contains_key(&definition.id)
            || self.binding_owner.contains_key(&definition.id)
        {
            return Err(ComponentDefinitionError::DuplicateId { id: definition.id });
        }
        definition.validate(&tree)?;
        if let Some((node, owner)) = tree
            .iter()
            .find_map(|n| self.node_owner.get(&n.id).map(|owner| (n.id, *owner)))
        {
            return Err(ComponentDefinitionError::NodeOwnedByOtherComponent { node, owner });
        }
        // node id는 컴포넌트 id와도 겹칠 수 없습니다(전역 유일성).
        if let Some(clash) = tree.iter().map(|n| n.id).find(|id| {
            *id == definition.id
                || self.entries.contains_key(id)
                || self.binding_owner.contains_key(id)
        }) {
            return Err(ComponentDefinitionError::DuplicateId { id: clash });
        }
        for node in tree.iter() {
            self.node_owner.insert(node.id, definition.id);
        }
        self.entries.insert(
            definition.id,
            ComponentEntry {
                definition,
                tree,
                slots: BTreeMap::new(),
                properties: BTreeMap::new(),
                state_machine: StateMachine::new(),
                bindings: BTreeMap::new(),
                binding_targets: BTreeMap::new(),
            },
        );
        Ok(())
    }

    /// 컴포넌트를 찾습니다.
    pub fn get(&self, component: ComponentRef) -> Option<&ComponentEntry> {
        self.entries.get(&component.id())
    }

    pub(super) fn entry_mut(&mut self, component: ComponentRef) -> Option<&mut ComponentEntry> {
        self.entries.get_mut(&component.id())
    }

    /// node를 소유한 컴포넌트.
    pub fn owner_of(&self, node: StableId) -> Option<ComponentRef> {
        self.node_owner.get(&node).copied().map(ComponentRef::new)
    }

    /// 컴포넌트를 제거하고 반환합니다. 없으면 오류입니다.
    pub fn remove(
        &mut self,
        component: ComponentRef,
    ) -> Result<ComponentEntry, ComponentDefinitionError> {
        let entry = self
            .entries
            .remove(&component.id())
            .ok_or(ComponentDefinitionError::NotFound { id: component.id() })?;
        for node in entry.tree.iter() {
            self.node_owner.remove(&node.id);
        }
        for binding in entry.bindings.keys() {
            self.binding_owner.remove(binding);
        }
        Ok(entry)
    }

    /// 컴포넌트 `component`의 정의 tree node에 Binding을 두거나 같은 id의 Binding을 바꿉니다. 바뀐 옛 record를
    /// 돌려줍니다(ADR-0165 결정 1).
    ///
    /// 거부(library는 그대로): 컴포넌트 없음, id가 NIL이거나 다른 컴포넌트·정의 node·다른 컴포넌트의 Binding id와 같음,
    /// target root가 이 정의 tree에 없음, target 경로에 key 없음, owner가 이 컴포넌트가 아님, 같은 target 속성에 다른
    /// Binding이 있음. source 식의 타입·참조 대상은 보지 않습니다(bindings 계층 몫, ADR-0026 결정 1).
    pub fn set_binding(
        &mut self,
        component: ComponentRef,
        binding: BindingRecord,
    ) -> Result<Option<BindingRecord>, ComponentDefinitionError> {
        let owner = component.id();
        let entry = self
            .entries
            .get(&owner)
            .ok_or(ComponentDefinitionError::NotFound { id: owner })?;
        let id = binding.id;
        if self.entries.contains_key(&id)
            || self.node_owner.contains_key(&id)
            || self
                .binding_owner
                .get(&id)
                .is_some_and(|existing| *existing != owner)
        {
            return Err(ComponentDefinitionError::Binding(
                BindingViolation::DuplicateId { id },
            ));
        }
        check_definition_binding(&entry.tree, &binding)?;
        if let Some(existing) = entry
            .binding_targets
            .get(&binding.target)
            .filter(|existing| **existing != id)
        {
            return Err(ComponentDefinitionError::Binding(
                BindingViolation::DuplicateTarget {
                    id,
                    existing: *existing,
                },
            ));
        }
        self.binding_owner.insert(id, owner);
        let entry = self.entries.get_mut(&owner).expect("확인한 컴포넌트");
        let previous = entry.bindings.insert(id, binding.clone());
        if let Some(previous) = &previous {
            entry.binding_targets.remove(&previous.target);
        }
        entry.binding_targets.insert(binding.target, id);
        Ok(previous)
    }

    /// 컴포넌트 `component`의 정의 tree node Binding `id`를 지우고 돌려줍니다. 없으면 오류입니다.
    pub fn remove_binding(
        &mut self,
        component: ComponentRef,
        id: StableId,
    ) -> Result<BindingRecord, ComponentDefinitionError> {
        let entry = self
            .entries
            .get_mut(&component.id())
            .ok_or(ComponentDefinitionError::NotFound { id: component.id() })?;
        let binding = entry
            .bindings
            .remove(&id)
            .ok_or(ComponentDefinitionError::NotFound { id })?;
        entry.binding_targets.remove(&binding.target);
        self.binding_owner.remove(&id);
        Ok(binding)
    }

    /// 등록된 컴포넌트 수.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// 비어 있는지.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 컴포넌트 StableId 오름차순 순회.
    pub fn iter(&self) -> impl Iterator<Item = &ComponentEntry> + '_ {
        self.entries.values()
    }

    /// canonical binary bytes로 인코딩합니다(컴포넌트 StableId 오름차순).
    ///
    /// 정의 tree node Binding이 하나라도 있으면 entry 목록 뒤에 확장 절 하나를 둡니다(ADR-0165 결정 1):
    ///
    /// ```text
    /// section  := tag:u8 (= 0x01 정의 node binding) ++ count:u32 LE ++ item*
    /// item     := component id[16] ++ len:u32 LE ++ binding bytes (BindingRecord::encode)
    /// ```
    ///
    /// item은 (컴포넌트, binding) StableId 순입니다. Binding이 없으면 절을 쓰지 않으므로 이전과 같은 bytes이고, 이 절을
    /// 모르는 이전 reader는 남는 bytes로 거부합니다(조용히 버리지 않음).
    pub fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        put_count(&mut buf, self.entries.len());
        for entry in self.entries.values() {
            entry.definition.encode_into(&mut buf);
            entry.tree.encode_into(&mut buf);
            put_count(&mut buf, entry.slots.len());
            for slot in entry.slots.values() {
                slot.encode_into(&mut buf);
            }
            put_count(&mut buf, entry.properties.len());
            for property in entry.properties.values() {
                property.encode_into(&mut buf);
            }
            entry.state_machine.encode_into(&mut buf);
        }
        if !self.binding_owner.is_empty() {
            put_u8(&mut buf, SECTION_DEFINITION_BINDINGS);
            put_count(&mut buf, self.binding_owner.len());
            for entry in self.entries.values() {
                for binding in entry.bindings.values() {
                    put_id(&mut buf, entry.definition.id);
                    put_bytes(&mut buf, &binding.encode());
                }
            }
        }
        buf
    }

    /// binary bytes에서 디코딩하고 등록 규칙으로 재검증합니다. 비canonical 입력은 거부합니다.
    ///
    /// 모든 컴포넌트가 로드된 뒤 선언 Slot·Property마다 record가 있는지
    /// ([`ComponentLibrary::validate_slots`], [`ComponentLibrary::validate_properties`])와
    /// 정의 tree 안 nested 인스턴스의 slot override 투영 규칙(IX.3.2)과 PropertyOverride 규칙(IX.2.3)을
    /// 검사합니다. nested
    /// 인스턴스가 이 library에 없는 컴포넌트를 참조하면(외부·미해결 참조, III.2.4) 그 인스턴스의
    /// 투영 검사는 건너뜁니다 — 참조 해석 계층이 진단합니다.
    pub fn decode(bytes: &[u8]) -> Result<ComponentLibrary, ComponentDefinitionError> {
        let mut reader = Reader::new(bytes);
        let count = reader.count()?;
        let mut library = ComponentLibrary::new();
        for _ in 0..count {
            let definition = ComponentDefinition::decode_from(&mut reader)?;
            let component = definition.reference();
            let tree = DefinitionTree::decode_from(&mut reader)?;
            library.insert(definition, tree)?;
            let slot_count = reader.count()?;
            for _ in 0..slot_count {
                let slot = ComponentSlot::decode_from(&mut reader)?;
                library.add_slot(component, slot)?;
            }
            let property_count = reader.count()?;
            for _ in 0..property_count {
                let property = ComponentProperty::decode_from(&mut reader)?;
                library.add_property(component, property)?;
            }
            let entry = library
                .get(component)
                .ok_or(ComponentDefinitionError::NotFound { id: component.id() })?;
            let machine = StateMachine::decode_from(&mut reader, entry)?;
            if let Some(entry) = library.entry_mut(component) {
                *entry.state_machine_mut() = machine;
            }
        }
        if reader.expect_end().is_err() {
            if reader.u8()? != SECTION_DEFINITION_BINDINGS {
                return Err(ComponentDefinitionError::Malformed {
                    reason: "알 수 없는 component library 확장 절",
                });
            }
            let count = reader.count()?;
            for _ in 0..count {
                let component = ComponentRef::new(reader.id()?);
                let binding = BindingRecord::decode(reader.bytes()?).map_err(|_| {
                    ComponentDefinitionError::Malformed {
                        reason: "정의 node binding bytes가 잘못되었습니다",
                    }
                })?;
                library.set_binding(component, binding)?;
            }
        }
        reader.expect_end()?;
        if library.encode() != bytes {
            return Err(ComponentDefinitionError::Malformed {
                reason: "component library가 canonical 순서가 아님",
            });
        }
        library.validate_loaded_slots()?;
        for entry in library.iter() {
            library.validate_properties(entry.definition().reference())?;
        }
        for entry in library.iter() {
            check_definition_overrides(&library, entry.definition().reference(), true)
                .map_err(ComponentDefinitionError::PropertyOverride)?;
        }
        library.validate_loaded_state_machines()?;
        Ok(library)
    }
}
