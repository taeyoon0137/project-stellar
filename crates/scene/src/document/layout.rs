//! 문서 → layout 입력 → scene 배치 (ADR-0125, ADR-0086 결정 3 후속, IX.11.9, XII.10.24).
//!
//! [`DocumentLayout`]은 View root subtree의 layout 입력을 문서에서 만들고 [`IncrementalLayout`]으로 계산한 결과를
//! 보관합니다. scene 변환([`super::document_scene_source`], [`super::scene_edits`])은 이 결과 하나로 node 위치·크기를
//! 정합니다. 같은 layout 계산을 다른 곳에서 따로 하지 않습니다.
//!
//! # 입력 규칙
//!
//! - 값: node마다 활성 기본값 세트로 푼 선언 목록(`style_defaults::resolve` → `ResolvedLayout::declarations`)을
//!   `stellar_layout::declared::style_from_declarations`로 옮깁니다(ADR-0086 결정 8). 엔진이 생략값을 채우지 않습니다.
//! - tree: Fragment는 `stellar_layout::view`가 펼칩니다([`build_layout_tree`], [`flatten_children`]). 숨긴 node(문서
//!   `visible`과 View Variant 표시 patch)와 Boolean operand(결과에 흡수됨)는 `display: none`입니다. 옛 `layout_mode`
//!   Frame과 ComponentInstance는 자식을 넣지 않습니다(scene이 그 subtree를 따로 다룸).
//! - 콘텐츠: Text는 텍스트 측정 hook(`SceneSourceOptions::text_measure`)이 있으면 그 hook으로, 없으면 scene Text hook이
//!   낸 줄바꿈 없는 크기(max-content)로 잽니다. Line·Path는 geometry bounds, ComponentInstance는 정의 root Frame
//!   크기입니다. payload 크기 종류(Frame·Rectangle·Ellipse·Polygon·Image)는 명시 `width`·`height`입니다.
//!
//! # 배치 규칙([`PlacementRule`])
//!
//! 규칙은 내보내기·조회와 같은 판정 `commands::arrange::align::placement` 하나에서 나옵니다(ADR-0154 결정 1).
//!
//! - **Layout**: 판정 `flow`(흐름 컨테이너 flex·grid의 정적 위치 자식, `position`을 명시한 정적 위치 node)와 `inset`
//!   (`position`이나 inset을 명시한 absolute node). 위치는 layout 결과 border box 원점이고, 저장 transform(Frame
//!   transform, 도형 Transform modifier, 인스턴스 배치)은 그 뒤 CSS `translate`·`transform`처럼 합성합니다
//!   (`css_node_transform`, origin `0 0`). 크기는 layout 결과 크기입니다. ComponentInstance 상자는 정의 root 크기가
//!   명시 `width`·`height`입니다(ADR-0154 결정 3).
//! - **Stored**: 판정 `free`, 그 밖의 자식(옛 자유 배치). IX.11.9 migration 전 위치 원본이 저장 transform이므로 이전처럼 저장
//!   transform·payload 크기로 그립니다. layout 입력에서는 `position: absolute; left: 0; top: 0`으로 두어 부모 흐름에
//!   참여하지 않게 합니다. migration이 그 node에 `position: absolute; left; top`과 선형 `transform`을 쓰면 Layout
//!   규칙으로 같은 화면 위치에 그려집니다.
//! - **Root**: View root는 캔버스 배치(저장 transform)와 payload 크기입니다.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

pub use stellar_layout as engine;

use stellar_commands::arrange::align::{
    self as placement, classify, container_context, instance_layout_record, FlowParent, Placement,
    PlacementInput,
};
use stellar_commands::change::{node_keys, ChangeSet};
use stellar_core_types::ids::StableId;
use stellar_core_types::value::{Length, Size2, Transform2D};
use stellar_document::component::definition::ComponentLibrary;
use stellar_document::component::instance::placed_free_frame;
use stellar_document::css::style_defaults::{resolve, resolve_longhand, FlatSet};
use stellar_document::frame::keys as frame_keys;
use stellar_document::layout_record::{payload_size, LayoutLonghand, LayoutValue};
use stellar_document::model::{DocumentModel, RecordStamp};
use stellar_document::node_kind::NodeKind;
use stellar_document::records::NodePayload;
use stellar_document::shape::ShapeGeometry;
use stellar_layout::declared::style_from_declarations;
use stellar_layout::error::LayoutError;
use stellar_layout::incremental::{IncrementalLayout, LayoutEdit, UpdateStats};
use stellar_layout::input::{IntrinsicContent, LayoutChild, LayoutContent, LayoutNode};
use stellar_layout::intrinsic::{
    ContentMeasurer, DefaultMeasurer, IntrinsicSize, MeasureError, MeasureRequest, MeasuredContent,
    TextHookMeasurer, TextIntrinsic, TextLayoutHook,
};
use stellar_layout::output::LayoutBox;
use stellar_layout::style::{Display, LayoutStyle, LengthPercentageAuto, Position};
use stellar_layout::transform::css_node_transform;
use stellar_layout::view::{
    build_layout_tree, flatten_children, view_order_keys, LayoutSource, SourceNode,
};

use crate::source::{FastMap, FastSet};

/// node 하나의 위치·크기 원천(모듈 문서).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlacementRule {
    /// View root: 캔버스 배치(저장 transform)와 payload 크기.
    Root,
    /// 옛 자유 배치: 저장 transform과 payload 크기.
    Stored,
    /// layout 결과 위치·크기.
    Layout,
}

/// `id`의 배치 규칙. `set`은 활성 기본값 세트입니다. 판정은 scene·내보내기·조회가 함께 쓰는
/// `commands::arrange::align::placement` 하나입니다(ADR-0154 결정 1): Flow·Inset은 Layout, Free는 Stored입니다.
pub fn placement_rule(
    model: &DocumentModel,
    set: &FlatSet,
    root: StableId,
    id: StableId,
) -> PlacementRule {
    rule_of(placement::placement(model, set, root, id))
}

fn rule_of(placement: Placement) -> PlacementRule {
    match placement {
        Placement::Root => PlacementRule::Root,
        Placement::Flow | Placement::Inset => PlacementRule::Layout,
        Placement::Free => PlacementRule::Stored,
    }
}

/// layout 결과 border box 원점과 저장 local transform을 CSS 순서로 합성합니다(IX.11.9 `css_node_transform`, origin
/// `0 0`). `transform-origin` longhand는 아직 저장하지 않아 언제나 `0 0`입니다.
pub fn placed_transform(layout_box: &LayoutBox, stored: &Transform2D) -> Option<Transform2D> {
    let rect = layout_box.local_rect();
    css_node_transform(
        (rect.x().to_px_f32().get(), rect.y().to_px_f32().get()),
        (0.0, 0.0),
        stored,
    )
    .ok()
}

/// layout 결과 border box 크기.
pub fn box_size(layout_box: &LayoutBox) -> Option<Size2> {
    let rect = layout_box.local_rect();
    Size2::new(
        rect.width().to_px_f32().get(),
        rect.height().to_px_f32().get(),
    )
    .ok()
}

mod reversal;
use super::resolved::LayoutValues;

/// Resolved payloads and the boxes that changed outside the persisted change set.
#[derive(Clone, Copy)]
pub(super) struct LayoutDelta<'a> {
    pub values: &'a LayoutValues,
    pub changed: &'a [(StableId, Option<NodePayload>)],
}

/// layout 입력을 만들 때 쓰는 scene 변환 값.
pub struct LayoutInputs<'a> {
    /// View Variant 표시 patch(node → 표시 여부).
    pub visibility: &'a HashMap<StableId, bool>,
    /// Boolean operand(결과에 흡수되어 상자가 없음).
    pub operands: &'a HashSet<StableId>,
    /// ComponentInstance 정의 집합(인스턴스 크기).
    pub library: Option<&'a ComponentLibrary>,
    /// 텍스트 측정 hook(줄바꿈 측정). 없으면 [`TextSizes`]의 max-content 크기를 씁니다.
    pub text_measure: Option<&'a dyn TextLayoutHook>,
}

/// Text node의 줄바꿈 없는(max-content) 크기를 재는 함수(scene Text hook). 잴 수 없으면 `None`입니다.
pub type TextSizes<'m> = dyn FnMut(StableId) -> Option<Size2> + 'm;

/// layout 원천 읽기 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutSourceError {
    /// node.
    pub node: StableId,
    /// 이유.
    pub reason: String,
}

impl fmt::Display for LayoutSourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "node {}: {}", self.node, self.reason)
    }
}

/// 문서 View root subtree의 layout 원천(`stellar_layout::view::LayoutSource`).
struct DocumentSource<'a> {
    model: &'a DocumentModel,
    root: StableId,
    set: &'a FlatSet,
    inputs: &'a LayoutInputs<'a>,
    values: &'a LayoutValues,
    texts: &'a HashMap<StableId, Size2>,
    /// payload 크기(없으면 `None`)·종류·배치 규칙이 같고 record가 없는 node의 style(대부분의 node). 크기가 없는
    /// 종류(Line·Path·Text …)와 0×0 크기는 다른 key입니다.
    styles: RefCell<FastMap<StyleKey, LayoutStyle>>,
    /// 상자 컨테이너 → 자식 배치 문맥(`container_context`). 형제마다 컨테이너 longhand를 다시 풀지 않습니다(ADR-0168
    /// 결정 3).
    containers: RefCell<FastMap<StableId, FlowParent>>,
}

/// record 없는 node style cache key: (종류, payload 크기 bit, Stored 규칙인지).
type StyleKey = (NodeKind, Option<(u32, u32)>, bool);

impl DocumentSource<'_> {
    fn error(node: StableId, reason: impl Into<String>) -> LayoutSourceError {
        LayoutSourceError {
            node,
            reason: reason.into(),
        }
    }

    fn visible(&self, id: StableId) -> Option<bool> {
        let fields = self
            .model
            .runtime_id(id)
            .and_then(|r| self.model.columns().get(r))?;
        Some(
            self.inputs
                .visibility
                .get(&id)
                .copied()
                .unwrap_or(fields.visible),
        )
    }

    fn payload(&self, id: StableId) -> Result<&NodePayload, LayoutSourceError> {
        self.values
            .payload(self.model, id)
            .ok_or_else(|| Self::error(id, "payload가 없습니다"))
    }

    /// ComponentInstance 정의 root Frame의 크기. 정의를 찾지 못하면 `None`입니다.
    fn definition_size(&self, payload: &NodePayload) -> Option<Size2> {
        let NodePayload::ComponentInstance(instance) = payload else {
            return None;
        };
        let entry = self.inputs.library?.get(instance.component())?;
        let tree = entry.tree();
        let root = tree.node(tree.tree_root()?)?;
        placed_free_frame(root, None).map(|frame| frame.size)
    }

    /// 활성 세트로 푼 style에 배치 규칙을 더합니다.
    fn style(&self, id: StableId, payload: &NodePayload) -> Result<LayoutStyle, LayoutSourceError> {
        let instance;
        let record = match payload {
            // 인스턴스 상자는 정의 root Frame 크기가 명시 width·height입니다(ADR-0154 결정 3).
            NodePayload::ComponentInstance(_) => {
                instance = instance_layout_record(
                    id,
                    self.model.layout_record(id),
                    self.definition_size(payload)
                        .map(|size| (size.width(), size.height())),
                );
                instance.as_ref()
            }
            _ => self.model.layout_record(id),
        };
        let stored = self.rule(id, payload) == PlacementRule::Stored;
        let key = (
            payload.kind(),
            payload_size(payload).map(|(w, h)| (w.to_bits(), h.to_bits())),
            stored,
        );
        if record.is_none() {
            if let Some(style) = self.styles.borrow().get(&key) {
                return Ok(style.clone());
            }
        }
        let resolved = resolve(self.set, payload, record)
            .ok_or_else(|| Self::error(id, "상자가 없는 node 종류입니다"))?;
        let declarations = resolved.declarations();
        let pairs: Vec<(&str, &str)> = declarations
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        let mut style =
            style_from_declarations(&pairs).map_err(|e| Self::error(id, e.to_string()))?;
        if stored {
            // 옛 자유 배치 자식: 위치 원본은 저장 transform이므로 부모 흐름에 참여하지 않는 상자로 둡니다.
            style.position = Position::Absolute;
            let zero = LengthPercentageAuto::Length(Length::new(0.0).expect("0은 유한"));
            style.left = zero;
            style.top = zero;
            style.right = LengthPercentageAuto::Auto;
            style.bottom = LengthPercentageAuto::Auto;
        }
        if record.is_none() {
            self.styles.borrow_mut().insert(key, style.clone());
        }
        Ok(style)
    }

    /// [`placement_rule`]과 같은 판정(`commands::arrange::align::placement`의 구성: node 자신의 값과 컨테이너 문맥으로
    /// `classify`)입니다. 컨테이너 문맥만 컨테이너마다 한 번 풉니다. debug build는 공용 판정과 같은지 확인합니다.
    fn rule(&self, id: StableId, payload: &NodePayload) -> PlacementRule {
        let rule = if id == self.root {
            PlacementRule::Root
        } else {
            match PlacementInput::of(
                self.set,
                payload.kind(),
                self.model.layout_record(id),
                payload_size(payload),
            ) {
                Some(input) => {
                    let parent = match box_host(self.model, id) {
                        Some(container) => *self
                            .containers
                            .borrow_mut()
                            .entry(container)
                            .or_insert_with(|| match self.model.payload(container) {
                                Some(payload) => container_context(
                                    self.set,
                                    payload,
                                    self.model.layout_record(container),
                                ),
                                None => FlowParent::Free,
                            }),
                        None => FlowParent::Free,
                    };
                    rule_of(classify(input, parent))
                }
                None => PlacementRule::Stored,
            }
        };
        debug_assert_eq!(
            rule,
            placement_rule(self.model, self.set, self.root, id),
            "배치 판정이 공용 판정과 다름: {id:?}"
        );
        rule
    }

    fn content(&self, id: StableId, payload: &NodePayload) -> LayoutContent {
        let intrinsic = |size: Size2| {
            Some(LayoutContent::Intrinsic(IntrinsicContent {
                width: Length::new(size.width()).ok()?,
                height: Length::new(size.height()).ok()?,
                baseline: None,
            }))
        };
        let content = match payload {
            NodePayload::Text(_) => {
                if self.inputs.text_measure.is_some() {
                    let zero = Length::new(0.0).expect("0은 유한");
                    Some(LayoutContent::Measured(MeasuredContent::Text(
                        TextIntrinsic {
                            words: Vec::new(),
                            space: zero,
                            line_height: zero,
                            ascent: zero,
                        },
                    )))
                } else {
                    self.texts.get(&id).and_then(|size| intrinsic(*size))
                }
            }
            NodePayload::Shape(ShapeGeometry::Line(line)) => Size2::new(
                (line.end.x() - line.start.x()).abs(),
                (line.end.y() - line.start.y()).abs(),
            )
            .ok()
            .and_then(intrinsic),
            NodePayload::Path(path) => {
                let commands = path
                    .data()
                    .commands()
                    .iter()
                    .copied()
                    .map(super::inputs::scene_command)
                    .collect();
                crate::geometry::PathGeometry::new(commands)
                    .ok()
                    .and_then(|geometry| crate::bounds::path_control_bounds(&geometry))
                    .and_then(|aabb| Size2::new(aabb.width(), aabb.height()).ok())
                    .and_then(intrinsic)
            }
            NodePayload::ComponentInstance(_) => self.definition_size(payload).and_then(intrinsic),
            _ => None,
        };
        content.unwrap_or_default()
    }

    /// box node 하나(자식 목록 없음, view가 채움).
    fn box_node(&self, id: StableId) -> Result<LayoutNode, LayoutSourceError> {
        let payload = self.payload(id)?;
        let mut style = self.style(id, payload)?;
        let hidden = !self
            .visible(id)
            .ok_or_else(|| Self::error(id, "node가 없습니다"))?;
        if id != self.root && (hidden || self.inputs.operands.contains(&id)) {
            style.display = Display::None;
        }
        Ok(LayoutNode::new(id)
            .with_style(style)
            .with_content(self.content(id, payload)))
    }
}

impl LayoutSource for DocumentSource<'_> {
    type Key = StableId;
    type Error = LayoutSourceError;

    fn root(&self) -> StableId {
        self.root
    }

    fn node(&self, key: &StableId) -> Result<SourceNode, LayoutSourceError> {
        if let Some(visible) = self.fragment(key)? {
            return Ok(SourceNode::Fragment { visible });
        }
        Ok(SourceNode::Node(Box::new(self.box_node(*key)?)))
    }

    fn children(&self, key: &StableId) -> Result<Vec<StableId>, LayoutSourceError> {
        Ok(if lays_out_children(self.payload(*key)?) {
            self.model.children_in_order(*key)
        } else {
            Vec::new()
        })
    }

    fn layout_id(&self, key: &StableId) -> StableId {
        *key
    }

    fn fragment(&self, key: &StableId) -> Result<Option<bool>, LayoutSourceError> {
        Ok(match self.payload(*key)? {
            NodePayload::Fragment(_) => Some(self.visible(*key).unwrap_or(true)),
            _ => None,
        })
    }
}

/// View root subtree의 layout 상태와 결과(모듈 문서).
#[derive(Debug, Clone)]
pub struct DocumentLayout {
    root: StableId,
    /// 계산에 쓴 활성 기본값 세트(모델의 평탄화 결과). 풀지 못했으면 `None`이고 [`Self::error`]에 이유가 있습니다.
    set: Option<Arc<FlatSet>>,
    text_revision: Option<(u64, RecordStamp)>,
    session: Option<IncrementalLayout>,
    error: Option<String>,
    /// 결과 상자. scene 변환이 node마다 읽으므로 빠른 hasher를 씁니다(ADR-0168 결정 3).
    boxes: FastMap<StableId, LayoutBox>,
    /// layout 자식 → layout 부모(Fragment를 펼친 box 부모).
    parent: FastMap<StableId, StableId>,
    /// 숨긴 Fragment 아래라 `display: none`인 box.
    fragment_hidden: FastSet<StableId>,
    /// 입력에 쓴 View Variant 표시 patch.
    visibility: HashMap<StableId, bool>,
    /// The input version and preceding overrides for a reversible Variant.
    pub(super) version: Option<RecordStamp>,
    previous_values: Option<reversal::Previous>,
    pub(super) previous_visibility: Option<HashMap<StableId, bool>>,
    /// 입력에 쓴 Boolean operand(상자가 없음).
    operands: HashSet<StableId>,
    last: UpdateStats,
    /// 마지막 갱신에서 위치·크기가 바뀐 상자(scene layout rect 무효화의 원천).
    last_rects: Vec<LayoutRectChange>,
    /// 전체 다시 계산 횟수.
    rebuilds: u64,
}

/// 마지막 갱신에서 상자가 바뀐 node 하나(`SceneInvalidation::LayoutRect`의 원천).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayoutRectChange {
    /// node.
    pub node: StableId,
    /// border box 원점(부모 좌표)이 바뀌었는지. 상자가 생기거나 사라졌으면 참입니다.
    pub moved: bool,
    /// border box 크기가 바뀌었는지. 상자가 생기거나 사라졌으면 참입니다.
    pub resized: bool,
}

impl LayoutRectChange {
    /// 이전·이후 상자 비교. 그리는 위치·크기가 같으면 `None`입니다.
    fn between(
        node: StableId,
        before: Option<&LayoutBox>,
        after: Option<&LayoutBox>,
    ) -> Option<Self> {
        let (moved, resized) = match (before, after) {
            (Some(a), Some(b)) => {
                let (ra, rb) = (a.local_rect(), b.local_rect());
                let moved = ra.x() != rb.x() || ra.y() != rb.y();
                let resized = ra.size() != rb.size();
                // content box만 바뀐 상자(padding 변경)는 크기 변경으로 봅니다(내용 다시 그림).
                (
                    moved,
                    resized || (!moved && a.content_rect() != b.content_rect()),
                )
            }
            (None, None) => (false, false),
            _ => (true, true),
        };
        (moved || resized).then_some(LayoutRectChange {
            node,
            moved,
            resized,
        })
    }
}

impl PartialEq for DocumentLayout {
    fn eq(&self, other: &DocumentLayout) -> bool {
        self.root == other.root
            && self.set == other.set
            && self.error == other.error
            && self.boxes == other.boxes
    }
}

impl Default for DocumentLayout {
    /// 결과가 없는 빈 상태(`mem::take` 자리 표시).
    fn default() -> DocumentLayout {
        DocumentLayout {
            root: StableId::NIL,
            set: None,
            text_revision: None,
            session: None,
            error: None,
            boxes: FastMap::default(),
            parent: FastMap::default(),
            fragment_hidden: FastSet::default(),
            visibility: HashMap::new(),
            version: None,
            previous_values: None,
            previous_visibility: None,
            operands: HashSet::new(),
            last: UpdateStats::default(),
            last_rects: Vec::new(),
            rebuilds: 0,
        }
    }
}

/// A text hook can read stored text by node ID. Provide the resolved string
/// for the sparse set of overrides, including when measuring a reorder preview.
struct Measurer<'a>(Option<&'a dyn TextLayoutHook>, &'a LayoutValues);

impl ContentMeasurer for Measurer<'_> {
    fn measure(
        &self,
        request: &MeasureRequest,
        content: &MeasuredContent,
    ) -> Result<IntrinsicSize, MeasureError> {
        let Some(hook) = self.0 else {
            return DefaultMeasurer.measure(request, content);
        };
        if let MeasuredContent::Text(text) = content {
            if let Some(NodePayload::Text(value)) = self.1.payloads.get(&request.node) {
                return hook.measure_resolved(request, text, value.content());
            }
        }
        TextHookMeasurer(hook).measure(request, content)
    }

    fn revision(&self) -> u64 {
        self.0.map_or(0, TextLayoutHook::revision)
    }
}

/// 자식을 layout 입력에 넣는 node인지: 옛 `layout_mode`가 없는 Frame과 Fragment.
fn lays_out_children(payload: &NodePayload) -> bool {
    match payload {
        NodePayload::Frame(frame) => frame.layout_mode.is_none(),
        NodePayload::Fragment(_) => true,
        _ => false,
    }
}

/// `id`가 layout 입력 tree에 있는지: View root subtree이고 조상이 모두 자식을 layout에 넣는 node입니다.
fn in_layout_tree(model: &DocumentModel, root: StableId, id: StableId) -> bool {
    let mut current = Some(id);
    while let Some(node) = current {
        if node == root {
            return true;
        }
        current = parent_of(model, node);
        if let Some(parent) = current {
            if !model.payload(parent).is_some_and(lays_out_children) {
                return false;
            }
        }
    }
    false
}

fn parent_of(model: &DocumentModel, id: StableId) -> Option<StableId> {
    let fields = model.runtime_id(id).and_then(|r| model.columns().get(r))?;
    let parent = fields.parent?;
    model.columns().get(parent).map(|p| p.stable_id)
}

/// Fragment를 건너뛴 첫 box 조상.
fn box_host(model: &DocumentModel, id: StableId) -> Option<StableId> {
    let mut current = parent_of(model, id);
    while let Some(node) = current {
        if !matches!(model.payload(node), Some(NodePayload::Fragment(_))) {
            return Some(node);
        }
        current = parent_of(model, node);
    }
    None
}

/// Fragment `id` 아래의 첫 상자 자손(중첩 Fragment는 건너뛰고 그 아래까지).
fn first_boxes_below(model: &DocumentModel, id: StableId) -> Vec<StableId> {
    let mut out = Vec::new();
    let mut stack = model.children_in_order(id);
    stack.reverse();
    while let Some(node) = stack.pop() {
        if matches!(model.payload(node), Some(NodePayload::Fragment(_))) {
            let mut children = model.children_in_order(node);
            children.reverse();
            stack.extend(children);
        } else {
            out.push(node);
        }
    }
    out
}

/// container longhand record key(`0x0110`–`0x0121`, ADR-0086 결정 2): 바뀌면 자식 배치 규칙이 바뀔 수 있습니다.
fn is_container_key(key: u32) -> bool {
    (0x0110..=0x0121).contains(&key)
}

impl DocumentLayout {
    /// View root subtree 전체를 처음부터 계산합니다. 입력을 만들지 못하거나 계산이 실패하면 오류를 남기고 결과가
    /// 없는 상태입니다(Layout 규칙 node는 scene에서 빠짐). 모델의 활성 기본값 세트를 풀지 못했으면 다른 세트로 바꾸지
    /// 않고 그 이유를 오류로 남깁니다. 그때는 배치 규칙도 정할 수 없어 root 밖 node가 모두 빠집니다(ADR-0154 결정 2).
    pub fn build(
        model: &DocumentModel,
        root: StableId,
        inputs: &LayoutInputs<'_>,
        texts: &mut TextSizes<'_>,
    ) -> DocumentLayout {
        Self::build_resolved(model, root, inputs, texts, &LayoutValues::default())
    }

    pub(super) fn build_resolved(
        model: &DocumentModel,
        root: StableId,
        inputs: &LayoutInputs<'_>,
        texts: &mut TextSizes<'_>,
        values: &LayoutValues,
    ) -> DocumentLayout {
        let mut layout = DocumentLayout {
            root,
            text_revision: inputs
                .text_measure
                .map(|h| (h.revision(), model.definition_version())),
            version: Some(model.record_version()),
            visibility: inputs.visibility.clone(),
            operands: inputs.operands.clone(),
            ..DocumentLayout::default()
        };
        match model.style_defaults_state().shared() {
            Ok(set) => layout.set = Some(Arc::clone(set)),
            Err(error) => {
                layout.error = Some(format!(
                    "기본값 세트 {}를 풀 수 없습니다({}): {error}",
                    model.style_defaults(),
                    error.code()
                ));
                return layout;
            }
        }
        let sizes = if inputs.text_measure.is_some() {
            HashMap::new()
        } else {
            let mut sizes = HashMap::new();
            let mut stack = vec![root];
            while let Some(id) = stack.pop() {
                if matches!(model.payload(id), Some(NodePayload::Text(_))) {
                    if let Some(size) = texts(id) {
                        sizes.insert(id, size);
                    }
                }
                stack.extend(model.children_in_order(id));
            }
            sizes
        };
        let set = layout.set.as_deref().expect("방금 넣음");
        let source = DocumentSource {
            model,
            values,
            root,
            set,
            inputs,
            texts: &sizes,
            styles: RefCell::new(FastMap::default()),
            containers: RefCell::new(FastMap::default()),
        };
        let view = match build_layout_tree(&source) {
            Ok(view) => view,
            Err(error) => {
                layout.error = Some(error.to_string());
                return layout;
            }
        };
        let input = view.into_input();
        for node in &input.nodes {
            for child in &node.children {
                layout.parent.insert(child.id, node.id);
            }
            if node.style.display == Display::None
                && node.id != root
                && source.visible(node.id) == Some(true)
                && !inputs.operands.contains(&node.id)
            {
                layout.fragment_hidden.insert(node.id);
            }
        }
        let ids: Vec<StableId> = input.nodes.iter().map(|n| n.id).collect();
        let measure = Measurer(inputs.text_measure, values);
        match IncrementalLayout::new(input, &measure) {
            Ok((session, stats)) => {
                for id in ids {
                    if let Some(layout_box) = session.layout_box(id) {
                        layout.boxes.insert(id, layout_box);
                    }
                }
                layout.last = stats;
                layout.session = Some(session);
            }
            Err(error) => layout.error = Some(error.to_string()),
        }
        layout
    }

    /// View root.
    pub const fn root(&self) -> StableId {
        self.root
    }

    /// 입력을 만들거나 계산하지 못한 이유. 결과가 있으면 `None`입니다. 활성 기본값 세트를 풀지 못했으면 그 code와
    /// 문장(사용자 세트 파일을 읽지 못했으면 깨진 파일과 그 code)이 있습니다.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// 계산 결과가 있는지.
    pub fn is_available(&self) -> bool {
        self.session.is_some()
    }

    /// 활성 기본값 세트. 풀지 못했으면 `None`입니다.
    pub fn style_set(&self) -> Option<&FlatSet> {
        self.set.as_deref()
    }

    /// 표시되는 node의 layout 결과 상자(부모 border box 좌표).
    pub fn layout_box(&self, id: StableId) -> Option<LayoutBox> {
        self.boxes.get(&id).copied()
    }

    /// 증분 갱신 대신 전체를 다시 계산한 횟수(세트·측정 hook 변경, 증분 실패 복구). 진단용입니다.
    pub const fn full_rebuilds(&self) -> u64 {
        self.rebuilds
    }

    /// 마지막 계산의 집계.
    pub const fn last_stats(&self) -> UpdateStats {
        self.last
    }

    /// 증분 layout 상태(진단·preview용).
    pub fn session(&self) -> Option<&IncrementalLayout> {
        self.session.as_ref()
    }

    /// `id`의 배치 규칙. 세트를 풀지 못했으면 root 밖 node는 규칙을 정할 수 없어 Layout(결과 없음)입니다.
    pub fn rule(&self, model: &DocumentModel, id: StableId) -> PlacementRule {
        match &self.set {
            Some(set) => placement_rule(model, set, self.root, id),
            None if id == self.root => PlacementRule::Root,
            None => PlacementRule::Layout,
        }
    }

    /// Layout 규칙 node의 (부모 좌표 transform, 크기, content box 너비). `stored`는 저장 local transform입니다.
    ///
    /// - `Ok(None)`: 저장 값으로 그립니다(Root·Stored 규칙, 또는 숨겨 상자가 없는 node).
    /// - `Err(())`: Layout 규칙인데 결과가 없습니다(입력·계산 실패). scene은 그 node를 넣지 않습니다.
    #[allow(clippy::result_unit_err)]
    pub fn placement(
        &self,
        model: &DocumentModel,
        id: StableId,
        stored: &Transform2D,
    ) -> Result<Option<Placed>, ()> {
        if self.rule(model, id) != PlacementRule::Layout {
            return Ok(None);
        }
        if self.session.is_none() {
            return Err(());
        }
        let Some(layout_box) = self.boxes.get(&id) else {
            return Ok(None);
        };
        let transform = placed_transform(layout_box, stored).ok_or(())?;
        let size = box_size(layout_box).ok_or(())?;
        let content = layout_box.content_rect();
        Ok(Some(Placed {
            transform,
            size,
            content_width: content.width().to_px_f32().get(),
        }))
    }

    /// Text를 그릴 줄 너비. 풀린 `width`가 `max-content`면 줄바꿈 없음(`None`), 그 밖에는 layout content box 너비
    /// (`<length>`는 그 px, 흐름이 줄이거나 늘린 값 포함)입니다.
    pub fn text_width(&self, model: &DocumentModel, id: StableId, placed: &Placed) -> Option<f32> {
        let set = self.set.as_deref()?;
        let payload = model.payload(id)?;
        let (width, _) = resolve_longhand(
            set,
            payload.kind(),
            model.layout_record(id),
            payload_size(payload),
            LayoutLonghand::Width,
        )?;
        match width.as_ref() {
            LayoutValue::Keyword("max-content") => None,
            _ => Some(placed.content_width),
        }
    }

    /// change set을 반영합니다. 결과 상자나 배치 입력이 바뀐 node(삽입·삭제 포함)를 돌려줍니다. 이 node는 scene에서
    /// 다시 변환해야 합니다.
    pub fn update(
        &mut self,
        model: &DocumentModel,
        changes: &ChangeSet,
        inputs: &LayoutInputs<'_>,
        texts: &mut TextSizes<'_>,
    ) -> BTreeSet<StableId> {
        self.update_resolved(
            model,
            changes,
            inputs,
            texts,
            LayoutDelta {
                values: &LayoutValues::default(),
                changed: &[],
            },
        )
    }

    pub(super) fn update_resolved(
        &mut self,
        model: &DocumentModel,
        changes: &ChangeSet,
        inputs: &LayoutInputs<'_>,
        texts: &mut TextSizes<'_>,
        delta: LayoutDelta<'_>,
    ) -> BTreeSet<StableId> {
        let version = model.record_version();
        let records_unchanged = self.version.as_ref() == Some(&version);
        self.version = Some(version);
        self.previous_visibility = None;
        // 세트는 이름이 아니라 평탄화한 내용으로 비교합니다(사용자 세트 파일이 바뀌어도 다시 계산).
        let rebuild = self.session.is_none()
            || self.set.as_deref() != model.style_set().ok()
            || self.text_revision
                != inputs
                    .text_measure
                    .map(|h| (h.revision(), model.definition_version()));
        if rebuild {
            return self.replace(Self::build_resolved(
                model,
                self.root,
                inputs,
                texts,
                delta.values,
            ));
        }
        let previous = self.previous_values.take();
        if records_unchanged {
            if let Some(mut next) = reversal::Previous::capture(self, model, inputs, delta, changes)
            {
                if let Some(old) = previous.filter(|old| old.matches(inputs, delta, texts)) {
                    if let Some(moved) = self.restore_values(&old, inputs, delta.values) {
                        next.moved = old.moved;
                        self.previous_values = Some(next);
                        return moved;
                    }
                }
                self.previous_values = Some(next);
            }
        }
        match self.update_incremental(model, changes, inputs, texts, delta, records_unchanged) {
            Ok(moved) => {
                if let Some(previous) = &mut self.previous_values {
                    previous.moved = moved.clone();
                }
                moved
            }
            Err(_) => self.replace(Self::build_resolved(
                model,
                self.root,
                inputs,
                texts,
                delta.values,
            )),
        }
    }

    /// 전체 다시 계산한 결과로 바꾸고 상자가 달라진 node를 돌려줍니다.
    pub(super) fn replace(&mut self, next: DocumentLayout) -> BTreeSet<StableId> {
        let mut moved: BTreeSet<StableId> = BTreeSet::new();
        for (id, old) in &self.boxes {
            if !same_place(next.boxes.get(id), Some(old)) {
                moved.insert(*id);
            }
        }
        for id in next.boxes.keys() {
            if !self.boxes.contains_key(id) {
                moved.insert(*id);
            }
        }
        let rects = moved
            .iter()
            .filter_map(|id| LayoutRectChange::between(*id, self.boxes.get(id), next.boxes.get(id)))
            .collect();
        let rebuilds = self.rebuilds + 1;
        *self = next;
        self.rebuilds = rebuilds;
        self.last_rects = rects;
        moved
    }

    /// 처음부터 다시 계산합니다(cache를 버린 측정 등). 상자가 바뀐 node를 돌려주고 [`Self::rect_changes`]를 채웁니다.
    pub fn rebuild(
        &mut self,
        model: &DocumentModel,
        inputs: &LayoutInputs<'_>,
        texts: &mut TextSizes<'_>,
    ) -> BTreeSet<StableId> {
        self.replace(DocumentLayout::build(model, self.root, inputs, texts))
    }

    /// 마지막 갱신([`Self::update`]·[`Self::rebuild`])에서 위치·크기가 바뀐 상자(node 순).
    pub fn rect_changes(&self) -> &[LayoutRectChange] {
        &self.last_rects
    }

    /// A reversed display transition adds and removes the same boxes. Only
    /// ancestor overflow can change without a corresponding rect change.
    pub(super) fn reverse_visibility(
        &mut self,
        visibility: &HashMap<StableId, bool>,
        text: Option<&dyn TextLayoutHook>,
    ) -> Option<()> {
        if self.last_rects.is_empty()
            || self.text_revision.map(|(rev, _)| rev) != text.map(TextLayoutHook::revision)
        {
            return None;
        }
        let session = self.session.as_mut()?;
        self.last = session.reverse_display(&Measurer(text, &LayoutValues::default()))?;
        self.previous_values = None;
        for id in self
            .last_rects
            .iter()
            .map(|rect| rect.node)
            .chain(session.last_overflow_changed().iter().copied())
        {
            match session.layout_box(id) {
                Some(rect) => {
                    self.boxes.insert(id, rect);
                }
                None => {
                    self.boxes.remove(&id);
                }
            }
        }
        self.visibility.clone_from(visibility);
        Some(())
    }

    /// 마지막 갱신의 scene layout rect 무효화(`SceneInvalidation::LayoutRect`).
    pub fn rect_invalidations(&self) -> Vec<crate::dirty::SceneInvalidation> {
        self.last_rects
            .iter()
            .map(|change| crate::dirty::SceneInvalidation::LayoutRect {
                node: change.node,
                moved: change.moved,
                resized: change.resized,
            })
            .collect()
    }

    fn update_incremental(
        &mut self,
        model: &DocumentModel,
        changes: &ChangeSet,
        inputs: &LayoutInputs<'_>,
        texts: &mut TextSizes<'_>,
        delta: LayoutDelta<'_>,
        records_unchanged: bool,
    ) -> Result<BTreeSet<StableId>, LayoutError> {
        let root = self.root;
        let removed: BTreeSet<StableId> = changes.removed_nodes().into_iter().collect();
        let mut dirty: BTreeSet<StableId> = changes.changed_nodes().into_iter().collect();
        dirty.extend(changes.inserted_nodes());
        // View Variant 표시 patch만 바뀐 node(change set에 기록이 없음). 표시 변경과 같이 다룹니다.
        let mut variant_only: HashSet<StableId> = HashSet::new();
        for (id, visible) in inputs.visibility {
            if self.visibility.get(id) != Some(visible) && dirty.insert(*id) {
                variant_only.insert(*id);
            }
        }
        for id in self.visibility.keys() {
            if !inputs.visibility.contains_key(id) && dirty.insert(*id) {
                variant_only.insert(*id);
            }
        }
        // Boolean operand가 되거나 operand에서 벗어난 node(operand는 결과에 흡수되어 상자가 없음). 바뀐 node가 host뿐이어도
        // operand 자신과 그 흐름 형제를 다시 배치합니다.
        dirty.extend(
            inputs
                .operands
                .symmetric_difference(&self.operands)
                .copied(),
        );
        // Values can change without a persisted edit. Scalar payload changes preserve
        // parentage and the container's child order.
        let paths = changes.changed_properties();
        let mut keys_of: FastMap<StableId, Vec<u32>> = FastMap::default();
        for &(node, _) in delta.changed {
            if dirty.insert(node) {
                keys_of.entry(node).or_default();
            }
        }
        for path in &paths {
            if let [key] = path.keys() {
                keys_of.entry(path.root()).or_default().push(key.0);
            }
        }
        let session = self
            .session
            .as_ref()
            .ok_or(LayoutError::LayoutUnavailable)?;
        // Hiding an unchanged Frame only changes display. Let the layout
        // session validate and update siblings, overflow and subtree hashes,
        // but skip resolving the same styles and walking each parent chain.
        if records_unchanged
            && delta.changed.is_empty()
            && removed.is_empty()
            && inputs.operands == &self.operands
            && !dirty.is_empty()
            && dirty.iter().all(|id| {
                *id != root
                    && inputs.visibility.get(id) == Some(&false)
                    && matches!(model.payload(*id), Some(NodePayload::Frame(_)))
                    && session
                        .node(*id)
                        .is_some_and(|n| n.style.display != Display::None)
            })
        {
            let session = self
                .session
                .as_mut()
                .ok_or(LayoutError::LayoutUnavailable)?;
            self.last = session.hide(&dirty, &Measurer(inputs.text_measure, delta.values))?;
            self.visibility.clone_from(inputs.visibility);
            let hidden = dirty.iter().copied().collect();
            return self.refresh_boxes(dirty, Vec::new(), hidden);
        }
        // 자식 목록을 다시 펼칠 box, 다시 만들 box.
        let mut hosts: BTreeSet<StableId> = BTreeSet::new();
        let mut build: BTreeSet<StableId> = BTreeSet::new();
        // layout 부모가 바뀐 box. 숨긴 subtree로 옮기면 node 입력은 그대로라 다시 만든 box에 없지만 그 subtree 상자는
        // 사라집니다(반대로 옮겨 나오면 생김).
        let mut reparented: Vec<StableId> = Vec::new();
        let mut hidden = Vec::new();
        let same_tree = records_unchanged
            && inputs.operands == &self.operands
            && removed.is_empty()
            && changes.inserted_nodes().is_empty();
        for id in &dirty {
            let id = *id;
            // A mixed Variant can reflow a few labels while independently
            // hiding hundreds of existing cards. Preserve each card's exact
            // box inputs and child list unless the payload also changed.
            if same_tree
                && inputs.visibility.get(&id) == Some(&false)
                && self.visibility.get(&id) != Some(&false)
                && self.parent.get(&id) == Some(&root)
                && delta
                    .changed
                    .binary_search_by_key(&id, |(node, _)| *node)
                    .is_err()
                && matches!(model.payload(id), Some(NodePayload::Frame(_)))
                && parent_of(model, id) == Some(root)
                && session
                    .node(id)
                    .is_some_and(|node| node.style.display != Display::None)
            {
                hidden.push(id);
                continue;
            }
            if removed.contains(&id) || !in_layout_tree(model, root, id) {
                if let Some(parent) = self.parent.get(&id) {
                    hosts.insert(*parent);
                }
                continue;
            }
            let Some(payload) = model.payload(id) else {
                continue;
            };
            let host = box_host(model, id);
            if matches!(payload, NodePayload::Fragment(_)) {
                hosts.extend(host);
                // Fragment는 상자가 없어 옮겨도 부모 표에 없습니다. 그 아래 첫 상자 자손(중첩 Fragment는 그 아래까지)의
                // 옛 상자 host도 다시 펼쳐, 옛 자식 목록에서 빠지게 합니다(ADR-0155 교차 검토 개정). 펼치지 않으면 옛 host에
                // 남은 상자가 숨긴 Frame 아래로 옮긴 뒤에도 남거나 새 host의 배치를 받지 못했습니다.
                for below in first_boxes_below(model, id) {
                    if let Some(old) = self.parent.get(&below) {
                        hosts.insert(*old);
                    }
                }
                continue;
            }
            build.insert(id);
            let keys = keys_of.get(&id);
            let host_unchanged = self.parent.get(&id).copied() == host;
            // 상자 node의 표시만 바뀌었으면(문서 `visible`, View Variant 표시 patch) 자기 `display`만 바뀝니다. 자식
            // 목록·부모의 펼친 목록은 그대로라 다시 펼치지 않습니다(ADR-0168 결정 2). 전에는 표시 변경도 부모 자식
            // 목록을 다시 펼쳐, View root 직계 card를 숨기는 Variant 전환이 형제 수에 비례했습니다. 문서 부모가 상자
            // 부모인 node만 그렇습니다. Fragment 아래 node는 Fragment 표시도 함께 정하므로 부모 목록을 다시 펼칩니다.
            let visibility_only = host_unchanged
                && self.parent.contains_key(&id)
                && parent_of(model, id) == host
                && !self.fragment_hidden.contains(&id)
                && match keys {
                    Some(keys) => keys.iter().all(|k| *k == node_keys::VISIBLE.0),
                    None => variant_only.contains(&id),
                };
            if visibility_only {
                continue;
            }
            // 경로 없는 구조 변경(종류 변환 등), 부모·순서 변경, 처음 보는 node는 부모 자식 목록을 다시 펼칩니다.
            let structural = keys.is_none_or(|keys| {
                keys.iter().any(|k| {
                    [
                        node_keys::PARENT.0,
                        node_keys::ORDER_KEY.0,
                        node_keys::VISIBLE.0,
                    ]
                    .contains(k)
                })
            }) || !host_unchanged;
            if self.parent.contains_key(&id) && self.parent.get(&id).copied() != host {
                reparented.push(id);
            }
            if structural {
                hosts.extend(host);
                if let Some(old) = self.parent.get(&id) {
                    hosts.insert(*old);
                }
                hosts.insert(id);
            }
            // container longhand·구조 변경은 자식 배치 규칙(흐름 여부)을 바꿀 수 있습니다. Frame의 옛 `layout_mode`
            // 변경은 자식이 layout 입력에 들어가는지를 바꿉니다([`lays_out_children`]).
            let frame = matches!(payload, NodePayload::Frame(_));
            let container = keys.is_none_or(|keys| {
                keys.iter()
                    .any(|k| is_container_key(*k) || (frame && *k == frame_keys::LAYOUT_MODE.0))
            });
            if container {
                if let Some(node) = session.node(id) {
                    build.extend(node.children.iter().map(|c| c.id));
                }
                hosts.insert(id);
            }
        }
        for id in &removed {
            if let Some(parent) = self.parent.get(id) {
                hosts.insert(*parent);
            }
        }
        hosts.retain(|h| model.payload(*h).is_some() && in_layout_tree(model, root, *h));
        let set = self.set.clone().ok_or(LayoutError::LayoutUnavailable)?;
        let set: &FlatSet = &set;
        let mut sizes: HashMap<StableId, Size2> = HashMap::new();
        let empty_sizes: HashMap<StableId, Size2> = HashMap::new();
        // 펼친 자식 목록과 표시 여부.
        let mut flattened: FastMap<StableId, Vec<(StableId, bool)>> = FastMap::default();
        {
            let source = DocumentSource {
                model,
                values: delta.values,
                root,
                set,
                inputs,
                texts: &empty_sizes,
                styles: RefCell::new(FastMap::default()),
                containers: RefCell::new(FastMap::default()),
            };
            let mut work: Vec<StableId> = hosts.iter().copied().collect();
            while let Some(host) = work.pop() {
                if flattened.contains_key(&host) {
                    continue;
                }
                let mut fragments = Vec::new();
                let flat = flatten_children(&source, &host, &mut fragments)
                    .map_err(|_| LayoutError::LayoutUnavailable)?;
                for (child, shown) in &flat {
                    let known = session.node(*child).is_some();
                    let was_shown = !self.fragment_hidden.contains(child);
                    if !known || was_shown != *shown {
                        build.insert(*child);
                    }
                    // 새로 들어온 subtree는 자식도 펼쳐 만듭니다.
                    if !known {
                        work.push(*child);
                    }
                }
                flattened.insert(host, flat);
            }
        }
        // 펼친 자식 가운데 layout 부모가 바뀐 상자(Fragment가 옮겨 함께 옮겨진 상자 포함)는 다시 만들고(배치 입력이
        // 부모에 따라 다름) 그 subtree 상자를 다시 확인합니다(ADR-0155 교차 검토 개정).
        for (host, flat) in &flattened {
            for (child, _) in flat {
                if self.parent.get(child).is_some_and(|old| old != host) {
                    reparented.push(*child);
                    build.insert(*child);
                }
            }
        }
        // 다시 만들 node 중 처음 보는 box의 자식도 펼칩니다(삽입한 subtree 안쪽).
        let mut pending: Vec<StableId> = build
            .iter()
            .copied()
            .filter(|id| session.node(*id).is_none() && !flattened.contains_key(id))
            .collect();
        while let Some(id) = pending.pop() {
            if flattened.contains_key(&id) {
                continue;
            }
            let source = DocumentSource {
                model,
                values: delta.values,
                root,
                set,
                inputs,
                texts: &empty_sizes,
                styles: RefCell::new(FastMap::default()),
                containers: RefCell::new(FastMap::default()),
            };
            let mut fragments = Vec::new();
            let flat = flatten_children(&source, &id, &mut fragments)
                .map_err(|_| LayoutError::LayoutUnavailable)?;
            for (child, _) in &flat {
                build.insert(*child);
                if session.node(*child).is_none() {
                    pending.push(*child);
                }
            }
            flattened.insert(id, flat);
        }
        build.retain(|id| model.payload(*id).is_some() && in_layout_tree(model, root, *id));
        if inputs.text_measure.is_none() {
            for id in &build {
                if matches!(model.payload(*id), Some(NodePayload::Text(_))) {
                    if let Some(size) = texts(*id) {
                        sizes.insert(*id, size);
                    }
                }
            }
        }
        let source = DocumentSource {
            model,
            values: delta.values,
            root,
            set,
            inputs,
            texts: &sizes,
            styles: RefCell::new(FastMap::default()),
            containers: RefCell::new(FastMap::default()),
        };
        // 각 child의 Fragment 표시 여부(펼친 목록에서).
        let mut shown_of: FastMap<StableId, bool> = FastMap::default();
        for flat in flattened.values() {
            for (child, shown) in flat {
                shown_of.insert(*child, *shown);
            }
        }
        let mut edits = Vec::new();
        let mut built_nodes = Vec::new();
        let mut display_changed = Vec::new();
        let mut targets: BTreeSet<StableId> = build.clone();
        targets.extend(flattened.keys().copied());
        for id in &targets {
            let mut node = if build.contains(id) {
                let mut node = source
                    .box_node(*id)
                    .map_err(|_| LayoutError::LayoutUnavailable)?;
                let shown = shown_of
                    .get(id)
                    .copied()
                    .unwrap_or_else(|| !self.fragment_hidden.contains(id));
                if !shown && *id != root {
                    node.style.display = Display::None;
                }
                node
            } else {
                session
                    .node(*id)
                    .cloned()
                    .ok_or(LayoutError::LayoutUnavailable)?
            };
            node.children = match flattened.get(id) {
                Some(flat) => flat
                    .iter()
                    .zip(view_order_keys(flat.len()))
                    .map(|((child, _), order_key)| LayoutChild {
                        id: *child,
                        order_key,
                    })
                    .collect(),
                None => {
                    // A transform or paint edit may leave every layout input
                    // unchanged. Compare the box before cloning all child keys.
                    let Some(previous) = session.node(*id) else {
                        return Err(LayoutError::LayoutUnavailable);
                    };
                    let LayoutNode {
                        id,
                        style,
                        content,
                        transform,
                        children,
                    } = previous;
                    if *id == node.id
                        && *style == node.style
                        && *content == node.content
                        && *transform == node.transform
                    {
                        continue;
                    }
                    children.clone()
                }
            };
            let old = session.node(*id);
            if old != Some(&node) {
                if old.map(|n| n.style.display == Display::None)
                    != Some(node.style.display == Display::None)
                {
                    display_changed.push(*id);
                }
                built_nodes.push(*id);
                edits.push(LayoutEdit::upsert(node));
            }
        }
        hidden.retain(|id| !targets.contains(id));
        display_changed.extend_from_slice(&hidden);
        // View subtree를 벗어난 node와 그 이전 자손을 지웁니다(다른 box로 옮긴 node는 새 부모 자식 목록에 있음).
        let mut gone: Vec<StableId> = Vec::new();
        for (host, flat) in &flattened {
            let now: FastSet<StableId> = flat.iter().map(|c| c.0).collect();
            if let Some(old) = session.node(*host) {
                for child in &old.children {
                    if !now.contains(&child.id) && !in_layout_tree(model, root, child.id) {
                        gone.push(child.id);
                    }
                }
            }
        }
        for id in &removed {
            if session.node(*id).is_some() && !in_layout_tree(model, root, *id) {
                gone.push(*id);
            }
        }
        let mut removed_layout: BTreeSet<StableId> = BTreeSet::new();
        while let Some(id) = gone.pop() {
            if !removed_layout.insert(id) {
                continue;
            }
            if let Some(node) = session.node(id) {
                gone.extend(node.children.iter().map(|c| c.id));
            }
        }
        for id in &removed_layout {
            edits.push(LayoutEdit::Remove(*id));
        }
        // Text hooks have no words in LayoutNode.content. Invalidate the leaf
        // and any parent measurements that included its old line breaks.
        let mut remeasure = Vec::new();
        if inputs.text_measure.is_some() {
            remeasure.extend(dirty.iter().copied().filter(|id| {
                build.contains(id)
                    && session.node(*id).is_some()
                    && matches!(model.payload(*id), Some(NodePayload::Text(_)))
            }));
        }
        if edits.is_empty() && remeasure.is_empty() && hidden.is_empty() {
            self.previous_values = None;
            self.visibility = inputs.visibility.clone();
            self.operands = inputs.operands.clone();
            self.last_rects.clear();
            return Ok(BTreeSet::new());
        }
        let measure = Measurer(inputs.text_measure, delta.values);
        let session = self
            .session
            .as_mut()
            .ok_or(LayoutError::LayoutUnavailable)?;
        let stats = session.apply_resolved(edits, &measure, &remeasure, &hidden)?;
        build.extend(hidden);
        self.last = stats;
        // 부모 표·Fragment 숨김 표 갱신.
        for id in &removed_layout {
            self.parent.remove(id);
            self.fragment_hidden.remove(id);
        }
        for (host, flat) in &flattened {
            for (child, shown) in flat {
                self.parent.insert(*child, *host);
                if *shown {
                    self.fragment_hidden.remove(child);
                } else {
                    self.fragment_hidden.insert(*child);
                }
            }
        }
        self.visibility = inputs.visibility.clone();
        self.operands = inputs.operands.clone();
        let mut check = built_nodes;
        check.extend(removed_layout);
        display_changed.extend(reparented);
        self.refresh_boxes(build, check, display_changed)
    }

    fn refresh_boxes(
        &mut self,
        mut moved: BTreeSet<StableId>,
        mut check: Vec<StableId>,
        mut stack: Vec<StableId>,
    ) -> Result<BTreeSet<StableId>, LayoutError> {
        let session = self
            .session
            .as_ref()
            .ok_or(LayoutError::LayoutUnavailable)?;
        // 상자가 바뀌었을 수 있는 node: 다시 배치한 node와 그 자식, overflow만 다시 합친 조상(ADR-0168 결정 1), 다시
        // 만든 node, 지운 node.
        // node 순으로 봅니다(`rect_changes`의 순서). 모은 뒤 한 번 정렬합니다(ADR-0168 결정 2).
        for id in session.last_arranged() {
            check.push(*id);
            if let Some(node) = session.node(*id) {
                check.extend(node.children.iter().map(|c| c.id));
            }
        }
        check.extend(session.last_overflow_changed().iter().copied());
        while let Some(id) = stack.pop() {
            check.push(id);
            if let Some(node) = session.node(id) {
                stack.extend(node.children.iter().map(|c| c.id));
            }
        }
        check.sort_unstable();
        check.dedup();
        let mut rects = Vec::new();
        for id in check {
            let now = session.layout_box(id);
            let before = self.boxes.get(&id).copied();
            if now != before {
                rects.extend(LayoutRectChange::between(id, before.as_ref(), now.as_ref()));
                // baseline·overflow만 바뀐 상자는 그리기와 무관하므로 다시 변환하지 않습니다.
                if !same_place(now.as_ref(), before.as_ref()) {
                    moved.insert(id);
                }
                match now {
                    Some(layout_box) => {
                        self.boxes.insert(id, layout_box);
                    }
                    None => {
                        self.boxes.remove(&id);
                    }
                }
            }
        }
        self.last_rects = rects;
        Ok(moved)
    }

    /// 흐름 컨테이너 `container`(box)의 자식 순서를 `order`(box 자식 id, 새 흐름 순서)로 바꾼 preview 결과.
    /// 문서와 이 상태는 바꾸지 않습니다. 상자가 바뀐 node와 새 상자를 돌려줍니다.
    pub fn reorder_preview(
        &self,
        container: StableId,
        order: &[StableId],
        text_measure: Option<&dyn TextLayoutHook>,
    ) -> Result<DocumentLayout, LayoutError> {
        self.reorder_resolved(container, order, text_measure, &LayoutValues::default())
    }

    pub(super) fn reorder_resolved(
        &self,
        container: StableId,
        order: &[StableId],
        text_measure: Option<&dyn TextLayoutHook>,
        values: &LayoutValues,
    ) -> Result<DocumentLayout, LayoutError> {
        let session = self
            .session
            .as_ref()
            .ok_or(LayoutError::LayoutUnavailable)?;
        let mut node = session
            .node(container)
            .cloned()
            .ok_or(LayoutError::UnknownNode { node: container })?;
        let current: HashSet<StableId> = node.children.iter().map(|c| c.id).collect();
        let next: HashSet<StableId> = order.iter().copied().collect();
        if current != next || order.len() != node.children.len() {
            return Err(LayoutError::UnknownNode { node: container });
        }
        node.children = order
            .iter()
            .zip(view_order_keys(order.len()))
            .map(|(id, order_key)| LayoutChild { id: *id, order_key })
            .collect();
        let mut preview = self.clone();
        preview.previous_values = None;
        preview.previous_visibility = None;
        let measure = Measurer(text_measure, values);
        let session = preview
            .session
            .as_mut()
            .ok_or(LayoutError::LayoutUnavailable)?;
        session.apply(vec![LayoutEdit::upsert(node)], &measure)?;
        let mut check: Vec<StableId> = Vec::new();
        for id in session.last_arranged() {
            check.push(*id);
            if let Some(n) = session.node(*id) {
                check.extend(n.children.iter().map(|c| c.id));
            }
        }
        check.extend(session.last_overflow_changed().iter().copied());
        for id in check {
            match session.layout_box(id) {
                Some(layout_box) => {
                    preview.boxes.insert(id, layout_box);
                }
                None => {
                    preview.boxes.remove(&id);
                }
            }
        }
        Ok(preview)
    }

    /// 두 결과에서 상자가 다른 node.
    pub fn changed_boxes(&self, other: &DocumentLayout) -> BTreeSet<StableId> {
        let mut out = BTreeSet::new();
        for (id, b) in &self.boxes {
            if !same_place(other.boxes.get(id), Some(b)) {
                out.insert(*id);
            }
        }
        for id in other.boxes.keys() {
            if !self.boxes.contains_key(id) {
                out.insert(*id);
            }
        }
        out
    }

    /// layout 자식 목록(흐름 순서, Fragment를 펼친 box). 없으면 빈 목록.
    pub fn layout_children(&self, id: StableId) -> Vec<StableId> {
        self.session
            .as_ref()
            .and_then(|s| s.node(id))
            .map(|n| n.children.iter().map(|c| c.id).collect())
            .unwrap_or_default()
    }

    /// layout 부모(Fragment를 건너뛴 box).
    pub fn layout_parent(&self, id: StableId) -> Option<StableId> {
        self.parent.get(&id).copied()
    }
}

/// 두 상자의 그리는 위치·크기(border box, content box)가 같은지. baseline·overflow는 보지 않습니다.
fn same_place(a: Option<&LayoutBox>, b: Option<&LayoutBox>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            a.local_rect() == b.local_rect() && a.content_rect() == b.content_rect()
        }
        (None, None) => true,
        _ => false,
    }
}

/// Layout 규칙 node의 배치 결과.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    /// 부모 좌표 local transform(layout 위치 ∘ 저장 transform).
    pub transform: Transform2D,
    /// border box 크기.
    pub size: Size2,
    /// content box 너비(Text 줄 너비).
    pub content_width: f32,
}

#[cfg(test)]
mod tests;
