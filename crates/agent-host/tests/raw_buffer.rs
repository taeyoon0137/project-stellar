//! 원문 보기 버퍼 (XXIX.2.12): 제어 문자 주입 무력화, 상한 유지·잘림 표시, 진단·snapshot에 내용 0, 원문 보기 준비의
//! 수신처 lock 점유, 실측.

mod support;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use stellar_agent_host::decoder::DecoderKind;
use stellar_agent_host::output::SessionOutput;
use stellar_agent_host::process::OutputSink;
use stellar_agent_host::raw::{RawBuffer, RawStream, DEFAULT_RAW_CAP_BYTES};
use stellar_agent_host::session::{
    AgentSession, AgentSessionId, SessionEffect, SessionEvent, SessionMode, UserStartRequest,
};
use support::*;

const SECRET_MARK: &str = "raw-content-marker-91b2";

#[test]
fn injected_controls_are_preserved_raw_and_neutralized_for_display() {
    let s = setup(
        "raw-ctl",
        "codex",
        &format!(
            "{OK_PROBES_CODEX}[session]\nout \\x1b]0;{SECRET_MARK}\\x07\\x1b[2J\\x1b[31mred\\r\\n\nerr \\x1b[?1049h\\x00\\x7f\\n\nout not json\\n\nexit 0\n"
        ),
    );
    let v = FixtureVerifier::accepting();
    let pass = run_preflight(&s.profile, &s.target, &v, &s.home, &s.scratch).unwrap();
    let output = output_for(&s.profile);
    pass.launch("x".into(), None, output.clone())
        .unwrap()
        .wait();
    let raw = output.raw_bytes();
    // 표준 출력과 표준 오류는 도착 순서대로 섞이므로 맨 앞이 어느 쪽인지는 정해져 있지 않습니다.
    assert!(raw.windows(4).any(|w| w == b"\x1b]0;"));
    assert!(raw.windows(8).any(|w| w == b"\x1b[?1049h"));
    let shown = output.raw_display_text();
    assert!(
        !shown
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t'),
        "{shown:?}"
    );
    assert!(shown.contains('\u{241b}'));
    // 디코드가 실패해도 원문은 보존됩니다.
    assert!(output.decode_failure().is_some());
    assert!(shown.contains("not json"));
    // Debug·진단 표현에 내용 0.
    assert!(!format!("{output:?}").contains(SECRET_MARK));
    assert!(!format!("{:?}", output.raw_stats()).contains(SECRET_MARK));
    // 세션 종료 진단 기록에도 내용 0(id·duration·code만).
    let mut session = AgentSession::start_by_user(UserStartRequest {
        session: AgentSessionId(5),
        mode: SessionMode::ReadOnly,
        now_ms: 0,
        reconnect_grace_ms: 1,
    });
    let effects = session.apply(SessionEvent::ProcessExited, 3).unwrap();
    for effect in effects {
        if let SessionEffect::RecordDiagnostic(d) = effect {
            assert!(!d.to_string().contains(SECRET_MARK));
        }
    }
}

#[test]
fn overflow_keeps_memory_cap_and_marks_truncation() {
    let mut buffer = RawBuffer::with_cap(1024 * 1024);
    let chunk = vec![b'y'; 64 * 1024];
    for _ in 0..64 {
        buffer.push(RawStream::Stdout, &chunk);
        buffer.push(RawStream::Stderr, b"e\n");
        assert!(buffer.len() <= buffer.cap());
    }
    assert!(buffer.truncated());
    assert_eq!(buffer.received(), 64 * (64 * 1024 + 2));
    assert_eq!(buffer.dropped() + buffer.len() as u64, buffer.received());
    assert!(buffer.snapshot().display_text().starts_with("[앞부분 "));
}

/// 원문 보기 표시 텍스트 준비가 수신처 lock 안에서 변환하지 않습니다(ADR-0092 개정, 아키텍처 §6.3 단일 점유 2 ms). 상한을
/// 넘는 출력이 흐르는 동안 표시 텍스트를 여러 번 준비해도 lock 한 번 점유 최대가 준비 한 번보다 훨씬 짧습니다. lock 안에서
/// 하는 일은 받은 조각 추가와 snapshot(block `Arc` 복사)뿐입니다.
///
/// 잰 점유에는 lock을 쥔 thread가 CPU를 빼앗긴 시간도 들어가 바쁜 장비에서는 2 ms를 몇 ms 넘습니다. 변환이 lock 안에 있으면
/// 점유가 준비 시간 이상이므로, 2 ms를 넘은 점유는 가장 빠른 준비의 1/10과 비교합니다.
///
/// 출력은 디코드하지 않는 stderr로 흘립니다. stdout 디코드는 원문 보기와 무관한 수신 처리이고 debug build에서 64 KiB
/// 조각당 수 ms라, 디코드를 포함한 부하의 lock 점유는 스트리밍 게이트(XXIX.6.7)가 release build로 잽니다.
#[test]
fn raw_view_preparation_keeps_receiver_lock_short_while_output_overflows() {
    const LOCK_HOLD_LIMIT: Duration = Duration::from_millis(2);
    const PREPARES: usize = 4;
    let output = Arc::new(SessionOutput::new(
        DecoderKind::CodexExecJsonlV1,
        DEFAULT_RAW_CAP_BYTES,
    ));
    let chunk: Vec<u8> = b"line \x1b[31mred\x1b[0m\ttab\n"
        .iter()
        .copied()
        .cycle()
        .take(64 * 1024)
        .collect();
    for _ in 0..=DEFAULT_RAW_CAP_BYTES / chunk.len() {
        output.on_output(RawStream::Stderr, &chunk);
    }
    assert!(output.raw_stats().dropped > 0);
    let stop = Arc::new(AtomicBool::new(false));
    let reader = {
        let (output, stop, chunk) = (output.clone(), stop.clone(), chunk.clone());
        std::thread::spawn(move || {
            let mut pushed = 0u64;
            while !stop.load(Ordering::Relaxed) {
                output.on_output(RawStream::Stderr, &chunk);
                pushed += chunk.len() as u64;
                std::thread::sleep(Duration::from_micros(200));
            }
            pushed
        })
    };
    let _ = output.take_max_lock_hold();
    let start = output.raw_stats().received;
    let mut prepared = 0;
    let mut slowest = Duration::ZERO;
    let mut fastest = Duration::MAX;
    // 준비 횟수를 채우고, 그동안 상한보다 많이 흘렀을 때까지 준비합니다.
    while prepared < PREPARES || output.raw_stats().received - start <= DEFAULT_RAW_CAP_BYTES as u64
    {
        let t0 = Instant::now();
        let text = output.raw_display_text();
        let took = t0.elapsed();
        slowest = slowest.max(took);
        fastest = fastest.min(took);
        prepared += 1;
        assert!(text.starts_with("[앞부분 "));
        assert!(!text
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t'));
    }
    stop.store(true, Ordering::Relaxed);
    let pushed = reader.join().unwrap();
    let held = output.take_max_lock_hold();
    let stats = output.raw_stats();
    assert!(stats.len <= stats.cap);
    assert!(pushed > DEFAULT_RAW_CAP_BYTES as u64);
    eprintln!("lock 한 번 점유 최대 {held:?}, 표시 텍스트 준비 {prepared}회 최대 {slowest:?}, 흘린 {pushed} byte");
    let limit = LOCK_HOLD_LIMIT.max(fastest / 10);
    assert!(
        held <= limit,
        "lock 한 번 점유 최대 {held:?} > {limit:?} (표시 텍스트 준비 {prepared}회, 최대 {slowest:?}, 흘린 {pushed} byte)"
    );
}

#[test]
fn measure_default_cap_cost() {
    // 상한 값 실측 근거: 기본 상한(8 MiB)을 64 KiB 조각으로 4배 넘게 채우는 비용, snapshot(수신처 lock 안 비용)과
    // 표시 텍스트 준비(lock 밖 비용).
    let mut buffer = RawBuffer::with_cap(DEFAULT_RAW_CAP_BYTES);
    let chunk = vec![b'z'; 64 * 1024];
    let started = Instant::now();
    for _ in 0..(4 * DEFAULT_RAW_CAP_BYTES / chunk.len()) {
        buffer.push(RawStream::Stdout, &chunk);
    }
    let append = started.elapsed();
    let started = Instant::now();
    let snapshot = buffer.snapshot();
    let snap = started.elapsed();
    let started = Instant::now();
    let text = snapshot.display_text();
    let display = started.elapsed();
    assert_eq!(buffer.len(), DEFAULT_RAW_CAP_BYTES);
    assert!(text.len() >= DEFAULT_RAW_CAP_BYTES);
    eprintln!(
        "raw cap {} MiB: 32 MiB append {append:?}, snapshot {snap:?}, display_text {display:?}",
        DEFAULT_RAW_CAP_BYTES / (1024 * 1024)
    );
}
