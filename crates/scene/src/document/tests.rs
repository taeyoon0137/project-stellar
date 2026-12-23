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
use stellar_document::frame::{keys as frame_keys, FramePayload};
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

#[test]
fn document_nodes_become_source_nodes_and_hidden_nodes_stay() {
    let model = document();
    let built = document_scene_source(&model, sid(10), options()).unwrap();
    assert_eq!(built.source.len(), 7);
    assert!(built.skipped.is_empty(), "{:?}", built.skipped);
    let hidden = built.source.get(SceneKey::node(sid(12))).unwrap();
    assert!(!hidden.kind.node_input().unwrap().visible);
    let (scene, _) = IncrementalScene::build(built.source, DocumentRevision(1), &clock()).unwrap();
    assert_eq!(scene.snapshot().node_count(), 7);
}

fn execute(state: &mut DocumentState, command: Command) -> stellar_commands::change::ChangeSet {
    let tx = CommandTransaction::new(CommandId::from_stable_id(sid(9_000)), CommandOrigin::User)
        .with_request(CommandRequest::new(state.revision(), command));
    state.execute_transaction(&tx).unwrap().changes
}

#[test]
fn change_set_drives_a_minimal_rebuild() {
    // XI.2.1 + XI.2.5: command change set → dirty set·source 편집 → 증분 build.
    let mut state = DocumentState::new(document());
    let mut built = document_scene_source(state.model(), sid(10), options()).unwrap();
    let (mut scene, _) =
        IncrementalScene::build(built.source.clone(), state.revision(), &clock()).unwrap();

    // 배경색: paint-only.
    let changes = execute(
        &mut state,
        Command::SetProperty(SetProperty {
            node: sid(13),
            key: frame_keys::BACKGROUND,
            value: PropertyValue::OptionalColor(Some(color(1.0, 0.0, 0.0))),
        }),
    );
    let invalidations = scene_invalidations(state.model(), &changes);
    let dirty = SceneDirtySet::from_invalidations(&invalidations, &built);
    assert_eq!(dirty.get(sid(13)), Some(SceneDirtyKind::Paint));
    let edits = scene_edits(state.model(), &mut built, &changes, options()).unwrap();
    assert_eq!(edits.len(), 1);
    let trace = scene
        .update(state.revision(), &edits, &dirty, &clock())
        .unwrap();
    assert_eq!(trace.stats.rebuilt, 1);
    assert_eq!(trace.stats.copied, 1);
    assert_eq!(trace.stats.shared, 5);

    // 이동: Frame 11과 자식 2개 재평가.
    let changes = execute(
        &mut state,
        Command::SetProperty(SetProperty {
            node: sid(11),
            key: frame_keys::TRANSFORM,
            value: PropertyValue::Transform(Transform2D::new(1., 0., 0., 1., 30., 40.).unwrap()),
        }),
    );
    let dirty =
        SceneDirtySet::from_invalidations(&scene_invalidations(state.model(), &changes), &built);
    // Frame transform의 문서 무효화 class는 paint입니다. 자손 world 값 변화는 증분 builder의 scope 비교가 잡습니다.
    assert_eq!(dirty.get(sid(11)), Some(SceneDirtyKind::Paint));
    let edits = scene_edits(state.model(), &mut built, &changes, options()).unwrap();
    let trace = scene
        .update(state.revision(), &edits, &dirty, &clock())
        .unwrap();
    assert_eq!(trace.stats.rebuilt, 3);
    // 결과는 처음부터 변환·build한 것과 같습니다.
    let fresh = document_scene_source(state.model(), sid(10), options()).unwrap();
    assert_eq!(built.source, fresh.source);
    let (full, _) = IncrementalScene::build(fresh.source, state.revision(), &clock()).unwrap();
    assert_eq!(
        scene.snapshot().semantic_hash(),
        full.snapshot().semantic_hash()
    );

    // 잠금: 문서 class는 비어 있지만 scene hit target이 바뀝니다.
    let changes = execute(
        &mut state,
        Command::SetProperty(SetProperty::locked(sid(22), true)),
    );
    let dirty =
        SceneDirtySet::from_invalidations(&scene_invalidations(state.model(), &changes), &built);
    assert_eq!(dirty.get(sid(22)), Some(SceneDirtyKind::Geometry));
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

#[test]
fn expansion_bounds_work_including_parents_and_skipped_nodes() {
    let extra = (0..16_385u64)
        .map(|i| DefinitionNode {
            id: sid(1000 + i),
            kind: NodeKind::Shape,
            parent: Some(sid(501)),
            order_key: OrderKey::from_bytes(vec![0x60, (i >> 8) as u8, i as u8, 1]).unwrap(),
            visible: true,
            locked: false,
            display_name: String::new(),
            payload: encode_payload(&rectangle(1., 1.)),
        })
        .collect();
    let (library, component) = component_library_with(extra);
    let model = instance_document(component);
    let index = SceneIndex::from_model(&model);
    let expansion = InstanceExpansion::new(&library, &index, sid(60)).unwrap();
    let mut out = Vec::new();
    let mut skipped = Vec::new();
    expand(
        &expansion,
        &expansion.root(),
        sid(60),
        None,
        &mut out,
        &mut skipped,
    );
    assert!(out.len() <= 16_384);
    assert_eq!(skipped.len(), 1);
    assert!(expansion.walk().is_err());
}

#[test]
fn flow_child_instances_have_layout_boxes_in_world_bounds() {
    // ADR-0134 결정 2: 흐름 컨테이너 자식 ComponentInstance는 layout 결과 위치(저장 배치는 뒤 translate)와 크기로 정의
    // root를 그리고, Fragment인 인스턴스 key의 world 경계는 그 상자입니다. 상자 크기 규칙은 Frame과 같아 정의 root
    // 크기가 명시 width·height입니다(ADR-0154 결정 3).
    use stellar_document::layout_record::{LayoutLonghand, LayoutRecord};
    let (library, component) = component_library();
    let mut model = instance_document(component);
    let mut record = LayoutRecord::new(sid(10));
    for (name, value) in [("display", "flex"), ("align-items", "flex-start")] {
        let longhand = LayoutLonghand::from_name(name).unwrap();
        record
            .set(longhand, longhand.parse(value).unwrap())
            .unwrap();
    }
    model.set_layout_record(record).unwrap();
    fn options(library: &ComponentLibrary) -> SceneSourceOptions<'_> {
        SceneSourceOptions {
            library: Some(library),
            ..SceneSourceOptions::default()
        }
    }
    let built = document_scene_source(&model, sid(10), options(&library)).unwrap();
    assert!(built.skipped.is_empty(), "{:?}", built.skipped);
    let bounds = |id: u64| {
        let b = built.world_bounds(SceneKey::node(sid(id)), None).unwrap();
        [b.min_x(), b.min_y(), b.width(), b.height()]
    };
    // 정의 root 60×30이 intrinsic 크기입니다. 60은 흐름 위치 0, 61은 60에 놓이고 저장 배치 (n, 100)이 translate로 더해집니다.
    assert_eq!(bounds(60), [60., 100., 60., 30.]);
    assert_eq!(bounds(61), [121., 100., 60., 30.]);
    // 교차축 stretch는 payload 크기가 명시인 Frame을 늘리지 않듯 인스턴스도 늘리지 않습니다(정의 root 크기가 명시).
    let mut record = model.layout_record(sid(10)).cloned().unwrap();
    let align = LayoutLonghand::from_name("align-items").unwrap();
    record.set(align, align.parse("stretch").unwrap()).unwrap();
    drop(built);
    model.set_layout_record(record).unwrap();
    let built = document_scene_source(&model, sid(10), options(&library)).unwrap();
    let b = built.world_bounds(SceneKey::node(sid(60)), None).unwrap();
    assert_eq!([b.width(), b.height()], [60., 30.]);
    // 인스턴스 record에 `height: auto`를 명시하면 그 축은 정의 크기 대신 record 값이라 늘어나고, 정의 root도 그 크기로
    // 그립니다.
    let height = LayoutLonghand::from_name("height").unwrap();
    let mut own = LayoutRecord::new(sid(60));
    own.set(height, height.parse("auto").unwrap()).unwrap();
    drop(built);
    model.set_layout_record(own).unwrap();
    let built = document_scene_source(&model, sid(10), options(&library)).unwrap();
    let b = built.world_bounds(SceneKey::node(sid(60)), None).unwrap();
    assert_eq!([b.width(), b.height()], [60., 600.]);
    match &built
        .source
        .get(SceneKey::virtual_node(&[sid(60)], sid(501)))
        .unwrap()
        .kind
    {
        SourceKind::Frame(input) => assert_eq!(input.size, Size2::new(60., 600.).unwrap()),
        other => panic!("{other:?}"),
    }
    // 자유 배치 인스턴스(흐름 밖)는 저장 배치와 정의 root 크기 그대로입니다.
    let plain = instance_document(component);
    let free = document_scene_source(&plain, sid(10), options(&library)).unwrap();
    let b = free.world_bounds(SceneKey::node(sid(60)), None).unwrap();
    assert_eq!(
        [b.min_x(), b.min_y(), b.width(), b.height()],
        [60., 100., 60., 30.]
    );
}

#[test]
fn variant_visibility_patches_apply_and_others_are_counted() {
    // XI.2.4: View Variant 결과 중 표시 여부 patch를 적용합니다.
    use stellar_core_types::property::PropertyPath;
    let model = document();
    let mut variant = VariantOverrideSet::new();
    variant.set_property(
        PropertyPath::with_keys(sid(13), vec![node_keys::VISIBLE]),
        TypedValue::Boolean(false),
    );
    variant.set_property(
        PropertyPath::with_keys(sid(13), vec![frame_keys::BACKGROUND]),
        TypedValue::Boolean(true),
    );
    let built = document_scene_source(
        &model,
        sid(10),
        SceneSourceOptions {
            variant: Some(&variant),
            ..SceneSourceOptions::default()
        },
    )
    .unwrap();
    let node = built.source.get(SceneKey::node(sid(13))).unwrap();
    assert!(!node.kind.node_input().unwrap().visible);
    assert_eq!(built.unapplied_variant_patches, 1);
}

#[test]
fn ix9_component_fixture_expands_structurally() {
    // IX.9.1 fixture: 정의 payload bytes가 비어 있어 scene 내용은 만들 수 없지만, 가상 key·slot 투영·nested 인스턴스
    // 펼침과 건너뜀 이유를 확인합니다.
    use stellar_document::test_support::component_fixtures::{
        component_library_fixture, fixture_scene,
    };
    let fixture = component_library_fixture().unwrap();
    let (columns, payloads) = fixture_scene().unwrap();
    let index = SceneIndex::build(&columns, &payloads);
    let mut keys = 0;
    let mut reasons = BTreeSet::new();
    let root = stellar_document::test_support::component_fixtures::sid(
        stellar_document::test_support::component_fixtures::SCENE_ROOT,
    );
    for instance in index.children(root).iter() {
        let expansion = InstanceExpansion::new(&fixture.library, &index, *instance).unwrap();
        let walk = expansion.walk().unwrap();
        assert!(!walk.is_empty());
        let mut out = Vec::new();
        let mut skipped = Vec::new();
        expand(
            &expansion,
            &expansion.root(),
            *instance,
            None,
            &mut out,
            &mut skipped,
        );
        keys += walk.len();
        reasons.extend(skipped.into_iter().map(|(_, reason)| reason));
    }
    assert!(keys > 5);
    assert_eq!(reasons, BTreeSet::from([SkipReason::Payload]));
}

/// change set 하나를 증분 경로로 반영하고, 처음부터 변환·build한 결과와 같은지 확인합니다.
fn apply_and_compare(
    state: &mut DocumentState,
    built: &mut DocumentSceneSource,
    scene: &mut IncrementalScene,
    command: Command,
) {
    let changes = execute(state, command);
    let dirty =
        SceneDirtySet::from_invalidations(&scene_invalidations(state.model(), &changes), &*built);
    let edits = scene_edits(state.model(), built, &changes, options()).unwrap();
    scene
        .update(state.revision(), &edits, &dirty, &clock())
        .unwrap();
    let fresh = document_scene_source(state.model(), sid(10), options()).unwrap();
    assert_eq!(built.source, fresh.source);
    assert_eq!(built.operand_hosts, fresh.operand_hosts);
    assert_eq!(built.skipped, fresh.skipped);
    let (full, _) = IncrementalScene::build(fresh.source, state.revision(), &clock()).unwrap();
    assert_eq!(
        scene.snapshot().semantic_hash(),
        full.snapshot().semantic_hash()
    );
}

fn modifier(id: u64, kind: ModifierKind, payload: ModifierPayload) -> ModifierEntry {
    ModifierEntry {
        id: ModifierId::new(sid(id)),
        order: OrderKey::from_bytes(vec![0x50]).unwrap(),
        kind,
        enabled: true,
        payload,
    }
}

#[test]
fn operand_moved_by_an_ancestor_frame_updates_the_boolean_host() {
    // operand 31을 Frame 11 아래로 옮긴 문서. Frame 11의 이동은 operand world 위치를 바꾸므로 host 결과가 바뀝니다.
    let mut model = boolean_document();
    model
        .insert_node(record(
            11,
            10,
            0x30,
            true,
            NodePayload::Frame(frame(100., 100., 0., 0.)),
        ))
        .unwrap();
    let mut state = DocumentState::new(model);
    execute(
        &mut state,
        Command::MoveNode(stellar_commands::node_ops::MoveNode {
            node: sid(31),
            new_parent: sid(11),
            order_key: OrderKey::from_bytes(vec![0x10]).unwrap(),
        }),
    );
    let mut built = document_scene_source(state.model(), sid(10), options()).unwrap();
    let (mut scene, _) =
        IncrementalScene::build(built.source.clone(), state.revision(), &clock()).unwrap();
    apply_and_compare(
        &mut state,
        &mut built,
        &mut scene,
        Command::SetProperty(SetProperty {
            node: sid(11),
            key: frame_keys::TRANSFORM,
            value: PropertyValue::Transform(Transform2D::new(1., 0., 0., 1., 2., 0.).unwrap()),
        }),
    );
}

#[test]
fn adding_a_boolean_modifier_absorbs_an_existing_node() {
    // Shape 21에 Shape 22를 operand로 둔 Boolean을 더하면 22는 단독 표시에서 빠집니다.
    let mut state = DocumentState::new(document());
    let mut built = document_scene_source(state.model(), sid(10), options()).unwrap();
    let (mut scene, _) =
        IncrementalScene::build(built.source.clone(), state.revision(), &clock()).unwrap();
    apply_and_compare(
        &mut state,
        &mut built,
        &mut scene,
        Command::InsertModifier(stellar_commands::modifier_ops::InsertModifier {
            node: sid(21),
            entry: modifier(
                60,
                ModifierKind::Boolean,
                ModifierPayload::Boolean {
                    op: BooleanOp::Union,
                    operands: vec![NodeRef::new(sid(22))],
                },
            ),
        }),
    );
    assert!(built.source.get(SceneKey::node(sid(22))).is_none());
    // 지우면 다시 나타납니다.
    apply_and_compare(
        &mut state,
        &mut built,
        &mut scene,
        Command::RemoveModifier(stellar_commands::modifier_ops::RemoveModifier {
            node: sid(21),
            modifier: ModifierId::new(sid(60)),
        }),
    );
    assert!(built.source.get(SceneKey::node(sid(22))).is_some());
}

#[test]
fn a_node_that_becomes_unsupported_leaves_its_parent_list() {
    // Frame 13에 modifier를 더하면 source에서 빠지고(UnsupportedModifiers), 부모 목록도 함께 바뀝니다.
    let mut state = DocumentState::new(document());
    let mut built = document_scene_source(state.model(), sid(10), options()).unwrap();
    let (mut scene, _) =
        IncrementalScene::build(built.source.clone(), state.revision(), &clock()).unwrap();
    apply_and_compare(
        &mut state,
        &mut built,
        &mut scene,
        Command::InsertModifier(stellar_commands::modifier_ops::InsertModifier {
            node: sid(13),
            entry: modifier(
                61,
                ModifierKind::Transform,
                ModifierPayload::Transform(Transform2D::identity()),
            ),
        }),
    );
    assert_eq!(
        built.skipped.get(&SceneKey::node(sid(13))),
        Some(&SkipReason::UnsupportedModifiers)
    );
    apply_and_compare(
        &mut state,
        &mut built,
        &mut scene,
        Command::RemoveModifier(stellar_commands::modifier_ops::RemoveModifier {
            node: sid(13),
            modifier: ModifierId::new(sid(61)),
        }),
    );
    assert!(built.skipped.is_empty());
}

#[test]
fn ancestor_move_of_an_operand_puts_the_host_in_the_dirty_set() {
    // XI.2.1: operand 31의 조상 Frame 11이 움직이면 host 30도 dirty set에 들어갑니다(SceneDependents::descendant_dependents).
    let mut model = boolean_document();
    model
        .insert_node(record(
            11,
            10,
            0x30,
            true,
            NodePayload::Frame(frame(100., 100., 0., 0.)),
        ))
        .unwrap();
    let mut state = DocumentState::new(model);
    execute(
        &mut state,
        Command::MoveNode(stellar_commands::node_ops::MoveNode {
            node: sid(31),
            new_parent: sid(11),
            order_key: OrderKey::from_bytes(vec![0x10]).unwrap(),
        }),
    );
    let built = document_scene_source(state.model(), sid(10), options()).unwrap();
    assert_eq!(built.descendant_dependents(sid(11)), vec![sid(30)]);
    assert_eq!(built.descendant_dependents(sid(10)), vec![sid(30)]);
    assert_eq!(built.descendant_dependents(sid(30)), Vec::<StableId>::new());
    let changes = execute(
        &mut state,
        Command::SetProperty(SetProperty {
            node: sid(11),
            key: frame_keys::TRANSFORM,
            value: PropertyValue::Transform(Transform2D::new(1., 0., 0., 1., 2., 0.).unwrap()),
        }),
    );
    let dirty =
        SceneDirtySet::from_invalidations(&scene_invalidations(state.model(), &changes), &built);
    // Frame transform은 문서 class가 paint입니다. 그래도 자손 operand의 host는 geometry dirty입니다.
    assert_eq!(dirty.get(sid(11)), Some(SceneDirtyKind::Paint));
    assert_eq!(dirty.get(sid(30)), Some(SceneDirtyKind::Geometry));
}

#[test]
fn operands_of_a_skipped_host_stay_absorbed_and_are_recorded() {
    // XII.10.30(ADR-0084 결정 7): host가 skip되면 operand는 흡수된 채 그리지 않고, 이유를 BooleanHostSkipped로 남깁니다.
    let mut state = DocumentState::new(boolean_document());
    let mut built = document_scene_source(state.model(), sid(10), options()).unwrap();
    let (mut scene, _) =
        IncrementalScene::build(built.source.clone(), state.revision(), &clock()).unwrap();
    assert!(built.skipped.is_empty(), "{:?}", built.skipped);
    apply_and_compare(
        &mut state,
        &mut built,
        &mut scene,
        Command::InsertModifier(stellar_commands::modifier_ops::InsertModifier {
            node: sid(30),
            entry: modifier(
                62,
                ModifierKind::StrokeExpand,
                ModifierPayload::StrokeExpand {
                    width: stellar_core_types::value::FiniteF32::new(1.).unwrap(),
                },
            ),
        }),
    );
    assert_eq!(
        built.skipped.get(&SceneKey::node(sid(30))),
        Some(&SkipReason::UnsupportedModifiers)
    );
    assert!(built.source.get(SceneKey::node(sid(31))).is_none());
    assert_eq!(
        built.skipped.get(&SceneKey::node(sid(31))),
        Some(&SkipReason::BooleanHostSkipped)
    );
    // root만 남습니다(operand를 단독으로 그리지 않음).
    assert_eq!(scene.snapshot().node_count(), 1);
    // host가 돌아오면 operand 기록도 사라집니다.
    apply_and_compare(
        &mut state,
        &mut built,
        &mut scene,
        Command::RemoveModifier(stellar_commands::modifier_ops::RemoveModifier {
            node: sid(30),
            modifier: ModifierId::new(sid(62)),
        }),
    );
    assert!(built.skipped.is_empty(), "{:?}", built.skipped);
    assert_eq!(scene.snapshot().node_count(), 2);
}

#[test]
fn virtual_skip_records_follow_their_instance() {
    // XI.2.4: 인스턴스 펼침의 skip 기록(가상 key)은 인스턴스를 지우면 함께 사라집니다.
    use stellar_core_types::text::UserText;
    use stellar_document::text::{Paragraph, TextPayload};
    let text = TextPayload::new(UserText::new("a"), vec![Paragraph { style: 0 }], vec![]).unwrap();
    let (library, component) = component_library_with(vec![DefinitionNode {
        id: sid(504),
        kind: NodeKind::Text,
        parent: Some(sid(501)),
        order_key: OrderKey::from_bytes(vec![0x60]).unwrap(),
        visible: true,
        locked: false,
        display_name: "d504".to_string(),
        payload: encode_payload(&NodePayload::Text(text)),
    }]);
    let mut state = DocumentState::new(instance_document(component));
    let mut built = document_scene_source(
        state.model(),
        sid(10),
        SceneSourceOptions {
            library: Some(&library),
            ..SceneSourceOptions::default()
        },
    )
    .unwrap();
    let a = SceneKey::virtual_node(&[sid(60)], sid(504));
    let b = SceneKey::virtual_node(&[sid(61)], sid(504));
    assert_eq!(built.skipped.get(&a), Some(&SkipReason::Text));
    assert_eq!(built.skipped.get(&b), Some(&SkipReason::Text));
    let changes = execute(
        &mut state,
        Command::DeleteSubtree(stellar_commands::node_ops::DeleteSubtree { root: sid(61) }),
    );
    scene_edits(
        state.model(),
        &mut built,
        &changes,
        SceneSourceOptions {
            library: Some(&library),
            ..SceneSourceOptions::default()
        },
    )
    .unwrap();
    let fresh = document_scene_source(
        state.model(),
        sid(10),
        SceneSourceOptions {
            library: Some(&library),
            ..SceneSourceOptions::default()
        },
    )
    .unwrap();
    assert_eq!(built.skipped.get(&a), Some(&SkipReason::Text));
    assert_eq!(built.skipped.get(&b), None);
    assert_eq!(built.skipped, fresh.skipped);
    assert_eq!(built.source, fresh.source);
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

#[test]
fn repeated_single_value_effects_and_non_effect_frame_modifiers_are_skipped() {
    let mut model = document();
    let blur = |n, order| {
        effect_entry(
            n,
            order,
            ModifierPayload::Blur {
                radius: finite(1.0),
            },
        )
    };
    model
        .set_modifier_stack(stack_of(21, vec![blur(321, 0x10), blur(322, 0x20)]))
        .unwrap();
    model
        .set_modifier_stack(stack_of(
            13,
            vec![effect_entry(
                331,
                0x10,
                ModifierPayload::Fill {
                    color: color(0.0, 1.0, 0.0),
                },
            )],
        ))
        .unwrap();
    let built = document_scene_source(&model, sid(10), options()).unwrap();
    assert_eq!(
        built.skipped.get(&SceneKey::node(sid(21))),
        Some(&SkipReason::UnsupportedModifiers)
    );
    assert_eq!(
        built.skipped.get(&SceneKey::node(sid(13))),
        Some(&SkipReason::UnsupportedModifiers)
    );
    // 비활성 Blur 하나는 반복으로 세지 않습니다.
    let mut second = blur(322, 0x20);
    second.enabled = false;
    model
        .set_modifier_stack(stack_of(21, vec![blur(321, 0x10), second]))
        .unwrap();
    let built = document_scene_source(&model, sid(10), options()).unwrap();
    assert!(!built.skipped.contains_key(&SceneKey::node(sid(21))));
}

#[test]
fn cropped_and_nearest_images_become_scene_images() {
    // P19: 문서 Image의 crop과 Nearest sampling은 scene `ImageCrop`·`ImageSampling`으로 옮깁니다(전에는 skip).
    use crate::node::{ImageCrop, ImageSampling};
    use stellar_core_types::reference::AssetRef;
    use stellar_document::image::{CropRect, ImagePayload, SamplingMode};
    let mut model = sample_document();
    model
        .set_payload(sid(10), NodePayload::Frame(frame(800., 600., 0., 0.)))
        .unwrap();
    let mut cropped = ImagePayload::new(AssetRef::new(sid(900)), Size2::new(40., 30.).unwrap());
    cropped.crop = CropRect::from_components(0.25, 0.25, 0.5, 0.5).unwrap();
    let mut nearest = cropped.clone();
    nearest.crop = CropRect::FULL;
    nearest.sampling = SamplingMode::Nearest;
    let mut overridden = nearest.clone();
    overridden.sampling = SamplingMode::Linear;
    overridden.color_space_override = Some(ColorSpace::DisplayP3);
    for (n, payload) in [(41u64, cropped), (42, nearest), (43, overridden)] {
        model
            .insert_node(record(n, 11, n as u8, true, NodePayload::Image(payload)))
            .unwrap();
    }
    let built = document_scene_source(&model, sid(10), options()).unwrap();
    let image = |n: u64| match &built.source.get(SceneKey::node(sid(n))).unwrap().kind {
        SourceKind::Image(input) => input.clone(),
        other => panic!("Image 아님: {other:?}"),
    };
    assert_eq!(
        image(41).crop,
        ImageCrop::new(0.25, 0.25, 0.5, 0.5).unwrap()
    );
    assert_eq!(image(41).sampling, ImageSampling::Linear);
    assert_eq!(image(42).crop, ImageCrop::FULL);
    assert_eq!(image(42).sampling, ImageSampling::Nearest);
    // 색공간 override는 아직 그리지 않습니다(renderer가 읽지 않음).
    assert_eq!(
        built.skipped,
        BTreeMap::from([(SceneKey::node(sid(43)), SkipReason::UnsupportedModifiers)])
    );
    // root 10, Frame 11·12, Image 41·42.
    let (scene, _) = IncrementalScene::build(built.source, DocumentRevision(1), &clock()).unwrap();
    assert_eq!(scene.snapshot().node_count(), 5);
}
