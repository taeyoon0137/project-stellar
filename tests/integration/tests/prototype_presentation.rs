//! View presentation 단위 프리뷰 (XXX.4.3): View 변수 assignment와 Target Profile 환경을 고정해 실행합니다.
//! 검증 기준: 같은 View의 두 presentation 프리뷰가 서로 독립된 state를 가짐.

mod prototype_common;

use prototype_common::*;
use stellar_core_types::typed_value::TypedValue;
use stellar_core_types::value::Vec2;
use stellar_document::context::fixtures::sid;
use stellar_document::context::set::ContextKeys;
use stellar_document::view_variant::condition::Assignment;
use stellar_document::view_variant::presentation::PresentationCanvas;
use stellar_document::view_variant::variable::{VariableValue, ViewVariableId};
use stellar_expressions::ast::EnvironmentKey;
use stellar_expressions::environment::EvaluationEnvironment;
use stellar_prototype::gesture::PointerInput;
use stellar_prototype::presentation::{
    FixedEnvironment, PresentationError, PresentationInput, PresentationPreview,
};
use stellar_prototype::session::{SessionConfig, TickInput};
use stellar_target_profile::environment::ProfileEnvironment;
use stellar_target_profile::overrides::ProfileOverrideSet;
use stellar_target_profile::profile::TargetProfileId;
use stellar_target_profile::registry::ProfileRegistryVersion;
use stellar_target_profile::spec::{
    ApplePlatform, AppleProfile, DottedVersion, ProfileSpec, TargetProfile,
};

fn tap(instance: u64, source: u64) -> [Vec<PresentationInput>; 2] {
    let input = |input| PresentationInput {
        instance: sid(instance),
        input: TickInput::Pointer {
            source: sid(source),
            input,
        },
    };
    [
        vec![input(PointerInput::Down { x: 1.0, y: 1.0 })],
        vec![input(PointerInput::Up { x: 1.0, y: 1.0 })],
    ]
}

fn on_of(preview: &PresentationPreview<'_>) -> Option<TypedValue> {
    let session = preview.session(sid(TOGGLE_INSTANCE)).unwrap();
    session
        .state(session.root())
        .unwrap()
        .get(&variable(ON))
        .cloned()
        .flatten()
}

fn alt(on: bool) -> Assignment {
    Assignment::new().with(
        ViewVariableId::new(sid(ALT)),
        VariableValue::Value(TypedValue::Boolean(on)),
    )
}

fn apple() -> TargetProfile {
    TargetProfile::new(
        TargetProfileId::new("ios-app").unwrap(),
        ProfileRegistryVersion::parse("1").unwrap(),
        ProfileSpec::Apple(AppleProfile {
            platform: ApplePlatform::Ios,
            minimum_os: DottedVersion::new(17, 4, 0),
        }),
    )
}

/// Target Profile 환경 값 → 표현식 평가 환경(key 번호가 같음, 상수 대조는 `constant_copies.rs`).
fn profile_environment(profile: Option<&TargetProfile>) -> EvaluationEnvironment {
    let values = ProfileEnvironment::for_profile(profile);
    EvaluationEnvironment::from_values(
        values
            .values()
            .iter()
            .map(|(code, value)| (EnvironmentKey::new(code.0), value.clone())),
    )
    .unwrap()
}

#[test]
fn two_presentations_of_one_view_have_independent_state() {
    // 검증 기준(XXX.4.3): 같은 View의 두 presentation 프리뷰가 서로 독립된 state를 가짐.
    let world = world();
    let mut canvas = PresentationCanvas::new();
    canvas.register(world.model.view_variants(sid(VIEW)).unwrap().clone());
    let a = canvas
        .place(sid(VIEW), alt(false), Vec2::new(0.0, 0.0).unwrap())
        .unwrap();
    let b = canvas
        .place(sid(VIEW), alt(false), Vec2::new(800.0, 0.0).unwrap())
        .unwrap();
    let (pa, pb) = (canvas.get(a).unwrap(), canvas.get(b).unwrap());
    assert!(pa.shares_definition_with(pb));
    let open = |p| {
        PresentationPreview::open(
            world.preview(),
            p,
            FixedEnvironment::default(),
            SessionConfig::default(),
        )
        .unwrap()
    };
    let mut first = open(pa);
    let mut second = open(pb);
    assert_eq!(first.trace_bytes(), second.trace_bytes());
    for inputs in tap(TOGGLE_INSTANCE, TOGGLE_ROOT) {
        first.advance(inputs);
        second.advance(Vec::new());
    }
    assert_eq!(on_of(&first), Some(TypedValue::Boolean(true)));
    assert_eq!(on_of(&second), Some(TypedValue::Boolean(false)));
    // 같은 View라도 상태 store·입력 로그·값 trace가 따로입니다.
    let log =
        |p: &PresentationPreview<'_>| p.session(sid(TOGGLE_INSTANCE)).unwrap().input_log().len();
    assert_eq!((log(&first), log(&second)), (2, 0));
    assert_ne!(first.trace_bytes(), second.trace_bytes());
    // 같은 presentation의 인스턴스끼리도 독립입니다(토글 탭이 카드 상태를 바꾸지 않음).
    let card = first.session(sid(CARD_INSTANCE)).unwrap();
    assert_eq!(
        card.state(card.root()).unwrap().get(&variable(DARK)),
        Some(&Some(TypedValue::Boolean(false)))
    );
}

#[test]
fn assignment_is_fixed_per_presentation() {
    let world = world();
    let open = |assignment| {
        PresentationPreview::open_assignment(
            world.preview(),
            sid(VIEW),
            None,
            assignment,
            FixedEnvironment::default(),
            SessionConfig::default(),
        )
        .unwrap()
    };
    let plain = open(alt(false));
    let branded = open(alt(true));
    let card_background = |p: &PresentationPreview<'_>| {
        p.session(sid(CARD_INSTANCE))
            .unwrap()
            .displayed(&background(CARD_ROOT))
            .cloned()
            .flatten()
    };
    // alt=false: View root provision 값, alt=true: Variant가 provision 값을 바꿉니다.
    assert_eq!(card_background(&plain), Some(color(0.94, 0.94, 0.94)));
    assert_eq!(card_background(&branded), Some(color(1.0, 0.93, 0.8)));
    assert_eq!(branded.resolution().matched.len(), 1);
    // assignment 없는 변수는 default(false)입니다.
    assert_eq!(
        card_background(&open(Assignment::new())),
        card_background(&plain)
    );
    // View 변수에 없는 assignment는 거부합니다.
    let bogus = Assignment::new().with(
        ViewVariableId::new(sid(12_345)),
        VariableValue::Value(TypedValue::Boolean(true)),
    );
    assert!(matches!(
        PresentationPreview::open_assignment(
            world.preview(),
            sid(VIEW),
            None,
            bogus,
            FixedEnvironment::default(),
            SessionConfig::default(),
        )
        .err(),
        Some(PresentationError::Assignment(_))
    ));
}

#[test]
fn target_profile_environment_is_fixed() {
    let world = world();
    let knob_width = |p: &PresentationPreview<'_>| {
        p.session(sid(TOGGLE_INSTANCE))
            .unwrap()
            .displayed(&width(KNOB))
            .cloned()
            .flatten()
    };
    let generic = PresentationPreview::open_assignment(
        world.preview(),
        sid(VIEW),
        None,
        alt(true),
        FixedEnvironment {
            profile: None,
            environment: profile_environment(None),
            context: None,
        },
        SessionConfig::default(),
    )
    .unwrap();
    // Target Profile override를 넣은 Context는 ops 경로(profile → variant 우선순위)로 만듭니다.
    let profile = apple();
    let variants = generic.resolution().clone();
    let resolved = stellar_ops::context::resolve_context_overrides(
        world.model.context(),
        &ContextKeys::new(world.model.context()),
        &ProfileOverrideSet::new(),
        &profile,
        &variants,
    )
    .unwrap();
    let mut on_apple = PresentationPreview::open_assignment(
        world.preview(),
        sid(VIEW),
        None,
        alt(true),
        FixedEnvironment {
            profile: Some(profile.id.as_str().to_owned()),
            environment: profile_environment(Some(&profile)),
            context: Some(resolved.context),
        },
        SessionConfig::default(),
    )
    .unwrap();
    assert_eq!(knob_width(&generic), Some(px(20.0)));
    assert_eq!(knob_width(&on_apple), Some(px(28.0)));
    // profile override가 없으면 ops 경로 Context와 문서 함수 경로(Variant 값만)의 카드 값이 같습니다.
    let card = |p: &PresentationPreview<'_>| {
        p.session(sid(CARD_INSTANCE))
            .unwrap()
            .displayed(&background(CARD_ROOT))
            .cloned()
            .flatten()
    };
    assert_eq!(card(&generic), card(&on_apple));
    // 환경은 세션 동안 바뀌지 않습니다(tick이 지나도 profile 값 유지).
    for _ in 0..30 {
        on_apple.advance(Vec::new());
    }
    assert_eq!(knob_width(&on_apple), Some(px(28.0)));
    assert_eq!(on_apple.environment().profile.as_deref(), Some("ios-app"));
}

#[test]
fn previewing_does_not_change_the_document() {
    let world = world();
    let before = world.doc.state_bytes();
    let model_before = world.model.to_records().unwrap();
    let mut preview = PresentationPreview::open_assignment(
        world.preview(),
        sid(VIEW),
        None,
        alt(true),
        FixedEnvironment::default(),
        SessionConfig::default(),
    )
    .unwrap();
    for inputs in tap(TOGGLE_INSTANCE, TOGGLE_ROOT)
        .into_iter()
        .chain(tap(CARD_INSTANCE, CARD_ROOT))
    {
        preview.advance(inputs);
    }
    drop(preview);
    assert_eq!(world.doc.state_bytes(), before);
    assert_eq!(world.model.to_records().unwrap(), model_before);
}

#[test]
fn unknown_view_and_hidden_instances() {
    let world = world();
    assert!(matches!(
        PresentationPreview::open_assignment(
            world.preview(),
            sid(4_444),
            None,
            Assignment::new(),
            FixedEnvironment::default(),
            SessionConfig::default(),
        )
        .err(),
        Some(PresentationError::UnknownView { .. })
    ));
    // 세션이 없는 인스턴스에 보낸 입력은 버리고 셉니다.
    let mut preview = PresentationPreview::open_assignment(
        world.preview(),
        sid(VIEW),
        None,
        Assignment::new(),
        FixedEnvironment::default(),
        SessionConfig::default(),
    )
    .unwrap();
    let report = preview.advance(vec![PresentationInput {
        instance: sid(ROOT),
        input: TickInput::Pointer {
            source: sid(ROOT),
            input: PointerInput::Enter,
        },
    }]);
    assert_eq!(report.dropped_inputs, 1);
    assert_eq!(report.sessions.len(), 4);
}
