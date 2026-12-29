//! 문서 → 증분 scene source 변환 (XI.2.1, XI.2.4, XI.2.5, XII.10.30, ADR-0084 결정 2·3·5·7, ADR-0155).
//!
//! [`document_scene_source`]는 View root 아래 문서 node를 `crate::source::SceneSource`로 바꿉니다. node 종류별
//! 입력은 캔버스 행과 같은 함수([`super::frame_input`], [`super::shape::shape_source`], [`super::image::image_input`])로
//! 만듭니다. [`scene_edits`]·[`scene_invalidations`]는 command change set(VII.1.4)을 source 편집과 scene 무효화로
//! 바꿉니다. [`scene_edits`]는 입력이 바뀔 수 있는 node 하나씩만 다시 변환하므로 비용이 편집 범위에 비례합니다(문서
//! 크기·자손 수와 무관, ADR-0155 결정 2).
//!
//! # 규칙
//!
//! - 숨긴 node도 넣습니다(scene은 숨김을 `Visibility::Hidden`으로 남겨 표시 전환이 구조 변경이 되지 않음).
//! - 위치·크기는 [`layout::DocumentLayout`] 결과 하나로 정합니다(ADR-0125). 배치는 내보내기·조회와 같은 판정
//!   `commands::arrange::align::placement` 하나로 정합니다(ADR-0154 결정 1): 판정 `flow`(풀린 `position`이
//!   `static`·`relative`이고 흐름 컨테이너 flex·grid의 자식이거나 `position`을 명시함)와 `inset`(풀린 `position`이
//!   `absolute`이고 `position`이나 inset을 명시함)은 layout 결과 위치·크기로, `free`(그 밖, 흐름 컨테이너 자식이어도
//!   풀린 `position`이 `absolute`이고 명시가 없으면 여기)는 저장 transform·payload 크기로 그립니다
//!   ([`layout::PlacementRule`]). layout 결과가 없으면(입력·계산 실패) Layout 규칙 node는
//!   [`SkipReason::LayoutNotEvaluated`]로 뺍니다. Text는 layout content box 너비(풀린 `width`가 `max-content`면 줄바꿈
//!   없음)로 Text hook을 부릅니다.
//! - 옛 layout 정의 참조 Frame(`layout_mode`)은 subtree를 넣지 않습니다([`SkipReason::LayoutNotEvaluated`]). Path clip
//!   Frame과 modifier가 있는 Frame도 뺍니다.
//! - ComponentInstance는 문서에 복제하지 않고 expansion view(IX.2.2)의 가상 subtree를 펼칩니다. 인스턴스 key는
//!   Fragment(scene node 없음)이고 그 아래 정의 root의 가상 투영이 옵니다. 가상 node key는
//!   `SceneKey::virtual_node(인스턴스 chain, 정의 node)`, scene `source`는 바깥 인스턴스입니다(hit test는 인스턴스를
//!   고름). slot에 투영한 인스턴스 소유 node는 자기 StableId를 쓰고, 문서 node와 같은 규칙(modifier·Text hook·Boolean operand
//!   흡수·Variant 표시 patch)으로 그립니다. 자리는 저장 transform입니다(layout은 인스턴스 안을 계산하지 않음).
//! - View Variant(IX.7.6)는 해석한 override 묶음(`VariantOverrideSet`)을 받아 적용합니다. 표시 여부(`node_keys::VISIBLE`)
//!   patch는 layout과 함께 반영하고, 나머지 속성 patch는 노드 최종 값 규칙(`component::final_values`, ADR-0163)으로 node
//!   값에 얹습니다. 구조·slot patch와 반영하지 못한 속성 patch는 [`DocumentSceneSource::unapplied_variant_patches`]에
//!   셉니다(ADR-0084 결정 5, ADR-0163 결정 4).
//! - 노드 최종 값(ADR-0163): scene node는 저장 값 → Variant 속성 patch → Binding 값([`SceneSourceOptions::values`])이고,
//!   인스턴스 안 정의 node는 정의 값 → 연결된 Property override입니다. 쓰기는 commands 속성 registry
//!   ([`RegistryValues`])입니다. layout이 읽는 속성(scene node, 인스턴스 정의 root의 크기 등)은 아직 layout 전에 반영하지
//!   않습니다. 반영하지 못한 값이 있는 node는 그린 채 [`SkipReason::UnappliedValue`]로 기록하고, 자세한 목록은
//!   [`unapplied_values`]가 같은 변환으로 냅니다. 값 층이 바뀐 node는 [`scene_edits`]가 다시 변환합니다.
//! - Boolean modifier(XII.10.30)를 가진 Shape·Path는 결과 host입니다. host의 다른 modifier는 Boolean 항목을 뺀
//!   stack으로 평가합니다. operand node는 source에 넣지 않고(결과에 흡수), host local 좌표로 옮긴 geometry를 문서
//!   pre-order(OrderKey 순) 순서로 host에 둡니다. operand geometry는 scene node와 같은 값 층을 얹은 payload로 만들고,
//!   operand의 반영하지 못한 값은 host의 [`SkipReason::UnappliedValue`] 기록입니다(ADR-0163 결정 4). operand 값 층이
//!   바뀌면 [`scene_edits`]가 host를 다시 변환합니다. operand의 geometry 변경과 operand 조상의 변경은 host의 geometry
//!   dirty가 됩니다([`SceneDependents`]). host가 skip되어 결과를 남기지 못하면 operand는 흡수된 채 그리지 않고
//!   [`SkipReason::BooleanHostSkipped`]로 기록합니다(ADR-0084 결정 7).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::boolean::{BooleanOp as SceneBooleanOp, BooleanOperand};
use crate::bounds::Aabb;
use crate::builder::{FragmentInput, FrameInput, NodeInput, PathInput, StrokeInput, TextInput};
use crate::dirty::{InvalidationClasses, InvalidationOrigin, SceneDependents, SceneInvalidation};
use crate::geometry::{FillRule, PathGeometry};
use crate::incremental::ScenePreview;
use crate::source::{
    BooleanSource, SceneKey, SceneSource, SourceEdit, SourceError, SourceKind, SourceNode,
};
use crate::stack::Paint;
use stellar_commands::change::{node_keys, ChangeSet};
use stellar_commands::detach::RegistryValues;
use stellar_core_types::ids::StableId;
use stellar_core_types::order_key::OrderKey;
use stellar_core_types::property::PropertyPath;
use stellar_core_types::typed_value::TypedValue;
use stellar_core_types::value::{Rect, Size2, Transform2D, Vec2};
use stellar_document::binding_record::BindingOwner;
use stellar_document::component::definition::ComponentLibrary;
use stellar_document::component::expansion::{
    ExpandedNodeId, InstanceExpansion, SceneIndex, MAX_INSTANCE_NODES,
};
use stellar_document::component::final_values::{
    apply_expanded_values, apply_scene_values, changed_marks, expanded_record, has_expanded_values,
    instance_unapplied, BindingValues, PropertyLinks, SceneValueIndex, UnappliedReason,
    UnappliedValue, ValueInputs, ValueRegistry, ValueSource,
};
use stellar_document::component::instance::{
    frame_instance_transform, free_instance_size, placed_frame,
};
use stellar_document::component::variant_override::{
    RejectedSlots, SlotProjection, VariantOverrideSet,
};
use stellar_document::frame::{Clipping, FramePayload};
use stellar_document::model::DocumentModel;
use stellar_document::modifier::{BooleanOp, ModifierKind, ModifierPayload, ModifierStack};
use stellar_document::modifier_metadata::{InvalidationClass, InvalidationSet};
use stellar_document::path::WindingRule;
use stellar_document::records::{NodePayload, NodeRecord};
use stellar_document::shape::ShapeModifierStyle;
use stellar_document::text::TextPayload;

/// 문서 node payload → scene builder 입력.
pub mod inputs;

/// 문서 → layout 입력 → scene 배치 (ADR-0125).
pub mod layout;

mod resolved;
use resolved::LayoutValues;

/// 문서 효과 modifier → scene 합성 효과 (ADR-0116 결정 2).
pub mod effects;

use inputs::{frame_input, image_input, scene_command, shape_source, shape_style};
use layout::{DocumentLayout, LayoutInputs, Placed};
use stellar_layout::intrinsic::TextLayoutHook;

/// source에 넣지 않은 node의 이유.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SkipReason {
    /// layout Frame(`layout_mode`)이라 배치 결과 연결 전입니다.
    LayoutNotEvaluated,
    /// Path clip Frame.
    PathClip,
    /// 평가하지 않는 modifier stack.
    UnsupportedModifiers,
    /// text layout hook이 없거나 layout에 실패했습니다.
    Text,
    /// payload를 읽지 못했습니다.
    Payload,
    /// ComponentInstance expansion 실패(미해결·재귀·중첩 상한).
    Instance,
    /// 값이 scene 규칙을 벗어났습니다(비유한 등).
    InvalidValue,
    /// Boolean operand인데 결과를 그리는 host가 scene에 없습니다(host가 skip됨). operand는 결과에 흡수되므로 단독으로
    /// 그리지 않습니다(ADR-0084 결정 7).
    BooleanHostSkipped,
    /// node는 그렸지만 최종 값(인스턴스 override·Variant 속성 patch·Binding 값) 일부를 반영하지 못해 정의·저장 값으로
    /// 그렸습니다(ADR-0163). 이 기록의 node는 source에 있습니다([`SkipReason::drawn`]).
    UnappliedValue,
}

impl SkipReason {
    /// 안정 code(CLI·MCP 보고용).
    pub const fn code(self) -> &'static str {
        match self {
            SkipReason::LayoutNotEvaluated => "layout-not-evaluated",
            SkipReason::PathClip => "path-clip",
            SkipReason::UnsupportedModifiers => "unsupported-modifiers",
            SkipReason::Text => "text-layout-unavailable",
            SkipReason::Payload => "payload",
            SkipReason::Instance => "instance",
            SkipReason::InvalidValue => "invalid-value",
            SkipReason::BooleanHostSkipped => "boolean-host-skipped",
            SkipReason::UnappliedValue => "unapplied-value",
        }
    }

    /// 이 기록의 node가 source에 있는지(반영하지 못한 값만 있는 기록).
    pub const fn drawn(self) -> bool {
        matches!(self, SkipReason::UnappliedValue)
    }
}

/// Text node를 scene 입력으로 바꾸는 hook(글꼴·layout은 text 엔진이 맡음). 마지막 인자는 줄 너비(px)이고 `None`이면
/// 줄바꿈하지 않습니다(max-content).
pub type TextHook<'a> = dyn FnMut(StableId, &TextPayload, Option<&ModifierStack>, bool, Option<f32>) -> Option<TextInput>
    + 'a;

/// 변환 옵션.
#[derive(Default)]
pub struct SceneSourceOptions<'a> {
    /// ComponentInstance 정의 집합.
    pub library: Option<&'a ComponentLibrary>,
    /// Text hook.
    pub text: Option<&'a mut TextHook<'a>>,
    /// 해석한 View Variant override(IX.7.6).
    pub variant: Option<&'a VariantOverrideSet>,
    /// layout의 Text 줄바꿈 측정 hook(X.10.4). 없으면 Text hook이 낸 줄바꿈 없는 크기로 잽니다(ADR-0125).
    pub text_measure: Option<&'a dyn TextLayoutHook>,
    /// 노드 최종 값 입력(Binding 결과·정의 node 속성 연결, ADR-0163). 연결이 없으면 인스턴스 override는 반영할 곳이 없어
    /// 진단입니다. Binding 결과가 없으면(`bindings: None`) 문서의 scene node binding target은 저장 값으로 그리고
    /// 평가하지 않았다는 진단(`binding-not-evaluated`)을 남깁니다.
    pub values: ValueInputs<'a>,
}

/// 변환 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct DocumentSceneSource {
    /// scene source tree.
    pub source: SceneSource,
    /// 넣지 않은 node와 이유(StableId 순). [`SkipReason::UnappliedValue`] 기록은 그렸지만 값 일부를 반영하지 못한 node입니다.
    pub skipped: BTreeMap<SceneKey, SkipReason>,
    /// Boolean operand → host 목록(host StableId 순, 중복 없음).
    pub operand_hosts: BTreeMap<StableId, Vec<StableId>>,
    /// 적용하지 않은 View Variant patch 수(구조·slot patch와 반영하지 못한 속성 patch, ADR-0163 결정 4).
    pub unapplied_variant_patches: usize,
    /// View root.
    root: StableId,
    /// View root subtree의 문서 node(root 포함). Boolean operand가 View 안인지 판정하고, 옮긴 node가 View에 들어오거나
    /// 나갔는지 알아내는 데 씁니다. 삽입·삭제·이동 때 그 node만 고칩니다.
    members: HashSet<StableId>,
    /// Boolean operand의 조상 → 그 operand를 읽는 host(정렬·중복 없음). 조상 이동이 host를 dirty로 만드는 데
    /// 씁니다. dirty node마다 operand 전체를 훑지 않도록 조상 쪽으로 뒤집어 둡니다.
    ancestor_hosts: HashMap<StableId, Vec<StableId>>,
    /// skip 기록 key → 그 key에 기록을 쓴 변환의 node(자신, 펼친 instance, operand를 읽은 host)와 이유. 여러 host가
    /// 한 operand를 읽으면 host마다 기록을 쓰고, 전체 변환 순서(문서 pre-order)에서 마지막 node의 기록이 이깁니다. 그
    /// node를 다시 변환하거나 source에서 뺄 때 그 node의 기록만 빼고 남은 기록으로 다시 정합니다(skip 기록 전체를 훑지
    /// 않음, ADR-0155 결정 4).
    skip_writers: HashMap<SceneKey, Vec<(StableId, SkipReason)>>,
    /// [`Self::skip_writers`]의 역색인(node → 그 node가 기록을 쓴 key).
    owned_skips: HashMap<StableId, Vec<SceneKey>>,
    /// 마지막 변환에서 layout 상자를 읽지 않은 source node(배치 규칙이 Layout이 아님). layout 결과 상자만 바뀐 node 중
    /// 이 집합에 있는 node는 다시 변환하지 않습니다(ADR-0155 결정 3).
    layout_free: HashSet<StableId>,
    /// source에 있는 컨테이너(Frame·Fragment)를 마지막으로 변환할 때의 자식 배치 문맥([`ChildContext`]). 바뀐 컨테이너의
    /// 문맥이 이 값과 같으면 자식의 배치 규칙도 그대로이므로 자식을 다시 변환하지 않습니다(ADR-0155 결정 2).
    child_contexts: HashMap<StableId, ChildContext>,
    /// Final layout inputs retained across updates to the value index.
    resolved: LayoutValues,
    /// Effective Variant and binding visibility.
    variant_visible: HashMap<StableId, bool>,
    /// 마지막으로 반영한 최종 값 입력과 그 색인·지문·Variant 셈(ADR-0163 결정 4). 지문이 바뀐 node만 다시 변환합니다.
    values: ValueState,
    /// View root subtree의 layout 결과(ADR-0125).
    layout: DocumentLayout,
    /// 마지막 [`scene_edits`]의 작업량.
    last: SceneEditStats,
    /// 변환에 쓴 컴포넌트 정의 집합(debug build만). [`scene_edits`]는 같은 정의 집합을 받아야 합니다(계약 확인).
    #[cfg(debug_assertions)]
    library: Option<ComponentLibrary>,
}

/// [`scene_edits`] 한 번의 작업량(진단·시험용, ADR-0155 결정 2·3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SceneEditStats {
    /// 자기 입력을 다시 평가한 문서 node 수(skip된 node 포함, 인스턴스 가상 node 제외).
    pub converted: u64,
    /// 자기 입력은 그대로 두고 자식 목록만 다시 만든 node 수.
    pub relisted: u64,
    /// layout 결과 상자는 바뀌었지만 상자를 읽지 않아 다시 변환하지 않은 node 수.
    pub layout_free: u64,
    /// 전체를 다시 변환했는지(layout 전체 재계산 뒤).
    pub full: bool,
}

impl SceneDependents for DocumentSceneSource {
    fn reads_layout(&self, node: StableId) -> bool {
        !self.operand_hosts.is_empty() || !self.layout_free.contains(&node)
    }

    fn dependents_of(&self, node: StableId) -> Vec<StableId> {
        self.operand_hosts.get(&node).cloned().unwrap_or_default()
    }

    fn descendant_dependents(&self, node: StableId) -> Vec<StableId> {
        self.ancestor_hosts.get(&node).cloned().unwrap_or_default()
    }
}

impl DocumentSceneSource {
    /// View root.
    pub const fn root(&self) -> StableId {
        self.root
    }

    /// A failed Slot batch leaves every assignment on the affected instance intact.
    pub fn rejected_slots(&self) -> &[RejectedSlots] {
        self.values.slots.rejected()
    }

    /// layout 결과.
    pub const fn layout(&self) -> &DocumentLayout {
        &self.layout
    }

    /// 마지막 [`scene_edits`]의 작업량.
    pub const fn last_edit_stats(&self) -> SceneEditStats {
        self.last
    }

    /// layout을 처음부터 다시 계산합니다. 결과 상자는 증분 결과와 같으므로 source는 바꾸지 않습니다. 바뀐 상자는
    /// [`DocumentLayout::rect_changes`]에 남습니다. 증분 결과를 전체 계산과 대조하는 데 씁니다. 재생 runner의 cold
    /// 측정은 이 함수를 쓰지 않습니다(cold는 문서를 연 직후의 첫 상호작용, ADR-0170 결정 3).
    pub fn rebuild_layout<'a>(
        &mut self,
        model: &'a DocumentModel,
        mut options: SceneSourceOptions<'a>,
    ) -> BTreeSet<StableId> {
        let values = ValueState::new(model, &options, &self.members);
        let resolved = LayoutValues::new(model, &values);
        let mut visibility = variant_visibility(options.variant);
        visibility.extend(&resolved.visibility);
        let next = resolved_layout(
            model,
            self.root,
            &mut options,
            &self.operand_hosts,
            &visibility,
            &resolved,
            &mut HashMap::new(),
        );
        self.layout.replace(next)
    }

    /// source node의 world 경계(축 정렬). `preview`의 대체 입력이 있으면 그 값으로 셉니다. Fragment(ComponentInstance
    /// 포함)는 자식 경계의 합이고 자식이 없으면 `None`, 없는 key도 `None`입니다.
    pub fn world_bounds(&self, key: SceneKey, preview: Option<&ScenePreview>) -> Option<Aabb> {
        let kind_of = |key: SceneKey| -> Option<&SourceKind> {
            preview
                .and_then(|p| p.get(key))
                .or_else(|| self.source.get(key).map(|n| &n.kind))
        };
        let rect = match kind_of(key)? {
            SourceKind::Frame(input) => Rect::new(Vec2::ZERO, input.size),
            SourceKind::Shape(input) => input.layout_rect,
            SourceKind::Path(input) => input.layout_rect,
            SourceKind::Text(input) => Rect::new(Vec2::ZERO, input.size),
            SourceKind::Image(input) => Rect::new(Vec2::ZERO, input.size),
            // Fragment(문서 Fragment, ComponentInstance)는 자기 상자가 없어 자식 경계를 합칩니다. 인스턴스는 정의 root
            // 하나가 자식이라 그 상자(layout 결과 위치·크기)가 인스턴스 상자입니다(ADR-0134 결정 2). 인스턴스 상자
            // 크기는 정의 root의 명시 크기이고 흐름 컨테이너가 늘이지 않습니다(ADR-0154 결정 3).
            SourceKind::Fragment(_) => {
                let node = self.source.get(key)?;
                return node
                    .children
                    .iter()
                    .filter_map(|child| self.world_bounds(*child, preview))
                    .reduce(|a, b| a.union(&b));
            }
        };
        Aabb::from_rect(rect).transformed(&self.world_transform(key, preview)?)
    }

    /// source node의 local → world transform(Fragment는 항등). `preview`의 대체 입력이 있으면 그 값으로 셉니다.
    pub fn world_transform(
        &self,
        key: SceneKey,
        preview: Option<&ScenePreview>,
    ) -> Option<Transform2D> {
        let kind_of = |key: SceneKey| -> Option<&SourceKind> {
            preview
                .and_then(|p| p.get(key))
                .or_else(|| self.source.get(key).map(|n| &n.kind))
        };
        let mut world = kind_of(key)?
            .node_input()
            .map_or_else(Transform2D::identity, |input| input.transform);
        let mut current = self.source.parent(key);
        while let Some(parent) = current {
            if let Some(input) = kind_of(parent).and_then(SourceKind::node_input) {
                world = world.then(&input.transform).ok()?;
            }
            current = self.source.parent(parent);
        }
        Some(world)
    }

    /// 흐름 컨테이너 `container`의 layout 자식 순서를 `order`로 바꾼 preview(XII.10.24). 실제 layout으로 다시 배치해
    /// 상자가 바뀐 node의 대체 입력을 만듭니다. 문서·이 source는 바꾸지 않습니다.
    pub fn reorder_preview<'a>(
        &self,
        model: &'a DocumentModel,
        container: StableId,
        order: &[StableId],
        mut options: SceneSourceOptions<'a>,
    ) -> Result<FlowPreview, stellar_layout::error::LayoutError> {
        let layout =
            self.layout
                .reorder_resolved(container, order, options.text_measure, &self.resolved)?;
        let changed = self.layout.changed_boxes(&layout);
        let visibility = &self.variant_visible;
        let mut converter = Converter::new(
            model,
            &mut options,
            &layout,
            &self.operand_hosts,
            &self.members,
            visibility,
            &self.values,
            HashMap::new(),
        );
        let mut preview = ScenePreview::new();
        for id in &changed {
            let key = SceneKey::node(*id);
            let Some(current) = self.source.get(key) else {
                continue;
            };
            let kind = match converter.node(*id) {
                Some(Converted::Leaf(node)) => node.kind,
                Some(Converted::Container(kind)) => kind,
                Some(Converted::Instance(_)) | None => continue,
            };
            if kind != current.kind {
                preview.set(key, kind);
            }
        }
        Ok(FlowPreview {
            changed,
            preview,
            layout,
        })
    }

    /// `owner` 변환이 쓴 skip 기록을 뺍니다. 같은 key에 다른 node가 쓴 기록은 남고, 남은 기록으로 다시 정할 key를
    /// `dirty`에 넣습니다([`Self::settle_records`]).
    fn drop_owned(&mut self, owner: StableId, dirty: &mut Vec<SceneKey>) {
        let Some(keys) = self.owned_skips.remove(&owner) else {
            return;
        };
        for key in keys {
            if let Some(writers) = self.skip_writers.get_mut(&key) {
                writers.retain(|(writer, _)| *writer != owner);
                dirty.push(key);
            }
        }
    }

    /// 변환이 만든 skip 기록을 넣습니다. 한 node가 같은 key에 여러 번 쓰면 나중 기록이 이깁니다(전체 변환과 같은 규칙).
    fn absorb_records(
        &mut self,
        records: Vec<(SceneKey, SkipReason, StableId)>,
        dirty: &mut Vec<SceneKey>,
    ) {
        for (key, reason, owner) in records {
            let writers = self.skip_writers.entry(key).or_default();
            match writers.iter_mut().find(|(writer, _)| *writer == owner) {
                Some(entry) => entry.1 = reason,
                None => {
                    writers.push((owner, reason));
                    self.owned_skips.entry(owner).or_default().push(key);
                }
            }
            dirty.push(key);
        }
    }

    /// `dirty` key의 skip 기록을 남은 기록으로 정합니다. 기록을 쓴 node가 여럿이면 전체 변환 순서(문서 pre-order)에서
    /// 마지막 node의 기록이 이깁니다. 전체 변환은 node를 pre-order로 변환하며 나중 기록으로 덮어쓰기 때문입니다.
    fn settle_records(&mut self, model: &DocumentModel, mut dirty: Vec<SceneKey>) {
        dirty.sort_unstable();
        dirty.dedup();
        for key in dirty {
            let Some(writers) = self.skip_writers.get(&key) else {
                continue;
            };
            let reason = match writers.as_slice() {
                [] => None,
                [(_, reason)] => Some(*reason),
                many => many
                    .iter()
                    .max_by_key(|(writer, _)| document_path(model, *writer))
                    .map(|(_, reason)| *reason),
            };
            match reason {
                Some(reason) => {
                    self.skipped.insert(key, reason);
                }
                None => {
                    self.skip_writers.remove(&key);
                    self.skipped.remove(&key);
                }
            }
        }
    }

    /// 변환한 컨테이너의 자식 배치 문맥을 반영합니다(나중 값이 이김). 컨테이너가 아니게 된 node는 뺍니다.
    fn absorb_contexts(&mut self, contexts: Vec<(StableId, Option<ChildContext>)>) {
        for (id, context) in contexts {
            match context {
                Some(context) => {
                    self.child_contexts.insert(id, context);
                }
                None => {
                    self.child_contexts.remove(&id);
                }
            }
        }
    }

    /// 변환한 node의 layout 상자 의존 여부를 반영합니다(나중 값이 이김).
    fn absorb_free(&mut self, flags: Vec<(StableId, bool)>) {
        for (id, free) in flags {
            if free {
                self.layout_free.insert(id);
            } else {
                self.layout_free.remove(&id);
            }
        }
    }
}

/// 흐름 순서 preview 결과.
#[derive(Debug, Clone)]
pub struct FlowPreview {
    /// 상자가 바뀐 node.
    pub changed: BTreeSet<StableId>,
    /// `IncrementalScene::set_preview`에 넘길 대체 입력.
    pub preview: ScenePreview,
    /// preview layout 결과.
    pub layout: DocumentLayout,
}

/// node 하나의 변환 결과(자식 목록은 호출자가 만듭니다).
enum Converted {
    /// 자식이 없는 node(Shape·Path·Text·Image).
    Leaf(SourceNode),
    /// 자식을 가질 수 있는 node(Frame·Fragment)의 자기 입력.
    Container(SourceKind),
    /// ComponentInstance: 인스턴스 key(Fragment)와 가상 subtree 전체(마지막이 인스턴스 key).
    Instance(Vec<(SceneKey, SourceNode)>),
}

/// 변환 상태.
struct Converter<'a, 'o> {
    model: &'a DocumentModel,
    options: &'o mut SceneSourceOptions<'a>,
    /// layout 결과.
    layout: &'o DocumentLayout,
    /// layout 측정에서 만든 줄바꿈 없는 Text 입력(같은 너비로 그리면 다시 씀).
    measured: HashMap<StableId, TextInput>,
    /// Boolean operand → host.
    operand_hosts: &'o BTreeMap<StableId, Vec<StableId>>,
    /// View root subtree의 문서 node.
    members: &'o HashSet<StableId>,
    /// variant 표시 여부 patch.
    visibility: &'o HashMap<StableId, bool>,
    /// 만든 skip 기록(key, 이유, 기록을 만든 변환의 node).
    skipped: Vec<(SceneKey, SkipReason, StableId)>,
    /// 변환한 문서 node가 layout 상자를 읽지 않는지(나중 값이 이김).
    free: Vec<(StableId, bool)>,
    /// 변환한 문서 node의 자식 배치 문맥(source에 넣은 컨테이너만 `Some`, 나중 값이 이김).
    contexts: Vec<(StableId, Option<ChildContext>)>,
    /// 자기 입력을 평가한 문서 node 수.
    converted: u64,
    /// scene node 최종 값 층(Variant 속성 patch·Binding 값)과 정의 node 속성 연결(ADR-0163).
    values: &'o ValueState,
    /// 변환 중인 scene node의 반영하지 못한 값(그 node를 source에 넣으면 기록).
    pending: Vec<UnappliedValue>,
    /// 반영하지 못한 값의 자세한 목록([`unapplied_values`]가 씀).
    unapplied: Vec<UnappliedValue>,
}

/// 문서 View root subtree를 scene source로 바꿉니다.
pub fn document_scene_source<'a>(
    model: &'a DocumentModel,
    root: StableId,
    options: SceneSourceOptions<'a>,
) -> Result<DocumentSceneSource, SourceError> {
    let visibility = variant_visibility(options.variant);
    convert_with_layout(
        model,
        root,
        options,
        None,
        tree_index(model, root),
        visibility,
        HashMap::new(),
    )
}

/// Return diagnostics from the same pass that measured, shaped and placed the nodes.
pub fn document_scene_with_values<'a>(
    model: &'a DocumentModel,
    root: StableId,
    options: SceneSourceOptions<'a>,
) -> Result<(DocumentSceneSource, Vec<UnappliedValue>), SourceError> {
    let visibility = variant_visibility(options.variant);
    let (source, mut unapplied) = convert_with_values(
        model,
        root,
        options,
        None,
        tree_index(model, root),
        visibility,
        HashMap::new(),
    )?;
    let mut seen = BTreeSet::new();
    unapplied.retain(|value| seen.insert(value.clone()));
    Ok((source, unapplied))
}

/// Build placement and measure text from the same records used by the scene converter.
fn resolved_layout(
    model: &DocumentModel,
    root: StableId,
    options: &mut SceneSourceOptions<'_>,
    operand_hosts: &BTreeMap<StableId, Vec<StableId>>,
    visibility: &HashMap<StableId, bool>,
    resolved: &LayoutValues,
    measured: &mut HashMap<StableId, TextInput>,
) -> DocumentLayout {
    let operands = operand_hosts.keys().copied().collect();
    let inputs = LayoutInputs {
        visibility,
        operands: &operands,
        library: options.library,
        text_measure: options.text_measure,
    };
    let mut texts = |id| measure_text(model, resolved, options, id, measured);
    DocumentLayout::build_resolved(model, root, &inputs, &mut texts, resolved)
}

/// View root subtree를 변환할 때 반영하지 못한 최종 값의 자세한 목록(ADR-0163). [`document_scene_source`]와 같은 layout과
/// node 변환을 한 번 더 하므로, 내보내기·조회처럼 한 번 만드는 경로가 씁니다. [`SkipReason::UnappliedValue`] 기록과 같은
/// 변환에서 나온 값입니다. 순서는 변환 순서(문서 pre-order)이고 같은 값은 한 번입니다.
pub fn unapplied_values<'a>(
    model: &'a DocumentModel,
    root: StableId,
    mut options: SceneSourceOptions<'a>,
) -> Vec<UnappliedValue> {
    let (members, operand_hosts) = tree_index(model, root);
    let values = ValueState::new(model, &options, &members);
    let resolved = LayoutValues::new(model, &values);
    let mut visibility = variant_visibility(options.variant);
    visibility.extend(&resolved.visibility);
    let mut measured = HashMap::new();
    let layout = resolved_layout(
        model,
        root,
        &mut options,
        &operand_hosts,
        &visibility,
        &resolved,
        &mut measured,
    );
    let mut converter = Converter::new(
        model,
        &mut options,
        &layout,
        &operand_hosts,
        &members,
        &visibility,
        &values,
        measured,
    );
    let mut nodes = Vec::new();
    converter.subtree(root, &mut nodes);
    let mut seen = BTreeSet::new();
    std::mem::take(&mut converter.unapplied)
        .into_iter()
        .filter(|value| seen.insert(value.clone()))
        .collect()
}

/// 이미 계산한 layout 결과로 View root subtree 전체를 변환합니다([`document_scene_source`]의 변환 단계).
fn convert_with_layout<'a>(
    model: &'a DocumentModel,
    root: StableId,
    options: SceneSourceOptions<'a>,
    layout: impl Into<Option<DocumentLayout>>,
    index: (HashSet<StableId>, BTreeMap<StableId, Vec<StableId>>),
    visibility: HashMap<StableId, bool>,
    measured: HashMap<StableId, TextInput>,
) -> Result<DocumentSceneSource, SourceError> {
    convert_with_values(model, root, options, layout, index, visibility, measured)
        .map(|(source, _)| source)
}

fn convert_with_values<'a>(
    model: &'a DocumentModel,
    root: StableId,
    mut options: SceneSourceOptions<'a>,
    layout: impl Into<Option<DocumentLayout>>,
    (members, operand_hosts): (HashSet<StableId>, BTreeMap<StableId, Vec<StableId>>),
    mut visibility: HashMap<StableId, bool>,
    mut measured: HashMap<StableId, TextInput>,
) -> Result<(DocumentSceneSource, Vec<UnappliedValue>), SourceError> {
    #[cfg(debug_assertions)]
    let library = options.library.cloned();
    let values = ValueState::new(model, &options, &members);
    let resolved = LayoutValues::new(model, &values);
    visibility.extend(&resolved.visibility);
    let layout = layout.into().unwrap_or_else(|| {
        resolved_layout(
            model,
            root,
            &mut options,
            &operand_hosts,
            &visibility,
            &resolved,
            &mut measured,
        )
    });
    let mut converter = Converter::new(
        model,
        &mut options,
        &layout,
        &operand_hosts,
        &members,
        &visibility,
        &values,
        measured,
    );
    let mut nodes = Vec::new();
    let roots: Vec<SceneKey> = converter.subtree(root, &mut nodes).into_iter().collect();
    let source = SceneSource::from_nodes(roots, nodes)?;
    let records = std::mem::take(&mut converter.skipped);
    let free = std::mem::take(&mut converter.free);
    let contexts = std::mem::take(&mut converter.contexts);
    let unapplied = std::mem::take(&mut converter.unapplied);
    let mut built = DocumentSceneSource {
        source,
        skipped: BTreeMap::new(),
        operand_hosts,
        unapplied_variant_patches: values.unapplied_variant_patches(),
        root,
        members,
        ancestor_hosts: HashMap::new(),
        skip_writers: HashMap::new(),
        owned_skips: HashMap::new(),
        layout_free: HashSet::new(),
        child_contexts: HashMap::new(),
        variant_visible: visibility,
        resolved,
        values,
        layout,
        last: SceneEditStats::default(),
        #[cfg(debug_assertions)]
        library,
    };
    let mut dirty = Vec::new();
    built.absorb_records(records, &mut dirty);
    built.settle_records(model, dirty);
    built.absorb_free(free);
    built.absorb_contexts(contexts);
    refresh_operands(model, &mut built, &BTreeSet::new(), true);
    Ok((built, unapplied))
}

/// operand 조상 표와 host 없는 operand의 skip 기록을 현재 source에 맞춥니다.
///
/// host가 scene에 Boolean 결과를 남기지 못하면(host 자신이나 조상이 skip됨) operand는 흡수된 채 아무것도 그리지
/// 않습니다. 그 operand를 [`SkipReason::BooleanHostSkipped`]로 기록해 빠진 이유가 드러나게 합니다(ADR-0084 결정 7).
///
/// `BooleanHostSkipped`는 operand에만 붙으므로 이전 operand(`previous`)와 현재 operand의 기록만 봅니다. 조상 표는
/// operand 표나 tree 구조가 바뀐 편집(`structural`)에서만 다시 만듭니다(ADR-0155 결정 4).
fn refresh_operands(
    model: &DocumentModel,
    current: &mut DocumentSceneSource,
    previous: &BTreeSet<StableId>,
    structural: bool,
) {
    if structural {
        let mut ancestor_hosts: HashMap<StableId, Vec<StableId>> = HashMap::new();
        for (operand, hosts) in &current.operand_hosts {
            let mut parent = parent_of(model, *operand);
            while let Some(id) = parent {
                ancestor_hosts
                    .entry(id)
                    .or_default()
                    .extend(hosts.iter().copied());
                parent = parent_of(model, id);
            }
        }
        for hosts in ancestor_hosts.values_mut() {
            hosts.sort_unstable();
            hosts.dedup();
        }
        current.ancestor_hosts = ancestor_hosts;
    }
    for operand in previous.iter().chain(current.operand_hosts.keys()) {
        let key = SceneKey::node(*operand);
        if current.skipped.get(&key) == Some(&SkipReason::BooleanHostSkipped) {
            current.skipped.remove(&key);
        }
    }
    for (operand, hosts) in &current.operand_hosts {
        let drawn = hosts.iter().any(|host| {
            current
                .source
                .get(SceneKey::node(*host))
                .is_some_and(|node| node.boolean.is_some())
        });
        if !drawn {
            current
                .skipped
                .entry(SceneKey::node(*operand))
                .or_insert(SkipReason::BooleanHostSkipped);
        }
    }
}

/// root subtree의 문서 node와 Boolean operand → host 색인(host StableId 순, 중복 없음).
fn tree_index(
    model: &DocumentModel,
    root: StableId,
) -> (HashSet<StableId>, BTreeMap<StableId, Vec<StableId>>) {
    let mut members = HashSet::new();
    let mut operand_hosts: BTreeMap<StableId, Vec<StableId>> = BTreeMap::new();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        members.insert(id);
        add_host(model, id, &mut operand_hosts);
        stack.extend(model.children_in_order(id));
    }
    for hosts in operand_hosts.values_mut() {
        hosts.sort_unstable();
        hosts.dedup();
    }
    (members, operand_hosts)
}

/// `host`의 활성 Boolean modifier operand를 색인에 더합니다(정렬은 호출자가 함).
fn add_host(model: &DocumentModel, host: StableId, table: &mut BTreeMap<StableId, Vec<StableId>>) {
    for (_, operands) in boolean_modifiers(model.modifier_stack(host)) {
        for operand in operands {
            table.entry(operand).or_default().push(host);
        }
    }
}

/// View Variant 표시 여부 patch(IX.7.6).
fn variant_visibility(variant: Option<&VariantOverrideSet>) -> HashMap<StableId, bool> {
    let mut visibility = HashMap::new();
    if let Some(variant) = variant {
        for (path, value) in variant.property_patches() {
            if path.keys() == [node_keys::VISIBLE] && path.tail().is_none() {
                if let TypedValue::Boolean(visible) = value {
                    visibility.insert(path.root(), *visible);
                }
            }
        }
    }
    visibility
}

impl DocumentSceneSource {
    /// Reuse converted inputs when a Variant only changes visibility and
    /// direct background colors. Layout consumers and projections still
    /// require normal conversion.
    fn visibility_edits(
        &self,
        model: &DocumentModel,
        visibility: &HashMap<StableId, bool>,
        changed: &mut Vec<StableId>,
        bindings: &[StableId],
    ) -> Option<Vec<SourceEdit>> {
        if self.layout.style_set() != model.style_set().ok() {
            return None;
        }
        changed.sort_unstable();
        changed.dedup();
        let mut edits = Vec::with_capacity(changed.len());
        for &id in changed.iter() {
            if !self.layout_free.contains(&id) {
                return None;
            }
            let key = SceneKey::node(id);
            let mut node = self.source.get(key)?.clone();
            // Direct outcomes arrive in property-path order (root first).
            let repaint = bindings.binary_search(&id).is_ok();
            if repaint {
                if self.skipped.contains_key(&key) {
                    return None;
                }
                let SourceKind::Frame(frame) = &mut node.kind else {
                    return None;
                };
                let [patch] = self.values.index.node(id)?.patches.as_slice() else {
                    return None;
                };
                let TypedValue::Color(color) = &patch.value else {
                    return None;
                };
                if patch.key != stellar_document::frame::keys::BACKGROUND
                    || frame.background.is_none()
                {
                    return None;
                }
                frame.background = Some(*color);
            }
            let input = match &mut node.kind {
                SourceKind::Frame(frame) => &mut frame.node,
                SourceKind::Shape(shape) => &mut shape.node,
                SourceKind::Image(image) => &mut image.node,
                SourceKind::Path(path) => &mut path.node,
                SourceKind::Text(_) | SourceKind::Fragment(_) => return None,
            };
            let visible = match visibility.get(&id) {
                Some(&value) => value,
                None if !self.variant_visible.contains_key(&id) => input.visible,
                None => model.columns().flags(model.runtime_id(id)?)?.0,
            };
            if repaint || visible != input.visible {
                input.visible = visible;
                edits.push(SourceEdit::upsert(key, node));
            }
        }
        Some(edits)
    }
}

/// 최종 값 입력의 사본과 그 결과(ADR-0163 결정 4).
///
/// [`scene_edits`]는 입력이 마지막과 같으면 색인·지문을 다시 만들지 않고, 문서가 바뀐 node의 Variant 셈만 다시 합니다.
/// 그래서 값 층이 그대로인 편집에서 Variant patch·Binding 수에 비례하는 일은 입력 비교 한 번입니다(교차 검토 보완). 입력이
/// 바뀌면 단일 Binding 값은 해당 node만 갱신하고 나머지는 색인을 다시 만듭니다. Variant는 이 상태가
/// 쓰는 속성 patch만 사본으로 둡니다(표시 여부 Boolean patch는 `variant_visible`이 맡음).
#[derive(Debug, Clone, Default, PartialEq)]
struct ValueState {
    /// 표시 여부 Boolean patch 밖의 Variant 속성 patch 사본(경로 순이라 node별로 이어짐).
    patches: Vec<(PropertyPath, TypedValue)>,
    /// node → [`Self::patches`] 안 범위.
    by_node: HashMap<StableId, std::ops::Range<usize>>,
    /// Variant 구조·slot patch 수.
    structural: usize,
    slots: SlotProjection,
    /// Binding 결과 사본(`None`이면 호출자가 평가하지 않음).
    bindings: Option<BindingValues>,
    /// Binding 결과가 없을 때 문서의 scene node binding(id, target, binding id 순).
    unevaluated: Vec<(StableId, PropertyPath)>,
    /// 정의 node 속성 연결 사본(입력이 없으면 빈 모음).
    links: PropertyLinks,
    /// node별 값 층.
    index: SceneValueIndex,
    /// node별 값 층 지문.
    marks: HashMap<StableId, u64>,
    /// node별 얹지 못하는 Variant 속성 patch 수(0인 node는 넣지 않음)와 그 합.
    unapplied: HashMap<StableId, usize>,
    unapplied_total: usize,
}

/// 이 상태가 쓰는 Variant 속성 patch(표시 여부 Boolean patch 제외, 경로 순).
fn value_patches(
    variant: Option<&VariantOverrideSet>,
) -> impl Iterator<Item = (&PropertyPath, &TypedValue)> + '_ {
    variant
        .into_iter()
        .flat_map(VariantOverrideSet::property_patches)
        .filter(|(path, value)| {
            !(path.keys() == [node_keys::VISIBLE]
                && path.tail().is_none()
                && matches!(value, TypedValue::Boolean(_)))
        })
}

/// Variant 구조·slot patch 수.
fn structural_patches(variant: Option<&VariantOverrideSet>) -> usize {
    variant.map_or(0, |variant| variant.structure_patches().count())
}

impl ValueState {
    /// 입력으로 처음부터 만듭니다.
    fn new(
        model: &DocumentModel,
        options: &SceneSourceOptions<'_>,
        members: &HashSet<StableId>,
    ) -> ValueState {
        let slots = SlotProjection::resolve(
            options.variant,
            &SceneIndex::from_model(model),
            options.library,
            members,
        );
        Self::with_slots(model, options, slots)
    }

    fn with_slots(
        model: &DocumentModel,
        options: &SceneSourceOptions<'_>,
        slots: SlotProjection,
    ) -> ValueState {
        let bindings = options.values.bindings;
        let unevaluated: Vec<(StableId, PropertyPath)> = match bindings {
            Some(_) => Vec::new(),
            None => node_bindings(model)
                .map(|(id, target)| (id, target.clone()))
                .collect(),
        };
        // 표시 여부 patch는 layout과 함께 [`variant_visibility`]로 반영하므로 색인에 넣지 않습니다.
        let index = SceneValueIndex::build(
            value_patches(options.variant),
            bindings,
            unevaluated.iter().map(|(id, target)| (*id, target)),
            None,
        );
        let marks = index.marks();
        let patches: Vec<(PropertyPath, TypedValue)> = value_patches(options.variant)
            .map(|(path, value)| (path.clone(), value.clone()))
            .collect();
        let mut by_node: HashMap<StableId, std::ops::Range<usize>> = HashMap::new();
        for (at, (path, _)) in patches.iter().enumerate() {
            by_node
                .entry(path.root())
                .and_modify(|range| range.end = at + 1)
                .or_insert(at..at + 1);
        }
        let mut state = ValueState {
            patches,
            by_node,
            structural: structural_patches(options.variant),
            slots,
            bindings: bindings.cloned(),
            unevaluated,
            links: options.values.links.cloned().unwrap_or_default(),
            index,
            marks,
            unapplied: HashMap::new(),
            unapplied_total: 0,
        };
        let nodes: Vec<StableId> = state.by_node.keys().copied().collect();
        for node in nodes {
            state.recount(model, node);
        }
        state
    }

    /// Check the layers other than evaluated binding outcomes.
    fn same_layers(&self, model: &DocumentModel, options: &SceneSourceOptions<'_>) -> bool {
        self.structural == structural_patches(options.variant)
            && self
                .patches
                .iter()
                .map(|(path, value)| (path, value))
                .eq(value_patches(options.variant))
            && self.bindings.is_some() == options.values.bindings.is_some()
            && options
                .values
                .links
                .map_or(self.links.is_empty(), |links| *links == self.links)
            && (options.values.bindings.is_some()
                || self
                    .unevaluated
                    .iter()
                    .map(|(id, target)| (*id, target))
                    .eq(node_bindings(model)))
    }

    /// Slot assignments do not change scalar targets. Keep the binding index
    /// and revisit only the owners whose projections changed.
    fn replace_slots(&mut self, slots: SlotProjection, changed: &mut Vec<StableId>) -> bool {
        if self.slots == slots {
            return true;
        }
        changed.extend(self.slots.changed_instances(&slots));
        self.slots = slots;
        false
    }

    /// node 하나의 Variant 셈을 문서 record로 다시 합니다.
    fn recount(&mut self, model: &DocumentModel, node: StableId) {
        let count = self.by_node.get(&node).map_or(0, |range| {
            unapplied_count(model, node, &self.patches[range.clone()])
        });
        let old = if count == 0 {
            self.unapplied.remove(&node)
        } else {
            self.unapplied.insert(node, count)
        };
        self.unapplied_total = self.unapplied_total - old.unwrap_or(0) + count;
    }

    /// Return the changed nodes and whether only direct binding values
    /// changed. A rebuilt index may involve new targets or diagnostics.
    fn update(
        &mut self,
        model: &DocumentModel,
        options: &SceneSourceOptions<'_>,
        touched: impl IntoIterator<Item = StableId>,
        members: &HashSet<StableId>,
    ) -> (Vec<StableId>, bool, bool) {
        let slots = SlotProjection::resolve(
            options.variant,
            &SceneIndex::from_model(model),
            options.library,
            members,
        );
        if self.same_layers(model, options) {
            for node in touched {
                if self.by_node.contains_key(&node) {
                    self.recount(model, node);
                }
            }
            if let (Some(previous), Some(next)) = (&mut self.bindings, options.values.bindings) {
                if let Some(updated) = self.index.refresh_bindings(previous, next) {
                    let mut changed = Vec::with_capacity(updated.len());
                    for (id, mark) in updated {
                        self.marks.insert(id, mark);
                        changed.push(id);
                    }
                    let direct = self.replace_slots(slots, &mut changed);
                    return (changed, true, direct);
                }
            } else {
                let mut changed = Vec::new();
                let direct = self.replace_slots(slots, &mut changed);
                return (changed, true, direct);
            }
        }
        let fresh = ValueState::with_slots(model, options, slots);
        let mut changed = changed_marks(&self.marks, &fresh.marks);
        changed.extend(self.slots.changed_instances(&fresh.slots));
        if fresh.links != self.links {
            // 연결은 인스턴스 안 정의 node 값을 바꾸므로 View의 인스턴스를 다시 변환합니다. 연결은 컴포넌트 정의와 함께
            // 드물게 바뀝니다.
            changed.extend(members.iter().copied().filter(|id| {
                matches!(model.payload(*id), Some(NodePayload::ComponentInstance(_)))
            }));
        }
        *self = fresh;
        (changed, false, false)
    }

    /// 적용하지 않은 View Variant patch 수: 구조·slot patch와, 표시 여부 Boolean patch 밖의 속성 patch 가운데 node에 얹지
    /// 못하는 것(ADR-0163 결정 4).
    fn unapplied_variant_patches(&self) -> usize {
        self.unapplied_total
            + self.structural
            + self
                .slots
                .rejected()
                .iter()
                .map(|failure| failure.slots.len())
                .sum::<usize>()
    }
}

/// 문서의 scene node binding(owner가 node, binding id 순).
fn node_bindings(model: &DocumentModel) -> impl Iterator<Item = (StableId, &PropertyPath)> + '_ {
    model
        .all_bindings()
        .filter(|record| matches!(record.owner, BindingOwner::Node(_)))
        .map(|record| (record.id, &record.target))
}

/// node 하나의 Variant 속성 patch 가운데 node 값에 얹지 못하는 수. scene 변환과 같은 규칙입니다(속성 하나 경로, layout
/// 입력 아님, 속성 registry가 씀). record는 node마다 한 번 복제하고 그 사본에 차례로 씁니다(쓰기는 실패하면 record를
/// 바꾸지 않음).
fn unapplied_count(
    model: &DocumentModel,
    node: StableId,
    patches: &[(PropertyPath, TypedValue)],
) -> usize {
    let mut record = model.record(node);
    patches
        .iter()
        .filter(|(path, value)| {
            let ([key], None) = (path.keys(), path.tail()) else {
                return true;
            };
            let Some(record) = record.as_mut() else {
                return true;
            };
            !RegistryValues.write(record, *key, value)
        })
        .count()
}

/// layout 측정용 Text 크기: Text hook을 줄바꿈 없이 부르고 결과를 다시 쓰도록 남깁니다.
fn measure_text(
    model: &DocumentModel,
    resolved: &LayoutValues,
    options: &mut SceneSourceOptions<'_>,
    id: StableId,
    measured: &mut HashMap<StableId, TextInput>,
) -> Option<Size2> {
    if let Some(input) = measured.get(&id) {
        return Some(input.size);
    }
    let Some(NodePayload::Text(text)) = resolved.payload(model, id) else {
        return None;
    };
    let (_, locked) = model
        .runtime_id(id)
        .and_then(|r| model.columns().flags(r))?;
    let hook = options.text.as_mut()?;
    let filtered = content_stack(id, model.modifier_stack(id));
    let input = hook(id, text, filtered.as_ref(), locked, None)?;
    let size = input.size;
    measured.insert(id, input);
    Some(size)
}

impl<'a, 'o> Converter<'a, 'o> {
    /// layout 결과와 색인으로 만듭니다.
    #[allow(clippy::too_many_arguments)]
    fn new(
        model: &'a DocumentModel,
        options: &'o mut SceneSourceOptions<'a>,
        layout: &'o DocumentLayout,
        operand_hosts: &'o BTreeMap<StableId, Vec<StableId>>,
        members: &'o HashSet<StableId>,
        visibility: &'o HashMap<StableId, bool>,
        values: &'o ValueState,
        measured: HashMap<StableId, TextInput>,
    ) -> Converter<'a, 'o> {
        Converter {
            model,
            options,
            layout,
            measured,
            operand_hosts,
            members,
            visibility,
            skipped: Vec::new(),
            free: Vec::new(),
            contexts: Vec::new(),
            converted: 0,
            values,
            pending: Vec::new(),
            unapplied: Vec::new(),
        }
    }

    /// Layout 규칙 node의 배치. `Ok(None)`이면 저장 값으로 그립니다. 결과가 layout 상자에 기대는지도 기록합니다
    /// (Layout 규칙이 아니면 상자와 무관, ADR-0155 결정 3).
    fn place(&mut self, id: StableId, stored: &Transform2D) -> Result<Option<Placed>, SkipReason> {
        let placed = self
            .layout
            .placement(self.model, id, stored)
            .map_err(|()| SkipReason::LayoutNotEvaluated);
        let free = match &placed {
            Ok(Some(_)) | Err(_) => false,
            // 상자가 있는데 `None`이면 Layout 규칙이 아닙니다. 상자가 없으면(숨김) 규칙을 따로 봅니다.
            Ok(None) => {
                self.layout.layout_box(id).is_some()
                    || self.layout.rule(self.model, id) != layout::PlacementRule::Layout
            }
        };
        self.free.push((id, free));
        placed
    }

    /// scene node `id`(인스턴스 포함)의 값 층(Variant 속성 patch·Binding 값)을 얹은 record와 반영하지 못한 값. 값 층이
    /// 없으면 `(None, [])`입니다. 규칙은 [`apply_scene_values`]입니다(layout 입력 속성은 얹지 않음, ADR-0163).
    fn scene_values(&self, id: StableId) -> (Option<NodeRecord>, Vec<UnappliedValue>) {
        let Some(values) = self.values.index.node(id) else {
            return (None, Vec::new());
        };
        let Some(mut record) = self.model.record(id) else {
            return (None, values.unapplied.clone());
        };
        let applied = apply_scene_values(&mut record, Some(values), &RegistryValues);
        (Some(record), applied.unapplied)
    }

    fn skip(&mut self, key: SceneKey, reason: SkipReason, owner: StableId) {
        self.skipped.push((key, reason, owner));
    }

    /// `id` subtree를 `out`에 쌓고 넣었으면 key를 돌려줍니다.
    fn subtree(&mut self, id: StableId, out: &mut Vec<(SceneKey, SourceNode)>) -> Option<SceneKey> {
        let key = SceneKey::node(id);
        match self.node(id)? {
            Converted::Leaf(node) => out.push((key, node)),
            Converted::Instance(nodes) => out.extend(nodes),
            Converted::Container(kind) => {
                let children = self
                    .model
                    .children_in_order(id)
                    .into_iter()
                    .filter_map(|child| self.subtree(child, out))
                    .collect();
                out.push((key, SourceNode::with_children(kind, children)));
            }
        }
        Some(key)
    }

    /// node 하나를 변환합니다. 자식은 변환하지 않습니다(인스턴스는 가상 subtree 전체). source에 넣지 않으면 `None`이고
    /// 이유를 기록합니다(Boolean operand는 기록하지 않음).
    fn node(&mut self, id: StableId) -> Option<Converted> {
        let result = self.node_inner(id);
        // 반영하지 못한 값은 source에 넣은 node에만 기록합니다(인스턴스는 [`Self::instance`]가 override 진단과 함께 기록).
        let pending = std::mem::take(&mut self.pending);
        if result.is_none() {
            self.free.push((id, false));
        } else if !pending.is_empty() {
            self.skip(SceneKey::node(id), SkipReason::UnappliedValue, id);
            self.unapplied.extend(pending);
        }
        let context = match &result {
            Some(Converted::Container(_)) => child_context(self.model, id),
            _ => None,
        };
        self.contexts.push((id, context));
        result
    }

    fn node_inner(&mut self, id: StableId) -> Option<Converted> {
        let key = SceneKey::node(id);
        if self.operand_hosts.contains_key(&id) {
            // operand는 결과에 흡수되어 단독 표시하지 않습니다.
            return None;
        }
        self.converted += 1;
        let model = self.model;
        let (doc_visible, locked) = model
            .runtime_id(id)
            .and_then(|r| model.columns().flags(r))?;
        let visible = self.visibility.get(&id).copied().unwrap_or(doc_visible);
        let stack = model.modifier_stack(id);
        let Some(stored) = model.payload(id) else {
            self.skip(key, SkipReason::Payload, id);
            return None;
        };
        // 최종 값(ADR-0163): Variant 속성 patch·Binding 값을 얹습니다. 인스턴스 record는 공통 필드만 속성이라 그 밖의 값은
        // 진단입니다(override는 정의 node로 감). 진단은 node를 source에 넣을 때 기록합니다([`Self::node`]).
        let (patched, pending) = self.scene_values(id);
        self.pending = pending;
        let locked = patched.as_ref().map_or(locked, |record| record.locked);
        let payload = patched.as_ref().map_or(stored, |record| &record.payload);
        let kind = match payload {
            NodePayload::ComponentInstance(_) => {
                // Layout 규칙 인스턴스는 layout 결과 위치와 크기로 정의 root를 그립니다(Frame과 같은 규칙, ADR-0134 결정 2).
                // 그 크기는 정의 root의 명시 크기입니다(ADR-0154 결정 3).
                let (placement, size) = match frame_instance_transform(stack) {
                    Some(stored) => match self.place(id, &stored) {
                        Ok(Some(placed)) => (Some(placed.transform), Some(placed.size)),
                        Ok(None) => (Some(stored), None),
                        Err(reason) => {
                            self.skip(key, reason, id);
                            return None;
                        }
                    },
                    None => (None, None),
                };
                let mut out = Vec::new();
                self.instance(id, visible, locked, placement, size, &mut out)?;
                return Some(Converted::Instance(out));
            }
            NodePayload::Frame(frame) => {
                let node_effects = match frame_effects(frame, stack) {
                    Ok(node_effects) => node_effects,
                    Err(reason) => {
                        self.skip(key, reason, id);
                        return None;
                    }
                };
                let placed_frame;
                let frame = match self.place(id, &frame.transform) {
                    Ok(Some(placed)) => {
                        let mut copy = frame.clone();
                        copy.transform = placed.transform;
                        copy.size = placed.size;
                        placed_frame = copy;
                        &placed_frame
                    }
                    Ok(None) => frame,
                    Err(reason) => {
                        self.skip(key, reason, id);
                        return None;
                    }
                };
                let Some(mut input) = frame_input(id, frame, locked) else {
                    self.skip(key, SkipReason::InvalidValue, id);
                    return None;
                };
                input.node.visible = visible;
                node_effects.apply(&mut input.node.paint);
                SourceKind::Frame(input)
            }
            NodePayload::Fragment(_) => {
                // Fragment 입력은 layout 상자를 읽지 않습니다.
                self.free.push((id, true));
                SourceKind::Fragment(FragmentInput {
                    source: id,
                    visible,
                    locked,
                })
            }
            other => {
                return match self.leaf(id, other, stack, visible, locked) {
                    Ok(node) => Some(Converted::Leaf(node)),
                    Err(reason) => {
                        self.skip(key, reason, id);
                        None
                    }
                };
            }
        };
        Some(Converted::Container(kind))
    }

    /// Shape·Path·Text·Image leaf.
    fn leaf(
        &mut self,
        id: StableId,
        payload: &NodePayload,
        stack: Option<&ModifierStack>,
        visible: bool,
        locked: bool,
    ) -> Result<SourceNode, SkipReason> {
        let booleans = boolean_modifiers(stack);
        // 합성 효과는 따로 평가하고(ADR-0116 결정 2), 내용 입력 함수에는 효과·Boolean을 뗀 stack을 넘깁니다.
        let node_effects = effects::evaluate_effects(stack, false).map_err(effect_skip)?;
        let filtered = content_stack(id, stack);
        let stack = filtered.as_ref();
        // Layout 규칙 node는 결과 상자 원점 뒤에 저장 transform을 합성하고 크기를 결과 크기로 둡니다(ADR-0125).
        let placed = self.place(id, &Transform2D::identity())?;
        let at = |stored: &Transform2D| -> Result<Transform2D, SkipReason> {
            match placed {
                Some(_) => self
                    .layout
                    .layout_box(id)
                    .and_then(|b| layout::placed_transform(&b, stored))
                    .ok_or(SkipReason::InvalidValue),
                None => Ok(*stored),
            }
        };
        let mut node = match payload {
            NodePayload::Shape(shape) => {
                let resized;
                let shape = match placed {
                    Some(placed) => {
                        resized =
                            resized_shape(shape, placed.size).ok_or(SkipReason::InvalidValue)?;
                        &resized
                    }
                    None => shape,
                };
                let source = shape_source(id, shape, stack, locked)
                    .ok_or(SkipReason::UnsupportedModifiers)?;
                let mut input = source.input;
                input.node.visible = visible;
                input.node.transform = at(&input.node.transform)?;
                SourceNode::leaf(SourceKind::Shape(input))
            }
            NodePayload::Path(path) => {
                let style = shape_style(stack).ok_or(SkipReason::UnsupportedModifiers)?;
                let mut input = path_input(id, path.data(), &style, visible, locked)
                    .ok_or(SkipReason::InvalidValue)?;
                input.node.transform = at(&input.node.transform)?;
                SourceNode::leaf(SourceKind::Path(input))
            }
            NodePayload::Image(image) => {
                let mut input = image_input(id, image, stack, locked)
                    .ok_or(SkipReason::UnsupportedModifiers)?;
                input.node.visible = visible;
                input.node.transform = at(&input.node.transform)?;
                if let Some(placed) = placed {
                    input.size = placed.size;
                }
                SourceNode::leaf(SourceKind::Image(input))
            }
            NodePayload::Text(text) => {
                let width = placed.and_then(|p| self.layout.text_width(self.model, id, &p));
                let cached = match width {
                    None => self.measured.remove(&id),
                    Some(_) => None,
                };
                let mut input = match cached {
                    Some(input) => input,
                    None => {
                        let hook = self.options.text.as_mut().ok_or(SkipReason::Text)?;
                        hook(id, text, stack, locked, width).ok_or(SkipReason::Text)?
                    }
                };
                input.node.visible = visible;
                input.node.locked = locked;
                input.node.transform = at(&input.node.transform)?;
                SourceNode::leaf(SourceKind::Text(input))
            }
            _ => return Err(SkipReason::Payload),
        };
        if !node_effects.is_empty() {
            let paint = match &mut node.kind {
                SourceKind::Shape(input) => &mut input.node.paint,
                SourceKind::Path(input) => &mut input.node.paint,
                SourceKind::Image(input) => &mut input.node.paint,
                SourceKind::Text(input) => &mut input.node.paint,
                SourceKind::Frame(_) | SourceKind::Fragment(_) => return Err(SkipReason::Payload),
            };
            node_effects.apply(paint);
        }
        // Evaluating only one would silently lose the operands of the others. Reject, as for repeated effects.
        if booleans.len() > 1 {
            return Err(SkipReason::UnsupportedModifiers);
        }
        if let Some((op, operands)) = booleans.into_iter().next() {
            if !matches!(node.kind, SourceKind::Shape(_) | SourceKind::Path(_)) {
                return Err(SkipReason::UnsupportedModifiers);
            }
            node.boolean = Some(self.boolean_source(id, op, operands));
        }
        Ok(node)
    }

    /// [`Self::leaf`] for Slot content. Every record goes to `skipped`, because the outer instance owns it and is always
    /// converted as a whole. Also returns the Boolean operand values that could not be applied.
    fn slot_leaf(
        &mut self,
        id: StableId,
        payload: &NodePayload,
        visible: bool,
        locked: bool,
        skipped: &mut Vec<(SceneKey, SkipReason)>,
    ) -> (Option<SourceNode>, Vec<UnappliedValue>) {
        let recorded = self.skipped.len();
        let leaf = self.leaf(id, payload, self.model.modifier_stack(id), visible, locked);
        let records = self.skipped.split_off(recorded);
        skipped.extend(records.into_iter().map(|(key, reason, _)| (key, reason)));
        let pending = std::mem::take(&mut self.pending);
        match leaf {
            Ok(node) => {
                if !pending.is_empty() {
                    skipped.push((SceneKey::node(id), SkipReason::UnappliedValue));
                }
                (Some(node), pending)
            }
            Err(reason) => {
                skipped.push((SceneKey::node(id), reason));
                (None, Vec::new())
            }
        }
    }

    /// host local 좌표로 옮긴 operand geometry(문서 pre-order 순).
    fn boolean_source(
        &mut self,
        host: StableId,
        op: BooleanOp,
        operands: Vec<StableId>,
    ) -> BooleanSource {
        let model = self.model;
        // operand는 문서 pre-order(OrderKey 순) 순서로 둡니다. root까지의 (OrderKey, StableId) 경로를 사전식으로 비교하면
        // pre-order와 같습니다(조상 경로가 앞, 형제는 자식 순서 규칙). 전체 tree 색인을 두지 않습니다(ADR-0155 결정 4).
        let mut ordered: Vec<(Vec<(&OrderKey, StableId)>, StableId)> = operands
            .into_iter()
            .filter(|id| self.members.contains(id))
            .map(|id| (document_path(model, id), id))
            .collect();
        ordered.sort();
        ordered.dedup_by_key(|(_, id)| *id);
        let host_world = world_transform(model, self.layout, host);
        let to_host = host_world.and_then(|world| world.inverse());
        let mut out = Vec::new();
        for (_, operand) in ordered {
            // operand도 scene node라 같은 값 층(Variant 속성 patch·Binding 값)을 얹은 payload로 geometry를 만듭니다. operand는
            // source에 없으므로 반영하지 못한 값은 결과를 그리는 host의 진단입니다(ADR-0163 결정 4).
            let (patched, unapplied) = self.scene_values(operand);
            let payload = match &patched {
                Some(record) => Some(&record.payload),
                None => model.payload(operand),
            };
            let Some((geometry, fill_rule, local)) =
                payload.and_then(|payload| operand_geometry(model, operand, payload))
            else {
                self.skip(
                    SceneKey::node(operand),
                    SkipReason::UnsupportedModifiers,
                    host,
                );
                continue;
            };
            let transform = world_transform_with(model, self.layout, operand, local)
                .zip(to_host)
                .and_then(|(world, inverse)| world.then(&inverse).ok());
            let Some(transform) = transform else {
                self.skip(SceneKey::node(operand), SkipReason::InvalidValue, host);
                continue;
            };
            self.pending.extend(unapplied);
            out.push(BooleanOperand {
                geometry,
                fill_rule,
                transform,
            });
        }
        BooleanSource {
            op: scene_boolean_op(op),
            operands: out,
        }
    }

    /// The px size that instance `id` stores for itself ([`free_instance_size`]). Values that need layout are reported and
    /// leave the definition size.
    fn stored_size(&self, id: StableId, unapplied: &mut Vec<UnappliedValue>) -> [Option<f32>; 2] {
        free_instance_size(self.model.layout_record(id)).map(|axis| {
            axis.unwrap_or_else(|(longhand, value)| {
                unapplied.push(UnappliedValue {
                    node: id,
                    definition: None,
                    key: Some(longhand.record_key()),
                    source: ValueSource::Stored,
                    reason: UnappliedReason::LayoutInput,
                    detail: format!("{}: {value}", longhand.name()),
                });
                None
            })
        })
    }

    /// ComponentInstance의 가상 subtree. 인스턴스 key는 Fragment입니다. `size`가 있으면 정의 root를 그 크기(layout 결과)로
    /// 그립니다. 자유 배치 인스턴스는 자기가 저장한 px 크기로 그립니다([`Self::stored_size`]).
    #[allow(clippy::too_many_arguments)]
    fn instance(
        &mut self,
        id: StableId,
        visible: bool,
        locked: bool,
        placement: Option<Transform2D>,
        size: Option<Size2>,
        out: &mut Vec<(SceneKey, SourceNode)>,
    ) -> Option<SceneKey> {
        let key = SceneKey::node(id);
        let Some(library) = self.options.library else {
            self.skip(key, SkipReason::Instance, id);
            return None;
        };
        let Some(placement) = placement else {
            self.skip(key, SkipReason::UnsupportedModifiers, id);
            return None;
        };
        let values = self.values;
        let index = SceneIndex::projected_model(self.model, &values.slots);
        let expansion = match InstanceExpansion::new(library, &index, id) {
            Ok(expansion) => expansion,
            Err(_) => {
                self.skip(key, SkipReason::Instance, id);
                return None;
            }
        };
        // An override for an undeclared Slot has no place to go. Do not draw the default content instead.
        if expansion
            .payload()
            .slot_overrides()
            .any(|(slot, _)| expansion.entry().slot(slot).is_none())
        {
            self.skip(key, SkipReason::Instance, id);
            return None;
        }
        // 인스턴스 자신의 값 층 진단과 반영할 곳이 없는 override(연결 없음·규칙 위반)는 인스턴스의 진단입니다(ADR-0163).
        // 인스턴스는 그립니다. 문서 순서대로 가상 node 진단보다 먼저 둡니다.
        let mut unapplied = std::mem::take(&mut self.pending);
        unapplied.extend(instance_unapplied(
            expansion.entry(),
            id,
            expansion.payload(),
            &values.links,
            id,
        ));
        let size = match size {
            Some(size) => [Some(size.width()), Some(size.height())],
            None if self.layout.rule(self.model, id) == layout::PlacementRule::Stored => {
                self.stored_size(id, &mut unapplied)
            }
            None => [None, None],
        };
        if !unapplied.is_empty() {
            self.skip(key, SkipReason::UnappliedValue, id);
            self.unapplied.extend(unapplied);
        }
        let mut virtual_nodes = Vec::new();
        let mut skipped = Vec::new();
        let mut unapplied = Vec::new();
        let root = expand_node(
            &expansion,
            &expansion.root(),
            id,
            Some(placement),
            size,
            0,
            &mut Some(MAX_INSTANCE_NODES),
            &mut virtual_nodes,
            &mut skipped,
            ExpandValues {
                links: &values.links,
                document: Some(&mut *self),
                unapplied: &mut unapplied,
            },
        );
        for (k, reason) in skipped {
            // 가상 key 기록은 바깥 인스턴스가 만든 기록입니다.
            self.skip(k, reason, id);
        }
        self.unapplied.extend(unapplied);
        out.extend(virtual_nodes);
        let children = root.into_iter().collect();
        out.push((
            key,
            SourceNode::with_children(
                SourceKind::Fragment(FragmentInput {
                    source: id,
                    visible,
                    locked,
                }),
                children,
            ),
        ));
        Some(key)
    }
}

/// expansion node 하나와 자식을 source node로 바꿉니다(IX.9 fixture처럼 문서 모델 없이 쓰는 경로 포함). 정의 node 속성
/// 연결이 없으므로 override는 반영할 곳이 없는 진단입니다([`SkipReason::UnappliedValue`], ADR-0163).
pub fn expand(
    expansion: &InstanceExpansion<'_>,
    id: &ExpandedNodeId,
    instance: StableId,
    placement: Option<Transform2D>,
    out: &mut Vec<(SceneKey, SourceNode)>,
    skipped: &mut Vec<(SceneKey, SkipReason)>,
) -> Option<SceneKey> {
    let links = PropertyLinks::default();
    let mut unapplied = Vec::new();
    let mut budget = Some(MAX_INSTANCE_NODES);
    expand_node(
        expansion,
        id,
        instance,
        placement,
        [None, None],
        0,
        &mut budget,
        out,
        skipped,
        ExpandValues {
            links: &links,
            document: None,
            unapplied: &mut unapplied,
        },
    )
}

/// 인스턴스를 펼칠 때 얹는 최종 값 입력과 반영하지 못한 값 목록(ADR-0163).
struct ExpandValues<'v, 'a, 'o> {
    /// 정의 node 속성 연결.
    links: &'v PropertyLinks,
    /// The document conversion that owns the Slot content (its modifiers, Text hook, value layer and Variant visibility).
    /// `None` when there is no document model.
    document: Option<&'v mut Converter<'a, 'o>>,
    /// 반영하지 못한 값.
    unapplied: &'v mut Vec<UnappliedValue>,
}

/// expansion node 하나의 최종 값을 얹은 (payload, 표시 여부, 잠금). 규칙은 [`apply_expanded_values`]입니다(web 투영·조회와
/// 같은 함수, ADR-0163): 정의 node는 연결된 Property override, 소유 scene node는 scene 값 층이고, layout이 값을 읽는 자리의
/// layout 입력 속성은 얹지 않습니다. 반영하지 못한 값이 있으면 `key`를 [`SkipReason::UnappliedValue`]로 기록합니다.
fn expanded_values(
    expansion: &InstanceExpansion<'_>,
    id: &ExpandedNodeId,
    node: &stellar_document::component::expansion::ExpandedNode<'_>,
    payload: NodePayload,
    key: SceneKey,
    skipped: &mut Vec<(SceneKey, SkipReason)>,
    values: &mut ExpandValues<'_, '_, '_>,
) -> (NodePayload, bool, bool) {
    let document = values.document.as_deref();
    let scene = document.map(|document| &document.values.index);
    // A Variant can show or hide Slot content. Its Boolean visibility patches are kept outside the value layer.
    let visible = match id {
        ExpandedNodeId::Owned(owned) => {
            document.and_then(|document| document.visibility.get(owned).copied())
        }
        ExpandedNodeId::Virtual { .. } => None,
    }
    .unwrap_or_else(|| node.visible());
    if !has_expanded_values(id, node.kind(), values.links, scene) {
        return (payload, visible, node.locked());
    }
    let mut record = expanded_record(node, payload);
    record.visible = visible;
    let applied = apply_expanded_values(
        expansion,
        id,
        &mut record,
        values.links,
        scene,
        &RegistryValues,
    );
    if !applied.unapplied.is_empty() {
        skipped.push((key, SkipReason::UnappliedValue));
        values.unapplied.extend(applied.unapplied);
    }
    (record.payload, record.visible, record.locked)
}

/// Maximum depth of an expanded subtree. Expansion and scene evaluation recurse once per level.
const MAX_INSTANCE_DEPTH: usize = 256;

/// [`expand`] with a replacement width and height for the definition root (`root_size`, from the instance) and the final value inputs (`values`). `depth` is 0 at the
/// instance root.
///
/// `budget` is the number of nodes that may still be visited. Every visited node takes one on entry, including skipped
/// ones. The first node past the budget is recorded once and sets it to `None`, which ends the whole expansion. Nodes past
/// a limit and nested instances whose children cannot be resolved are [`SkipReason::Instance`].
#[allow(clippy::too_many_arguments)]
fn expand_node(
    expansion: &InstanceExpansion<'_>,
    id: &ExpandedNodeId,
    instance: StableId,
    placement: Option<Transform2D>,
    root_size: [Option<f32>; 2],
    depth: usize,
    budget: &mut Option<usize>,
    out: &mut Vec<(SceneKey, SourceNode)>,
    skipped: &mut Vec<(SceneKey, SkipReason)>,
    mut values: ExpandValues<'_, '_, '_>,
) -> Option<SceneKey> {
    let left = (*budget)?;
    let key = match id {
        ExpandedNodeId::Virtual { instances, source } => SceneKey::virtual_node(instances, *source),
        ExpandedNodeId::Owned(node) => SceneKey::node(*node),
    };
    *budget = left.checked_sub(1);
    if budget.is_none() || depth >= MAX_INSTANCE_DEPTH {
        skipped.push((key, SkipReason::Instance));
        return None;
    }
    // The document modifiers of Slot content. Definition nodes have none.
    let mut stack = None;
    if let (ExpandedNodeId::Owned(owned), Some(document)) = (id, values.document.as_deref()) {
        if document.operand_hosts.contains_key(owned) {
            // The Boolean result of the host already contains this node.
            return None;
        }
        stack = document.model.modifier_stack(*owned);
    }
    let Ok(node) = expansion.node(id) else {
        skipped.push((key, SkipReason::Instance));
        return None;
    };
    // 가상 node는 바깥 인스턴스를, 소유 node는 자기를 scene source로 씁니다.
    let source = match id {
        ExpandedNodeId::Virtual { .. } => instance,
        ExpandedNodeId::Owned(node) => *node,
    };
    let Some(payload) = node.payload_value() else {
        skipped.push((key, SkipReason::Payload));
        return None;
    };
    // 최종 값(ADR-0163): 연결된 override·소유 node 값 층을 얹습니다.
    let (payload, visible, locked) = expanded_values(
        expansion,
        id,
        &node,
        payload.into_owned(),
        key,
        skipped,
        &mut values,
    );
    let kind = match &payload {
        NodePayload::Frame(frame) => {
            let input = match node.definition_node() {
                Some(_) => definition_frame(source, frame.clone(), placement, root_size, locked),
                None => slot_frame(source, frame, stack, locked),
            };
            let mut input = match input {
                Ok(input) => input,
                Err(reason) => {
                    skipped.push((key, reason));
                    return None;
                }
            };
            input.node.visible = visible;
            SourceKind::Frame(input)
        }
        NodePayload::Fragment(_) | NodePayload::ComponentInstance(_) => {
            SourceKind::Fragment(FragmentInput {
                source,
                visible,
                locked,
            })
        }
        leaf => {
            return expand_leaf(key, id, source, leaf, visible, locked, out, skipped, values);
        }
    };
    let Ok(children) = expansion.children(id) else {
        skipped.push((key, SkipReason::Instance));
        return None;
    };
    // The root of a nested definition does not use its canvas origin either. The nested instance node gives its place, and
    // an instance in a Slot also gives its size.
    let mut child_size = [None, None];
    let placement = if matches!(payload, NodePayload::ComponentInstance(_)) {
        let Some(placement) = frame_instance_transform(stack) else {
            skipped.push((key, SkipReason::UnsupportedModifiers));
            return None;
        };
        if let (ExpandedNodeId::Owned(owned), Some(document)) = (id, values.document.as_deref()) {
            let reported = values.unapplied.len();
            child_size = document.stored_size(*owned, values.unapplied);
            if values.unapplied.len() > reported {
                skipped.push((key, SkipReason::UnappliedValue));
            }
        }
        Some(placement)
    } else {
        None
    };
    let children = children
        .iter()
        .filter_map(|child| {
            expand_node(
                expansion,
                child,
                instance,
                placement,
                child_size,
                depth + 1,
                budget,
                out,
                skipped,
                ExpandValues {
                    links: values.links,
                    document: values.document.as_deref_mut(),
                    unapplied: &mut *values.unapplied,
                },
            )
        })
        .collect();
    out.push((key, SourceNode::with_children(kind, children)));
    Some(key)
}

/// Adds one expanded leaf. Slot content is converted like a document node. It is separate from [`expand_node`] to keep the
/// stack of that recursion small.
#[allow(clippy::too_many_arguments)]
fn expand_leaf(
    key: SceneKey,
    id: &ExpandedNodeId,
    source: StableId,
    payload: &NodePayload,
    visible: bool,
    locked: bool,
    out: &mut Vec<(SceneKey, SourceNode)>,
    skipped: &mut Vec<(SceneKey, SkipReason)>,
    values: ExpandValues<'_, '_, '_>,
) -> Option<SceneKey> {
    let node = match (id, values.document) {
        (ExpandedNodeId::Owned(owned), Some(document)) => {
            let (node, unapplied) = document.slot_leaf(*owned, payload, visible, locked, skipped);
            values.unapplied.extend(unapplied);
            node?
        }
        _ => match definition_leaf(source, payload, visible, locked) {
            Ok(node) => node,
            Err(reason) => {
                skipped.push((key, reason));
                return None;
            }
        },
    };
    out.push((key, node));
    Some(key)
}

/// A leaf without document modifiers.
fn definition_leaf(
    source: StableId,
    payload: &NodePayload,
    visible: bool,
    locked: bool,
) -> Result<SourceNode, SkipReason> {
    let kind = match payload {
        NodePayload::Shape(shape) => {
            let mut input = shape_source(source, shape, None, locked)
                .ok_or(SkipReason::InvalidValue)?
                .input;
            input.node.visible = visible;
            SourceKind::Shape(input)
        }
        NodePayload::Image(image) => {
            let mut input =
                image_input(source, image, None, locked).ok_or(SkipReason::UnsupportedModifiers)?;
            input.node.visible = visible;
            SourceKind::Image(input)
        }
        NodePayload::Path(path) => {
            let style = ShapeModifierStyle {
                transform: Transform2D::identity(),
                last_transform: None,
                fill: None,
                stroke: None,
            };
            SourceKind::Path(
                path_input(source, path.data(), &style, visible, locked)
                    .ok_or(SkipReason::InvalidValue)?,
            )
        }
        NodePayload::Text(_) => return Err(SkipReason::Text),
        _ => return Err(SkipReason::Payload),
    };
    Ok(SourceNode::leaf(kind))
}

/// A definition Frame. The root uses the instance placement and size instead of its canvas origin and size.
fn definition_frame(
    source: StableId,
    frame: FramePayload,
    placement: Option<Transform2D>,
    root_size: [Option<f32>; 2],
    locked: bool,
) -> Result<FrameInput, SkipReason> {
    let mut frame = placed_frame(frame, placement).ok_or(SkipReason::LayoutNotEvaluated)?;
    let [width, height] = root_size;
    frame.size = Size2::new(
        width.unwrap_or(frame.size.width()),
        height.unwrap_or(frame.size.height()),
    )
    .map_err(|_| SkipReason::InvalidValue)?;
    frame_input(source, &frame, locked).ok_or(SkipReason::InvalidValue)
}

/// A Slot content Frame with its own effects.
fn slot_frame(
    source: StableId,
    frame: &FramePayload,
    stack: Option<&ModifierStack>,
    locked: bool,
) -> Result<FrameInput, SkipReason> {
    let node_effects = frame_effects(frame, stack)?;
    let mut input = frame_input(source, frame, locked).ok_or(SkipReason::InvalidValue)?;
    node_effects.apply(&mut input.node.paint);
    Ok(input)
}

/// The compositing effects of a document Frame, or why the scene cannot draw it. A Frame evaluates only effect modifiers
/// (ADR-0116). Any other kind is unsupported, even when it is off.
fn frame_effects(
    frame: &FramePayload,
    stack: Option<&ModifierStack>,
) -> Result<effects::NodeEffects, SkipReason> {
    if frame.layout_mode.is_some() {
        return Err(SkipReason::LayoutNotEvaluated);
    }
    if matches!(frame.clipping, Clipping::Path(_)) {
        return Err(SkipReason::PathClip);
    }
    if stack.is_some_and(|s| s.entries().iter().any(|e| !effects::is_effect(e.kind))) {
        return Err(SkipReason::UnsupportedModifiers);
    }
    effects::evaluate_effects(stack, true).map_err(effect_skip)
}

/// 활성 Boolean modifier(연산, operand) 목록.
fn boolean_modifiers(stack: Option<&ModifierStack>) -> Vec<(BooleanOp, Vec<StableId>)> {
    stack
        .into_iter()
        .flat_map(ModifierStack::entries)
        .filter(|m| m.enabled)
        .filter_map(|m| match &m.payload {
            ModifierPayload::Boolean { op, operands } => {
                Some((*op, operands.iter().map(|r| r.id()).collect()))
            }
            _ => None,
        })
        .collect()
}

/// node 내용 입력 함수가 평가할 stack: Boolean과 합성 효과 항목을 뺍니다(ADR-0084 결정 7, ADR-0116 결정 2). Text hook이
/// 받는 stack이 이것이므로, node id로 Text를 재는 측정 hook(`SceneSourceOptions::text_measure`)도 이 함수로 같은 stack을
/// 만듭니다.
pub fn content_stack(node: StableId, stack: Option<&ModifierStack>) -> Option<ModifierStack> {
    effects::retain_kinds(node, stack, |kind| {
        kind != ModifierKind::Boolean && !effects::is_effect(kind)
    })
}

/// 효과 평가 실패의 skip 이유.
fn effect_skip(error: effects::EffectError) -> SkipReason {
    match error {
        effects::EffectError::Repeated(_) => SkipReason::UnsupportedModifiers,
        effects::EffectError::InvalidValue(_) => SkipReason::InvalidValue,
    }
}

fn scene_boolean_op(op: BooleanOp) -> SceneBooleanOp {
    match op {
        BooleanOp::Union => SceneBooleanOp::Union,
        BooleanOp::Subtract => SceneBooleanOp::Subtract,
        BooleanOp::Intersect => SceneBooleanOp::Intersect,
        BooleanOp::Exclude => SceneBooleanOp::Exclude,
    }
}

fn path_input(
    id: StableId,
    data: &stellar_document::path::PathData,
    style: &ShapeModifierStyle,
    visible: bool,
    locked: bool,
) -> Option<PathInput> {
    let geometry =
        PathGeometry::new(data.commands().iter().copied().map(scene_command).collect()).ok()?;
    let mut node = NodeInput::new(id, style.transform);
    node.visible = visible;
    node.locked = locked;
    if let Some(color) = style.fill {
        node.paint.fills.push(Paint::Solid(color));
    }
    if let Some(stroke) = style.stroke {
        node.paint.strokes.push(StrokeInput {
            paint: Paint::Solid(stroke.color),
            width: stroke.thickness(),
        });
    }
    let bounds = match crate::bounds::path_control_bounds(&geometry) {
        Some(aabb) => Rect::new(
            Vec2::new(aabb.min_x(), aabb.min_y()).ok()?,
            Size2::new(aabb.width(), aabb.height()).ok()?,
        ),
        None => Rect::new(Vec2::ZERO, Size2::new(0.0, 0.0).ok()?),
    };
    Some(PathInput {
        node,
        layout_rect: bounds,
        geometry,
        fill_rule: match data.winding() {
            WindingRule::NonZero => FillRule::NonZero,
            WindingRule::EvenOdd => FillRule::EvenOdd,
        },
    })
}

/// operand node의 local geometry·채우기 규칙·local transform. `payload`는 값 층을 얹은 operand payload입니다(ADR-0163).
/// operand의 합성 효과는 결과에 흡수되며 쓰지 않습니다.
fn operand_geometry(
    model: &DocumentModel,
    id: StableId,
    payload: &NodePayload,
) -> Option<(PathGeometry, FillRule, Transform2D)> {
    let content = effects::without_effects(id, model.modifier_stack(id));
    let stack = content.as_ref();
    match payload {
        NodePayload::Shape(shape) => {
            let source = shape_source(id, shape, stack, false)?;
            Some((
                source.input.geometry,
                FillRule::NonZero,
                source.input.node.transform,
            ))
        }
        NodePayload::Path(path) => {
            let style = shape_style(stack)?;
            let input = path_input(id, path.data(), &style, true, false)?;
            Some((input.geometry, input.fill_rule, input.node.transform))
        }
        _ => None,
    }
}

/// node 자신의 저장 local transform(Frame transform, 도형·path·image의 modifier Transform).
fn stored_transform(model: &DocumentModel, id: StableId) -> Option<Transform2D> {
    let stack = model.modifier_stack(id);
    match model.payload(id)? {
        NodePayload::Frame(frame) => Some(frame.transform),
        NodePayload::Fragment(_) => Some(Transform2D::identity()),
        NodePayload::ComponentInstance(_) => frame_instance_transform(stack),
        NodePayload::Shape(_)
        | NodePayload::Path(_)
        | NodePayload::Image(_)
        | NodePayload::Text(_) => {
            shape_style(content_stack(id, stack).as_ref()).map(|style| style.transform)
        }
    }
}

/// scene에 그리는 local transform: Layout 규칙 node는 layout 결과 위치를 합성합니다(ADR-0125).
fn local_transform(
    model: &DocumentModel,
    layout: &DocumentLayout,
    id: StableId,
) -> Option<Transform2D> {
    let stored = stored_transform(model, id)?;
    placed_local(model, layout, id, stored)
}

fn placed_local(
    model: &DocumentModel,
    layout: &DocumentLayout,
    id: StableId,
    stored: Transform2D,
) -> Option<Transform2D> {
    match layout.placement(model, id, &stored) {
        Ok(Some(placed)) => Some(placed.transform),
        Ok(None) => Some(stored),
        Err(()) => None,
    }
}

/// 조상 local transform을 합성한 world transform.
fn world_transform(
    model: &DocumentModel,
    layout: &DocumentLayout,
    id: StableId,
) -> Option<Transform2D> {
    let local = stored_transform(model, id)?;
    world_transform_with(model, layout, id, local)
}

/// `local`(저장 local transform)에서 시작해 조상을 합성한 world transform.
fn world_transform_with(
    model: &DocumentModel,
    layout: &DocumentLayout,
    id: StableId,
    local: Transform2D,
) -> Option<Transform2D> {
    let mut world = placed_local(model, layout, id, local)?;
    let mut current = parent_of(model, id);
    while let Some(parent) = current {
        world = world.then(&local_transform(model, layout, parent)?).ok()?;
        current = parent_of(model, parent);
    }
    Some(world)
}

/// 도형 payload를 layout 결과 크기로 바꿉니다. 원점(Ellipse·Polygon bounds 원점)과 Line geometry는 그대로입니다.
fn resized_shape(
    shape: &stellar_document::shape::ShapeGeometry,
    size: Size2,
) -> Option<stellar_document::shape::ShapeGeometry> {
    use stellar_document::shape::{EllipseParams, PolygonParams, RectangleParams, ShapeGeometry};
    Some(match shape {
        ShapeGeometry::Rectangle(rect) => ShapeGeometry::Rectangle(RectangleParams {
            size,
            corner_radius: rect.corner_radius,
        }),
        ShapeGeometry::Ellipse(ellipse) => ShapeGeometry::Ellipse(EllipseParams {
            bounds: Rect::new(ellipse.bounds.origin(), size),
        }),
        ShapeGeometry::Polygon(polygon) => ShapeGeometry::Polygon(
            PolygonParams::new(
                Rect::new(polygon.bounds().origin(), size),
                polygon.sides(),
                stellar_core_types::value::Angle::new(polygon.rotation_degrees()).ok()?,
                polygon.corner_radius(),
            )
            .ok()?,
        ),
        ShapeGeometry::Line(_) => *shape,
    })
}

/// 문서 부모(이름·순서 키를 복제하지 않음).
fn parent_of(model: &DocumentModel, id: StableId) -> Option<StableId> {
    let handle = model.runtime_id(id)?;
    let parent = model.columns().parent(handle)?;
    model.stable_id(parent)
}

/// document 무효화 class를 scene 값으로 옮깁니다.
fn classes(set: InvalidationSet) -> InvalidationClasses {
    InvalidationClasses {
        geometry: set.contains(InvalidationClass::Geometry),
        layout: set.contains(InvalidationClass::Layout),
        paint: set.contains(InvalidationClass::Paint),
    }
}

/// command change set의 scene 무효화(XI.2.1).
///
/// node별 무효화 class를 그대로 옮기고, 잠금 변경(문서 class는 비어 있음)은 hit target 전환, 삽입·삭제는 부모의 구조
/// 변경으로 봅니다.
pub fn scene_invalidations(model: &DocumentModel, changes: &ChangeSet) -> Vec<SceneInvalidation> {
    let mut out = Vec::new();
    for node in changes.changed_nodes() {
        let set = changes
            .node_invalidation(node)
            .unwrap_or(InvalidationSet::EMPTY);
        out.push(SceneInvalidation::Node {
            node,
            origin: InvalidationOrigin::Property,
            classes: classes(set),
        });
    }
    for path in changes.changed_properties() {
        if path.keys() == [node_keys::LOCKED] {
            out.push(SceneInvalidation::HitTarget { node: path.root() });
        }
    }
    for node in changes.inserted_nodes() {
        if let Some(parent) = parent_of(model, node) {
            out.push(SceneInvalidation::Structure { node: parent });
        }
    }
    out
}

/// change set을 source 편집으로 바꿉니다(XI.2.5, ADR-0155 결정 2·3·4).
///
/// 입력이 바뀔 수 있는 node만 **그 node 하나씩** 다시 변환하고, 이전 source와 다른 node만 Upsert, 사라진 node는
/// Remove합니다. 자손 입력은 조상 입력을 읽지 않으므로(위치·크기는 자기 layout 결과와 배치 규칙, 숨김·잠금·world
/// 값은 scene builder가 scope로 전파) 컨테이너의 속성 하나를 바꿔도 자손을 다시 변환하지 않습니다. 다시 변환하는
/// node는 다음입니다.
///
/// - 바뀐 node(삽입 포함), View Variant 표시 patch가 바뀐 node, Boolean 참조가 바뀐 operand와 결과를 다시 계산할 host.
/// - 배치 규칙이 바뀐 자식: 바뀐 컨테이너의 자식 배치 문맥([`ChildContext`])이 마지막 변환 때와 다르면 그 자식
///   (Fragment는 투명하므로 그 아래까지). 기록 종류와 무관하게 값을 비교하므로 modifier 편집이나 자식 하나 삽입·삭제는
///   다른 자식을 다시 변환하지 않습니다. 자식 자신의 `position`·inset 편집은 그 자식의 편집이라 자기 재변환으로
///   잡힙니다(ADR-0154 결정 1).
/// - layout 결과 상자가 바뀐 node 중 마지막 변환에서 상자를 읽은 node([`DocumentSceneSource::layout_free`]에 없는 node).
/// - 인스턴스 소유 node(slot 투영)가 바뀌면 가장 바깥 인스턴스의 가상 subtree 전체.
///
/// source에 새로 들어가는 node는 subtree 전체를 변환하고, 빠지는 node는 이전 source subtree를 지웁니다. 같은 change
/// set에서 그 subtree 밖으로 옮겨 source에 남는 node와 그 자손은 지우지 않습니다. 반대로 빠지거나 새로 들어오는
/// subtree 안으로 옮겨 온 바뀐 node는 이전 기록을 뺍니다(새 subtree 변환이 평가하면 그 기록이 들어감). 자식 목록은
/// 자식 구성·순서·포함 여부가 바뀐 node만 다시 만들고, 나머지는 이전 목록을 그대로 씁니다. layout이 전체를 다시
/// 계산했으면(기본값 세트·측정 hook 변경, 증분 실패 복구) source 전체를 다시 변환해 비교합니다.
///
/// layout은 같은 change set으로 증분 갱신하고([`DocumentLayout::update`]), 편집은 `current.source`에도 적용해 다음
/// change set의 비교 기준을 맞춥니다. 같은 편집을 `IncrementalScene::update`에 넘깁니다.
///
/// 계약: `options.library`는 `current`를 만든 변환([`document_scene_source`])과 같은 컴포넌트 정의 집합이어야 합니다.
/// change set은 문서 변경만 담으므로, 정의만 바뀐 편집(정의 root 크기 등)은 인스턴스 상자·가상 subtree에 반영되지
/// 않습니다. 정의 집합이 바뀌면 처음부터 변환합니다(ADR-0155 교차 검토 개정). debug build는 이 계약을 확인합니다. 정의
/// 집합을 비교하는 비용(정의 node 수에 비례)을 편집마다 내지 않으려고 release는 확인하지 않습니다.
pub fn scene_edits<'a>(
    model: &'a DocumentModel,
    current: &mut DocumentSceneSource,
    changes: &ChangeSet,
    options: SceneSourceOptions<'a>,
) -> Result<Vec<SourceEdit>, SourceError> {
    scene_edits_observed(model, current, changes, options, |_| {})
}

/// Boundaries inside a scene source update. A rejected fast path may revisit
/// a phase. Binding results are caller inputs, not evaluated by this module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SceneEditPhase {
    /// Resolve visibility and effective property inputs.
    Values,
    /// Update layout boxes, including text measurement if required.
    Layout,
    /// Project affected nodes into the scene source.
    Conversion,
}

/// Like [`scene_edits`], reporting the start of each phase to a caller-owned clock.
pub fn scene_edits_observed<'a>(
    model: &'a DocumentModel,
    current: &mut DocumentSceneSource,
    changes: &ChangeSet,
    mut options: SceneSourceOptions<'a>,
    mut enter: impl FnMut(SceneEditPhase),
) -> Result<Vec<SourceEdit>, SourceError> {
    #[cfg(debug_assertions)]
    debug_assert!(
        current.library.as_ref() == options.library,
        "scene_edits: 정의 집합이 바뀌었습니다. document_scene_source로 처음부터 변환해야 합니다(ADR-0155 교차 검토 개정)"
    );
    let root = current.root;
    let removed: BTreeSet<StableId> = changes.removed_nodes().into_iter().collect();
    let inserted: BTreeSet<StableId> = changes.inserted_nodes().into_iter().collect();
    let changed: Vec<StableId> = changes
        .changed_nodes()
        .into_iter()
        .filter(|id| model.contains(*id))
        .collect();
    let mut keys_of: HashMap<StableId, Vec<u32>> = HashMap::new();
    for path in changes.changed_properties() {
        if let [key] = path.keys() {
            keys_of.entry(path.root()).or_default().push(key.0);
        }
    }
    // 부모가 바뀌었을 수 있는 node: 부모 경로 기록, 또는 경로 없는 구조 기록(외부 변경 반영은 옮긴 node를 떼었다 다시
    // 넣으며 경로 없이 기록합니다).
    let reparented = |id: &StableId| {
        keys_of
            .get(id)
            .is_none_or(|keys| keys.contains(&node_keys::PARENT.0))
    };

    // 1. View 소속. 삽입·삭제·부모 변경 node만 고칩니다. View에 들어오거나 나간 subtree는 Boolean host 후보입니다.
    let mut structural = !removed.is_empty() || !inserted.is_empty();
    let mut entered: Vec<StableId> = Vec::new();
    let mut left: Vec<StableId> = Vec::new();
    for id in &removed {
        current.members.remove(id);
    }
    for id in &changed {
        let moved = inserted.contains(id) || reparented(id);
        if !moved {
            continue;
        }
        structural = true;
        let now = locate(model, root, *id).is_some();
        let was = current.members.contains(id);
        if now == was {
            continue;
        }
        if inserted.contains(id) {
            // 삽입한 subtree의 node는 하나씩 삽입 기록이 있습니다.
            current.members.insert(*id);
            entered.push(*id);
            continue;
        }
        let mut stack = vec![*id];
        while let Some(node) = stack.pop() {
            if now {
                current.members.insert(node);
                entered.push(node);
            } else {
                current.members.remove(&node);
                left.push(node);
            }
            stack.extend(model.children_in_order(node));
        }
    }

    // 2. Boolean operand → host 색인: host가 될 수 있는 node(바뀐 node, 지운 node, View를 드나든 node)만 고칩니다.
    let old_operands: BTreeSet<StableId> = current.operand_hosts.keys().copied().collect();
    let candidates: BTreeSet<StableId> = changed
        .iter()
        .chain(&removed)
        .chain(&entered)
        .chain(&left)
        .copied()
        .collect();
    let candidate_hosts = candidates
        .iter()
        .any(|id| !boolean_modifiers(model.modifier_stack(*id)).is_empty());
    let mut operands_changed = false;
    if !current.operand_hosts.is_empty() || candidate_hosts {
        let before = current.operand_hosts.clone();
        for hosts in current.operand_hosts.values_mut() {
            hosts.retain(|host| !candidates.contains(host));
        }
        for host in &candidates {
            if current.members.contains(host) && !removed.contains(host) {
                add_host(model, *host, &mut current.operand_hosts);
            }
        }
        current.operand_hosts.retain(|_, hosts| !hosts.is_empty());
        for hosts in current.operand_hosts.values_mut() {
            hosts.sort_unstable();
            hosts.dedup();
        }
        operands_changed = before != current.operand_hosts;
    }

    enter(SceneEditPhase::Values);
    let touched = changed.iter().chain(&inserted).chain(&removed).copied();
    let (mut value_changed, scalar, direct) =
        current
            .values
            .update(model, &options, touched.clone(), &current.members);
    // The binding index includes changes with no corresponding document edit.
    // Revisit the stored record too when a patch becomes writable or loses its target.
    let mut layout_changed = Vec::new();
    for id in touched.chain(value_changed.iter().copied()) {
        if let Some(change) = current.resolved.refresh(model, &current.values.index, id) {
            layout_changed.push(change);
        }
    }
    layout_changed.sort_unstable_by_key(|(id, _)| *id);
    let mut visibility = variant_visibility(options.variant);
    visibility.extend(&current.resolved.visibility);
    let mut variant_changed: Vec<StableId> = Vec::new();
    for (id, visible) in &visibility {
        if current.variant_visible.get(id) != Some(visible) {
            variant_changed.push(*id);
        }
    }
    for id in current.variant_visible.keys() {
        if !visibility.contains_key(id) {
            variant_changed.push(*id);
        }
    }
    // Only persisted inputs from the same, unmodified model can be reversed.
    // A revision number or document ID alone cannot distinguish a replacement.
    let stable = !variant_changed.is_empty()
        && scalar
        && !structural
        && current.layout.version == Some(model.record_version())
        && current.operand_hosts.is_empty()
        && changed.iter().all(|id| {
            keys_of
                .get(id)
                .is_some_and(|keys| keys == &[node_keys::VISIBLE.0])
        });
    let reusable = stable && direct && layout_changed.is_empty();
    if stable && !direct {
        value_changed.sort_unstable();
        value_changed.dedup();
    }
    variant_changed.extend_from_slice(&value_changed);
    let mut direct_edits = if reusable {
        current.visibility_edits(model, &visibility, &mut variant_changed, &value_changed)
    } else {
        None
    };
    // A transition can mix flow layout, nested Slot projection and unrelated
    // top-level paint. Changing a flow must not force the converter through
    // every unaffected descendant of an independent, free-positioned card.
    let mut independent = Vec::new();
    if stable && direct_edits.is_none() {
        let mut cards: Vec<_> = variant_changed
            .iter()
            .copied()
            .filter(|&id| {
                let key = SceneKey::node(id);
                current.source.parent(key) == Some(SceneKey::node(root))
                    && current.layout_free.contains(&id)
                    && matches!(
                        current.source.get(key).map(|n| &n.kind),
                        Some(SourceKind::Frame(_))
                    )
            })
            .collect();
        independent = current
            .visibility_edits(model, &visibility, &mut cards, &value_changed)
            .unwrap_or_default();
    }
    enter(SceneEditPhase::Layout);
    if direct_edits.is_some()
        && current.layout.previous_visibility.as_ref() == Some(&visibility)
        && current
            .layout
            .reverse_visibility(&visibility, options.text_measure)
            .is_some()
    {
        enter(SceneEditPhase::Conversion);
        let edits = direct_edits.take().expect("checked visibility edits");
        current.source.apply(&edits)?;
        current.layout.previous_visibility =
            Some(std::mem::replace(&mut current.variant_visible, visibility));
        current.last = SceneEditStats {
            layout_free: current.layout.rect_changes().len() as u64,
            ..SceneEditStats::default()
        };
        return Ok(edits);
    }

    // 4. layout 증분 갱신.
    let operands: HashSet<StableId> = current.operand_hosts.keys().copied().collect();
    let mut measured = HashMap::new();
    let mut layout = std::mem::take(&mut current.layout);
    let rebuilds = layout.full_rebuilds();
    let moved = {
        let inputs = LayoutInputs {
            visibility: &visibility,
            operands: &operands,
            library: options.library,
            text_measure: options.text_measure,
        };
        let delta = layout::LayoutDelta {
            values: &current.resolved,
            changed: &layout_changed,
        };
        let mut texts = |id| measure_text(model, delta.values, &mut options, id, &mut measured);
        layout.update_resolved(model, changes, &inputs, &mut texts, delta)
    };
    enter(SceneEditPhase::Conversion);
    let full = layout.full_rebuilds() != rebuilds;
    current.unapplied_variant_patches = current.values.unapplied_variant_patches();
    let before = std::mem::replace(&mut current.variant_visible, visibility);
    // A skipped input may have no conversion record. Check its placement rule
    // once before retaining this transition, including every affected child.
    if reusable
        && !full
        && layout.rect_changes().iter().all(|r| {
            current.layout_free.contains(&r.node)
                || layout.rule(model, r.node) == layout::PlacementRule::Stored
        })
    {
        layout.previous_visibility = Some(before);
        if let Some(edits) = direct_edits {
            current.last = SceneEditStats {
                layout_free: layout.rect_changes().len() as u64,
                ..SceneEditStats::default()
            };
            current.layout = layout;
            current.source.apply(&edits)?;
            return Ok(edits);
        }
    }
    if full {
        // 배치 입력 전체(기본값 세트 등)가 바뀌었을 수 있어 배치 규칙도 모두 다시 판정합니다.
        current.layout = layout;
        return rebuild_all(model, current, options, measured, &old_operands);
    }

    // 5. 다시 변환할 node(`own`)와 자식 목록만 다시 만들 node(`relist`).
    let mut stats = SceneEditStats::default();
    let mut own: BTreeSet<StableId> = changed.iter().copied().collect();
    own.extend(variant_changed.iter().copied());
    let mut relist: BTreeSet<StableId> = BTreeSet::new();
    for id in &inserted {
        if let Some(parent) = parent_of(model, *id) {
            relist.insert(parent);
        }
    }
    for id in &removed {
        if let Some(parent) = current.source.parent(SceneKey::node(*id)) {
            relist.insert(parent.id());
        }
    }
    for id in &changed {
        let keys = keys_of.get(id);
        // 부모·순서 경로가 있으면 옮긴 node입니다. 경로 없는 구조 기록(modifier 변경, 자식 삽입·삭제, 외부 변경 반영의
        // 떼었다 다시 넣기)은 이전 source의 부모·이웃과 비교해 실제로 자리가 바뀐 때만 목록을 다시 만듭니다(형제 수와
        // 무관).
        let moved_here = match keys {
            Some(keys) => keys
                .iter()
                .any(|k| *k == node_keys::PARENT.0 || *k == node_keys::ORDER_KEY.0),
            None => !same_place(model, &current.source, *id),
        };
        if moved_here {
            if let Some(parent) = parent_of(model, *id) {
                relist.insert(parent);
            }
            if let Some(parent) = current.source.parent(SceneKey::node(*id)) {
                relist.insert(parent.id());
            }
        }
        // 자식의 배치 규칙은 컨테이너 문맥으로 정해집니다. source에 있던 node의 문맥이 마지막 변환 때와 다를 때만 자식을
        // 다시 변환합니다. 기록 종류(경로 유무)와 무관하게 값을 비교하므로 modifier 편집이나 자식 하나 삽입·삭제는 자식
        // 수와 무관합니다. leaf가 컨테이너가 된 경우(저장한 문맥 없음)도 여기서 자식을 넣습니다.
        if current.source.get(SceneKey::node(*id)).is_some() {
            if let Some(context) = child_context(model, *id) {
                if current.child_contexts.get(id) != Some(&context) {
                    push_rule_children(model, *id, &mut own);
                }
            }
        }
    }
    // Boolean operand 여부가 바뀐 node는 source에서 빠지거나 다시 들어갑니다.
    let new_operands: BTreeSet<StableId> = current.operand_hosts.keys().copied().collect();
    for operand in old_operands.symmetric_difference(&new_operands) {
        if model.contains(*operand) {
            own.insert(*operand);
        }
    }
    // operand나 host 자신·조상이 움직이면(조상 transform·layout 이동 포함) host local 좌표의 operand 값이 달라질 수
    // 있습니다. 지운 operand도 host 결과에서 빠져야 합니다.
    if !current.operand_hosts.is_empty() {
        let mut touched: BTreeSet<StableId> = changed.iter().copied().collect();
        touched.extend(moved.iter().copied());
        touched.extend(variant_changed.iter().copied());
        for (operand, hosts) in &current.operand_hosts {
            let hit = removed.contains(operand)
                || std::iter::once(*operand)
                    .chain(hosts.iter().copied())
                    .any(|node| self_or_ancestor_in(model, node, &touched));
            if hit {
                own.extend(hosts.iter().copied());
            }
        }
    }
    for id in &moved {
        if own.contains(id) {
            continue;
        }
        if current.layout_free.contains(id) {
            stats.layout_free += 1;
        } else {
            own.insert(*id);
        }
    }

    // 6. 처리 대상: View 안 node를 깊이 순으로. 인스턴스 소유 node는 가장 바깥 인스턴스 전체로 바꿉니다.
    for edit in &independent {
        if let Some(key) = edit.key() {
            own.remove(&key.id());
        }
    }
    let mut work: BTreeMap<(usize, StableId), (bool, bool)> = BTreeMap::new();
    for (id, is_own) in own
        .iter()
        .map(|id| (*id, true))
        .chain(relist.iter().map(|id| (*id, false)))
    {
        if removed.contains(&id) || !model.contains(id) {
            continue;
        }
        let Some(place) = locate(model, root, id) else {
            continue;
        };
        let (target, depth, is_own) = match place.instance {
            Some((instance, depth)) => (instance, depth, true),
            None => (id, place.depth, is_own),
        };
        let entry = work.entry((depth, target)).or_insert((false, false));
        if is_own {
            entry.0 = true;
        } else {
            entry.1 = true;
        }
    }

    let mut converter = Converter::new(
        model,
        &mut options,
        &layout,
        &current.operand_hosts,
        &current.members,
        &current.variant_visible,
        &current.values,
        measured,
    );
    // 새 source에서의 포함 여부(처리한 node만). 처리하지 않은 node는 이전 source와 같습니다.
    let mut present: HashMap<StableId, bool> = HashMap::new();
    // subtree 전체를 새로 정한 node(새로 들어온 subtree, 빠진 subtree, 인스턴스).
    let mut covered: HashSet<StableId> = HashSet::new();
    let mut upserts: BTreeMap<SceneKey, SourceNode> = BTreeMap::new();
    let mut containers: BTreeMap<StableId, SourceKind> = BTreeMap::new();
    // 이전 source에서 subtree를 지울 node. 지울 key는 새 source가 다 정해진 뒤(8단계) 고릅니다. 한 change set에서
    // 자식이 다른 자리로 옮겨 남을 수 있기 때문입니다.
    let mut gone_roots: Vec<SceneKey> = Vec::new();
    // 이전 기록을 지울 변환 owner, 빠진 source subtree의 문서 node.
    let mut reconverted: Vec<StableId> = Vec::new();
    let mut dropped: Vec<StableId> = Vec::new();
    let source = &current.source;
    let was_present = |id: StableId| source.get(SceneKey::node(id)).is_some();
    let now_present = |present: &HashMap<StableId, bool>, id: StableId| {
        present.get(&id).copied().unwrap_or_else(|| was_present(id))
    };
    for ((_, id), (is_own, needs_list)) in work {
        if !covered.is_empty() && self_or_ancestor_covered(model, id, &covered) {
            // 덮은 조상의 처리가 이 node의 결과를 정합니다. 바뀐 node는 같은 change set에서 그 subtree로 옮겨 왔을 수
            // 있습니다(이전 자리의 기록이 남음). 빠진 subtree나 새 subtree의 skip된 node 아래라 평가되지 않으면 기록이
            // 없어야 하므로 이전 기록·배치 기록을 뺍니다. 새 subtree 변환이 이 node를 평가했으면 그 기록이 뒤에
            // 들어갑니다.
            if is_own {
                dropped.push(id);
            }
            continue;
        }
        let parent = parent_of(model, id);
        let key = SceneKey::node(id);
        let was = was_present(id);
        if id != root && !parent.is_some_and(|p| now_present(&present, p)) {
            // 부모가 source에 없으면 이 node도 들어갈 수 없고 평가하지도 않습니다(전체 변환과 같이 skip 기록도 없음).
            // 이전에 있었으면(source에 없는 부모 아래로 옮김) 이전 subtree를 지웁니다.
            present.insert(id, false);
            reconverted.push(id);
            if was {
                covered.insert(id);
                gone_roots.push(key);
            }
            continue;
        }
        if !is_own {
            if was && needs_list {
                if let Some(previous) = source.get(key) {
                    containers
                        .entry(id)
                        .or_insert_with(|| previous.kind.clone());
                }
            }
            continue;
        }
        reconverted.push(id);
        match converter.node(id) {
            None => {
                present.insert(id, false);
                if was {
                    covered.insert(id);
                    gone_roots.push(key);
                    if let Some(parent) = parent {
                        relist.insert(parent);
                    }
                }
            }
            Some(converted) => {
                present.insert(id, true);
                if !was {
                    // 새로 들어온 node: subtree 전체를 변환합니다.
                    covered.insert(id);
                    let mut nodes = Vec::new();
                    match converted {
                        Converted::Leaf(node) => nodes.push((key, node)),
                        Converted::Instance(virtual_nodes) => nodes.extend(virtual_nodes),
                        Converted::Container(kind) => {
                            let children = model
                                .children_in_order(id)
                                .into_iter()
                                .filter_map(|child| converter.subtree(child, &mut nodes))
                                .collect();
                            nodes.push((key, SourceNode::with_children(kind, children)));
                        }
                    }
                    // 새로 들어온 subtree node의 이전 기록(있다면)은 이번 결과로 바꿉니다.
                    reconverted.extend(nodes.iter().map(|(k, _)| k.id()));
                    upserts.extend(nodes);
                    if let Some(parent) = parent {
                        relist.insert(parent);
                    }
                    continue;
                }
                match converted {
                    Converted::Leaf(node) => {
                        upserts.insert(key, node);
                    }
                    Converted::Instance(virtual_nodes) => {
                        covered.insert(id);
                        gone_roots.push(key);
                        upserts.extend(virtual_nodes);
                    }
                    Converted::Container(kind) => {
                        containers.insert(id, kind);
                    }
                }
            }
        }
    }
    let converted_records = std::mem::take(&mut converter.skipped);
    let free = std::mem::take(&mut converter.free);
    let contexts = std::mem::take(&mut converter.contexts);
    stats.converted = converter.converted;
    // 처리 중 자식 포함 여부가 바뀐 부모도 자식 목록을 다시 만듭니다.
    for id in &relist {
        // 다시 변환한 node는 위에서 정했습니다(Leaf는 목록이 없음).
        if containers.contains_key(id)
            || present.contains_key(id)
            || !current.members.contains(id)
            || self_or_ancestor_covered(model, *id, &covered)
        {
            continue;
        }
        if let Some(previous) = source.get(SceneKey::node(*id)) {
            if previous.kind.allows_children() {
                containers.insert(*id, previous.kind.clone());
            }
        }
    }
    // 7. 자식 목록: 구성이 바뀐 node만 다시 만들고 나머지는 이전 목록을 씁니다.
    for (id, kind) in containers {
        if covered.contains(&id) || !now_present(&present, id) {
            continue;
        }
        let key = SceneKey::node(id);
        let previous = source.get(key);
        let rebuild = relist.contains(&id)
            || previous.is_none_or(|node| !node.kind.allows_children() && kind.allows_children());
        let children = if rebuild {
            stats.relisted += 1;
            model
                .children_in_order(id)
                .into_iter()
                .filter(|child| now_present(&present, *child))
                .map(SceneKey::node)
                .collect()
        } else {
            previous
                .map(|node| node.children.clone())
                .unwrap_or_default()
        };
        upserts.insert(key, SourceNode::with_children(kind, children));
    }
    // 8. 편집: 이전과 다른 node만 Upsert. 새 목록에서 빠진 자식(지운 node·빠진 node·다른 부모로 간 node 제외)도
    //    source에서 지웁니다.
    // 자식 목록이 그대로인 node(대부분)는 자식 이동·제거와 무관하므로 목록이 바뀐 node만 봅니다.
    let relisted: Vec<(&SceneKey, &SourceNode)> = upserts
        .iter()
        .filter(|(key, node)| {
            source
                .get(**key)
                .is_none_or(|previous| previous.children != node.children)
        })
        .collect();
    let listed: HashSet<SceneKey> = relisted
        .iter()
        .flat_map(|(_, node)| node.children.iter().copied())
        .collect();
    for id in &removed {
        gone_roots.push(SceneKey::node(*id));
        dropped.push(*id);
    }
    gone_roots.extend(left.iter().map(|id| SceneKey::node(*id)));
    for (key, _) in &relisted {
        if let Some(previous) = source.get(**key) {
            gone_roots.extend(previous.children.iter().copied());
        }
    }
    // 새 source에 남는 key(다시 넣은 node, 다시 만든 목록의 자식)는 그 subtree와 함께 지우지 않습니다. 빠지는 부모
    // 밖으로 같은 change set에서 옮긴 컨테이너는 이전 자식 목록을 그대로 쓰므로 그 자손도 남습니다.
    let kept = |key: &SceneKey| upserts.contains_key(key) || listed.contains(key);
    let mut gone_set: BTreeSet<SceneKey> = BTreeSet::new();
    let mut gone: Vec<SceneKey> = Vec::new();
    for key in gone_roots {
        collect_gone(source, key, &kept, &mut gone_set, &mut gone);
    }
    let mut edits = Vec::new();
    for (key, node) in upserts {
        if source.get(key) != Some(&node) {
            edits.push(SourceEdit::upsert(key, node));
        }
    }
    if !independent.is_empty() {
        edits.append(&mut independent);
        edits.sort_unstable_by_key(SourceEdit::key);
    }
    // View root가 빠지거나 다시 들어오면 root 목록도 바꿉니다(전체 변환과 같은 결과).
    let root_now = now_present(&present, root);
    if root_now != was_present(root) {
        let roots = if root_now {
            vec![SceneKey::node(root)]
        } else {
            Vec::new()
        };
        edits.push(SourceEdit::SetRoots(roots));
    }
    edits.extend(gone.into_iter().map(SourceEdit::Remove));
    // 9. skip 기록·배치 문맥: 다시 변환한 node(이번에 기록을 쓴 node 포함)와 빠진 node(와 그 자식)의 이전 기록을
    //    빼고 이번 기록을 넣은 뒤, 바뀐 key를 남은 기록으로 정합니다. View 밖으로 나간 node는 source에 없던 node(skip된
    //    node, 그 node가 Boolean host면 operand 기록 포함)도 기록을 뺍니다. 전체 변환은 View 밖 node를 보지 않습니다.
    //    덮인 subtree로 옮겨 온 node(6단계)도 기록을 뺍니다.
    dropped.extend(gone_set.iter().map(|key| key.id()));
    dropped.extend(left.iter().copied());
    reconverted.extend(converted_records.iter().map(|(_, _, owner)| *owner));
    current.layout = layout;
    let mut dirty = Vec::new();
    for id in reconverted {
        current.drop_owned(id, &mut dirty);
    }
    for id in dropped {
        current.drop_owned(id, &mut dirty);
        current.layout_free.remove(&id);
        current.child_contexts.remove(&id);
        if model.contains(id) {
            for child in model.children_in_order(id) {
                if !present.get(&child).copied().unwrap_or(false) {
                    current.drop_owned(child, &mut dirty);
                }
            }
        }
    }
    current.absorb_records(converted_records, &mut dirty);
    current.settle_records(model, dirty);
    current.absorb_free(free);
    current.absorb_contexts(contexts);
    current.source.apply(&edits)?;
    refresh_operands(
        model,
        current,
        &old_operands,
        structural || operands_changed,
    );
    current.last = stats;
    Ok(edits)
}

/// layout이 전체를 다시 계산한 뒤: source 전체를 다시 변환해 이전 source와 비교합니다.
fn rebuild_all<'a>(
    model: &'a DocumentModel,
    current: &mut DocumentSceneSource,
    mut options: SceneSourceOptions<'a>,
    measured: HashMap<StableId, TextInput>,
    old_operands: &BTreeSet<StableId>,
) -> Result<Vec<SourceEdit>, SourceError> {
    let root = current.root;
    let (members, operand_hosts) = tree_index(model, root);
    current.members = members;
    current.operand_hosts = operand_hosts;
    let visibility = current.variant_visible.clone();
    let mut converter = Converter::new(
        model,
        &mut options,
        &current.layout,
        &current.operand_hosts,
        &current.members,
        &visibility,
        &current.values,
        measured,
    );
    let mut nodes = Vec::new();
    let top = converter.subtree(root, &mut nodes);
    let records = std::mem::take(&mut converter.skipped);
    let free = std::mem::take(&mut converter.free);
    let contexts = std::mem::take(&mut converter.contexts);
    let converted = converter.converted;
    let fresh: BTreeMap<SceneKey, SourceNode> = nodes.into_iter().collect();
    let mut edits = Vec::new();
    for (key, node) in &fresh {
        if current.source.get(*key) != Some(node) {
            edits.push(SourceEdit::upsert(*key, node.clone()));
        }
    }
    let mut old = Vec::new();
    collect_keys(&current.source, SceneKey::node(root), &mut old);
    for key in old {
        if !fresh.contains_key(&key) {
            edits.push(SourceEdit::Remove(key));
        }
    }
    let roots: Vec<SceneKey> = top.into_iter().collect();
    if current.source.roots() != roots.as_slice() {
        edits.push(SourceEdit::SetRoots(roots));
    }
    current.skipped.clear();
    current.skip_writers.clear();
    current.owned_skips.clear();
    current.layout_free.clear();
    current.child_contexts.clear();
    let mut dirty = Vec::new();
    current.absorb_records(records, &mut dirty);
    current.settle_records(model, dirty);
    current.absorb_free(free);
    current.absorb_contexts(contexts);
    current.source.apply(&edits)?;
    refresh_operands(model, current, old_operands, true);
    current.last = SceneEditStats {
        converted,
        relisted: 0,
        layout_free: 0,
        full: true,
    };
    Ok(edits)
}

/// View root 아래 위치: root부터 깊이와, 문서 조상 중 가장 바깥 ComponentInstance(자신 제외)와 그 깊이.
struct Located {
    depth: usize,
    instance: Option<(StableId, usize)>,
}

/// `id`가 View root subtree에 있으면 위치를 돌려줍니다.
fn locate(model: &DocumentModel, root: StableId, id: StableId) -> Option<Located> {
    let mut chain = Vec::new();
    let mut current = id;
    while current != root {
        current = parent_of(model, current)?;
        chain.push(current);
    }
    let depth = chain.len();
    // chain: 부모부터 root까지. 가장 바깥(root에 가까운) 인스턴스를 고릅니다.
    let instance = chain
        .iter()
        .enumerate()
        .rev()
        .find(|(_, node)| {
            matches!(
                model.payload(**node),
                Some(NodePayload::ComponentInstance(_))
            )
        })
        .map(|(at, node)| (*node, depth - at - 1));
    Some(Located { depth, instance })
}

/// 자식의 배치 규칙을 정하는 컨테이너 값(ADR-0155 결정 2). 자식의 배치 규칙(`layout::placement_rule`)은 배치 판정
/// `commands::arrange::align::placement`(ADR-0154 결정 1)입니다. 그 판정은 자식 자신의 값(`classify`: 풀린
/// `position`, `position`·inset 명시 여부)과 컨테이너 문맥(`container_flow`)으로 정해집니다. 자식 자신의 값은 자식의
/// 편집이라 자기 재변환으로 잡히므로, 여기에는 컨테이너 쪽 입력만 둡니다: Fragment를 건너뛴 첫 상자 조상의 종류,
/// 옛 `layout_mode`, 명시 `display`·`flex-direction`·`flex-wrap`. 옛 `layout_mode` Frame은 흐름 컨테이너가 아니지만
/// (`FlowParent::Legacy`) 그 값도 비교에 넣습니다(비교 범위가 넓어질 뿐임). 기본값 세트가 바뀌면 source 전체를 다시
/// 변환하므로 세트는 넣지 않고 명시 값만 둡니다.
#[derive(Debug, Clone, PartialEq)]
struct ChildContext {
    /// 상자 조상이 Frame인지.
    frame: bool,
    /// 옛 `layout_mode` 참조 Frame인지.
    legacy: bool,
    /// 상자 조상 layout record의 명시 `display`·`flex-direction`·`flex-wrap`.
    flow: [Option<stellar_document::layout_record::LayoutValue>; 3],
}

/// `id`가 컨테이너(Frame·Fragment)면 그 자식이 보는 [`ChildContext`]. 컨테이너가 아니면 `None`.
fn child_context(model: &DocumentModel, id: StableId) -> Option<ChildContext> {
    use stellar_document::layout_record::LayoutLonghand;
    if !matches!(
        model.payload(id)?,
        NodePayload::Frame(_) | NodePayload::Fragment(_)
    ) {
        return None;
    }
    // Fragment는 상자가 없으므로 그 위 첫 상자 조상이 컨테이너입니다.
    let mut container = Some(id);
    while let Some(node) = container {
        if !matches!(model.payload(node), Some(NodePayload::Fragment(_))) {
            break;
        }
        container = parent_of(model, node);
    }
    let not_frame = ChildContext {
        frame: false,
        legacy: false,
        flow: [None, None, None],
    };
    let Some(container) = container else {
        return Some(not_frame);
    };
    let Some(NodePayload::Frame(frame)) = model.payload(container) else {
        return Some(not_frame);
    };
    let record = model.layout_record(container);
    let value = |longhand: LayoutLonghand| record.and_then(|r| r.get(longhand).cloned());
    Some(ChildContext {
        frame: true,
        legacy: frame.layout_mode.is_some(),
        flow: [
            value(LayoutLonghand::Display),
            value(LayoutLonghand::FlexDirection),
            value(LayoutLonghand::FlexWrap),
        ],
    })
}

/// `id`의 자식(Fragment 자식은 그 아래까지)을 `out`에 더합니다.
fn push_rule_children(model: &DocumentModel, id: StableId, out: &mut BTreeSet<StableId>) {
    let mut stack = model.children_in_order(id);
    while let Some(child) = stack.pop() {
        out.insert(child);
        if matches!(model.payload(child), Some(NodePayload::Fragment(_))) {
            stack.extend(model.children_in_order(child));
        }
    }
}

/// source에 있는 `id`가 문서에서도 같은 부모 아래 같은 자리(source 목록의 앞·뒤 이웃 사이)에 있는지. 이웃만 비교하므로
/// 형제 수와 무관합니다. 함께 옮긴 형제는 그 형제의 기록이 따로 확인합니다. source에 없는 node는 목록에 없으므로 참입니다
/// (포함 여부가 바뀌면 처리 중 부모 목록을 다시 만듭니다).
fn same_place(model: &DocumentModel, source: &SceneSource, id: StableId) -> bool {
    let Some((parent, index)) = source.position(SceneKey::node(id)) else {
        return true;
    };
    if parent_of(model, id) != Some(parent.id()) {
        return false;
    }
    let Some(list) = source.get(parent).map(|node| &node.children) else {
        return false;
    };
    let order = |node: StableId| {
        model
            .runtime_id(node)
            .and_then(|handle| model.columns().order_key(handle))
            .map(|key| (key, node))
    };
    let Some(own) = order(id) else {
        return false;
    };
    let before = index
        .checked_sub(1)
        .and_then(|i| list.get(i))
        .map(|key| order(key.id()));
    let after = list.get(index + 1).map(|key| order(key.id()));
    before.is_none_or(|b| b.is_some_and(|b| b < own))
        && after.is_none_or(|a| a.is_some_and(|a| own < a))
}

/// `node`나 조상이 `covered`에 있는지.
fn self_or_ancestor_covered(
    model: &DocumentModel,
    node: StableId,
    covered: &HashSet<StableId>,
) -> bool {
    let mut current = Some(node);
    while let Some(id) = current {
        if covered.contains(&id) {
            return true;
        }
        current = parent_of(model, id);
    }
    false
}

/// `node` 자신이나 조상이 `set`에 있는지.
fn self_or_ancestor_in(model: &DocumentModel, node: StableId, set: &BTreeSet<StableId>) -> bool {
    let mut current = Some(node);
    while let Some(id) = current {
        if set.contains(&id) {
            return true;
        }
        current = parent_of(model, id);
    }
    false
}

fn collect_keys(source: &SceneSource, key: SceneKey, out: &mut Vec<SceneKey>) {
    let Some(node) = source.get(key) else {
        return;
    };
    out.push(key);
    for child in &node.children {
        collect_keys(source, *child, out);
    }
}

/// `key`의 이전 source subtree에서 새 source에 남지 않는 key를 pre-order로 `out`에 모읍니다(`seen`에 있는 key는
/// 이미 모았으므로 건너뜀). 새 source에 남는 key(`kept`)는 그 subtree와 함께 건너뜁니다. 남는 node의 자식은 그 node의
/// 새 항목이 정합니다. 이전 목록을 그대로 쓰면 자식도 남고, 다시 만든 목록에서 빠진 자식은 그 목록의 이전 자식으로 따로
/// 모읍니다.
fn collect_gone(
    source: &SceneSource,
    key: SceneKey,
    kept: &dyn Fn(&SceneKey) -> bool,
    seen: &mut BTreeSet<SceneKey>,
    out: &mut Vec<SceneKey>,
) {
    if kept(&key) || seen.contains(&key) {
        return;
    }
    let Some(node) = source.get(key) else {
        return;
    };
    seen.insert(key);
    out.push(key);
    for child in &node.children {
        collect_gone(source, *child, kept, seen, out);
    }
}

/// root까지의 (OrderKey, StableId) 경로(root 쪽부터). 사전식 순서가 문서 pre-order입니다.
fn document_path(model: &DocumentModel, id: StableId) -> Vec<(&OrderKey, StableId)> {
    let mut path = Vec::new();
    let mut current = Some(id);
    while let Some(node) = current {
        let Some(handle) = model.runtime_id(node) else {
            break;
        };
        if let Some(key) = model.columns().order_key(handle) {
            path.push((key, node));
        }
        current = model
            .columns()
            .parent(handle)
            .and_then(|parent| model.stable_id(parent));
    }
    path.reverse();
    path
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod edit_tests;
