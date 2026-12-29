//! `cargo xtask replay` — 성능 입력 재생 CLI (XVI.2.1, XVI.2.2, XVI.2.5, XVI.2.6, XXIV.3.3, ADR-0084 결정 9·11,
//! ADR-0096, ADR-0170).
//!
//! ```text
//! cargo xtask replay record <scenario> --out <file> [--fixture <name>] [--seed N] [--size N] [--samples N]
//!     [--cache warm|cold]
//! cargo xtask replay record-suite --dir <dir> [--fixture <name>] [--seed N] [--size N] [--samples N]
//! cargo xtask replay compare <file>
//! cargo xtask replay bindings <file> (--compare | --frames <file.csv>)
//! cargo xtask replay layout|typeset <file> (--compare | --frames <file.csv>)
//! cargo xtask replay metal <file> --frames <file.csv> [--fresh|--prewarm] [--bindings] [--readback [first-frame.bgra]]
//! cargo xtask replay run <file>... [--out <result.json>] [--frames <file.csv>] [--gate]
//!     [--commit <hex>] [--hardware-model <s>] [--hardware-cpu <s>] [--memory-gib <n>]
//!     [--os-build <s>] [--app-build <s>]
//! ```
//!
//! - `record`는 synthetic fixture(기본 `visible-nodes`, seed 1, 가시 node 20,000)를 만들어 표준 scenario의 재생
//!   파일을 씁니다. `--fixture`는 `visible-nodes`·`large-document`·`deep-document`이고, `--size`를 주지 않으면
//!   fixture마다 기본 규모(가시 20,000·활성 문서 200,000·깊이 64)를 씁니다(ADR-0158). 판정 sample은
//!   `--samples`(기본 1,000)개 이상, cache setup은 `--cache`(기본 warm)입니다. 파일은 프로젝트 밖 아무 경로에나
//!   둡니다.
//! - `record-suite`는 core replay가 실행할 수 있는 시나리오마다 warm·cold 재생 파일
//!   (`<scenario>.<cache>.replay`)을 `--dir`에 씁니다. §38.1 게이트 시나리오 뒤에 §6.4 계약 시나리오(`property-edit`)도
//!   씁니다. 엔진 경로가 이어지지 않은 시나리오는 이유를 표준 오류에 적고 건너뜁니다.
//! - `run`은 파일마다 fixture를 다시 만들고 content hash를 확인한 뒤 core replay를 실행합니다. 결과 JSON
//!   (`stellar.performance-result.v4`)을 표준 출력이나 `--out`에 씁니다. release gate는 §38.1 시나리오 13개와 §6.4 계약
//!   시나리오(`property-edit`) 각각의 warm·cold 결과가 모두 있어야 통과합니다(ADR-0170 결정 1·2). 실행에 없는 조합은
//!   sample 0개 결과로 넣습니다(빼지 않음). 엔진 경로가 이어진 시나리오가 빠졌으면 `no_samples`(실패), 이어지지 않은
//!   시나리오는 `not_connected`(판정 보류)입니다.
//! - `--gate` 종료 코드: 통과 0, 측정 위반(`no_samples`·통계·sample 수·cache setup)이 하나라도 있으면 65, 측정한
//!   시나리오는 모두 통과했지만 엔진 경로가 이어지지 않은 시나리오가 남으면 69(판정 보류, 통과 아님)입니다. 입력 오류는
//!   64(잘못된 인자·재생 파일·fixture 명세), 그 밖의 실패(fixture 생성·재생 실행·파일 쓰기)는 70입니다.
//! - `run`은 scenario마다 T 구간 p99를 §6.2 단계 목표 합·상한 합과 비교해, 넘은 구간을 표준 오류(`단계 예산 경고`)와
//!   결과 JSON `span_warnings`에 판정 밖 경고로 남깁니다(ADR-0158). 경고는 gate 결과를 바꾸지 않습니다.
//! - 환경 값은 인자로 주거나, 없으면 `git rev-parse HEAD`·`sysctl`·`sw_vers`에서 읽습니다. 읽지 못하면 `unknown`입니다.
//!   기준 장비(reference runner)에서 같은 명령을 실행하면 같은 schema의 결과가 나옵니다.

pub mod file;
pub mod layout;
#[cfg(target_os = "macos")]
mod metal;
pub mod runner;

use std::path::Path;
use std::process::Command;

use stellar_diagnostics::analyzer::{
    analyze, percentile, release_gate, span_budget_warnings, GateMetric, GateScenario, GateVerdict,
    GateViolation, LatencySample, SpanBudgetWarning,
};
use stellar_diagnostics::budget::InteractionBudget;
use stellar_diagnostics::interaction::{CacheState, StageSpan};
use stellar_diagnostics::latency_scenario::{CacheObservation, CoreReplay, LatencyScenario};
use stellar_diagnostics::result::{
    BuildProfile, FixtureIdentity, FixtureName, HardwareProfile, PerformanceResult,
    ResultEnvironment, ScenarioResult,
};

use file::{FixtureSpec, ReplayFile, ReplayScenario};
use runner::{
    default_fixture_size, load_fixture, standard_replay, Diagnostic, FixtureLoadError, ReplayRun,
    DEFAULT_SAMPLES,
};

const FRAME_HEADER: &str = "scenario,cache,event,total_ns,nodes,candidates,visible,builds,rebuilt,passes,draws,batches,layers,input_ns,command_ns,layout_span_ns,scene_span_ns,present_ns,scene_build_ns,cull_ns,graph_ns,variant_ns,source_ns,values_ns,layout_ns,conversion_ns,invalidation_ns,scene_update_ns,index_ns,indexed,binding_ns,binding_visited,binding_affected,binding_evaluated,binding_targets\n";

/// 기본 fixture: 가시 node 20,000(아키텍처 §5.3).
pub const DEFAULT_FIXTURE: FixtureSpec = FixtureSpec {
    name: FixtureName::VisibleNodes,
    seed: 1,
    size: 20_000,
};

/// 측정 환경 인자.
#[derive(Debug, Clone, Default)]
pub struct EnvironmentArgs {
    /// commit.
    pub commit: Option<String>,
    /// hardware model.
    pub model: Option<String>,
    /// CPU.
    pub cpu: Option<String>,
    /// 메모리(GiB).
    pub memory_gib: Option<u32>,
    /// OS build.
    pub os_build: Option<String>,
    /// app build.
    pub app_build: Option<String>,
}

fn command_output(program: &str, args: &[&str], dir: &Path) -> Option<String> {
    let output = Command::new(program)
        .args(args)
        .current_dir(dir)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|s| !s.is_empty())
}

/// 환경을 정합니다(인자 우선, 없으면 시스템에서 읽음).
pub fn environment(args: &EnvironmentArgs, repo_root: &Path) -> Result<ResultEnvironment, String> {
    let commit = args
        .commit
        .clone()
        .or_else(|| command_output("git", &["rev-parse", "HEAD"], repo_root))
        .unwrap_or_else(|| "0".repeat(40));
    let model = args
        .model
        .clone()
        .or_else(|| command_output("sysctl", &["-n", "hw.model"], repo_root))
        .unwrap_or_else(|| "unknown".to_owned());
    let cpu = args
        .cpu
        .clone()
        .or_else(|| command_output("sysctl", &["-n", "machdep.cpu.brand_string"], repo_root))
        .unwrap_or_else(|| "unknown".to_owned());
    let memory = args.memory_gib.unwrap_or_else(|| {
        command_output("sysctl", &["-n", "hw.memsize"], repo_root)
            .and_then(|bytes| bytes.parse::<u64>().ok())
            .map_or(0, |bytes| u32::try_from(bytes >> 30).unwrap_or(u32::MAX))
    });
    let os_build = args
        .os_build
        .clone()
        .or_else(|| command_output("sw_vers", &["-buildVersion"], repo_root))
        .unwrap_or_else(|| "unknown".to_owned());
    let app_build = args
        .app_build
        .clone()
        .unwrap_or_else(|| format!("0.0.0+{}", &commit[..commit.len().min(8)]));
    let hardware = HardwareProfile::new(&model, &cpu, memory).map_err(|e| e.to_string())?;
    ResultEnvironment::new(&commit, hardware, &os_build, &app_build).map_err(|e| e.to_string())
}

/// 재생 결과를 scenario 결과로 요약합니다.
pub fn summarize(run: &ReplayRun, budget: &InteractionBudget) -> ScenarioResult {
    let samples: Vec<LatencySample> = run
        .traces
        .iter()
        .map(|t| LatencySample::controllable(t.logical_latency_nanos()))
        .collect();
    let latency = analyze(&samples, budget);
    let mut span_p99_nanos = [0u64; 5];
    for (slot, span) in span_p99_nanos.iter_mut().zip(StageSpan::ALL) {
        let mut values: Vec<u64> = run.traces.iter().map(|t| t.span_nanos(span)).collect();
        values.sort_unstable();
        *slot = percentile(&values, 99);
    }
    ScenarioResult {
        kind: run.scenario.kind(),
        required: run.scenario.required(),
        latency,
        span_p99_nanos,
        traces: run.traces.len() as u64,
        scene_hash: run.scene_hash,
        cache: run.cache,
        cache_observation: run.cache_observation,
        cache_consistent: run.cache_consistent,
        setup_events: run.setup_events as u64,
        open_nanos: run.open.total_nanos(),
    }
}

/// 두 cache setup.
pub const CACHE_STATES: [CacheState; 2] = [CacheState::Warm, CacheState::Cold];

/// 실행에 없는 required (시나리오, cache) 조합의 sample 0개 결과. 엔진 경로가 이어진 시나리오는 gate에서
/// `no_samples`(실패), 이어지지 않은 시나리오는 `not_connected`(판정 보류)입니다([`build_result`]).
fn missing_required(scenarios: &[ScenarioResult]) -> Vec<ScenarioResult> {
    let mut out = Vec::new();
    for scenario in ReplayScenario::every() {
        if !scenario.required() {
            continue;
        }
        for cache in CACHE_STATES {
            if scenarios
                .iter()
                .any(|s| s.kind == scenario.kind() && s.cache == cache)
            {
                continue;
            }
            out.push(ScenarioResult {
                kind: scenario.kind(),
                required: true,
                latency: Default::default(),
                span_p99_nanos: [0; 5],
                traces: 0,
                scene_hash: 0,
                cache,
                cache_observation: CacheObservation::default(),
                cache_consistent: true,
                setup_events: 0,
                open_nanos: 0,
            });
        }
    }
    out
}

/// 시나리오 종류의 엔진 경로가 core replay까지 이어졌는지.
fn connected(kind: stellar_diagnostics::interaction::InteractionKind) -> bool {
    LatencyScenario::from_kind(kind).is_some_and(LatencyScenario::connected)
}

/// 여러 재생 결과로 결과 문서를 만듭니다.
///
/// release gate(ADR-0170 결정 1): 엔진 경로가 이어진 required 시나리오는 [`release_gate`]의 기준(sample 없음, 통계 4개,
/// sample 수, cache setup)으로 판정합니다. 이어지지 않은 required 시나리오는 측정할 수 없으므로 통계로 판정하지 않고
/// `not_connected` 위반 하나로 남깁니다. 위반은 scenario 순서입니다.
pub fn build_result(
    environment: ResultEnvironment,
    fixture: FixtureIdentity,
    runs: &[ReplayRun],
    budget: &InteractionBudget,
) -> PerformanceResult {
    let mut scenarios: Vec<ScenarioResult> =
        runs.iter().map(|run| summarize(run, budget)).collect();
    let missing = missing_required(&scenarios);
    scenarios.extend(missing);
    let gate: Vec<GateScenario> = scenarios
        .iter()
        .map(|s| GateScenario {
            required: s.required && connected(s.kind),
            stats: s.latency,
            cache_consistent: s.cache_consistent,
        })
        .collect();
    let mut violations = release_gate(&gate, budget);
    violations.extend(
        scenarios
            .iter()
            .enumerate()
            .filter(|(_, s)| s.required && !connected(s.kind))
            .map(|(scenario, _)| GateViolation {
                scenario,
                metric: GateMetric::NotConnected,
                value_nanos: 0,
                limit_nanos: 0,
            }),
    );
    violations.sort_by_key(|v| v.scenario);
    let spans: Vec<[u64; 5]> = scenarios.iter().map(|s| s.span_p99_nanos).collect();
    PerformanceResult {
        environment,
        fixture,
        profile: BuildProfile::current(),
        violations,
        span_warnings: span_budget_warnings(&spans, budget),
        scenarios,
    }
}

/// 위반이 가리키는 결과의 이름(`<scenario>.<cache>`, 진단 줄·재생 파일 이름과 같은 표기).
fn scenario_label(scenario: &ScenarioResult) -> String {
    let name = LatencyScenario::from_kind(scenario.kind)
        .map_or_else(|| scenario.kind.name().to_owned(), |s| s.name().to_owned());
    format!("{name}.{}", scenario.cache.name())
}

/// 표준 오류에 적는 단계 예산 경고 한 줄(판정 밖, ADR-0158 결정 5·ADR-0170 결정 5).
fn span_warning_line(result: &PerformanceResult, warning: &SpanBudgetWarning) -> String {
    format!(
        "단계 예산 경고(판정 밖): {} {warning}",
        scenario_label(&result.scenarios[warning.scenario])
    )
}

// 입력 오류 64·측정 위반 65·내부 오류 70은 xtask 공통 종료 코드입니다.
pub use crate::commands::{EXIT_INTERNAL, EXIT_POLICY, EXIT_USAGE};
/// 종료 코드: release gate 판정 보류(엔진 경로가 이어지지 않은 시나리오만 남음, 통과 아님). `replay run --gate`만
/// 씁니다(ADR-0170 결정 1).
pub const EXIT_UNAVAILABLE: i32 = 69;

/// `run --gate`의 판정을 종료 코드로 옮깁니다(ADR-0170 결정 1): 통과 0, 측정 위반 [`EXIT_POLICY`], 판정 보류
/// [`EXIT_UNAVAILABLE`].
pub fn gate_outcome(result: &PerformanceResult) -> Result<(), (i32, String)> {
    let label =
        |v: &GateViolation| format!("{} {v}", scenario_label(&result.scenarios[v.scenario]));
    let unconnected: Vec<String> = result
        .violations
        .iter()
        .filter(|v| v.metric == GateMetric::NotConnected)
        .map(|v| scenario_label(&result.scenarios[v.scenario]))
        .collect();
    match result.verdict() {
        GateVerdict::Pass => Ok(()),
        GateVerdict::Fail => {
            let reasons: Vec<String> = result
                .violations
                .iter()
                .filter(|v| v.metric != GateMetric::NotConnected)
                .map(label)
                .collect();
            Err((
                EXIT_POLICY,
                format!(
                    "release gate 실패: {} (그 밖에 엔진 경로 미연결 {}개)",
                    reasons.join(", "),
                    unconnected.len()
                ),
            ))
        }
        GateVerdict::Incomplete => Err((
            EXIT_UNAVAILABLE,
            format!(
                "release gate 판정 보류(통과 아님): 측정한 시나리오는 위반이 없지만 엔진 경로가 이어지지 않은 시나리오 \
                 {}개가 남았습니다: {}",
                unconnected.len(),
                unconnected.join(", ")
            ),
        )),
    }
}

fn write_new(path: &str, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    std::fs::File::create_new(path)
        .and_then(|mut file| file.write_all(data))
        .map_err(|e| format!("{path}: {e}"))
}

fn budget(repo_root: &Path) -> Result<InteractionBudget, String> {
    let text = std::fs::read_to_string(repo_root.join("config/performance-budgets.yaml"))
        .map_err(|e| format!("performance-budgets.yaml: {e}"))?;
    InteractionBudget::parse(&text).map_err(|e| e.to_string())
}

fn flag_value<'a>(args: &'a [String], i: &mut usize, flag: &str) -> Result<&'a str, String> {
    *i += 1;
    args.get(*i)
        .map(String::as_str)
        .ok_or_else(|| format!("{flag} 뒤에 값이 없습니다"))
}

/// CLI 실행. 오류는 (종료 코드, 메시지)입니다.
pub fn run_cli(args: &[String], repo_root: &Path) -> Result<(), (i32, String)> {
    const USAGE: i32 = EXIT_USAGE;
    const INTERNAL: i32 = EXIT_INTERNAL;
    // fixture 명세가 범위를 벗어나면 입력 오류, 생성 자체가 실패하면 내부 오류입니다.
    let fixture_error = |e: FixtureLoadError| (e.exit_code(), e.to_string());
    let usage = || {
        (
            USAGE,
            "사용법: cargo xtask replay record <scenario> --out <file> [--fixture <name>] [--seed N] [--size N] \
             [--samples N] [--cache warm|cold]\n\
             \x20      cargo xtask replay record-suite --dir <dir> [--fixture <name>] [--seed N] [--size N] \
             [--samples N]\n\
             \x20      cargo xtask replay compare <file>\n\
             \x20      cargo xtask replay bindings <file> (--compare | --frames <file.csv>)\n\
             \x20      cargo xtask replay layout|typeset <file> (--compare | --frames <file.csv>)\n\
             \x20      cargo xtask replay metal <file> --frames <file.csv> [--fresh|--prewarm] [--bindings] [--readback [first-frame.bgra]]\n\
             \x20      cargo xtask replay run <file>... [--out <result.json>] [--frames <file.csv>] [--gate] [--commit <hex>] \
             [--hardware-model <s>] [--hardware-cpu <s>] [--memory-gib <n>] [--os-build <s>] [--app-build <s>]"
                .to_owned(),
        )
    };
    match args.first().map(String::as_str) {
        Some(command @ ("record" | "record-suite")) => {
            let suite = command == "record-suite";
            let scenario = if suite {
                None
            } else {
                Some(
                    args.get(1)
                        .and_then(|s| ReplayScenario::parse(s))
                        .ok_or_else(usage)?,
                )
            };
            let mut spec = DEFAULT_FIXTURE;
            let mut size = None;
            let mut out = None;
            let mut samples = DEFAULT_SAMPLES;
            let mut cache = CacheState::Warm;
            let mut i = if suite { 1 } else { 2 };
            let number = |text: &str, flag: &str| {
                text.parse::<u64>()
                    .map_err(|_| (USAGE, format!("{flag}는 정수입니다")))
            };
            while i < args.len() {
                match args[i].as_str() {
                    flag @ ("--out" | "--dir") if (flag == "--dir") == suite => {
                        out = Some(flag_value(args, &mut i, flag).map_err(|e| (USAGE, e))?)
                    }
                    "--seed" => {
                        spec.seed = number(
                            flag_value(args, &mut i, "--seed").map_err(|e| (USAGE, e))?,
                            "--seed",
                        )?
                    }
                    "--fixture" => {
                        let name = flag_value(args, &mut i, "--fixture").map_err(|e| (USAGE, e))?;
                        spec.name = FixtureName::parse(name).ok_or_else(|| {
                            (
                                USAGE,
                                "--fixture는 visible-nodes·large-document·deep-document입니다"
                                    .to_owned(),
                            )
                        })?;
                    }
                    "--size" => {
                        size = Some(number(
                            flag_value(args, &mut i, "--size").map_err(|e| (USAGE, e))?,
                            "--size",
                        )?)
                    }
                    "--samples" => {
                        samples = number(
                            flag_value(args, &mut i, "--samples").map_err(|e| (USAGE, e))?,
                            "--samples",
                        )?
                    }
                    "--cache" if !suite => {
                        cache = match flag_value(args, &mut i, "--cache").map_err(|e| (USAGE, e))? {
                            "warm" => CacheState::Warm,
                            "cold" => CacheState::Cold,
                            _ => return Err((USAGE, "--cache는 warm·cold입니다".to_owned())),
                        }
                    }
                    _ => return Err(usage()),
                }
                i += 1;
            }
            let out = out.ok_or_else(usage)?;
            spec.size = size.unwrap_or(default_fixture_size(spec.name));
            let fixture = load_fixture(&spec).map_err(fixture_error)?;
            let write = |path: &Path, file: &ReplayFile| {
                std::fs::write(path, file.to_text())
                    .map_err(|e| (INTERNAL, format!("{}: {e}", path.display())))
            };
            match scenario {
                Some(scenario) => {
                    let file = standard_replay(scenario, spec, &fixture, samples, cache)
                        .map_err(|e| (USAGE, e))?;
                    write(Path::new(out), &file)?;
                    println!("재생 파일 기록 완료: {out} ({} event)", file.events.len());
                }
                None => {
                    let dir = Path::new(out);
                    std::fs::create_dir_all(dir)
                        .map_err(|e| (INTERNAL, format!("{}: {e}", dir.display())))?;
                    let mut written = 0;
                    for scenario in ReplayScenario::every() {
                        if let CoreReplay::NotConnected { missing } = scenario.core_replay() {
                            eprintln!("{}: 건너뜀({missing})", scenario.name());
                            continue;
                        }
                        for cache in CACHE_STATES {
                            let file = standard_replay(scenario, spec, &fixture, samples, cache)
                                .map_err(|e| (USAGE, e))?;
                            let path =
                                dir.join(format!("{}.{}.replay", scenario.name(), cache.name()));
                            write(&path, &file)?;
                            written += 1;
                        }
                    }
                    println!("재생 파일 {written}개 기록 완료: {out}");
                }
            }
            Ok(())
        }
        Some("metal") => {
            #[cfg(target_os = "macos")]
            {
                if args.len() < 4 || args[2] != "--frames" {
                    return Err(usage());
                }
                let (mode, rest) = match args.get(4).map(String::as_str) {
                    Some("--fresh") => (metal::Mode::Fresh, &args[5..]),
                    Some("--prewarm") => (metal::Mode::Prewarm, &args[5..]),
                    _ => (metal::Mode::Cache, &args[4..]),
                };
                let output = metal::Output::parse(&args[3], rest).ok_or_else(usage)?;
                let path = &args[1];
                let text =
                    std::fs::read_to_string(path).map_err(|e| (USAGE, format!("{path}: {e}")))?;
                let replay = ReplayFile::parse(&text).map_err(|e| (USAGE, e.to_string()))?;
                let started = std::time::Instant::now();
                // Keep all device work on the render thread. Only generate the
                // immutable document on a worker while the pipelines load.
                let (fixture, device) = std::thread::scope(|scope| {
                    let fixture = scope.spawn(|| load_fixture(&replay.fixture));
                    let device = metal::open(&replay, mode);
                    let fixture = fixture
                        .join()
                        .map_err(|_| (INTERNAL, "fixture worker failed".to_string()))?
                        .map_err(fixture_error)?;
                    Ok::<_, (i32, String)>((fixture, device.map_err(|e| (INTERNAL, e))?))
                })?;
                device
                    .run(&replay, &fixture, output, started)
                    .map_err(|e| (INTERNAL, e))
            }
            #[cfg(not(target_os = "macos"))]
            Err((USAGE, "Metal replay requires macOS.".into()))
        }
        Some("bindings" | "layout" | "typeset") if args.len() == 4 && args[2] == "--frames" => {
            let path = &args[1];
            let text =
                std::fs::read_to_string(path).map_err(|e| (USAGE, format!("{path}: {e}")))?;
            let replay = ReplayFile::parse(&text).map_err(|e| (USAGE, e.to_string()))?;
            let fixture = load_fixture(&replay.fixture).map_err(fixture_error)?;
            let mut frames = String::from(FRAME_HEADER);
            let run = runner::run_diagnostic(
                &replay,
                &fixture,
                Some(&mut frames),
                if args[0] != "bindings" {
                    Diagnostic::Layout {
                        typeset: args[0] == "typeset",
                        compare: false,
                    }
                } else {
                    Diagnostic::Bindings
                },
                None,
            )
            .map_err(|e| (INTERNAL, e))?;
            write_new(&args[3], frames.as_bytes()).map_err(|e| (INTERNAL, e))?;
            println!(
                "{} binding frames, scene {:032x}",
                run.traces.len(),
                run.scene_hash
            );
            Ok(())
        }
        Some("compare" | "bindings" | "layout" | "typeset")
            if (args[0] == "compare" && args.len() == 2)
                || (args.len() == 3 && args[0] != "compare" && args[2] == "--compare") =>
        {
            let path = &args[1];
            let text =
                std::fs::read_to_string(path).map_err(|e| (USAGE, format!("{path}: {e}")))?;
            let replay = ReplayFile::parse(&text).map_err(|e| (USAGE, e.to_string()))?;
            let fixture = load_fixture(&replay.fixture).map_err(fixture_error)?;
            let mode = match args[0].as_str() {
                "bindings" => Diagnostic::CompareBindings,
                "layout" | "typeset" => Diagnostic::Layout {
                    typeset: args[0] == "typeset",
                    compare: true,
                },
                _ => Diagnostic::Compare,
            };
            let run = runner::run_diagnostic(&replay, &fixture, None, mode, None)
                .map_err(|e| (INTERNAL, e))?;
            println!(
                "{}.{}: {} frames matched full computation ({} setup events), {} hit stacks, first card at original center {}/{} (hits/misses), at current center {}, subtree drawn {}, scene {:032x}",
                run.scenario.name(),
                run.cache.name(),
                run.traces.len(),
                run.setup_events,
                run.hit_counts.queries,
                run.hit_counts.card_hits,
                run.hit_counts.card_misses,
                run.hit_counts.current_hits,
                run.hit_counts.drawn,
                run.scene_hash
            );
            Ok(())
        }
        Some("run") => {
            let mut frames_path = None;
            let mut files = Vec::new();
            let mut out = None;
            let mut gate = false;
            let mut env = EnvironmentArgs::default();
            let mut i = 1;
            while i < args.len() {
                let arg = args[i].as_str();
                let mut value = |flag: &str| {
                    flag_value(args, &mut i, flag)
                        .map(str::to_owned)
                        .map_err(|e| (USAGE, e))
                };
                match arg {
                    "--out" => out = Some(value("--out")?),
                    "--frames" if frames_path.is_none() => frames_path = Some(value("--frames")?),
                    "--gate" => gate = true,
                    "--commit" => env.commit = Some(value("--commit")?),
                    "--hardware-model" => env.model = Some(value("--hardware-model")?),
                    "--hardware-cpu" => env.cpu = Some(value("--hardware-cpu")?),
                    "--memory-gib" => {
                        env.memory_gib = Some(
                            value("--memory-gib")?
                                .parse()
                                .map_err(|_| (USAGE, "--memory-gib는 정수입니다".to_owned()))?,
                        )
                    }
                    "--os-build" => env.os_build = Some(value("--os-build")?),
                    "--app-build" => env.app_build = Some(value("--app-build")?),
                    flag if flag.starts_with("--") => return Err(usage()),
                    path => files.push(path.to_owned()),
                }
                i += 1;
            }
            if files.is_empty() || (frames_path.is_some() && frames_path == out) {
                return Err(usage());
            }
            let budget = budget(repo_root).map_err(|e| (INTERNAL, e))?;
            let mut replays = Vec::new();
            for path in &files {
                let text =
                    std::fs::read_to_string(path).map_err(|e| (USAGE, format!("{path}: {e}")))?;
                replays
                    .push(ReplayFile::parse(&text).map_err(|e| (USAGE, format!("{path}: {e}")))?);
            }
            let first = replays[0].fixture;
            if replays
                .iter()
                .any(|r| r.fixture != first || r.fixture_hash != replays[0].fixture_hash)
            {
                return Err((
                    USAGE,
                    "한 번 실행의 재생 파일은 같은 fixture를 써야 합니다".to_owned(),
                ));
            }
            let fixture = load_fixture(&first).map_err(fixture_error)?;
            let mut frames = frames_path.as_ref().map(|_| String::from(FRAME_HEADER));
            let mut runs = Vec::new();
            for replay in &replays {
                runs.push(
                    runner::run_diagnostic(
                        replay,
                        &fixture,
                        frames.as_mut(),
                        Diagnostic::Run,
                        None,
                    )
                    .map_err(|e| (INTERNAL, e))?,
                );
            }
            let environment = environment(&env, repo_root).map_err(|e| (USAGE, e))?;
            let identity = FixtureIdentity {
                name: first.name,
                seed: first.seed,
                size: first.size,
                content_hash: replays[0].fixture_hash,
            };
            for run in &runs {
                // 구간 T3→T4 안의 scene build·가시 후보 계산·render graph 시간과 마지막 frame 가시 후보 수, 측정 전 열기의
                // 단계 시간(진단용, 판정 밖. 열기 합은 결과 `open_ns`).
                eprintln!(
                    "{}.{}: scene build p99 {}ns, 가시 후보 계산 p99 {}ns, render graph p99 {}ns, scene build {}회, \
                     가시 후보 {}/{}, 열기 {}ns(변환·layout {}ns, scene {}ns, 공간 인덱스 {}ns)",
                    run.scenario.name(),
                    run.cache.name(),
                    run.scene_build_p99_nanos,
                    run.cull_p99_nanos,
                    run.graph_compile_p99_nanos,
                    run.scene_builds,
                    run.cull_visible,
                    run.cull_candidates,
                    run.open.total_nanos(),
                    run.open.source_nanos,
                    run.open.scene_nanos,
                    run.open.index_nanos
                );
            }
            let result = build_result(environment, identity, &runs, &budget);
            for warning in &result.span_warnings {
                eprintln!("{}", span_warning_line(&result, warning));
            }
            let json = result.to_json();
            match out {
                Some(path) => {
                    std::fs::write(&path, &json).map_err(|e| (INTERNAL, format!("{path}: {e}")))?;
                    println!("재생 결과 기록 완료: {path}");
                }
                None => print!("{json}"),
            }
            if let (Some(path), Some(rows)) = (frames_path, frames) {
                write_new(&path, rows.as_bytes()).map_err(|e| (INTERNAL, e))?;
            }
            if gate {
                gate_outcome(&result)
            } else {
                Ok(())
            }
        }
        _ => Err(usage()),
    }
}
