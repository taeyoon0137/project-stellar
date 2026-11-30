//! node 1,000개 프로토타입 그래프 편집과 활성 motion 프리뷰 중 캔버스 인터랙션 측정 (XXX.6.2, ADR-0141 결정 5).
//!
//! headless replay로 세 가지를 잽니다. 판정 값은 `config/performance-budgets.yaml`의 `interaction` 절(아키텍처 6.2~6.4)을
//! `stellar_diagnostics::budget`으로 읽은 값이고, 이 파일은 예산 값을 따로 적지 않습니다.
//!
//! 1. **그래프 편집**: projection node 1,000개 이상인 컴포넌트에서 편집 하나(속성 입력에 식 연결 = binding 교체)의
//!    plan → 원자 적용 → projection 다시 만들기. §6.4 "단일 속성 변경 10ms 이하"(통제 가능한 단일 인터랙션 상한)와
//!    p50·p95·p99 판정 기준으로 봅니다.
//! 2. **활성 motion 프리뷰 tick**: 활성 motion [`ACTIVE_MOTIONS`]개(착수 시 측정으로 정한 기준, ADR-0141 결정 5)가 진행
//!    중인 프리뷰 tick 하나(상태 변화 tick의 binding 재평가 포함). §6.2 Binding 재평가 상한으로 봅니다.
//! 3. **프리뷰 중 캔버스 인터랙션**: 같은 frame 안에서 프리뷰 tick 하나 + 캔버스 hover hit test·선택 해석. §6.4 hover
//!    상한(8ms)과 클릭 선택(같은 hover 계약)으로 봅니다.
//!
//! 측정 실행은 release test `measure_prototype_interaction_budget`(ignored)입니다. 기준 장비(M1 16GB) 판정은
//! XVI.4.6 lab runner가 합니다(`[REF-MAC]`). 일반 시험은 fixture 크기와 경로가 동작하는지만 확인합니다.

use std::sync::Arc;
use std::time::Instant;

use stellar_bindings::binding::{BindingId, BindingSet, ScopeOwner, ValueBinding};
use stellar_commands::selection::Selection;
use stellar_core_types::clock::ManualClock;
use stellar_core_types::color::{Color, ColorSpace};
use stellar_core_types::ids::StableId;
use stellar_core_types::order_key::OrderKey;
use stellar_core_types::property::{PropertyKey, PropertyPath};
use stellar_core_types::reference::{ComponentRef, NodeRef};
use stellar_core_types::revision::DocumentRevision;
use stellar_core_types::typed_value::TypedValue;
use stellar_core_types::value::{Size2, Transform2D, Vec2};
use stellar_diagnostics::budget::{BudgetStage, InteractionBudget};
use stellar_document::component::definition::{
    ComponentDefinition, ComponentLibrary, DefinitionNode, DefinitionTree,
};
use stellar_document::component::event::EventKind;
use stellar_document::component::instance::ComponentInstancePayload;
use stellar_document::component::state_machine::{
    state_value_path, ActionSpec, PropertyScope, StateMachine, StateVariable, StateVariableId,
    TransitionId, TransitionSpec, Trigger,
};
use stellar_document::definitions::{DocumentDefinition, PageDefinition, ViewDefinition};
use stellar_document::frame::FramePayload;
use stellar_document::model::DocumentModel;
use stellar_document::motion::{
    MotionOwner, MotionSet, MotionSpec, MotionSpecId, MotionSpecInput, ReducedMotion,
    StartCondition, TimingFunction,
};
use stellar_document::node_kind::NodeKind;
use stellar_document::record_codec::encode_payload;
use stellar_document::records::{NodePayload, NodeRecord};
use stellar_expressions::ast::{ExprNode, ExprNodeId, ExpressionAst, ReferenceTarget};
use stellar_expressions::ops::UnaryOp;
use stellar_expressions::types::{ExpressionType, TypeSpec};
use stellar_prototype::edit::PrototypeDocument;
use stellar_prototype::graph::{ProjectionInput, ProjectionScope, PrototypeGraphView};
use stellar_prototype::plan::{Endpoint, GraphEdit, Planner};
use stellar_prototype::presentation::{
    FixedEnvironment, PresentationInput, PresentationPreview, PreviewDocument,
};
use stellar_prototype::session::{SessionConfig, TickInput};
use stellar_runtime::canvas::hit::point_stack;
use stellar_runtime::canvas::scene_source::{document_scene_source, SceneSourceOptions};
use stellar_runtime::canvas::select::{resolve_click, EditingScope, SelectTree};
use stellar_runtime::canvas::select_hover::hover_target;
use stellar_runtime::canvas::tool::Modifiers;
use stellar_scene::incremental::IncrementalScene;
use stellar_scene::narrow_phase::{LayoutBoxesOnly, NarrowPhaseOptions};
use stellar_scene::spatial::SceneSpatialIndex;
use stellar_scene::visibility::Viewport;

/// 측정 기준 활성 motion 수(motion 대상 속성 수). 착수 시 측정으로 정했습니다(ADR-0141 결정 5).
const ACTIVE_MOTIONS: usize = 256;
/// 정의 tree Frame 수(각 Frame 배경이 상태를 읽는 binding 하나).
const FRAMES: u64 = 256;
/// MotionSpec 하나의 대상 수 상한(ADR-0094 결정 1.2).
const TARGETS_PER_MOTION: usize = 64;
/// scene Frame 수(캔버스 hit test 대상).
const SCENE_FRAMES: u64 = 2_000;

const DOC: u64 = 1;
const PAGE: u64 = 2;
const VIEW: u64 = 3;
const ROOT: u64 = 10;
const BIG_INSTANCE: u64 = 11;
const BIG: u64 = 100;
const BIG_ROOT: u64 = 101;
const ON: u64 = 110;
const FRAME_BASE: u64 = 10_000;
const SCENE_BASE: u64 = 200_000;

fn sid(n: u64) -> StableId {
    StableId::new_v7(n, 0x0b6e, n)
}

fn x(n: u64) -> ExprNodeId {
    ExprNodeId::new(StableId::new_v7(n, 0x0e6e, n))
}

fn color(r: f32) -> TypedValue {
    TypedValue::Color(Color::new(ColorSpace::Srgb, r, 0.5, 0.5, 1.0).unwrap())
}

fn background(node: u64) -> PropertyPath {
    PropertyPath::new(sid(node)).push(PropertyKey(0x0104))
}

fn order(n: u64) -> OrderKey {
    let mut bytes = vec![0x40];
    bytes.extend_from_slice(&(n as u32).to_be_bytes());
    bytes.push(0x80);
    OrderKey::from_bytes(bytes).unwrap()
}

fn frame_bytes() -> Vec<u8> {
    encode_payload(&NodePayload::Frame(FramePayload::default()))
}

fn literal(seed: u64, value: TypedValue) -> ExpressionAst {
    ExpressionAst::new(x(seed), vec![ExprNode::literal(x(seed), value)]).unwrap()
}

fn on() -> StateVariableId {
    StateVariableId::new(sid(ON))
}

/// `if on then a else b`.
fn if_on(seed: u64, a: TypedValue, b: TypedValue) -> ExpressionAst {
    ExpressionAst::new(
        x(seed),
        vec![
            ExprNode::if_else(x(seed), x(seed + 1), x(seed + 2), x(seed + 3)),
            ExprNode::reference(
                x(seed + 1),
                ReferenceTarget::Property(state_value_path(on())),
            ),
            ExprNode::literal(x(seed + 2), a),
            ExprNode::literal(x(seed + 3), b),
        ],
    )
    .unwrap()
}

/// 큰 컴포넌트: Frame `FRAMES`개, 배경 binding `FRAMES`개, motion 대상 `ACTIVE_MOTIONS`개, Activate → `on = not on`.
fn big_document() -> PrototypeDocument {
    let component = ComponentRef::new(sid(BIG));
    let mut tree = DefinitionTree::new(component);
    tree.insert(DefinitionNode {
        id: sid(BIG_ROOT),
        kind: NodeKind::Frame,
        parent: None,
        order_key: order(0),
        visible: true,
        locked: false,
        display_name: "big root".into(),
        payload: frame_bytes(),
    })
    .unwrap();
    for i in 0..FRAMES {
        tree.insert(DefinitionNode {
            id: sid(FRAME_BASE + i),
            kind: NodeKind::Frame,
            parent: Some(sid(BIG_ROOT)),
            order_key: order(i + 1),
            visible: true,
            locked: false,
            display_name: String::new(),
            payload: frame_bytes(),
        })
        .unwrap();
    }
    let mut library = ComponentLibrary::new();
    library
        .insert(
            ComponentDefinition::new(sid(BIG), "Big".into(), NodeRef::new(sid(BIG_ROOT))),
            tree,
        )
        .unwrap();
    let entry = library.get(component).unwrap().clone();
    let mut machine = StateMachine::new();
    machine
        .add_variable(
            StateVariable::new(
                on(),
                "on".into(),
                TypeSpec::required(ExpressionType::Boolean),
                literal(1, TypedValue::Boolean(false)),
                &PropertyScope::new(&entry),
            )
            .unwrap(),
        )
        .unwrap();
    machine
        .add_transition(
            &entry,
            TransitionSpec {
                id: TransitionId::new(sid(120)),
                trigger: Trigger::Event {
                    kind: EventKind::Activate,
                    source: sid(BIG_ROOT),
                },
                condition: None,
                actions: vec![ActionSpec::SetState {
                    variable: on(),
                    value: ExpressionAst::new(
                        x(2),
                        vec![
                            ExprNode::unary(x(2), UnaryOp::Not, x(3)),
                            ExprNode::reference(
                                x(3),
                                ReferenceTarget::Property(state_value_path(on())),
                            ),
                        ],
                    )
                    .unwrap(),
                }],
            },
        )
        .unwrap();
    library.set_state_machine(component, machine).unwrap();
    let mut bindings = BindingSet::new();
    for i in 0..FRAMES {
        bindings
            .insert(ValueBinding::new(
                BindingId::new(sid(30_000 + i)),
                background(FRAME_BASE + i),
                if_on(1_000 + i * 10, color(0.1), color(0.9)),
                TypeSpec::required(ExpressionType::Color),
                ScopeOwner::Component(component),
            ))
            .unwrap();
    }
    let mut motions = MotionSet::new();
    let targets: Vec<PropertyPath> = (0..ACTIVE_MOTIONS as u64)
        .map(|i| background(FRAME_BASE + i))
        .collect();
    for (k, chunk) in targets.chunks(TARGETS_PER_MOTION).enumerate() {
        motions
            .insert(
                MotionSpec::new(MotionSpecInput {
                    id: MotionSpecId::new(sid(50_000 + k as u64)),
                    owner: MotionOwner::Component(component),
                    targets: chunk.to_vec(),
                    start: StartCondition::Changes { variable: on() },
                    // 측정 동안 끝나지 않도록 깁니다(토글마다 현재 값에서 재지정).
                    duration_ms: 60_000.0,
                    delay_ms: 0.0,
                    timing: TimingFunction::EASE,
                    reduced_motion: ReducedMotion::Instant,
                })
                .unwrap(),
            )
            .unwrap();
    }
    PrototypeDocument {
        library,
        bindings,
        motions,
        ..PrototypeDocument::default()
    }
}

fn frame_payload(x: f32, y: f32, w: f32, h: f32) -> NodePayload {
    NodePayload::Frame(FramePayload {
        size: Size2::new(w, h).unwrap(),
        transform: Transform2D::new(1., 0., 0., 1., x, y).unwrap(),
        ..FramePayload::default()
    })
}

/// 캔버스 scene: View root 아래 Frame `SCENE_FRAMES`개 격자와 큰 컴포넌트 인스턴스 하나.
fn scene_model() -> DocumentModel {
    let mut definition = DocumentDefinition::new(sid(DOC), "문서".into());
    let mut page = PageDefinition::new(sid(PAGE), "페이지".into());
    page.add_view(ViewDefinition::new(sid(VIEW), "View".into(), sid(ROOT)))
        .unwrap();
    definition.add_page(page).unwrap();
    let mut model = DocumentModel::new(definition);
    let record = |id: u64, parent: Option<u64>, key: u64, payload: NodePayload| NodeRecord {
        id: sid(id),
        parent: parent.map(sid),
        order_key: order(key),
        visible: true,
        locked: false,
        display_name: String::new(),
        payload,
    };
    model
        .insert_node(record(ROOT, None, 0, frame_payload(0., 0., 8_000., 8_000.)))
        .unwrap();
    for i in 0..SCENE_FRAMES {
        let (fx, fy) = ((i % 50) as f32 * 60. + 20., (i / 50) as f32 * 60. + 20.);
        model
            .insert_node(record(
                SCENE_BASE + i,
                Some(ROOT),
                i + 1,
                frame_payload(fx, fy, 40., 40.),
            ))
            .unwrap();
    }
    model
        .insert_node(record(
            BIG_INSTANCE,
            Some(ROOT),
            SCENE_FRAMES + 1,
            NodePayload::ComponentInstance(ComponentInstancePayload::new(ComponentRef::new(sid(
                BIG,
            )))),
        ))
        .unwrap();
    model
}

fn budget() -> InteractionBudget {
    InteractionBudget::parse(include_str!("../../../config/performance-budgets.yaml"))
        .expect("성능 예산")
}

/// nearest-rank 백분위(µs).
fn percentile(sorted: &[u64], p: f64) -> u64 {
    let rank = ((p / 100.0) * sorted.len() as f64).ceil().max(1.0) as usize;
    sorted[rank.min(sorted.len()) - 1]
}

#[derive(Debug)]
struct Measured {
    name: &'static str,
    p50: u64,
    p95: u64,
    p99: u64,
    max: u64,
    samples: usize,
}

fn measure(name: &'static str, samples: usize, mut f: impl FnMut(usize)) -> Measured {
    for i in 0..samples.min(50) {
        f(i);
    }
    let mut out = Vec::with_capacity(samples);
    for i in 0..samples {
        let start = Instant::now();
        f(i);
        out.push(start.elapsed().as_micros() as u64);
    }
    out.sort_unstable();
    Measured {
        name,
        p50: percentile(&out, 50.0),
        p95: percentile(&out, 95.0),
        p99: percentile(&out, 99.0),
        max: *out.last().unwrap(),
        samples,
    }
}

fn toggle_input() -> PresentationInput {
    PresentationInput {
        instance: sid(BIG_INSTANCE),
        input: TickInput::Event {
            trigger: Trigger::Event {
                kind: EventKind::Activate,
                source: sid(BIG_ROOT),
            },
            payload: None,
        },
    }
}

/// 세 측정을 돌려 결과를 돌려줍니다.
fn run(samples: usize) -> Vec<Measured> {
    let mut results = Vec::new();

    // 1. 그래프 편집.
    let mut doc = big_document();
    let component = ComponentRef::new(sid(BIG));
    let scope = ProjectionScope::Component(component);
    let project = |doc: &PrototypeDocument| {
        PrototypeGraphView::project(
            &scope,
            ProjectionInput {
                library: &doc.library,
                bindings: &doc.bindings,
                motions: &doc.motions,
            },
        )
    };
    let graph_nodes = project(&doc).nodes().len();
    assert!(graph_nodes >= 1_000, "{graph_nodes}");
    println!("{{\"graph_nodes\":{graph_nodes},\"active_motions\":{ACTIVE_MOTIONS}}}");
    results.push(measure("graph_edit", samples, |i| {
        let target = background(FRAME_BASE + (i as u64 % FRAMES));
        let source = literal(900_000 + i as u64, color((i % 10) as f32 / 10.0));
        let plan = Planner::new(&doc, component)
            .plan(&GraphEdit::Connect {
                from: Endpoint::Expression(source),
                to: Endpoint::PropertyInput(target),
                binding: None,
                reference_node: None,
            })
            .expect("plan");
        plan.apply(&mut doc).expect("적용");
        std::hint::black_box(project(&doc).nodes().len());
    }));

    // 2·3. 활성 motion 프리뷰와 그 동안의 캔버스 인터랙션.
    let doc = big_document();
    let model = scene_model();
    let preview_doc = PreviewDocument {
        model: &model,
        library: &doc.library,
        tokens: &doc.tokens,
        bindings: &doc.bindings,
        motions: &doc.motions,
    };
    let mut preview = PresentationPreview::open_assignment(
        preview_doc,
        sid(VIEW),
        None,
        Default::default(),
        FixedEnvironment::default(),
        SessionConfig::default(),
    )
    .expect("프리뷰");
    let report = preview.advance(vec![toggle_input()]);
    assert_eq!(
        report.sessions[&sid(BIG_INSTANCE)].active_motions,
        ACTIVE_MOTIONS
    );
    results.push(measure("preview_tick_active_motions", samples, |i| {
        // 30 tick마다(진행 15 tick 뒤) 토글(현재 값에서 재지정 + binding 재평가)해 motion이 계속 진행 중입니다.
        let inputs = if i % 30 == 15 {
            vec![toggle_input()]
        } else {
            Vec::new()
        };
        let report = preview.advance(inputs);
        assert_eq!(
            report.sessions[&sid(BIG_INSTANCE)].active_motions,
            ACTIVE_MOTIONS
        );
    }));

    let built = document_scene_source(
        &model,
        sid(ROOT),
        SceneSourceOptions {
            library: Some(&doc.library),
            ..SceneSourceOptions::default()
        },
    )
    .expect("scene");
    let (scene, _) =
        IncrementalScene::build(built.source, DocumentRevision(1), &ManualClock::new(0)).unwrap();
    let snapshot = Arc::new(scene.snapshot().clone());
    let index = SceneSpatialIndex::build(&snapshot);
    let viewport =
        Viewport::new(Size2::new(1_920., 1_080.).unwrap(), Transform2D::identity()).unwrap();
    let tree = SelectTree::new(&model, sid(ROOT));
    let editing = EditingScope::top(&tree);
    let point = |i: usize| {
        let n = (i * 7_919) as u64 % SCENE_FRAMES;
        Vec2::new((n % 50) as f32 * 60. + 30., (n / 50) as f32 * 60. + 30.).unwrap()
    };
    let hit = point_stack(
        &index,
        &viewport,
        point(0),
        &NarrowPhaseOptions::EXACT,
        &LayoutBoxesOnly,
    );
    assert!(hover_target(&tree, editing, &hit, Modifiers::NONE).is_some());
    results.push(measure("canvas_hover_during_preview", samples, |i| {
        let inputs = if i % 30 == 15 {
            vec![toggle_input()]
        } else {
            Vec::new()
        };
        preview.advance(inputs);
        let stack = point_stack(
            &index,
            &viewport,
            point(i),
            &NarrowPhaseOptions::EXACT,
            &LayoutBoxesOnly,
        );
        std::hint::black_box(hover_target(&tree, editing, &stack, Modifiers::NONE));
    }));
    let current = Selection::empty();
    results.push(measure(
        "canvas_click_select_during_preview",
        samples,
        |i| {
            let inputs = if i % 30 == 15 {
                vec![toggle_input()]
            } else {
                Vec::new()
            };
            preview.advance(inputs);
            let stack = point_stack(
                &index,
                &viewport,
                point(i),
                &NarrowPhaseOptions::EXACT,
                &LayoutBoxesOnly,
            );
            std::hint::black_box(resolve_click(
                &tree,
                editing,
                &current,
                &stack,
                Modifiers::NONE,
            ));
        },
    ));
    results
}

fn judge(budget: &InteractionBudget, result: &Measured) -> (u64, bool) {
    let limit = match result.name {
        "graph_edit" => budget.controllable_max_us,
        "preview_tick_active_motions" => budget.stage(BudgetStage::Binding).1,
        _ => budget.hover_limit_us,
    };
    let ok = result.p99 <= limit
        && result.p50 <= budget.p50_us
        && result.p95 <= budget.p95_us
        && result.p99 <= budget.p99_us;
    (limit, ok)
}

#[test]
fn budget_fixture_runs_headless() {
    // 일반 시험: fixture 크기(node 1,000개 이상, 활성 motion 기준 수)와 세 경로가 동작하는지만 봅니다(시간 판정 없음).
    let results = run(5);
    assert_eq!(results.len(), 4);
    let budget = budget();
    assert!(budget.scenario_min_samples >= 1_000);
}

#[test]
#[ignore = "release 측정: cargo test --release -p stellar-integration-tests --test prototype_interaction_budget -- --ignored --nocapture"]
fn measure_prototype_interaction_budget() {
    // 검증 기준(XXX.6.2): 인터랙션 trace가 예산 이내(기준 장비 판정은 XVI.4.6).
    let budget = budget();
    let samples = budget.scenario_min_samples as usize;
    let results = run(samples);
    let mut failed = Vec::new();
    for result in &results {
        let (limit, ok) = judge(&budget, result);
        println!(
            "{{\"scenario\":\"{}\",\"samples\":{},\"p50_us\":{},\"p95_us\":{},\"p99_us\":{},\"max_us\":{},\"limit_us\":{},\"pass\":{}}}",
            result.name, result.samples, result.p50, result.p95, result.p99, result.max, limit, ok
        );
        if !ok {
            failed.push(result.name);
        }
    }
    assert!(failed.is_empty(), "예산 초과: {failed:?}");
}
