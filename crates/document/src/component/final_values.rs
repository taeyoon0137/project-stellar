//! 노드 최종 값 규칙 (ADR-0163).
//!
//! 저장 값 위에 얹는 값 층을 한 규칙으로 정합니다. 캔버스·render(scene 변환), PNG·SVG·web·native 내보내기, 조회, Detach,
//! 프리뷰가 모두 이 모듈의 함수로 값을 고르고, 반영하지 못한 값은 [`UnappliedValue`]로 같은 이유 code를 냅니다. 정의 값이나
//! 저장 값으로 조용히 그리지 않습니다.
//!
//! # 층
//!
//! - **scene node**: 저장 값 → View Variant 속성 patch → 살아 있는 Binding 값. Binding 평가가 실패하면(0으로 나누기 등)
//!   binding 값이 없는 것으로 보고 아래 층(Variant patch, 없으면 저장 값)을 쓰며 [`UnappliedReason::BindingFailed`]를
//!   남깁니다. Component Property처럼 선언 기본값이 있는 target이면 bindings 계층이 그 기본값을 binding 값으로 냅니다
//!   (orphan과 같은 규칙, ADR-0163 결정 3). 그때도 실패 진단은 남습니다.
//! - **인스턴스 안 정의 node**(가상 node): 정의 node 저장 값 → 그 node 속성에 연결된 Component Property의 인스턴스
//!   override. 연결([`PropertyLink`])은 owner가 컴포넌트이고 source가 Component Property 참조 하나인 binding입니다(ADR-0162
//!   결정 7). override가 없거나 IX.2.3 규칙(선언·공개·타입·직접 접근)을 어기면 정의 값 그대로입니다(희소 override, 아키텍처
//!   §15.1). 연결이 없는 override와 규칙을 어긴 override는 진단입니다. 연결이 아닌 정의 node binding(식 binding)은 아직
//!   평가하지 않아 정의 값으로 그리고 [`UnappliedReason::NotEvaluated`]로 알립니다.
//! - 두 층 묶음은 겹치지 않습니다. Variant patch와 scene Binding은 scene node만 가리키고(§16 "Nested Component 내부 변경은
//!   Property·Drilling·Slot만"), override는 정의 node만 가리킵니다.
//!
//! # 쓰기
//!
//! 값을 payload에 쓰는 일은 속성 registry([`ValueRegistry`], 구현은 commands의 속성 registry)가 합니다. 이 모듈은 어떤 값이
//! 어느 속성에 가는지만 정하고 registry 쓰기 경로를 다시 구현하지 않습니다(쓰기 경로가 둘이 되지 않게, ADR-0163 결정 2).
//! Scene values are resolved before layout. A linked override on a virtual definition root that supplies the
//! instance box still reports [`UnappliedReason::LayoutInput`]. Unsupported types report [`UnappliedReason::Unwritable`].
//!
//! # 경로가 쓰는 함수
//!
//! scene node(인스턴스 포함)는 [`apply_scene_values`], 인스턴스 안 node(가상 정의 node·Slot content)는
//! [`apply_expanded_values`], scene 인스턴스의 반영할 곳 없는 override는 [`instance_unapplied`] 하나씩입니다. scene 변환,
//! web 투영, 조회가 같은 함수를 불러 같은 값과 같은 진단을 냅니다(ADR-0163 결정 1·7).

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::hash::{Hash, Hasher};

use stellar_core_types::ids::StableId;
use stellar_core_types::order_key::OrderKey;
use stellar_core_types::property::{PropertyKey, PropertyPath};
use stellar_core_types::typed_value::TypedValue;
use stellar_expressions::ast::{NodePayload as ExprPayload, ReferenceTarget};

use super::definition::{ComponentEntry, ComponentPropertyId};
use super::expansion::{ExpandedNode, ExpandedNodeId, ExpansionError, InstanceExpansion};
use super::instance::{ComponentInstancePayload, OverrideKey};
use super::override_rules::check_override;
use crate::binding_record::{BindingOwner, BindingRecord};
use crate::records::{NodePayload, NodeRecord};

/// 정의 node 속성과 공개 Component Property의 연결: 이 정의 node의 `key` 속성 값이 Property `property`를 그대로
/// 씁니다(owner가 컴포넌트인 binding, ADR-0162 결정 7). 인스턴스 안 값 편집·Detach·scene·내보내기가 같은 연결을 씁니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PropertyLink {
    /// 정의 node.
    pub node: StableId,
    /// 속성.
    pub key: PropertyKey,
    /// 연결된 Component Property.
    pub property: ComponentPropertyId,
}

impl PropertyLink {
    /// 연결 binding record에서 읽습니다. owner가 컴포넌트이고, target이 key 하나(tail 없음)이고, source가 Component
    /// Property 참조 하나뿐인 binding만 연결입니다(그 밖은 식 binding이라 `None`).
    pub fn from_record(record: &BindingRecord) -> Option<PropertyLink> {
        if !matches!(record.owner, BindingOwner::Component(_)) || record.target.tail().is_some() {
            return None;
        }
        let [key] = record.target.keys() else {
            return None;
        };
        let root = record.source.node(record.source.root())?;
        let ExprPayload::Reference(ReferenceTarget::ComponentProperty(property)) = root.payload()
        else {
            return None;
        };
        Some(PropertyLink {
            node: record.target.root(),
            key: *key,
            property: ComponentPropertyId::new(*property),
        })
    }
}

/// 정의 node 속성 연결 모음(정의 node·Property 색인)과 연결이 아닌 정의 node binding.
///
/// 정의 tree node의 binding 가운데 연결([`PropertyLink`])이 아닌 것(식 binding: Property 값 계산, Context·토큰 읽기 등)은
/// 아직 평가하지 않습니다. 그 binding의 target은 인스턴스 안에서 정의 값으로 그리고 [`UnappliedReason::NotEvaluated`]로
/// 알립니다([`apply_expanded_values`], ADR-0163 결정 4). 조용히 정의 값으로 그리지 않습니다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PropertyLinks {
    by_node: BTreeMap<StableId, Vec<PropertyLink>>,
    by_property: BTreeMap<ComponentPropertyId, BTreeSet<StableId>>,
    /// 평가하지 않는 정의 node binding: 정의 node → (binding, target 속성) 목록(binding id 순).
    unevaluated: BTreeMap<StableId, Vec<(StableId, Option<PropertyKey>)>>,
}

impl PropertyLinks {
    /// 연결 목록으로 만듭니다(같은 연결은 하나).
    pub fn new(links: impl IntoIterator<Item = PropertyLink>) -> PropertyLinks {
        let mut out = PropertyLinks::default();
        for link in links {
            let list = out.by_node.entry(link.node).or_default();
            if !list.contains(&link) {
                list.push(link);
                list.sort();
            }
            out.by_property
                .entry(link.property)
                .or_default()
                .insert(link.node);
        }
        out
    }

    /// 컴포넌트 정의 binding record(owner가 컴포넌트)를 모읍니다. 연결([`PropertyLink::from_record`])은 연결로, 그 밖의 식
    /// binding은 평가하지 않는 binding([`Self::unevaluated`])으로 둡니다. owner가 node인 record(scene node binding)는 이
    /// 모음의 입력이 아니므로 넣지 않습니다.
    pub fn from_records<'a>(records: impl IntoIterator<Item = &'a BindingRecord>) -> PropertyLinks {
        let mut links = Vec::new();
        let mut unevaluated: BTreeMap<StableId, Vec<(StableId, Option<PropertyKey>)>> =
            BTreeMap::new();
        for record in records {
            if !matches!(record.owner, BindingOwner::Component(_)) {
                continue;
            }
            match PropertyLink::from_record(record) {
                Some(link) => links.push(link),
                None => unevaluated
                    .entry(record.target.root())
                    .or_default()
                    .push((record.id, record.target.keys().first().copied())),
            }
        }
        let mut out = PropertyLinks::new(links);
        for list in unevaluated.values_mut() {
            list.sort();
            list.dedup();
        }
        out.unevaluated = unevaluated;
        out
    }

    /// 연결도 평가하지 않는 정의 node binding도 없는지.
    pub fn is_empty(&self) -> bool {
        self.by_node.is_empty() && self.unevaluated.is_empty()
    }

    /// 정의 node의 평가하지 않는 binding(binding, target 속성; binding id 순).
    pub fn unevaluated(&self, node: StableId) -> &[(StableId, Option<PropertyKey>)] {
        self.unevaluated
            .get(&node)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// 정의 node의 연결(속성 순).
    pub fn for_node(&self, node: StableId) -> &[PropertyLink] {
        self.by_node.get(&node).map(Vec::as_slice).unwrap_or(&[])
    }

    /// 모든 연결(정의 node·속성 순).
    pub fn iter(&self) -> impl Iterator<Item = &PropertyLink> + '_ {
        self.by_node.values().flatten()
    }

    /// `entry` 정의 tree 안에 `property`를 쓰는 연결이 있는지.
    fn links_property(&self, entry: &ComponentEntry, property: ComponentPropertyId) -> bool {
        self.by_property
            .get(&property)
            .is_some_and(|nodes| nodes.iter().any(|node| entry.tree().contains(*node)))
    }
}

/// 값 출처.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ValueSource {
    /// The value stored on the node itself.
    Stored,
    /// View Variant 속성 patch.
    Variant,
    /// 인스턴스 Property override(연결된 정의 node 속성).
    Override {
        /// override를 가진 인스턴스(scene 인스턴스 또는 정의 tree 안 nested 인스턴스).
        instance: StableId,
        /// override한 Property.
        property: ComponentPropertyId,
    },
    /// 살아 있는 Binding.
    Binding {
        /// binding.
        binding: StableId,
    },
}

/// node 속성 하나에 얹는 값.
#[derive(Debug, Clone, PartialEq)]
pub struct ValuePatch {
    /// 속성.
    pub key: PropertyKey,
    /// 값.
    pub value: TypedValue,
    /// 출처.
    pub source: ValueSource,
}

/// 반영하지 못한 이유.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UnappliedReason {
    /// override한 Property를 쓰는 정의 node 속성 연결이 없습니다.
    Unlinked,
    /// override가 IX.2.3 규칙(선언·공개·타입·직접 접근)을 어깁니다.
    InvalidOverride,
    /// 속성 registry가 이 값을 이 node 속성에 쓰지 못합니다(속성 없음·타입·범위·값 없음).
    Unwritable,
    /// 경로가 속성 하나(key 하나, tail 없음)가 아닙니다.
    NestedPath,
    /// layout이 읽는 속성인데 layout 계산 전 반영을 아직 잇지 않았습니다.
    LayoutInput,
    /// Binding 평가가 실패해 binding 없는 값으로 그렸습니다.
    BindingFailed,
    /// 호출자가 Binding을 평가하지 않아(Binding 결과 입력 없음) binding 없는 값으로 그렸습니다.
    NotEvaluated,
}

impl UnappliedReason {
    /// 안정 code(CLI·MCP·내보내기 진단).
    pub const fn code(self) -> &'static str {
        match self {
            UnappliedReason::Unlinked => "unlinked-override",
            UnappliedReason::InvalidOverride => "invalid-override",
            UnappliedReason::Unwritable => "unwritable-value",
            UnappliedReason::NestedPath => "unsupported-value-path",
            UnappliedReason::LayoutInput => "layout-input-value",
            UnappliedReason::BindingFailed => "binding-evaluation-failed",
            UnappliedReason::NotEvaluated => "binding-not-evaluated",
        }
    }
}

/// 반영하지 못한 값 하나(진단).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UnappliedValue {
    /// 값을 받을 scene node. 인스턴스 안 정의 node 값이면 바깥 scene 인스턴스입니다.
    pub node: StableId,
    /// 인스턴스 안 정의 node(scene node 값이면 `None`).
    pub definition: Option<StableId>,
    /// 속성(override 자체가 대상이 없으면 `None`).
    pub key: Option<PropertyKey>,
    /// 값 출처.
    pub source: ValueSource,
    /// 이유.
    pub reason: UnappliedReason,
    /// 원인 설명(평가 오류 문장 등, 없으면 빈 문자열).
    pub detail: String,
}

impl fmt::Display for UnappliedValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "node {}", self.node)?;
        if let Some(definition) = self.definition {
            write!(f, " 정의 node {definition}")?;
        }
        if let Some(key) = self.key {
            write!(f, " 속성 0x{:04X}", key.0)?;
        }
        let source = match self.source {
            ValueSource::Stored => "저장 값".to_string(),
            ValueSource::Variant => "View Variant 값".to_string(),
            ValueSource::Override { instance, property } => format!(
                "인스턴스 {instance}의 Property {} override",
                property.stable_id()
            ),
            ValueSource::Binding { binding } => format!("binding {binding} 값"),
        };
        let reason = match self.reason {
            UnappliedReason::Unlinked => {
                "이 Property를 쓰는 정의 node 속성 연결이 없어 반영하지 못했습니다"
            }
            UnappliedReason::InvalidOverride => {
                "override가 Property 규칙(선언·공개·타입)을 어겨 반영하지 않았습니다"
            }
            UnappliedReason::Unwritable => "속성에 쓸 수 없는 값이라 반영하지 못했습니다",
            UnappliedReason::NestedPath => "속성 하나가 아닌 경로라 반영하지 못했습니다",
            UnappliedReason::LayoutInput => "layout이 읽는 속성이라 아직 반영하지 않습니다",
            UnappliedReason::BindingFailed => {
                "binding 평가가 실패해 binding 없는 값으로 그렸습니다"
            }
            UnappliedReason::NotEvaluated => {
                "binding을 평가하지 않아 binding 없는 값으로 그렸습니다"
            }
        };
        write!(f, ": {source}: {reason}")?;
        if !self.detail.is_empty() {
            write!(f, " ({})", self.detail)?;
        }
        Ok(())
    }
}

/// 속성 registry: 값 쓰기·읽기와 layout 입력 판정. 구현은 commands 속성 registry(`SetProperty`와 같은 쓰기 경로)입니다.
pub trait ValueRegistry {
    /// `record`의 `key` 속성에 `value`를 씁니다. 쓸 수 없으면 `false`이고 record는 그대로입니다.
    fn write(&self, record: &mut NodeRecord, key: PropertyKey, value: &TypedValue) -> bool;
    /// `key` 속성이 layout 입력인지(값이 바뀌면 layout을 다시 계산해야 하는지).
    fn layout_input(&self, payload: &NodePayload, key: PropertyKey) -> bool;
    /// `record`의 `key` 속성 저장 값(registry에 없거나 값으로 바꿀 수 없으면 `None`).
    fn read(&self, record: &NodeRecord, key: PropertyKey) -> Option<TypedValue>;
}

/// 속성 경로의 저장 값(binding 평가의 source 값·실패 대체 값). 호출자가 문서와 registry로 구현합니다.
pub trait BaseValues {
    /// `path`의 저장 값. 모르면 `None`.
    fn base_value(&self, path: &PropertyPath) -> Option<TypedValue>;
}

/// Binding 하나의 평가 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct BindingOutcome {
    /// binding.
    pub binding: StableId,
    /// binding 값. `None`이면 binding 값이 없습니다(평가 실패 → 아래 층 값). `Some(None)`은 nullable 값 없음(null)입니다.
    pub value: Option<Option<TypedValue>>,
    /// 평가 실패 문장(대체 값을 쓴 경우 포함). 성공이면 `None`.
    pub failure: Option<String>,
}

/// scene node 속성 Binding 평가 결과(target 경로 → 결과). bindings 계층이 만듭니다.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BindingValues {
    outcomes: BTreeMap<PropertyPath, BindingOutcome>,
}

impl BindingValues {
    /// 빈 결과.
    pub fn new() -> BindingValues {
        BindingValues::default()
    }

    /// target의 결과를 넣습니다(같은 target이면 바꿈).
    pub fn insert(&mut self, target: PropertyPath, outcome: BindingOutcome) {
        self.outcomes.insert(target, outcome);
    }

    /// target의 결과.
    pub fn get(&self, target: &PropertyPath) -> Option<&BindingOutcome> {
        self.outcomes.get(target)
    }

    /// 모든 결과(target 순).
    pub fn iter(&self) -> impl Iterator<Item = (&PropertyPath, &BindingOutcome)> + '_ {
        self.outcomes.iter()
    }

    /// 결과 수.
    pub fn len(&self) -> usize {
        self.outcomes.len()
    }

    /// 비었는지.
    pub fn is_empty(&self) -> bool {
        self.outcomes.is_empty()
    }

    /// 평가 실패한 결과(target 순).
    pub fn failures(&self) -> impl Iterator<Item = (&PropertyPath, &BindingOutcome)> + '_ {
        self.outcomes.iter().filter(|(_, o)| o.failure.is_some())
    }
}

/// 최종 값 입력: 평가한 Binding 결과와 정의 node 속성 연결. 연결이 없으면 override는 반영할 곳이 없습니다(진단).
#[derive(Debug, Clone, Copy, Default)]
pub struct ValueInputs<'a> {
    /// scene node 속성 Binding 결과. `None`이면 호출자가 Binding을 평가하지 않은 것입니다. 그때 문서에 저장된 scene node
    /// binding의 target은 binding 없는 값으로 그리고 [`UnappliedReason::NotEvaluated`]로 알립니다(조용히 저장 값으로
    /// 그리지 않음). 평가했는데 binding이 없으면 빈 결과(`Some`)를 넘깁니다.
    pub bindings: Option<&'a BindingValues>,
    /// 정의 node 속성 연결과 평가하지 않는 정의 node binding([`PropertyLinks::from_records`]).
    pub links: Option<&'a PropertyLinks>,
}

/// 한 속성 경로의 Variant 값과 Binding 결과를 합칩니다(scene node 층 규칙). 값이 없으면 `None`(저장 값)입니다. 결과의
/// 값 `None`은 nullable binding의 null입니다.
pub fn combine(
    variant: Option<&TypedValue>,
    binding: Option<&BindingOutcome>,
) -> Option<(Option<TypedValue>, ValueSource)> {
    if let Some(outcome) = binding {
        if let Some(value) = &outcome.value {
            return Some((
                value.clone(),
                ValueSource::Binding {
                    binding: outcome.binding,
                },
            ));
        }
    }
    variant.map(|value| (Some(value.clone()), ValueSource::Variant))
}

/// 속성 경로 → 최종 값 표(프리뷰 값 표). Variant patch와 Binding 결과를 [`combine`]으로 합치고, 둘 다 없는 경로는 넣지
/// 않습니다(저장 값). `include`가 `false`인 node의 경로는 넣지 않습니다.
pub fn value_table<'v>(
    variant: impl IntoIterator<Item = (&'v PropertyPath, &'v TypedValue)>,
    bindings: &BindingValues,
    include: impl Fn(StableId) -> bool,
) -> BTreeMap<PropertyPath, Option<TypedValue>> {
    let variant: BTreeMap<&PropertyPath, &TypedValue> = variant
        .into_iter()
        .filter(|(path, _)| include(path.root()))
        .collect();
    let mut paths: BTreeSet<&PropertyPath> = variant.keys().copied().collect();
    paths.extend(
        bindings
            .iter()
            .map(|(path, _)| path)
            .filter(|p| include(p.root())),
    );
    paths
        .into_iter()
        .filter_map(|path| {
            combine(variant.get(path).copied(), bindings.get(path))
                .map(|(value, _)| (path.clone(), value))
        })
        .collect()
}

/// scene node 하나의 값 층 결과.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodeValues {
    /// 얹을 값(속성 순).
    pub patches: Vec<ValuePatch>,
    /// 값이 정해지기 전에 반영하지 못한 값(경로·실패).
    pub unapplied: Vec<UnappliedValue>,
}

impl NodeValues {
    /// 얹을 값도 진단도 없는지.
    pub fn is_empty(&self) -> bool {
        self.patches.is_empty() && self.unapplied.is_empty()
    }

    fn mark(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        for patch in &self.patches {
            patch.key.hash(&mut hasher);
            patch.value.to_bytes().hash(&mut hasher);
            patch.source.hash(&mut hasher);
        }
        self.unapplied.hash(&mut hasher);
        hasher.finish()
    }
}

/// scene node별 값 층 색인. View Variant 속성 patch와 Binding 결과를 한 번 훑어 만들고, 변환은 node마다 찾아 씁니다.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SceneValueIndex {
    nodes: HashMap<StableId, NodeValues>,
}

impl SceneValueIndex {
    /// 색인을 만듭니다. `visible_key`가 있으면 key가 그것 하나인 Variant patch는 넣지 않습니다(scene은 표시 여부를 layout과
    /// 함께 따로 반영합니다). `unevaluated`는 호출자가 평가하지 않은 binding(id, target)이고 그 target node에
    /// [`UnappliedReason::NotEvaluated`]를 남깁니다(Binding 결과가 없을 때만 넘김, [`ValueInputs::bindings`]).
    pub fn build<'v, 'u>(
        variant: impl IntoIterator<Item = (&'v PropertyPath, &'v TypedValue)>,
        bindings: Option<&BindingValues>,
        unevaluated: impl IntoIterator<Item = (StableId, &'u PropertyPath)>,
        visible_key: Option<PropertyKey>,
    ) -> SceneValueIndex {
        let mut variant_by_path: BTreeMap<&PropertyPath, &TypedValue> = BTreeMap::new();
        for (path, value) in variant {
            if visible_key.is_some_and(|key| path.keys() == [key] && path.tail().is_none()) {
                continue;
            }
            variant_by_path.insert(path, value);
        }
        let empty = BindingValues::new();
        let bindings = bindings.unwrap_or(&empty);
        let mut paths: BTreeSet<&PropertyPath> = variant_by_path.keys().copied().collect();
        paths.extend(bindings.iter().map(|(path, _)| path));
        let mut nodes: HashMap<StableId, NodeValues> = HashMap::new();
        for path in paths {
            let variant = variant_by_path.get(path).copied();
            let binding = bindings.get(path);
            let node = path.root();
            let entry = nodes.entry(node).or_default();
            if let Some(outcome) = binding {
                if let Some(failure) = &outcome.failure {
                    entry.unapplied.push(UnappliedValue {
                        node,
                        definition: None,
                        key: path.keys().first().copied(),
                        source: ValueSource::Binding {
                            binding: outcome.binding,
                        },
                        reason: UnappliedReason::BindingFailed,
                        detail: failure.clone(),
                    });
                }
            }
            let Some((value, source)) = combine(variant, binding) else {
                continue;
            };
            let single = match (path.keys(), path.tail()) {
                ([key], None) => Some(*key),
                _ => None,
            };
            match (single, value) {
                (Some(key), Some(value)) => entry.patches.push(ValuePatch { key, value, source }),
                (Some(key), None) => entry.unapplied.push(UnappliedValue {
                    node,
                    definition: None,
                    key: Some(key),
                    source,
                    reason: UnappliedReason::Unwritable,
                    detail: "값 없음(null)".to_string(),
                }),
                (None, _) => entry.unapplied.push(UnappliedValue {
                    node,
                    definition: None,
                    key: path.keys().first().copied(),
                    source,
                    reason: UnappliedReason::NestedPath,
                    detail: String::new(),
                }),
            }
        }
        for (binding, target) in unevaluated {
            let node = target.root();
            nodes
                .entry(node)
                .or_default()
                .unapplied
                .push(UnappliedValue {
                    node,
                    definition: None,
                    key: target.keys().first().copied(),
                    source: ValueSource::Binding { binding },
                    reason: UnappliedReason::NotEvaluated,
                    detail: String::new(),
                });
        }
        nodes.retain(|_, values| !values.is_empty());
        SceneValueIndex { nodes }
    }

    /// Refresh successful, direct bindings on otherwise unchanged nodes.
    /// The caller supplies the outcomes used to build this index. Validate
    /// the whole delta before writing, so new targets, diagnostics and
    /// layered properties can still take the full resolution path.
    pub fn refresh_bindings(
        &mut self,
        previous: &mut BindingValues,
        next: &BindingValues,
    ) -> Option<Vec<(StableId, u64)>> {
        if previous.len() != next.len() {
            return None;
        }
        let mut changes = Vec::new();
        for ((old_path, old), (path, new)) in previous.iter().zip(next.iter()) {
            if old_path != path {
                return None;
            }
            if old == new {
                continue;
            }
            let node = self.node(path.root())?;
            let [patch] = node.patches.as_slice() else {
                return None;
            };
            let Some(Some(value)) = &new.value else {
                return None;
            };
            if path.keys() != [patch.key]
                || path.tail().is_some()
                || old.binding != new.binding
                || old.failure.is_some()
                || new.failure.is_some()
                || !node.unapplied.is_empty()
                || patch.source
                    != (ValueSource::Binding {
                        binding: new.binding,
                    })
                || old.value.as_ref()?.as_ref()? != &patch.value
            {
                return None;
            }
            changes.push((path, value));
        }
        let mut updated = Vec::with_capacity(changes.len());
        for (path, value) in changes {
            let node = self.nodes.get_mut(&path.root()).expect("validated binding");
            node.patches[0].value = value.clone();
            previous
                .outcomes
                .get_mut(path)
                .expect("existing outcome")
                .value = Some(Some(value.clone()));
            updated.push((path.root(), node.mark()));
        }
        Some(updated)
    }

    /// node의 값 층(없으면 `None`).
    pub fn node(&self, node: StableId) -> Option<&NodeValues> {
        self.nodes.get(&node)
    }

    /// 값 층이 있는 node 수.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// 비었는지.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// node별 값 층 지문. 두 지문 표가 다른 node만 다시 변환하면 됩니다(scene 증분 편집).
    pub fn marks(&self) -> HashMap<StableId, u64> {
        self.nodes
            .iter()
            .map(|(node, values)| (*node, values.mark()))
            .collect()
    }
}

/// 두 지문 표에서 값 층이 바뀐 node(StableId 순).
pub fn changed_marks(
    before: &HashMap<StableId, u64>,
    after: &HashMap<StableId, u64>,
) -> Vec<StableId> {
    let mut out: BTreeSet<StableId> = BTreeSet::new();
    for (node, mark) in after {
        if before.get(node) != Some(mark) {
            out.insert(*node);
        }
    }
    for node in before.keys() {
        if !after.contains_key(node) {
            out.insert(*node);
        }
    }
    out.into_iter().collect()
}

/// 인스턴스 override 가운데 규칙을 지키는 직접 override와 그 값을 받는 정의 node 연결(정의 node·속성 순).
pub fn linked_overrides(
    entry: &ComponentEntry,
    instance: StableId,
    payload: &ComponentInstancePayload,
    links: &PropertyLinks,
) -> Vec<(PropertyLink, TypedValue)> {
    let mut out = Vec::new();
    for (key, value) in payload.property_overrides() {
        if check_override(entry, instance, key, value).is_err() {
            continue;
        }
        let property = key.property();
        let Some(nodes) = links.by_property.get(&property) else {
            continue;
        };
        for node in nodes.iter().filter(|node| entry.tree().contains(**node)) {
            for link in links.for_node(*node) {
                if link.property == property {
                    out.push((*link, value.clone()));
                }
            }
        }
    }
    out.sort_by_key(|(link, _)| *link);
    out
}

/// 인스턴스의 정의 node 하나에 얹는 override 값(속성 순).
pub fn definition_patches(
    entry: &ComponentEntry,
    instance: StableId,
    payload: &ComponentInstancePayload,
    node: StableId,
    links: &PropertyLinks,
) -> Vec<ValuePatch> {
    links
        .for_node(node)
        .iter()
        .filter_map(|link| {
            let key = OverrideKey::direct(link.property);
            let value = payload.property_override(&key)?;
            check_override(entry, instance, &key, value).ok()?;
            Some(ValuePatch {
                key: link.key,
                value: value.clone(),
                source: ValueSource::Override {
                    instance,
                    property: link.property,
                },
            })
        })
        .collect()
}

/// 인스턴스 override 가운데 반영할 곳이 없는 것: 규칙을 어긴 override와 연결이 없는 override(override key 순).
/// `scene`은 진단을 받을 scene node(바깥 scene 인스턴스)입니다.
pub fn instance_unapplied(
    entry: &ComponentEntry,
    instance: StableId,
    payload: &ComponentInstancePayload,
    links: &PropertyLinks,
    scene: StableId,
) -> Vec<UnappliedValue> {
    let definition = (scene != instance).then_some(instance);
    payload
        .property_overrides()
        .filter_map(|(key, value)| {
            let source = ValueSource::Override {
                instance,
                property: key.property(),
            };
            let (reason, detail) = match check_override(entry, instance, key, value) {
                Err(error) => (UnappliedReason::InvalidOverride, error.to_string()),
                Ok(()) if !links.links_property(entry, key.property()) => {
                    (UnappliedReason::Unlinked, String::new())
                }
                Ok(()) => return None,
            };
            Some(UnappliedValue {
                node: scene,
                definition,
                key: None,
                source,
                reason,
                detail,
            })
        })
        .collect()
}

/// expansion 안 가상 정의 node에 얹는 override 값(chain 마지막 인스턴스의 override). 소유 scene node는 scene 층을 쓰므로
/// 빈 목록입니다.
pub fn virtual_patches(
    expansion: &InstanceExpansion<'_>,
    id: &ExpandedNodeId,
    links: &PropertyLinks,
) -> Result<Vec<ValuePatch>, ExpansionError> {
    let ExpandedNodeId::Virtual { instances, source } = id else {
        return Ok(Vec::new());
    };
    if links.for_node(*source).is_empty() {
        return Ok(Vec::new());
    }
    let entry = expansion.resolve_chain(instances)?;
    let payload = expansion.chain_payload(instances)?;
    let instance = *instances.last().unwrap_or(&expansion.instance());
    Ok(definition_patches(
        entry, instance, &payload, *source, links,
    ))
}

/// 정의 tree 안 nested 인스턴스 node(가상 node)의 반영하지 못한 override. 그 node가 인스턴스가 아니면 빈 목록입니다.
pub fn nested_instance_unapplied(
    expansion: &InstanceExpansion<'_>,
    instances: &[StableId],
    nested: StableId,
    links: &PropertyLinks,
) -> Result<Vec<UnappliedValue>, ExpansionError> {
    let owner = expansion.resolve_chain(instances)?;
    let payload = expansion.nested_payload(owner, nested)?;
    let Some(entry) = expansion.library().get(payload.component()) else {
        return Ok(Vec::new());
    };
    Ok(instance_unapplied(
        entry,
        nested,
        &payload,
        links,
        expansion.instance(),
    ))
}

/// node 하나에 값을 얹은 결과.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AppliedValues {
    /// record에 쓴 값(입력 순).
    pub applied: Vec<ValuePatch>,
    /// 반영하지 못한 값.
    pub unapplied: Vec<UnappliedValue>,
}

/// Resolve a scene node, including content owned by an instance. Layout, projection, rendering and queries
/// read the same record. The registry validates every patch, including visibility, dimensions and text.
pub fn apply_scene_values(
    record: &mut NodeRecord,
    values: Option<&NodeValues>,
    registry: &dyn ValueRegistry,
) -> AppliedValues {
    let Some(values) = values else {
        return AppliedValues::default();
    };
    let (applied, refused) = write_patches(record, &values.patches, registry, false);
    let mut unapplied = values.unapplied.clone();
    unapplied.extend(refused_values(record.id, None, refused));
    AppliedValues { applied, unapplied }
}

/// layout이 펼친 node `id`의 값을 읽는지: scene 인스턴스가 배치하는 정의 root(인스턴스 상자)와 인스턴스 소유 scene
/// node(Slot content)입니다. 그 밖의 정의 node는 인스턴스 상자 안에서 정의 좌표로 놓이므로 layout이 읽지 않습니다.
pub fn layout_reads(expansion: &InstanceExpansion<'_>, id: &ExpandedNodeId) -> bool {
    match id {
        ExpandedNodeId::Owned(_) => true,
        ExpandedNodeId::Virtual { instances, source } => {
            instances.as_slice() == [expansion.instance()]
                && *source == expansion.entry().definition().root.id()
        }
    }
}

/// 펼친 node의 값 record(부모·순서·이름 없음). id는 가상 node면 정의 node, 소유 node면 그 scene node입니다.
pub fn expanded_record(node: &ExpandedNode<'_>, payload: NodePayload) -> NodeRecord {
    let id = match node.id() {
        ExpandedNodeId::Virtual { source, .. } => *source,
        ExpandedNodeId::Owned(id) => *id,
    };
    NodeRecord {
        id,
        parent: None,
        order_key: OrderKey::between(None, None),
        visible: node.visible(),
        locked: node.locked(),
        display_name: String::new(),
        payload,
    }
}

/// 펼친 인스턴스 안 node 하나(가상 정의 node·인스턴스 소유 scene node)의 최종 값을 `record`에 얹습니다. scene 변환, web
/// 투영, 조회가 이 함수 하나로 인스턴스 안 값을 정합니다(ADR-0163 결정 1).
///
/// - 가상 정의 node: chain 마지막 인스턴스의 연결된 override([`virtual_patches`]). 정의 tree 안 nested 인스턴스면 그
///   override가 반영될 곳도 확인합니다([`nested_instance_unapplied`]). 연결이 아닌 정의 node binding은 평가하지 않고
///   [`UnappliedReason::NotEvaluated`]로 알립니다([`PropertyLinks::unevaluated`]).
/// - 인스턴스 소유 scene node(Slot content): scene 값 층([`apply_scene_values`]).
/// - Layout inputs on the virtual root stay pending while the instance box uses the definition size.
///
/// 가상 node 진단의 `node`는 바깥 scene 인스턴스, `definition`은 정의 node(nested override면 nested 인스턴스)입니다.
pub fn apply_expanded_values(
    expansion: &InstanceExpansion<'_>,
    id: &ExpandedNodeId,
    record: &mut NodeRecord,
    links: &PropertyLinks,
    scene: Option<&SceneValueIndex>,
    registry: &dyn ValueRegistry,
) -> AppliedValues {
    let (instances, source) = match id {
        ExpandedNodeId::Owned(owned) => {
            return apply_scene_values(record, scene.and_then(|s| s.node(*owned)), registry);
        }
        ExpandedNodeId::Virtual { instances, source } => (instances, source),
    };
    let mut unapplied = if matches!(record.payload, NodePayload::ComponentInstance(_)) {
        nested_instance_unapplied(expansion, instances, *source, links).unwrap_or_default()
    } else {
        Vec::new()
    };
    // 연결이 아닌 정의 node binding은 아직 평가하지 않습니다(정의 값으로 그리고 알림, ADR-0163 결정 4).
    unapplied.extend(
        links
            .unevaluated(*source)
            .iter()
            .map(|(binding, key)| UnappliedValue {
                node: expansion.instance(),
                definition: Some(*source),
                key: *key,
                source: ValueSource::Binding { binding: *binding },
                reason: UnappliedReason::NotEvaluated,
                detail: "컴포넌트 정의 node binding".to_string(),
            }),
    );
    let patches = virtual_patches(expansion, id, links).unwrap_or_default();
    let (applied, refused) = write_patches(record, &patches, registry, layout_reads(expansion, id));
    unapplied.extend(refused_values(expansion.instance(), Some(*source), refused));
    AppliedValues { applied, unapplied }
}

/// [`apply_expanded_values`]가 얹거나 알릴 것이 있는지(record를 만들기 전에 보는 판정). `kind`는 그 node 종류입니다.
/// 거짓이면 [`apply_expanded_values`]는 빈 결과입니다.
pub fn has_expanded_values(
    id: &ExpandedNodeId,
    kind: crate::node_kind::NodeKind,
    links: &PropertyLinks,
    scene: Option<&SceneValueIndex>,
) -> bool {
    match id {
        ExpandedNodeId::Owned(owned) => scene.is_some_and(|s| s.node(*owned).is_some()),
        ExpandedNodeId::Virtual { source, .. } => {
            kind == crate::node_kind::NodeKind::ComponentInstance
                || !links.for_node(*source).is_empty()
                || !links.unevaluated(*source).is_empty()
        }
    }
}

/// 값을 record에 씁니다. 쓰지 못한 값은 이유와 함께 돌려줍니다(record는 그 값만 그대로). `layout_read`이면 layout 입력
/// 속성은 쓰지 않고 [`UnappliedReason::LayoutInput`]입니다.
pub fn apply_patches(
    record: &mut NodeRecord,
    patches: &[ValuePatch],
    registry: &dyn ValueRegistry,
    layout_read: bool,
) -> Vec<(ValuePatch, UnappliedReason)> {
    write_patches(record, patches, registry, layout_read).1
}

/// [`apply_patches`]에 쓴 값 목록을 더한 것.
fn write_patches(
    record: &mut NodeRecord,
    patches: &[ValuePatch],
    registry: &dyn ValueRegistry,
    layout_read: bool,
) -> (Vec<ValuePatch>, Vec<(ValuePatch, UnappliedReason)>) {
    let mut applied = Vec::new();
    let mut refused = Vec::new();
    for patch in patches {
        if layout_read && registry.layout_input(&record.payload, patch.key) {
            refused.push((patch.clone(), UnappliedReason::LayoutInput));
        } else if registry.write(record, patch.key, &patch.value) {
            applied.push(patch.clone());
        } else {
            refused.push((patch.clone(), UnappliedReason::Unwritable));
        }
    }
    (applied, refused)
}

/// 쓰지 못한 값을 진단으로 바꿉니다.
pub fn refused_values(
    node: StableId,
    definition: Option<StableId>,
    refused: Vec<(ValuePatch, UnappliedReason)>,
) -> Vec<UnappliedValue> {
    refused
        .into_iter()
        .map(|(patch, reason)| UnappliedValue {
            node,
            definition,
            key: Some(patch.key),
            source: patch.source,
            reason,
            detail: String::new(),
        })
        .collect()
}
