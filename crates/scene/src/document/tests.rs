//! 문서 → scene source 변환 테스트 (XI.2.1, XI.2.4, XI.2.5, XII.10.30).
#![cfg(test)]

use super::*;
use crate::boolean::signed_area;
use crate::dirty::{SceneDirtyKind, SceneDirtySet};
use crate::incremental::IncrementalScene;
use crate::node::SceneContent;
use stellar_commands::command::Command;
use stellar_commands::id::{CommandId, CommandOrigin};
use stellar_commands::property::{PropertyValue, SetProperty};
use stellar_commands::request::CommandRequest;
use stellar_commands::state::DocumentState;
use stellar_commands::transaction::CommandTransaction;
use stellar_core_types::clock::ManualClock;
use stellar_core_types::color::{Color, ColorSpace};
use stellar_core_types::order_key::OrderKey;
use stellar_core_types::reference::{ComponentRef, NodeRef};
use stellar_core_types::revision::DocumentRevision;
use stellar_core_types::value::{Size2, Transform2D, Vec2};
use stellar_document::component::definition::{
    ComponentDefinition, ComponentLibrary, DefinitionNode, DefinitionTree,
};
use stellar_document::component::instance::ComponentInstancePayload;
use stellar_document::frame::FramePayload;
use stellar_document::modifier::{ModifierEntry, ModifierId, ModifierStack};
use stellar_document::node_kind::NodeKind;
use stellar_document::record_codec::encode_payload;
use stellar_document::records::NodeRecord;
use stellar_document::shape::{RectangleParams, ShapeGeometry};

/// 결정론적 id.
fn sid(n: u64) -> StableId {
    StableId::new_v7(n, 0, n)
}

fn plain_frame(id: u64, parent: Option<u64>, key: u8) -> NodeRecord {
    NodeRecord {
        id: sid(id),
        parent: parent.map(sid),
        order_key: OrderKey::from_bytes(vec![key]).expect("key"),
        visible: true,
        locked: false,
        display_name: format!("n{id}"),
        payload: NodePayload::Frame(FramePayload::default()),
    }
}

/// 문서(1): 페이지(2) 아래 View 3(root 10)·View 4(root 20). 10 아래 11·12.
fn sample_document() -> DocumentModel {
    use stellar_document::definitions::{DocumentDefinition, PageDefinition, ViewDefinition};
    let mut definition = DocumentDefinition::new(sid(1), "문서".to_string());
    let mut page = PageDefinition::new(sid(2), "페이지".to_string());
    page.add_view(ViewDefinition::new(sid(3), "첫 화면".to_string(), sid(10)))
        .unwrap();
    page.add_view(ViewDefinition::new(
        sid(4),
        "둘째 화면".to_string(),
        sid(20),
    ))
    .unwrap();
    definition.add_page(page).unwrap();
    let mut model = DocumentModel::new(definition);
    model.insert_node(plain_frame(10, None, 0x10)).unwrap();
    model.insert_node(plain_frame(11, Some(10), 0x10)).unwrap();
    model.insert_node(plain_frame(12, Some(10), 0x20)).unwrap();
    model.insert_node(plain_frame(20, None, 0x20)).unwrap();
    model
}

fn color(r: f32, g: f32, b: f32) -> Color {
    Color::new(ColorSpace::Srgb, r, g, b, 1.0).unwrap()
}

fn frame(w: f32, h: f32, x: f32, y: f32) -> FramePayload {
    FramePayload {
        size: Size2::new(w, h).unwrap(),
        transform: Transform2D::new(1., 0., 0., 1., x, y).unwrap(),
        background: Some(color(1.0, 1.0, 1.0)),
        ..FramePayload::default()
    }
}

fn rectangle(w: f32, h: f32) -> NodePayload {
    NodePayload::Shape(ShapeGeometry::Rectangle(RectangleParams {
        size: Size2::new(w, h).unwrap(),
        corner_radius: Default::default(),
    }))
}

fn record(n: u64, parent: u64, key: u8, visible: bool, payload: NodePayload) -> NodeRecord {
    NodeRecord {
        id: sid(n),
        parent: Some(sid(parent)),
        order_key: OrderKey::from_bytes(vec![key]).unwrap(),
        visible,
        locked: false,
        display_name: format!("n{n}"),
        payload,
    }
}

/// root 10 아래 Frame 11(Shape 21·22), 숨김 Frame 12(Shape 23), Frame 13.
fn document() -> DocumentModel {
    let mut model = sample_document();
    model
        .set_payload(sid(10), NodePayload::Frame(frame(800., 600., 0., 0.)))
        .unwrap();
    model
        .set_payload(sid(11), NodePayload::Frame(frame(100., 100., 10., 10.)))
        .unwrap();
    model
        .set_payload(sid(12), NodePayload::Frame(frame(100., 100., 200., 10.)))
        .unwrap();
    for record in [
        record(
            13,
            10,
            0x30,
            true,
            NodePayload::Frame(frame(50., 50., 400., 10.)),
        ),
        record(21, 11, 0x10, true, rectangle(10., 10.)),
        record(22, 11, 0x20, true, rectangle(20., 20.)),
        record(23, 12, 0x10, true, rectangle(30., 30.)),
    ] {
        model.insert_node(record).unwrap();
    }
    model.replace_flags(sid(12), false, false).unwrap();
    model
}

fn options<'a>() -> SceneSourceOptions<'a> {
    SceneSourceOptions::default()
}

fn clock() -> ManualClock {
    ManualClock::new(0)
}

fn execute(state: &mut DocumentState, command: Command) -> stellar_commands::change::ChangeSet {
    let tx = CommandTransaction::new(CommandId::from_stable_id(sid(9_000)), CommandOrigin::User)
        .with_request(CommandRequest::new(state.revision(), command));
    state.execute_transaction(&tx).unwrap().changes
}

fn boolean_document() -> DocumentModel {
    let mut model = sample_document();
    model.remove_leaf(sid(11)).unwrap();
    model.remove_leaf(sid(12)).unwrap();
    model
        .set_payload(sid(10), NodePayload::Frame(frame(800., 600., 0., 0.)))
        .unwrap();
    for record in [
        record(30, 10, 0x10, true, rectangle(10., 10.)),
        record(31, 10, 0x20, true, rectangle(10., 10.)),
    ] {
        model.insert_node(record).unwrap();
    }
    // operand 31은 (5, 5)로 옮긴 사각형입니다.
    let mut operand = ModifierStack::new(sid(31));
    operand
        .insert(ModifierEntry {
            id: ModifierId::new(sid(41)),
            order: OrderKey::from_bytes(vec![0x40]).unwrap(),
            kind: ModifierKind::Transform,
            enabled: true,
            payload: ModifierPayload::Transform(Transform2D::new(1., 0., 0., 1., 5., 5.).unwrap()),
        })
        .unwrap();
    model.set_modifier_stack(operand).unwrap();
    let mut host = ModifierStack::new(sid(30));
    host.insert(ModifierEntry {
        id: ModifierId::new(sid(40)),
        order: OrderKey::from_bytes(vec![0x40]).unwrap(),
        kind: ModifierKind::Boolean,
        enabled: true,
        payload: ModifierPayload::Boolean {
            op: BooleanOp::Subtract,
            operands: vec![NodeRef::new(sid(31))],
        },
    })
    .unwrap();
    model.set_modifier_stack(host).unwrap();
    model
}

#[test]
fn boolean_operands_are_absorbed_into_the_host_result() {
    // 검증 기준(XII.10.30): operand 단독 표시 없음, host 결과 path.
    let mut state = DocumentState::new(boolean_document());
    let mut built = document_scene_source(state.model(), sid(10), options()).unwrap();
    assert!(built.source.get(SceneKey::node(sid(31))).is_none());
    assert_eq!(built.operand_hosts[&sid(31)], vec![sid(30)]);
    let (mut scene, trace) =
        IncrementalScene::build(built.source.clone(), state.revision(), &clock()).unwrap();
    assert_eq!(trace.stats.boolean_failures, 0);
    assert_eq!(scene.snapshot().node_count(), 2);
    let area = |scene: &IncrementalScene| {
        let root = scene.snapshot().root(0).unwrap();
        let host = root.child(0).unwrap();
        let SceneContent::Path(path) = host.content() else {
            panic!("path");
        };
        signed_area(&path.geometry).abs()
    };
    assert_eq!(area(&scene), 75.0);
    // operand 크기 변경은 host geometry dirty이고 결과가 다시 계산됩니다.
    let changes = execute(
        &mut state,
        Command::SetProperty(SetProperty {
            node: sid(31),
            key: stellar_document::payload_metadata::shape_keys::WIDTH,
            value: PropertyValue::NonNegative(
                stellar_core_types::value::FiniteF32::new(2.).unwrap(),
            ),
        }),
    );
    let dirty =
        SceneDirtySet::from_invalidations(&scene_invalidations(state.model(), &changes), &built);
    assert_eq!(dirty.get(sid(30)), Some(SceneDirtyKind::Geometry));
    let edits = scene_edits(state.model(), &mut built, &changes, options()).unwrap();
    scene
        .update(state.revision(), &edits, &dirty, &clock())
        .unwrap();
    // A − B: B가 (5, 5)에서 폭 2가 되면 겹침은 2 × 5 = 10이므로 100 − 10 = 90입니다.
    assert_eq!(area(&scene), 90.0);
}

fn component_library() -> (ComponentLibrary, ComponentRef) {
    component_library_with(Vec::new())
}

/// 정의 root 501 아래 Shape 502·Frame 503(과 `extra`)을 둔 컴포넌트.
fn component_library_with(extra: Vec<DefinitionNode>) -> (ComponentLibrary, ComponentRef) {
    let component = ComponentRef::new(sid(500));
    let mut tree = DefinitionTree::new(component);
    let node = |id: u64, kind, parent: Option<u64>, key: u8, payload: NodePayload| DefinitionNode {
        id: sid(id),
        kind,
        parent: parent.map(sid),
        order_key: OrderKey::from_bytes(vec![key]).unwrap(),
        visible: true,
        locked: false,
        display_name: format!("d{id}"),
        payload: encode_payload(&payload),
    };
    tree.insert(node(
        501,
        NodeKind::Frame,
        None,
        0x40,
        NodePayload::Frame(frame(60., 30., 999., 999.)),
    ))
    .unwrap();
    tree.insert(node(
        502,
        NodeKind::Shape,
        Some(501),
        0x40,
        rectangle(8., 8.),
    ))
    .unwrap();
    tree.insert(node(
        503,
        NodeKind::Frame,
        Some(501),
        0x50,
        NodePayload::Frame(frame(20., 10., 30., 10.)),
    ))
    .unwrap();
    for node in extra {
        tree.insert(node).unwrap();
    }
    let mut library = ComponentLibrary::new();
    library
        .insert(
            ComponentDefinition::new(sid(500), "버튼".to_string(), NodeRef::new(sid(501))),
            tree,
        )
        .unwrap();
    (library, component)
}

fn instance_document(component: ComponentRef) -> DocumentModel {
    let mut model = sample_document();
    model.remove_leaf(sid(11)).unwrap();
    model.remove_leaf(sid(12)).unwrap();
    model
        .set_payload(sid(10), NodePayload::Frame(frame(800., 600., 0., 0.)))
        .unwrap();
    for (n, key) in [(60u64, 0x10u8), (61, 0x20)] {
        model
            .insert_node(record(
                n,
                10,
                key,
                true,
                NodePayload::ComponentInstance(ComponentInstancePayload::new(component)),
            ))
            .unwrap();
        let mut stack = ModifierStack::new(sid(n));
        stack
            .insert(ModifierEntry {
                id: ModifierId::new(sid(n + 100)),
                order: OrderKey::from_bytes(vec![0x40]).unwrap(),
                kind: ModifierKind::Transform,
                enabled: true,
                payload: ModifierPayload::Transform(
                    Transform2D::new(1., 0., 0., 1., n as f32, 100.).unwrap(),
                ),
            })
            .unwrap();
        model.set_modifier_stack(stack).unwrap();
    }
    model
}

#[test]
fn component_instances_expand_to_virtual_scene_nodes() {
    // XI.2.4: 인스턴스 가상 subtree를 scene으로 만듭니다(문서 복제 없음).
    let (library, component) = component_library();
    let model = instance_document(component);
    let built = document_scene_source(
        &model,
        sid(10),
        SceneSourceOptions {
            library: Some(&library),
            ..SceneSourceOptions::default()
        },
    )
    .unwrap();
    assert!(built.skipped.is_empty(), "{:?}", built.skipped);
    // root + 인스턴스 2개(Fragment) + 인스턴스마다 가상 node 3개.
    assert_eq!(built.source.len(), 1 + 2 * (1 + 3));
    let a = SceneKey::virtual_node(&[sid(60)], sid(501));
    let b = SceneKey::virtual_node(&[sid(61)], sid(501));
    assert!(built.source.get(a).is_some() && built.source.get(b).is_some());
    let (scene, _) = IncrementalScene::build(built.source, DocumentRevision(1), &clock()).unwrap();
    // Fragment는 scene node가 아닙니다: root + 2 × 3.
    assert_eq!(scene.snapshot().node_count(), 7);
    let root = scene.snapshot().root(0).unwrap();
    let first = root.child(0).unwrap();
    // 가상 node는 바깥 인스턴스를 source로 쓰고, 정의 root 원점은 인스턴스 배치로 바뀝니다.
    assert_eq!(first.source(), sid(60));
    assert_eq!(first.child(0).unwrap().source(), sid(60));
    assert_eq!(
        first.world_transform().apply(Vec2::ZERO).unwrap(),
        Vec2::new(60., 100.).unwrap()
    );
    let second = root.child(1).unwrap();
    assert_eq!(second.source(), sid(61));
    assert_eq!(
        second
            .child(1)
            .unwrap()
            .world_transform()
            .apply(Vec2::ZERO)
            .unwrap(),
        Vec2::new(91., 110.).unwrap()
    );
}

fn effect_entry(n: u64, order: u8, payload: ModifierPayload) -> ModifierEntry {
    ModifierEntry {
        id: ModifierId::new(sid(n)),
        order: OrderKey::from_bytes(vec![order]).unwrap(),
        kind: payload.kind(),
        enabled: true,
        payload,
    }
}

fn stack_of(node: u64, entries: Vec<ModifierEntry>) -> ModifierStack {
    let mut stack = ModifierStack::new(sid(node));
    for entry in entries {
        stack.insert(entry).unwrap();
    }
    stack
}

fn finite(v: f32) -> stellar_core_types::value::FiniteF32 {
    stellar_core_types::value::FiniteF32::new(v).unwrap()
}

#[test]
fn effect_modifiers_become_scene_compositing_effects() {
    // ADR-0116 결정 2: Shadow·Blur·Blend·Opacity는 내용 modifier와 따로 평가합니다.
    use stellar_document::modifier::BlendMode;
    let mut model = document();
    model
        .set_modifier_stack(stack_of(
            21,
            vec![
                effect_entry(301, 0x10, ModifierPayload::Opacity { value: finite(0.5) }),
                effect_entry(
                    302,
                    0x20,
                    ModifierPayload::Fill {
                        color: color(1.0, 0.0, 0.0),
                    },
                ),
                effect_entry(
                    303,
                    0x30,
                    ModifierPayload::Shadow {
                        color: color(0.0, 0.0, 0.0),
                        offset: Vec2::new(2.0, 3.0).unwrap(),
                        blur: finite(4.0),
                    },
                ),
                effect_entry(
                    304,
                    0x40,
                    ModifierPayload::Blend {
                        mode: BlendMode::Multiply,
                    },
                ),
                effect_entry(305, 0x50, ModifierPayload::Opacity { value: finite(0.5) }),
                effect_entry(
                    306,
                    0x60,
                    ModifierPayload::Blur {
                        radius: finite(1.5),
                    },
                ),
            ],
        ))
        .unwrap();
    // Frame은 효과 modifier만 있으면 그립니다.
    model
        .set_modifier_stack(stack_of(
            13,
            vec![effect_entry(
                311,
                0x10,
                ModifierPayload::Opacity {
                    value: finite(0.25),
                },
            )],
        ))
        .unwrap();
    let built = document_scene_source(&model, sid(10), options()).unwrap();
    assert!(built.skipped.is_empty(), "{:?}", built.skipped);
    let paint = &built
        .source
        .get(SceneKey::node(sid(21)))
        .unwrap()
        .kind
        .node_input()
        .unwrap()
        .paint;
    assert_eq!(paint.fills.len(), 1, "Fill은 내용 규칙 그대로");
    assert_eq!(paint.opacity.get(), 0.25, "Opacity는 활성 항목의 곱");
    assert_eq!(paint.blend, crate::stack::SceneBlendMode::Multiply);
    assert_eq!(paint.layer_blur.get(), 1.5);
    assert_eq!(paint.shadows.len(), 1);
    assert_eq!(paint.shadows[0].blur().get(), 4.0);
    assert_eq!(paint.shadows[0].offset(), Vec2::new(2.0, 3.0).unwrap());
    let frame_paint = &built
        .source
        .get(SceneKey::node(sid(13)))
        .unwrap()
        .kind
        .node_input()
        .unwrap()
        .paint;
    assert_eq!(frame_paint.opacity.get(), 0.25);
    // scene까지 그대로 갑니다.
    let (scene, _) = IncrementalScene::build(built.source, DocumentRevision(1), &clock()).unwrap();
    let node = scene
        .snapshot()
        .iter_preorder()
        .find(|node| node.source() == sid(21))
        .unwrap();
    assert_eq!(
        node.paint().get().blend,
        crate::stack::SceneBlendMode::Multiply
    );
    assert_eq!(node.paint().get().shadows.len(), 1);
}
