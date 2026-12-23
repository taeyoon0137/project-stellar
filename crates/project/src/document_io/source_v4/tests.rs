//! 쓰기 v4 golden bytes와 거부 규칙.
//!
//! golden 텍스트의 registry 의존 키(`{frame:0x0104}` 등)는 registry 조회로 채웁니다. registry가 이름을 바꾸면
//! (IX.11.2) 이 golden은 그 이름을 따라가고 나머지 bytes(값 문법·줄 순서·인용)는 고정입니다.

use stellar_core_types::color::{Color, ColorSpace};
use stellar_core_types::ids::StableId;
use stellar_core_types::order_key::OrderKey;
use stellar_core_types::property::PropertyKey;
use stellar_core_types::reference::{AssetRef, ComponentRef, NodeRef};
use stellar_core_types::text::UserText;
use stellar_core_types::typed_value::TypedValue;
use stellar_core_types::value::{FiniteF32, Size2, Transform2D, Vec2};
use stellar_document::component::definition::{ComponentPropertyId, ComponentSlotId};
use stellar_document::component::instance::{ComponentInstancePayload, OverrideKey, SlotOverride};
use stellar_document::definitions::{DocumentDefinition, PageDefinition, ViewDefinition};
use stellar_document::frame::{Border, Clipping, CornerRadius, FramePayload};
use stellar_document::frame_metadata::frame_property;
use stellar_document::image::ImagePayload;
use stellar_document::model::DocumentModel;
use stellar_document::modifier::{ModifierEntry, ModifierId, ModifierPayload, ModifierStack};
use stellar_document::modifier_metadata::modifier_property;
use stellar_document::path::{
    CommandIds, IdentifiedPath, PathCommand, PathData, PathHandleId, PathPointId, WindingRule,
};
use stellar_document::payload_metadata::{image_property, shape_property};
use stellar_document::records::{DocumentRecords, NodePayload, NodeRecord};
use stellar_document::shape::{RectangleParams, ShapeGeometry, ShapeKind};
use stellar_document::text::{Paragraph, StyleRun, TextPayload, TextRange};

use super::super::text_codec::{decode, encode};

pub(crate) fn sid(n: u64) -> StableId {
    StableId::new_v7(n, 0, n)
}

fn record(id: u64, parent: Option<u64>, key: u8, payload: NodePayload) -> NodeRecord {
    NodeRecord {
        id: sid(id),
        parent: parent.map(sid),
        order_key: OrderKey::from_bytes(vec![key]).unwrap(),
        visible: true,
        locked: false,
        display_name: format!("n{id}"),
        payload,
    }
}

/// 모든 node 종류와 여러 modifier를 담은 문서.
pub(crate) fn golden_model() -> DocumentModel {
    let mut definition = DocumentDefinition::new(sid(1), "Doc".into());
    let mut page = PageDefinition::new(sid(2), "Page".into());
    page.add_view(ViewDefinition::new(sid(3), "View".into(), sid(10)))
        .unwrap();
    definition.add_page(page).unwrap();
    let red = Color::new(ColorSpace::Srgb, 1.0, 0.0, 0.0, 1.0).unwrap();
    let p3 = Color::new(ColorSpace::DisplayP3, 0.25, 0.5, 1.0, 0.75).unwrap();
    let frame = FramePayload {
        size: Size2::new(1440.0, 900.5).unwrap(),
        transform: Transform2D::new(1.0, 0.0, 0.0, 1.0, 12.5, -4.0).unwrap(),
        clipping: Clipping::FrameBounds,
        background: Some(p3),
        border: Some(Border::new(red, 1.5).unwrap()),
        corner_radius: CornerRadius::new(1.0, 2.0, 3.0, 4.0).unwrap(),
        layout_mode: None,
    };
    let mut instance = ComponentInstancePayload::new(ComponentRef::new(sid(90)));
    instance.set_property_override(
        OverrideKey::direct(ComponentPropertyId::new(sid(91))),
        TypedValue::Boolean(true),
    );
    instance.set_slot_override(
        ComponentSlotId::new(sid(92)),
        SlotOverride::new(vec![sid(93)]).unwrap(),
    );
    let path = IdentifiedPath::new(
        PathData::new(
            WindingRule::EvenOdd,
            vec![
                PathCommand::MoveTo(Vec2::new(0.0, 0.0).unwrap()),
                PathCommand::CubicTo {
                    c1: Vec2::new(1.0, 2.0).unwrap(),
                    c2: Vec2::new(3.0, 4.0).unwrap(),
                    to: Vec2::new(5.0, 6.0).unwrap(),
                },
                PathCommand::Close,
            ],
        )
        .unwrap(),
        vec![
            CommandIds {
                point: Some(PathPointId(sid(60))),
                handles: None,
            },
            CommandIds {
                point: Some(PathPointId(sid(61))),
                handles: Some((PathHandleId(sid(62)), PathHandleId(sid(63)))),
            },
            CommandIds {
                point: None,
                handles: None,
            },
        ],
    )
    .unwrap();
    let mut records = DocumentRecords::new(definition);
    records.nodes = vec![
        record(10, None, 0x80, NodePayload::Frame(frame)),
        record(
            11,
            Some(10),
            0x40,
            NodePayload::Shape(ShapeGeometry::Rectangle(RectangleParams {
                size: Size2::new(10.0, 20.0).unwrap(),
                corner_radius: CornerRadius::ZERO,
            })),
        ),
        record(
            12,
            Some(10),
            0x50,
            NodePayload::Text(
                TextPayload::new(
                    UserText::new("Hi\n둘"),
                    vec![Paragraph { style: 0 }, Paragraph { style: 1 }],
                    vec![StyleRun {
                        range: TextRange::new(0, 2).unwrap(),
                        style: 0,
                    }],
                )
                .unwrap(),
            ),
        ),
        record(13, Some(10), 0x60, NodePayload::Path(path)),
        record(
            14,
            Some(10),
            0x70,
            NodePayload::Image(ImagePayload::new(
                AssetRef::new(sid(80)),
                Size2::new(64.0, 48.0).unwrap(),
            )),
        ),
        record(15, Some(10), 0x78, NodePayload::ComponentInstance(instance)),
    ];
    let mut stack = ModifierStack::new(sid(11));
    for (n, key, payload) in [
        (20, 0x40, ModifierPayload::Fill { color: red }),
        (
            21,
            0x80,
            ModifierPayload::Shadow {
                color: p3,
                offset: Vec2::new(2.0, -3.0).unwrap(),
                blur: FiniteF32::new(4.5).unwrap(),
            },
        ),
        (
            22,
            0xc0,
            ModifierPayload::Clip {
                source: NodeRef::new(sid(13)),
            },
        ),
    ] {
        stack
            .insert(ModifierEntry {
                id: ModifierId::new(sid(n)),
                order: OrderKey::from_bytes(vec![key]).unwrap(),
                kind: payload.kind(),
                enabled: n != 21,
                payload,
            })
            .unwrap();
    }
    records.modifier_stacks.push(stack);
    DocumentModel::from_records(records).unwrap().0
}

/// canonical writer가 키를 인용하지 않는 안전한 plain 식별자인지(writer의 인용 정책과 같음).
fn yaml_key(name: &str) -> String {
    let plain = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        && !matches!(
            name.to_ascii_lowercase().as_str(),
            "true" | "false" | "yes" | "no" | "on" | "off" | "null" | "y" | "n"
        );
    if plain {
        name.to_owned()
    } else {
        format!("\"{name}\"")
    }
}

/// `{frame:0x0104}` 같은 자리를 registry 이름으로 채웁니다.
pub(crate) fn fill_registry_names(template: &str) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let end = start + rest[start..].find('}').unwrap();
        let (family, key) = rest[start + 1..end].split_once(':').unwrap();
        let key = PropertyKey(u32::from_str_radix(key.trim_start_matches("0x"), 16).unwrap());
        let name = match family {
            "frame" => frame_property(key).unwrap().name,
            "rectangle" => shape_property(ShapeKind::Rectangle, key).unwrap().name,
            "image" => image_property(key).unwrap().name,
            "modifier" => modifier_property(key).unwrap().name,
            other => panic!("{other}"),
        };
        out.push_str(&rest[..start]);
        out.push_str(&yaml_key(name));
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

#[test]
fn view_v4_golden_bytes_use_registry_names_and_round_trip() {
    let expected = fill_registry_names(include_str!("golden/view-v4.stellar.yaml.in"));
    let model = golden_model();
    let text = encode(&model).unwrap();
    assert_eq!(text, expected);
    let decoded = decode(&text).unwrap();
    assert_eq!(decoded.to_records().unwrap(), model.to_records().unwrap());
    assert_eq!(encode(&decoded).unwrap(), text);
}

/// 인스턴스 property override의 enum·그라디언트·그림자·typography·resource 참조 값도 원본에 쓰고 같은 값으로 다시
/// 읽습니다(ADR-0165 결정 3). 그런 값은 식 문장 값 리터럴 한 줄(`literal`)이고, `type`·`value`로 쓸 수 있는 값은 그
/// 형식 그대로입니다(이전 bytes). 같은 값을 다른 형식으로 쓴 항목은 정규형이 아니라 거부합니다.
#[test]
fn every_override_value_type_round_trips_through_the_source() {
    use stellar_core_types::gradient::{Gradient, GradientStop};
    use stellar_core_types::shadow::{BlurRadius, Shadow};
    use stellar_core_types::typed_value::{EnumValue, ResourceRef, TypographyValue};
    let plain = encode(&golden_model()).unwrap();
    let mut records = golden_model().to_records().unwrap();
    let node = records
        .nodes
        .iter_mut()
        .find(|n| matches!(n.payload, NodePayload::ComponentInstance(_)))
        .unwrap();
    let NodePayload::ComponentInstance(instance) = &mut node.payload else {
        unreachable!()
    };
    let red = Color::new(ColorSpace::Srgb, 1.0, 0.0, 0.0, 1.0).unwrap();
    let p3 = Color::new(ColorSpace::DisplayP3, 0.25, 0.5, 1.0, 0.75).unwrap();
    let values = [
        TypedValue::Enum(EnumValue::new(0x0d01, 2)),
        TypedValue::Gradient(Gradient::new(vec![
            GradientStop::new(sid(110), 0.0, red).unwrap(),
            GradientStop::new(sid(111), 1.0, p3).unwrap(),
        ])),
        TypedValue::Shadow(Shadow::new(
            Vec2::new(0.0, 2.0).unwrap(),
            BlurRadius::new(4.0).unwrap(),
            red,
        )),
        TypedValue::Typography(
            TypographyValue::from_record(&stellar_core_types::typography::Typography::default())
                .unwrap(),
        ),
        TypedValue::ResourceRef(ResourceRef::new(sid(112))),
    ];
    for (n, value) in values.iter().enumerate() {
        instance.set_property_override(
            OverrideKey::nested(
                vec![sid(120 + n as u64)],
                ComponentPropertyId::new(sid(100 + n as u64)),
            ),
            value.clone(),
        );
    }
    let model = DocumentModel::from_records(records).unwrap().0;
    let text = encode(&model).unwrap();
    let literals: Vec<&str> = text
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("literal: "))
        .collect();
    assert_eq!(literals.len(), values.len(), "{text}");
    for name in ["enum(", "gradient(", "shadow(", "typography(", "resource("] {
        assert!(
            literals.iter().any(|literal| literal.contains(name)),
            "{name}: {text}"
        );
    }
    let decoded = decode(&text).unwrap();
    assert_eq!(decoded.to_records().unwrap(), model.to_records().unwrap());
    assert_eq!(encode(&decoded).unwrap(), text, "같은 모델 → 같은 bytes");
    // 이전 형식으로 쓸 수 있는 override(불리언)는 그대로입니다.
    assert!(plain.contains("type: boolean"), "{plain}");
    assert!(text.contains("type: boolean"), "{text}");
    // `type`·`value`로 쓸 수 있는 값을 `literal`로 쓰면 거부합니다.
    let boolean = text.replacen(
        "type: boolean\n          value: \"true\"",
        "literal: \"true\"",
        1,
    );
    assert_ne!(boolean, text);
    assert!(decode(&boolean).is_err(), "{boolean}");
}
