//! 프로토타입 통합 fixture (XXX.6.1, XXX.4.2, XXX.4.3, XXX.6.2).
//!
//! View 하나(root Frame `ROOT`)에 다음 scene 인스턴스를 둡니다.
//!
//! - **motion 토글 버튼** `Toggle`(`TOGGLE_INSTANCE`): Activate로 `on`을 뒤집고 `toggled`를 emit합니다. root
//!   `background-color`와 knob `left`가 `on`을 따르고 MotionSpec(200ms `ease`)이 두 속성을 보간합니다. knob `width`는
//!   환경 `platform`이 Apple이면 28px, 아니면 20px입니다(Target Profile 환경 고정 확인).
//! - **drag sheet** `Sheet`(`SHEET_INSTANCE`): handle의 DragY payload로 `offset`을 쓰고 `dragging`을 켭니다. DragEndY에서
//!   `offset = 0px`, `dragging = false`이고, `dragging`이 `false`가 되는 순간 spring MotionSpec이 root `top`을 되돌립니다.
//! - **Context 테마 전환 카드** `Card`(`CARD_INSTANCE`): View root가 `surface-light`·`surface-dark` Context를 공급하고,
//!   Activate로 `dark`를 뒤집으면 root `background-color`가 읽는 Context key가 바뀝니다(MotionSpec 250ms linear). View
//!   변수 `alt`(Boolean)가 참이면 Variant가 `surface-light` provision 값을 바꿉니다(ADR-0099 결정 9).
//! - **10단계 nested component 공개 포트** `L1`…`L10`(`CHAIN_INSTANCE`): L10 root의 Activate를 포트 공개 plan
//!   (`plan_expose`, XXX.2.4)으로 공개 Event `pressed`로 내보내고, L9…L1은 안쪽 인스턴스의 `pressed`를 받아 자기 공개
//!   Event로 다시 내보냅니다. L1은 받을 때마다 `lit`을 뒤집고 root 배경이 MotionSpec(150ms)으로 바뀝니다. L10은 root 배경을
//!   공개 Property `tint`로도 공개하고(같은 plan), L9의 nested instance가 그 Property를 override합니다.

#![allow(dead_code)]

use stellar_bindings::binding::{BindingId, BindingSet, ScopeOwner, ValueBinding};
use stellar_core_types::color::{Color, ColorSpace};
use stellar_core_types::ids::StableId;
use stellar_core_types::property::{PropertyKey, PropertyPath};
use stellar_core_types::reference::ComponentRef;
use stellar_core_types::typed_value::{EnumValue, TypedValue};
use stellar_core_types::value::Length;
use stellar_document::component::definition::{ComponentLibrary, ComponentPropertyId};
use stellar_document::component::event::EventKind;
use stellar_document::component::instance::{ComponentInstancePayload, OverrideKey};
use stellar_document::component::state_machine::{
    event_payload_path, state_value_path, ActionSpec, PropertyScope, SemanticAction,
    SemanticActionId, StateMachine, StateVariable, StateVariableId, TransitionId, TransitionSpec,
    Trigger,
};
use stellar_document::component::state_store::InstanceKey;
use stellar_document::component::variant_override::VariantOverrideSet;
use stellar_document::context::fixtures::{instance_of, sid, ComponentBuilder, SceneBuilder};
use stellar_document::context::key::{ContextKey, ContextScope};
use stellar_document::context::provision::{ContextOwner, ContextProvision, PROVISION_VALUE};
use stellar_document::context::resolve::ContextSite;
use stellar_document::context::set::{ContextKeys, ContextSet};
use stellar_document::context::validate::{validate_context, ContextConsumer};
use stellar_document::layout_record::LayoutLonghand;
use stellar_document::model::DocumentModel;
use stellar_document::motion::{
    MotionOwner, MotionSet, MotionSpec, MotionSpecId, MotionSpecInput, ReducedMotion,
    StartCondition, TimingFunction,
};
use stellar_document::view_variant::commands::{ViewVariantCommand, ViewVariantModel};
use stellar_document::view_variant::condition::VariantCondition;
use stellar_document::view_variant::resolver::{ViewVariant, ViewVariantId};
use stellar_document::view_variant::variable::{VariableValue, ViewVariable, ViewVariableId};
use stellar_expressions::ast::{ExprNode, ExprNodeId, ExpressionAst, ReferenceTarget};
use stellar_expressions::environment::{platform, PLATFORM, PLATFORM_TYPE};
use stellar_expressions::ops::{BinaryOp, UnaryOp};
use stellar_expressions::types::{ExpressionType, TypeSpec};
use stellar_prototype::context::{binding_consumers, OwnerContextInputs};
use stellar_prototype::diagnostics::graph_diagnostics;
use stellar_prototype::edit::PrototypeDocument;
use stellar_prototype::expose::{plan_expose, ExposeRequest};
use stellar_prototype::presentation::PreviewDocument;

pub const DOC: u64 = 1;
pub const PAGE: u64 = 2;
pub const VIEW: u64 = 3;
pub const ROOT: u64 = 10;
pub const TOGGLE_INSTANCE: u64 = 11;
pub const SHEET_INSTANCE: u64 = 12;
pub const CARD_INSTANCE: u64 = 13;
pub const CHAIN_INSTANCE: u64 = 14;

pub const TOGGLE: u64 = 100;
pub const TOGGLE_ROOT: u64 = 101;
pub const KNOB: u64 = 102;
pub const ON: u64 = 110;
pub const TOGGLED: u64 = 111;

pub const SHEET: u64 = 200;
pub const SHEET_ROOT: u64 = 201;
pub const HANDLE: u64 = 202;
pub const OFFSET: u64 = 210;
pub const DRAGGING: u64 = 211;
pub const DRAG_MOVE: u64 = 212;
pub const DRAG_END: u64 = 213;

pub const CARD: u64 = 300;
pub const CARD_ROOT: u64 = 301;
pub const DARK: u64 = 310;

pub const SURFACE_LIGHT: u64 = 900;
pub const SURFACE_DARK: u64 = 901;
pub const P_LIGHT: u64 = 950;
pub const P_DARK: u64 = 951;
pub const ALT: u64 = 960;
pub const ALT_VARIANT: u64 = 961;

pub const LIT: u64 = 1_010;
pub const TINT: u64 = 10_010;

/// 단계 i(1~10)의 컴포넌트·root·다음 단계 인스턴스·공개 action·forward transition.
pub fn level(i: u64) -> u64 {
    i * 1_000
}
pub fn level_root(i: u64) -> u64 {
    i * 1_000 + 1
}
pub fn level_nested(i: u64) -> u64 {
    i * 1_000 + 2
}
pub fn level_action(i: u64) -> SemanticActionId {
    SemanticActionId::new(sid(i * 1_000 + 3))
}
pub fn level_transition(i: u64) -> TransitionId {
    TransitionId::new(sid(i * 1_000 + 4))
}

pub fn component(n: u64) -> ComponentRef {
    ComponentRef::new(sid(n))
}

pub fn variable(n: u64) -> StateVariableId {
    StateVariableId::new(sid(n))
}

fn x(n: u64) -> ExprNodeId {
    ExprNodeId::new(StableId::new_v7(n, 0x0e11, n))
}

pub fn color(r: f32, g: f32, b: f32) -> TypedValue {
    TypedValue::Color(Color::new(ColorSpace::Srgb, r, g, b, 1.0).expect("색"))
}

pub fn px(v: f32) -> TypedValue {
    TypedValue::Length(Length::new(v).expect("길이"))
}

pub fn background(node: u64) -> PropertyPath {
    PropertyPath::new(sid(node)).push(PropertyKey(0x0104))
}

pub fn left(node: u64) -> PropertyPath {
    PropertyPath::new(sid(node)).push(LayoutLonghand::Left.record_key())
}

pub fn top(node: u64) -> PropertyPath {
    PropertyPath::new(sid(node)).push(LayoutLonghand::Top.record_key())
}

pub fn width(node: u64) -> PropertyPath {
    PropertyPath::new(sid(node)).push(PropertyKey(0x0108))
}

pub fn provision_value(provision: u64) -> PropertyPath {
    PropertyPath::with_keys(sid(provision), vec![PROVISION_VALUE])
}

fn literal(seed: u64, value: TypedValue) -> ExpressionAst {
    ExpressionAst::new(x(seed), vec![ExprNode::literal(x(seed), value)]).expect("AST")
}

fn state_read(seed: u64, var: u64) -> ExprNode {
    ExprNode::reference(
        x(seed),
        ReferenceTarget::Property(state_value_path(variable(var))),
    )
}

/// `if <state var> then a else b`.
fn if_state(seed: u64, var: u64, a: ExprNode, a_id: u64, b: ExprNode, b_id: u64) -> ExpressionAst {
    ExpressionAst::new(
        x(seed),
        vec![
            ExprNode::if_else(x(seed), x(seed + 1), x(a_id), x(b_id)),
            state_read(seed + 1, var),
            a,
            b,
        ],
    )
    .expect("AST")
}

fn if_state_values(seed: u64, var: u64, a: TypedValue, b: TypedValue) -> ExpressionAst {
    if_state(
        seed,
        var,
        ExprNode::literal(x(seed + 2), a),
        seed + 2,
        ExprNode::literal(x(seed + 3), b),
        seed + 3,
    )
}

/// `not <state var>`.
fn not_state(seed: u64, var: u64) -> ExpressionAst {
    ExpressionAst::new(
        x(seed),
        vec![
            ExprNode::unary(x(seed), UnaryOp::Not, x(seed + 1)),
            state_read(seed + 1, var),
        ],
    )
    .expect("AST")
}

fn binding(
    id: u64,
    target: PropertyPath,
    source: ExpressionAst,
    t: ExpressionType,
    owner: u64,
) -> ValueBinding {
    ValueBinding::new(
        BindingId::new(sid(id)),
        target,
        source,
        TypeSpec::required(t),
        ScopeOwner::Component(component(owner)),
    )
}

fn state_variable(
    library: &ComponentLibrary,
    owner: u64,
    id: u64,
    name: &str,
    t: ExpressionType,
    initial: TypedValue,
) -> StateVariable {
    let entry = library.get(component(owner)).expect("entry");
    StateVariable::new(
        variable(id),
        name.into(),
        TypeSpec::required(t),
        literal(id + 50_000, initial),
        &PropertyScope::new(entry),
    )
    .expect("상태 변수")
}

fn add_transition(
    library: &ComponentLibrary,
    owner: u64,
    machine: &mut StateMachine,
    spec: TransitionSpec,
) {
    let entry = library.get(component(owner)).expect("entry");
    machine.add_transition(entry, spec).expect("transition");
}

fn motion(
    id: u64,
    owner: u64,
    targets: Vec<PropertyPath>,
    start: StartCondition,
    duration_ms: f32,
    timing: TimingFunction,
) -> MotionSpec {
    MotionSpec::new(MotionSpecInput {
        id: MotionSpecId::new(sid(id)),
        owner: MotionOwner::Component(component(owner)),
        targets,
        start,
        duration_ms,
        delay_ms: 0.0,
        timing,
        reduced_motion: ReducedMotion::Instant,
    })
    .expect("motion")
}

/// fixture 문서.
pub struct World {
    /// scene 문서.
    pub model: DocumentModel,
    /// library·binding·MotionSpec·Context(프로토타입 편집 상태).
    pub doc: PrototypeDocument,
}

impl World {
    /// 프리뷰가 읽는 문서.
    pub fn preview(&self) -> PreviewDocument<'_> {
        PreviewDocument {
            model: &self.model,
            library: &self.doc.library,
            tokens: &self.doc.tokens,
            bindings: &self.doc.bindings,
            motions: &self.doc.motions,
        }
    }
}

fn register_library() -> ComponentLibrary {
    let mut library = ComponentLibrary::new();
    ComponentBuilder::new(sid(TOGGLE), "Toggle", sid(TOGGLE_ROOT))
        .frame(sid(KNOB), sid(TOGGLE_ROOT))
        .register(&mut library);
    ComponentBuilder::new(sid(SHEET), "Sheet", sid(SHEET_ROOT))
        .frame(sid(HANDLE), sid(SHEET_ROOT))
        .register(&mut library);
    ComponentBuilder::new(sid(CARD), "Card", sid(CARD_ROOT)).register(&mut library);
    for i in (1..=10u64).rev() {
        let mut builder =
            ComponentBuilder::new(sid(level(i)), &format!("L{i}"), sid(level_root(i)));
        if i < 10 {
            let mut payload = instance_of(sid(level(i + 1)), &[]);
            if i == 9 {
                // L9가 L10 공개 Property `tint`를 override합니다(공개 포트 연결).
                payload.set_property_override(
                    OverrideKey::direct(ComponentPropertyId::new(sid(TINT))),
                    color(0.9, 0.1, 0.1),
                );
            }
            builder = builder.instance(sid(level_nested(i)), sid(level_root(i)), payload);
        }
        builder.register(&mut library);
    }
    library
}

fn toggle_machine(library: &mut ComponentLibrary) {
    let mut machine = StateMachine::new();
    machine
        .add_action(
            SemanticAction::new(SemanticActionId::new(sid(TOGGLED)), "toggled".into())
                .expect("action"),
        )
        .expect("action");
    machine
        .add_variable(state_variable(
            library,
            TOGGLE,
            ON,
            "on",
            ExpressionType::Boolean,
            TypedValue::Boolean(false),
        ))
        .expect("on");
    add_transition(
        library,
        TOGGLE,
        &mut machine,
        TransitionSpec {
            id: TransitionId::new(sid(112)),
            trigger: Trigger::Event {
                kind: EventKind::Activate,
                source: sid(TOGGLE_ROOT),
            },
            condition: None,
            actions: vec![
                ActionSpec::SetState {
                    variable: variable(ON),
                    value: not_state(20_000, ON),
                },
                ActionSpec::Emit {
                    action: SemanticActionId::new(sid(TOGGLED)),
                },
            ],
        },
    );
    library
        .set_state_machine(component(TOGGLE), machine)
        .expect("Toggle");
}

fn sheet_machine(library: &mut ComponentLibrary) {
    let mut machine = StateMachine::new();
    machine
        .add_variable(state_variable(
            library,
            SHEET,
            OFFSET,
            "offset",
            ExpressionType::Length,
            px(0.0),
        ))
        .expect("offset");
    machine
        .add_variable(state_variable(
            library,
            SHEET,
            DRAGGING,
            "dragging",
            ExpressionType::Boolean,
            TypedValue::Boolean(false),
        ))
        .expect("dragging");
    let payload = ExpressionAst::new(
        x(21_000),
        vec![ExprNode::reference(
            x(21_000),
            ReferenceTarget::Property(event_payload_path(TransitionId::new(sid(DRAG_MOVE)))),
        )],
    )
    .expect("AST");
    add_transition(
        library,
        SHEET,
        &mut machine,
        TransitionSpec {
            id: TransitionId::new(sid(DRAG_MOVE)),
            trigger: Trigger::Event {
                kind: EventKind::DragY,
                source: sid(HANDLE),
            },
            condition: None,
            actions: vec![
                ActionSpec::SetState {
                    variable: variable(OFFSET),
                    value: payload,
                },
                ActionSpec::SetState {
                    variable: variable(DRAGGING),
                    value: literal(21_001, TypedValue::Boolean(true)),
                },
            ],
        },
    );
    add_transition(
        library,
        SHEET,
        &mut machine,
        TransitionSpec {
            id: TransitionId::new(sid(DRAG_END)),
            trigger: Trigger::Event {
                kind: EventKind::DragEndY,
                source: sid(HANDLE),
            },
            condition: None,
            actions: vec![
                ActionSpec::SetState {
                    variable: variable(OFFSET),
                    value: literal(21_002, px(0.0)),
                },
                ActionSpec::SetState {
                    variable: variable(DRAGGING),
                    value: literal(21_003, TypedValue::Boolean(false)),
                },
            ],
        },
    );
    library
        .set_state_machine(component(SHEET), machine)
        .expect("Sheet");
}

fn card_machine(library: &mut ComponentLibrary) {
    let mut machine = StateMachine::new();
    machine
        .add_variable(state_variable(
            library,
            CARD,
            DARK,
            "dark",
            ExpressionType::Boolean,
            TypedValue::Boolean(false),
        ))
        .expect("dark");
    add_transition(
        library,
        CARD,
        &mut machine,
        TransitionSpec {
            id: TransitionId::new(sid(312)),
            trigger: Trigger::Event {
                kind: EventKind::Activate,
                source: sid(CARD_ROOT),
            },
            condition: None,
            actions: vec![ActionSpec::SetState {
                variable: variable(DARK),
                value: not_state(22_000, DARK),
            }],
        },
    );
    library
        .set_state_machine(component(CARD), machine)
        .expect("Card");
}

/// L9…L1: 안쪽 인스턴스의 공개 Event를 받아 자기 공개 Event로 다시 내보냅니다(L1은 `lit`도 뒤집음).
fn chain_machine(library: &mut ComponentLibrary, i: u64) {
    let mut machine = StateMachine::new();
    machine
        .add_action(SemanticAction::new(level_action(i), "pressed".into()).expect("action"))
        .expect("action");
    let mut actions = Vec::new();
    if i == 1 {
        machine
            .add_variable(state_variable(
                library,
                level(1),
                LIT,
                "lit",
                ExpressionType::Boolean,
                TypedValue::Boolean(false),
            ))
            .expect("lit");
        actions.push(ActionSpec::SetState {
            variable: variable(LIT),
            value: not_state(23_000, LIT),
        });
    }
    actions.push(ActionSpec::Emit {
        action: level_action(i),
    });
    add_transition(
        library,
        level(i),
        &mut machine,
        TransitionSpec {
            id: level_transition(i),
            trigger: Trigger::NestedAction {
                instance: sid(level_nested(i)),
                action: level_action(i + 1),
            },
            condition: None,
            actions,
        },
    );
    library
        .set_state_machine(component(level(i)), machine)
        .expect("chain");
}

fn context_set() -> ContextSet {
    let mut set = ContextSet::new();
    for (key, name, value) in [
        (SURFACE_LIGHT, "surface-light", color(1.0, 1.0, 1.0)),
        (SURFACE_DARK, "surface-dark", color(0.0, 0.0, 0.0)),
    ] {
        set.insert_key(
            ContextKey::new(
                sid(key),
                name,
                ContextScope::Document(sid(DOC)),
                TypeSpec::required(ExpressionType::Color),
                literal(key + 30_000, value),
            )
            .expect("key"),
        )
        .expect("insert key");
    }
    for (id, key, value) in [
        (P_LIGHT, SURFACE_LIGHT, color(0.94, 0.94, 0.94)),
        (P_DARK, SURFACE_DARK, color(0.12, 0.12, 0.12)),
    ] {
        set.insert_provision(
            ContextProvision::new(
                sid(id),
                ContextOwner::View(sid(VIEW)),
                sid(ROOT),
                sid(key),
                literal(id + 30_000, value),
            )
            .expect("provision"),
        )
        .expect("insert provision");
    }
    set.add_requirement(sid(CARD), sid(SURFACE_LIGHT));
    set.add_requirement(sid(CARD), sid(SURFACE_DARK));
    set
}

fn bindings() -> BindingSet {
    let mut set = BindingSet::new();
    let is_apple = ExpressionAst::new(
        x(24_000),
        vec![
            ExprNode::if_else(x(24_000), x(24_001), x(24_004), x(24_005)),
            ExprNode::binary(x(24_001), BinaryOp::Equal, x(24_002), x(24_003)),
            ExprNode::reference(x(24_002), ReferenceTarget::Environment(PLATFORM)),
            ExprNode::literal(
                x(24_003),
                TypedValue::Enum(EnumValue::new(PLATFORM_TYPE.raw(), platform::APPLE)),
            ),
            ExprNode::literal(x(24_004), px(28.0)),
            ExprNode::literal(x(24_005), px(20.0)),
        ],
    )
    .expect("AST");
    let context_pick = if_state(
        25_000,
        DARK,
        ExprNode::reference(x(25_002), ReferenceTarget::Context(sid(SURFACE_DARK))),
        25_002,
        ExprNode::reference(x(25_003), ReferenceTarget::Context(sid(SURFACE_LIGHT))),
        25_003,
    );
    let offset = ExpressionAst::new(x(26_000), vec![state_read(26_000, OFFSET)]).expect("AST");
    for b in [
        binding(
            120,
            background(TOGGLE_ROOT),
            if_state_values(27_000, ON, color(0.0, 0.8, 0.2), color(0.6, 0.6, 0.6)),
            ExpressionType::Color,
            TOGGLE,
        ),
        binding(
            121,
            left(KNOB),
            if_state_values(27_100, ON, px(24.0), px(0.0)),
            ExpressionType::Length,
            TOGGLE,
        ),
        binding(122, width(KNOB), is_apple, ExpressionType::Length, TOGGLE),
        binding(220, top(SHEET_ROOT), offset, ExpressionType::Length, SHEET),
        binding(
            320,
            background(CARD_ROOT),
            context_pick,
            ExpressionType::Color,
            CARD,
        ),
        binding(
            1_020,
            background(level_root(1)),
            if_state_values(27_200, LIT, color(1.0, 0.8, 0.0), color(0.2, 0.2, 0.2)),
            ExpressionType::Color,
            level(1),
        ),
    ] {
        set.insert(b).expect("binding");
    }
    set
}

fn motions() -> MotionSet {
    let mut set = MotionSet::new();
    for spec in [
        motion(
            130,
            TOGGLE,
            vec![background(TOGGLE_ROOT), left(KNOB)],
            StartCondition::Changes {
                variable: variable(ON),
            },
            200.0,
            TimingFunction::EASE,
        ),
        motion(
            230,
            SHEET,
            vec![top(SHEET_ROOT)],
            StartCondition::Becomes {
                variable: variable(DRAGGING),
                value: TypedValue::Boolean(false),
            },
            600.0,
            TimingFunction::Spring {
                mass: 1.0,
                stiffness: 170.0,
                damping: 26.0,
                initial_velocity: 0.0,
            },
        ),
        motion(
            330,
            CARD,
            vec![background(CARD_ROOT)],
            StartCondition::Changes {
                variable: variable(DARK),
            },
            250.0,
            TimingFunction::Linear,
        ),
        motion(
            1_030,
            level(1),
            vec![background(level_root(1))],
            StartCondition::Changes {
                variable: variable(LIT),
            },
            150.0,
            TimingFunction::Linear,
        ),
    ] {
        set.insert(spec).expect("motion");
    }
    set
}

fn view_variants() -> ViewVariantModel {
    let mut model = ViewVariantModel::new(sid(VIEW));
    let alt = ViewVariableId::new(sid(ALT));
    ViewVariantCommand::CreateVariable(
        ViewVariable::new(
            alt,
            "alt".into(),
            TypeSpec::required(ExpressionType::Boolean),
            VariableValue::Value(TypedValue::Boolean(false)),
            [],
        )
        .expect("변수"),
    )
    .apply(&mut model)
    .expect("변수 command");
    let mut overrides = VariantOverrideSet::new();
    overrides.set_property(provision_value(P_LIGHT), color(1.0, 0.93, 0.8));
    ViewVariantCommand::CreateVariant(ViewVariant::new(
        ViewVariantId::new(sid(ALT_VARIANT)),
        VariantCondition::new().equals(alt, VariableValue::Value(TypedValue::Boolean(true))),
        overrides,
    ))
    .apply(&mut model)
    .expect("Variant command");
    model
}

/// fixture를 만듭니다. L10의 공개 포트는 포트 공개 plan을 transaction 하나씩으로 적용합니다.
pub fn world() -> World {
    let mut library = register_library();
    toggle_machine(&mut library);
    sheet_machine(&mut library);
    card_machine(&mut library);
    let mut doc = PrototypeDocument {
        library,
        bindings: bindings(),
        motions: motions(),
        context: context_set(),
        ..PrototypeDocument::default()
    };
    // L10: root Activate → 공개 Event `pressed`, root 배경 → 공개 Property `tint`.
    for request in [
        ExposeRequest::Event {
            component: component(level(10)),
            source: sid(level_root(10)),
            kind: EventKind::Activate,
            action: level_action(10),
            name: "pressed".into(),
            transition: level_transition(10),
        },
        ExposeRequest::PropertyInput {
            component: component(level(10)),
            target: background(level_root(10)),
            property: ComponentPropertyId::new(sid(TINT)),
            name: "tint".into(),
            value_type: ExpressionType::Color,
            default: literal(TINT + 1, color(0.3, 0.3, 0.9)),
            binding: BindingId::new(sid(TINT + 2)),
            reference_node: sid(TINT + 3),
        },
    ] {
        plan_expose(&doc, &request)
            .expect("공개 plan")
            .transaction
            .apply(&mut doc)
            .expect("공개 적용");
    }
    for i in (1..=9u64).rev() {
        chain_machine(&mut doc.library, i);
    }
    let mut model = SceneBuilder::new(sid(DOC), sid(PAGE), sid(VIEW), sid(ROOT))
        .instance(
            sid(TOGGLE_INSTANCE),
            sid(ROOT),
            ComponentInstancePayload::new(component(TOGGLE)),
        )
        .instance(
            sid(SHEET_INSTANCE),
            sid(ROOT),
            ComponentInstancePayload::new(component(SHEET)),
        )
        .instance(
            sid(CARD_INSTANCE),
            sid(ROOT),
            ComponentInstancePayload::new(component(CARD)),
        )
        .instance(
            sid(CHAIN_INSTANCE),
            sid(ROOT),
            ComponentInstancePayload::new(component(level(1))),
        )
        .build();
    model.replace_context(doc.context.clone());
    model.set_view_variants(view_variants()).expect("View 변수");
    World { model, doc }
}

/// 컴포넌트마다 정의 tree를 가진 scene 인스턴스 chain(Context 소비 site 계산용).
fn instance_chain(world: &World, component_id: StableId) -> Option<Vec<StableId>> {
    let scene = [
        (TOGGLE, TOGGLE_INSTANCE),
        (SHEET, SHEET_INSTANCE),
        (CARD, CARD_INSTANCE),
    ];
    if let Some((_, instance)) = scene.iter().find(|(c, _)| sid(*c) == component_id) {
        return Some(vec![sid(*instance)]);
    }
    let mut chain = vec![sid(CHAIN_INSTANCE)];
    for i in 1..=10u64 {
        if sid(level(i)) == component_id {
            return Some(chain);
        }
        chain.push(sid(level_nested(i)));
    }
    let _ = world;
    None
}

/// 모든 validator 진단(그래프 진단: expression·포트·상태 머신·MotionSpec, Context validator, View Variant model).
pub fn diagnostics(world: &World) -> Vec<String> {
    let mut out = Vec::new();
    let components: Vec<ComponentRef> = world
        .doc
        .library
        .iter()
        .map(|e| e.definition().reference())
        .collect();
    for c in components {
        for d in graph_diagnostics(&world.doc, c) {
            out.push(format!("{}: {} {}", c.id(), d.code, d.message));
        }
    }
    let consumers: Vec<ContextConsumer> = binding_consumers(&world.doc.bindings, |b| {
        let owner = world.doc.library.owner_of(b.target().root())?;
        let chain = instance_chain(world, owner.id())?;
        Some(ContextSite::virtual_node(chain, b.target().root()))
    })
    .into_iter()
    .map(|(_, c)| c)
    .collect();
    for d in validate_context(
        &world.model,
        &world.doc.library,
        &ContextKeys::new(world.model.context()),
        &consumers,
        &OwnerContextInputs { doc: &world.doc },
    ) {
        out.push(format!("context: {d:?}"));
    }
    if let Some(variants) = world.model.view_variants(sid(VIEW)) {
        for d in variants.diagnostics() {
            out.push(format!("variant: {d:?}"));
        }
    }
    out
}

/// L10 인스턴스 key(scene 인스턴스부터 바깥 → 안쪽).
pub fn leaf_instance() -> InstanceKey {
    let mut chain = vec![sid(CHAIN_INSTANCE)];
    for i in 1..=9u64 {
        chain.push(sid(level_nested(i)));
    }
    InstanceKey::chain(chain)
}
