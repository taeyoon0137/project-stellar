//! scene_edits 증분 결과가 전체 변환과 같고, 작업량이 바뀐 범위에 비례하는지 (ADR-0155 결정 2·3·4).

use super::*;
use crate::dirty::SceneDirtySet;
use crate::incremental::IncrementalScene;
use stellar_commands::change::ChangeRecorder;
use stellar_commands::command::Command;
use stellar_commands::id::{CommandId, CommandOrigin};
use stellar_commands::modifier_ops::{InsertModifier, RemoveModifier, SetModifierProperty};
use stellar_commands::node_ops::{DeleteSubtree, InsertNode, MoveNode};
use stellar_commands::property::{PropertyValue, SetProperty};
use stellar_commands::request::CommandRequest;
use stellar_commands::state::DocumentState;
use stellar_commands::style_defaults::SetLayoutProperty;
use stellar_commands::transaction::CommandTransaction;
use stellar_core_types::clock::ManualClock;
use stellar_core_types::color::{Color, ColorSpace};
use stellar_core_types::property::PropertyPath;
use stellar_core_types::reference::{ComponentRef, NodeRef};
use stellar_core_types::value::FiniteF32;
use stellar_document::component::definition::{
    ComponentDefinition, DefinitionNode, DefinitionTree,
};
use stellar_document::component::instance::ComponentInstancePayload;
use stellar_document::definitions::{DocumentDefinition, PageDefinition, ViewDefinition};
use stellar_document::fragment::FragmentPayload;
use stellar_document::frame::FramePayload;
use stellar_document::layout_record::LayoutLonghand;
use stellar_document::modifier::{ModifierEntry, ModifierId};
use stellar_document::modifier_metadata::{keys as modifier_keys, InvalidationSet};
use stellar_document::node_kind::NodeKind;
use stellar_document::record_codec::encode_payload;
use stellar_document::records::NodeRecord;
use stellar_document::shape::{RectangleParams, ShapeGeometry};

fn sid(n: u64) -> StableId {
    StableId::new_v7(n, 0, n)
}

/// SplitMix64(시험 결정적 난수).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len())]
    }
}

fn translate(x: f32, y: f32) -> Transform2D {
    Transform2D::new(1., 0., 0., 1., x, y).unwrap()
}

fn frame(w: f32, h: f32, x: f32, y: f32) -> NodePayload {
    NodePayload::Frame(FramePayload {
        size: Size2::new(w, h).unwrap(),
        transform: translate(x, y),
        background: Some(Color::new(ColorSpace::Srgb, 1.0, 1.0, 1.0, 1.0).unwrap()),
        ..FramePayload::default()
    })
}

fn rectangle(w: f32, h: f32) -> NodePayload {
    NodePayload::Shape(ShapeGeometry::Rectangle(RectangleParams {
        size: Size2::new(w, h).unwrap(),
        corner_radius: Default::default(),
    }))
}

fn record(n: u64, parent: u64, key: u8, payload: NodePayload) -> NodeRecord {
    NodeRecord {
        id: sid(n),
        parent: Some(sid(parent)),
        order_key: OrderKey::from_bytes(vec![key, 1]).unwrap(),
        visible: true,
        locked: false,
        display_name: format!("n{n}"),
        payload,
    }
}

fn library() -> (ComponentLibrary, ComponentRef) {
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
        frame(60., 30., 0., 0.),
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
        frame(20., 10., 30., 10.),
    ))
    .unwrap();
    let mut library = ComponentLibrary::new();
    library
        .insert(
            ComponentDefinition::new(sid(500), "버튼".to_string(), NodeRef::new(sid(501))),
            tree,
        )
        .unwrap();
    (library, component)
}

fn transform_modifier(owner: u64, x: f32) -> ModifierEntry {
    ModifierEntry {
        id: ModifierId::new(sid(owner + 10_000)),
        order: OrderKey::from_bytes(vec![0x40]).unwrap(),
        kind: ModifierKind::Transform,
        enabled: true,
        payload: ModifierPayload::Transform(translate(x, 7.)),
    }
}

/// View 3(root 10)·View 4(root 20) 문서. root 10 아래 자유 배치 Frame 11, 가로 flex Frame 12(Fragment 13 포함),
/// 숨김 Frame 14, 인스턴스 15·16. root 20 아래 Frame 21.
fn world(component: ComponentRef) -> DocumentModel {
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
    for (n, key) in [(10u64, 0x10u8), (20, 0x20)] {
        model
            .insert_node(NodeRecord {
                id: sid(n),
                parent: None,
                order_key: OrderKey::from_bytes(vec![key]).unwrap(),
                visible: true,
                locked: false,
                display_name: format!("root{n}"),
                payload: frame(800., 600., 0., 0.),
            })
            .unwrap();
    }
    let instance = || NodePayload::ComponentInstance(ComponentInstancePayload::new(component));
    for record in [
        record(11, 10, 0x10, frame(200., 150., 10., 10.)),
        record(12, 10, 0x20, frame(300., 100., 10., 200.)),
        record(13, 12, 0x30, NodePayload::Fragment(FragmentPayload)),
        record(14, 10, 0x30, frame(100., 100., 400., 10.)),
        record(15, 10, 0x40, instance()),
        record(16, 12, 0x40, instance()),
        record(21, 20, 0x10, frame(50., 50., 0., 0.)),
        record(30, 11, 0x10, rectangle(10., 10.)),
        record(31, 11, 0x20, rectangle(20., 20.)),
        record(32, 11, 0x30, frame(40., 40., 50., 50.)),
        record(33, 12, 0x10, frame(30., 20., 0., 0.)),
        record(34, 12, 0x20, rectangle(25., 15.)),
        record(35, 13, 0x10, frame(15., 15., 0., 0.)),
        record(36, 13, 0x20, rectangle(5., 5.)),
        record(37, 14, 0x10, rectangle(30., 30.)),
        record(38, 32, 0x10, rectangle(8., 8.)),
        record(39, 21, 0x10, rectangle(9., 9.)),
    ] {
        model.insert_node(record).unwrap();
    }
    model.replace_flags(sid(14), false, false).unwrap();
    for n in [15u64, 16] {
        let mut stack = ModifierStack::new(sid(n));
        stack.insert(transform_modifier(n, n as f32)).unwrap();
        model.set_modifier_stack(stack).unwrap();
    }
    let mut record = stellar_document::layout_record::LayoutRecord::new(sid(12));
    let display = LayoutLonghand::from_name("display").unwrap();
    record.set(display, display.parse("flex").unwrap()).unwrap();
    model.set_layout_record(record).unwrap();
    model
}

/// position 기본이 `absolute`인 사용자 세트 이름(react-native를 잇고 공통 `position: absolute`).
const ABSOLUTE_SET: &str = "abs";

/// 무작위 시험이 고르는 기본값 세트(내장 두 개와 [`ABSOLUTE_SET`]).
const SETS: [&str; 3] = ["css", "react-native", ABSOLUTE_SET];

/// [`world`]의 활성 기본값 세트를 `set`으로 바꿉니다. 모델은 [`ABSOLUTE_SET`] 사용자 세트를 함께 들어, 세트 전환
/// command와 그 undo가 같은 사용자 세트로 다시 평탄화됩니다(ADR-0154 결정 2).
fn world_with(component: ComponentRef, set: &str) -> DocumentModel {
    use stellar_document::css::style_defaults::{
        ActiveStyleDefaults, UserSetSource, UserSets, REACT_NATIVE,
    };
    let position = LayoutLonghand::from_name("position").unwrap();
    let absolute = UserSetSource {
        name: ABSOLUTE_SET.into(),
        extends: REACT_NATIVE.into(),
        common: vec![(position, position.parse("absolute").unwrap())],
        sections: Vec::new(),
    };
    let sets: UserSets = [(absolute.name.clone(), absolute)].into_iter().collect();
    let mut model = world(component);
    model.replace_style_defaults(ActiveStyleDefaults::new(set, std::sync::Arc::new(sets)));
    assert!(model.style_set().is_ok(), "{set}");
    model
}

fn options<'a>(
    library: &'a ComponentLibrary,
    variant: &'a VariantOverrideSet,
) -> SceneSourceOptions<'a> {
    SceneSourceOptions {
        library: Some(library),
        variant: Some(variant),
        ..SceneSourceOptions::default()
    }
}

fn clock() -> ManualClock {
    ManualClock::new(0)
}

fn run(state: &mut DocumentState, command: Command, n: u64) -> Option<ChangeSet> {
    let tx = CommandTransaction::new(
        CommandId::from_stable_id(sid(90_000 + n)),
        CommandOrigin::User,
    )
    .with_request(CommandRequest::new(state.revision(), command));
    state
        .execute_transaction(&tx)
        .ok()
        .map(|outcome| outcome.changes)
}

/// 무작위 command 하나(실패할 수 있음). Variant 전환이면 `None`과 함께 `variant`를 바꿉니다.
fn random_command(
    rng: &mut Rng,
    model: &DocumentModel,
    next_id: &mut u64,
    variant: &mut VariantOverrideSet,
) -> Option<Command> {
    let nodes: Vec<StableId> = model
        .columns()
        .iter_live()
        .filter_map(|h| model.stable_id(h))
        .filter(|id| *id != sid(10) && *id != sid(20))
        .collect();
    let containers: Vec<StableId> = model
        .columns()
        .iter_live()
        .filter_map(|h| model.stable_id(h))
        .filter(|id| {
            matches!(
                model.payload(*id),
                Some(NodePayload::Frame(_) | NodePayload::Fragment(_))
            )
        })
        .collect();
    let frames: Vec<StableId> = containers
        .iter()
        .copied()
        .filter(|id| matches!(model.payload(*id), Some(NodePayload::Frame(_))))
        .collect();
    let shapes: Vec<StableId> = nodes
        .iter()
        .copied()
        .filter(|id| matches!(model.payload(*id), Some(NodePayload::Shape(_))))
        .collect();
    let fragments: Vec<StableId> = containers
        .iter()
        .copied()
        .filter(|id| matches!(model.payload(*id), Some(NodePayload::Fragment(_))))
        .collect();
    if nodes.is_empty() {
        // root 밖 node를 모두 지웠으면 하나를 다시 넣습니다.
        *next_id += 1;
        return Some(
            Command::InsertNode(InsertNode::single(record(
                *next_id,
                0,
                0x40,
                rectangle(5., 5.),
            )))
            .with_parent(sid(10)),
        );
    }
    let node = rng.pick(&nodes);
    let x = rng.below(60) as f32;
    let layout = |name: &str, value: &str, node: StableId| {
        let longhand = LayoutLonghand::from_name(name).unwrap();
        Command::SetLayoutProperty(SetLayoutProperty {
            node,
            longhand,
            value: longhand.parse(value).unwrap(),
        })
    };
    Some(match rng.below(17) {
        0 => Command::SetProperty(SetProperty {
            node: rng.pick(&frames),
            key: stellar_document::frame::keys::TRANSFORM,
            value: PropertyValue::Transform(translate(x, x / 2.)),
        }),
        1 => Command::SetProperty(SetProperty {
            node: rng.pick(&frames),
            key: stellar_document::frame::keys::WIDTH,
            value: PropertyValue::NonNegative(FiniteF32::new(10. + x).unwrap()),
        }),
        2 => {
            let visible = model
                .runtime_id(node)
                .and_then(|r| model.columns().flags(r))
                .is_some_and(|(v, _)| v);
            Command::SetProperty(SetProperty::visibility(node, !visible))
        }
        3 => Command::SetProperty(SetProperty::locked(node, rng.below(2) == 0)),
        4 => layout(
            "display",
            ["flex", "block", "grid"][rng.below(3)],
            rng.pick(&frames),
        ),
        5 => layout(
            "flex-direction",
            ["row", "column"][rng.below(2)],
            rng.pick(&frames),
        ),
        6 => layout("position", "absolute", node),
        7 => Command::MoveNode(MoveNode {
            node,
            new_parent: rng.pick(&containers),
            order_key: OrderKey::from_bytes(vec![rng.below(250) as u8 + 1, 7]).unwrap(),
        }),
        8 => {
            *next_id += 1;
            let payload = match rng.below(3) {
                0 => frame(20. + x, 20., x, x),
                1 => NodePayload::Fragment(FragmentPayload),
                _ => rectangle(5. + x, 5.),
            };
            Command::InsertNode(InsertNode::single(record(
                *next_id,
                0,
                rng.below(250) as u8 + 1,
                payload,
            )))
            .with_parent(rng.pick(&containers))
        }
        9 => Command::DeleteSubtree(DeleteSubtree { root: node }),
        10 if !shapes.is_empty() => {
            // operand는 아무 node나 고릅니다. 여러 host가 한 operand를 함께 읽거나, geometry가 없는 operand(Frame 등)라
            // host마다 skip 기록을 쓰는 경우도 나옵니다.
            let host = rng.pick(&shapes);
            let operand = rng.pick(&nodes);
            Command::InsertModifier(InsertModifier {
                node: host,
                entry: boolean_modifier(host, &[target_number(operand)]),
            })
        }
        11 if !shapes.is_empty() => {
            let host = rng.pick(&shapes);
            Command::RemoveModifier(RemoveModifier {
                node: host,
                modifier: ModifierId::new(sid(host_modifier(host))),
            })
        }
        12 => {
            let target = rng.pick(&frames);
            if rng.below(2) == 0 {
                Command::InsertModifier(InsertModifier {
                    node: target,
                    entry: transform_modifier(target_number(target), 1.),
                })
            } else {
                Command::RemoveModifier(RemoveModifier {
                    node: target,
                    modifier: transform_modifier(target_number(target), 1.).id,
                })
            }
        }
        13 => {
            let instance = sid([15u64, 16][rng.below(2)]);
            Command::SetModifierProperty(SetModifierProperty {
                node: instance,
                modifier: transform_modifier(target_number(instance), 0.).id,
                key: modifier_keys::TRANSFORM_MATRIX,
                value: PropertyValue::Transform(translate(x, 9.)),
            })
        }
        14 => {
            // View Variant 전환: 무작위 node 하나의 표시 patch를 넣거나 뺍니다.
            let path = PropertyPath::with_keys(node, vec![node_keys::VISIBLE]);
            if variant.property_patches().any(|(p, _)| *p == path) {
                *variant = VariantOverrideSet::new();
            } else {
                variant.set_property(path, TypedValue::Boolean(rng.below(2) == 0));
            }
            return None;
        }
        // Fragment → Frame 변환은 경로 없는 구조 기록만 남기고 자식의 배치 문맥을 바꿉니다.
        15 if !fragments.is_empty() => {
            Command::ConvertFragmentToFrame(stellar_commands::convert::ConvertFragmentToFrame {
                node: rng.pick(&fragments),
            })
        }
        _ => layout("width", &format!("{}px", 10 + rng.below(80)), node),
    })
}

/// 배치 판정(ADR-0154 결정 1)의 입력을 바꾸는 무작위 command 하나: 기본값 세트 전환, `position` 명시
/// (relative·static·absolute), inset 명시(top·right·bottom·left), Fragment를 자식으로 둔 컨테이너의 `display`.
fn random_placement_command(rng: &mut Rng, model: &DocumentModel) -> Command {
    let nodes: Vec<StableId> = model
        .columns()
        .iter_live()
        .filter_map(|h| model.stable_id(h))
        .filter(|id| *id != sid(10) && *id != sid(20))
        .collect();
    let frames: Vec<StableId> = model
        .columns()
        .iter_live()
        .filter_map(|h| model.stable_id(h))
        .filter(|id| matches!(model.payload(*id), Some(NodePayload::Frame(_))))
        .collect();
    let with_fragment: Vec<StableId> = frames
        .iter()
        .copied()
        .filter(|id| {
            model
                .children_in_order(*id)
                .into_iter()
                .any(|child| matches!(model.payload(child), Some(NodePayload::Fragment(_))))
        })
        .collect();
    let layout = |name: &str, value: &str, node: StableId| {
        let longhand = LayoutLonghand::from_name(name).unwrap();
        Command::SetLayoutProperty(SetLayoutProperty {
            node,
            longhand,
            value: longhand.parse(value).unwrap(),
        })
    };
    let node = if nodes.is_empty() {
        sid(10)
    } else {
        rng.pick(&nodes)
    };
    match rng.below(4) {
        0 => Command::SetStyleDefaults(stellar_commands::style_defaults::SetStyleDefaults {
            name: rng.pick(&SETS).to_string(),
        }),
        1 => layout(
            "position",
            ["relative", "static", "absolute"][rng.below(3)],
            node,
        ),
        2 => layout(
            ["top", "right", "bottom", "left"][rng.below(4)],
            &format!("{}px", rng.below(40)),
            node,
        ),
        _ => {
            let container = if with_fragment.is_empty() {
                rng.pick(&frames)
            } else {
                rng.pick(&with_fragment)
            };
            layout(
                "display",
                ["flex", "block", "grid"][rng.below(3)],
                container,
            )
        }
    }
}

/// node StableId에 쓴 시험 번호(`sid(n)`의 n).
fn target_number(id: StableId) -> u64 {
    let bytes = id.to_bytes();
    u64::from_be_bytes(bytes[8..16].try_into().unwrap()) & 0x0000_ffff_ffff_ffff
}

fn host_modifier(host: StableId) -> u64 {
    20_000 + target_number(host)
}

trait WithParent {
    fn with_parent(self, parent: StableId) -> Command;
}

impl WithParent for Command {
    fn with_parent(self, parent: StableId) -> Command {
        match self {
            Command::InsertNode(mut insert) => {
                insert.nodes[0].parent = Some(parent);
                Command::InsertNode(insert)
            }
            other => other,
        }
    }
}

/// 증분 결과가 같은 layout 결과로 처음부터 변환·build한 결과와 같은지 확인합니다. layout 결과 자체가 전체 계산과
/// 다르면(증분 layout은 이 시험 대상이 아님) 그 node를 돌려줍니다.
fn assert_same(
    state: &DocumentState,
    built: &DocumentSceneSource,
    scene: &IncrementalScene,
    library: &ComponentLibrary,
    variant: &VariantOverrideSet,
    context: &str,
) -> Vec<StableId> {
    let model = state.model();
    let expected = convert_with_layout(
        model,
        sid(10),
        options(library, variant),
        built.layout.clone(),
        tree_index(model, sid(10)),
        variant_visibility(Some(variant)),
        HashMap::new(),
    )
    .unwrap();
    assert_eq!(built.source, expected.source, "{context}: source");
    assert_eq!(built.skipped, expected.skipped, "{context}: skipped");
    assert_eq!(
        built.operand_hosts, expected.operand_hosts,
        "{context}: operand"
    );
    assert_eq!(
        built.ancestor_hosts, expected.ancestor_hosts,
        "{context}: ancestor hosts"
    );
    assert_eq!(built.members, expected.members, "{context}: members");
    assert_eq!(
        built.unapplied_variant_patches, expected.unapplied_variant_patches,
        "{context}: variant"
    );
    let (full, _) =
        IncrementalScene::build(expected.source.clone(), state.revision(), &clock()).unwrap();
    assert_eq!(
        scene.snapshot().semantic_hash(),
        full.snapshot().semantic_hash(),
        "{context}: semantic hash"
    );
    let fresh = document_scene_source(model, sid(10), options(library, variant)).unwrap();
    fresh
        .members
        .iter()
        .copied()
        .filter(|id| built.layout.layout_box(*id) != fresh.layout.layout_box(*id))
        .collect()
}

/// 무작위 시험 seed 하나의 문서와 증분 scene.
struct Session {
    state: DocumentState,
    variant: VariantOverrideSet,
    built: DocumentSceneSource,
    scene: IncrementalScene,
    /// 마지막 [`Session::edit`]의 증분 scene source가 새로 만든 `document_scene_source`(layout 포함)와 다른지.
    scene_differs: bool,
}

impl Session {
    /// 활성 기본값 세트가 `set`인 [`world_with`] 문서.
    fn with_set(component: ComponentRef, library: &ComponentLibrary, set: &str) -> Session {
        Session::from_model(world_with(component, set), library)
    }

    fn from_model(model: DocumentModel, library: &ComponentLibrary) -> Session {
        let state = DocumentState::new(model);
        let variant = VariantOverrideSet::new();
        let built =
            document_scene_source(state.model(), sid(10), options(library, &variant)).unwrap();
        let (scene, _) =
            IncrementalScene::build(built.source.clone(), state.revision(), &clock()).unwrap();
        Session {
            state,
            variant,
            built,
            scene,
            scene_differs: false,
        }
    }

    /// change set 하나로 증분 갱신하고(`extra`는 호출자가 더하는 무효화) 같은 layout 결과로 처음부터 변환한 결과와
    /// 비교합니다. 증분 layout 상자가 전체 계산과 다른 node를 돌려줍니다([`assert_same`]).
    fn edit(
        &mut self,
        changes: &ChangeSet,
        extra: Vec<SceneInvalidation>,
        library: &ComponentLibrary,
        context: &str,
    ) -> Vec<StableId> {
        let mut invalidations = scene_invalidations(self.state.model(), changes);
        invalidations.extend(extra);
        let edits = scene_edits(
            self.state.model(),
            &mut self.built,
            changes,
            options(library, &self.variant),
        )
        .unwrap_or_else(|e| panic!("{context}: {e}"));
        invalidations.extend(self.built.layout().rect_invalidations());
        let dirty = SceneDirtySet::from_invalidations(&invalidations, &self.built);
        self.scene
            .update(self.state.revision(), &edits, &dirty, &clock())
            .unwrap_or_else(|e| panic!("{context}: {e}"));
        let stale = assert_same(
            &self.state,
            &self.built,
            &self.scene,
            library,
            &self.variant,
            context,
        );
        let fresh =
            document_scene_source(self.state.model(), sid(10), options(library, &self.variant))
                .unwrap();
        self.scene_differs = self.built.source != fresh.source;
        stale
    }
}

/// 증분 scene이 새로 만든 변환(layout 포함)과 처음 달라진 단계를 seed마다 모읍니다(ADR-0155 교차 검토 개정). 그 seed에서
/// Fragment를 Frame으로 바꾸는 command를 이미 적용했으면 남은 차이로 알고 따로 셉니다(ADR-0155 Consequences). 그 밖의
/// 차이는 실패입니다. 처음 차이 뒤의 단계는 같은 seed에서 차이가 이어지므로 세지 않습니다.
#[derive(Default)]
struct SceneDivergences {
    /// Fragment→Frame 변환 뒤의 차이(남은 차이, 실패로 보지 않음).
    known: Vec<String>,
    /// 그 밖의 차이(실패).
    unexpected: Vec<String>,
}

impl SceneDivergences {
    fn note(&mut self, converted: bool, label: &str, context: String) {
        let entry = format!("{context}: {label}");
        if converted {
            self.known.push(entry);
        } else {
            self.unexpected.push(entry);
        }
    }

    fn check(&self, test: &str) {
        if !self.known.is_empty() {
            eprintln!(
                "{test}: Fragment→Frame 변환 뒤 증분 scene이 새 변환과 다름(남은 차이) {}건",
                self.known.len()
            );
            for entry in &self.known {
                eprintln!("  {entry}");
            }
        }
        assert!(
            self.unexpected.is_empty(),
            "{test}: 증분 scene이 새 변환과 다름 {:?}",
            self.unexpected
        );
    }
}

/// command가 Fragment를 Frame으로 바꾸는지(ADR-0155 Consequences의 남은 차이 범주).
fn converts_fragment(command: &Command) -> bool {
    matches!(command, Command::ConvertFragmentToFrame(_))
}

/// 증분 layout 상자가 전체 계산과 달라진 첫 단계를 seed마다 범주(그 단계의 command 종류)별로 모읍니다. scene 변환
/// 시험은 같은 layout 결과로 비교하므로 실패로 보지 않고 알립니다(문서 → layout 갱신의 몫, ADR-0155).
#[derive(Default)]
struct LayoutDivergences(BTreeMap<String, Vec<(String, Vec<StableId>)>>);

impl LayoutDivergences {
    fn note(&mut self, category: String, context: String, nodes: Vec<StableId>) {
        self.0.entry(category).or_default().push((context, nodes));
    }

    fn report(&self, test: &str) {
        for (category, seen) in &self.0 {
            eprintln!(
                "{test}: 증분 layout 상자가 전체 계산과 다름 — {category} {}건",
                seen.len()
            );
            for (context, nodes) in seen {
                eprintln!("  {context}: node {nodes:?}");
            }
        }
    }
}

/// command 하나의 범주 이름(`None`은 Variant 전환).
fn category(command: Option<&Command>) -> String {
    command.map_or_else(|| "VariantSwitch".into(), |c| format!("{:?}", c.kind()))
}

/// 무작위 편집 시험 seed 하나: 활성 세트 `set`의 문서에 command 하나씩 160단계를 적용하고 매번 증분 결과를 같은
/// layout 결과로 처음부터 변환한 결과와 비교합니다. `placement`이면 배치 판정 입력([`random_placement_command`])도
/// 섞고, 세트를 바꾼 단계가 전체 다시 변환을 탔는지 확인합니다. `placement`가 아니면 난수 순서가 예전 시험과 같습니다.
fn run_random_edits(
    library: &ComponentLibrary,
    component: ComponentRef,
    set: &str,
    seed: u64,
    placement: bool,
    divergences: &mut LayoutDivergences,
    scene_divergences: &mut SceneDivergences,
) {
    let mut rng = Rng(seed.wrapping_mul(0x5851_f42d_4c95_7f2d) ^ 0x1234);
    let mut session = Session::with_set(component, library, set);
    let mut next_id = 1_000u64;
    let mut applied = 0;
    let mut diverged = false;
    let mut scene_diverged = false;
    let mut converted = false;
    for step in 0..160u64 {
        let command = if placement && rng.below(3) == 0 {
            Some(random_placement_command(&mut rng, session.state.model()))
        } else {
            random_command(
                &mut rng,
                session.state.model(),
                &mut next_id,
                &mut session.variant,
            )
        };
        let context = format!("{set} seed {seed} step {step}");
        if std::env::var("SCENE_EDIT_TRACE").is_ok() {
            eprintln!("{context}: {command:?}");
        }
        let set_before = session.state.model().style_defaults().to_owned();
        let (changes, extra) = match &command {
            Some(command) => match run(&mut session.state, command.clone(), step) {
                Some(changes) => (changes, Vec::new()),
                None => continue,
            },
            None => {
                // Variant 전환(replay runner와 같은 기록): 표시 patch가 바뀐 node의 subtree 무효화.
                let mut recorder = ChangeRecorder::new();
                let mut extra = Vec::new();
                for (path, _) in session.variant.property_patches() {
                    recorder.node_property(
                        path.root(),
                        node_keys::VISIBLE,
                        InvalidationSet::GEOMETRY_AND_PAINT,
                    );
                    extra.push(SceneInvalidation::Subtree { node: path.root() });
                }
                (recorder.finish(session.state.revision()), extra)
            }
        };
        let stale = session.edit(&changes, extra, library, &context);
        converted |= command.as_ref().is_some_and(converts_fragment);
        if session.state.model().style_defaults() != set_before {
            // 세트를 바꾸면 명시하지 않은 모든 node의 배치 입력이 바뀝니다(layout 전체 재계산 뒤 전체 다시 변환).
            assert!(
                session.built.last_edit_stats().full,
                "{context}: 세트 전환이 전체 다시 변환을 타지 않음"
            );
        }
        if session.scene_differs && !scene_diverged {
            scene_diverged = true;
            scene_divergences.note(converted, &category(command.as_ref()), context.clone());
        }
        if !stale.is_empty() && !diverged {
            diverged = true;
            divergences.note(category(command.as_ref()), context, stale);
        }
        applied += 1;
    }
    assert!(
        applied > 60,
        "{set} seed {seed}: 적용한 편집이 너무 적습니다({applied})"
    );
}

#[test]
fn random_edits_keep_incremental_scene_equal_to_a_full_conversion() {
    let (library, component) = library();
    let mut divergences = LayoutDivergences::default();
    let mut scene = SceneDivergences::default();
    for seed in seeds_or((0..48).collect()) {
        run_random_edits(
            &library,
            component,
            "css",
            seed,
            false,
            &mut divergences,
            &mut scene,
        );
    }
    divergences.report("random_edits");
    scene.check("random_edits");
}

#[test]
fn random_placement_edits_keep_incremental_scene_equal_to_a_full_conversion() {
    // 배치 판정(ADR-0154 결정 1)의 입력을 섞습니다: 기본값 세트 전환(사용자 세트 포함), position relative·static·
    // absolute 명시, inset 명시, Fragment를 둔 컨테이너의 display. 시작 세트마다(css·react-native·position 기본이
    // absolute인 사용자 세트) 돌립니다.
    let (library, component) = library();
    let mut divergences = LayoutDivergences::default();
    let mut scene = SceneDivergences::default();
    for set in SETS {
        for seed in seeds_or((0..16).collect()) {
            run_random_edits(
                &library,
                component,
                set,
                seed,
                true,
                &mut divergences,
                &mut scene,
            );
        }
    }
    divergences.report("random_placement_edits");
    scene.check("random_placement_edits");
}

/// 흐름 컨테이너 longhand(`name`) 하나를 무작위 Frame에 `values` 중 하나로 바꾸는 command.
fn random_flow_layout(
    rng: &mut Rng,
    model: &DocumentModel,
    name: &str,
    values: &[&str],
) -> Command {
    let frames: Vec<StableId> = model
        .columns()
        .iter_live()
        .filter_map(|h| model.stable_id(h))
        .filter(|id| matches!(model.payload(*id), Some(NodePayload::Frame(_))))
        .collect();
    let longhand = LayoutLonghand::from_name(name).unwrap();
    let node = rng.pick(&frames);
    let value = longhand.parse(values[rng.below(values.len())]).unwrap();
    Command::SetLayoutProperty(SetLayoutProperty {
        node,
        longhand,
        value,
    })
}

/// `SCENE_EDIT_SEEDS=lo..hi`가 있으면 그 범위, 없으면 `default`.
fn seeds_or(default: Vec<u64>) -> Vec<u64> {
    match std::env::var("SCENE_EDIT_SEEDS") {
        Ok(range) => {
            let (lo, hi) = range.split_once("..").expect("SCENE_EDIT_SEEDS=lo..hi");
            (lo.parse().unwrap()..hi.parse().unwrap()).collect()
        }
        Err(_) => default,
    }
}

/// 여러 command transaction과 되돌리기 시험 seed 하나(활성 세트 `set`). `placement`이면 배치 판정 입력
/// ([`random_placement_command`])도 섞습니다. `placement`가 아니면 난수 순서가 예전 시험과 같습니다.
fn run_random_transactions(
    library: &ComponentLibrary,
    component: ComponentRef,
    set: &str,
    seed: u64,
    placement: bool,
    divergences: &mut LayoutDivergences,
    scene_divergences: &mut SceneDivergences,
) {
    let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x7777);
    let mut session = Session::with_set(component, library, set);
    let mut next_id = 1_000u64;
    let mut last_inverse: Option<CommandTransaction> = None;
    let mut applied = 0;
    let mut diverged = false;
    let mut scene_diverged = false;
    let mut converted = false;
    for step in 0..160u64 {
        let undo = last_inverse.is_some() && rng.below(4) == 0;
        let mut tx = if undo {
            last_inverse.take().unwrap()
        } else {
            let mut tx = CommandTransaction::new(
                CommandId::from_stable_id(sid(700_000 + seed * 1000 + step)),
                CommandOrigin::User,
            );
            for _ in 0..1 + rng.below(3) {
                let model = session.state.model();
                let command = match rng.below(if placement { 13 } else { 10 }) {
                    0 => Some(random_flow_layout(
                        &mut rng,
                        model,
                        "flex-wrap",
                        &["wrap", "wrap-reverse", "nowrap"],
                    )),
                    1 => Some(random_flow_layout(
                        &mut rng,
                        model,
                        "flex-direction",
                        &["row-reverse", "column-reverse"],
                    )),
                    10.. => Some(random_placement_command(&mut rng, model)),
                    // `None`은 Variant 전환입니다(change set에 넣지 않아도 scene_edits가 찾음).
                    _ => random_command(&mut rng, model, &mut next_id, &mut session.variant),
                };
                if let Some(command) = command {
                    tx = tx.with_command(session.state.revision(), command);
                }
            }
            tx
        };
        let context = format!("{set} seed {seed} step {step}");
        if std::env::var("SCENE_EDIT_TRACE").is_ok() {
            eprintln!("{context}: {:?}", tx.requests);
        }
        for request in &mut tx.requests {
            *request = CommandRequest::new(session.state.revision(), request.command.clone());
        }
        let label = if undo {
            "Undo".to_string()
        } else if tx.requests.is_empty() {
            category(None)
        } else {
            tx.requests
                .iter()
                .map(|request| category(Some(&request.command)))
                .collect::<Vec<_>>()
                .join("+")
        };
        let set_before = session.state.model().style_defaults().to_owned();
        let converts = tx
            .requests
            .iter()
            .any(|request| converts_fragment(&request.command));
        let changes = if tx.requests.is_empty() {
            ChangeRecorder::new().finish(session.state.revision())
        } else {
            match session.state.execute_transaction(&tx) {
                Ok(outcome) => {
                    last_inverse = Some(outcome.inverse);
                    outcome.changes
                }
                Err(_) => {
                    last_inverse = None;
                    continue;
                }
            }
        };
        // Variant 표시 patch가 생기거나 빠진 node의 subtree도 다시 그립니다.
        let extra = session
            .variant
            .property_patches()
            .map(|(path, _)| path.root())
            .chain(session.built.variant_visible.keys().copied())
            .map(|node| SceneInvalidation::Subtree { node })
            .collect();
        let stale = session.edit(&changes, extra, library, &context);
        // 되돌리기도 Fragment↔Frame 변환을 거꾸로 적용할 수 있어 같은 범주로 봅니다.
        converted |= converts;
        if session.state.model().style_defaults() != set_before {
            assert!(
                session.built.last_edit_stats().full,
                "{context}: 세트 전환이 전체 다시 변환을 타지 않음"
            );
        }
        if session.scene_differs && !scene_diverged {
            scene_diverged = true;
            scene_divergences.note(converted, &label, context.clone());
        }
        if !stale.is_empty() && !diverged {
            diverged = true;
            divergences.note(label, context, stale);
        }
        applied += 1;
    }
    assert!(
        applied > 60,
        "{set} seed {seed}: 적용한 편집이 너무 적습니다({applied})"
    );
}

#[test]
fn random_transactions_and_undo_keep_incremental_scene_equal_to_a_full_conversion() {
    // 실제 change set은 여러 변경을 함께 담습니다(여러 요청 transaction, transaction 되돌리기, 외부 변경 반영). 한
    // transaction에 command 1~3개를 넣고, 가끔 직전 transaction을 되돌립니다. 흐름 줄바꿈·역방향 배치도 넣습니다.
    // 기본 seed에는 고치기 전 코드가 seed 1,500개 중 실패한 5개(481·780·1367·1396·1467)를 넣었습니다. 옮김과 부모
    // 이탈이 한 change set에 있는 드문 경우입니다. `SCENE_EDIT_SEEDS=0..1500`으로 범위를 바꿔 넓게 돌릴 수 있습니다.
    let (library, component) = library();
    let mut divergences = LayoutDivergences::default();
    let mut scene = SceneDivergences::default();
    for seed in seeds_or((0..24).chain([481, 780, 1367, 1396, 1467]).collect()) {
        run_random_transactions(
            &library,
            component,
            "css",
            seed,
            false,
            &mut divergences,
            &mut scene,
        );
    }
    divergences.report("random_transactions");
    scene.check("random_transactions");
}

#[test]
fn random_placement_transactions_and_undo_keep_incremental_scene_equal_to_a_full_conversion() {
    // 여러 command transaction과 되돌리기에 배치 판정 입력(세트 전환과 그 undo, position·inset, Fragment를 둔
    // 컨테이너의 display)을 섞어 시작 세트마다 돌립니다. `SCENE_EDIT_SEEDS`로 범위를 바꿀 수 있습니다.
    let (library, component) = library();
    let mut divergences = LayoutDivergences::default();
    let mut scene = SceneDivergences::default();
    for set in SETS {
        for seed in seeds_or((0..16).collect()) {
            run_random_transactions(
                &library,
                component,
                set,
                seed,
                true,
                &mut divergences,
                &mut scene,
            );
        }
    }
    divergences.report("random_placement_transactions");
    scene.check("random_placement_transactions");
}

/// 자식 `children`개를 가진 자유 배치 Frame 11과 flex Frame 12(자식 `children`개).
fn wide_document(children: u64) -> DocumentModel {
    let (_, component) = library();
    let mut model = world(component);
    for i in 0..children {
        let key = OrderKey::from_bytes(vec![0x80, (i >> 8) as u8, i as u8, 1]).unwrap();
        for (parent, base) in [(11u64, 100_000u64), (12, 200_000)] {
            model
                .insert_node(NodeRecord {
                    id: sid(base + i),
                    parent: Some(sid(parent)),
                    order_key: key.clone(),
                    visible: true,
                    locked: false,
                    display_name: String::new(),
                    payload: rectangle(4., 4.),
                })
                .unwrap();
        }
    }
    model
}

#[test]
fn a_container_property_edit_reevaluates_only_the_container() {
    // P08: 자손이 많은 컨테이너의 transform 변경은 그 node 하나만 다시 평가합니다(자손 입력은 조상 transform을 읽지
    // 않음, world 값은 scene builder가 scope로 전파).
    let (library, _) = library();
    let variant = VariantOverrideSet::new();
    let mut state = DocumentState::new(wide_document(300));
    let mut built =
        document_scene_source(state.model(), sid(10), options(&library, &variant)).unwrap();
    let (mut scene, _) =
        IncrementalScene::build(built.source.clone(), state.revision(), &clock()).unwrap();
    for (step, node) in [11u64, 12, 10].into_iter().enumerate() {
        let changes = run(
            &mut state,
            Command::SetProperty(SetProperty {
                node: sid(node),
                key: stellar_document::frame::keys::TRANSFORM,
                value: PropertyValue::Transform(translate(33., 44.)),
            }),
            step as u64,
        )
        .unwrap();
        let edits = scene_edits(
            state.model(),
            &mut built,
            &changes,
            options(&library, &variant),
        )
        .unwrap();
        assert_eq!(edits.len(), 1, "node {node}");
        assert_eq!(built.last_edit_stats().converted, 1, "node {node}");
        let dirty = SceneDirtySet::from_invalidations(
            &scene_invalidations(state.model(), &changes),
            &built,
        );
        scene
            .update(state.revision(), &edits, &dirty, &clock())
            .unwrap();
        let stale = assert_same(
            &state,
            &built,
            &scene,
            &library,
            &variant,
            &format!("node {node}"),
        );
        assert!(stale.is_empty());
    }
}

#[test]
fn hiding_a_container_by_variant_does_not_reevaluate_free_descendants() {
    // P06: View Variant로 자유 배치 컨테이너를 숨기면 자손 layout 상자는 사라지지만 자손은 상자를 읽지 않으므로 다시
    // 평가하지 않습니다. flex 컨테이너 자식은 상자를 읽으므로 다시 평가합니다.
    let (library, _) = library();
    let state = DocumentState::new(wide_document(200));
    let mut variant = VariantOverrideSet::new();
    let mut built =
        document_scene_source(state.model(), sid(10), options(&library, &variant)).unwrap();
    for node in [11u64, 12] {
        for hidden in [true, false] {
            variant = VariantOverrideSet::new();
            if hidden {
                variant.set_property(
                    PropertyPath::with_keys(sid(node), vec![node_keys::VISIBLE]),
                    TypedValue::Boolean(false),
                );
            }
            let mut recorder = ChangeRecorder::new();
            recorder.node_property(
                sid(node),
                node_keys::VISIBLE,
                InvalidationSet::GEOMETRY_AND_PAINT,
            );
            let changes = recorder.finish(state.revision());
            scene_edits(
                state.model(),
                &mut built,
                &changes,
                options(&library, &variant),
            )
            .unwrap();
            let stats = built.last_edit_stats();
            if node == 11 {
                assert_eq!(stats.converted, 1, "{node} hidden={hidden}");
                assert!(stats.layout_free >= 200, "{stats:?}");
            } else {
                // flex 자식 200개(와 Fragment 아래 자식)는 상자를 읽으므로 다시 평가합니다.
                assert!(stats.converted > 200, "{stats:?}");
            }
            let (scene, _) =
                IncrementalScene::build(built.source.clone(), state.revision(), &clock()).unwrap();
            let stale = assert_same(
                &state,
                &built,
                &scene,
                &library,
                &variant,
                &format!("node {node} hidden={hidden}"),
            );
            assert!(stale.is_empty());
        }
    }
}

#[test]
fn editing_an_instance_owned_slot_node_reexpands_the_instance() {
    // 인스턴스 소유 node(slot 투영)는 인스턴스 펼침으로만 그려집니다. 그 node를 바꾸면 문서 node로 따로 변환하지 않고
    // 바깥 인스턴스를 다시 펼칩니다(전체 변환과 같은 결과).
    use stellar_document::component::definition::ComponentSlotId;
    use stellar_document::component::instance::SlotOverride;
    use stellar_document::component::slot::{ComponentSlot, SlotCardinality};
    let component = ComponentRef::new(sid(500));
    let slot = ComponentSlotId::new(sid(540));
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
        frame(60., 30., 0., 0.),
    ))
    .unwrap();
    tree.insert(node(
        503,
        NodeKind::Frame,
        Some(501),
        0x50,
        frame(20., 10., 30., 10.),
    ))
    .unwrap();
    let mut definition =
        ComponentDefinition::new(sid(500), "카드".to_string(), NodeRef::new(sid(501)));
    definition.add_slot(slot).unwrap();
    let mut library = ComponentLibrary::new();
    library.insert(definition, tree).unwrap();
    library
        .add_slot(
            component,
            ComponentSlot::new(
                slot,
                NodeRef::new(sid(503)),
                [NodeKind::Frame, NodeKind::Shape],
                SlotCardinality::new(0, None).unwrap(),
                Vec::new(),
            ),
        )
        .unwrap();
    let mut model = world(component);
    let mut payload = ComponentInstancePayload::new(component);
    payload.set_slot_override(slot, SlotOverride::new(vec![sid(70)]).unwrap());
    model
        .set_payload(sid(15), NodePayload::ComponentInstance(payload))
        .unwrap();
    model
        .insert_node(record(70, 15, 0x10, rectangle(6., 6.)))
        .unwrap();
    // 소유 node의 Transform modifier는 펼침에서 쓰지 않습니다(문서 node 변환과 결과가 다름).
    let mut stack = ModifierStack::new(sid(70));
    stack.insert(transform_modifier(70, 5.)).unwrap();
    model.set_modifier_stack(stack).unwrap();
    let variant = VariantOverrideSet::new();
    let mut state = DocumentState::new(model);
    let mut built =
        document_scene_source(state.model(), sid(10), options(&library, &variant)).unwrap();
    assert!(
        built.source.get(SceneKey::node(sid(70))).is_some(),
        "slot 투영"
    );
    let (mut scene, _) =
        IncrementalScene::build(built.source.clone(), state.revision(), &clock()).unwrap();
    let changes = run(
        &mut state,
        Command::SetProperty(SetProperty {
            node: sid(70),
            key: stellar_document::payload_metadata::shape_keys::WIDTH,
            value: PropertyValue::NonNegative(FiniteF32::new(9.).unwrap()),
        }),
        1,
    )
    .unwrap();
    let edits = scene_edits(
        state.model(),
        &mut built,
        &changes,
        options(&library, &variant),
    )
    .unwrap();
    let dirty =
        SceneDirtySet::from_invalidations(&scene_invalidations(state.model(), &changes), &built);
    scene
        .update(state.revision(), &edits, &dirty, &clock())
        .unwrap();
    let stale = assert_same(&state, &built, &scene, &library, &variant, "slot node");
    assert!(stale.is_empty());
}

#[test]
fn a_pathless_structure_record_for_a_moved_node_moves_it_in_the_scene() {
    // 외부 변경 반영(snapshot apply)은 부모가 바뀐 node를 떼었다 다시 넣으며 경로 없는 구조 기록만 남깁니다. 이전·새
    // 부모 목록과 View 소속을 함께 고쳐야 전체 변환과 같습니다.
    let (library, component) = library();
    let variant = VariantOverrideSet::new();
    let mut model = world(component);
    let mut built = document_scene_source(&model, sid(10), options(&library, &variant)).unwrap();
    // 30: View 안 다른 Frame으로, 31: View 밖으로, 39: View 밖에서 안으로.
    let mut recorder = ChangeRecorder::new();
    for (node, parent) in [(30u64, 32u64), (31, 21), (39, 11)] {
        let mut record = model.remove_leaf(sid(node)).unwrap();
        record.parent = Some(sid(parent));
        model.insert_node(record).unwrap();
        recorder.structure(sid(node));
    }
    let changes = recorder.finish(stellar_core_types::revision::DocumentRevision(2));
    scene_edits(&model, &mut built, &changes, options(&library, &variant)).unwrap();
    let fresh = document_scene_source(&model, sid(10), options(&library, &variant)).unwrap();
    assert_eq!(built.source, fresh.source);
    assert_eq!(built.skipped, fresh.skipped);
    assert_eq!(built.members, fresh.members);
    assert!(built.source.get(SceneKey::node(sid(31))).is_none());
    assert!(built.source.get(SceneKey::node(sid(39))).is_some());
}

#[test]
fn a_skipped_node_moved_under_a_skipped_parent_loses_its_skip_record() {
    // 전체 변환은 source에 없는 부모 아래 node를 평가하지 않으므로 skip 기록도 없습니다.
    let (library, component) = library();
    let variant = VariantOverrideSet::new();
    let mut state = DocumentState::new(world(component));
    let mut built =
        document_scene_source(state.model(), sid(10), options(&library, &variant)).unwrap();
    let mut step = 0;
    let mut apply = |state: &mut DocumentState, built: &mut DocumentSceneSource, command| {
        step += 1;
        let changes = run(state, command, step).unwrap();
        scene_edits(state.model(), built, &changes, options(&library, &variant)).unwrap();
        let fresh =
            document_scene_source(state.model(), sid(10), options(&library, &variant)).unwrap();
        assert_eq!(built.source, fresh.source, "step {step}");
        assert_eq!(built.skipped, fresh.skipped, "step {step}");
    };
    for node in [32u64, 33] {
        apply(
            &mut state,
            &mut built,
            Command::InsertModifier(InsertModifier {
                node: sid(node),
                entry: transform_modifier(node, 1.),
            }),
        );
    }
    assert_eq!(
        built.skipped.get(&SceneKey::node(sid(33))),
        Some(&SkipReason::UnsupportedModifiers)
    );
    apply(
        &mut state,
        &mut built,
        Command::MoveNode(MoveNode {
            node: sid(33),
            new_parent: sid(32),
            order_key: OrderKey::from_bytes(vec![0x70, 1]).unwrap(),
        }),
    );
    assert!(!built.skipped.contains_key(&SceneKey::node(sid(33))));
}

/// Boolean modifier 항목(host마다 id 하나).
fn boolean_modifier(host: StableId, operands: &[u64]) -> ModifierEntry {
    ModifierEntry {
        id: ModifierId::new(sid(host_modifier(host))),
        order: OrderKey::from_bytes(vec![0x60]).unwrap(),
        kind: ModifierKind::Boolean,
        enabled: true,
        payload: ModifierPayload::Boolean {
            op: BooleanOp::Subtract,
            operands: operands.iter().map(|n| NodeRef::new(sid(*n))).collect(),
        },
    }
}

/// command 하나를 실행하고 scene_edits를 부른 뒤 처음부터 변환한 결과와 비교합니다.
fn apply_and_compare(
    state: &mut DocumentState,
    built: &mut DocumentSceneSource,
    library: &ComponentLibrary,
    variant: &VariantOverrideSet,
    command: Command,
    step: u64,
) -> SceneEditStats {
    let changes = run(state, command.clone(), step).unwrap_or_else(|| panic!("{command:?}"));
    scene_edits(state.model(), built, &changes, options(library, variant)).unwrap();
    let fresh = document_scene_source(state.model(), sid(10), options(library, variant)).unwrap();
    assert_eq!(built.source, fresh.source, "step {step}: source");
    assert_eq!(built.skipped, fresh.skipped, "step {step}: skipped");
    assert_eq!(
        built.operand_hosts, fresh.operand_hosts,
        "step {step}: operand"
    );
    assert_eq!(built.members, fresh.members, "step {step}: members");
    built.last_edit_stats()
}

#[test]
fn a_shared_operand_keeps_the_record_written_by_the_remaining_host() {
    // Frame 32는 geometry가 없는 operand라 그 operand를 읽는 host(30·31)마다 같은 skip 기록을 씁니다. 한 host의
    // Boolean을 지워도 다른 host가 쓴 기록은 남아야 합니다(전체 변환과 같음).
    let (library, component) = library();
    let variant = VariantOverrideSet::new();
    let mut state = DocumentState::new(world(component));
    let mut built =
        document_scene_source(state.model(), sid(10), options(&library, &variant)).unwrap();
    let mut step = 0;
    let mut apply = |state: &mut DocumentState, built: &mut DocumentSceneSource, command| {
        step += 1;
        apply_and_compare(state, built, &library, &variant, command, step);
    };
    for host in [30u64, 31] {
        apply(
            &mut state,
            &mut built,
            Command::InsertModifier(InsertModifier {
                node: sid(host),
                entry: boolean_modifier(sid(host), &[32]),
            }),
        );
    }
    assert_eq!(
        built.skipped.get(&SceneKey::node(sid(32))),
        Some(&SkipReason::UnsupportedModifiers)
    );
    // 기록을 마지막으로 쓴 host(31)와 먼저 쓴 host(30)를 차례로 지웁니다.
    for host in [31u64, 30] {
        apply(
            &mut state,
            &mut built,
            Command::RemoveModifier(RemoveModifier {
                node: sid(host),
                modifier: boolean_modifier(sid(host), &[]).id,
            }),
        );
    }
    assert!(!built.skipped.contains_key(&SceneKey::node(sid(32))));
}

#[test]
fn a_flow_child_that_becomes_a_boolean_operand_leaves_the_flow_layout() {
    // 겹침 검증 재현: 흐름 컨테이너(flex Frame 12)의 자식 34가 다른 host(Rectangle 30)의 Boolean operand가 되면 결과에
    // 흡수되어 상자가 없어야 하고, 뒤 형제(Fragment 13의 35·36, 인스턴스 16)는 앞으로 당겨져야 합니다. 바뀐 node가
    // host뿐이라 증분 layout이 operand 변화를 dirty로 보지 않아 34의 옛 상자와 형제 위치가 남았습니다. operand에서
    // 되돌릴 때도 같습니다.
    let (library, component) = library();
    let variant = VariantOverrideSet::new();
    let mut state = DocumentState::new(world(component));
    let mut built =
        document_scene_source(state.model(), sid(10), options(&library, &variant)).unwrap();
    let flow = [33u64, 34, 35, 36, 16];
    let commands = [
        Command::InsertModifier(InsertModifier {
            node: sid(30),
            entry: boolean_modifier(sid(30), &[34]),
        }),
        Command::RemoveModifier(RemoveModifier {
            node: sid(30),
            modifier: boolean_modifier(sid(30), &[]).id,
        }),
    ];
    for (step, command) in commands.into_iter().enumerate() {
        apply_and_compare(
            &mut state,
            &mut built,
            &library,
            &variant,
            command,
            step as u64,
        );
        let fresh =
            document_scene_source(state.model(), sid(10), options(&library, &variant)).unwrap();
        for n in flow {
            assert_eq!(
                built.layout().layout_box(sid(n)),
                fresh.layout().layout_box(sid(n)),
                "step {step}: node {n} 상자"
            );
        }
    }
}

#[test]
fn nodes_moved_out_of_a_hidden_frame_are_laid_out_incrementally() {
    // 겹침 검증 재현: position 기본이 absolute인 사용자 세트에서 숨긴 Frame 14 아래 Fragment를 Frame으로 바꾼 뒤(한 번도
    // 배치되지 않음) 흐름 Frame 12로 옮기며 `flex-wrap`을 바꾸면, 증분 layout이 relayout root를 찾지 못해 전체 layout으로
    // 대신했습니다(X.7.6, debug는 panic). css 세트에서는 숨긴 subtree를 거쳐 옛 배치가 남은 인스턴스를 다른 absolute
    // Frame으로 옮길 때 같은 panic이 났습니다(ADR-0155에 적힌 seed 2683 등). 증분 layout 상자가 전체 계산과 같아야 합니다.
    let (library, component) = library();
    let wrap = LayoutLonghand::from_name("flex-wrap").unwrap();
    let cases: [(&str, Vec<Vec<Command>>); 2] = [
        (
            ABSOLUTE_SET,
            vec![
                vec![Command::InsertNode(InsertNode::single(record(
                    1001,
                    14,
                    0xc2,
                    NodePayload::Fragment(FragmentPayload),
                )))],
                vec![Command::ConvertFragmentToFrame(
                    stellar_commands::convert::ConvertFragmentToFrame { node: sid(1001) },
                )],
                vec![
                    move_to(1001, 12),
                    Command::SetLayoutProperty(SetLayoutProperty {
                        node: sid(1001),
                        longhand: wrap,
                        value: wrap.parse("wrap").unwrap(),
                    }),
                ],
            ],
        ),
        (
            "css",
            vec![
                vec![Command::InsertNode(InsertNode::single(record(
                    1006,
                    14,
                    0xfa,
                    frame(48., 20., 28., 28.),
                )))],
                vec![Command::InsertNode(InsertNode::single(record(
                    1008,
                    10,
                    0x45,
                    frame(33., 20., 13., 13.),
                )))],
                vec![move_to(15, 1006)],
                vec![
                    move_to(15, 1008),
                    Command::SetLayoutProperty(SetLayoutProperty {
                        node: sid(15),
                        longhand: LayoutLonghand::from_name("width").unwrap(),
                        value: LayoutLonghand::from_name("width")
                            .unwrap()
                            .parse("52px")
                            .unwrap(),
                    }),
                ],
            ],
        ),
    ];
    for (set, steps) in cases {
        let mut session = Session::with_set(component, &library, set);
        for (step, commands) in steps.into_iter().enumerate() {
            let context = format!("{set} step {step}");
            let changes = run_all(&mut session.state, commands, step as u64)
                .unwrap_or_else(|| panic!("{context}"));
            let stale = session.edit(&changes, Vec::new(), &library, &context);
            assert!(
                stale.is_empty(),
                "{context}: 증분 layout 상자가 다름 {stale:?}"
            );
        }
    }
}

#[test]
fn a_skipped_node_moved_out_of_the_view_by_a_pathless_record_loses_its_skip_record() {
    // 외부 변경 반영은 node를 떼었다 다시 넣으며 경로 없는 구조 기록만 남깁니다. skip된 node(source에 없음)를 View
    // 밖으로 옮기면 그 node의 skip 기록도 지워야 합니다(Boolean host면 operand 기록도).
    let (library, component) = library();
    let variant = VariantOverrideSet::new();
    let mut model = world(component);
    let mut stack = ModifierStack::new(sid(33));
    stack.insert(transform_modifier(33, 1.)).unwrap();
    model.set_modifier_stack(stack).unwrap();
    // 30은 Frame 32를 읽는 Boolean host이고 Frame 21(View 4)로 옮깁니다.
    let mut stack = ModifierStack::new(sid(30));
    stack.insert(boolean_modifier(sid(30), &[32])).unwrap();
    model.set_modifier_stack(stack).unwrap();
    let mut built = document_scene_source(&model, sid(10), options(&library, &variant)).unwrap();
    assert_eq!(
        built.skipped.get(&SceneKey::node(sid(33))),
        Some(&SkipReason::UnsupportedModifiers)
    );
    assert_eq!(
        built.skipped.get(&SceneKey::node(sid(32))),
        Some(&SkipReason::UnsupportedModifiers)
    );
    let mut recorder = ChangeRecorder::new();
    for node in [33u64, 30] {
        let mut record = model.remove_leaf(sid(node)).unwrap();
        record.parent = Some(sid(21));
        model.insert_node(record).unwrap();
        recorder.structure(sid(node));
    }
    let changes = recorder.finish(stellar_core_types::revision::DocumentRevision(2));
    scene_edits(&model, &mut built, &changes, options(&library, &variant)).unwrap();
    let fresh = document_scene_source(&model, sid(10), options(&library, &variant)).unwrap();
    assert_eq!(built.source, fresh.source);
    assert_eq!(built.members, fresh.members);
    assert_eq!(built.operand_hosts, fresh.operand_hosts);
    assert_eq!(built.skipped, fresh.skipped);
    assert!(built.skipped.is_empty(), "{:?}", built.skipped);
}

#[test]
fn container_modifier_and_child_edits_do_not_reconvert_the_other_children() {
    // P08: 자식이 많은 컨테이너의 modifier 편집과 자식 하나 삽입·삭제·이동은 자식의 배치 규칙을 바꾸지 않으므로 바뀐
    // node만 다시 변환합니다(자식 수와 무관).
    let (library, _) = library();
    let variant = VariantOverrideSet::new();
    let mut state = DocumentState::new(wide_document(300));
    let mut built =
        document_scene_source(state.model(), sid(10), options(&library, &variant)).unwrap();
    let opacity = |node: u64| ModifierEntry {
        id: ModifierId::new(sid(node + 30_000)),
        order: OrderKey::from_bytes(vec![0x30]).unwrap(),
        kind: ModifierKind::Opacity,
        enabled: true,
        payload: ModifierPayload::Opacity {
            value: FiniteF32::new(0.5).unwrap(),
        },
    };
    let mut step = 0;
    let mut apply = |state: &mut DocumentState, built: &mut DocumentSceneSource, command| {
        step += 1;
        apply_and_compare(state, built, &library, &variant, command, step)
    };
    for node in [11u64, 12] {
        let stats = apply(
            &mut state,
            &mut built,
            Command::InsertModifier(InsertModifier {
                node: sid(node),
                entry: opacity(node),
            }),
        );
        assert_eq!(stats.converted, 1, "insert opacity on {node}: {stats:?}");
        let stats = apply(
            &mut state,
            &mut built,
            Command::SetModifierProperty(SetModifierProperty {
                node: sid(node),
                modifier: opacity(node).id,
                key: modifier_keys::OPACITY_VALUE,
                value: PropertyValue::UnitInterval(FiniteF32::new(0.25).unwrap()),
            }),
        );
        assert_eq!(stats.converted, 1, "set opacity on {node}: {stats:?}");
        let stats = apply(
            &mut state,
            &mut built,
            Command::RemoveModifier(RemoveModifier {
                node: sid(node),
                modifier: opacity(node).id,
            }),
        );
        assert_eq!(stats.converted, 1, "remove opacity on {node}: {stats:?}");
    }
    // 자유 배치 Frame 11에 자식 하나 삽입·이동·삭제: 바뀐 node와 부모만 다시 변환합니다.
    let stats = apply(
        &mut state,
        &mut built,
        Command::InsertNode(InsertNode::single(record(
            900_001,
            11,
            0x05,
            rectangle(3., 3.),
        ))),
    );
    assert_eq!(stats.converted, 2, "insert: {stats:?}");
    let stats = apply(
        &mut state,
        &mut built,
        Command::MoveNode(MoveNode {
            node: sid(900_001),
            new_parent: sid(11),
            order_key: OrderKey::from_bytes(vec![0xf0, 1]).unwrap(),
        }),
    );
    assert_eq!(stats.converted, 2, "move: {stats:?}");
    let stats = apply(
        &mut state,
        &mut built,
        Command::DeleteSubtree(DeleteSubtree { root: sid(900_001) }),
    );
    assert_eq!(stats.converted, 1, "delete: {stats:?}");
}

#[test]
fn a_pathless_record_that_changes_a_container_display_reconverts_its_children() {
    // 외부 변경 반영은 layout record 변경도 경로 없이 기록합니다. 자식의 배치 규칙(흐름 여부)이 바뀌었으면 자식을 다시
    // 변환해야 전체 변환과 같습니다. 자유 배치 Frame 11을 flex로, flex Frame 12를 block으로 바꿉니다.
    let (library, component) = library();
    let variant = VariantOverrideSet::new();
    let mut model = world(component);
    let mut built = document_scene_source(&model, sid(10), options(&library, &variant)).unwrap();
    let display = LayoutLonghand::from_name("display").unwrap();
    let mut recorder = ChangeRecorder::new();
    for (node, value) in [(11u64, "flex"), (12, "block")] {
        let mut record = stellar_document::layout_record::LayoutRecord::new(sid(node));
        record.set(display, display.parse(value).unwrap()).unwrap();
        model.set_layout_record(record).unwrap();
        recorder.structure(sid(node));
    }
    let changes = recorder.finish(stellar_core_types::revision::DocumentRevision(2));
    scene_edits(&model, &mut built, &changes, options(&library, &variant)).unwrap();
    let expected = convert_with_layout(
        &model,
        sid(10),
        options(&library, &variant),
        built.layout.clone(),
        tree_index(&model, sid(10)),
        variant_visibility(Some(&variant)),
        HashMap::new(),
    )
    .unwrap();
    assert_eq!(built.source, expected.source);
    assert_eq!(built.skipped, expected.skipped);
    assert!(built.last_edit_stats().converted > 2);
}

/// 여러 command를 한 transaction으로 실행합니다(change set 하나).
fn run_all(state: &mut DocumentState, commands: Vec<Command>, n: u64) -> Option<ChangeSet> {
    let mut tx = CommandTransaction::new(
        CommandId::from_stable_id(sid(90_000 + n)),
        CommandOrigin::User,
    );
    for command in commands {
        tx = tx.with_command(state.revision(), command);
    }
    state
        .execute_transaction(&tx)
        .ok()
        .map(|outcome| outcome.changes)
}

/// command 여러 개를 한 change set으로 실행하고 scene_edits를 부른 뒤 처음부터 변환한 결과와 비교합니다.
fn apply_all_and_compare(
    state: &mut DocumentState,
    built: &mut DocumentSceneSource,
    library: &ComponentLibrary,
    variant: &VariantOverrideSet,
    commands: Vec<Command>,
    context: &str,
) {
    let changes =
        run_all(state, commands.clone(), 500).unwrap_or_else(|| panic!("{context}: {commands:?}"));
    scene_edits(state.model(), built, &changes, options(library, variant))
        .unwrap_or_else(|e| panic!("{context}: {e}"));
    let fresh = document_scene_source(state.model(), sid(10), options(library, variant)).unwrap();
    assert_eq!(built.source, fresh.source, "{context}: source");
    assert_eq!(built.skipped, fresh.skipped, "{context}: skipped");
    assert_eq!(
        built.operand_hosts, fresh.operand_hosts,
        "{context}: operand"
    );
    assert_eq!(built.members, fresh.members, "{context}: members");
}

fn move_to(node: u64, parent: u64) -> Command {
    Command::MoveNode(MoveNode {
        node: sid(node),
        new_parent: sid(parent),
        order_key: OrderKey::from_bytes(vec![0x70, 1]).unwrap(),
    })
}

fn insert_transform(node: u64) -> Command {
    Command::InsertModifier(InsertModifier {
        node: sid(node),
        entry: transform_modifier(node, 1.),
    })
}

#[test]
fn a_container_moved_out_of_a_parent_that_leaves_the_source_keeps_its_children() {
    // 한 change set에서 자식이 있는 컨테이너를 부모 밖으로 옮기고 이전 부모가 source에서 빠지면(Frame의 Transform
    // modifier, Boolean operand화), 이전 부모의 source subtree를 지울 때 다른 자리에 남는 컨테이너와 그 자손은 지우지
    // 않아야 합니다. command 순서와 무관합니다.
    let (library, component) = library();
    let variant = VariantOverrideSet::new();
    let cases: Vec<(&str, Vec<Command>, Vec<Command>)> = vec![
        // Frame 32(자식 38)를 root로, 이전 부모 11은 Transform modifier로 빠짐.
        (
            "frame child",
            vec![],
            vec![insert_transform(11), move_to(32, 10)],
        ),
        (
            "frame child, move first",
            vec![],
            vec![move_to(32, 10), insert_transform(11)],
        ),
        // 다른 컨테이너(flex 12) 아래로.
        (
            "frame child into flex",
            vec![],
            vec![insert_transform(11), move_to(32, 12)],
        ),
        // Fragment 13(자식 35·36)을 자유 배치 Frame 11 아래에 두었다가 root로, 이전 부모 11이 빠짐. 자유 배치에서
        // 자유 배치로 옮기므로 Fragment의 자식은 다시 변환하지 않습니다.
        (
            "fragment child",
            vec![move_to(13, 11)],
            vec![insert_transform(11), move_to(13, 10)],
        ),
        // 이전 부모 11이 Boolean operand가 되어 빠짐(host 34).
        (
            "parent becomes an operand",
            vec![],
            vec![
                Command::InsertModifier(InsertModifier {
                    node: sid(34),
                    entry: boolean_modifier(sid(34), &[11]),
                }),
                move_to(32, 10),
            ],
        ),
    ];
    for (context, setup, commands) in cases {
        let mut state = DocumentState::new(world(component));
        let mut built =
            document_scene_source(state.model(), sid(10), options(&library, &variant)).unwrap();
        for (step, command) in setup.into_iter().enumerate() {
            apply_and_compare(
                &mut state,
                &mut built,
                &library,
                &variant,
                command,
                step as u64,
            );
        }
        apply_all_and_compare(
            &mut state, &mut built, &library, &variant, commands, context,
        );
    }
}

#[test]
fn a_skipped_node_moved_under_a_subtree_that_changes_in_the_same_change_set_loses_its_record() {
    // skip된 node(source에 없고 자기 skip 기록이 있음)를 같은 change set에서 source를 드나드는 subtree 아래로 옮기면,
    // 새 자리에서 평가되지 않는 그 node의 이전 기록을 지워야 합니다(전체 변환은 그 node를 보지 않음).
    let (library, component) = library();
    let variant = VariantOverrideSet::new();
    let cases: Vec<(&str, Vec<Command>, Vec<Command>)> = vec![
        // 33(skip)을 32 아래로, 같은 change set에서 조상 11이 Transform modifier로 빠짐.
        (
            "ancestor leaves",
            vec![insert_transform(33)],
            vec![insert_transform(11), move_to(33, 32)],
        ),
        // 32·33이 skip, 33을 32 아래로, 조상 11이 Boolean operand가 되어 빠짐(host 34).
        (
            "ancestor becomes an operand",
            vec![insert_transform(32), insert_transform(33)],
            vec![
                Command::InsertModifier(InsertModifier {
                    node: sid(34),
                    entry: boolean_modifier(sid(34), &[11]),
                }),
                move_to(33, 32),
            ],
        ),
        // 11·32·33이 skip, 33을 32 아래로, 같은 change set에서 11이 다시 들어옴(32는 여전히 skip).
        (
            "ancestor enters",
            vec![
                insert_transform(11),
                insert_transform(32),
                insert_transform(33),
            ],
            vec![
                Command::RemoveModifier(RemoveModifier {
                    node: sid(11),
                    modifier: transform_modifier(11, 1.).id,
                }),
                move_to(33, 32),
            ],
        ),
    ];
    for (context, setup, commands) in cases {
        let mut state = DocumentState::new(world(component));
        let mut built =
            document_scene_source(state.model(), sid(10), options(&library, &variant)).unwrap();
        for (step, command) in setup.into_iter().enumerate() {
            apply_and_compare(
                &mut state,
                &mut built,
                &library,
                &variant,
                command,
                step as u64,
            );
        }
        assert_eq!(
            built.skipped.get(&SceneKey::node(sid(33))),
            Some(&SkipReason::UnsupportedModifiers),
            "{context}"
        );
        apply_all_and_compare(
            &mut state, &mut built, &library, &variant, commands, context,
        );
        assert!(
            !built.skipped.contains_key(&SceneKey::node(sid(33))),
            "{context}: {:?}",
            built.skipped
        );
    }
}

/// change set 하나를 증분 반영하고, 같은 layout 결과로 다시 변환한 결과([`Session::edit`])뿐 아니라 새로 만든
/// `document_scene_source`(layout 포함)와도 같은지 봅니다.
fn edit_strictly(
    session: &mut Session,
    changes: &ChangeSet,
    library: &ComponentLibrary,
    context: &str,
) {
    let stale = session.edit(changes, Vec::new(), library, context);
    assert!(
        stale.is_empty(),
        "{context}: 증분 layout 상자가 다름 {stale:?}"
    );
    let fresh = document_scene_source(
        session.state.model(),
        sid(10),
        options(library, &session.variant),
    )
    .unwrap();
    assert_eq!(
        session.built.source, fresh.source,
        "{context}: 새 변환과 다름"
    );
}

/// 교차 검토 재현(ADR-0155 교차 검토 개정): Fragment를 숨긴 Frame 아래로 옮기면 그 아래 상자 자식(Frame 35·Rectangle 36)의 옛
/// 상자가 남아, 그 안 operand를 읽는 보이는 Boolean host가 전체 변환과 달랐습니다(react-native 세트, 기준 커밋에도
/// 있음). 옮긴 Fragment의 옛 상자 host도 다시 펼쳐야 합니다.
#[test]
fn a_fragment_moved_under_a_hidden_frame_drops_the_boxes_below_it() {
    let (library, component) = library();
    for set in SETS {
        let mut session = Session::with_set(component, &library, set);
        let steps: Vec<Vec<Command>> = vec![
            vec![Command::InsertNode(InsertNode::single(record(
                40,
                35,
                0x10,
                rectangle(4., 4.),
            )))],
            vec![Command::InsertModifier(InsertModifier {
                node: sid(30),
                entry: boolean_modifier(sid(30), &[40]),
            })],
            vec![move_to(13, 14)],
        ];
        for (step, commands) in steps.into_iter().enumerate() {
            let context = format!("{set} step {step}");
            let changes = run_all(&mut session.state, commands, step as u64)
                .unwrap_or_else(|| panic!("{context}"));
            edit_strictly(&mut session, &changes, &library, &context);
        }
    }
}

/// 교차 검토 재현(ADR-0155 교차 검토 개정, css seed 2437 step 128을 줄인 것): 중첩 Fragment 안의 Fragment를 grid root로 옮기면
/// 증분 layout이 root grid 배치를 반영하지 않아 보이는 node 위치가 전체 변환과 달랐습니다(기준 커밋에도 있음).
#[test]
fn a_fragment_moved_out_of_a_nested_fragment_into_a_grid_root_is_laid_out_like_a_full_conversion() {
    let (library, component) = library();
    let display = LayoutLonghand::from_name("display").unwrap();
    for set in SETS {
        let mut session = Session::with_set(component, &library, set);
        let steps: Vec<Vec<Command>> = vec![
            vec![Command::InsertNode(InsertNode::single(NodeRecord {
                order_key: OrderKey::from_bytes(vec![185, 1]).unwrap(),
                ..record(1005, 33, 0x10, NodePayload::Fragment(FragmentPayload))
            }))],
            vec![move_to(13, 1005)],
            vec![Command::SetLayoutProperty(SetLayoutProperty {
                node: sid(10),
                longhand: display,
                value: display.parse("grid").unwrap(),
            })],
            vec![move_to(13, 10)],
        ];
        for (step, commands) in steps.into_iter().enumerate() {
            let context = format!("{set} step {step}");
            let changes = run_all(&mut session.state, commands, step as u64)
                .unwrap_or_else(|| panic!("{context}"));
            edit_strictly(&mut session, &changes, &library, &context);
        }
    }
}

/// 증분 변환은 처음 변환과 같은 정의 집합을 받아야 합니다(ADR-0155 교차 검토 개정). change set은 문서 변경만 담아 정의만 바뀐
/// 편집을 반영하지 못하므로, debug build는 다른 정의 집합으로 부르면 멈춥니다(정의 집합이 바뀌면 처음부터 변환).
#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "정의 집합이 바뀌었습니다")]
fn incremental_edits_with_another_component_library_are_refused_in_debug() {
    let (library, component) = library();
    let mut session = Session::with_set(component, &library, "css");
    let changes = run_all(&mut session.state, vec![move_to(30, 12)], 1).unwrap();
    let other = ComponentLibrary::new();
    let variant = VariantOverrideSet::new();
    let _ = scene_edits(
        session.state.model(),
        &mut session.built,
        &changes,
        options(&other, &variant),
    );
}
