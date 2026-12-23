//! `cargo xtask release-streaming-gate` — 에이전트 출력 스트리밍 부하 성능 게이트 (XXIX.6.7, ADR-0144 결정 9·10,
//! ADR-0170).
//!
//! ```text
//! cargo xtask release-streaming-gate [--double <stellar-agent-host-test-cli>] [--scenario <name>]...
//!     [--samples N] [--size N] [--mode chat|raw] [--out <result.json>] [--gate]
//! ```
//!
//! 테스트 대역이 최대 속도로 출력하는 동안(`stellar_bench_fixtures::agent_stream`) 캔버스 인터랙션 재생(XVI.2.2 core
//! replay: 문서 command → layout → scene → render graph)을 실행하고 다음을 판정합니다.
//!
//! 1. **인터랙션 계약**(§6.2\~6.4): 재생 결과가 release gate(p50·p95·p99·통제 가능 상한, sample 수)를 통과하고,
//!    Hover·Select는 §6.4 상한(hover limit)을 넘지 않습니다. 기준값은 `config/performance-budgets.yaml`입니다. 재생은
//!    `cargo xtask replay`와 같은 runner라 공간 인덱스 culling(가시 후보 계산)이 T4에 들어갑니다(ADR-0158 결정 4). 기본
//!    시나리오는 core replay가 실행할 수 있는 §38.1 시나리오와 §6.4 단일 속성 변경(`property-edit`, ADR-0170 결정 2)입니다.
//! 2. **UI 스레드 단일 점유**: 120 Hz UI 스레드가 frame마다 하는 일(새 채팅 item·신호·원문 통계 가져오기)의 한 번
//!    시간이 `thread_occupancy_max_us`(2 ms) 이하입니다. `raw` 모드는 worker 스레드가 100 ms마다 원문 보기 표시
//!    텍스트를 준비하는 동안 같은 판정을 합니다.
//! 3. **메모리 상한**: 모든 poll에서 원문 버퍼 길이가 상한 이하입니다.
//! 4. **출력 수신 정지 0**: 재생하는 동안 reader가 출력 조각을 처리하지 못한 구간(연속한 두 조각 처리 끝 사이,
//!    [`stellar_bench_fixtures::agent_stream::ReceptionClock`])이 [`STALL_LIMIT`]를 넘지 않고, 측정이 끝날 때까지
//!    출력이 계속되었습니다(부하 밖에서 잰 측정은 무효). 수신은 출력을 받는 쪽에서 잽니다. UI poll은 수신처와 같은
//!    lock을 기다리므로 UI 쪽 관찰은 lock 때문에 막힌 수신 정지를 놓칩니다.
//!
//! 판정과 별도로, 재생하는 동안 수신처 lock 한 번 점유 최대(reader 수신 처리·UI poll·원문 보기 snapshot, 기다린 시간 제외)를
//! 관찰값으로 냅니다. UI poll 한 번 시간 가운데 lock 보유와 lock 대기·스케줄링 지연을 나눠 보기 위한 값이고 판정하지 않습니다.
//!
//! `--double`이 없으면 xtask와 같은 profile로 `cargo build -p stellar-agent-host --bin stellar-agent-host-test-cli`를
//! 실행해 대역을 만듭니다. 결과 판정은 기준 장비(`REF-MAC`, release build)에서만 release 근거입니다. 종료 코드:
//! 0 성공(`--gate`면 판정 통과), 65 판정 실패, 64 입력 오류(fixture 명세가 허용 범위를 벗어난 경우 포함), 70 내부
//! 오류(fixture 생성 실패 포함). fixture 오류는 `cargo xtask replay`와 같은 규칙입니다(ADR-0170 결정 5).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use stellar_bench_fixtures::agent_stream::{StreamConfig, StreamLoad};
use stellar_diagnostics::analyzer::{percentile, release_gate, span_budget_warnings, GateScenario};
use stellar_diagnostics::budget::InteractionBudget;
use stellar_diagnostics::interaction::{CacheState, InteractionKind};
use stellar_diagnostics::latency_scenario::CoreReplay;
use stellar_diagnostics::result::{
    BuildProfile, FixtureIdentity, PerformanceResult, ResultEnvironment, ScenarioResult,
};

use crate::commands::EXIT_INTERNAL;
use crate::replay::file::{FixtureSpec, ReplayScenario};
use crate::replay::runner::{
    load_fixture, run_replay, standard_replay, DEFAULT_SAMPLES, FRAME_NANOS,
};
use crate::replay::{summarize, DEFAULT_FIXTURE};

/// 출력 수신 정지로 보는 무진행 구간.
pub const STALL_LIMIT: Duration = Duration::from_millis(100);

/// 원문 보기 표시 텍스트 준비 주기(`raw` 모드 worker).
pub const RAW_VIEW_PERIOD: Duration = Duration::from_millis(100);

/// 출력이 시작되기를 기다리는 상한.
pub const START_TIMEOUT: Duration = Duration::from_secs(10);

/// 결과 schema 이름.
pub const RESULT_SCHEMA: &str = "stellar.streaming-gate-result.v1";

/// UI 보기 모드.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    /// 채팅 보기만(원문 보기 닫힘).
    Chat,
    /// 원문 보기 열림(worker가 주기적으로 표시 텍스트 준비).
    Raw,
}

impl ViewMode {
    fn name(self) -> &'static str {
        match self {
            ViewMode::Chat => "chat",
            ViewMode::Raw => "raw",
        }
    }
}

/// 부하 출처.
#[derive(Debug, Clone)]
pub enum Source {
    /// 테스트 대역 실행 파일(제품 실행기).
    Double(PathBuf),
    /// 프로세스 없이 같은 수신처에 넣기(시험용).
    InProcess,
}

/// 게이트 설정.
#[derive(Debug, Clone)]
pub struct GateOptions {
    pub scenarios: Vec<ReplayScenario>,
    pub modes: Vec<ViewMode>,
    pub samples: u64,
    pub fixture: FixtureSpec,
    pub stream: StreamConfig,
    pub source: Source,
}

/// UI 스레드 측정.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UiMeasure {
    pub polls: u64,
    pub p99_nanos: u64,
    pub max_nanos: u64,
    /// 가져온 채팅 item 합.
    pub items: u64,
    /// 원문 버퍼 최대 길이.
    pub raw_max_len: usize,
    /// 원문 버퍼 상한.
    pub raw_cap: usize,
    /// 상한을 넘은 poll 수.
    pub raw_over_cap: u64,
}

/// 시나리오·모드 하나의 측정.
#[derive(Debug, Clone)]
pub struct Measure {
    pub scenario: ReplayScenario,
    pub mode: ViewMode,
    pub result: ScenarioResult,
    pub ui: UiMeasure,
    /// 측정 동안 받은 byte.
    pub received_bytes: u64,
    /// 재생하는 동안 [`STALL_LIMIT`]를 넘은 무수신 구간 수(reader 쪽 측정).
    pub stalls: u64,
    /// 재생하는 동안 가장 긴 무수신 구간(ns).
    pub max_gap_nanos: u64,
    /// 측정 시간(ns).
    pub elapsed_nanos: u64,
    /// 측정이 끝날 때 출력이 계속되고 있었는지.
    pub stream_alive: bool,
    /// 디코더 실패.
    pub decode_failed: bool,
    /// 원문 보기 준비 횟수와 최대 시간(ns, worker).
    pub raw_view_prepares: u64,
    pub raw_view_max_nanos: u64,
    /// 재생하는 동안 수신처 lock 한 번 점유 최대(ns, 기다린 시간 제외). 관찰값이고 판정하지 않습니다.
    pub lock_hold_max_nanos: u64,
}

/// 판정 위반.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub at: String,
    pub message: String,
}

impl std::fmt::Display for Violation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.at, self.message)
    }
}

/// 측정한 인터랙션 결과 하나의 release gate 입력. 부하 중에 잰 시나리오는 모두 판정 대상입니다(`required`).
fn gate_scenario(result: &ScenarioResult) -> GateScenario {
    GateScenario {
        required: true,
        stats: result.latency,
        cache_consistent: result.cache_consistent,
    }
}

/// 측정 하나를 판정합니다.
pub fn judge(measure: &Measure, budget: &InteractionBudget) -> Vec<Violation> {
    let at = format!("{}/{}", measure.scenario.name(), measure.mode.name());
    let mut out = Vec::new();
    let mut push = |message: String| {
        out.push(Violation {
            at: at.clone(),
            message,
        })
    };
    for violation in release_gate(&[gate_scenario(&measure.result)], budget) {
        push(format!("인터랙션 계약 위반: {violation}"));
    }
    if matches!(
        measure.result.kind,
        InteractionKind::Hover | InteractionKind::Select
    ) {
        let limit = budget.hover_limit_us * 1_000;
        if measure.result.latency.max_nanos > limit {
            push(format!(
                "§6.4 hover·선택 상한 {}µs 초과: {}µs",
                budget.hover_limit_us,
                measure.result.latency.max_nanos / 1_000
            ));
        }
    }
    let occupancy = budget.thread_occupancy_max_us * 1_000;
    if measure.ui.polls == 0 {
        push("UI 스레드 poll이 없습니다".to_owned());
    }
    if measure.ui.max_nanos > occupancy {
        push(format!(
            "UI 스레드 단일 점유 {}µs > {}µs",
            measure.ui.max_nanos / 1_000,
            budget.thread_occupancy_max_us
        ));
    }
    if measure.ui.raw_over_cap > 0 {
        push(format!(
            "원문 버퍼가 상한 {}을 넘은 poll {}회",
            measure.ui.raw_cap, measure.ui.raw_over_cap
        ));
    }
    if measure.stalls > 0 {
        push(format!(
            "출력 수신 정지 {}회(최장 {}ms)",
            measure.stalls,
            measure.max_gap_nanos / 1_000_000
        ));
    }
    if !measure.stream_alive {
        push("측정이 끝나기 전에 출력이 끝났습니다(부하 밖 측정)".to_owned());
    }
    if measure.decode_failed {
        push("디코더가 실패해 채팅 경로가 부하에서 빠졌습니다".to_owned());
    }
    if measure.received_bytes == 0 {
        push("측정 동안 받은 출력이 없습니다".to_owned());
    }
    out
}

fn start_stream(repo_root: &Path, options: &GateOptions) -> Result<StreamLoad, String> {
    match &options.source {
        Source::Double(double) => StreamLoad::start(repo_root, double, options.stream),
        Source::InProcess => StreamLoad::start_in_process(repo_root, options.stream),
    }
}

fn measure_one(
    repo_root: &Path,
    options: &GateOptions,
    scenario: ReplayScenario,
    mode: ViewMode,
    fixture: &stellar_bench_fixtures::limits::VisibleFixture,
    budget: &InteractionBudget,
) -> Result<Measure, String> {
    let file = standard_replay(
        scenario,
        options.fixture,
        fixture,
        options.samples,
        CacheState::Warm,
    )?;
    let stream = start_stream(repo_root, options)?;
    let started = Instant::now();
    while stream.raw_stats().received == 0 {
        if started.elapsed() > START_TIMEOUT || stream.finished() {
            let _ = stream.stop();
            return Err("테스트 대역 출력이 시작되지 않았습니다".to_owned());
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let stop = Arc::new(AtomicBool::new(false));
    let mut ui = stream.ui_handle();
    let ui_stop = stop.clone();
    let ready = Arc::new(AtomicBool::new(false));
    let ui_ready = ready.clone();
    let ui_thread = std::thread::spawn(move || {
        let period = Duration::from_nanos(FRAME_NANOS);
        let first = ui.poll();
        let mut durations = Vec::new();
        let mut measure = UiMeasure {
            raw_cap: first.raw.cap,
            raw_max_len: first.raw.len,
            ..UiMeasure::default()
        };
        let mut next = Instant::now() + period;
        // 재생 전부터 끝까지 poll합니다. 첫 measured poll 뒤에 준비 신호를 보내고, 멈춤 신호를 본 뒤에도 그 frame은
        // 잽니다(측정 구간 전체를 덮음).
        loop {
            let stopping = ui_stop.load(Ordering::Relaxed);
            let t0 = Instant::now();
            let poll = ui.poll();
            let spent = t0.elapsed();
            durations.push(u64::try_from(spent.as_nanos()).unwrap_or(u64::MAX));
            measure.items += poll.new_items as u64;
            measure.raw_max_len = measure.raw_max_len.max(poll.raw.len);
            if poll.raw.len > poll.raw.cap {
                measure.raw_over_cap += 1;
            }
            ui_ready.store(true, Ordering::Release);
            if stopping {
                break;
            }
            let now = Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            }
            next += period;
        }
        durations.sort_unstable();
        measure.polls = durations.len() as u64;
        measure.p99_nanos = percentile(&durations, 99);
        measure.max_nanos = durations.last().copied().unwrap_or(0);
        measure
    });
    let raw_thread = (mode == ViewMode::Raw).then(|| {
        let view = stream.raw_view_handle();
        let raw_stop = stop.clone();
        std::thread::spawn(move || {
            let mut count = 0u64;
            let mut max = 0u64;
            while !raw_stop.load(Ordering::Relaxed) {
                let t0 = Instant::now();
                let _ = view.prepare();
                max = max.max(u64::try_from(t0.elapsed().as_nanos()).unwrap_or(u64::MAX));
                count += 1;
                std::thread::sleep(RAW_VIEW_PERIOD);
            }
            (count, max)
        })
    });
    while !ready.load(Ordering::Acquire) {
        std::thread::sleep(Duration::from_millis(1));
    }
    let received_before = stream.raw_stats().received;
    stream.start_reception_window(STALL_LIMIT);
    let replay_started = Instant::now();
    let run = run_replay(&file, fixture);
    let elapsed = replay_started.elapsed();
    let reception = stream.reception();
    let lock_hold = stream.take_max_lock_hold();
    let received_after = stream.raw_stats().received;
    let decode_failed = stream.decode_failed();
    stop.store(true, Ordering::Relaxed);
    let ui = ui_thread.join().map_err(|_| "UI 스레드 panic".to_owned())?;
    let (raw_view_prepares, raw_view_max_nanos) = match raw_thread {
        Some(thread) => thread
            .join()
            .map_err(|_| "원문 보기 worker panic".to_owned())?,
        None => (0, 0),
    };
    let end = stream.stop();
    let run = run?;
    Ok(Measure {
        scenario,
        mode,
        result: summarize(&run, budget),
        ui,
        received_bytes: received_after.saturating_sub(received_before),
        stalls: reception.stalls,
        max_gap_nanos: u64::try_from(reception.max_gap.as_nanos()).unwrap_or(u64::MAX),
        elapsed_nanos: u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX),
        stream_alive: end.alive_at_stop,
        decode_failed,
        raw_view_prepares,
        raw_view_max_nanos,
        lock_hold_max_nanos: u64::try_from(lock_hold.as_nanos()).unwrap_or(u64::MAX),
    })
}

/// 게이트 실행 결과.
#[derive(Debug, Clone)]
pub struct GateRun {
    /// 재생 fixture(content hash 포함).
    pub fixture: FixtureIdentity,
    pub measures: Vec<Measure>,
    pub violations: Vec<Violation>,
}

/// core replay가 실행할 수 있는 gate 시나리오(§38.1과 §6.4 계약, 엔진 경로가 이어지지 않은 시나리오는 빠짐).
pub fn supported_scenarios() -> Vec<ReplayScenario> {
    ReplayScenario::every()
        .filter(|s| matches!(s.core_replay(), CoreReplay::Supported))
        .collect()
}

/// 게이트를 실행합니다. 오류는 (종료 코드, 메시지)입니다. fixture 오류는 원인별
/// ([`crate::replay::runner::FixtureLoadError::exit_code`])이고, 측정 실패는 내부 오류입니다.
pub fn run_gate(
    repo_root: &Path,
    options: &GateOptions,
    budget: &InteractionBudget,
) -> Result<GateRun, (i32, String)> {
    let fixture = load_fixture(&options.fixture).map_err(|e| (e.exit_code(), e.to_string()))?;
    let identity = FixtureIdentity {
        name: options.fixture.name,
        seed: options.fixture.seed,
        size: options.fixture.size,
        content_hash: *fixture.content_hash.digest(),
    };
    let mut measures = Vec::new();
    let mut violations = Vec::new();
    for &scenario in &options.scenarios {
        for &mode in &options.modes {
            let measure = measure_one(repo_root, options, scenario, mode, &fixture, budget)
                .map_err(|e| (EXIT_INTERNAL, e))?;
            violations.extend(judge(&measure, budget));
            measures.push(measure);
        }
    }
    Ok(GateRun {
        fixture: identity,
        measures,
        violations,
    })
}

/// 보기 모드 하나에서 잰 인터랙션 결과를 표준 성능 결과(`stellar.performance-result.v4`)로 만듭니다.
///
/// 환경·fixture·profile·시나리오 통계와 release gate 판정은 core replay 결과와 같은 형식·writer
/// ([`PerformanceResult::to_json`])를 씁니다. 시나리오는 이 게이트가 잰 것뿐이고, §6.4 hover 상한·UI 점유·메모리·수신
/// 판정은 게이트 위반 목록([`GateRun::violations`])에 있습니다.
pub fn interaction_result(
    run: &GateRun,
    mode: ViewMode,
    environment: &ResultEnvironment,
    budget: &InteractionBudget,
) -> PerformanceResult {
    let scenarios: Vec<ScenarioResult> = run
        .measures
        .iter()
        .filter(|m| m.mode == mode)
        .map(|m| m.result.clone())
        .collect();
    let gate: Vec<GateScenario> = scenarios.iter().map(gate_scenario).collect();
    let spans: Vec<[u64; 5]> = scenarios.iter().map(|s| s.span_p99_nanos).collect();
    PerformanceResult {
        environment: environment.clone(),
        fixture: run.fixture,
        profile: BuildProfile::current(),
        violations: release_gate(&gate, budget),
        span_warnings: span_budget_warnings(&spans, budget),
        scenarios,
    }
}

fn json_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// 결과 JSON(`stellar.streaming-gate-result.v1`). 출력 내용·경로는 담지 않습니다(개수·시간만).
///
/// - `interaction`: 보기 모드마다 부하 중 인터랙션 결과([`interaction_result`], 표준 성능 결과 형식 그대로).
/// - `streaming`: 측정마다 UI poll·원문 버퍼·수신·디코더·원문 보기 준비 값과 수신처 lock 한 번 점유 최대(관찰값).
/// - `violations`: 게이트 판정 위반([`judge`]).
pub fn result_json(
    run: &GateRun,
    environment: &ResultEnvironment,
    budget: &InteractionBudget,
    options: &GateOptions,
) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "{{\"schema\":{},\"raw_cap\":{},\"interaction\":[",
        json_string(RESULT_SCHEMA),
        options.stream.raw_cap
    ));
    for (i, &mode) in options.modes.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"mode\":{},\"result\":{}}}",
            json_string(mode.name()),
            interaction_result(run, mode, environment, budget)
                .to_json()
                .trim_end()
        ));
    }
    out.push_str("],\"streaming\":[");
    for (i, m) in run.measures.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"scenario\":{},\"mode\":{},\"ui_polls\":{},\"ui_p99_ns\":{},\"ui_max_ns\":{},\"chat_items\":{},\"raw_max_len\":{},\"raw_over_cap\":{},\"stalls\":{},\"max_gap_ns\":{},\"received_bytes\":{},\"elapsed_ns\":{},\"stream_alive\":{},\"decode_failed\":{},\"raw_view_prepares\":{},\"raw_view_max_ns\":{},\"lock_hold_max_ns\":{}}}",
            json_string(m.scenario.name()),
            json_string(m.mode.name()),
            m.ui.polls,
            m.ui.p99_nanos,
            m.ui.max_nanos,
            m.ui.items,
            m.ui.raw_max_len,
            m.ui.raw_over_cap,
            m.stalls,
            m.max_gap_nanos,
            m.received_bytes,
            m.elapsed_nanos,
            m.stream_alive,
            m.decode_failed,
            m.raw_view_prepares,
            m.raw_view_max_nanos,
            m.lock_hold_max_nanos
        ));
    }
    out.push_str("],\"violations\":[");
    for (i, v) in run.violations.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&json_string(&v.to_string()));
    }
    out.push_str("]}\n");
    out
}

/// 대역 실행 파일을 xtask와 같은 profile로 빌드하고 경로를 돌려줍니다.
pub fn build_double(repo_root: &Path) -> Result<PathBuf, String> {
    let release = !cfg!(debug_assertions);
    let mut build = Command::new("cargo");
    build.current_dir(repo_root).args([
        "build",
        "--locked",
        "-p",
        "stellar-agent-host",
        "--bin",
        "stellar-agent-host-test-cli",
    ]);
    if release {
        build.arg("--release");
    }
    let status = build
        .status()
        .map_err(|e| format!("cargo build 실행 실패: {e}"))?;
    if !status.success() {
        return Err("테스트 대역 빌드 실패".to_owned());
    }
    let metadata = Command::new("cargo")
        .current_dir(repo_root)
        .args(["metadata", "--format-version", "1", "--no-deps", "--locked"])
        .output()
        .map_err(|e| format!("cargo metadata 실행 실패: {e}"))?;
    let text = String::from_utf8_lossy(&metadata.stdout);
    let key = "\"target_directory\":\"";
    let start = text
        .find(key)
        .map(|i| i + key.len())
        .ok_or("cargo metadata에 target_directory가 없습니다")?;
    let end = text[start..]
        .find('"')
        .map(|i| start + i)
        .ok_or("cargo metadata 형식")?;
    let path = PathBuf::from(&text[start..end])
        .join(if release { "release" } else { "debug" })
        .join("stellar-agent-host-test-cli");
    if path.is_file() {
        Ok(path)
    } else {
        Err(format!("테스트 대역이 없습니다: {}", path.display()))
    }
}

fn read_budget(repo_root: &Path) -> Result<InteractionBudget, String> {
    let text = std::fs::read_to_string(repo_root.join("config/performance-budgets.yaml"))
        .map_err(|e| format!("performance-budgets.yaml: {e}"))?;
    InteractionBudget::parse(&text).map_err(|e| e.to_string())
}

/// CLI 실행.
pub fn run_cli(args: &[String], repo_root: &Path) -> Result<(), (i32, String)> {
    let usage = || {
        (
            64,
            "사용법: cargo xtask release-streaming-gate [--double <exe>] [--scenario <name>]... [--samples N] \
             [--size N] [--mode chat|raw] [--out <result.json>] [--gate]"
                .to_owned(),
        )
    };
    let mut double = None;
    let mut scenarios = Vec::new();
    let mut modes = Vec::new();
    let mut samples = DEFAULT_SAMPLES;
    let mut fixture = DEFAULT_FIXTURE;
    let mut out = None;
    let mut gate = false;
    let mut i = 0;
    let value = |i: &mut usize| -> Result<String, (i32, String)> {
        *i += 1;
        args.get(*i).cloned().ok_or_else(usage)
    };
    while i < args.len() {
        match args[i].as_str() {
            "--double" => double = Some(PathBuf::from(value(&mut i)?)),
            "--scenario" => {
                let name = value(&mut i)?;
                let scenario = ReplayScenario::parse(&name).ok_or_else(usage)?;
                if !matches!(scenario.core_replay(), CoreReplay::Supported) {
                    return Err((
                        64,
                        format!("{name}: core replay가 실행할 수 없는 시나리오입니다"),
                    ));
                }
                scenarios.push(scenario);
            }
            "--samples" => samples = value(&mut i)?.parse().map_err(|_| usage())?,
            "--size" => fixture.size = value(&mut i)?.parse().map_err(|_| usage())?,
            "--mode" => modes.push(match value(&mut i)?.as_str() {
                "chat" => ViewMode::Chat,
                "raw" => ViewMode::Raw,
                _ => return Err(usage()),
            }),
            "--out" => out = Some(PathBuf::from(value(&mut i)?)),
            "--gate" => gate = true,
            _ => return Err(usage()),
        }
        i += 1;
    }
    if scenarios.is_empty() {
        scenarios = supported_scenarios();
    }
    if modes.is_empty() {
        modes = vec![ViewMode::Chat, ViewMode::Raw];
    }
    let double = match double {
        Some(path) => path,
        None => build_double(repo_root).map_err(|e| (70, e))?,
    };
    let options = GateOptions {
        scenarios,
        modes,
        samples,
        fixture,
        stream: StreamConfig::default(),
        source: Source::Double(double),
    };
    let budget = read_budget(repo_root).map_err(|e| (70, e))?;
    let run = run_gate(repo_root, &options, &budget)?;
    for m in &run.measures {
        let l = &m.result.latency;
        println!(
            "{}/{}: p50 {}µs p95 {}µs p99 {}µs max {}µs | UI poll {}회 max {}µs | 원문 최대 {} / {} | 수신 {} MiB, 정지 {} | 원문 보기 준비 최대 {}µs | lock 점유 최대 {}µs",
            m.scenario.name(),
            m.mode.name(),
            l.p50_nanos / 1_000,
            l.p95_nanos / 1_000,
            l.p99_nanos / 1_000,
            l.max_nanos / 1_000,
            m.ui.polls,
            m.ui.max_nanos / 1_000,
            m.ui.raw_max_len,
            m.ui.raw_cap,
            m.received_bytes >> 20,
            m.stalls,
            m.raw_view_max_nanos / 1_000,
            m.lock_hold_max_nanos / 1_000
        );
    }
    if let Some(path) = &out {
        let environment =
            crate::replay::environment(&Default::default(), repo_root).map_err(|e| (70, e))?;
        std::fs::write(path, result_json(&run, &environment, &budget, &options))
            .map_err(|e| (70, format!("{}: {e}", path.display())))?;
    }
    for v in &run.violations {
        eprintln!("위반 {v}");
    }
    println!(
        "스트리밍 부하 게이트: 측정 {}개, 위반 {}건({})",
        run.measures.len(),
        run.violations.len(),
        if cfg!(debug_assertions) {
            "debug build: 판정 근거 아님"
        } else {
            "release build"
        }
    );
    if gate && !run.violations.is_empty() {
        Err((65, "스트리밍 부하 게이트 실패".to_owned()))
    } else {
        Ok(())
    }
}
