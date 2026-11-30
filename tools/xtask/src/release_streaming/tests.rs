//! 스트리밍 부하 성능 게이트 시험 (XXIX.6.7). 판정 기준값(예산) 통과는 기준 장비 release build에서만 근거이므로
//! 여기서는 측정 구조·판정 규칙을 확인합니다.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .to_path_buf()
}

fn budget() -> InteractionBudget {
    read_budget(&repo_root()).unwrap()
}

fn small_options(modes: Vec<ViewMode>) -> GateOptions {
    GateOptions {
        scenarios: vec![ReplayScenario::Pan, ReplayScenario::Hover],
        modes,
        samples: 20,
        fixture: FixtureSpec {
            size: 200,
            ..DEFAULT_FIXTURE
        },
        stream: StreamConfig {
            units: 1_000_000,
            ..StreamConfig::default()
        },
        source: Source::InProcess,
    }
}

/// 부하가 도는 동안 재생하고 UI poll·원문 상한·수신 진행을 잽니다(같은 수신처, 프로세스 없이).
#[test]
fn gate_measures_interaction_ui_memory_and_reception_under_load() {
    let options = small_options(vec![ViewMode::Chat, ViewMode::Raw]);
    let run = run_gate(&repo_root(), &options, &budget()).unwrap();
    assert_eq!(run.measures.len(), 4);
    for m in &run.measures {
        assert!(m.result.latency.count >= 20, "{:?}", m.scenario);
        assert!(m.ui.polls > 0);
        assert!(m.ui.items > 0, "채팅 경로가 부하에 들어 있어야 합니다");
        assert_eq!(m.ui.raw_over_cap, 0);
        assert!(m.ui.raw_max_len <= m.ui.raw_cap);
        assert!(m.received_bytes > 0);
        assert!(m.stream_alive, "측정 끝까지 출력이 이어져야 합니다");
        assert!(!m.decode_failed);
        assert_eq!(m.raw_view_prepares > 0, m.mode == ViewMode::Raw);
    }
    // sample 20개는 release gate의 최소 sample 수보다 적어 TooFewSamples로 실패합니다(판정이 sample 수를 봄).
    assert!(run
        .violations
        .iter()
        .any(|v| v.message.contains("인터랙션 계약 위반")));
    // 결과 JSON: 인터랙션 결과는 표준 성능 결과 형식(환경·fixture hash·profile 포함), 스트리밍 값은 측정마다.
    let environment = stellar_diagnostics::result::ResultEnvironment::new(
        &"0".repeat(40),
        stellar_diagnostics::result::HardwareProfile::new("Mac15,9", "Apple M3 Max", 36).unwrap(),
        "25A1",
        "0.0.0+test",
    )
    .unwrap();
    let json = result_json(&run, &environment, &budget(), &options);
    assert!(json.starts_with("{\"schema\":\"stellar.streaming-gate-result.v1\""));
    assert_eq!(
        json.matches(stellar_diagnostics::result::RESULT_SCHEMA)
            .count(),
        2,
        "보기 모드마다 표준 성능 결과 하나"
    );
    assert!(json.contains("\"model\": \"Mac15,9\""), "{json}");
    assert!(
        !json.contains("ResultEnvironment"),
        "Debug 표현을 쓰지 않음"
    );
    assert_eq!(json.matches("\"ui_polls\":").count(), 4);
    let chat = interaction_result(&run, ViewMode::Chat, &environment, &budget());
    assert_eq!(chat.scenarios.len(), 2);
    assert!(!chat.passed(), "sample 수 부족은 표준 gate에서도 실패");
    assert_eq!(chat.fixture.size, 200);
}

fn measure(budget: &InteractionBudget) -> Measure {
    let mut latency = stellar_diagnostics::analyzer::LatencyStats {
        count: budget.scenario_min_samples,
        ..Default::default()
    };
    latency.p50_nanos = 1_000_000;
    latency.p95_nanos = 2_000_000;
    latency.p99_nanos = 3_000_000;
    latency.max_nanos = 4_000_000;
    Measure {
        scenario: ReplayScenario::Pan,
        mode: ViewMode::Chat,
        result: ScenarioResult {
            kind: InteractionKind::Pan,
            required: true,
            latency,
            span_p99_nanos: [0; 5],
            traces: 0,
            scene_hash: 0,
            cache: CacheState::Warm,
            cache_observation: Default::default(),
            cache_consistent: true,
            setup_events: 0,
        },
        ui: UiMeasure {
            polls: 100,
            p99_nanos: 100_000,
            max_nanos: 200_000,
            items: 10,
            raw_max_len: 10,
            raw_cap: 100,
            raw_over_cap: 0,
            stalls: 0,
            max_gap_nanos: 0,
        },
        received_bytes: 1,
        elapsed_nanos: 1,
        stream_alive: true,
        decode_failed: false,
        raw_view_prepares: 0,
        raw_view_max_nanos: 0,
    }
}

/// 판정 규칙: 통과 측정은 위반 0, 항목마다 하나씩 어긋나면 그 위반이 납니다.
#[test]
fn judge_rules() {
    let budget = budget();
    let ok = measure(&budget);
    assert!(judge(&ok, &budget).is_empty(), "{:?}", judge(&ok, &budget));

    let mut slow_ui = ok.clone();
    slow_ui.ui.max_nanos = budget.thread_occupancy_max_us * 1_000 + 1;
    assert!(judge(&slow_ui, &budget)[0]
        .message
        .contains("UI 스레드 단일 점유"));

    let mut over_cap = ok.clone();
    over_cap.ui.raw_over_cap = 1;
    assert!(judge(&over_cap, &budget)[0].message.contains("원문 버퍼"));

    let mut stalled = ok.clone();
    stalled.ui.stalls = 1;
    assert!(judge(&stalled, &budget)[0].message.contains("수신 정지"));

    let mut ended = ok.clone();
    ended.stream_alive = false;
    assert!(judge(&ended, &budget)[0].message.contains("부하 밖"));

    let mut slow = ok.clone();
    slow.result.latency.max_nanos = budget.controllable_max_us * 1_000 + 1;
    assert!(judge(&slow, &budget)[0].message.contains("인터랙션 계약"));

    // Hover·Select는 §6.4 상한(8 ms)을 따로 봅니다. Pan은 같은 값이 통과입니다.
    let mut hover = ok.clone();
    hover.result.kind = InteractionKind::Hover;
    hover.result.latency.max_nanos = budget.hover_limit_us * 1_000 + 1;
    let v = judge(&hover, &budget);
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(v[0].message.contains("hover"));
    let mut pan = ok;
    pan.result.latency.max_nanos = budget.hover_limit_us * 1_000 + 1;
    assert!(judge(&pan, &budget).is_empty());
}

#[test]
fn stall_tracker_counts_episodes_but_not_after_close() {
    let t0 = Instant::now();
    let mut tracker = StallTracker::new(0, t0);
    tracker.observe(10, false, t0 + Duration::from_millis(5));
    tracker.observe(10, false, t0 + Duration::from_millis(50));
    assert_eq!(tracker.stalls, 0);
    tracker.observe(10, false, t0 + Duration::from_millis(200));
    tracker.observe(10, false, t0 + Duration::from_millis(300));
    assert_eq!(tracker.stalls, 1, "한 정지 구간은 한 번만 셉니다");
    tracker.observe(20, false, t0 + Duration::from_millis(310));
    tracker.observe(20, false, t0 + Duration::from_millis(500));
    assert_eq!(tracker.stalls, 2);
    // 출력이 끝난 뒤의 무진행은 정지가 아닙니다.
    let mut closed = StallTracker::new(5, t0);
    closed.observe(5, true, t0 + Duration::from_secs(5));
    assert_eq!(closed.stalls, 0);
}

/// 출력이 측정보다 먼저 끝나면 측정은 부하 밖이라 위반입니다.
#[test]
fn short_stream_is_reported_as_measurement_outside_load() {
    let mut options = small_options(vec![ViewMode::Chat]);
    options.scenarios = vec![ReplayScenario::Pan];
    options.samples = 200;
    options.stream = StreamConfig {
        units: 1,
        unit_bytes: 1024,
        ..StreamConfig::default()
    };
    let run = run_gate(&repo_root(), &options, &budget()).unwrap();
    assert!(!run.measures[0].stream_alive);
    assert!(run.violations.iter().any(|v| v.message.contains("부하 밖")));
}

#[test]
fn supported_scenarios_follow_core_replay() {
    let supported = supported_scenarios();
    assert!(supported.contains(&ReplayScenario::Pan));
    assert!(supported.contains(&ReplayScenario::Hover));
    assert!(!supported.contains(&ReplayScenario::TextEdit));
}
