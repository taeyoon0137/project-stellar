//! node layout record: CSS 레이아웃 longhand의 명시 값 (IX.11.6, ADR-0086).
//!
//! 상자를 가진 node(Frame, Shape, Path, Text, Image, ComponentInstance)마다 레이아웃 longhand의 **명시 값만**
//! 담은 희소 record를 하나 둡니다. 명시하지 않은 longhand는 record에 없고, 활성 기본값 세트
//! ([`crate::css::style_defaults`])가 값을 정합니다(ADR-0082 결정 1). record는 modifier stack처럼 payload와
//! 분리된 목록([`crate::records::DocumentRecords::layout_records`])으로 저장합니다.
//!
//! - item longhand(`position`, inset, 크기, `flex-*`, `align-self`·`justify-self`, `grid-*-start`·`-end`,
//!   `box-sizing`)는 상자를 가진 모든 node 종류에 같은 key로 붙습니다.
//! - container longhand(`display`, `padding-*`, `flex-direction` …, `grid-template-*`)는 Frame에만 붙습니다.
//! - Frame·Rectangle·Ellipse·Polygon·Image의 `width`·`height`는 payload 크기(기존 key `0x0108`·`0x0301`·`0x0602`
//!   등)가 저장 위치입니다. 이 종류의 record에는 `width`·`height`를 두지 않습니다(같은 값을 두 곳에 두지 않음).
//! - Fragment는 상자가 없어 record를 가질 수 없습니다(아키텍처 §12.4).
//!
//! 값의 CSS 텍스트는 [`crate::css::value`]의 수 표기(`format_length` 등)를 그대로 씁니다. 해석도 수 부분은
//! [`crate::css::value::parse`]를 거칩니다.
//!
//! # binary 형식
//!
//! `node`(16) + 항목 수 `u16` LE + 항목*(longhand 번호 `u16` LE + 값). 항목은 longhand 번호 오름차순이고 같은
//! longhand는 한 번만 나옵니다. 값은 tag `u8` 뒤에 payload입니다([`LayoutValue`] 참고). f32는 LE이고 `-0.0`은
//! `0.0`으로 씁니다.

use std::collections::BTreeMap;
use std::fmt;

use stellar_core_types::ids::StableId;
use stellar_core_types::property::PropertyKey;

use crate::css::grammar::{CssGrammar, LENGTH_NON_NEGATIVE, LENGTH_SIGNED};
use crate::css::value::{self, format_length, format_number, format_percentage, CssValue};
use crate::node_kind::NodeKind;
use crate::records::NodePayload;
use crate::shape::ShapeGeometry;

/// longhand가 붙는 범위.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LayoutRole {
    /// 상자를 가진 모든 node(부모 배치에 참여하는 쪽).
    Item,
    /// Frame만(자식을 배치하는 쪽).
    Container,
}

/// 값 문법.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutGrammar {
    /// keyword 하나.
    Keyword(&'static [&'static str]),
    /// `auto | <length> | <percentage>`(inset, 음수 허용).
    Inset,
    /// `auto | <length> | <percentage> | min-content | max-content | fit-content`(비음수).
    Size,
    /// `none | <length> | <percentage> | min-content | max-content | fit-content`(비음수).
    MaxSize,
    /// `auto | <number> / <number>`(양수).
    AspectRatio,
    /// `<number>`(비음수).
    NonNegativeNumber,
    /// `auto | content | <length> | <percentage>`(비음수).
    FlexBasis,
    /// `auto | <integer>(0 아님) | span <integer>(1 이상)`.
    GridLine,
    /// `<length>`(비음수).
    NonNegativeLength,
    /// `normal | <length>`(비음수).
    Gap,
    /// `none | <track-size>+`.
    TrackList,
    /// `<track-size>+`.
    AutoTracks,
}

/// 레이아웃 longhand. 번호([`LayoutLonghand::id`])는 저장 형식의 일부입니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LayoutLonghand {
    /// `position`.
    Position,
    /// `box-sizing`.
    BoxSizing,
    /// `top`.
    Top,
    /// `right`.
    Right,
    /// `bottom`.
    Bottom,
    /// `left`.
    Left,
    /// `width`.
    Width,
    /// `height`.
    Height,
    /// `min-width`.
    MinWidth,
    /// `min-height`.
    MinHeight,
    /// `max-width`.
    MaxWidth,
    /// `max-height`.
    MaxHeight,
    /// `aspect-ratio`.
    AspectRatio,
    /// `flex-grow`.
    FlexGrow,
    /// `flex-shrink`.
    FlexShrink,
    /// `flex-basis`.
    FlexBasis,
    /// `align-self`.
    AlignSelf,
    /// `justify-self`.
    JustifySelf,
    /// `grid-column-start`.
    GridColumnStart,
    /// `grid-column-end`.
    GridColumnEnd,
    /// `grid-row-start`.
    GridRowStart,
    /// `grid-row-end`.
    GridRowEnd,
    /// `display`.
    Display,
    /// `padding-top`.
    PaddingTop,
    /// `padding-right`.
    PaddingRight,
    /// `padding-bottom`.
    PaddingBottom,
    /// `padding-left`.
    PaddingLeft,
    /// `flex-direction`.
    FlexDirection,
    /// `flex-wrap`.
    FlexWrap,
    /// `justify-content`.
    JustifyContent,
    /// `align-content`.
    AlignContent,
    /// `align-items`.
    AlignItems,
    /// `justify-items`.
    JustifyItems,
    /// `row-gap`.
    RowGap,
    /// `column-gap`.
    ColumnGap,
    /// `grid-template-columns`.
    GridTemplateColumns,
    /// `grid-template-rows`.
    GridTemplateRows,
    /// `grid-auto-columns`.
    GridAutoColumns,
    /// `grid-auto-rows`.
    GridAutoRows,
    /// `grid-auto-flow`.
    GridAutoFlow,
}

const CONTENT_ALIGNMENT: &[&str] = &[
    "normal",
    "start",
    "end",
    "flex-start",
    "flex-end",
    "center",
    "space-between",
    "space-around",
    "space-evenly",
    "stretch",
];
const ITEM_ALIGNMENT: &[&str] = &[
    "normal",
    "stretch",
    "start",
    "end",
    "flex-start",
    "flex-end",
    "center",
    "baseline",
];
const SELF_ALIGNMENT: &[&str] = &[
    "auto",
    "normal",
    "stretch",
    "start",
    "end",
    "flex-start",
    "flex-end",
    "center",
    "baseline",
];

/// node 공통(`0x00xx`) item longhand key.
pub mod keys {
    use stellar_core_types::property::PropertyKey;

    /// `position`.
    pub const POSITION: PropertyKey = PropertyKey(0x0010);
    /// `box-sizing`.
    pub const BOX_SIZING: PropertyKey = PropertyKey(0x0011);
    /// `top`.
    pub const TOP: PropertyKey = PropertyKey(0x0012);
    /// `right`.
    pub const RIGHT: PropertyKey = PropertyKey(0x0013);
    /// `bottom`.
    pub const BOTTOM: PropertyKey = PropertyKey(0x0014);
    /// `left`.
    pub const LEFT: PropertyKey = PropertyKey(0x0015);
    /// `min-width`.
    pub const MIN_WIDTH: PropertyKey = PropertyKey(0x0018);
    /// `min-height`.
    pub const MIN_HEIGHT: PropertyKey = PropertyKey(0x0019);
    /// `max-width`.
    pub const MAX_WIDTH: PropertyKey = PropertyKey(0x001a);
    /// `max-height`.
    pub const MAX_HEIGHT: PropertyKey = PropertyKey(0x001b);
    /// `aspect-ratio`.
    pub const ASPECT_RATIO: PropertyKey = PropertyKey(0x001c);
    /// `flex-grow`.
    pub const FLEX_GROW: PropertyKey = PropertyKey(0x001d);
    /// `flex-shrink`.
    pub const FLEX_SHRINK: PropertyKey = PropertyKey(0x001e);
    /// `flex-basis`.
    pub const FLEX_BASIS: PropertyKey = PropertyKey(0x001f);
    /// `align-self`.
    pub const ALIGN_SELF: PropertyKey = PropertyKey(0x0020);
    /// `justify-self`.
    pub const JUSTIFY_SELF: PropertyKey = PropertyKey(0x0021);
    /// `grid-column-start`.
    pub const GRID_COLUMN_START: PropertyKey = PropertyKey(0x0022);
    /// `grid-column-end`.
    pub const GRID_COLUMN_END: PropertyKey = PropertyKey(0x0023);
    /// `grid-row-start`.
    pub const GRID_ROW_START: PropertyKey = PropertyKey(0x0024);
    /// `grid-row-end`.
    pub const GRID_ROW_END: PropertyKey = PropertyKey(0x0025);
    /// payload 크기가 없는 종류(Text, Path, Line, ComponentInstance)의 `width`.
    pub const WIDTH: PropertyKey = PropertyKey(0x0016);
    /// payload 크기가 없는 종류의 `height`.
    pub const HEIGHT: PropertyKey = PropertyKey(0x0017);
}

/// Frame(`0x01xx`) container longhand key.
pub mod frame_keys {
    use stellar_core_types::property::PropertyKey;

    /// `display`.
    pub const DISPLAY: PropertyKey = PropertyKey(0x0110);
    /// `padding-top`.
    pub const PADDING_TOP: PropertyKey = PropertyKey(0x0111);
    /// `padding-right`.
    pub const PADDING_RIGHT: PropertyKey = PropertyKey(0x0112);
    /// `padding-bottom`.
    pub const PADDING_BOTTOM: PropertyKey = PropertyKey(0x0113);
    /// `padding-left`.
    pub const PADDING_LEFT: PropertyKey = PropertyKey(0x0114);
    /// `flex-direction`.
    pub const FLEX_DIRECTION: PropertyKey = PropertyKey(0x0115);
    /// `flex-wrap`.
    pub const FLEX_WRAP: PropertyKey = PropertyKey(0x0116);
    /// `justify-content`.
    pub const JUSTIFY_CONTENT: PropertyKey = PropertyKey(0x0117);
    /// `align-content`.
    pub const ALIGN_CONTENT: PropertyKey = PropertyKey(0x0118);
    /// `align-items`.
    pub const ALIGN_ITEMS: PropertyKey = PropertyKey(0x0119);
    /// `justify-items`.
    pub const JUSTIFY_ITEMS: PropertyKey = PropertyKey(0x011a);
    /// `row-gap`.
    pub const ROW_GAP: PropertyKey = PropertyKey(0x011b);
    /// `column-gap`.
    pub const COLUMN_GAP: PropertyKey = PropertyKey(0x011c);
    /// `grid-template-columns`.
    pub const GRID_TEMPLATE_COLUMNS: PropertyKey = PropertyKey(0x011d);
    /// `grid-template-rows`.
    pub const GRID_TEMPLATE_ROWS: PropertyKey = PropertyKey(0x011e);
    /// `grid-auto-columns`.
    pub const GRID_AUTO_COLUMNS: PropertyKey = PropertyKey(0x011f);
    /// `grid-auto-rows`.
    pub const GRID_AUTO_ROWS: PropertyKey = PropertyKey(0x0120);
    /// `grid-auto-flow`.
    pub const GRID_AUTO_FLOW: PropertyKey = PropertyKey(0x0121);
}

impl LayoutLonghand {
    /// 모든 longhand(번호 오름차순, item 먼저).
    pub const ALL: [LayoutLonghand; 40] = [
        LayoutLonghand::Position,
        LayoutLonghand::BoxSizing,
        LayoutLonghand::Top,
        LayoutLonghand::Right,
        LayoutLonghand::Bottom,
        LayoutLonghand::Left,
        LayoutLonghand::Width,
        LayoutLonghand::Height,
        LayoutLonghand::MinWidth,
        LayoutLonghand::MinHeight,
        LayoutLonghand::MaxWidth,
        LayoutLonghand::MaxHeight,
        LayoutLonghand::AspectRatio,
        LayoutLonghand::FlexGrow,
        LayoutLonghand::FlexShrink,
        LayoutLonghand::FlexBasis,
        LayoutLonghand::AlignSelf,
        LayoutLonghand::JustifySelf,
        LayoutLonghand::GridColumnStart,
        LayoutLonghand::GridColumnEnd,
        LayoutLonghand::GridRowStart,
        LayoutLonghand::GridRowEnd,
        LayoutLonghand::Display,
        LayoutLonghand::PaddingTop,
        LayoutLonghand::PaddingRight,
        LayoutLonghand::PaddingBottom,
        LayoutLonghand::PaddingLeft,
        LayoutLonghand::FlexDirection,
        LayoutLonghand::FlexWrap,
        LayoutLonghand::JustifyContent,
        LayoutLonghand::AlignContent,
        LayoutLonghand::AlignItems,
        LayoutLonghand::JustifyItems,
        LayoutLonghand::RowGap,
        LayoutLonghand::ColumnGap,
        LayoutLonghand::GridTemplateColumns,
        LayoutLonghand::GridTemplateRows,
        LayoutLonghand::GridAutoColumns,
        LayoutLonghand::GridAutoRows,
        LayoutLonghand::GridAutoFlow,
    ];

    /// [`LayoutLonghand::ALL`] 안 순번(고정 배열 조회용). enum 선언 순서가 `ALL` 순서와 같습니다(test가 확인).
    pub fn index(self) -> usize {
        self as usize
    }

    /// 저장 번호. node 공통 key 또는 Frame key의 숫자 값과 같습니다(`width`·`height`는 node 공통 key).
    pub fn id(self) -> u16 {
        self.record_key().0 as u16
    }

    /// record에 쓰는 key.
    pub fn record_key(self) -> PropertyKey {
        use LayoutLonghand as L;
        match self {
            L::Position => keys::POSITION,
            L::BoxSizing => keys::BOX_SIZING,
            L::Top => keys::TOP,
            L::Right => keys::RIGHT,
            L::Bottom => keys::BOTTOM,
            L::Left => keys::LEFT,
            L::Width => keys::WIDTH,
            L::Height => keys::HEIGHT,
            L::MinWidth => keys::MIN_WIDTH,
            L::MinHeight => keys::MIN_HEIGHT,
            L::MaxWidth => keys::MAX_WIDTH,
            L::MaxHeight => keys::MAX_HEIGHT,
            L::AspectRatio => keys::ASPECT_RATIO,
            L::FlexGrow => keys::FLEX_GROW,
            L::FlexShrink => keys::FLEX_SHRINK,
            L::FlexBasis => keys::FLEX_BASIS,
            L::AlignSelf => keys::ALIGN_SELF,
            L::JustifySelf => keys::JUSTIFY_SELF,
            L::GridColumnStart => keys::GRID_COLUMN_START,
            L::GridColumnEnd => keys::GRID_COLUMN_END,
            L::GridRowStart => keys::GRID_ROW_START,
            L::GridRowEnd => keys::GRID_ROW_END,
            L::Display => frame_keys::DISPLAY,
            L::PaddingTop => frame_keys::PADDING_TOP,
            L::PaddingRight => frame_keys::PADDING_RIGHT,
            L::PaddingBottom => frame_keys::PADDING_BOTTOM,
            L::PaddingLeft => frame_keys::PADDING_LEFT,
            L::FlexDirection => frame_keys::FLEX_DIRECTION,
            L::FlexWrap => frame_keys::FLEX_WRAP,
            L::JustifyContent => frame_keys::JUSTIFY_CONTENT,
            L::AlignContent => frame_keys::ALIGN_CONTENT,
            L::AlignItems => frame_keys::ALIGN_ITEMS,
            L::JustifyItems => frame_keys::JUSTIFY_ITEMS,
            L::RowGap => frame_keys::ROW_GAP,
            L::ColumnGap => frame_keys::COLUMN_GAP,
            L::GridTemplateColumns => frame_keys::GRID_TEMPLATE_COLUMNS,
            L::GridTemplateRows => frame_keys::GRID_TEMPLATE_ROWS,
            L::GridAutoColumns => frame_keys::GRID_AUTO_COLUMNS,
            L::GridAutoRows => frame_keys::GRID_AUTO_ROWS,
            L::GridAutoFlow => frame_keys::GRID_AUTO_FLOW,
        }
    }

    /// `kind` node에서 이 longhand를 가리키는 속성 key. `width`·`height`는 payload 크기가 있는 종류면 그
    /// payload key입니다(IX.11.22·IX.11.3이 할당한 key).
    pub fn key_for(self, payload: &NodePayload) -> PropertyKey {
        match (self, payload_size_keys(payload)) {
            (LayoutLonghand::Width, Some((width, _))) => width,
            (LayoutLonghand::Height, Some((_, height))) => height,
            _ => self.record_key(),
        }
    }

    /// 번호에서 복원합니다.
    pub fn from_id(id: u16) -> Option<LayoutLonghand> {
        LayoutLonghand::ALL.into_iter().find(|l| l.id() == id)
    }

    /// CSS longhand 이름.
    pub fn name(self) -> &'static str {
        use LayoutLonghand as L;
        match self {
            L::Position => "position",
            L::BoxSizing => "box-sizing",
            L::Top => "top",
            L::Right => "right",
            L::Bottom => "bottom",
            L::Left => "left",
            L::Width => "width",
            L::Height => "height",
            L::MinWidth => "min-width",
            L::MinHeight => "min-height",
            L::MaxWidth => "max-width",
            L::MaxHeight => "max-height",
            L::AspectRatio => "aspect-ratio",
            L::FlexGrow => "flex-grow",
            L::FlexShrink => "flex-shrink",
            L::FlexBasis => "flex-basis",
            L::AlignSelf => "align-self",
            L::JustifySelf => "justify-self",
            L::GridColumnStart => "grid-column-start",
            L::GridColumnEnd => "grid-column-end",
            L::GridRowStart => "grid-row-start",
            L::GridRowEnd => "grid-row-end",
            L::Display => "display",
            L::PaddingTop => "padding-top",
            L::PaddingRight => "padding-right",
            L::PaddingBottom => "padding-bottom",
            L::PaddingLeft => "padding-left",
            L::FlexDirection => "flex-direction",
            L::FlexWrap => "flex-wrap",
            L::JustifyContent => "justify-content",
            L::AlignContent => "align-content",
            L::AlignItems => "align-items",
            L::JustifyItems => "justify-items",
            L::RowGap => "row-gap",
            L::ColumnGap => "column-gap",
            L::GridTemplateColumns => "grid-template-columns",
            L::GridTemplateRows => "grid-template-rows",
            L::GridAutoColumns => "grid-auto-columns",
            L::GridAutoRows => "grid-auto-rows",
            L::GridAutoFlow => "grid-auto-flow",
        }
    }

    /// CSS 이름에서 찾습니다.
    pub fn from_name(name: &str) -> Option<LayoutLonghand> {
        LayoutLonghand::ALL.into_iter().find(|l| l.name() == name)
    }

    /// 범위.
    pub fn role(self) -> LayoutRole {
        if self.id() >= 0x0100 {
            LayoutRole::Container
        } else {
            LayoutRole::Item
        }
    }

    /// 값 문법.
    pub fn grammar(self) -> LayoutGrammar {
        use LayoutGrammar as G;
        use LayoutLonghand as L;
        match self {
            L::Position => G::Keyword(&["static", "relative", "absolute"]),
            L::BoxSizing => G::Keyword(&["content-box", "border-box"]),
            L::Top | L::Right | L::Bottom | L::Left => G::Inset,
            L::Width | L::Height | L::MinWidth | L::MinHeight => G::Size,
            L::MaxWidth | L::MaxHeight => G::MaxSize,
            L::AspectRatio => G::AspectRatio,
            L::FlexGrow | L::FlexShrink => G::NonNegativeNumber,
            L::FlexBasis => G::FlexBasis,
            L::AlignSelf | L::JustifySelf => G::Keyword(SELF_ALIGNMENT),
            L::GridColumnStart | L::GridColumnEnd | L::GridRowStart | L::GridRowEnd => G::GridLine,
            L::Display => G::Keyword(&["block", "flex", "grid", "none"]),
            L::PaddingTop | L::PaddingRight | L::PaddingBottom | L::PaddingLeft => {
                G::NonNegativeLength
            }
            L::FlexDirection => G::Keyword(&["row", "row-reverse", "column", "column-reverse"]),
            L::FlexWrap => G::Keyword(&["nowrap", "wrap", "wrap-reverse"]),
            L::JustifyContent | L::AlignContent => G::Keyword(CONTENT_ALIGNMENT),
            L::AlignItems | L::JustifyItems => G::Keyword(ITEM_ALIGNMENT),
            L::RowGap | L::ColumnGap => G::Gap,
            L::GridTemplateColumns | L::GridTemplateRows => G::TrackList,
            L::GridAutoColumns | L::GridAutoRows => G::AutoTracks,
            L::GridAutoFlow => G::Keyword(&["row", "column"]),
        }
    }

    /// `payload` node가 이 longhand를 가질 수 있는지(record 또는 payload).
    pub fn applies_to(self, kind: NodeKind) -> bool {
        match kind {
            NodeKind::Fragment => false,
            NodeKind::Frame => true,
            _ => self.role() == LayoutRole::Item,
        }
    }
}

impl fmt::Display for LayoutLonghand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// payload 크기가 `width`·`height` 저장 위치인 종류의 (width key, height key).
pub fn payload_size_keys(payload: &NodePayload) -> Option<(PropertyKey, PropertyKey)> {
    use crate::payload_metadata::{image_keys, shape_keys};
    match payload {
        NodePayload::Frame(_) => Some((crate::frame::keys::WIDTH, crate::frame::keys::HEIGHT)),
        NodePayload::Shape(
            ShapeGeometry::Rectangle(_) | ShapeGeometry::Ellipse(_) | ShapeGeometry::Polygon(_),
        ) => Some((shape_keys::WIDTH, shape_keys::HEIGHT)),
        NodePayload::Image(_) => Some((image_keys::WIDTH, image_keys::HEIGHT)),
        _ => None,
    }
}

/// payload 크기(px). [`payload_size_keys`]가 `Some`인 종류만 값이 있습니다.
pub fn payload_size(payload: &NodePayload) -> Option<(f32, f32)> {
    match payload {
        NodePayload::Frame(frame) => Some((frame.size.width(), frame.size.height())),
        NodePayload::Shape(ShapeGeometry::Rectangle(rect)) => {
            Some((rect.size.width(), rect.size.height()))
        }
        NodePayload::Shape(ShapeGeometry::Ellipse(ellipse)) => Some((
            ellipse.bounds.size().width(),
            ellipse.bounds.size().height(),
        )),
        NodePayload::Shape(ShapeGeometry::Polygon(polygon)) => Some((
            polygon.bounds().size().width(),
            polygon.bounds().size().height(),
        )),
        NodePayload::Image(image) => Some((image.size.width(), image.size.height())),
        _ => None,
    }
}

/// grid track breadth.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrackBreadth {
    /// `auto`.
    Auto,
    /// `<length>`(px, 비음수).
    Length(f32),
    /// `<percentage>`(비음수).
    Percentage(f32),
    /// `min-content`.
    MinContent,
    /// `max-content`.
    MaxContent,
    /// `<flex>`(`fr`, 비음수). `minmax()`의 첫 인자에는 올 수 없습니다.
    Fraction(f32),
}

/// `<track-size>` 하나.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Track {
    /// breadth 하나.
    Breadth(TrackBreadth),
    /// `minmax(min, max)`.
    MinMax(TrackBreadth, TrackBreadth),
    /// `fit-content(<length> | <percentage>)`.
    FitContent(TrackBreadth),
}

/// longhand 값 하나(정규형).
#[derive(Debug, Clone, PartialEq)]
pub enum LayoutValue {
    /// keyword(longhand keyword 목록의 정규 이름).
    Keyword(&'static str),
    /// `<length>`(px).
    Length(f32),
    /// `<percentage>`.
    Percentage(f32),
    /// `<number>`.
    Number(f32),
    /// `<integer>` grid line.
    Line(i16),
    /// `span <integer>`.
    Span(u16),
    /// `<number> / <number>`.
    Ratio(f32, f32),
    /// track 목록(비어 있지 않음). `none`은 keyword입니다.
    Tracks(Vec<Track>),
}

/// 값 해석 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutValueError {
    /// 안정 오류 code.
    pub code: &'static str,
    /// 설명.
    pub message: String,
}

impl LayoutValueError {
    fn invalid(message: impl Into<String>) -> LayoutValueError {
        LayoutValueError {
            code: "invalid-value",
            message: message.into(),
        }
    }
}

impl fmt::Display for LayoutValueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for LayoutValueError {}

impl From<value::CssValueError> for LayoutValueError {
    fn from(error: value::CssValueError) -> LayoutValueError {
        LayoutValueError {
            code: error.code,
            message: error.message,
        }
    }
}

fn number_with(grammar: CssGrammar, text: &str) -> Result<CssValue, LayoutValueError> {
    Ok(value::parse(grammar, text)?)
}

fn length(text: &str, non_negative: bool) -> Result<f32, LayoutValueError> {
    let grammar = if non_negative {
        LENGTH_NON_NEGATIVE
    } else {
        LENGTH_SIGNED
    };
    match number_with(grammar, text)? {
        CssValue::Length(v) => Ok(v + 0.0),
        _ => Err(LayoutValueError::invalid("길이가 아닙니다")),
    }
}

fn percentage(text: &str, non_negative: bool) -> Result<f32, LayoutValueError> {
    match number_with(CssGrammar::Percentage, text)? {
        CssValue::Percentage(v) if non_negative && v < 0.0 => {
            Err(LayoutValueError::invalid("음수는 받지 않습니다"))
        }
        CssValue::Percentage(v) => Ok(v + 0.0),
        _ => Err(LayoutValueError::invalid("백분율이 아닙니다")),
    }
}

fn number(text: &str) -> Result<f32, LayoutValueError> {
    match number_with(CssGrammar::Number, text)? {
        CssValue::Number(v) => Ok(v + 0.0),
        _ => Err(LayoutValueError::invalid("수가 아닙니다")),
    }
}

fn length_or_percentage(text: &str, non_negative: bool) -> Result<LayoutValue, LayoutValueError> {
    if text.ends_with('%') {
        percentage(text, non_negative).map(LayoutValue::Percentage)
    } else {
        length(text, non_negative).map(LayoutValue::Length)
    }
}

fn keyword_of(choices: &'static [&'static str], text: &str) -> Option<&'static str> {
    choices.iter().copied().find(|choice| *choice == text)
}

fn breadth(text: &str, allow_fraction: bool) -> Result<TrackBreadth, LayoutValueError> {
    Ok(match text {
        "auto" => TrackBreadth::Auto,
        "min-content" => TrackBreadth::MinContent,
        "max-content" => TrackBreadth::MaxContent,
        _ if text.ends_with("fr") => {
            if !allow_fraction {
                return Err(LayoutValueError::invalid(
                    "minmax() 첫 인자에는 fr을 쓸 수 없습니다",
                ));
            }
            let value = number(&text[..text.len() - 2])?;
            if value < 0.0 {
                return Err(LayoutValueError::invalid("fr은 음수일 수 없습니다"));
            }
            TrackBreadth::Fraction(value)
        }
        _ => match length_or_percentage(text, true)? {
            LayoutValue::Length(v) => TrackBreadth::Length(v),
            LayoutValue::Percentage(v) => TrackBreadth::Percentage(v),
            _ => unreachable!("길이 또는 백분율"),
        },
    })
}

fn function_body<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.strip_prefix(name)?
        .strip_prefix('(')?
        .strip_suffix(')')
        .map(str::trim)
}

fn track(text: &str) -> Result<Track, LayoutValueError> {
    if let Some(body) = function_body(text, "minmax") {
        let (min, max) = body
            .split_once(',')
            .ok_or_else(|| LayoutValueError::invalid("minmax()에는 인자가 두 개 필요합니다"))?;
        return Ok(Track::MinMax(
            breadth(min.trim(), false)?,
            breadth(max.trim(), true)?,
        ));
    }
    if let Some(body) = function_body(text, "fit-content") {
        return match length_or_percentage(body, true)? {
            LayoutValue::Length(v) => Ok(Track::FitContent(TrackBreadth::Length(v))),
            LayoutValue::Percentage(v) => Ok(Track::FitContent(TrackBreadth::Percentage(v))),
            _ => unreachable!("길이 또는 백분율"),
        };
    }
    breadth(text, true).map(Track::Breadth)
}

/// track 목록을 공백으로 나눕니다(함수 괄호 안의 공백은 나누지 않음).
fn split_tracks(text: &str) -> Result<Vec<&str>, LayoutValueError> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = None;
    for (index, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth = depth
                    .checked_sub(1)
                    .ok_or_else(|| LayoutValueError::invalid("괄호가 맞지 않습니다"))?;
            }
            c if c.is_whitespace() && depth == 0 => {
                if let Some(s) = start.take() {
                    parts.push(&text[s..index]);
                }
                continue;
            }
            _ => {}
        }
        if start.is_none() {
            start = Some(index);
        }
    }
    if depth != 0 {
        return Err(LayoutValueError::invalid("괄호가 맞지 않습니다"));
    }
    if let Some(s) = start {
        parts.push(&text[s..]);
    }
    Ok(parts)
}

/// track 목록 상한.
pub const MAX_TRACKS: usize = 256;

impl LayoutLonghand {
    /// CSS 값 텍스트를 정규 값으로 해석합니다. 수 부분은 [`crate::css::value::parse`]를 거치므로 `var()`,
    /// 계산식, 전역 keyword, 지원하지 않는 단위는 같은 code로 거부합니다.
    pub fn parse(self, text: &str) -> Result<LayoutValue, LayoutValueError> {
        if text.len() > value::MAX_INPUT_LEN {
            return Err(LayoutValueError::invalid("값이 너무 깁니다"));
        }
        let lower = text.trim().to_ascii_lowercase();
        // var()·계산식·전역 keyword 거부는 value parser 규칙을 그대로 씁니다.
        if lower.contains("var(")
            || ["calc(", "min(", "max(", "clamp("]
                .iter()
                .any(|f| lower.starts_with(f))
            || ["inherit", "initial", "unset", "revert", "revert-layer"].contains(&lower.as_str())
        {
            return Err(value::parse(CssGrammar::Number, &lower)
                .err()
                .map(LayoutValueError::from)
                .unwrap_or_else(|| LayoutValueError::invalid("받지 않는 값입니다")));
        }
        let text = lower.as_str();
        use LayoutGrammar as G;
        match self.grammar() {
            G::Keyword(choices) => keyword_of(choices, text)
                .map(LayoutValue::Keyword)
                .ok_or_else(|| LayoutValueError {
                    code: "unsupported-value",
                    message: format!("{}: {} 중 하나를 넣으세요", self.name(), choices.join(", ")),
                }),
            G::Inset => match text {
                "auto" => Ok(LayoutValue::Keyword("auto")),
                _ => length_or_percentage(text, false),
            },
            G::Size => {
                match keyword_of(&["auto", "min-content", "max-content", "fit-content"], text) {
                    Some(k) => Ok(LayoutValue::Keyword(k)),
                    None => length_or_percentage(text, true),
                }
            }
            G::MaxSize => {
                match keyword_of(&["none", "min-content", "max-content", "fit-content"], text) {
                    Some(k) => Ok(LayoutValue::Keyword(k)),
                    None => length_or_percentage(text, true),
                }
            }
            G::AspectRatio => {
                if text == "auto" {
                    return Ok(LayoutValue::Keyword("auto"));
                }
                let (w, h) = match text.split_once('/') {
                    Some((w, h)) => (number(w.trim())?, number(h.trim())?),
                    None => (number(text)?, 1.0),
                };
                if w <= 0.0 || h <= 0.0 {
                    return Err(LayoutValueError::invalid(
                        "aspect-ratio 성분은 양수여야 합니다",
                    ));
                }
                Ok(LayoutValue::Ratio(w, h))
            }
            G::NonNegativeNumber => {
                let v = number(text)?;
                if v < 0.0 {
                    return Err(LayoutValueError::invalid("음수는 받지 않습니다"));
                }
                Ok(LayoutValue::Number(v))
            }
            G::FlexBasis => match keyword_of(&["auto", "content"], text) {
                Some(k) => Ok(LayoutValue::Keyword(k)),
                None => length_or_percentage(text, true),
            },
            G::GridLine => {
                if text == "auto" {
                    return Ok(LayoutValue::Keyword("auto"));
                }
                if let Some(rest) = text.strip_prefix("span") {
                    let n: u16 = rest.trim().parse().map_err(|_| {
                        LayoutValueError::invalid("span 뒤에는 1 이상 정수가 옵니다")
                    })?;
                    if n == 0 {
                        return Err(LayoutValueError::invalid("span은 1 이상입니다"));
                    }
                    return Ok(LayoutValue::Span(n));
                }
                let n: i16 = text.parse().map_err(|_| {
                    LayoutValueError::invalid("grid line은 auto, 정수, span <정수>입니다")
                })?;
                if n == 0 {
                    return Err(LayoutValueError::invalid("grid line 0은 없습니다"));
                }
                Ok(LayoutValue::Line(n))
            }
            G::NonNegativeLength => length(text, true).map(LayoutValue::Length),
            G::Gap => match text {
                "normal" => Ok(LayoutValue::Keyword("normal")),
                _ => length(text, true).map(LayoutValue::Length),
            },
            G::TrackList | G::AutoTracks => {
                if text == "none" && self.grammar() == G::TrackList {
                    return Ok(LayoutValue::Keyword("none"));
                }
                let mut tracks = Vec::new();
                for part in split_tracks(text)? {
                    // `repeat(<n>, <track-size>+)`는 펼친 목록이 정규형입니다(정수 반복만 받음).
                    if let Some(body) = function_body(part, "repeat") {
                        let (count, inner) = body.split_once(',').ok_or_else(|| {
                            LayoutValueError::invalid("repeat()에는 반복 수와 track이 필요합니다")
                        })?;
                        let count: usize = count.trim().parse().map_err(|_| LayoutValueError {
                            code: "unsupported-value",
                            message: "repeat()는 1 이상 정수 반복만 받습니다".into(),
                        })?;
                        let inner = split_tracks(inner.trim())?;
                        // The repeat count comes from source or pasted text. Divide, because a product could overflow to 0.
                        if count == 0 || inner.is_empty() || count > MAX_TRACKS / inner.len() {
                            return Err(LayoutValueError::invalid(
                                "repeat() 반복 수가 범위 밖입니다",
                            ));
                        }
                        for _ in 0..count {
                            for item in &inner {
                                tracks.push(track(item)?);
                            }
                        }
                    } else {
                        tracks.push(track(part)?);
                    }
                    if tracks.len() > MAX_TRACKS {
                        return Err(LayoutValueError::invalid("track이 너무 많습니다"));
                    }
                }
                if tracks.is_empty() {
                    return Err(LayoutValueError::invalid("track이 비어 있습니다"));
                }
                // Sources and commands store the canonical text with `repeat()` expanded and read it back under the
                // same input limit. Reject text that cannot be stored, as [`Self::accepts`] does.
                let tracks = LayoutValue::Tracks(tracks);
                if format_value(&tracks).len() > value::MAX_INPUT_LEN {
                    return Err(LayoutValueError::invalid("펼친 track 목록이 너무 깁니다"));
                }
                Ok(tracks)
            }
        }
    }

    /// 정규 값이 이 longhand 문법에 맞는지(binary decode·세트 표 검사).
    pub fn accepts(self, value: &LayoutValue) -> bool {
        self.parse(&format_value(value)).as_ref() == Ok(value)
    }
}

fn format_breadth(breadth: &TrackBreadth) -> String {
    match breadth {
        TrackBreadth::Auto => "auto".into(),
        TrackBreadth::Length(v) => format_length(*v),
        TrackBreadth::Percentage(v) => format_percentage(*v),
        TrackBreadth::MinContent => "min-content".into(),
        TrackBreadth::MaxContent => "max-content".into(),
        TrackBreadth::Fraction(v) => format!("{}fr", format_number(*v)),
    }
}

fn format_track(track: &Track) -> String {
    match track {
        Track::Breadth(b) => format_breadth(b),
        Track::MinMax(min, max) => {
            format!("minmax({}, {})", format_breadth(min), format_breadth(max))
        }
        Track::FitContent(limit) => format!("fit-content({})", format_breadth(limit)),
    }
}

/// 정규 CSS 값 텍스트. 수 표기는 [`crate::css::value`] formatter입니다.
pub fn format_value(value: &LayoutValue) -> String {
    match value {
        LayoutValue::Keyword(k) => (*k).to_string(),
        LayoutValue::Length(v) => format_length(*v),
        LayoutValue::Percentage(v) => format_percentage(*v),
        LayoutValue::Number(v) => format_number(*v),
        LayoutValue::Line(n) => n.to_string(),
        LayoutValue::Span(n) => format!("span {n}"),
        LayoutValue::Ratio(w, h) => format!("{} / {}", format_number(*w), format_number(*h)),
        LayoutValue::Tracks(tracks) => tracks
            .iter()
            .map(format_track)
            .collect::<Vec<_>>()
            .join(" "),
    }
}

impl fmt::Display for LayoutValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&format_value(self))
    }
}

/// layout record 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutRecordError {
    /// binary 형식 위반.
    Malformed {
        /// 원인.
        reason: &'static str,
    },
    /// 모르는 longhand 번호.
    UnknownLonghand {
        /// 번호.
        id: u16,
    },
    /// 값이 longhand 문법에 맞지 않습니다.
    Value {
        /// longhand.
        longhand: LayoutLonghand,
        /// 원인.
        error: LayoutValueError,
    },
}

impl fmt::Display for LayoutRecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LayoutRecordError::Malformed { reason } => {
                write!(f, "layout record 형식 위반: {reason}")
            }
            LayoutRecordError::UnknownLonghand { id } => {
                write!(f, "모르는 layout longhand 번호 {id:#06x}")
            }
            LayoutRecordError::Value { longhand, error } => write!(f, "{longhand}: {error}"),
        }
    }
}

impl std::error::Error for LayoutRecordError {}

/// node 하나의 명시 layout longhand.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutRecord {
    /// 소유 node.
    pub node: StableId,
    values: BTreeMap<LayoutLonghand, LayoutValue>,
}

impl LayoutRecord {
    /// 명시 값이 없는 record.
    pub fn new(node: StableId) -> LayoutRecord {
        LayoutRecord {
            node,
            values: BTreeMap::new(),
        }
    }

    /// 명시 값 하나를 둡니다. 이전 명시 값을 돌려줍니다. 문법에 맞지 않으면 거부합니다.
    pub fn set(
        &mut self,
        longhand: LayoutLonghand,
        value: LayoutValue,
    ) -> Result<Option<LayoutValue>, LayoutRecordError> {
        if !longhand.accepts(&value) {
            return Err(LayoutRecordError::Value {
                longhand,
                error: LayoutValueError::invalid(format!("{value}은 정규 값이 아닙니다")),
            });
        }
        Ok(self.values.insert(longhand, value))
    }

    /// 명시 값을 지웁니다(미설정). 이전 값을 돌려줍니다.
    pub fn unset(&mut self, longhand: LayoutLonghand) -> Option<LayoutValue> {
        self.values.remove(&longhand)
    }

    /// 명시 값.
    pub fn get(&self, longhand: LayoutLonghand) -> Option<&LayoutValue> {
        self.values.get(&longhand)
    }

    /// 명시 값 목록(longhand 번호 순).
    pub fn iter(&self) -> impl Iterator<Item = (LayoutLonghand, &LayoutValue)> {
        self.values.iter().map(|(k, v)| (*k, v))
    }

    /// 명시 값이 없는지.
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// 명시 값 수.
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// canonical bytes.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&self.node.to_bytes());
        out.extend_from_slice(&(self.values.len() as u16).to_le_bytes());
        for (longhand, value) in &self.values {
            out.extend_from_slice(&longhand.id().to_le_bytes());
            encode_value(&mut out, *longhand, value);
        }
        out
    }

    /// [`LayoutRecord::encode`]를 읽습니다. 순서·중복·문법을 검사합니다.
    pub fn decode(bytes: &[u8]) -> Result<LayoutRecord, LayoutRecordError> {
        let mut reader = Reader { bytes, pos: 0 };
        let mut id = [0u8; 16];
        id.copy_from_slice(reader.take(16)?);
        let mut record = LayoutRecord::new(StableId::from_bytes(id));
        let count = reader.u16()?;
        let mut last: Option<u16> = None;
        for _ in 0..count {
            let number = reader.u16()?;
            if last.is_some_and(|l| l >= number) {
                return Err(LayoutRecordError::Malformed {
                    reason: "longhand 번호가 오름차순이 아닙니다",
                });
            }
            last = Some(number);
            let longhand = LayoutLonghand::from_id(number)
                .ok_or(LayoutRecordError::UnknownLonghand { id: number })?;
            let value = decode_value(&mut reader, longhand)?;
            record.set(longhand, value)?;
        }
        if reader.pos != bytes.len() {
            return Err(LayoutRecordError::Malformed {
                reason: "trailing bytes",
            });
        }
        Ok(record)
    }
}

const TAG_KEYWORD: u8 = 0;
const TAG_LENGTH: u8 = 1;
const TAG_PERCENTAGE: u8 = 2;
const TAG_NUMBER: u8 = 3;
const TAG_LINE: u8 = 4;
const TAG_SPAN: u8 = 5;
const TAG_RATIO: u8 = 6;
const TAG_TRACKS: u8 = 7;

fn put_f32(out: &mut Vec<u8>, value: f32) {
    out.extend_from_slice(&(value + 0.0).to_le_bytes());
}

fn keyword_index(longhand: LayoutLonghand, keyword: &str) -> u8 {
    let list: &[&str] = match longhand.grammar() {
        LayoutGrammar::Keyword(choices) => choices,
        _ => GENERAL_KEYWORDS,
    };
    list.iter()
        .position(|k| *k == keyword)
        .unwrap_or(u8::MAX as usize) as u8
}

/// keyword 목록이 따로 없는 문법의 keyword(`auto`, `none`, `normal` …) 저장 번호표.
const GENERAL_KEYWORDS: &[&str] = &[
    "auto",
    "none",
    "normal",
    "content",
    "min-content",
    "max-content",
    "fit-content",
];

fn keyword_at(longhand: LayoutLonghand, index: u8) -> Option<&'static str> {
    let list: &'static [&'static str] = match longhand.grammar() {
        LayoutGrammar::Keyword(choices) => choices,
        _ => GENERAL_KEYWORDS,
    };
    list.get(index as usize).copied()
}

fn encode_breadth(out: &mut Vec<u8>, breadth: &TrackBreadth) {
    match breadth {
        TrackBreadth::Auto => out.push(0),
        TrackBreadth::Length(v) => {
            out.push(1);
            put_f32(out, *v);
        }
        TrackBreadth::Percentage(v) => {
            out.push(2);
            put_f32(out, *v);
        }
        TrackBreadth::MinContent => out.push(3),
        TrackBreadth::MaxContent => out.push(4),
        TrackBreadth::Fraction(v) => {
            out.push(5);
            put_f32(out, *v);
        }
    }
}

fn encode_value(out: &mut Vec<u8>, longhand: LayoutLonghand, value: &LayoutValue) {
    match value {
        LayoutValue::Keyword(k) => {
            out.push(TAG_KEYWORD);
            out.push(keyword_index(longhand, k));
        }
        LayoutValue::Length(v) => {
            out.push(TAG_LENGTH);
            put_f32(out, *v);
        }
        LayoutValue::Percentage(v) => {
            out.push(TAG_PERCENTAGE);
            put_f32(out, *v);
        }
        LayoutValue::Number(v) => {
            out.push(TAG_NUMBER);
            put_f32(out, *v);
        }
        LayoutValue::Line(n) => {
            out.push(TAG_LINE);
            out.extend_from_slice(&n.to_le_bytes());
        }
        LayoutValue::Span(n) => {
            out.push(TAG_SPAN);
            out.extend_from_slice(&n.to_le_bytes());
        }
        LayoutValue::Ratio(w, h) => {
            out.push(TAG_RATIO);
            put_f32(out, *w);
            put_f32(out, *h);
        }
        LayoutValue::Tracks(tracks) => {
            out.push(TAG_TRACKS);
            out.extend_from_slice(&(tracks.len() as u16).to_le_bytes());
            for track in tracks {
                match track {
                    Track::Breadth(b) => {
                        out.push(0);
                        encode_breadth(out, b);
                    }
                    Track::MinMax(min, max) => {
                        out.push(1);
                        encode_breadth(out, min);
                        encode_breadth(out, max);
                    }
                    Track::FitContent(limit) => {
                        out.push(2);
                        encode_breadth(out, limit);
                    }
                }
            }
        }
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], LayoutRecordError> {
        if self.bytes.len() - self.pos < n {
            return Err(LayoutRecordError::Malformed {
                reason: "입력 부족",
            });
        }
        let slice = &self.bytes[self.pos..self.pos + n];
        self.pos += n;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, LayoutRecordError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, LayoutRecordError> {
        Ok(u16::from_le_bytes(
            self.take(2)?.try_into().expect("2바이트"),
        ))
    }

    fn f32(&mut self) -> Result<f32, LayoutRecordError> {
        let value = f32::from_le_bytes(self.take(4)?.try_into().expect("4바이트"));
        if !value.is_finite() {
            return Err(LayoutRecordError::Malformed {
                reason: "유한하지 않은 수",
            });
        }
        if value.to_bits() == (-0.0f32).to_bits() {
            return Err(LayoutRecordError::Malformed {
                reason: "-0은 0으로 씁니다",
            });
        }
        Ok(value)
    }

    fn breadth(&mut self) -> Result<TrackBreadth, LayoutRecordError> {
        Ok(match self.u8()? {
            0 => TrackBreadth::Auto,
            1 => TrackBreadth::Length(self.f32()?),
            2 => TrackBreadth::Percentage(self.f32()?),
            3 => TrackBreadth::MinContent,
            4 => TrackBreadth::MaxContent,
            5 => TrackBreadth::Fraction(self.f32()?),
            _ => {
                return Err(LayoutRecordError::Malformed {
                    reason: "모르는 track breadth tag",
                })
            }
        })
    }
}

fn decode_value(
    reader: &mut Reader<'_>,
    longhand: LayoutLonghand,
) -> Result<LayoutValue, LayoutRecordError> {
    Ok(match reader.u8()? {
        TAG_KEYWORD => {
            let index = reader.u8()?;
            LayoutValue::Keyword(keyword_at(longhand, index).ok_or(
                LayoutRecordError::Malformed {
                    reason: "모르는 keyword 번호",
                },
            )?)
        }
        TAG_LENGTH => LayoutValue::Length(reader.f32()?),
        TAG_PERCENTAGE => LayoutValue::Percentage(reader.f32()?),
        TAG_NUMBER => LayoutValue::Number(reader.f32()?),
        TAG_LINE => LayoutValue::Line(i16::from_le_bytes(
            reader.take(2)?.try_into().expect("2바이트"),
        )),
        TAG_SPAN => LayoutValue::Span(reader.u16()?),
        TAG_RATIO => LayoutValue::Ratio(reader.f32()?, reader.f32()?),
        TAG_TRACKS => {
            let count = reader.u16()? as usize;
            if count == 0 || count > MAX_TRACKS {
                return Err(LayoutRecordError::Malformed {
                    reason: "track 수"
                });
            }
            let mut tracks = Vec::with_capacity(count);
            for _ in 0..count {
                tracks.push(match reader.u8()? {
                    0 => Track::Breadth(reader.breadth()?),
                    1 => Track::MinMax(reader.breadth()?, reader.breadth()?),
                    2 => Track::FitContent(reader.breadth()?),
                    _ => {
                        return Err(LayoutRecordError::Malformed {
                            reason: "모르는 track tag",
                        })
                    }
                });
            }
            LayoutValue::Tracks(tracks)
        }
        _ => {
            return Err(LayoutRecordError::Malformed {
                reason: "모르는 값 tag",
            })
        }
    })
}

/// record 목록 검증 위반.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutRecordViolation {
    /// 소유 node가 문서에 없습니다.
    OwnerMissing {
        /// 소유 node.
        node: StableId,
    },
    /// 같은 node의 record가 두 번 있습니다.
    Duplicate {
        /// 소유 node.
        node: StableId,
    },
    /// 명시 값이 없는 record를 저장했습니다(빈 record는 저장하지 않음).
    Empty {
        /// 소유 node.
        node: StableId,
    },
    /// longhand가 이 node 종류에 붙지 않습니다(Fragment, Frame이 아닌 node의 container longhand).
    NotApplicable {
        /// 소유 node.
        node: StableId,
        /// longhand.
        longhand: LayoutLonghand,
    },
    /// payload 크기가 저장 위치인 종류에 `width`·`height`를 두었습니다.
    SizeInPayload {
        /// 소유 node.
        node: StableId,
        /// longhand.
        longhand: LayoutLonghand,
    },
}

impl fmt::Display for LayoutRecordViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LayoutRecordViolation::OwnerMissing { node } => {
                write!(f, "layout record의 node {node}가 없습니다")
            }
            LayoutRecordViolation::Duplicate { node } => {
                write!(f, "node {node}의 layout record가 두 번 있습니다")
            }
            LayoutRecordViolation::Empty { node } => {
                write!(f, "node {node}의 layout record에 명시 값이 없습니다")
            }
            LayoutRecordViolation::NotApplicable { node, longhand } => {
                write!(f, "node {node}에는 {longhand}를 둘 수 없습니다")
            }
            LayoutRecordViolation::SizeInPayload { node, longhand } => {
                write!(f, "node {node}의 {longhand}는 payload 크기에 저장합니다")
            }
        }
    }
}

/// record 목록을 검사합니다. `payload_of`는 node의 payload를 찾습니다.
pub fn check_records<'a>(
    records: &[LayoutRecord],
    payload_of: impl Fn(StableId) -> Option<&'a NodePayload>,
) -> Vec<LayoutRecordViolation> {
    let mut violations = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for record in records {
        if !seen.insert(record.node) {
            violations.push(LayoutRecordViolation::Duplicate { node: record.node });
            continue;
        }
        if record.is_empty() {
            violations.push(LayoutRecordViolation::Empty { node: record.node });
        }
        let Some(payload) = payload_of(record.node) else {
            violations.push(LayoutRecordViolation::OwnerMissing { node: record.node });
            continue;
        };
        violations.extend(record_violations(record, payload));
    }
    violations
}

/// `payload` node가 `longhand`를 명시 값으로 가질 수 없으면 그 위반을 돌려줍니다.
pub fn longhand_violation(
    node: StableId,
    longhand: LayoutLonghand,
    payload: &NodePayload,
) -> Option<LayoutRecordViolation> {
    if !longhand.applies_to(payload.kind()) {
        Some(LayoutRecordViolation::NotApplicable { node, longhand })
    } else if payload_size_keys(payload).is_some()
        && matches!(longhand, LayoutLonghand::Width | LayoutLonghand::Height)
    {
        Some(LayoutRecordViolation::SizeInPayload { node, longhand })
    } else {
        None
    }
}

/// record 하나를 node payload에 대해 검사합니다.
pub fn record_violations(
    record: &LayoutRecord,
    payload: &NodePayload,
) -> Vec<LayoutRecordViolation> {
    record
        .iter()
        .filter_map(|(longhand, _)| longhand_violation(record.node, longhand, payload))
        .collect()
}
