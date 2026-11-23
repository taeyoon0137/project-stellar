//! 프로토타입 통합 fixture (XXX.6.1): motion 토글 버튼, drag sheet, Context 테마 전환 카드, 10단계 nested component
//! 공개 포트 연결. 검증 기준: validator 0 오류, 재생 trace byte-identical.

mod prototype_common;

use prototype_common::*;
use stellar_core_types::typed_value::TypedValue;
use stellar_document::context::fixtures::sid;
use stellar_document::view_variant::condition::Assignment;
use stellar_prototype::gesture::PointerInput;
use stellar_prototype::presentation::{FixedEnvironment, PresentationInput, PresentationPreview};
use stellar_prototype::recording::{record_view, replay_view, subject_bytes, PreviewRecording};
use stellar_prototype::session::{SessionConfig, TickInput};
use stellar_runtime::preview_recording::subject_hash;

fn pointer(instance: u64, source: u64, input: PointerInput) -> PresentationInput {
    PresentationInput {
        instance: sid(instance),
        input: TickInput::Pointer {
            source: sid(source),
            input,
        },
    }
}

fn down(x: f32, y: f32) -> PointerInput {
    PointerInput::Down { x, y }
}

fn up(x: f32, y: f32) -> PointerInput {
    PointerInput::Up { x, y }
}

/// tick마다 입력 목록(index 0 = tick 1).
pub fn script() -> Vec<Vec<PresentationInput>> {
    let mut s: Vec<Vec<PresentationInput>> = vec![Vec::new(); 160];
    // 토글 탭.
    s[1] = vec![pointer(TOGGLE_INSTANCE, TOGGLE_ROOT, down(2.0, 2.0))];
    s[3] = vec![pointer(TOGGLE_INSTANCE, TOGGLE_ROOT, up(2.0, 2.0))];
    // sheet handle drag: 아래로 80px 끌고 놓기.
    s[10] = vec![pointer(SHEET_INSTANCE, HANDLE, down(0.0, 0.0))];
    s[11] = vec![pointer(
        SHEET_INSTANCE,
        HANDLE,
        PointerInput::Move { x: 0.0, y: 10.0 },
    )];
    s[12] = vec![pointer(
        SHEET_INSTANCE,
        HANDLE,
        PointerInput::Move { x: 0.0, y: 40.0 },
    )];
    s[13] = vec![pointer(
        SHEET_INSTANCE,
        HANDLE,
        PointerInput::Move { x: 0.0, y: 80.0 },
    )];
    s[14] = vec![pointer(SHEET_INSTANCE, HANDLE, up(0.0, 80.0))];
    // 카드 탭(테마 전환).
    s[20] = vec![pointer(CARD_INSTANCE, CARD_ROOT, down(5.0, 5.0))];
    s[21] = vec![pointer(CARD_INSTANCE, CARD_ROOT, up(5.0, 5.0))];
    // 10단계 안쪽 L10 버튼 탭.
    s[30] = vec![PresentationInput {
        instance: sid(CHAIN_INSTANCE),
        input: TickInput::InstancePointer {
            instance: leaf_instance(),
            source: sid(level_root(10)),
            input: down(1.0, 1.0),
        },
    }];
    s[31] = vec![PresentationInput {
        instance: sid(CHAIN_INSTANCE),
        input: TickInput::InstancePointer {
            instance: leaf_instance(),
            source: sid(level_root(10)),
            input: up(1.0, 1.0),
        },
    }];
    s
}

fn length(value: Option<&Option<TypedValue>>) -> f32 {
    match value {
        Some(Some(TypedValue::Length(l))) => l.get(),
        other => panic!("길이 아님: {other:?}"),
    }
}

fn run<'a>(world: &'a World, assignment: Assignment) -> PresentationPreview<'a> {
    let mut preview = PresentationPreview::open_assignment(
        world.preview(),
        sid(VIEW),
        None,
        assignment,
        FixedEnvironment::default(),
        SessionConfig::default(),
    )
    .expect("presentation");
    for inputs in script() {
        preview.advance(inputs);
    }
    preview
}

#[test]
fn fixture_has_no_validator_errors() {
    // 검증 기준(XXX.6.1): validator 0 오류.
    let world = world();
    assert_eq!(diagnostics(&world), Vec::<String>::new());
    // validator가 실제로 잡는지: 카드의 Context requirement를 빼면 선언 없는 소비 진단이 나옵니다.
    let mut broken = prototype_common::world();
    let mut context = broken.model.context().clone();
    assert!(context.remove_requirement(sid(CARD), sid(SURFACE_DARK)));
    broken.model.replace_context(context.clone());
    broken.doc.context = context;
    assert!(!diagnostics(&broken).is_empty());
    // 10단계 chain이 실제로 펼쳐지고(scene 인스턴스 + nested 9) 공개 포트가 이어져 있습니다.
    let preview = PresentationPreview::open_assignment(
        world.preview(),
        sid(VIEW),
        None,
        Assignment::new(),
        FixedEnvironment::default(),
        SessionConfig::default(),
    )
    .unwrap();
    assert_eq!(preview.instances().count(), 4);
    assert_eq!(
        preview
            .session(sid(CHAIN_INSTANCE))
            .unwrap()
            .instances()
            .count(),
        10
    );
}

#[test]
fn fixture_behaves_and_replays_byte_identically() {
    // 검증 기준(XXX.6.1): 재생 trace byte-identical.
    let world = world();
    let preview = run(&world, Assignment::new());

    // 토글: on, knob이 24px로 끝났습니다.
    let toggle = preview.session(sid(TOGGLE_INSTANCE)).unwrap();
    assert_eq!(
        toggle.state(toggle.root()).unwrap().get(&variable(ON)),
        Some(&Some(TypedValue::Boolean(true)))
    );
    assert_eq!(length(toggle.displayed(&left(KNOB))), 24.0);
    // sheet: 놓은 뒤 spring으로 0px에 돌아왔습니다.
    let sheet = preview.session(sid(SHEET_INSTANCE)).unwrap();
    assert_eq!(length(sheet.displayed(&top(SHEET_ROOT))), 0.0);
    // 카드: dark, 배경은 View root provision의 dark 값입니다.
    let card = preview.session(sid(CARD_INSTANCE)).unwrap();
    assert_eq!(
        card.displayed(&background(CARD_ROOT)),
        Some(&Some(color(0.12, 0.12, 0.12)))
    );
    // 10단계: L10 탭이 L1의 `lit`을 뒤집었습니다.
    let chain = preview.session(sid(CHAIN_INSTANCE)).unwrap();
    assert_eq!(
        chain.state(chain.root()).unwrap().get(&variable(LIT)),
        Some(&Some(TypedValue::Boolean(true)))
    );
    assert_eq!(
        chain.displayed(&background(level_root(1))),
        Some(&Some(color(1.0, 0.8, 0.0)))
    );

    // 기록 → 텍스트 → 읽기 → 재생.
    let subject = stellar_prototype::recording::RecordingSubject::View {
        view: sid(VIEW),
        assignment: Vec::new(),
    };
    let hash = subject_hash(&subject_bytes(world.preview(), &subject, None));
    let recording = record_view(&preview, &world.model, SessionConfig::default(), hash);
    assert_eq!(recording.ticks, 160);
    let text = recording.to_text();
    let parsed = PreviewRecording::parse(&text).expect("읽기");
    assert_eq!(parsed, recording);
    let replayed = replay_view(world.preview(), &parsed, hash, None).expect("재생");
    assert!(!preview.trace_bytes().is_empty());
    assert_eq!(replayed.trace_bytes(), preview.trace_bytes());
    // 다시 만든 같은 fixture에서도 같습니다.
    let again = world_again_trace();
    assert_eq!(again, preview.trace_bytes());
}

fn world_again_trace() -> Vec<u8> {
    let world = world();
    let trace = run(&world, Assignment::new()).trace_bytes();
    trace
}

#[test]
fn drag_sheet_follows_the_pointer_then_springs_back() {
    let world = world();
    let mut preview = PresentationPreview::open_assignment(
        world.preview(),
        sid(VIEW),
        None,
        Assignment::new(),
        FixedEnvironment::default(),
        SessionConfig::default(),
    )
    .unwrap();
    let script = script();
    for inputs in script.iter().take(14).cloned() {
        preview.advance(inputs);
    }
    // drag 중에는 motion 없이 끝값을 따라갑니다(누른 위치에서 80px).
    let sheet = preview.session(sid(SHEET_INSTANCE)).unwrap();
    assert_eq!(length(sheet.displayed(&top(SHEET_ROOT))), 80.0);
    // 놓은 다음 tick부터 spring이 0으로 되돌립니다(중간 값은 0과 80 사이).
    let report = preview.advance(script[14].clone());
    assert_eq!(
        report.sessions[&sid(SHEET_INSTANCE)].motions_started.len(),
        1
    );
    for _ in 0..6 {
        preview.advance(Vec::new());
    }
    let mid = length(
        preview
            .session(sid(SHEET_INSTANCE))
            .unwrap()
            .displayed(&top(SHEET_ROOT)),
    );
    assert!(mid > 0.0 && mid < 80.0, "{mid}");
}
