//! 프리뷰 입력 기록 형식과 컴포넌트 재생 (XXX.4.2).

mod preview_support;
mod support;

use preview_support::*;
use stellar_core_types::typed_value::TypedValue;
use stellar_document::definitions::DocumentDefinition;
use stellar_document::model::DocumentModel;
use stellar_expressions::environment::{EvaluationEnvironment, REDUCED_MOTION};
use stellar_prototype::presentation::PreviewDocument;
use stellar_prototype::recording::{
    record_component, replay_component, subject_bytes, PreviewRecording, RecordingSubject,
    ReplayError, RECORDING_HEADER,
};
use stellar_prototype::session::{
    PreviewSession, SessionConfig, SessionOptions, SessionSubject, TickInput,
};
use support::*;

/// 시험용 hash(호스트는 SHA-256을 씁니다. 여기서는 재생이 같은 값을 비교하는지만 봅니다).
fn digest(bytes: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (i, b) in bytes.iter().enumerate() {
        out[i % 32] = out[i % 32].wrapping_mul(31).wrapping_add(*b);
    }
    out
}

fn recorded(doc: &stellar_prototype::edit::PrototypeDocument) -> (PreviewRecording, Vec<u8>) {
    let mut s = session(doc, SessionConfig::default());
    for inputs in script() {
        s.advance(inputs);
    }
    let model = DocumentModel::new(DocumentDefinition::new(sid(9_000), "doc".into()));
    let bytes = subject_bytes(
        PreviewDocument {
            model: &model,
            library: &doc.library,
            tokens: &doc.tokens,
            bindings: &doc.bindings,
            motions: &doc.motions,
        },
        &RecordingSubject::Component(toggle()),
        None,
    );
    let recording = record_component(&s, toggle(), SessionConfig::default(), digest(&bytes));
    (recording, s.trace_bytes().to_vec())
}

#[test]
fn record_then_replay_gives_byte_identical_trace() {
    // 검증 기준(XXX.4.2): 기록→재생 trace byte-identical.
    let doc = document();
    let (recording, trace) = recorded(&doc);
    assert_eq!(recording.ticks, 40);
    assert_eq!(recording.inputs.len(), 4);
    let text = recording.to_text();
    assert!(text.starts_with(RECORDING_HEADER));
    let parsed = PreviewRecording::parse(&text).expect("읽기");
    assert_eq!(parsed, recording);
    assert_eq!(parsed.to_text(), text);
    let replayed = replay_component(
        &doc.library,
        &doc.tokens,
        &doc.bindings,
        &doc.motions,
        &parsed,
        recording.subject_hash,
    )
    .expect("재생");
    assert_eq!(replayed.trace_bytes(), trace.as_slice());
}

#[test]
fn replay_refuses_a_changed_subject() {
    let doc = document();
    let (recording, _) = recorded(&doc);
    let mut other = recording.subject_hash;
    other[0] ^= 1;
    let error = replay_component(
        &doc.library,
        &doc.tokens,
        &doc.bindings,
        &doc.motions,
        &recording,
        other,
    )
    .err()
    .expect("거부");
    assert!(matches!(error, ReplayError::SubjectChanged { .. }));
}

#[test]
fn environment_values_are_recorded_and_replayed() {
    let doc = document();
    let environment = EvaluationEnvironment::new()
        .with(REDUCED_MOTION, TypedValue::Boolean(true))
        .unwrap();
    let mut s = PreviewSession::open(
        &doc.library,
        &doc.tokens,
        &doc.bindings,
        &doc.motions,
        SessionSubject::component(&doc.library, toggle()),
        SessionOptions {
            config: SessionConfig::default(),
            environment: &environment,
            context: None,
        },
    )
    .unwrap();
    for inputs in script() {
        s.advance(inputs);
    }
    let recording = record_component(&s, toggle(), SessionConfig::default(), [7; 32]);
    assert_eq!(
        recording.environment,
        vec![(REDUCED_MOTION, TypedValue::Boolean(true))]
    );
    let text = recording.to_text();
    assert!(text.contains("environment reduced_motion "), "{text}");
    let parsed = PreviewRecording::parse(&text).unwrap();
    let replayed = replay_component(
        &doc.library,
        &doc.tokens,
        &doc.bindings,
        &doc.motions,
        &parsed,
        [7; 32],
    )
    .unwrap();
    assert_eq!(replayed.trace_bytes(), s.trace_bytes());
    // reduced motion이 켜진 재생과 꺼진 재생은 trace가 다릅니다(환경이 실제로 고정됨).
    let (plain, _) = recorded(&doc);
    let plain_replay = replay_component(
        &doc.library,
        &doc.tokens,
        &doc.bindings,
        &doc.motions,
        &plain,
        plain.subject_hash,
    )
    .unwrap();
    assert_ne!(plain_replay.trace_bytes(), s.trace_bytes());
}

#[test]
fn non_canonical_or_malformed_recordings_are_rejected() {
    let doc = document();
    let (recording, _) = recorded(&doc);
    let text = recording.to_text();
    // 정규형이 아닌 수(1.0), 대문자 id, 모르는 줄, 줄어드는 tick, 범위 밖 tick.
    let cases = [
        text.replacen(" down 1 1", " down 1.0 1", 1),
        text.replacen(
            &sid(ROOT).to_string(),
            &sid(ROOT).to_string().to_uppercase(),
            1,
        ),
        format!("{text}bogus line\n"),
        text.replacen("input 31 ", "input 0 ", 1),
        format!(
            "{text}input 41 {} event activate {} -\n",
            toggle().id(),
            sid(ROOT)
        ),
        text.replacen(RECORDING_HEADER, "stellar-replay v2", 1),
        text.replacen("ticks 40", "ticks 040", 1),
    ];
    for case in cases {
        assert_ne!(case, text);
        assert!(PreviewRecording::parse(&case).is_err(), "{case}");
    }
    // 주석·빈 줄은 무시합니다.
    let commented = format!("# 메모\n\n{text}");
    assert_eq!(PreviewRecording::parse(&commented).unwrap(), recording);
}

#[test]
fn instance_targeted_inputs_round_trip() {
    let doc = document();
    let mut s = session(&doc, SessionConfig::default());
    let root = s.root().clone();
    s.advance(vec![TickInput::InstanceEvent {
        instance: root.clone(),
        trigger: stellar_document::component::state_machine::Trigger::Event {
            kind: stellar_document::component::event::EventKind::Activate,
            source: sid(ROOT),
        },
        payload: None,
    }]);
    s.advance(vec![TickInput::InstancePointer {
        instance: root,
        source: sid(ROOT),
        input: stellar_prototype::gesture::PointerInput::Scroll { dx: -0.5, dy: 3.25 },
    }]);
    let recording = record_component(&s, toggle(), SessionConfig::default(), [1; 32]);
    let text = recording.to_text();
    assert!(text.contains("scroll -0.5 3.25"), "{text}");
    let parsed = PreviewRecording::parse(&text).unwrap();
    let replayed = replay_component(
        &doc.library,
        &doc.tokens,
        &doc.bindings,
        &doc.motions,
        &parsed,
        [1; 32],
    )
    .unwrap();
    assert_eq!(replayed.trace_bytes(), s.trace_bytes());
}

#[test]
fn reduced_motion_changes_during_the_session_are_recorded() {
    let doc = document();
    let mut s = session(&doc, SessionConfig::default());
    s.set_reduced_motion(true);
    let script = script();
    for (i, inputs) in script.into_iter().enumerate() {
        s.advance(inputs);
        if i == 11 {
            // 진행 중인 motion 도중에 끄고 켭니다.
            s.set_reduced_motion(false);
        }
        if i == 20 {
            s.set_reduced_motion(true);
        }
    }
    let recording = record_component(&s, toggle(), SessionConfig::default(), [3; 32]);
    assert_eq!(recording.motion_changes.len(), 3);
    assert_eq!(
        recording
            .motion_changes
            .iter()
            .map(|c| (c.tick, c.on))
            .collect::<Vec<_>>(),
        vec![(0, true), (12, false), (21, true)]
    );
    let text = recording.to_text();
    assert!(text.contains("reduced-motion 12 "), "{text}");
    let parsed = PreviewRecording::parse(&text).unwrap();
    assert_eq!(parsed, recording);
    let replayed = replay_component(
        &doc.library,
        &doc.tokens,
        &doc.bindings,
        &doc.motions,
        &parsed,
        [3; 32],
    )
    .unwrap();
    assert_eq!(replayed.trace_bytes(), s.trace_bytes());
    // input 줄은 reduced-motion 줄 앞에만 옵니다.
    let bad = format!(
        "{text}input 40 {} event activate {} -\n",
        toggle().id(),
        sid(ROOT)
    );
    assert!(PreviewRecording::parse(&bad).is_err());
}

#[test]
fn a_mid_session_change_does_not_rewrite_the_opening_environment() {
    // 열 때 꺼져 있던 reduced motion을 세션 중에 켜도, 기록의 환경 줄은 여는 순간의 값(꺼짐)이어야 합니다. 그렇지 않으면
    // 재생이 첫 tick부터 켜진 상태로 돌아 trace가 달라집니다.
    let doc = document();
    let mut s = session(&doc, SessionConfig::default());
    for (i, inputs) in script().into_iter().enumerate() {
        s.advance(inputs);
        if i == 11 {
            s.set_reduced_motion(true);
        }
    }
    assert_eq!(
        s.environment().value(REDUCED_MOTION),
        Some(TypedValue::Boolean(false)),
        "세션의 고정 환경은 여는 순간의 값입니다"
    );
    let recording = record_component(&s, toggle(), SessionConfig::default(), [5; 32]);
    assert_eq!(
        recording.environment,
        vec![(REDUCED_MOTION, TypedValue::Boolean(false))]
    );
    let parsed = PreviewRecording::parse(&recording.to_text()).unwrap();
    let replayed = replay_component(
        &doc.library,
        &doc.tokens,
        &doc.bindings,
        &doc.motions,
        &parsed,
        [5; 32],
    )
    .unwrap();
    assert_eq!(replayed.trace_bytes(), s.trace_bytes());
}
