//! canonical semantic snapshot JSON (테스트 전용, VI.10.4).
//!
//! 문서의 **의미 내용 전체**를 결정론적 JSON으로 펼칩니다. 저장 형식이 아니라 round-trip·
//! reload·플랫폼 간 비교와 사람이 읽는 fixture diff 용도입니다(프로덕션 저장 경로는 chunk
//! model만 사용, VI.10.2).
//!
//! 결정론 규칙:
//!
//! - node·modifier stack은 StableId 순, 페이지·View·자식 command·modifier 항목은 문서 순서.
//! - object key는 사전순, 출력은 ASCII([`json`](super::json) 규칙).
//! - float은 저장값 그대로(평가·clamp 결과가 아님), 최단 왕복 10진 표기.
//! - runtime 핸들·캐시는 포함하지 않습니다(XIV.3.1 semantic snapshot과 같은 원칙).

use stellar_core_types::color::{Color, ColorSpace};
use stellar_core_types::ids::StableId;
use stellar_core_types::reference::NodeRef;
use stellar_core_types::value::{Rect, Size2, Transform2D, Vec2};

use super::json::Json;
use crate::definitions::DocumentDefinition;
use crate::frame::{Clipping, FramePayload};
use crate::image::{FitMode, ImagePayload, SamplingMode};
use crate::model::{DocumentModel, ModelError};
use crate::modifier::{BlendMode, BooleanOp, ModifierPayload, ModifierStack};
use crate::path::{IdentifiedPath, PathCommand, WindingRule};
use crate::records::{DocumentRecords, NodePayload, NodeRecord};
use crate::shape::{LineCap, ShapeGeometry};
use crate::text::TextPayload;

/// snapshot 형식 이름.
pub const SNAPSHOT_FORMAT: &str = "stellar-semantic-snapshot";

/// snapshot 형식 version.
pub const SNAPSHOT_VERSION: u64 = 1;

fn id(value: StableId) -> Json {
    Json::String(value.to_string())
}

fn node_ref(value: NodeRef) -> Json {
    id(value.id())
}

fn hex(bytes: &[u8]) -> Json {
    Json::String(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn vec2(value: Vec2) -> Json {
    Json::floats(&[value.x(), value.y()])
}

fn size2(value: Size2) -> Json {
    Json::floats(&[value.width(), value.height()])
}

fn rect(value: Rect) -> Json {
    Json::floats(&[
        value.origin().x(),
        value.origin().y(),
        value.size().width(),
        value.size().height(),
    ])
}

fn transform(value: Transform2D) -> Json {
    let (a, b, c, d, tx, ty) = value.components();
    Json::floats(&[a, b, c, d, tx, ty])
}

fn color_space(value: ColorSpace) -> Json {
    Json::str(match value {
        ColorSpace::Srgb => "srgb",
        ColorSpace::DisplayP3 => "display-p3",
    })
}

fn color(value: Color) -> Json {
    Json::object([
        ("space", color_space(value.space())),
        (
            "rgba",
            Json::floats(&[value.r(), value.g(), value.b(), value.alpha()]),
        ),
    ])
}

fn optional<T>(value: Option<T>, f: impl FnOnce(T) -> Json) -> Json {
    value.map_or(Json::Null, f)
}

fn frame(payload: &FramePayload) -> Json {
    let FramePayload {
        size,
        transform: matrix,
        clipping,
        background,
        border,
        corner_radius,
        layout_mode,
    } = payload;
    let clipping = match clipping {
        Clipping::Disabled => Json::object([("kind", Json::str("disabled"))]),
        Clipping::FrameBounds => Json::object([("kind", Json::str("frame-bounds"))]),
        Clipping::Path(target) => {
            Json::object([("kind", Json::str("path")), ("target", node_ref(*target))])
        }
    };
    let (tl, tr, br, bl) = corner_radius.components();
    Json::object([
        ("size", size2(*size)),
        ("transform", transform(*matrix)),
        ("clipping", clipping),
        ("background", optional(*background, color)),
        (
            "border",
            optional(*border, |b| {
                Json::object([
                    ("color", color(b.color)),
                    ("thickness", Json::float(b.thickness())),
                ])
            }),
        ),
        ("corner_radius", Json::floats(&[tl, tr, br, bl])),
        ("layout_mode", optional(*layout_mode, id)),
    ])
}

fn line_cap(value: LineCap) -> Json {
    Json::str(match value {
        LineCap::Butt => "butt",
        LineCap::Round => "round",
        LineCap::Square => "square",
    })
}

fn shape(geometry: &ShapeGeometry) -> Json {
    let kind = ("shape", Json::str(geometry.kind().name()));
    match geometry {
        ShapeGeometry::Rectangle(p) => {
            let (tl, tr, br, bl) = p.corner_radius.components();
            Json::object([
                kind,
                ("size", size2(p.size)),
                ("corner_radius", Json::floats(&[tl, tr, br, bl])),
            ])
        }
        ShapeGeometry::Ellipse(p) => Json::object([kind, ("bounds", rect(p.bounds))]),
        ShapeGeometry::Line(p) => Json::object([
            kind,
            ("start", vec2(p.start)),
            ("end", vec2(p.end)),
            ("cap", line_cap(p.cap)),
        ]),
        ShapeGeometry::Polygon(p) => Json::object([
            kind,
            ("bounds", rect(p.bounds())),
            ("sides", Json::uint(u64::from(p.sides()))),
            ("rotation_degrees", Json::float(p.rotation_degrees())),
            ("corner_radius", Json::float(p.corner_radius())),
        ]),
    }
}

fn path(value: &IdentifiedPath) -> Json {
    let winding = match value.data().winding() {
        WindingRule::NonZero => "non-zero",
        WindingRule::EvenOdd => "even-odd",
    };
    let commands = value
        .data()
        .commands()
        .iter()
        .zip(value.ids())
        .map(|(command, ids)| {
            let point = optional(ids.point, |p| id(p.0));
            let handles = optional(ids.handles, |(h1, h2)| {
                Json::Array(vec![id(h1.0), id(h2.0)])
            });
            match command {
                PathCommand::MoveTo(to) => Json::object([
                    ("op", Json::str("move")),
                    ("to", vec2(*to)),
                    ("point", point),
                ]),
                PathCommand::LineTo(to) => Json::object([
                    ("op", Json::str("line")),
                    ("to", vec2(*to)),
                    ("point", point),
                ]),
                PathCommand::CubicTo { c1, c2, to } => Json::object([
                    ("op", Json::str("cubic")),
                    ("c1", vec2(*c1)),
                    ("c2", vec2(*c2)),
                    ("to", vec2(*to)),
                    ("point", point),
                    ("handles", handles),
                ]),
                PathCommand::Close => Json::object([("op", Json::str("close"))]),
            }
        })
        .collect();
    Json::object([
        ("winding", Json::str(winding)),
        ("commands", Json::Array(commands)),
    ])
}

fn text(value: &TextPayload) -> Json {
    Json::object([
        ("content", Json::str(value.content())),
        (
            "paragraph_styles",
            Json::Array(
                value
                    .paragraphs()
                    .iter()
                    .map(|p| Json::uint(u64::from(p.style)))
                    .collect(),
            ),
        ),
        (
            "style_runs",
            Json::Array(
                value
                    .style_runs()
                    .iter()
                    .map(|run| {
                        Json::object([
                            ("start", Json::uint(u64::from(run.range.start.0))),
                            ("end", Json::uint(u64::from(run.range.end.0))),
                            ("style", Json::uint(u64::from(run.style))),
                        ])
                    })
                    .collect(),
            ),
        ),
    ])
}

fn image(value: &ImagePayload) -> Json {
    let fit = match value.fit {
        FitMode::Fill => "fill",
        FitMode::Contain => "contain",
        FitMode::Cover => "cover",
        FitMode::None => "none",
    };
    let sampling = match value.sampling {
        SamplingMode::Linear => "linear",
        SamplingMode::Nearest => "nearest",
    };
    let (x, y, w, h) = value.crop.components();
    Json::object([
        ("asset", id(value.asset.id())),
        ("size", size2(value.size)),
        ("fit", Json::str(fit)),
        ("crop", Json::floats(&[x, y, w, h])),
        ("sampling", Json::str(sampling)),
        (
            "color_space_override",
            optional(value.color_space_override, color_space),
        ),
    ])
}

fn payload(value: &NodePayload) -> Json {
    match value {
        NodePayload::Frame(p) => frame(p),
        NodePayload::Fragment(_) => Json::object([]),
        NodePayload::Shape(p) => shape(p),
        NodePayload::Path(p) => path(p),
        NodePayload::Text(p) => text(p),
        NodePayload::Image(p) => image(p),
        NodePayload::ComponentInstance(p) => Json::object([
            ("component", id(p.component().id())),
            (
                "property_overrides",
                Json::Array(
                    p.property_overrides()
                        .map(|(key, value)| {
                            Json::object([
                                (
                                    "path",
                                    Json::Array(key.path().iter().copied().map(id).collect()),
                                ),
                                ("property", id(key.property().stable_id())),
                                ("typed_value", hex(&value.to_bytes())),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "slot_overrides",
                Json::Array(
                    p.slot_overrides()
                        .map(|(slot, content)| {
                            Json::object([
                                ("slot", id(slot.stable_id())),
                                (
                                    "content",
                                    Json::Array(
                                        content.content().iter().copied().map(id).collect(),
                                    ),
                                ),
                            ])
                        })
                        .collect(),
                ),
            ),
        ]),
    }
}

fn node(record: &NodeRecord) -> Json {
    Json::object([
        ("id", id(record.id)),
        ("kind", Json::str(record.kind().name())),
        ("parent", optional(record.parent, id)),
        ("order_key", hex(record.order_key.as_bytes())),
        ("visible", Json::Bool(record.visible)),
        ("locked", Json::Bool(record.locked)),
        ("name", Json::str(&record.display_name)),
        ("payload", payload(&record.payload)),
    ])
}

fn modifier_payload(value: &ModifierPayload) -> Json {
    let finite = |v: stellar_core_types::value::FiniteF32| Json::float(v.get());
    match value {
        ModifierPayload::Transform(m) => Json::object([("matrix", transform(*m))]),
        ModifierPayload::Boolean { op, operands } => Json::object([
            (
                "op",
                Json::str(match op {
                    BooleanOp::Union => "union",
                    BooleanOp::Subtract => "subtract",
                    BooleanOp::Intersect => "intersect",
                    BooleanOp::Exclude => "exclude",
                }),
            ),
            (
                "operands",
                Json::Array(operands.iter().map(|r| node_ref(*r)).collect()),
            ),
        ]),
        ModifierPayload::StrokeExpand { width } => Json::object([("width", finite(*width))]),
        ModifierPayload::Corner { radius } => Json::object([("radius", finite(*radius))]),
        ModifierPayload::Mask { source } | ModifierPayload::Clip { source } => {
            Json::object([("source", node_ref(*source))])
        }
        ModifierPayload::Fill { color: c } => Json::object([("color", color(*c))]),
        ModifierPayload::Stroke { color: c, width } => {
            Json::object([("color", color(*c)), ("width", finite(*width))])
        }
        ModifierPayload::Shadow {
            color: c,
            offset,
            blur,
        } => Json::object([
            ("color", color(*c)),
            ("offset", vec2(*offset)),
            ("blur", finite(*blur)),
        ]),
        ModifierPayload::Blur { radius } => Json::object([("radius", finite(*radius))]),
        ModifierPayload::Blend { mode } => Json::object([(
            "mode",
            Json::str(match mode {
                BlendMode::Normal => "normal",
                BlendMode::Multiply => "multiply",
                BlendMode::Screen => "screen",
                BlendMode::Overlay => "overlay",
                BlendMode::Darken => "darken",
                BlendMode::Lighten => "lighten",
            }),
        )]),
        ModifierPayload::Opacity { value } => Json::object([("value", finite(*value))]),
    }
}

fn modifier_stack(stack: &ModifierStack) -> Json {
    Json::object([
        ("owner", id(stack.node)),
        (
            "entries",
            Json::Array(
                stack
                    .entries()
                    .iter()
                    .map(|entry| {
                        Json::object([
                            ("id", id(entry.id.stable_id())),
                            ("order_key", hex(entry.order.as_bytes())),
                            ("kind", Json::str(entry.kind.name())),
                            ("enabled", Json::Bool(entry.enabled)),
                            ("payload", modifier_payload(&entry.payload)),
                        ])
                    })
                    .collect(),
            ),
        ),
    ])
}

fn definition(value: &DocumentDefinition) -> Json {
    let pages = value
        .pages
        .iter()
        .map(|page| {
            let views = page
                .views
                .iter()
                .map(|view| {
                    Json::object([
                        ("id", id(view.id)),
                        ("name", Json::str(view.display_name())),
                        ("root_frame", id(view.root_frame)),
                    ])
                })
                .collect();
            Json::object([
                ("id", id(page.id)),
                ("name", Json::str(page.display_name())),
                ("views", Json::Array(views)),
            ])
        })
        .collect();
    let mut object = Json::object([
        ("id", id(value.id)),
        ("name", Json::str(value.display_name())),
        ("pages", Json::Array(pages)),
    ]);
    if !value.text_styles.is_empty() {
        if let Json::Object(fields) = &mut object {
            fields.insert("text_styles".to_string(), hex(&value.text_styles.encode()));
        }
    }
    object
}

/// 레코드의 semantic snapshot JSON 값. 입력 레코드 순서와 무관합니다.
pub fn semantic_snapshot(records: &DocumentRecords) -> Json {
    let mut sorted = records.clone();
    sorted.sort_canonical();
    Json::object([
        ("format", Json::str(SNAPSHOT_FORMAT)),
        ("version", Json::uint(SNAPSHOT_VERSION)),
        ("document", definition(&sorted.definition)),
        (
            "nodes",
            Json::Array(sorted.nodes.iter().map(node).collect()),
        ),
        (
            "modifier_stacks",
            Json::Array(sorted.modifier_stacks.iter().map(modifier_stack).collect()),
        ),
    ])
}

/// 레코드의 semantic snapshot JSON 문자열(ASCII, 마지막 줄바꿈 포함).
pub fn semantic_snapshot_json(records: &DocumentRecords) -> String {
    semantic_snapshot(records).to_pretty_string()
}

/// 런타임 모델의 semantic snapshot JSON 문자열.
pub fn model_snapshot_json(model: &DocumentModel) -> Result<String, ModelError> {
    Ok(semantic_snapshot_json(&model.to_records()?))
}
