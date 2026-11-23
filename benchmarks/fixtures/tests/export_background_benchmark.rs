//! export background workload benchmark: export가 interaction T0~T5 경로를 막지 않는지 (XX.5.3, ADR-0142 결정 6).
//!
//! 같은 프로세스에서 두 일을 함께 돌립니다.
//!
//! | 일 | 경로 |
//! |---|---|
//! | interaction | core replay(`cargo xtask replay`와 같은 `run_replay`): T0 입력 → T1 hit test → T2 command → T3 layout → T4 scene·render graph. 가시 node 20,000 fixture의 drag 시나리오 |
//! | export | 같은 문서를 저장한 프로젝트에서 `stellar render`·MCP `document.export_png`와 같은 `render_view_png`를 background thread가 끝없이 반복(scene 변환 → 사전 진단 → CPU 렌더 → PNG encode) |
//!
//! 판정은 export가 도는 동안의 interaction sample에 release gate(XVI.4.4: p50 ≤ 5, p95 ≤ 7, p99 ≤ 9, 통제 가능 최댓값 ≤ 10 ms,
//! sample ≥ 1,000)를 그대로 적용합니다. export 없는 같은 재생(baseline)도 재서 JSON에 함께 냅니다.
//!
//! resource policy(ADR-0142 결정 6)를 같이 확인합니다.
//!
//! - export는 interaction thread가 아닌 thread에서만 실행합니다(thread id 비교).
//! - export 입력은 저장 generation에서 만든 불변 scene이고, interaction 경로(문서 state·history·scene)와 공유하는 잠금이 없습니다.
//! - export는 interaction 측정 구간 내내 실제로 돌았습니다(측정 전 export 한 번 완료 뒤 반복 중에 측정 시작, 측정이 끝난
//!   뒤에 멈춤). 측정 구간 안에서 끝난 export 수(`exports_overlapped`)는 결과 JSON에 기록합니다. 가시 node 20,000 View의
//!   CPU export 한 번이 재생 전체보다 길 수 있어 0일 수 있으며, 그래도 export는 측정 구간 전체와 겹쳐 있습니다.
//!
//! - 측정 실행(release, 결과 JSON 한 줄): `cargo test --release -p stellar-bench-fixtures --test export_background_benchmark -- --ignored --nocapture`
//! - 기본 `cargo test`는 작은 sample로 같은 구성·policy만 확인합니다(시간 판정 없음, debug build 시간은 대표성이 없음).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::{self, ThreadId};

use stellar_bench_fixtures::limits::VisibleFixture;
use stellar_diagnostics::analyzer::{
    analyze, release_gate, GateScenario, LatencySample, LatencyStats,
};
use stellar_diagnostics::budget::InteractionBudget;
use stellar_diagnostics::interaction::CacheState;
use stellar_ops::export_png::view::{render_view_png, ViewPngRequest};
use stellar_ops::snapshot::open_snapshot;
use stellar_ops::test_support::{save_documents, scaffold_project, TempDir};
use xtask::replay::file::ReplayScenario;
use xtask::replay::runner::{load_fixture, run_replay, standard_replay, ReplayRun};
use xtask::replay::DEFAULT_FIXTURE;

/// 성능 예산 파일(저장소 root 기준).
const BUDGETS: &str = include_str!("../../../config/performance-budgets.yaml");

/// background export 결과.
#[derive(Debug, Default)]
struct ExportWorkload {
    /// 완료한 export 수.
    completed: u64,
    /// 실패한 export 수(0이어야 함).
    failed: u64,
    /// 마지막 PNG byte 수.
    bytes: u64,
    /// export thread.
    thread: Option<ThreadId>,
    /// 실패 문장(첫 번째).
    first_error: Option<String>,
}

/// 측정 결과.
struct Measurement {
    run: ReplayRun,
    stats: LatencyStats,
    export: Option<ExportWorkload>,
    /// 측정 구간 안에서 완료한 export 수.
    overlapped: u64,
    interaction_thread: ThreadId,
}

fn budget() -> InteractionBudget {
    InteractionBudget::parse(BUDGETS).expect("performance-budgets interaction 절")
}

fn samples_of(run: &ReplayRun) -> Vec<LatencySample> {
    run.traces
        .iter()
        .map(|trace| LatencySample::controllable(trace.logical_latency_nanos()))
        .collect()
}

/// fixture 문서를 저장한 프로젝트(export 입력).
fn export_project(fixture: &VisibleFixture) -> TempDir {
    let dir = TempDir::new("export-background");
    scaffold_project(&dir.path);
    save_documents(&dir.path, &[&fixture.built.model]);
    dir
}

/// interaction 재생을 재고, `with_export`면 그동안 background thread가 export를 반복합니다.
fn measure(fixture: &VisibleFixture, samples: u64, with_export: Option<&TempDir>) -> Measurement {
    let replay = standard_replay(
        ReplayScenario::Drag,
        DEFAULT_FIXTURE,
        fixture,
        samples,
        CacheState::Warm,
    )
    .expect("drag 재생 파일");
    let stop = Arc::new(AtomicBool::new(false));
    let completed = Arc::new(AtomicU64::new(0));
    let worker = with_export.map(|project| {
        let snapshot = open_snapshot(&project.path).expect("export snapshot");
        let request = ViewPngRequest {
            document: fixture.built.model.definition().id,
            view: fixture.view,
            scale: 1.0,
            profile: "srgb".into(),
            background: Some("#ffffff".into()),
            output: project.path.join("background.png"),
            // fixture 이미지 asset 내용은 저장하지 않았습니다(없는 이미지 진단 확인). Text는 headless에서 빠집니다.
            accept_issues: true,
            omit_skipped: true,
        };
        let (stop, completed) = (stop.clone(), completed.clone());
        thread::spawn(move || {
            let mut workload = ExportWorkload {
                thread: Some(thread::current().id()),
                ..ExportWorkload::default()
            };
            while !stop.load(Ordering::Acquire) {
                match render_view_png(&snapshot, &request) {
                    Ok(rendered) => {
                        workload.completed += 1;
                        workload.bytes = rendered.file.bytes().len() as u64;
                        completed.fetch_add(1, Ordering::AcqRel);
                    }
                    Err(error) => {
                        workload.failed += 1;
                        workload
                            .first_error
                            .get_or_insert_with(|| error.to_string());
                        // 실패해도 측정 시작을 막지 않게 완료 수를 올립니다(판정은 failed로 함).
                        completed.fetch_add(1, Ordering::AcqRel);
                        break;
                    }
                }
            }
            workload
        })
    });
    if worker.is_some() {
        // export가 한 번 끝나 정상 상태로 반복하는 중에 측정을 시작합니다. 측정이 끝날 때까지 멈추지 않으므로 export는
        // 측정 구간 전체와 겹칩니다.
        while completed.load(Ordering::Acquire) == 0 {
            thread::yield_now();
        }
    }
    let before = completed.load(Ordering::Acquire);
    let run = run_replay(&replay, fixture).expect("core replay");
    let overlapped = completed.load(Ordering::Acquire) - before;
    stop.store(true, Ordering::Release);
    let export = worker.map(|worker| worker.join().expect("export thread"));
    let stats = analyze(&samples_of(&run), &budget());
    Measurement {
        run,
        stats,
        export,
        overlapped,
        interaction_thread: thread::current().id(),
    }
}

fn stats_json(stats: &LatencyStats) -> String {
    format!(
        "{{\"count\":{},\"p50_us\":{},\"p95_us\":{},\"p99_us\":{},\"max_us\":{},\"over_limit\":{}}}",
        stats.count,
        stats.p50_nanos / 1_000,
        stats.p95_nanos / 1_000,
        stats.p99_nanos / 1_000,
        stats.max_nanos / 1_000,
        stats.over_limit
    )
}

/// resource policy(모듈 문서)를 확인합니다.
fn check_policy(measured: &Measurement) {
    let export = measured.export.as_ref().expect("export workload");
    assert_eq!(export.failed, 0, "export 실패: {:?}", export.first_error);
    assert!(
        export.completed >= 1 && export.bytes > 0,
        "export가 PNG를 냄"
    );
    assert_ne!(
        export.thread,
        Some(measured.interaction_thread),
        "export는 interaction thread 밖"
    );
    // 측정 시작 전에 export가 한 번 끝났고(정상 반복 중), 측정이 끝난 뒤에 멈췄으므로 측정 구간 전체와 겹칩니다.
    assert!(
        export.completed > measured.overlapped,
        "측정 전 export 완료"
    );
    assert!(measured.run.cache_consistent, "warm cache setup 관측 일치");
}

#[test]
fn export_runs_beside_the_interaction_replay_under_the_resource_policy() {
    // 작은 sample로 구성·policy만 확인합니다(시간 판정 없음).
    let fixture = load_fixture(&xtask::replay::file::FixtureSpec {
        size: 500,
        ..DEFAULT_FIXTURE
    })
    .expect("fixture");
    let project = export_project(&fixture);
    let baseline = measure(&fixture, 20, None);
    let with_export = measure(&fixture, 20, Some(&project));
    assert!(baseline.export.is_none());
    assert_eq!(baseline.stats.count, with_export.stats.count, "같은 재생");
    assert_eq!(
        baseline.run.scene_hash, with_export.run.scene_hash,
        "export는 interaction 결과를 바꾸지 않음"
    );
    check_policy(&with_export);
}

#[test]
#[ignore = "release 측정: cargo test --release -p stellar-bench-fixtures --test export_background_benchmark -- --ignored --nocapture"]
fn interaction_gate_holds_while_exporting() {
    let budget = budget();
    let fixture = load_fixture(&DEFAULT_FIXTURE).expect("fixture");
    let project = export_project(&fixture);
    let samples = budget.scenario_min_samples;
    let baseline = measure(&fixture, samples, None);
    let with_export = measure(&fixture, samples, Some(&project));
    check_policy(&with_export);
    let export = with_export.export.as_ref().unwrap();
    let gate = |measured: &Measurement| {
        release_gate(
            &[GateScenario {
                required: true,
                stats: measured.stats,
                cache_consistent: measured.run.cache_consistent,
            }],
            &budget,
        )
    };
    let violations = gate(&with_export);
    println!(
        "{{\"benchmark\":\"export-background\",\"scenario\":\"drag\",\"visible_nodes\":{},\"baseline\":{},\"with_export\":{},\"exports_completed\":{},\"exports_overlapped\":{},\"export_png_bytes\":{},\"gate_violations\":{}}}",
        fixture.visible_nodes,
        stats_json(&baseline.stats),
        stats_json(&with_export.stats),
        export.completed,
        with_export.overlapped,
        export.bytes,
        violations.len()
    );
    assert!(
        violations.is_empty(),
        "export 중 interaction gate 위반: {}",
        violations
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    );
}
