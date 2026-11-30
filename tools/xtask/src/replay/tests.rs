//! core replay 테스트 (XI.2.6, XII.3.7, XVI.2.1, XVI.2.2, XVI.2.5, XVI.2.6, XXIV.3.3).

use super::*;
use std::path::PathBuf;

use stellar_diagnostics::trace_schema::{RENDER_GRAPH_COMPILE, SCENE_BUILD};
use stellar_renderer_core::graph_trace::RenderGraphCompileTrace;
use stellar_scene::incremental::SceneBuildTrace;

/// 테스트용 판정 sample 수(CLI 기본은 1,000).
const SAMPLES: u64 = 12;

/// core replay가 실행할 수 있는 시나리오(판정 밖 측정 포함).
fn supported() -> Vec<ReplayScenario> {
    ReplayScenario::every()
        .filter(|s| s.core_replay() == CoreReplay::Supported)
        .collect()
}

fn replay(
    scenario: ReplayScenario,
    fixture: &stellar_bench_fixtures::limits::VisibleFixture,
) -> ReplayFile {
    standard_replay(scenario, SMALL, fixture, SAMPLES, CacheState::Warm).unwrap()
}

/// 테스트용 작은 fixture(가시 node 2,000).
const SMALL: FixtureSpec = FixtureSpec {
    name: FixtureName::VisibleNodes,
    seed: 3,
    size: 2_000,
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

fn environment_fixed() -> ResultEnvironment {
    environment(
        &EnvironmentArgs {
            commit: Some("0123456789abcdef0123456789abcdef01234567".to_owned()),
            model: Some("Mac14,2".to_owned()),
            cpu: Some("Apple M1".to_owned()),
            memory_gib: Some(16),
            os_build: Some("25C56".to_owned()),
            app_build: Some("0.0.0".to_owned()),
        },
        &repo_root(),
    )
    .unwrap()
}

#[test]
fn trace_schemas_match_the_emitting_crates() {
    // 검증 기준(XI.2.6): scene·render graph trace field가 diagnostics schema와 같습니다.
    assert_eq!(SceneBuildTrace::EVENT, SCENE_BUILD.event);
    assert_eq!(SceneBuildTrace::FIELDS.as_slice(), SCENE_BUILD.fields);
    assert_eq!(RenderGraphCompileTrace::EVENT, RENDER_GRAPH_COMPILE.event);
    let names: Vec<&str> = RenderGraphCompileTrace {
        scene_revision: 0,
        start_nanos: 0,
        end_nanos: 0,
        cpu_nanos: 0,
        pass_count: 0,
        draw_count: 0,
        batch_count: 0,
        layer_count: 0,
    }
    .fields()
    .iter()
    .map(|(name, _)| *name)
    .collect();
    assert_eq!(names.as_slice(), RENDER_GRAPH_COMPILE.fields);
}

#[test]
fn replaying_twice_gives_the_same_semantics_and_trace_count() {
    // 검증 기준(XVI.2.2): 동일 replay 두 번 semantic/trace event count 동일.
    let fixture = load_fixture(&SMALL).unwrap();
    for scenario in supported() {
        for cache in CACHE_STATES {
            let file = standard_replay(scenario, SMALL, &fixture, SAMPLES, cache).unwrap();
            let first = run_replay(&file, &fixture).unwrap();
            let second = run_replay(&file, &fixture).unwrap();
            assert_eq!(first.traces.len() + first.setup_events, file.events.len());
            assert_eq!(first.traces.len(), second.traces.len());
            assert_eq!(
                first.scene_hash, second.scene_hash,
                "{scenario:?} {cache:?}"
            );
            assert_eq!(first.document_revision, second.document_revision);
            assert_eq!(first.scene_builds, second.scene_builds);
            assert_eq!(first.graph_compiles, file.events.len());
            // T0은 ManualClock timeline 시각입니다.
            for (trace, event) in first.traces.iter().zip(&file.events[file.measure_from..]) {
                assert_eq!(
                    trace.stamp(stellar_diagnostics::interaction::Stage::T0),
                    event.at_nanos
                );
                assert_eq!(trace.dimensions().kind, scenario.kind());
                assert_eq!(trace.dimensions().cache, cache);
            }
        }
    }
}

#[test]
fn every_supported_scenario_yields_the_requested_samples() {
    // 검증 기준(XVI.2.5): 시나리오마다 sample을 요청한 수 이상 만듭니다(CLI 기본 1,000).
    let fixture = load_fixture(&SMALL).unwrap();
    let scenarios = supported();
    // §38.1 게이트 10개 + 판정 밖 property-edit.
    assert_eq!(scenarios.len(), 11);
    for scenario in scenarios {
        let run = run_replay(&replay(scenario, &fixture), &fixture).unwrap();
        assert!(
            run.traces.len() as u64 >= SAMPLES,
            "{scenario:?}: {}",
            run.traces.len()
        );
    }
    // 엔진 경로가 이어지지 않은 시나리오는 재생 파일을 만들지 않습니다.
    for scenario in [
        ReplayScenario::TextEdit,
        ReplayScenario::TokenPropagation,
        ReplayScenario::ComponentUpdate,
    ] {
        let err =
            standard_replay(scenario, SMALL, &fixture, SAMPLES, CacheState::Warm).unwrap_err();
        assert!(
            err.contains("core replay가 아직 실행할 수 없습니다"),
            "{err}"
        );
    }
}

#[test]
fn scenarios_exercise_their_engine_paths() {
    // 검증 기준(XVI.2.5): 시나리오마다 해당 상호작용 경로를 실제로 지납니다.
    let fixture = load_fixture(&SMALL).unwrap();
    let run = |scenario| run_replay(&replay(scenario, &fixture), &fixture).unwrap();
    let pan = run(ReplayScenario::Pan);
    // pan·zoom·hover·select는 문서를 바꾸지 않고 scene도 다시 만들지 않습니다(첫 build만).
    for scenario in [
        ReplayScenario::Pan,
        ReplayScenario::Zoom,
        ReplayScenario::Hover,
        ReplayScenario::Select,
    ] {
        let r = run(scenario);
        assert_eq!(r.document_revision.0, 0, "{scenario:?}");
        assert_eq!(r.scene_builds, 1, "{scenario:?}");
        assert_eq!(r.scene_hash, pan.scene_hash, "{scenario:?}");
    }
    // 제스처는 preview 뒤 한 번 확정합니다.
    for scenario in [
        ReplayScenario::Drag,
        ReplayScenario::Resize,
        ReplayScenario::Rotate,
    ] {
        let r = run(scenario);
        assert_eq!(r.document_revision.0, 1, "{scenario:?}");
        assert!(r.scene_builds > 2, "{scenario:?}: {}", r.scene_builds);
        assert_ne!(r.scene_hash, pan.scene_hash, "{scenario:?}");
    }
    // undo: setup의 편집 SAMPLES개를 모두 되돌려 처음 scene으로 돌아갑니다.
    let undo = run(ReplayScenario::Undo);
    assert_eq!(undo.setup_events as u64, 4 * SAMPLES);
    assert_eq!(undo.document_revision.0, 2 * SAMPLES);
    assert_eq!(undo.scene_hash, pan.scene_hash);
    // redo: 다시 적용하면 setup 편집 뒤와 같은 scene입니다(짝수 번 왕복이라 처음 위치).
    let redo = run(ReplayScenario::Redo);
    assert_eq!(redo.setup_events as u64, 5 * SAMPLES);
    assert_eq!(redo.document_revision.0, 3 * SAMPLES);
    assert_eq!(redo.scene_hash, pan.scene_hash);
    // variant: 짝수 단계는 card를 숨기고 홀수 단계는 되돌립니다. 문서 revision은 그대로입니다.
    let variant = run(ReplayScenario::VariantChange);
    assert_eq!(variant.document_revision.0, 0);
    assert_eq!(variant.scene_builds as u64, 1 + SAMPLES);
    // 마지막 단계(홀수)는 Variant 없음이라 처음 scene입니다.
    assert_eq!(variant.scene_hash, pan.scene_hash);
    let odd = standard_replay(
        ReplayScenario::VariantChange,
        SMALL,
        &fixture,
        SAMPLES + 1,
        CacheState::Warm,
    )
    .unwrap();
    assert_ne!(
        run_replay(&odd, &fixture).unwrap().scene_hash,
        pan.scene_hash
    );
    // property-edit(ADR-0158): 단계마다 확정 transaction 하나와 scene commit 하나입니다. 종류마다 짝수 번 바꾸고
    // 되돌리면(16단계 = 종류마다 4번) 처음 scene으로 돌아갑니다.
    let property = run(ReplayScenario::PropertyEdit);
    assert_eq!(property.document_revision.0, SAMPLES);
    assert_eq!(property.scene_builds as u64, 1 + SAMPLES);
    let round_trip = standard_replay(
        ReplayScenario::PropertyEdit,
        SMALL,
        &fixture,
        16,
        CacheState::Warm,
    )
    .unwrap();
    let round_trip = run_replay(&round_trip, &fixture).unwrap();
    assert_eq!(round_trip.document_revision.0, 16);
    assert_eq!(round_trip.scene_hash, pan.scene_hash);
    assert_ne!(property.scene_hash, pan.scene_hash);
}

#[test]
fn variant_change_hides_only_cards() {
    // 회귀(ADR-0158 결정 2): Variant는 card 10개 중 1개만 숨깁니다. View root 직계의 숨김 section(1,001 node)·viewport 밖 section은
    // card가 아니므로 Variant 대상이 아닙니다. 예전에는 root 직계를 10개 간격으로 골라 401번째에 숨김 section이
    // 들어갔고, 단계마다 그 subtree 전체를 다시 변환했습니다.
    let fixture = load_fixture(&SMALL).unwrap();
    let picked = fixture.cards.len().div_ceil(10) as u64;
    let card_nodes = 5;
    let run = run_replay(&replay(ReplayScenario::VariantChange, &fixture), &fixture).unwrap();
    // 단계마다 다시 만드는 scene node는 고른 card subtree와 그 조상(View root)뿐입니다.
    let per_step = run.cache_observation.misses / SAMPLES;
    assert!(
        per_step <= picked * card_nodes + 1,
        "단계마다 다시 만든 node {per_step}개 > card {picked}개 subtree"
    );
    assert!(per_step >= picked, "{per_step}");
}

#[test]
fn render_draws_only_viewport_candidates() {
    // culling(ADR-0158 결정 4): render graph는 공간 인덱스로 고른 viewport 가시 후보만 그립니다. viewport 밖 section은
    // 후보에 들지 않고, 숨김 section은 후보에서 빠집니다.
    let fixture = load_fixture(&SMALL).unwrap();
    for scenario in [ReplayScenario::Pan, ReplayScenario::Drag] {
        let run = run_replay(&replay(scenario, &fixture), &fixture).unwrap();
        assert!(run.cull_visible > 0, "{scenario:?}");
        assert!(
            run.cull_visible <= fixture.visible_nodes,
            "{scenario:?}: 가시 후보 {} > 가시 node {}",
            run.cull_visible,
            fixture.visible_nodes
        );
        assert!(
            (run.cull_candidates as u64)
                < (fixture.built.model.node_count() as u64) - (fixture.offscreen_nodes as u64),
            "{scenario:?}: viewport 밖 section이 후보에 들었습니다({})",
            run.cull_candidates
        );
    }
}

#[test]
fn cold_first_preview_culls_with_the_previewed_bounds() {
    // 회귀(ADR-0158 결정 4): cold 측정 첫 event가 preview를 넣으면, 처음부터 만든 공간 인덱스를 preview 뒤 scene으로
    // 갱신해야 가시 후보가 preview 뒤 bounds로 골라집니다. 첫 card를 끌다가 측정 첫 event에서 viewport 밖으로
    // 옮기면, 그 frame의 가시 후보는 warm(preview마다 갱신)과 같아야 합니다.
    let fixture = load_fixture(&SMALL).unwrap();
    let drag = replay(ReplayScenario::Drag, &fixture);
    let (x, y) = match drag.events[0].input {
        super::file::ReplayInput::Down { x, y } => (x, y),
        ref other => panic!("{other:?}"),
    };
    let event = |n: u64, input| super::file::ReplayEvent {
        at_nanos: n * super::runner::FRAME_NANOS,
        input,
    };
    let file = |cache| ReplayFile {
        cache,
        measure_from: 2,
        events: vec![
            event(0, super::file::ReplayInput::Down { x, y }),
            event(
                1,
                super::file::ReplayInput::Move {
                    x: x + 10.0,
                    y: y + 10.0,
                },
            ),
            event(
                2,
                super::file::ReplayInput::Move {
                    x: x + 5_000.0,
                    y: y + 10.0,
                },
            ),
        ],
        ..drag.clone()
    };
    let warm = run_replay(&file(CacheState::Warm), &fixture).unwrap();
    let cold = run_replay(&file(CacheState::Cold), &fixture).unwrap();
    assert_eq!(
        (cold.cull_candidates, cold.cull_visible),
        (warm.cull_candidates, warm.cull_visible),
        "cold 첫 frame이 preview 전 bounds로 가시 후보를 골랐습니다"
    );
}

#[test]
fn other_fixtures_replay_the_same_scenarios() {
    // fixture(ADR-0158 결정 1): 큰 문서(가시 node가 문서의 10분의 1)와 64단 깊이 문서도 같은 시나리오를 재생합니다.
    for spec in [
        FixtureSpec {
            name: FixtureName::LargeDocument,
            seed: 3,
            size: 20_000,
        },
        FixtureSpec {
            name: FixtureName::DeepDocument,
            seed: 3,
            size: 64,
        },
    ] {
        let fixture = load_fixture(&spec).unwrap();
        for scenario in supported() {
            for cache in CACHE_STATES {
                let file = standard_replay(scenario, spec, &fixture, 4, cache).unwrap();
                let run = run_replay(&file, &fixture)
                    .unwrap_or_else(|e| panic!("{spec:?} {scenario:?} {cache:?}: {e}"));
                assert!(run.traces.len() >= 4, "{spec:?} {scenario:?}");
                assert!(
                    run.cache_consistent,
                    "{spec:?} {scenario:?} {cache:?} {:?}",
                    run.cache_observation
                );
                assert!(run.cull_visible > 0, "{spec:?} {scenario:?}");
            }
        }
        // 재생 파일은 fixture 이름·규모를 그대로 담고 다시 읽힙니다.
        let file =
            standard_replay(ReplayScenario::Drag, spec, &fixture, 4, CacheState::Warm).unwrap();
        let parsed = ReplayFile::parse(&file.to_text()).unwrap();
        assert_eq!(parsed.fixture, spec);
    }
    // 큰 문서: 활성 node 20,000 중 가시 2,000. 화면 밖 node는 가시 후보에 들지 않습니다.
    let large = load_fixture(&FixtureSpec {
        name: FixtureName::LargeDocument,
        seed: 3,
        size: 20_000,
    })
    .unwrap();
    assert_eq!(large.built.model.node_count(), 20_000);
    assert_eq!(large.visible_nodes, 2_000);
    let pan = run_replay(&replay_spec(ReplayScenario::Pan, &large), &large).unwrap();
    assert!(pan.cull_visible <= 2_000, "{}", pan.cull_visible);
    // 깊이 문서: 편집 대상 card는 64단 chain의 첫 단이고, property-edit의 layout 대상은 가장 깊은 Frame입니다.
    let deep = load_fixture(&FixtureSpec {
        name: FixtureName::DeepDocument,
        seed: 3,
        size: 64,
    })
    .unwrap();
    assert_eq!(deep.cards.len(), 1);
}

fn replay_spec(
    scenario: ReplayScenario,
    fixture: &stellar_bench_fixtures::limits::VisibleFixture,
) -> ReplayFile {
    let spec = FixtureSpec {
        name: FixtureName::LargeDocument,
        seed: 3,
        size: fixture.built.model.node_count() as u64,
    };
    standard_replay(scenario, spec, fixture, SAMPLES, CacheState::Warm).unwrap()
}

#[test]
fn cache_setup_matches_observed_hits_and_misses() {
    // 검증 기준(XVI.2.6): cache setup이 실제 hit/miss count와 일치하고 결과 metadata에 남습니다.
    let fixture = load_fixture(&SMALL).unwrap();
    for scenario in supported() {
        let warm = run_replay(
            &standard_replay(scenario, SMALL, &fixture, SAMPLES, CacheState::Warm).unwrap(),
            &fixture,
        )
        .unwrap();
        let cold = run_replay(
            &standard_replay(scenario, SMALL, &fixture, SAMPLES, CacheState::Cold).unwrap(),
            &fixture,
        )
        .unwrap();
        assert!(
            warm.cache_consistent,
            "{scenario:?} {:?}",
            warm.cache_observation
        );
        assert!(
            cold.cache_consistent,
            "{scenario:?} {:?}",
            cold.cache_observation
        );
        assert_eq!(warm.cache_observation.full_builds, 0, "{scenario:?}");
        let first = cold.cache_observation.first.expect("cold 첫 build");
        assert!(
            first.full && first.hits == 0 && first.misses > 0,
            "{scenario:?}"
        );
        // cache 상태는 결과만 바꾸지 scene 의미는 같습니다.
        assert_eq!(warm.scene_hash, cold.scene_hash, "{scenario:?}");
        if let Some(first) = warm.cache_observation.first {
            assert!(first.hits > 0, "{scenario:?}");
        }
    }
    // 선언과 다른 관측은 불일치로 판정합니다: warm 파일을 cold처럼 측정한 결과를 warm으로 판정하면 실패.
    let file = standard_replay(
        ReplayScenario::Drag,
        SMALL,
        &fixture,
        SAMPLES,
        CacheState::Cold,
    )
    .unwrap();
    let cold = run_replay(&file, &fixture).unwrap();
    assert!(stellar_diagnostics::latency_scenario::check_cache_setup(
        CacheState::Warm,
        &cold.cache_observation
    )
    .is_err());
}

#[test]
fn inputs_a_scenario_does_not_define_are_rejected() {
    // 해석하지 않는 key나 시나리오가 정의하지 않은 commit 단계는 아무 일도 하지 않는 sample이 되므로 거부합니다.
    let fixture = load_fixture(&SMALL).unwrap();
    let mut undo = replay(ReplayScenario::Undo, &fixture);
    let last = undo.events.last().unwrap().at_nanos;
    undo.events.push(super::file::ReplayEvent {
        at_nanos: last,
        input: super::file::ReplayInput::Key {
            key: "a".to_owned(),
            modifiers: super::file::Modifiers::NONE,
        },
    });
    let err = run_replay(&undo, &fixture).unwrap_err();
    assert!(err.contains("해석하지 않는 key"), "{err}");
    let mut pan = replay(ReplayScenario::Pan, &fixture);
    let last = pan.events.last().unwrap().at_nanos;
    pan.events.push(super::file::ReplayEvent {
        at_nanos: last,
        input: super::file::ReplayInput::Commit { step: 0 },
    });
    let err = run_replay(&pan, &fixture).unwrap_err();
    assert!(err.contains("commit 단계를 정의하지 않습니다"), "{err}");
}

#[test]
fn drag_commits_once_and_previews_keep_the_document_revision() {
    // 검증 기준(XII.3.7): drag 중 document revision 증가 없음, pointer up에서만 확정.
    let fixture = load_fixture(&SMALL).unwrap();
    for scenario in [ReplayScenario::Drag, ReplayScenario::Resize] {
        let file = replay(scenario, &fixture);
        let run = run_replay(&file, &fixture).unwrap();
        assert_eq!(run.document_revision.0, 1, "{scenario:?}");
        // 첫 build + threshold를 넘은 이동마다 preview 1회 + 확정 1회.
        assert!(
            run.scene_builds as u64 > SAMPLES / 2,
            "{scenario:?}: {}",
            run.scene_builds
        );
    }
}

#[test]
fn result_schema_is_identical_across_runs() {
    // 검증 기준(XXIV.3.3): result schema identical.
    let fixture = load_fixture(&SMALL).unwrap();
    let budget = budget(&repo_root()).unwrap();
    let identity = FixtureIdentity {
        name: SMALL.name,
        seed: SMALL.seed,
        size: SMALL.size,
        content_hash: *fixture.content_hash.digest(),
    };
    let shape = |json: &str| -> Vec<String> {
        // 숫자·hash 값을 지운 구조. gate 위반 목록의 길이는 측정값에 따라 달라지므로 그 앞까지 비교합니다.
        let json = &json[..json.find("\"violations\"").expect("violations key")];
        json.split('"')
            .enumerate()
            .filter(|(i, _)| i % 2 == 1)
            .map(|(_, token)| token.to_owned())
            .filter(|token| !token.chars().all(|c| c.is_ascii_hexdigit()))
            .collect()
    };
    let mut shapes = Vec::new();
    for _ in 0..2 {
        let runs: Vec<ReplayRun> = [ReplayScenario::Pan, ReplayScenario::Drag]
            .iter()
            .map(|s| run_replay(&replay(*s, &fixture), &fixture).unwrap())
            .collect();
        let result = build_result(environment_fixed(), identity, &runs, &budget);
        // 실행한 2개 + 없는 required 조합(13 × 2 − 2)은 sample 0개로 들어가 gate에서 실패합니다.
        assert_eq!(result.scenarios.len(), 26);
        assert!(result.scenarios[..2]
            .iter()
            .all(|s| s.latency.count == SAMPLES + 2));
        assert!(result.scenarios[2..].iter().all(|s| s.latency.count == 0));
        assert!(!result.passed());
        let no_samples = result
            .violations
            .iter()
            .filter(|v| v.metric == stellar_diagnostics::analyzer::GateMetric::NoSamples)
            .count();
        assert_eq!(no_samples, 24);
        // 실행한 시나리오도 sample이 scenario_min_samples보다 적어 실패합니다.
        assert!(result.violations.iter().any(|v| {
            v.metric == stellar_diagnostics::analyzer::GateMetric::TooFewSamples && v.scenario < 2
        }));
        shapes.push(shape(&result.to_json()));
    }
    assert_eq!(shapes[0], shapes[1]);
}

#[test]
fn cli_records_and_runs_replay_files() {
    // lane 검증: `cargo xtask replay` CLI.
    let dir = std::env::temp_dir().join(format!("stellar-replay-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let replay = dir.join("drag.replay");
    let suite = dir.join("suite");
    let result = dir.join("result.json");
    let args = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    run_cli(
        &args(&[
            "record",
            "drag",
            "--out",
            replay.to_str().unwrap(),
            "--seed",
            "3",
            "--size",
            "2000",
            "--samples",
            "5",
            "--cache",
            "cold",
        ]),
        &repo_root(),
    )
    .unwrap();
    let text = std::fs::read_to_string(&replay).unwrap();
    assert!(text.starts_with("stellar-replay v2\nfixture visible-nodes 3 2000\n"));
    assert!(text.contains("\ncache cold\nmeasure-from 0\n"));
    // 엔진 경로가 이어지지 않은 시나리오는 사용법 오류입니다.
    let refused = run_cli(
        &args(&["record", "text-edit", "--out", replay.to_str().unwrap()]),
        &repo_root(),
    )
    .unwrap_err();
    assert_eq!(refused.0, 64, "{}", refused.1);
    run_cli(
        &args(&[
            "record-suite",
            "--dir",
            suite.to_str().unwrap(),
            "--seed",
            "3",
            "--size",
            "2000",
            "--samples",
            "3",
        ]),
        &repo_root(),
    )
    .unwrap();
    let mut names: Vec<String> = std::fs::read_dir(&suite)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    // §38.1 게이트 10개와 판정 밖 property-edit, 각각 warm·cold.
    assert_eq!(names.len(), 22);
    assert!(names.contains(&"undo.cold.replay".to_owned()));
    assert!(names.contains(&"property-edit.warm.replay".to_owned()));
    assert!(!names.iter().any(|n| n.starts_with("text-edit")));
    // 다른 fixture: `--size`가 없으면 fixture 기본 규모(깊이 64)를 씁니다.
    let deep = dir.join("deep.replay");
    run_cli(
        &args(&[
            "record",
            "hover",
            "--out",
            deep.to_str().unwrap(),
            "--fixture",
            "deep-document",
            "--samples",
            "3",
        ]),
        &repo_root(),
    )
    .unwrap();
    let deep_text = std::fs::read_to_string(&deep).unwrap();
    assert!(deep_text.contains("\nfixture deep-document 1 64\n"));
    assert_eq!(
        run_cli(
            &args(&[
                "record",
                "hover",
                "--out",
                deep.to_str().unwrap(),
                "--fixture",
                "my-project",
            ]),
            &repo_root(),
        )
        .unwrap_err()
        .0,
        64
    );
    run_cli(
        &args(&[
            "run",
            replay.to_str().unwrap(),
            "--out",
            result.to_str().unwrap(),
            "--commit",
            "0123456789abcdef0123456789abcdef01234567",
            "--hardware-model",
            "Mac14,2",
            "--hardware-cpu",
            "Apple M1",
            "--memory-gib",
            "16",
            "--os-build",
            "25C56",
            "--app-build",
            "0.0.0",
        ]),
        &repo_root(),
    )
    .unwrap();
    let json = std::fs::read_to_string(&result).unwrap();
    assert!(json.contains("\"schema\": \"stellar.performance-result.v3\""));
    assert!(json.contains("\n  \"span_warnings\": ["));
    assert!(json.contains("\"kind\": \"drag\""));
    assert!(json.contains("\"cache\": {\"state\": \"cold\""));
    assert!(!json.contains(dir.to_str().unwrap()));
    // 잘못된 인자와 다른 fixture hash는 거부합니다.
    assert_eq!(run_cli(&args(&["spin"]), &repo_root()).unwrap_err().0, 64);
    let tampered = text.replace(
        "fixture visible-nodes 3 2000",
        "fixture visible-nodes 4 2000",
    );
    std::fs::write(&replay, tampered).unwrap();
    let err = run_cli(&args(&["run", replay.to_str().unwrap()]), &repo_root()).unwrap_err();
    assert_eq!(err.0, 70, "{}", err.1);
    let _ = std::fs::remove_dir_all(&dir);
}
