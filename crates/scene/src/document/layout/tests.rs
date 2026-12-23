//! 문서 layout 결과로 그리는 scene 변환 테스트 (ADR-0125).

use super::super::*;
use super::*;
use crate::dirty::SceneDirtySet;
use crate::incremental::IncrementalScene;
use stellar_commands::command::Command;
use stellar_commands::id::{CommandId, CommandOrigin};
use stellar_commands::property::{PropertyValue, SetProperty};
use stellar_commands::request::CommandRequest;
use stellar_commands::state::DocumentState;
use stellar_commands::transaction::CommandTransaction;
use stellar_core_types::clock::ManualClock;
use stellar_core_types::color::{Color, ColorSpace};
use stellar_core_types::order_key::OrderKey;
use stellar_document::definitions::{DocumentDefinition, PageDefinition, ViewDefinition};
use stellar_document::frame::FramePayload;
use stellar_document::layout_record::LayoutRecord;
use stellar_document::records::NodeRecord;
use stellar_document::shape::{RectangleParams, ShapeGeometry};

fn sid(n: u64) -> StableId {
    StableId::new_v7(n, 0, n)
}

fn color() -> Color {
    Color::new(ColorSpace::Srgb, 1.0, 1.0, 1.0, 1.0).unwrap()
}

fn translate(x: f32, y: f32) -> Transform2D {
    Transform2D::new(1., 0., 0., 1., x, y).unwrap()
}

fn frame(w: f32, h: f32, x: f32, y: f32) -> NodePayload {
    NodePayload::Frame(FramePayload {
        size: Size2::new(w, h).unwrap(),
        transform: translate(x, y),
        background: Some(color()),
        ..FramePayload::default()
    })
}

fn rectangle(w: f32, h: f32) -> NodePayload {
    NodePayload::Shape(ShapeGeometry::Rectangle(RectangleParams {
        size: Size2::new(w, h).unwrap(),
        corner_radius: Default::default(),
    }))
}

fn node(n: u64, parent: Option<u64>, key: u8, payload: NodePayload) -> NodeRecord {
    NodeRecord {
        id: sid(n),
        parent: parent.map(sid),
        order_key: OrderKey::from_bytes(vec![key]).unwrap(),
        visible: true,
        locked: false,
        display_name: format!("n{n}"),
        payload,
    }
}

fn empty_model() -> DocumentModel {
    let mut definition = DocumentDefinition::new(sid(1), "문서".to_string());
    let mut page = PageDefinition::new(sid(2), "페이지".to_string());
    page.add_view(ViewDefinition::new(sid(3), "화면".to_string(), sid(10)))
        .unwrap();
    definition.add_page(page).unwrap();
    let mut model = DocumentModel::new(definition);
    model
        .insert_node(node(10, None, 0x10, frame(800., 600., 0., 0.)))
        .unwrap();
    model
}

fn set_layout(model: &mut DocumentModel, id: u64, values: &[(&str, &str)]) {
    let mut record = model
        .layout_record(sid(id))
        .cloned()
        .unwrap_or_else(|| LayoutRecord::new(sid(id)));
    for (name, value) in values {
        let longhand = LayoutLonghand::from_name(name).unwrap();
        record
            .set(longhand, longhand.parse(value).unwrap())
            .unwrap();
    }
    model.set_layout_record(record).unwrap();
}

/// root 10 아래 자유 배치 Frame 11(100, 50, 300×100, 가로 flex, gap 10, 왼쪽 padding 5). 11 아래 Frame 21(50×40),
/// Rectangle 22(60×30), Frame 23(70×20, 저장 transform translate(3, 4)). 자유 배치 Frame 12(500, 50).
fn flex_model() -> DocumentModel {
    let mut model = empty_model();
    for record in [
        node(11, Some(10), 0x10, frame(300., 100., 100., 50.)),
        node(12, Some(10), 0x20, frame(40., 40., 500., 50.)),
        node(21, Some(11), 0x10, frame(50., 40., 0., 0.)),
        node(22, Some(11), 0x20, rectangle(60., 30.)),
        node(23, Some(11), 0x30, frame(70., 20., 3., 4.)),
    ] {
        model.insert_node(record).unwrap();
    }
    set_layout(
        &mut model,
        11,
        &[
            ("display", "flex"),
            ("column-gap", "10px"),
            ("padding-left", "5px"),
        ],
    );
    model
}

fn transform_of(built: &DocumentSceneSource, id: u64) -> Transform2D {
    built
        .source
        .get(SceneKey::node(sid(id)))
        .and_then(|n| n.kind.node_input())
        .map(|n| n.transform)
        .unwrap_or_else(|| panic!("node {id} 없음: {:?}", built.skipped))
}

fn execute(state: &mut DocumentState, command: Command) -> ChangeSet {
    let tx = CommandTransaction::new(CommandId::from_stable_id(sid(9_000)), CommandOrigin::User)
        .with_request(CommandRequest::new(state.revision(), command));
    state.execute_transaction(&tx).unwrap().changes
}

fn clock() -> ManualClock {
    ManualClock::new(0)
}

/// change set을 증분 경로로 반영하고 처음부터 변환·build한 결과와 같은지 확인합니다. 편집 목록을 돌려줍니다.
fn apply_and_compare(
    state: &mut DocumentState,
    built: &mut DocumentSceneSource,
    scene: &mut IncrementalScene,
    command: Command,
) -> Vec<SourceEdit> {
    let changes = execute(state, command);
    let dirty =
        SceneDirtySet::from_invalidations(&scene_invalidations(state.model(), &changes), &*built);
    let edits = scene_edits(
        state.model(),
        built,
        &changes,
        SceneSourceOptions::default(),
    )
    .unwrap();
    scene
        .update(state.revision(), &edits, &dirty, &clock())
        .unwrap();
    let fresh =
        document_scene_source(state.model(), sid(10), SceneSourceOptions::default()).unwrap();
    assert_eq!(built.source, fresh.source);
    assert_eq!(built.skipped, fresh.skipped);
    assert_eq!(built.layout, fresh.layout);
    let (full, _) = IncrementalScene::build(fresh.source, state.revision(), &clock()).unwrap();
    assert_eq!(
        scene.snapshot().semantic_hash(),
        full.snapshot().semantic_hash()
    );
    edits
}

#[test]
fn structure_and_visibility_edits_keep_incremental_layout_equal_to_a_full_rebuild() {
    let mut state = DocumentState::new(flex_model());
    let mut built =
        document_scene_source(state.model(), sid(10), SceneSourceOptions::default()).unwrap();
    let (mut scene, _) =
        IncrementalScene::build(built.source.clone(), state.revision(), &clock()).unwrap();
    // 숨긴 흐름 자식은 상자가 없어(display: none) 뒤 형제가 당겨집니다.
    apply_and_compare(
        &mut state,
        &mut built,
        &mut scene,
        Command::SetProperty(SetProperty {
            node: sid(21),
            key: node_keys::VISIBLE,
            value: PropertyValue::Bool(false),
        }),
    );
    assert_eq!(transform_of(&built, 22), translate(5., 0.));
    apply_and_compare(
        &mut state,
        &mut built,
        &mut scene,
        Command::SetProperty(SetProperty {
            node: sid(21),
            key: node_keys::VISIBLE,
            value: PropertyValue::Bool(true),
        }),
    );
    assert_eq!(transform_of(&built, 22), translate(65., 0.));
    // 순서 바꾸기: 23을 맨 앞으로.
    apply_and_compare(
        &mut state,
        &mut built,
        &mut scene,
        Command::MoveNode(stellar_commands::node_ops::MoveNode {
            node: sid(23),
            new_parent: sid(11),
            order_key: OrderKey::from_bytes(vec![0x08]).unwrap(),
        }),
    );
    assert_eq!(transform_of(&built, 23), translate(8., 4.));
    assert_eq!(transform_of(&built, 21), translate(85., 0.));
    // 흐름 밖(자유 Frame 12)으로 옮기면 저장 transform으로 그립니다.
    apply_and_compare(
        &mut state,
        &mut built,
        &mut scene,
        Command::MoveNode(stellar_commands::node_ops::MoveNode {
            node: sid(23),
            new_parent: sid(12),
            order_key: OrderKey::from_bytes(vec![0x10]).unwrap(),
        }),
    );
    assert_eq!(transform_of(&built, 23), translate(3., 4.));
    assert_eq!(transform_of(&built, 21), translate(5., 0.));
    // 삭제와 undo 같은 재삽입.
    apply_and_compare(
        &mut state,
        &mut built,
        &mut scene,
        Command::DeleteSubtree(stellar_commands::node_ops::DeleteSubtree { root: sid(21) }),
    );
    assert_eq!(transform_of(&built, 22), translate(5., 0.));
    apply_and_compare(
        &mut state,
        &mut built,
        &mut scene,
        Command::InsertNode(stellar_commands::node_ops::InsertNode {
            nodes: vec![node(31, Some(11), 0x05, frame(20., 20., 0., 0.))],
            modifier_stacks: Vec::new(),
            layout_records: Vec::new(),
            node_guides: Vec::new(),
        }),
    );
    assert_eq!(transform_of(&built, 31), translate(5., 0.));
    assert_eq!(transform_of(&built, 22), translate(35., 0.));
    assert_eq!(built.layout().full_rebuilds(), 0);
}
