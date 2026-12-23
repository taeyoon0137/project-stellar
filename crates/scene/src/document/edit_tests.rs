//! scene_edits 증분 결과가 전체 변환과 같은지 (ADR-0155 결정 2·3·4).

use super::*;
use crate::dirty::SceneDirtySet;
use crate::incremental::IncrementalScene;
use stellar_commands::change::ChangeRecorder;
use stellar_commands::command::Command;
use stellar_commands::id::{CommandId, CommandOrigin};
use stellar_commands::kind::CommandKind;
use stellar_commands::modifier_ops::{InsertModifier, RemoveModifier, SetModifierProperty};
use stellar_commands::node_ops::{DeleteSubtree, InsertNode, MoveNode};
use stellar_commands::property::{PropertyValue, SetProperty};
use stellar_commands::state::DocumentState;
use stellar_commands::style_defaults::SetLayoutProperty;
use stellar_commands::transaction::CommandTransaction;
use stellar_core_types::clock::ManualClock;
use stellar_core_types::color::{Color, ColorSpace};
use stellar_core_types::property::PropertyPath;
use stellar_core_types::reference::{ComponentRef, NodeRef};
use stellar_core_types::value::FiniteF32;
use stellar_document::component::definition::{
    ComponentDefinition, ComponentSlotId, DefinitionNode, DefinitionTree,
};
use stellar_document::component::instance::{ComponentInstancePayload, SlotOverride};
use stellar_document::component::slot::{ComponentSlot, SlotCardinality};
use stellar_document::definitions::{DocumentDefinition, PageDefinition, ViewDefinition};
use stellar_document::fragment::FragmentPayload;
use stellar_document::frame::FramePayload;
use stellar_document::layout_record::LayoutLonghand;
use stellar_document::modifier::{ModifierEntry, ModifierId};
use stellar_document::modifier_metadata::keys as modifier_keys;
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
    let slot = ComponentSlotId::new(sid(504));
    let mut definition =
        ComponentDefinition::new(sid(500), "버튼".to_string(), NodeRef::new(sid(501)));
    definition.add_slot(slot).unwrap();
    let mut library = ComponentLibrary::new();
    library.insert(definition, tree).unwrap();
    let host = NodeRef::new(sid(503));
    library
        .add_slot(
            component,
            ComponentSlot::new(
                slot,
                host,
                [NodeKind::Shape],
                SlotCardinality::unbounded(),
                Vec::new(),
            ),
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

/// 시험 하나의 문서와 증분 scene.
struct Session {
    state: DocumentState,
    variant: VariantOverrideSet,
    built: DocumentSceneSource,
    scene: IncrementalScene,
    /// Fragment를 Frame으로 바꾼 적이 있는지. 그 뒤에는 증분 layout이 전체 계산과 다를 수 있습니다(남은 차이, ADR-0155
    /// Consequences).
    converted: bool,
}

impl Session {
    fn new(component: ComponentRef, library: &ComponentLibrary) -> Session {
        Session::of(world(component), library)
    }

    fn of(model: DocumentModel, library: &ComponentLibrary) -> Session {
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
            converted: false,
        }
    }

    /// `commands`를 한 transaction으로 실행하고 증분 갱신합니다. 되돌리는 command 목록을 돌려주고, 거부되면 `None`입니다.
    /// 목록이 비면 Variant 전환만 반영합니다.
    fn run(
        &mut self,
        commands: Vec<Command>,
        n: u64,
        library: &ComponentLibrary,
        context: &str,
    ) -> Option<Vec<Command>> {
        let converts = commands
            .iter()
            .any(|command| matches!(command, Command::ConvertFragmentToFrame(_)));
        let (changes, inverse) = if commands.is_empty() {
            let changes = ChangeRecorder::new().finish(self.state.revision());
            (changes, Vec::new())
        } else {
            let id = CommandId::from_stable_id(sid(700_000 + n));
            let mut tx = CommandTransaction::new(id, CommandOrigin::User);
            for command in commands {
                tx = tx.with_command(self.state.revision(), command);
            }
            let outcome = self.state.execute_transaction(&tx).ok()?;
            let inverse = outcome.inverse.requests.into_iter().map(|r| r.command);
            (outcome.changes, inverse.collect())
        };
        self.converted |= converts;
        self.update(&changes, library, context);
        Some(inverse)
    }

    /// change set 하나로 scene을 증분 갱신합니다.
    fn update(&mut self, changes: &ChangeSet, library: &ComponentLibrary, context: &str) {
        let mut invalidations = scene_invalidations(self.state.model(), changes);
        // Variant 표시 patch가 생기거나 빠진 node의 subtree도 다시 그립니다.
        invalidations.extend(
            self.variant
                .property_patches()
                .map(|(path, _)| path.root())
                .chain(self.built.variant_visible.keys().copied())
                .map(|node| SceneInvalidation::Subtree { node }),
        );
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
    }

    /// 증분 결과가 같은 layout 결과로 처음부터 변환·build한 결과와 같고, layout까지 새로 계산한 변환과도 같은지
    /// 확인합니다.
    fn check(&self, library: &ComponentLibrary, context: &str) {
        let (built, model) = (&self.built, self.state.model());
        let variant = &self.variant;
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
            IncrementalScene::build(expected.source, self.state.revision(), &clock()).unwrap();
        assert_eq!(
            self.scene.snapshot().semantic_hash(),
            full.snapshot().semantic_hash(),
            "{context}: semantic hash"
        );
        if !self.converted {
            let fresh = document_scene_source(model, sid(10), options(library, variant)).unwrap();
            assert!(
                built.source == fresh.source,
                "{context}: 증분 scene이 새 변환과 다름"
            );
        }
    }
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

/// 무작위 transaction(command 1~3개)과 되돌리기를 `steps`번 적용하며 전체 변환과 비교합니다. 적용한
/// command 종류를 `kinds`에 모으고 적용한 편집 수를 돌려줍니다.
fn run_random_transactions(
    library: &ComponentLibrary,
    component: ComponentRef,
    seed: u64,
    steps: u64,
    kinds: &mut BTreeSet<CommandKind>,
) -> usize {
    let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x7777);
    let mut session = Session::new(component, library);
    let mut next_id = 1_000u64;
    let mut last_inverse: Option<Vec<Command>> = None;
    let mut applied = 0;
    for step in 0..steps {
        let undo = last_inverse.is_some() && rng.below(4) == 0;
        let variant = session.variant.clone();
        let commands = if undo {
            last_inverse.take().unwrap()
        } else {
            let mut commands = Vec::new();
            for _ in 0..1 + rng.below(3) {
                let model = session.state.model();
                commands.extend(match rng.below(10) {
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
                    // `None`은 Variant 전환입니다(change set에 넣지 않아도 scene_edits가 찾음).
                    _ => random_command(&mut rng, model, &mut next_id, &mut session.variant),
                });
            }
            commands
        };
        let context = format!("seed {seed} step {step}: {commands:?}");
        let empty = commands.is_empty();
        let step_kinds: Vec<CommandKind> = commands.iter().map(Command::kind).collect();
        let inverse = session.run(commands, step, library, &context);
        if inverse.is_some() {
            applied += 1;
            if !undo {
                kinds.extend(step_kinds);
            }
            // 한 번 생긴 차이는 이어지므로 되돌린 뒤와 네 단계마다 비교합니다.
            if undo || step % 4 == 3 {
                session.check(library, &context);
            }
        } else {
            // 거부된 단계는 scene을 갱신하지 않으므로 Variant 전환도 되돌립니다.
            session.variant = variant;
        }
        if !empty {
            last_inverse = inverse;
        }
    }
    session.check(library, &format!("seed {seed} 끝"));
    applied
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

/// 도형 34가 `operand`를 Boolean operand로 씁니다.
fn insert_boolean(operand: u64) -> Command {
    Command::InsertModifier(InsertModifier {
        node: sid(34),
        entry: boolean_modifier(sid(34), &[operand]),
    })
}

/// 옮김과 부모 이탈이 한 change set에 함께 있어 증분 변환이 틀렸던 편집(ADR-0155 두 번째 반박 검토, 무작위 seed
/// 481·780·1367·1396·1467의 원인). 항목은 (이름, 먼저 적용할 편집, 한 transaction으로 적용할 편집)입니다.
fn moves_with_a_leaving_parent() -> Vec<(&'static str, Vec<Command>, Vec<Command>)> {
    let remove_transform = |node: u64| {
        Command::RemoveModifier(RemoveModifier {
            node: sid(node),
            modifier: transform_modifier(node, 1.).id,
        })
    };
    vec![
        // Frame 32(자식 38)를 밖으로 옮기고, 이전 부모 11은 Transform modifier로 source에서 빠집니다.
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
        (
            "frame child into flex",
            vec![],
            vec![insert_transform(11), move_to(32, 12)],
        ),
        // Fragment 13(자식 35·36)은 자유 배치에서 자유 배치로 옮겨 자식을 다시 변환하지 않습니다.
        (
            "fragment child",
            vec![move_to(13, 11)],
            vec![insert_transform(11), move_to(13, 10)],
        ),
        (
            "parent becomes an operand",
            vec![],
            vec![insert_boolean(11), move_to(32, 10)],
        ),
        // skip된 node를 같은 change set에서 source를 드나드는 subtree 아래로 옮기면 그 skip 기록이 없어져야 합니다.
        (
            "skipped node, ancestor leaves",
            vec![insert_transform(33)],
            vec![insert_transform(11), move_to(33, 32)],
        ),
        (
            "skipped node, ancestor becomes an operand",
            vec![insert_transform(32), insert_transform(33)],
            vec![insert_boolean(11), move_to(33, 32)],
        ),
        (
            "skipped node, ancestor enters",
            vec![
                insert_transform(11),
                insert_transform(32),
                insert_transform(33),
            ],
            vec![remove_transform(11), move_to(33, 32)],
        ),
    ]
}

#[test]
fn random_transactions_and_undo_keep_incremental_scene_equal_to_a_full_conversion() {
    let (library, component) = library();
    for (context, setup, commands) in moves_with_a_leaving_parent() {
        let mut session = Session::new(component, &library);
        for (n, command) in setup.into_iter().enumerate() {
            session
                .run(vec![command], n as u64, &library, context)
                .unwrap();
        }
        let inverse = session.run(commands, 10, &library, context).unwrap();
        session.check(&library, context);
        session.run(inverse, 11, &library, context).unwrap();
        session.check(&library, &format!("{context}, undo"));
    }
    // 두 seed가 함께 생성기의 모든 command 종류, 되돌리기와 Variant 전환을 적용합니다.
    let mut kinds = BTreeSet::new();
    for seed in [9, 26] {
        let applied = run_random_transactions(&library, component, seed, 16, &mut kinds);
        assert!(
            applied > 6,
            "seed {seed}: 적용한 편집이 너무 적습니다({applied})"
        );
    }
    assert_eq!(kinds.len(), 9, "{kinds:?}");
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

#[test]
fn slot_content_keeps_its_own_style_place_and_text() {
    let (library, component) = library();
    let mut model = world(component);
    // Slot content of instance 15: shape 70 cut by shape 71, instance 72 and text 73.
    let content = [70, 71, 72, 73].map(sid).to_vec();
    let mut payload = ComponentInstancePayload::new(component);
    payload.set_slot_override(
        ComponentSlotId::new(sid(504)),
        SlotOverride::new(content).unwrap(),
    );
    model
        .set_payload(sid(15), NodePayload::ComponentInstance(payload))
        .unwrap();
    let nested = NodePayload::ComponentInstance(ComponentInstancePayload::new(component));
    for (n, key, payload) in [
        (70, 0x10, rectangle(20., 20.)),
        (71, 0x20, rectangle(5., 5.)),
        (72, 0x30, nested),
        (73, 0x40, NodePayload::Text(TextPayload::empty(0))),
    ] {
        model.insert_node(record(n, 15, key, payload)).unwrap();
        let mut stack = ModifierStack::new(sid(n));
        stack.insert(transform_modifier(n, n as f32)).unwrap();
        if n == 70 {
            let color = Color::new(ColorSpace::Srgb, 1.0, 0.0, 0.0, 1.0).unwrap();
            stack
                .insert(ModifierEntry {
                    id: ModifierId::new(sid(30_070)),
                    order: OrderKey::from_bytes(vec![0x50]).unwrap(),
                    kind: ModifierKind::Fill,
                    enabled: true,
                    payload: ModifierPayload::Fill { color },
                })
                .unwrap();
            stack.insert(boolean_modifier(sid(70), &[71])).unwrap();
        }
        model.set_modifier_stack(stack).unwrap();
    }

    let mut session = Session::of(model, &library);
    let source = &session.built.source;
    let shape = source.get(SceneKey::node(sid(70))).unwrap();
    let input = shape.kind.node_input().unwrap();
    assert_eq!(input.transform, translate(70., 7.));
    assert_eq!(input.paint.fills.len(), 1);
    assert_eq!(shape.boolean.as_ref().unwrap().operands.len(), 1);
    assert!(source.get(SceneKey::node(sid(71))).is_none());
    let nested = source.get(SceneKey::virtual_node(&[sid(72)], sid(501)));
    let nested = nested.unwrap().kind.node_input().unwrap();
    assert_eq!(nested.transform, translate(72., 7.));
    // Only the text is missing, because this conversion has no Text hook.
    let text = SceneKey::node(sid(73));
    assert_eq!(
        session.built.skipped,
        BTreeMap::from([(text, SkipReason::Text)])
    );
    let mut hook = |id, _: &TextPayload, stack: Option<&ModifierStack>, _, _| {
        Some(TextInput {
            node: NodeInput::new(id, shape_style(stack)?.transform),
            layout: crate::node::TextLayoutKey::from_bytes(id.to_bytes()),
            size: Size2::new(1., 1.).ok()?,
        })
    };
    let with_text = document_scene_source(
        session.state.model(),
        sid(10),
        SceneSourceOptions {
            text: Some(&mut hook),
            ..options(&library, &session.variant)
        },
    )
    .unwrap();
    let input = with_text.source.get(text).unwrap().kind.node_input();
    assert_eq!(input.unwrap().transform, translate(73., 7.));

    // A Variant hides the shape, then an edit moves the operand. Both match a full conversion.
    let path = PropertyPath::with_keys(sid(70), vec![node_keys::VISIBLE]);
    session
        .variant
        .set_property(path, TypedValue::Boolean(false));
    session.run(Vec::new(), 0, &library, "variant").unwrap();
    session.check(&library, "variant");
    let shape = session.built.source.get(SceneKey::node(sid(70))).unwrap();
    assert!(!shape.kind.node_input().unwrap().visible);
    let remove = Command::RemoveModifier(RemoveModifier {
        node: sid(71),
        modifier: transform_modifier(71, 0.).id,
    });
    session.run(vec![remove], 1, &library, "operand").unwrap();
    session.check(&library, "operand");
}

#[test]
fn free_instance_uses_its_stored_size_and_reports_other_units() {
    let (library, component) = library();
    let mut model = world(component);
    let mut record = stellar_document::layout_record::LayoutRecord::new(sid(15));
    for (longhand, value) in [
        (LayoutLonghand::Width, "240px"),
        (LayoutLonghand::Height, "50%"),
    ] {
        record
            .set(longhand, longhand.parse(value).unwrap())
            .unwrap();
    }
    model.set_layout_record(record).unwrap();
    let variant = VariantOverrideSet::new();
    let built = document_scene_source(&model, sid(10), options(&library, &variant)).unwrap();
    let root = built
        .source
        .get(SceneKey::virtual_node(&[sid(15)], sid(501)));
    let SourceKind::Frame(root) = &root.unwrap().kind else {
        panic!("frame");
    };
    // The definition is 60 x 30. Only the px width replaces it.
    assert_eq!(root.size, Size2::new(240., 30.).unwrap());
    let unapplied = unapplied_values(&model, sid(10), options(&library, &variant));
    assert_eq!(unapplied.len(), 1);
    assert_eq!(unapplied[0].reason, UnappliedReason::LayoutInput);
    assert_eq!(unapplied[0].detail, "height: 50%");
}
