//! 정렬 6종·분배 2종·행열 정리 (XII.10.21, ADR-0105 결정 6).
//!
//! 순수 계산([`align_deltas`], [`distribute_deltas`], [`grid_deltas`])은 같은 좌표계의 상자 목록을 받아 상자마다
//! 이동량을 돌려줍니다. 호출자는 회전한 node도 world 경계 상자로 넘기고(완료 기준 "회전 node는 world bounds 기준"),
//! 이동량을 node마다 부모 공간으로 바꿔 [`super::place::translate`]로 씁니다.
//!
//! 흐름 컨테이너(CSS `display: flex | grid`)의 자식은 위치를 쓰지 않습니다([`flow_align`]).
//! - flex 자식: 주축 정렬은 비활성(컨테이너 `justify-content` 안내), 교차축 정렬은 자식 `align-self`.
//! - grid 자식: 가로 정렬은 `justify-self`, 세로 정렬은 `align-self`.
//! - 흐름 자식의 분배·행열 정리는 비활성입니다.
//! - `position: absolute` 자식은 흐름 밖이라 위치를 씁니다.
//!
//! ADR-0074가 Overlay 같은 비CSS 배치 방식을 없앴으므로 계획서의 "Overlay 자식"은 CSS 어휘로 대응하는 것이
//! 없습니다. 옛 `layout_mode` 참조만 있는 Frame의 자식은 엔진이 CSS 의미로 풀지 못해 정렬 전부를 비활성으로 둡니다.
//!
//! # 배치 판정(ADR-0154 결정 1)
//!
//! node 위치를 layout 결과로 정할지 저장 transform으로 정할지는 [`placement`]·[`classify`] 하나가 정합니다. scene 변환,
//! Web·React Native·native 내보내기, 조회·MCP가 같은 함수를 씁니다. 흐름 컨테이너는 풀린 `display`가 `flex`·`grid`인
//! 부모([`container_context`])이고, 명시 여부를 보는 값은 node의 `position`과 inset뿐입니다. 활성 기본값 세트는 모델이
//! 든 평탄화 결과([`model_style_set`])이고, 풀지 못하면 다른 세트로 바꾸지 않습니다. 판정은 longhand 하나씩 풀고
//! 다른 longhand를 만들지 않습니다(`style_defaults::resolve_longhand`).

use std::borrow::Cow;

use stellar_core_types::ids::StableId;
use stellar_document::css::style_defaults::{self, FlatSet, StyleDefaultsError, ValueSource};
use stellar_document::layout_record::{payload_size, LayoutLonghand, LayoutRecord, LayoutValue};
use stellar_document::model::DocumentModel;
use stellar_document::node_kind::NodeKind;
use stellar_document::records::NodePayload;

use super::place::Box4;
use crate::style_defaults::SetLayoutProperty;

/// 정렬 6종.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    /// 왼쪽 가장자리.
    Left,
    /// 가로 중심.
    CenterX,
    /// 오른쪽 가장자리.
    Right,
    /// 위 가장자리.
    Top,
    /// 세로 중심.
    CenterY,
    /// 아래 가장자리.
    Bottom,
}

impl Align {
    /// 6종 전체.
    pub const ALL: [Align; 6] = [
        Align::Left,
        Align::CenterX,
        Align::Right,
        Align::Top,
        Align::CenterY,
        Align::Bottom,
    ];

    /// 축(0 x, 1 y).
    pub fn axis(self) -> usize {
        match self {
            Align::Left | Align::CenterX | Align::Right => 0,
            Align::Top | Align::CenterY | Align::Bottom => 1,
        }
    }

    /// 축 위 기준점 비율(0 시작, 0.5 중심, 1 끝).
    fn fraction(self) -> f32 {
        match self {
            Align::Left | Align::Top => 0.0,
            Align::CenterX | Align::CenterY => 0.5,
            Align::Right | Align::Bottom => 1.0,
        }
    }

    /// CLI·MCP 이름.
    pub fn name(self) -> &'static str {
        match self {
            Align::Left => "left",
            Align::CenterX => "center-x",
            Align::Right => "right",
            Align::Top => "top",
            Align::CenterY => "center-y",
            Align::Bottom => "bottom",
        }
    }

    /// 이름에서 찾습니다.
    pub fn from_name(name: &str) -> Option<Align> {
        Align::ALL.into_iter().find(|a| a.name() == name)
    }
}

/// 정렬 기준.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reference {
    /// 부모 상자(단일 선택).
    Parent(Box4),
    /// 선택 전체의 경계(다중 선택 기본).
    Selection,
    /// 기준 객체(primary selection, 목록 번호). 기준 객체는 움직이지 않습니다.
    Key(usize),
}

/// 분배 2종. 가장 바깥 두 객체를 고정하고 사이 간격을 같게 합니다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Distribute {
    /// 가로 간격.
    Horizontal,
    /// 세로 간격.
    Vertical,
}

impl Distribute {
    fn axis(self) -> usize {
        match self {
            Distribute::Horizontal => 0,
            Distribute::Vertical => 1,
        }
    }
}

/// 행열 정리의 기본 간격(px). XII.10.2 단위 ADR(ADR-0104)이 다른 값을 정하면 그 값으로 바꿉니다(ADR-0105 결정 6).
pub const DEFAULT_GRID_GAP: f32 = 10.0;

fn valid(boxes: &[Box4]) -> bool {
    boxes
        .iter()
        .all(|b| b.iter().all(|v| v.is_finite()) && b[2] >= 0.0 && b[3] >= 0.0)
}

/// 상자들의 경계.
pub fn union(boxes: &[Box4]) -> Option<Box4> {
    let first = boxes.first()?;
    let mut min = [first[0], first[1]];
    let mut max = [first[0] + first[2], first[1] + first[3]];
    for b in &boxes[1..] {
        min = [min[0].min(b[0]), min[1].min(b[1])];
        max = [max[0].max(b[0] + b[2]), max[1].max(b[1] + b[3])];
    }
    Some([min[0], min[1], max[0] - min[0], max[1] - min[1]])
}

/// 정렬 이동량(상자 순서). 비유한·음수 크기 상자, 빈 목록, 범위 밖 기준 번호는 `None`입니다.
pub fn align_deltas(boxes: &[Box4], align: Align, reference: Reference) -> Option<Vec<[f32; 2]>> {
    if boxes.is_empty() || !valid(boxes) {
        return None;
    }
    let target = match reference {
        Reference::Parent(parent) => {
            if !valid(&[parent]) {
                return None;
            }
            parent
        }
        Reference::Selection => union(boxes)?,
        Reference::Key(index) => *boxes.get(index)?,
    };
    let axis = align.axis();
    let f = align.fraction();
    let goal = target[axis] + target[axis + 2] * f;
    Some(
        boxes
            .iter()
            .map(|b| {
                let mut delta = [0.0; 2];
                delta[axis] = goal - (b[axis] + b[axis + 2] * f);
                delta
            })
            .collect(),
    )
}

/// 분배 이동량(상자 순서). 상자 3개 미만은 `None`(비활성)입니다.
///
/// 축 위 중심 순서(같으면 목록 순서)로 늘어놓고 첫 상자와 마지막 상자를 고정합니다. 사이 상자는 첫 상자 끝과
/// 마지막 상자 시작 사이 공간을 같은 간격으로 나눕니다. 공간이 모자라면 간격이 음수(겹침)가 됩니다.
pub fn distribute_deltas(boxes: &[Box4], distribute: Distribute) -> Option<Vec<[f32; 2]>> {
    if boxes.len() < 3 || !valid(boxes) {
        return None;
    }
    let axis = distribute.axis();
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by(|&a, &b| {
        let center = |i: usize| boxes[i][axis] + boxes[i][axis + 2] / 2.0;
        center(a).total_cmp(&center(b)).then(a.cmp(&b))
    });
    let first = boxes[order[0]];
    let last = boxes[*order.last()?];
    let inner: f32 = order[1..order.len() - 1]
        .iter()
        .map(|&i| boxes[i][axis + 2])
        .sum();
    let space = last[axis] - (first[axis] + first[axis + 2]);
    let gap = (space - inner) / (order.len() - 1) as f32;
    let mut deltas = vec![[0.0; 2]; boxes.len()];
    let mut cursor = first[axis] + first[axis + 2] + gap;
    for &i in &order[1..order.len() - 1] {
        deltas[i][axis] = cursor - boxes[i][axis];
        cursor += boxes[i][axis + 2] + gap;
    }
    Some(deltas)
}

/// 행열 정리 이동량(상자 순서). 상자 2개 미만은 `None`입니다. 흐름 컨테이너를 만들지 않고 위치만 바꿉니다.
///
/// 읽는 순서(위 가장자리, 왼쪽 가장자리, 목록 순서)로 놓고 열 수는 `ceil(√n)`입니다. 열 너비는 그 열 상자의 최대
/// 너비, 행 높이는 그 행 상자의 최대 높이이고 칸 사이는 `gap`입니다. 첫 칸은 선택 경계의 왼쪽 위입니다.
pub fn grid_deltas(boxes: &[Box4], gap: f32) -> Option<Vec<[f32; 2]>> {
    if boxes.len() < 2 || !valid(boxes) || !gap.is_finite() || gap < 0.0 {
        return None;
    }
    let bounds = union(boxes)?;
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by(|&a, &b| {
        boxes[a][1]
            .total_cmp(&boxes[b][1])
            .then(boxes[a][0].total_cmp(&boxes[b][0]))
            .then(a.cmp(&b))
    });
    let n = order.len();
    let columns = (n as f64).sqrt().ceil() as usize;
    let rows = n.div_ceil(columns);
    let mut widths = vec![0.0f32; columns];
    let mut heights = vec![0.0f32; rows];
    for (slot, &i) in order.iter().enumerate() {
        let (row, column) = (slot / columns, slot % columns);
        widths[column] = widths[column].max(boxes[i][2]);
        heights[row] = heights[row].max(boxes[i][3]);
    }
    let offset = |sizes: &[f32], index: usize| -> f32 {
        sizes[..index].iter().map(|s| s + gap).sum::<f32>()
    };
    let mut deltas = vec![[0.0; 2]; n];
    for (slot, &i) in order.iter().enumerate() {
        let (row, column) = (slot / columns, slot % columns);
        deltas[i] = [
            bounds[0] + offset(&widths, column) - boxes[i][0],
            bounds[1] + offset(&heights, row) - boxes[i][1],
        ];
    }
    Some(deltas)
}

/// node가 놓인 배치 문맥.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowParent {
    /// 자유 배치(흐름 밖, `position: absolute` 포함). 위치를 씁니다.
    Free,
    /// flex 컨테이너의 흐름 자식.
    Flex {
        /// 주축이 가로(`row`·`row-reverse`)인지.
        row: bool,
        /// 주축이 뒤집혔는지(`row-reverse`·`column-reverse`). 흐름 순서와 화면 방향이 반대입니다.
        reverse: bool,
        /// 교차축이 뒤집혔는지(`flex-wrap: wrap-reverse`).
        wrap_reverse: bool,
    },
    /// grid 컨테이너의 흐름 자식.
    Grid,
    /// 옛 `layout_mode` 참조 Frame의 자식. CSS 의미로 풀 수 없어 배치 편집을 하지 않습니다.
    Legacy,
}

impl FlowParent {
    /// 흐름 자식인지(위치를 쓰지 않음).
    pub fn is_flow(self) -> bool {
        self != FlowParent::Free
    }
}

/// 모델의 활성 기본값 세트(ADR-0154 결정 2).
///
/// 문서를 연 쪽(ops snapshot, 앱 창 session)이 `stellar.yaml` 선택과 사용자 세트 원본을 모델에 넣고, 모델이 평탄화한
/// 결과를 들고 있습니다([`DocumentModel::style_set`]). 사용자 세트를 풀지 못하면 그 오류이고, 다른 세트로 바꾸지
/// 않습니다. 배치 판정이 필요한 호출자는 오류를 진단(편집 거부, layout 오류)으로 냅니다.
pub fn model_style_set(model: &DocumentModel) -> Result<&FlatSet, &StyleDefaultsError> {
    model.style_set()
}

/// `node`의 longhand 하나(활성 세트로 푼 값). 다른 longhand를 풀지 않습니다(ADR-0154 결정 4).
fn resolved<'a>(
    model: &'a DocumentModel,
    set: &'a FlatSet,
    node: StableId,
    longhand: LayoutLonghand,
) -> Option<Cow<'a, LayoutValue>> {
    let payload = model.payload(node)?;
    style_defaults::resolve_longhand(
        set,
        payload.kind(),
        model.layout_record(node),
        payload_size(payload),
        longhand,
    )
    .map(|(value, _)| value)
}

fn parent(model: &DocumentModel, node: StableId) -> Option<StableId> {
    crate::tree::parent_of(model, node).flatten()
}

/// Fragment를 건너뛴 첫 상자 조상(아키텍처 §12.4). 없으면 `None`입니다.
fn box_container(model: &DocumentModel, node: StableId) -> Option<StableId> {
    let mut container = parent(model, node);
    while let Some(id) = container {
        if !matches!(model.payload(id), Some(NodePayload::Fragment(_))) {
            return Some(id);
        }
        container = parent(model, id);
    }
    None
}

/// 컨테이너 node 자신의 값으로 정한 자식 배치 문맥. 옛 `layout_mode` Frame은 [`FlowParent::Legacy`], Frame이 아닌
/// node와 풀린 `display`가 `flex`·`grid`가 아닌 Frame은 [`FlowParent::Free`]입니다(ADR-0154 결정 1: 흐름 컨테이너는
/// 풀린 값만 보고, `display`를 명시했는지는 보지 않습니다).
pub fn container_context(
    set: &FlatSet,
    payload: &NodePayload,
    record: Option<&LayoutRecord>,
) -> FlowParent {
    let NodePayload::Frame(frame) = payload else {
        return FlowParent::Free;
    };
    if frame.layout_mode.is_some() {
        return FlowParent::Legacy;
    }
    let size = payload_size(payload);
    let keyword = |longhand| match style_defaults::resolve_longhand(
        set,
        payload.kind(),
        record,
        size,
        longhand,
    )
    .map(|(value, _)| value)
    .as_deref()
    {
        Some(LayoutValue::Keyword(k)) => *k,
        _ => "",
    };
    match keyword(LayoutLonghand::Display) {
        "flex" => {
            let direction = keyword(LayoutLonghand::FlexDirection);
            FlowParent::Flex {
                row: matches!(direction, "row" | "row-reverse"),
                reverse: matches!(direction, "row-reverse" | "column-reverse"),
                wrap_reverse: keyword(LayoutLonghand::FlexWrap) == "wrap-reverse",
            }
        }
        "grid" => FlowParent::Grid,
        _ => FlowParent::Free,
    }
}

/// `node`를 담은 컨테이너(Fragment를 건너뛴 첫 상자 조상)의 자식 배치 문맥. `node` 자신의 `position`은 보지 않습니다.
pub fn container_flow(model: &DocumentModel, set: &FlatSet, node: StableId) -> FlowParent {
    let Some(container) = box_container(model, node) else {
        return FlowParent::Free;
    };
    match model.payload(container) {
        Some(payload) => container_context(set, payload, model.layout_record(container)),
        None => FlowParent::Free,
    }
}

/// `node`의 배치 문맥: 흐름 컨테이너의 흐름 자식이면 그 컨테이너 문맥, 풀린 `position`이 `absolute`이거나 흐름
/// 컨테이너 밖이면 [`FlowParent::Free`]입니다. Fragment는 상자가 없으므로 그 위 첫 상자 조상이 컨테이너입니다
/// (아키텍처 §12.4).
pub fn flow_parent(model: &DocumentModel, set: &FlatSet, node: StableId) -> FlowParent {
    if matches!(
        resolved(model, set, node, LayoutLonghand::Position).as_deref(),
        Some(LayoutValue::Keyword("absolute"))
    ) {
        return FlowParent::Free;
    }
    container_flow(model, set, node)
}

/// node 하나의 배치(ADR-0154 결정 1). scene 변환, Web·React Native 내보내기, 조회·MCP가 이 판정 하나를 씁니다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Placement {
    /// 배치 root(View root, 내보내는 root). 부모가 없어 item longhand(inset, `flex-*`, `align-self` …)가 효과가
    /// 없습니다. 위치는 캔버스 배치(저장 transform)입니다.
    Root,
    /// CSS 흐름 item. 풀린 `position`이 `static`·`relative`이고, 부모가 flex·grid 컨테이너이거나 `position`을
    /// 명시했습니다. 위치·크기는 layout 결과이고 저장 transform은 그 뒤 CSS `translate`·`transform`입니다.
    Flow,
    /// absolute 상자. 풀린 `position`이 `absolute`이고 `position`이나 inset을 명시했습니다. inset은 record 값(없으면
    /// `auto`, 정적 위치)이고 저장 transform은 그 뒤 시각 이동입니다.
    Inset,
    /// 옛 자유 배치(IX.11.9 전 연결 규칙). 그 밖의 node이고 위치 원본은 저장 transform 이동입니다. CSS로는
    /// `position: absolute` + 저장 이동 `left`·`top`과 같습니다.
    Free,
}

impl Placement {
    /// 출력 이름(조회·MCP·내보내기 진단).
    pub fn name(self) -> &'static str {
        match self {
            Placement::Root => "root",
            Placement::Flow => "flow",
            Placement::Inset => "inset",
            Placement::Free => "free",
        }
    }

    /// 위치·크기를 layout 결과로 정하는지(Flow·Inset).
    pub fn uses_layout(self) -> bool {
        matches!(self, Placement::Flow | Placement::Inset)
    }
}

/// 배치 판정에 쓰는 node 자신의 값([`classify`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacementInput {
    /// 풀린 `position` keyword.
    pub position: &'static str,
    /// `position`을 명시했는지(IX.11.9 migration이 쓰는 CSS 배치 표시).
    pub position_explicit: bool,
    /// inset(`top`·`right`·`bottom`·`left`) 하나라도 명시했는지.
    pub inset_explicit: bool,
}

impl PlacementInput {
    /// node 종류·record·payload 크기에서 만듭니다. 상자가 없는 종류(Fragment)는 `None`입니다.
    pub fn of(
        set: &FlatSet,
        kind: NodeKind,
        record: Option<&LayoutRecord>,
        payload_size: Option<(f32, f32)>,
    ) -> Option<PlacementInput> {
        let (position, source) = style_defaults::resolve_longhand(
            set,
            kind,
            record,
            payload_size,
            LayoutLonghand::Position,
        )?;
        let position = match position.as_ref() {
            LayoutValue::Keyword(k) => *k,
            _ => "static",
        };
        let explicit = |longhand: LayoutLonghand| {
            longhand.applies_to(kind) && record.is_some_and(|r| r.get(longhand).is_some())
        };
        Some(PlacementInput {
            position,
            position_explicit: source == ValueSource::Explicit,
            inset_explicit: INSETS.into_iter().any(explicit),
        })
    }
}

const INSETS: [LayoutLonghand; 4] = [
    LayoutLonghand::Top,
    LayoutLonghand::Right,
    LayoutLonghand::Bottom,
    LayoutLonghand::Left,
];

/// root가 아닌 node의 배치 규칙(ADR-0154 결정 1). `parent`는 컨테이너 문맥([`container_flow`],
/// [`container_context`])입니다.
///
/// - 풀린 `position`이 `static`·`relative`: 부모가 flex·grid이거나 `position`을 명시했으면 [`Placement::Flow`], 아니면
///   [`Placement::Free`].
/// - 풀린 `position`이 `absolute`: `position`이나 inset을 명시했으면 [`Placement::Inset`], 아니면 [`Placement::Free`].
pub fn classify(input: PlacementInput, parent: FlowParent) -> Placement {
    let container = matches!(parent, FlowParent::Flex { .. } | FlowParent::Grid);
    if matches!(input.position, "static" | "relative") {
        if input.position_explicit || container {
            Placement::Flow
        } else {
            Placement::Free
        }
    } else if input.position_explicit || input.inset_explicit {
        Placement::Inset
    } else {
        Placement::Free
    }
}

/// 문서 node의 배치. `root`는 배치 root(View root 또는 내보내는 root)입니다. 상자가 없는 node(Fragment)와 없는
/// node는 [`Placement::Free`]입니다.
pub fn placement(
    model: &DocumentModel,
    set: &FlatSet,
    root: StableId,
    node: StableId,
) -> Placement {
    if node == root {
        return Placement::Root;
    }
    let Some(payload) = model.payload(node) else {
        return Placement::Free;
    };
    match PlacementInput::of(
        set,
        payload.kind(),
        model.layout_record(node),
        payload_size(payload),
    ) {
        Some(input) => classify(input, container_flow(model, set, node)),
        None => Placement::Free,
    }
}

/// ComponentInstance 상자의 layout record(ADR-0154 결정 3).
///
/// 인스턴스는 정의 root Frame을 그리므로 크기 규칙도 Frame과 같습니다. 정의 root의 payload 크기(`definition`)가 명시
/// `width`·`height`이고, 흐름 컨테이너가 교차축으로 늘이지 않습니다. 인스턴스 record에 `width`·`height`가 있으면 그
/// 축은 record 값이 이깁니다. 정의를 찾지 못하면(`definition`이 `None`) record 그대로입니다.
///
/// 돌려준 record를 [`style_defaults::resolve`]·[`style_defaults::resolve_kind`]에 넘기면 scene layout, 내보내기,
/// 조회가 같은 크기로 풉니다.
pub fn instance_layout_record(
    node: StableId,
    record: Option<&LayoutRecord>,
    definition: Option<(f32, f32)>,
) -> Option<LayoutRecord> {
    let Some((width, height)) = definition else {
        return record.cloned();
    };
    let mut out = record.cloned().unwrap_or_else(|| LayoutRecord::new(node));
    for (longhand, value) in [
        (LayoutLonghand::Width, width),
        (LayoutLonghand::Height, height),
    ] {
        if out.get(longhand).is_none() {
            // 정의 root 크기는 검증된 유한 비음수 px라 `<length>` 문법에 맞습니다.
            let _ = out.set(longhand, LayoutValue::Length(value + 0.0));
        }
    }
    Some(out)
}

/// 흐름 자식 정렬 판정.
#[derive(Clone, Debug, PartialEq)]
pub enum FlowAlign {
    /// 흐름 밖: 위치를 씁니다.
    Free,
    /// 흐름 자식: 이 longhand 하나만 바꿉니다.
    Child(SetLayoutProperty),
    /// 비활성. `hint`는 대신 바꿀 컨테이너 longhand 이름입니다(도움말).
    Disabled {
        /// 컨테이너 longhand(`justify-content`) 또는 없음.
        hint: Option<&'static str>,
    },
}

/// `node` 하나의 정렬 판정.
pub fn flow_align(model: &DocumentModel, set: &FlatSet, node: StableId, align: Align) -> FlowAlign {
    let vertical = align.axis() == 1;
    let place = |start: &'static str, end: &'static str, reverse: bool| -> &'static str {
        let f = align.fraction();
        if f == 0.5 {
            "center"
        } else if (f == 0.0) != reverse {
            start
        } else {
            end
        }
    };
    let child = |longhand: LayoutLonghand, value: &'static str| {
        FlowAlign::Child(SetLayoutProperty {
            node,
            longhand,
            value: LayoutValue::Keyword(value),
        })
    };
    match flow_parent(model, set, node) {
        FlowParent::Free => FlowAlign::Free,
        FlowParent::Legacy => FlowAlign::Disabled { hint: None },
        FlowParent::Flex {
            row, wrap_reverse, ..
        } => {
            if vertical != row {
                // 주축 정렬은 컨테이너가 정합니다.
                FlowAlign::Disabled {
                    hint: Some("justify-content"),
                }
            } else {
                child(
                    LayoutLonghand::AlignSelf,
                    place("flex-start", "flex-end", wrap_reverse),
                )
            }
        }
        FlowParent::Grid => {
            let longhand = if vertical {
                LayoutLonghand::AlignSelf
            } else {
                LayoutLonghand::JustifySelf
            };
            child(longhand, place("start", "end", false))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arrange::test_fixtures::*;
    use crate::command::Command;
    use stellar_document::layout_record::LayoutRecord;

    #[test]
    fn align_matrix_moves_each_box_to_the_reference_edge_or_center() {
        let boxes = [[0.0, 0.0, 10.0, 10.0], [20.0, 5.0, 30.0, 20.0]];
        let cases = [
            (Align::Left, [[0.0, 0.0], [-20.0, 0.0]]),
            (Align::CenterX, [[20.0, 0.0], [-10.0, 0.0]]),
            (Align::Right, [[40.0, 0.0], [0.0, 0.0]]),
            (Align::Top, [[0.0, 0.0], [0.0, -5.0]]),
            (Align::CenterY, [[0.0, 7.5], [0.0, -2.5]]),
            (Align::Bottom, [[0.0, 15.0], [0.0, 0.0]]),
        ];
        for (align, expected) in cases {
            assert_eq!(
                align_deltas(&boxes, align, Reference::Selection).unwrap(),
                expected,
                "{align:?}"
            );
        }
        // 기준 객체는 움직이지 않습니다.
        let key = align_deltas(&boxes, Align::Left, Reference::Key(1)).unwrap();
        assert_eq!(key, [[20.0, 0.0], [0.0, 0.0]]);
        // 단일 선택은 부모 기준입니다.
        let parent = align_deltas(
            &boxes[..1],
            Align::Bottom,
            Reference::Parent([0.0, 0.0, 100.0, 50.0]),
        )
        .unwrap();
        assert_eq!(parent, [[0.0, 40.0]]);
        assert!(align_deltas(&[], Align::Left, Reference::Selection).is_none());
        assert!(align_deltas(&boxes, Align::Left, Reference::Key(5)).is_none());
        assert!(align_deltas(
            &[[f32::NAN, 0.0, 1.0, 1.0]],
            Align::Left,
            Reference::Selection
        )
        .is_none());
        for align in Align::ALL {
            assert_eq!(Align::from_name(align.name()), Some(align));
        }
    }

    #[test]
    fn distribute_fixes_the_outermost_two_and_equalizes_gaps() {
        // 중심 순서: 0(0..10), 2(14..20), 1(40..50). 공간 30 - 안쪽 6 = 24 / 2 = 간격 12.
        let boxes = [
            [0.0, 0.0, 10.0, 10.0],
            [40.0, 0.0, 10.0, 10.0],
            [14.0, 3.0, 6.0, 10.0],
        ];
        let deltas = distribute_deltas(&boxes, Distribute::Horizontal).unwrap();
        assert_eq!(deltas, [[0.0, 0.0], [0.0, 0.0], [8.0, 0.0]]);
        let vertical = distribute_deltas(&boxes, Distribute::Vertical).unwrap();
        assert_eq!(vertical[0], [0.0, 0.0]);
        assert!(distribute_deltas(&boxes[..2], Distribute::Horizontal).is_none());
    }

    #[test]
    fn grid_arranges_in_reading_order_with_equal_gaps_without_a_flow_container() {
        let boxes = [
            [100.0, 100.0, 20.0, 10.0],
            [0.0, 0.0, 10.0, 30.0],
            [50.0, 0.0, 40.0, 10.0],
            [0.0, 60.0, 10.0, 10.0],
        ];
        // 읽는 순서: 1, 2, 3, 0. 2열 2행. 열 너비 [10, 40], 행 높이 [30, 10].
        let deltas = grid_deltas(&boxes, 5.0).unwrap();
        let placed: Vec<[f32; 2]> = boxes
            .iter()
            .zip(&deltas)
            .map(|(b, d)| [b[0] + d[0], b[1] + d[1]])
            .collect();
        assert_eq!(placed[1], [0.0, 0.0]);
        assert_eq!(placed[2], [15.0, 0.0]);
        assert_eq!(placed[3], [0.0, 35.0]);
        assert_eq!(placed[0], [15.0, 35.0]);
        assert!(grid_deltas(&boxes[..1], 5.0).is_none());
        assert!(grid_deltas(&boxes, -1.0).is_none());
    }

    fn container(
        model: &mut stellar_document::model::DocumentModel,
        values: &[(LayoutLonghand, &'static str)],
    ) {
        let mut record = LayoutRecord::new(sid(11));
        for (longhand, value) in values {
            record.set(*longhand, LayoutValue::Keyword(value)).unwrap();
        }
        model.set_layout_record(record).unwrap();
    }

    fn child_of_11() -> stellar_document::model::DocumentModel {
        let mut model = shapes();
        model
            .insert_node(record(30, Some(11), 0x10, rectangle(5.0, 5.0)))
            .unwrap();
        model
    }

    #[test]
    fn flow_children_change_only_self_alignment_or_are_disabled() {
        let set = style_defaults::builtin("css").unwrap();
        // 자유 배치 자식은 위치를 씁니다.
        let model = child_of_11();
        assert_eq!(
            flow_align(&model, &set, sid(30), Align::Left),
            FlowAlign::Free
        );
        // flex row: 가로는 주축(비활성, justify-content 안내), 세로는 align-self.
        let mut model = child_of_11();
        container(&mut model, &[(LayoutLonghand::Display, "flex")]);
        assert_eq!(
            flow_align(&model, &set, sid(30), Align::Right),
            FlowAlign::Disabled {
                hint: Some("justify-content")
            }
        );
        let FlowAlign::Child(set_self) = flow_align(&model, &set, sid(30), Align::Bottom) else {
            panic!()
        };
        assert_eq!(set_self.longhand, LayoutLonghand::AlignSelf);
        assert_eq!(set_self.value, LayoutValue::Keyword("flex-end"));
        // wrap-reverse는 교차축 시작·끝이 바뀝니다.
        container(
            &mut model,
            &[
                (LayoutLonghand::Display, "flex"),
                (LayoutLonghand::FlexWrap, "wrap-reverse"),
            ],
        );
        let FlowAlign::Child(set_self) = flow_align(&model, &set, sid(30), Align::Top) else {
            panic!()
        };
        assert_eq!(set_self.value, LayoutValue::Keyword("flex-end"));
        // column: 가로가 교차축.
        container(
            &mut model,
            &[
                (LayoutLonghand::Display, "flex"),
                (LayoutLonghand::FlexDirection, "column"),
            ],
        );
        let FlowAlign::Child(set_self) = flow_align(&model, &set, sid(30), Align::CenterX) else {
            panic!()
        };
        assert_eq!(
            (set_self.longhand, set_self.value),
            (LayoutLonghand::AlignSelf, LayoutValue::Keyword("center"))
        );
        // grid: 가로 justify-self, 세로 align-self.
        container(&mut model, &[(LayoutLonghand::Display, "grid")]);
        let FlowAlign::Child(set_self) = flow_align(&model, &set, sid(30), Align::Right) else {
            panic!()
        };
        assert_eq!(
            (set_self.longhand, set_self.value.clone()),
            (LayoutLonghand::JustifySelf, LayoutValue::Keyword("end"))
        );
        // 적용하면 바뀐 longhand는 그 하나뿐입니다.
        let (state, _) = apply(model, vec![Command::SetLayoutProperty(set_self)]);
        let record = state.model().layout_record(sid(30)).unwrap();
        assert_eq!(record.iter().count(), 1);
        // react-native 세트는 Frame 기본이 flex(column)입니다.
        let rn = style_defaults::builtin("react-native").unwrap();
        let model = child_of_11();
        assert!(flow_parent(&model, &rn, sid(30)).is_flow());
        // absolute 자식은 흐름 밖입니다.
        let mut model = child_of_11();
        container(&mut model, &[(LayoutLonghand::Display, "flex")]);
        let mut own = LayoutRecord::new(sid(30));
        own.set(LayoutLonghand::Position, LayoutValue::Keyword("absolute"))
            .unwrap();
        model.set_layout_record(own).unwrap();
        assert_eq!(flow_parent(&model, &set, sid(30)), FlowParent::Free);
    }

    #[test]
    fn flow_parent_skips_fragments_and_reports_a_reversed_main_axis() {
        let set = style_defaults::builtin("css").unwrap();
        // 11(Frame) 아래 Fragment 40, 그 아래 Rectangle 41. 컨테이너는 Fragment가 아니라 11입니다.
        let mut model = shapes();
        model
            .insert_node(record(
                40,
                Some(11),
                0x10,
                stellar_document::records::NodePayload::Fragment(
                    stellar_document::fragment::FragmentPayload,
                ),
            ))
            .unwrap();
        model
            .insert_node(record(41, Some(40), 0x10, rectangle(5.0, 5.0)))
            .unwrap();
        container(
            &mut model,
            &[
                (LayoutLonghand::Display, "flex"),
                (LayoutLonghand::FlexDirection, "column-reverse"),
            ],
        );
        assert_eq!(
            flow_parent(&model, &set, sid(41)),
            FlowParent::Flex {
                row: false,
                reverse: true,
                wrap_reverse: false,
            }
        );
        container(&mut model, &[(LayoutLonghand::Display, "flex")]);
        assert_eq!(
            flow_parent(&model, &set, sid(41)),
            FlowParent::Flex {
                row: true,
                reverse: false,
                wrap_reverse: false,
            }
        );
    }

    #[test]
    fn placement_rule_table_is_one_function_for_every_path() {
        // ADR-0154 결정 1: (풀린 position, position 명시, inset 명시, 부모 문맥) → 배치.
        let flex = FlowParent::Flex {
            row: true,
            reverse: false,
            wrap_reverse: false,
        };
        let input = |position, position_explicit, inset_explicit| PlacementInput {
            position,
            position_explicit,
            inset_explicit,
        };
        let cases = [
            // 흐름 컨테이너 자식은 정적 위치면 흐름 item입니다.
            (input("static", false, false), flex, Placement::Flow),
            (
                input("relative", false, true),
                FlowParent::Grid,
                Placement::Flow,
            ),
            // 흐름 컨테이너가 아니면 position을 명시해야 흐름(block) item입니다.
            (
                input("static", false, false),
                FlowParent::Free,
                Placement::Free,
            ),
            (
                input("static", false, true),
                FlowParent::Free,
                Placement::Free,
            ),
            (
                input("relative", true, false),
                FlowParent::Free,
                Placement::Flow,
            ),
            (
                input("static", false, false),
                FlowParent::Legacy,
                Placement::Free,
            ),
            // absolute는 position이나 inset을 명시하면 inset, 아니면(세트 기본값) 자유 배치입니다.
            (input("absolute", true, false), flex, Placement::Inset),
            (
                input("absolute", false, true),
                FlowParent::Free,
                Placement::Inset,
            ),
            (input("absolute", false, false), flex, Placement::Free),
        ];
        for (input, parent, expected) in cases {
            assert_eq!(classify(input, parent), expected, "{input:?} {parent:?}");
        }
        for placement in [
            Placement::Root,
            Placement::Flow,
            Placement::Inset,
            Placement::Free,
        ] {
            assert_eq!(
                placement.uses_layout(),
                matches!(placement.name(), "flow" | "inset")
            );
        }
    }

    #[test]
    fn explicit_block_display_is_not_a_flow_container_and_roots_are_roots() {
        let set = style_defaults::builtin("css").unwrap();
        let mut model = child_of_11();
        // display: block을 명시해도 기본값 block과 같은 배치입니다(출처가 아니라 풀린 값).
        container(&mut model, &[(LayoutLonghand::Display, "block")]);
        assert_eq!(container_flow(&model, &set, sid(30)), FlowParent::Free);
        assert_eq!(placement(&model, &set, sid(10), sid(30)), Placement::Free);
        assert_eq!(placement(&model, &set, sid(10), sid(10)), Placement::Root);
        // position을 명시하면 block 흐름 item, absolute 명시는 inset입니다.
        let mut own = LayoutRecord::new(sid(30));
        own.set(LayoutLonghand::Position, LayoutValue::Keyword("relative"))
            .unwrap();
        model.set_layout_record(own.clone()).unwrap();
        assert_eq!(placement(&model, &set, sid(10), sid(30)), Placement::Flow);
        own.set(LayoutLonghand::Position, LayoutValue::Keyword("absolute"))
            .unwrap();
        model.set_layout_record(own).unwrap();
        assert_eq!(placement(&model, &set, sid(10), sid(30)), Placement::Inset);
        // react-native 세트는 Frame 기본 display가 flex라 record 없는 자식도 흐름 item입니다.
        let rn = style_defaults::builtin("react-native").unwrap();
        let model = child_of_11();
        assert_eq!(placement(&model, &rn, sid(10), sid(30)), Placement::Flow);
    }

    #[test]
    fn model_style_set_reports_unresolvable_sets_instead_of_using_css() {
        let mut model = shapes();
        assert_eq!(model_style_set(&model).unwrap().name(), "css");
        model.set_style_defaults("react-native");
        assert_eq!(model_style_set(&model).unwrap().name(), "react-native");
        // 사용자 세트 원본이 없는 이름은 오류입니다(이전에는 조용히 css).
        model.set_style_defaults("brand");
        assert_eq!(
            model_style_set(&model).unwrap_err().code(),
            "unknown-style-defaults"
        );
        // 이름과 사용자 세트를 함께 넣으면 풀리고, 이름만 바꾸는 command·undo도 같은 사용자 세트로 다시 풉니다.
        let brand = style_defaults::UserSetSource {
            name: "brand".into(),
            extends: "react-native".into(),
            common: Vec::new(),
            sections: Vec::new(),
        };
        let sets: style_defaults::UserSets = [("brand".to_string(), brand)].into_iter().collect();
        model.replace_style_defaults(style_defaults::ActiveStyleDefaults::new(
            "brand",
            std::sync::Arc::new(sets),
        ));
        assert_eq!(model_style_set(&model).unwrap().name(), "brand");
        let (state, _) = apply(
            model,
            vec![Command::SetStyleDefaults(
                crate::style_defaults::SetStyleDefaults { name: "css".into() },
            )],
        );
        let mut model = state.into_model();
        assert_eq!(model_style_set(&model).unwrap().name(), "css");
        model.set_style_defaults("brand");
        assert_eq!(model_style_set(&model).unwrap().name(), "brand");
    }

    #[test]
    fn instance_boxes_take_the_definition_size_unless_the_record_says_otherwise() {
        let none = instance_layout_record(sid(60), None, Some((60.0, 30.0))).unwrap();
        assert_eq!(
            none.get(LayoutLonghand::Width),
            Some(&LayoutValue::Length(60.0))
        );
        assert_eq!(
            none.get(LayoutLonghand::Height),
            Some(&LayoutValue::Length(30.0))
        );
        let mut own = LayoutRecord::new(sid(60));
        own.set(LayoutLonghand::Height, LayoutValue::Keyword("auto"))
            .unwrap();
        own.set(LayoutLonghand::FlexGrow, LayoutValue::Number(1.0))
            .unwrap();
        let mixed = instance_layout_record(sid(60), Some(&own), Some((60.0, 30.0))).unwrap();
        assert_eq!(
            mixed.get(LayoutLonghand::Width),
            Some(&LayoutValue::Length(60.0))
        );
        assert_eq!(
            mixed.get(LayoutLonghand::Height),
            Some(&LayoutValue::Keyword("auto"))
        );
        assert_eq!(
            mixed.get(LayoutLonghand::FlexGrow),
            Some(&LayoutValue::Number(1.0))
        );
        // 정의를 찾지 못하면 record 그대로입니다.
        assert_eq!(instance_layout_record(sid(60), Some(&own), None), Some(own));
        assert_eq!(instance_layout_record(sid(60), None, None), None);
    }
}
