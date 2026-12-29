//! core-only 입력 재생 runner (XVI.2.2, XVI.2.5, XVI.2.6, ADR-0084 결정 6·9, ADR-0096 결정 3·4·5, ADR-0170).
//!
//! UI 없이 재생 event마다 아래 순서를 실행하고 T0~T5를 기록합니다.
//!
//! | stage | 재생에서 하는 일 |
//! |---|---|
//! | T0 | event의 ManualClock timeline 시각 |
//! | T1 | 좌표 변환, 누름·hover면 canvas hit test(transient handle 먼저), 상호작용 상태 기계, key 해석 |
//! | T2 | 뗌 확정이면 `CommandTransaction` 하나를 history에 기록, undo·redo면 history 재생(이동은 preview만) |
//! | T3 | 바뀐 node의 scene source 편집(View Variant 포함), 증분 layout과 layout rect 무효화 |
//! | T4 | scene 갱신(preview 주입 또는 확정 반영), 바뀐 scene의 공간 인덱스 갱신, viewport 가시 후보(culling), render graph compile·batching |
//! | T5 | core에는 GPU 제출이 없어 T4와 같습니다 |
//!
//! render graph는 공간 인덱스로 고른 가시 후보([`SceneSpatialIndex::visible_candidates`])만 그립니다(ADR-0158). 그래서 화면 밖 node는
//! draw에 들지 않고, 가시 후보 계산 비용이 T4에 들어갑니다. 지금 앱의 그리기 경로는 culling을 하지 않으므로
//! (`visible: None`) 이 몫은 앱이 지금 내는 비용이 아닙니다. culling을 넣기 전 build의 결과와 섞어 비교하지 말고, 진단
//! 줄의 가시 후보 계산 p99로 따로 봅니다.
//!
//! T1~T5는 T0에 그 event 처리 시작부터의 실제 경과를 더한 값입니다. 그래서 trace는 ManualClock timeline에 맞춰
//! 정렬되고 구간 값은 실제 계산 시간입니다. 같은 재생은 trace 수와 마지막 scene semantic hash가 같습니다.
//!
//! # 시나리오(XVI.2.5)
//!
//! [`standard_replay`]가 시나리오마다 판정 sample `samples`개 이상(기본 1,000)을 만드는 재생 파일을 씁니다.
//!
//! | 시나리오 | 도구·입력 |
//! |---|---|
//! | pan | Hand, 화면 가운데 누르고 이동 |
//! | zoom | Zoom, 화면 가운데 누르고 좌우 scrub |
//! | drag | Move, 선택한 첫 card 가운데 누르고 이동 |
//! | resize | Move, 선택한 첫 card 오른쪽 아래 모서리 handle |
//! | rotate | Move, 선택한 첫 card 오른쪽 위 회전 영역을 누르고 중심 둘레로 이동 |
//! | hover | 누르지 않은 이동, 이동마다 hit test |
//! | select | Move, 화면 안 card를 차례로 클릭(card가 하나인 `deep-document`는 같은 card를 반복해 클릭) |
//! | variant-change | `commit n`: 짝수 단계는 card 10개 중 1개를 숨기는 View Variant, 홀수 단계는 Variant 없음 |
//! | undo | setup: 첫 card를 `samples`번 끌어 history를 쌓음. 측정: `cmd+z` |
//! | redo | setup: undo와 같고 모두 undo. 측정: `cmd+shift+z` |
//! | property-edit | `commit n`(§6.4 단일 속성 변경 계약, ADR-0158·ADR-0170): `n % 4`가 0이면 첫 card 아래 가장 깊은 Frame의 width·height, 1이면 큰 컨테이너(View root 직계 Frame 가운데 자손이 가장 많은 것)의 변환, 2면 첫 card의 배경색, 3이면 첫 card의 변환을 확정 command 하나로 바꿉니다. 같은 종류의 짝수 번째는 바꾸고 홀수 번째는 되돌립니다 |
//!
//! card는 fixture가 알려 준 편집 대상 Frame([`VisibleFixture::cards`])입니다. 숨김 section과 viewport 밖 section은
//! card가 아닙니다.
//!
//! Text Edit·Token Propagation·Component Update는 엔진 경로가 아직 문서 → scene에 이어지지 않아
//! ([`CoreReplay::NotConnected`]) 재생 파일을 만들지 않습니다.
//!
//! # fixture(ADR-0158)
//!
//! | 이름 | 규모 | 문서 |
//! |---|---|---|
//! | `visible-nodes` | 가시 node 목표(기본 20,000) | 가시 card, 숨김 section, viewport 밖 section |
//! | `large-document` | 활성 문서 node 목표(기본 200,000) | 같은 구성에서 viewport 밖 section을 늘림(가시는 10분의 1, 최대 20,000) |
//! | `deep-document` | 깊이(기본 64) | View root 아래 Frame 64단 chain(단마다 Shape·Text 형제) |
//!
//! # 열기와 cache setup(XVI.2.6, ADR-0170 결정 3)
//!
//! **열기**는 문서에서 layout을 처음부터 계산하고(scene 변환과 함께), scene을 처음부터 build하고, 공간 인덱스를 만드는
//! 일입니다. 측정 밖이고 sample에 들지 않습니다. 그 시간은 [`ReplayRun::open`]에 남깁니다(결과 `open_ns`, 판정 밖).
//!
//! core replay의 cache는 증분 scene build의 node 결과와 render graph compiler의 이전 frame 조각(그리기 경로)입니다.
//!
//! - `warm`: 문서를 연 뒤 setup event가 남긴 결과를 그대로 두고 측정합니다. setup event가 없으면 측정 전에 frame 하나를
//!   그려 그리기 경로도 데웁니다(그 단계 기록은 버림, ADR-0158 개정).
//! - `cold`: 문서를 연 직후, 그리기 경로가 빈 상태에서 측정합니다. setup event가 있으면 setup 뒤 측정 직전에 지금 문서를
//!   다시 열고(layout·scene·공간 인덱스를 처음부터, 측정 밖) render graph compiler를 비웁니다. 그래서 측정 첫 frame이
//!   render graph를 처음부터 compile합니다.
//!
//! 측정 구간의 scene build마다 hit(`shared`)·miss(`rebuilt`)와 첫 render graph compile의 재사용을 모아
//! [`check_cache_setup`]으로 선언과 맞는지 판정합니다.

mod bindings;
mod compare;

pub use compare::HitCounts;
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Instant;

use stellar_bench_fixtures::error::FixtureError;
use stellar_bench_fixtures::limits::{
    deep_document_fixture, large_document, visible_nodes, VisibleFixture,
};
use stellar_commands::change::{node_keys, ChangeRecorder, ChangeSet};
use stellar_commands::command::Command;
use stellar_commands::id::{CommandId, CommandOrigin};
use stellar_commands::property::{PropertyValue, SetProperty};
use stellar_commands::request::CommandRequest;
use stellar_commands::selection::WindowViewState;
use stellar_commands::state::DocumentState;
use stellar_commands::transaction::CommandTransaction;
use stellar_core_types::clock::MonotonicClock;
use stellar_core_types::color::{Color, ColorSpace};
use stellar_core_types::ids::{StableId, WindowSessionId};
use stellar_core_types::property::PropertyPath;
use stellar_core_types::revision::DocumentRevision;
use stellar_core_types::typed_value::TypedValue;
use stellar_core_types::value::{Size2, Transform2D, Vec2};
use stellar_diagnostics::interaction::{
    CacheState, CompletedTrace, DocumentSizeBucket, InteractionTrace, InteractionTraceIds, Stage,
    StageSpan, TraceDimensions, VisibleNodeBucket,
};
use stellar_diagnostics::latency_scenario::{
    check_cache_setup, CacheBuild, CacheObservation, CompileBuild, CoreReplay,
};
use stellar_diagnostics::result::FixtureName;
use stellar_diagnostics::trace_schema::{validate, TraceRecord};
use stellar_document::component::variant_override::VariantOverrideSet;
use stellar_document::frame::keys as frame_keys;
use stellar_document::model::DocumentModel;
use stellar_document::modifier_metadata::InvalidationSet;
use stellar_history::history::History;
use stellar_renderer_core::batching::{batch_frame, TargetInfo};
use stellar_renderer_core::clip_plan::ClipCapabilities;
use stellar_renderer_core::graph_trace::{
    compile_frame_traced_with_index, RenderGraphCompileTrace, TraceClock,
};
use stellar_renderer_core::pass_compiler::{
    compile_frame, CompileInput, EffectBoundaries, FrameCompiler, FramePlan,
};
use stellar_renderer_core::render_graph::{ClearColor, SampleCount, TextureFormat};
use stellar_runtime::canvas::scene_source::{
    document_scene_source, scene_edits_observed, scene_invalidations, DocumentSceneSource,
    SceneEditPhase, SceneSourceOptions,
};
use stellar_runtime::worker_pool::{WorkerPool, WorkerPoolConfig};
use stellar_scene::dirty::{SceneDirtySet, SceneInvalidation};
use stellar_scene::incremental::{IncrementalScene, SceneBuildTrace, ScenePreview};
use stellar_scene::interaction::{
    InteractionConfig, InteractionController, InteractionKind as GestureKind, InteractionOutcome,
    InteractionPreview, InteractionStep, InteractionTool, PressContext, PressTarget,
};
use stellar_scene::narrow_phase::{LayoutBoxesOnly, NarrowPhaseOptions};
use stellar_scene::source::{SceneKey, SourceEdit, SourceKind};
use stellar_scene::spatial::SceneSpatialIndex;
use stellar_scene::transient::{hit_test_canvas, CanvasHit, HandleMetrics, TransientLayer};
use stellar_scene::visibility::Viewport;

use super::file::{FixtureSpec, Modifiers, ReplayEvent, ReplayFile, ReplayInput, ReplayScenario};

/// 프로세스 단조 시계(실제 경과 측정).
#[derive(Debug, Clone, Copy)]
pub struct WallClock {
    origin: Instant,
}

impl WallClock {
    /// 지금을 0으로 하는 시계.
    pub fn new() -> WallClock {
        WallClock {
            origin: Instant::now(),
        }
    }
}

impl Default for WallClock {
    fn default() -> WallClock {
        WallClock::new()
    }
}

impl MonotonicClock for WallClock {
    fn now_nanos(&self) -> u64 {
        u64::try_from(self.origin.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }
}

impl TraceClock for WallClock {
    fn now_nanos(&self) -> u64 {
        MonotonicClock::now_nanos(self)
    }
}

/// 문서 열기(측정 밖)의 단계 시간(ns, ADR-0170 결정 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OpenCost {
    /// 문서 → scene source 변환과 layout 전체 계산(`document_scene_source`).
    pub source_nanos: u64,
    /// scene을 처음부터 build.
    pub scene_nanos: u64,
    /// 공간 인덱스 build.
    pub index_nanos: u64,
}

impl OpenCost {
    /// 세 단계 합.
    pub fn total_nanos(&self) -> u64 {
        self.source_nanos
            .saturating_add(self.scene_nanos)
            .saturating_add(self.index_nanos)
    }
}

/// 문서를 엽니다: scene source(layout 포함)·scene·공간 인덱스를 처음부터 만들고 단계 시간을 잽니다.
fn open_document<'a>(
    model: &'a DocumentModel,
    root: StableId,
    options: SceneSourceOptions<'a>,
    revision: DocumentRevision,
    wall: &WallClock,
) -> Result<
    (
        DocumentSceneSource,
        IncrementalScene,
        SceneBuildTrace,
        SceneSpatialIndex,
        OpenCost,
    ),
    String,
> {
    let t0 = MonotonicClock::now_nanos(wall);
    let source =
        document_scene_source(model, root, options).map_err(|e| format!("scene source: {e}"))?;
    let t1 = MonotonicClock::now_nanos(wall);
    let (scene, first) = IncrementalScene::build(source.source.clone(), revision, wall)
        .map_err(|e| format!("scene build: {e}"))?;
    let t2 = MonotonicClock::now_nanos(wall);
    let index = SceneSpatialIndex::build(scene.snapshot());
    let t3 = MonotonicClock::now_nanos(wall);
    let cost = OpenCost {
        source_nanos: t1.saturating_sub(t0),
        scene_nanos: t2.saturating_sub(t1),
        index_nanos: t3.saturating_sub(t2),
    };
    Ok((source, scene, first, index, cost))
}

/// 재생 결과.
#[derive(Debug, Clone)]
pub struct ReplayRun {
    /// scenario.
    pub scenario: ReplayScenario,
    /// 측정 구간 완료 trace(event 순, setup event 제외).
    pub traces: Vec<CompletedTrace>,
    /// 측정 전 setup event 수.
    pub setup_events: usize,
    /// 선언한 cache setup.
    pub cache: CacheState,
    /// 측정 구간 cache 관측.
    pub cache_observation: CacheObservation,
    /// 선언과 관측이 맞는지.
    pub cache_consistent: bool,
    /// 마지막 scene semantic hash.
    pub scene_hash: u128,
    /// 마지막 document revision.
    pub document_revision: DocumentRevision,
    /// scene build trace 수.
    pub scene_builds: usize,
    /// render graph compile 수.
    pub graph_compiles: usize,
    /// 측정 구간 직전 문서 열기 시간(측정 밖, 판정 밖). cold에 setup event가 있으면 측정 직전 다시 연 시간입니다.
    pub open: OpenCost,
    /// scene build 시간 p99(ns, 열기의 처음부터 만든 build 제외).
    pub scene_build_p99_nanos: u64,
    /// render graph compile·batching 시간 p99(ns).
    pub graph_compile_p99_nanos: u64,
    /// 가시 후보 계산(culling) 시간 p99(ns, T4 안).
    pub cull_p99_nanos: u64,
    /// 마지막 frame의 가시 후보 계산: 공간 인덱스 후보 수.
    pub cull_candidates: usize,
    /// 마지막 frame의 가시 후보 계산: render graph에 넘긴 가시 node 수.
    pub cull_visible: usize,
    /// Selection comparisons, when requested.
    pub hit_counts: HitCounts,
}

/// fixture마다 `--size`를 주지 않았을 때의 규모(ADR-0158).
pub const fn default_fixture_size(name: FixtureName) -> u64 {
    match name {
        FixtureName::VisibleNodes => stellar_bench_fixtures::limits::VISIBLE_NODES_TARGET as u64,
        FixtureName::LargeDocument => stellar_bench_fixtures::limits::LARGE_DOCUMENT_TARGET as u64,
        FixtureName::DeepDocument => stellar_bench_fixtures::limits::NESTING_TARGET as u64,
    }
}

/// fixture를 만들지 못한 이유. CLI는 원인에 따라 종료 코드를 나눕니다(명세 = 입력 오류 64, 생성 = 내부 오류 70).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FixtureLoadError {
    /// 명세(규모·깊이)가 fixture가 허용하는 범위를 벗어납니다.
    InvalidSpec(String),
    /// 명세는 맞지만 생성이 실패했습니다.
    Build(String),
}

impl std::fmt::Display for FixtureLoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FixtureLoadError::InvalidSpec(reason) => {
                write!(f, "fixture 명세가 허용 범위를 벗어납니다: {reason}")
            }
            FixtureLoadError::Build(reason) => write!(f, "fixture 생성 실패: {reason}"),
        }
    }
}

impl FixtureLoadError {
    /// CLI 종료 코드(ADR-0170 결정 5): 명세 오류는 입력 오류, 생성 실패는 내부 오류입니다. `replay`와
    /// `release-streaming-gate`가 같은 규칙을 씁니다.
    pub fn exit_code(&self) -> i32 {
        match self {
            FixtureLoadError::InvalidSpec(_) => crate::commands::EXIT_USAGE,
            FixtureLoadError::Build(_) => crate::commands::EXIT_INTERNAL,
        }
    }
}

impl std::error::Error for FixtureLoadError {}

/// fixture를 만듭니다.
pub fn load_fixture(spec: &FixtureSpec) -> Result<VisibleFixture, FixtureLoadError> {
    let too_large =
        |what: &str| FixtureLoadError::InvalidSpec(format!("fixture {what}가 너무 큽니다"));
    let size = usize::try_from(spec.size).map_err(|_| too_large("규모"))?;
    let built = match spec.name {
        FixtureName::VisibleNodes => visible_nodes(spec.seed, size),
        FixtureName::LargeDocument => large_document(spec.seed, size),
        FixtureName::DeepDocument => {
            let depth = u32::try_from(size).map_err(|_| too_large("깊이"))?;
            deep_document_fixture(spec.seed, depth)
        }
    };
    built.map_err(|e| match e {
        FixtureError::InvalidSpec { reason } => FixtureLoadError::InvalidSpec(reason.to_owned()),
        other => FixtureLoadError::Build(format!("{other:?}")),
    })
}

/// fixture 문서 사본(재생마다 새 DocumentState).
fn copy_model(model: &DocumentModel) -> Result<DocumentModel, String> {
    let records = model
        .to_records()
        .map_err(|e| format!("fixture 사본: {e:?}"))?;
    DocumentModel::from_records(records)
        .map(|(model, _)| model)
        .map_err(|e| format!("fixture 사본: {e:?}"))
}

/// fixture card(View root 직계 Frame)의 (world 원점, 크기). 문서 순서.
fn cards(fixture: &VisibleFixture) -> Vec<((f32, f32), (f32, f32))> {
    let model = &fixture.built.model;
    fixture
        .cards
        .iter()
        .filter_map(|card| match model.payload(*card) {
            Some(stellar_document::records::NodePayload::Frame(frame)) => {
                let (_, _, _, _, tx, ty) = frame.transform.components();
                Some(((tx, ty), (frame.size.width(), frame.size.height())))
            }
            _ => None,
        })
        .collect()
}

/// 표준 재생의 frame 간격(120 Hz).
pub const FRAME_NANOS: u64 = 8_333_333;

/// 판정 sample 기본 개수(performance-budgets `scenario_min_samples`와 같은 값).
pub const DEFAULT_SAMPLES: u64 = 1_000;

/// 0 → `amplitude` → 0으로 오가는 삼각파(제스처가 화면 밖으로 나가지 않게).
fn triangle(i: u64, amplitude: u64) -> f32 {
    let period = 2 * amplitude.max(1);
    let phase = i % period;
    (if phase <= amplitude {
        phase
    } else {
        period - phase
    }) as f32
}

/// event 목록 작성기.
struct Timeline {
    events: Vec<ReplayEvent>,
}

impl Timeline {
    fn push(&mut self, input: ReplayInput) {
        let at_nanos = self.events.len() as u64 * FRAME_NANOS;
        self.events.push(ReplayEvent { at_nanos, input });
    }

    fn gesture(&mut self, start: (f32, f32), moves: u64, at: impl Fn(u64) -> (f32, f32)) {
        self.push(ReplayInput::Down {
            x: start.0,
            y: start.1,
        });
        let mut last = start;
        for i in 1..=moves {
            last = at(i);
            self.push(ReplayInput::Move {
                x: last.0,
                y: last.1,
            });
        }
        self.push(ReplayInput::Up {
            x: last.0,
            y: last.1,
        });
    }

    /// 첫 card를 `count`번 끌어 놓습니다(짝수 번째는 오른쪽 아래, 홀수 번째는 되돌아옴).
    fn drags(&mut self, center: (f32, f32), count: u64) {
        let mut at = center;
        for i in 0..count {
            let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
            let start = at;
            self.gesture(start, 2, |k| {
                (
                    start.0 + sign * 2.0 * k as f32,
                    start.1 + sign * 1.5 * k as f32,
                )
            });
            at = (start.0 + sign * 4.0, start.1 + sign * 3.0);
        }
    }

    fn key(&mut self, key: &str, modifiers: Modifiers) {
        self.push(ReplayInput::Key {
            key: key.to_owned(),
            modifiers,
        });
    }
}

const UNDO: Modifiers = Modifiers {
    cmd: true,
    ctrl: false,
    alt: false,
    shift: false,
};

const REDO: Modifiers = Modifiers {
    cmd: true,
    ctrl: false,
    alt: false,
    shift: true,
};

/// 표준 scenario의 재생 파일(XVI.2.5). 판정 sample이 `samples`개 이상입니다.
///
/// 엔진 경로가 이어지지 않은 시나리오([`CoreReplay::NotConnected`])는 거부합니다.
pub fn standard_replay(
    scenario: ReplayScenario,
    spec: FixtureSpec,
    fixture: &VisibleFixture,
    samples: u64,
    cache: CacheState,
) -> Result<ReplayFile, String> {
    if let CoreReplay::NotConnected { missing } = scenario.core_replay() {
        return Err(format!(
            "{} 시나리오는 core replay가 아직 실행할 수 없습니다: {missing}",
            scenario.name()
        ));
    }
    let samples = samples.max(1);
    let all = cards(fixture);
    let &(origin, size) = all.first().ok_or("fixture root에 Frame card가 없습니다")?;
    let view = (
        fixture.viewport.size().width(),
        fixture.viewport.size().height(),
    );
    let center = (origin.0 + size.0 / 2.0, origin.1 + size.1 / 2.0);
    let screen = (view.0 / 2.0, view.1 / 2.0);
    let mut timeline = Timeline { events: Vec::new() };
    let mut measure_from = 0;
    match scenario {
        ReplayScenario::Pan => timeline.gesture(screen, samples, |i| {
            (
                screen.0 + 1.5 * triangle(i, 200),
                screen.1 + triangle(i, 200),
            )
        }),
        ReplayScenario::Zoom => {
            timeline.gesture(screen, samples, |i| (screen.0 + triangle(i, 300), screen.1))
        }
        ReplayScenario::Drag => timeline.gesture(center, samples, |i| {
            (
                center.0 + 2.0 * triangle(i, 60),
                center.1 + 1.5 * triangle(i, 60),
            )
        }),
        ReplayScenario::Resize => {
            let corner = (origin.0 + size.0, origin.1 + size.1);
            timeline.gesture(corner, samples, |i| {
                (
                    corner.0 + triangle(i, 80),
                    corner.1 + 0.75 * triangle(i, 80),
                )
            })
        }
        ReplayScenario::Rotate => {
            // 오른쪽 위 모서리 밖 회전 영역(모서리 square handle 밖, 회전 반지름 안).
            let start = (origin.0 + size.0 + 5.0, origin.1 - 5.0);
            let radius = ((start.0 - center.0).powi(2) + (start.1 - center.1).powi(2)).sqrt();
            let a0 = (start.1 - center.1).atan2(start.0 - center.0);
            timeline.gesture(start, samples, |i| {
                let a = a0 + 0.05 * triangle(i, 30);
                (center.0 + radius * a.cos(), center.1 + radius * a.sin())
            })
        }
        ReplayScenario::Hover => {
            for i in 0..samples {
                timeline.push(ReplayInput::Move {
                    x: ((i * 37) % view.0.max(1.0) as u64) as f32 + 0.5,
                    y: ((i * 53) % view.1.max(1.0) as u64) as f32 + 0.5,
                });
            }
        }
        ReplayScenario::Select => {
            let inside: Vec<(f32, f32)> = all
                .iter()
                .map(|(o, s)| (o.0 + s.0 / 2.0, o.1 + s.1 / 2.0))
                .filter(|c| c.0 > 0.0 && c.1 > 0.0 && c.0 < view.0 && c.1 < view.1)
                .take(16)
                .collect();
            if inside.is_empty() {
                return Err("화면 안 card가 없습니다".to_owned());
            }
            for i in 0..samples.div_ceil(2) {
                let c = inside[i as usize % inside.len()];
                timeline.push(ReplayInput::Down { x: c.0, y: c.1 });
                timeline.push(ReplayInput::Up { x: c.0, y: c.1 });
            }
        }
        ReplayScenario::VariantChange | ReplayScenario::PropertyEdit => {
            for step in 0..samples {
                timeline.push(ReplayInput::Commit { step });
            }
        }
        ReplayScenario::Undo => {
            timeline.drags(center, samples);
            measure_from = timeline.events.len();
            for _ in 0..samples {
                timeline.key("z", UNDO);
            }
        }
        ReplayScenario::Redo => {
            timeline.drags(center, samples);
            for _ in 0..samples {
                timeline.key("z", UNDO);
            }
            measure_from = timeline.events.len();
            for _ in 0..samples {
                timeline.key("z", REDO);
            }
        }
        ReplayScenario::TextEdit
        | ReplayScenario::TokenPropagation
        | ReplayScenario::ComponentUpdate => unreachable!("NotConnected은 위에서 거부"),
    }
    Ok(ReplayFile {
        fixture: spec,
        fixture_hash: *fixture.content_hash.digest(),
        viewport: view,
        scenario,
        cache,
        measure_from,
        events: timeline.events,
    })
}

/// Variant Change 시나리오의 Variant 두 개: card 10개 중 1개를 숨김, Variant 없음.
///
/// card만 고릅니다. View root 직계에는 숨김 section·viewport 밖 section도 있지만 card가 아니므로 넣지 않습니다.
fn variant_sets(cards: &[StableId]) -> [VariantOverrideSet; 2] {
    let mut hidden = VariantOverrideSet::new();
    for card in cards.iter().step_by(10) {
        hidden.set_property(
            PropertyPath::with_keys(*card, vec![node_keys::VISIBLE]),
            TypedValue::Boolean(false),
        );
    }
    [hidden, VariantOverrideSet::new()]
}

/// Property Edit 시나리오의 편집 대상(ADR-0158).
#[derive(Debug, Clone, Copy)]
struct PropertyTargets {
    /// width·height를 바꿀 Frame: 첫 card에서 첫 Frame 자식을 따라 내려간 가장 깊은 Frame.
    layout: StableId,
    /// 변환을 바꿀 큰 컨테이너: View root 직계 표시 Frame 가운데 자손이 가장 많은 것.
    container: StableId,
    /// 배경색과 변환을 바꿀 첫 card.
    card: StableId,
}

impl PropertyTargets {
    fn of(model: &DocumentModel, root: StableId, cards: &[StableId]) -> Option<PropertyTargets> {
        let is_frame = |id: StableId| {
            matches!(
                model.payload(id),
                Some(stellar_document::records::NodePayload::Frame(_))
            )
        };
        let card = *cards.first()?;
        let mut layout = card;
        while let Some(child) = model
            .children_in_order(layout)
            .into_iter()
            .find(|id| is_frame(*id))
        {
            layout = child;
        }
        let descendants = |id: StableId| {
            let mut count = 0usize;
            let mut stack = vec![id];
            while let Some(node) = stack.pop() {
                let children = model.children_in_order(node);
                count += children.len();
                stack.extend(children);
            }
            count
        };
        let visible = |id: StableId| {
            model
                .runtime_id(id)
                .and_then(|r| model.columns().get(r))
                .is_some_and(|fields| fields.visible)
        };
        let container = model
            .children_in_order(root)
            .into_iter()
            .filter(|id| is_frame(*id) && visible(*id))
            .max_by_key(|id| descendants(*id))?;
        Some(PropertyTargets {
            layout,
            container,
            card,
        })
    }
}

/// Subspans of the interaction trace. The layout and values columns are
/// children of source, and index is included in scene_update.
#[derive(Default)]
pub(super) struct FrameTiming {
    variant: u64,
    pub(super) binding: u64,
    pub(super) targets: usize,
    pub(super) evaluated: usize,
    affected: usize,
    visited: usize,
    source: u64,
    values: u64,
    layout: u64,
    conversion: u64,
    scene_update: u64,
    index: u64,
    indexed: usize,
}

/// 재생 상태.
struct Pipeline {
    scenario: ReplayScenario,
    state: DocumentState,
    history: History,
    view: WindowViewState,
    root: StableId,
    source: DocumentSceneSource,
    scene: IncrementalScene,
    index: SceneSpatialIndex,
    reference: Option<SceneSpatialIndex>,
    camera: Transform2D,
    size: Size2,
    controller: InteractionController,
    tool: InteractionTool,
    selection: Vec<StableId>,
    selection_box: Option<[Vec2; 4]>,
    hovered: Option<StableId>,
    layer: TransientLayer,
    variants: [VariantOverrideSet; 2],
    variant: Option<usize>,
    bindings: Option<bindings::Bindings>,
    /// Property Edit 편집 대상과 첫 card의 원래 배경색.
    property: Option<(PropertyTargets, Option<Color>)>,
    /// 마지막 frame 가시 후보 (후보 수, 가시 node 수).
    cull: (usize, usize),
    /// frame마다 가시 후보 계산 시간(ns).
    cull_nanos: Vec<u64>,
    wall: WallClock,
    scene_traces: Vec<SceneBuildTrace>,
    graph_traces: Vec<RenderGraphCompileTrace>,
    /// 바뀐 scene 부분만 다시 compile하는 render graph compiler(ADR-0090).
    compiler: FrameCompiler,
    transactions: u64,
    /// 측정 구간인지.
    measuring: bool,
    /// 마지막 열기 시간.
    open: OpenCost,
    observation: CacheObservation,
}

/// source tree에서 `key`의 world transform(조상 local transform 합성).
fn world_of(source: &stellar_scene::source::SceneSource, key: SceneKey) -> Option<Transform2D> {
    let local = |key: SceneKey| match &source.get(key)?.kind {
        SourceKind::Fragment(_) => Some(Transform2D::identity()),
        other => other.node_input().map(|n| n.transform),
    };
    let mut world = local(key)?;
    let mut current = source.parent(key);
    while let Some(parent) = current {
        world = world.then(&local(parent)?).ok()?;
        current = source.parent(parent);
    }
    Some(world)
}

/// 부모 world 변환(root면 항등).
fn parent_world(source: &stellar_scene::source::SceneSource, key: SceneKey) -> Option<Transform2D> {
    match source.parent(key) {
        Some(parent) => world_of(source, parent),
        None => Some(Transform2D::identity()),
    }
}

/// world 변환 `delta`를 적용한 local transform: `local · parent · delta · parent⁻¹`.
fn moved_local(local: Transform2D, parent: Transform2D, delta: Transform2D) -> Option<Transform2D> {
    local
        .then(&parent)
        .ok()?
        .then(&delta)
        .ok()?
        .then(&parent.inverse()?)
        .ok()
}

/// 한 event의 변경(문서 change set과 scene 쪽 추가 무효화).
struct EventChange {
    changes: ChangeSet,
    extra: Vec<SceneInvalidation>,
}

impl Pipeline {
    fn new(
        model: DocumentModel,
        root: StableId,
        cards: &[StableId],
        viewport: (f32, f32),
        scenario: ReplayScenario,
        bindings: Option<bindings::Bindings>,
    ) -> Result<Pipeline, String> {
        let mut variants = variant_sets(cards);
        if let Some(rows) = bindings.as_ref().and_then(|b| b.layout.as_ref()) {
            rows.project(&mut variants[0])?;
        }
        let property = PropertyTargets::of(&model, root, cards).map(|targets| {
            let background = match model.payload(targets.card) {
                Some(stellar_document::records::NodePayload::Frame(frame)) => frame.background,
                _ => None,
            };
            (targets, background)
        });
        let state = DocumentState::new(model);
        let wall = WallClock::new();
        let (source, scene, first, index, open) =
            bindings::with_options(state.model(), &bindings, None, false, |model, options| {
                open_document(model, root, options, state.revision(), &wall)
            })?;
        let size = Size2::new(viewport.0, viewport.1).map_err(|_| "viewport 크기".to_owned())?;
        let tool = match scenario {
            ReplayScenario::Pan => InteractionTool::Hand,
            ReplayScenario::Zoom => InteractionTool::Zoom,
            _ => InteractionTool::Move,
        };
        let window = WindowSessionId::from_stable_id(StableId::new_v7(1, 0, 1));
        let mut pipeline = Pipeline {
            scenario,
            state,
            history: History::new(),
            view: WindowViewState::new(window),
            root,
            source,
            scene,
            index,
            reference: None,
            camera: Transform2D::identity(),
            size,
            controller: InteractionController::new(InteractionConfig::default()),
            tool,
            selection: Vec::new(),
            selection_box: None,
            hovered: None,
            layer: TransientLayer::new(),
            variants,
            variant: None,
            bindings,
            property,
            cull: (0, 0),
            cull_nanos: Vec::new(),
            wall,
            scene_traces: vec![first],
            graph_traces: Vec::new(),
            compiler: FrameCompiler::new(),
            transactions: 0,
            measuring: false,
            open,
            observation: CacheObservation::default(),
        };
        if matches!(
            scenario,
            ReplayScenario::Drag
                | ReplayScenario::Resize
                | ReplayScenario::Rotate
                | ReplayScenario::Undo
                | ReplayScenario::Redo
        ) {
            // 재생은 첫 card를 선택한 상태에서 시작합니다.
            let card = *cards.first().ok_or("fixture에 card가 없습니다")?;
            pipeline.select(card)?;
        }
        Ok(pipeline)
    }

    fn select(&mut self, node: StableId) -> Result<(), String> {
        self.selection.clear();
        self.selection.push(node);
        self.refresh_selection()
    }

    fn refresh_selection(&mut self) -> Result<(), String> {
        self.layer.clear();
        let mut quad = None;
        if let Some(&id) = self.selection.first() {
            let z = self.scene.node_z(SceneKey::node(id));
            if let Some(node) = z.and_then(|z| self.index.node(z)) {
                if node.source() != id {
                    return Err("selection index and scene disagree".into());
                }
                if node.hit().is_hit_target() {
                    let current = stellar_scene::overlay::world_quad(
                        &node.world_transform(),
                        node.layout_rect(),
                    )
                    .ok_or("invalid selection corners")?;
                    let metrics = HandleMetrics::new(4.0, 3.0, 8.0).map_err(|e| e.to_string())?;
                    self.layer.push_selection_box(id, current, metrics);
                    quad = Some(current);
                }
            }
        }
        // Resize deltas are relative to the press, even while handles follow the preview.
        if self.scene.preview().is_empty() {
            self.selection_box = quad;
        }
        Ok(())
    }

    /// cold 측정 시작(setup event가 있을 때): 지금 문서를 다시 연 상태로 만듭니다(측정 밖, ADR-0170 결정 3). scene
    /// source(layout 포함)·scene·공간 인덱스를 처음부터 만들고 render graph compiler를 비웁니다. setup event가 남긴 scene
    /// 결과와 preview는 버립니다. 선택은 UI 상태라 그대로 두고 선택 상자만 새 source로 다시 만듭니다.
    fn reopen(&mut self) -> Result<(), String> {
        let (source, scene, first, index, open) = bindings::with_options(
            self.state.model(),
            &self.bindings,
            self.variant.map(|i| &self.variants[i]),
            false,
            |model, options| {
                open_document(model, self.root, options, self.state.revision(), &self.wall)
            },
        )?;
        self.source = source;
        self.scene = scene;
        self.index = index;
        self.open = open;
        self.scene_traces.push(first);
        self.compiler.reset();
        self.refresh_selection()
    }

    fn clear_selection(&mut self) {
        self.selection.clear();
        self.selection_box = None;
        self.layer.clear();
    }

    fn viewport(&self) -> Result<Viewport, String> {
        Viewport::new(self.size, self.camera).map_err(|e| format!("viewport: {e:?}"))
    }

    /// 누른 node를 View root의 직계 자식(편집 범위)으로 올립니다.
    fn edit_scope(&self, node: StableId) -> Option<StableId> {
        let mut current = SceneKey::node(node);
        while let Some(parent) = self.source.source.parent(current) {
            if parent.id() == self.root {
                return Some(current.id());
            }
            current = parent;
        }
        // The view root is empty canvas, not a draggable card.
        None
    }

    fn hit(&self, view: Vec2) -> Result<CanvasHit, String> {
        let viewport = self.viewport()?;
        Ok(hit_test_canvas(
            &self.layer,
            &self.index,
            &viewport,
            view,
            &NarrowPhaseOptions::default(),
            &LayoutBoxesOnly,
        ))
    }

    /// Recreate layout and scene from the current document, including live previews.
    fn full_index(&self) -> Result<SceneSpatialIndex, String> {
        if let Some(bindings) = &self.bindings {
            bindings.verify(self.variant.map(|i| &self.variants[i]), &self.source)?;
        }
        let mut fresh = bindings::with_options(
            self.state.model(),
            &self.bindings,
            self.variant.map(|i| &self.variants[i]),
            true,
            |model, options| document_scene_source(model, self.root, options),
        )
        .map_err(|e| format!("full scene source: {e}"))?;
        if let Some(id) = fresh.layout().changed_boxes(self.source.layout()).first() {
            return Err(format!("layout differs at {id}"));
        }
        if fresh.skipped != self.source.skipped
            || fresh.unapplied_variant_patches != self.source.unapplied_variant_patches
        {
            return Err("scene conversion diagnostics differ".into());
        }
        let preview = self.scene.preview();
        for key in preview.keys() {
            let mut node = fresh
                .source
                .get(key)
                .ok_or("preview target missing")?
                .clone();
            node.kind = preview.get(key).ok_or("preview input missing")?.clone();
            fresh
                .source
                .apply(&[SourceEdit::upsert(key, node)])
                .map_err(|e| e.to_string())?;
        }
        let (full, _) = IncrementalScene::build(fresh.source, self.state.revision(), &self.wall)
            .map_err(|e| format!("full scene: {e}"))?;
        if !full.snapshot().roots().eq(self.scene.snapshot().roots()) {
            return Err("scene nodes or paint order differ".into());
        }
        // A reordered Slot can move an entire shared subtree without changing
        // its geometry. Check the position used for selection as well as pixels.
        if self.bindings.as_ref().is_some_and(|b| b.layout.is_some()) {
            let mut pending = full
                .source()
                .roots()
                .iter()
                .rev()
                .copied()
                .collect::<Vec<_>>();
            let mut position = 0u64;
            while let Some(key) = pending.pop() {
                let node = full.source().get(key).ok_or("missing full source key")?;
                pending.extend(node.children.iter().rev().copied());
                let expected = node.kind.node_input().map(|_| {
                    position += 1;
                    stellar_scene::node::ZOrder(position)
                });
                let z = self.scene.node_z(key);
                if z != expected {
                    return Err(format!(
                        "selection position at {key:?}: {z:?}, expected {expected:?}"
                    ));
                }
            }
        }
        let reference = SceneSpatialIndex::build(full.snapshot());
        compare::check_index(&self.index, &reference, full.snapshot().node_count())?;
        Ok(reference)
    }

    fn render(&mut self) -> Result<Arc<FramePlan>, String> {
        let viewport = self.viewport()?;
        // culling(XI.3.2): 공간 인덱스로 viewport 가시 후보를 고르고 그 node만 그립니다.
        let started = MonotonicClock::now_nanos(&self.wall);
        let indexed = self.index.indexed_visibility(&viewport);
        let visible = indexed.list();
        self.cull_nanos
            .push(MonotonicClock::now_nanos(&self.wall).saturating_sub(started));
        self.cull = (visible.stats.candidates, visible.items.len());
        let input = CompileInput {
            snapshot: self.scene.snapshot(),
            viewport: &viewport,
            visible: Some(visible),
            surface_format: TextureFormat::Bgra8Unorm,
            clear: ClearColor::TRANSPARENT,
            boundaries: EffectBoundaries::Minimal,
            clip_caps: ClipCapabilities {
                stencil_bits: 8,
                samples: SampleCount::X4,
            },
        };
        let surface = TargetInfo {
            format: TextureFormat::Bgra8Unorm,
            samples: SampleCount::X4,
        };
        let compiled = compile_frame_traced_with_index(
            &mut self.compiler,
            &input,
            Some(&indexed),
            surface,
            &self.wall,
            &mut self.graph_traces,
        )
        .map_err(|e| format!("render graph: {e:?}"))?;
        if let Some(index) = &self.reference {
            let expected = stellar_scene::visibility::visible_candidates(index, &viewport);
            if visible.stats != expected.stats || visible.items.len() != expected.items.len() {
                return Err(format!(
                    "visibility differs: {} {:?}, expected {} {:?}",
                    visible.items.len(),
                    visible.stats,
                    expected.items.len(),
                    expected.stats
                ));
            }
            for (actual, full) in visible.items.iter().zip(&expected.items) {
                if actual.z != full.z
                    || actual.node.source() != full.node.source()
                    || actual.visible_bounds != full.visible_bounds
                {
                    return Err(format!("visible element differs at z {}", full.z.0));
                }
            }
            // Scene contents were compared separately. Reuse node identity to
            // avoid walking the descendants again for every draw.
            let one_shot = compile_frame(&CompileInput {
                visible: Some(&expected),
                ..input
            })
            .map_err(|e| format!("full render graph: {e}"))?;
            if one_shot != *compiled.plan {
                return Err("render plan differs from full compilation".into());
            }
            if batch_frame(&one_shot, surface).as_slice() != compiled.batches.as_ref() {
                return Err("render batches differ from full compilation".into());
            }
        }
        if self.measuring {
            // 그리기 경로 cache 관측(ADR-0170 결정 3): 측정 구간 첫 compile이 이전 frame 조각을 썼는지.
            let reuse = self.compiler.last_reuse();
            self.observation.record_compile(CompileBuild {
                reused: reuse
                    .reused_subtrees
                    .saturating_add(u64::from(reuse.reused_plan)),
                full: reuse.context_changed,
            });
        }
        Ok(compiled.plan)
    }

    /// scene build trace를 남기고, 측정 구간이면 cache 관측에 더합니다.
    fn record_build(&mut self, trace: SceneBuildTrace) {
        if self.measuring {
            self.observation.record(CacheBuild {
                hits: trace.stats.shared,
                misses: trace.stats.rebuilt,
                full: trace.stats.full,
            });
        }
        self.scene_traces.push(trace);
    }

    /// 대상 node의 preview 입력.
    fn preview_for(
        &self,
        targets: &[StableId],
        kind: GestureKind,
        transform: Transform2D,
    ) -> Result<ScenePreview, String> {
        let mut preview = ScenePreview::new();
        for &target in targets {
            let key = SceneKey::node(target);
            // A gesture may outlive its target's visibility.
            if !self
                .scene
                .node_z(key)
                .and_then(|z| self.index.node(z))
                .is_some_and(|node| node.source() == target && node.hit().is_hit_target())
            {
                continue;
            }
            let Some(node) = self.source.source.get(key) else {
                continue;
            };
            let parent = parent_world(&self.source.source, key).ok_or("부모 world")?;
            let SourceKind::Frame(mut input) = node.kind.clone() else {
                continue;
            };
            match kind {
                GestureKind::Resize => {
                    let quad = self.selection_box.ok_or("선택 상자")?;
                    let (origin, size) = resized_box(quad, transform)?;
                    let local = parent
                        .inverse()
                        .ok_or("부모 역변환")?
                        .apply(origin)
                        .map_err(|_| "좌표")?;
                    let (a, b, c, d, _, _) = input.node.transform.components();
                    input.node.transform =
                        Transform2D::new(a, b, c, d, local.x(), local.y()).map_err(|_| "변환")?;
                    input.size = size;
                }
                _ => {
                    input.node.transform =
                        moved_local(input.node.transform, parent, transform).ok_or("이동 변환")?;
                }
            }
            preview.set(key, SourceKind::Frame(input));
        }
        Ok(preview)
    }

    /// 확정 command(뗌).
    fn commit_commands(&self, outcome: &InteractionOutcome) -> Result<Vec<Command>, String> {
        let mut commands = Vec::new();
        let (targets, kind, transform) = match outcome {
            InteractionOutcome::Drag {
                targets, transform, ..
            } => (targets, GestureKind::Drag, *transform),
            InteractionOutcome::Resize {
                targets, transform, ..
            } => (targets, GestureKind::Resize, *transform),
            InteractionOutcome::Rotate {
                targets, transform, ..
            } => (targets, GestureKind::Rotate, *transform),
            _ => return Ok(commands),
        };
        let preview = self.preview_for(targets, kind, transform)?;
        for key in preview.keys() {
            let Some(SourceKind::Frame(input)) = preview.get(key) else {
                continue;
            };
            commands.push(Command::SetProperty(SetProperty {
                node: key.id(),
                key: frame_keys::TRANSFORM,
                value: PropertyValue::Transform(input.node.transform),
            }));
            if kind == GestureKind::Resize {
                commands.extend(
                    SetProperty::frame_dimensions(key.id(), input.size)
                        .into_iter()
                        .map(Command::SetProperty),
                );
            }
        }
        Ok(commands)
    }

    /// 확정 command를 transaction 하나로 history에 기록합니다.
    fn record_commands(&mut self, commands: Vec<Command>) -> Result<Option<ChangeSet>, String> {
        if commands.is_empty() {
            return Ok(None);
        }
        self.transactions += 1;
        let id =
            CommandId::from_stable_id(StableId::new_v7(self.transactions, 0, self.transactions));
        let mut tx = CommandTransaction::new(id, CommandOrigin::User);
        for command in commands {
            tx = tx.with_request(CommandRequest::new(self.state.revision(), command));
        }
        self.history
            .record_document(&mut self.state, &tx, None)
            .map(Some)
            .map_err(|e| format!("transaction: {e:?}"))
    }

    /// Property Edit 확정 단계의 command(ADR-0158). `step % 4`가 편집 종류, `step / 4`의 짝·홀이 바꿈·되돌림입니다.
    fn property_commands(&self, step: u64) -> Result<Vec<Command>, String> {
        let (targets, background) = self
            .property
            .ok_or("Property Edit 대상(card·컨테이너)이 없습니다")?;
        let forward = (step / 4).is_multiple_of(2);
        let delta = if forward { 1.0 } else { -1.0 };
        let model = self.state.model();
        let frame = |id: StableId| match model.payload(id) {
            Some(stellar_document::records::NodePayload::Frame(frame)) => Ok(frame.clone()),
            _ => Err("Property Edit 대상이 Frame이 아닙니다".to_owned()),
        };
        let shifted = |id: StableId| -> Result<Command, String> {
            let (a, b, c, d, tx, ty) = frame(id)?.transform.components();
            Ok(Command::SetProperty(SetProperty {
                node: id,
                key: frame_keys::TRANSFORM,
                value: PropertyValue::Transform(
                    Transform2D::new(a, b, c, d, tx + delta, ty).map_err(|_| "변환")?,
                ),
            }))
        };
        Ok(match step % 4 {
            0 => {
                let size = frame(targets.layout)?.size;
                let size =
                    Size2::new(size.width() + delta, size.height() + delta).map_err(|_| "크기")?;
                SetProperty::frame_dimensions(targets.layout, size)
                    .into_iter()
                    .map(Command::SetProperty)
                    .collect()
            }
            1 => vec![shifted(targets.container)?],
            2 => {
                let color = if forward {
                    Some(Color::new(ColorSpace::Srgb, 0.9, 0.2, 0.3, 1.0).map_err(|_| "색")?)
                } else {
                    background
                };
                vec![Command::SetProperty(SetProperty {
                    node: targets.card,
                    key: frame_keys::BACKGROUND,
                    value: PropertyValue::OptionalColor(color),
                })]
            }
            _ => vec![shifted(targets.card)?],
        })
    }

    /// View Variant 확정 단계(짝수: 숨김 Variant, 홀수: Variant 없음).
    fn switch_variant(&mut self, step: u64) -> EventChange {
        let next = step.is_multiple_of(2).then_some(0);
        let mut recorder = ChangeRecorder::new();
        let mut extra = Vec::new();
        // 이전·다음 Variant가 건드리는 node 모두가 다시 펼쳐야 할 subtree입니다.
        let touched: std::collections::BTreeSet<StableId> = [self.variant, next]
            .into_iter()
            .flatten()
            .flat_map(|i| {
                self.variants[i]
                    .property_patches()
                    .map(|(path, _)| path.root())
                    .collect::<Vec<_>>()
            })
            .collect();
        for node in touched {
            recorder.node_property(
                node,
                node_keys::VISIBLE,
                InvalidationSet::GEOMETRY_AND_PAINT,
            );
            extra.push(SceneInvalidation::Subtree { node });
        }
        self.variant = next;
        EventChange {
            changes: recorder.finish(self.state.revision()),
            extra,
        }
    }

    /// event 하나를 처리하고 trace를 돌려줍니다.
    fn event(
        &mut self,
        ids: &mut InteractionTraceIds,
        dims: TraceDimensions,
        at: u64,
        input: &ReplayInput,
    ) -> Result<(CompletedTrace, Arc<FramePlan>, FrameTiming), String> {
        let mut timing = FrameTiming::default();
        let now = |clock: &WallClock| MonotonicClock::now_nanos(clock);
        let start = MonotonicClock::now_nanos(&self.wall);
        let elapsed = |wall: &WallClock| at + MonotonicClock::now_nanos(wall).saturating_sub(start);
        let mut trace = InteractionTrace::begin(ids.issue(), dims, at);
        let err = |e: stellar_diagnostics::interaction::TraceError| e.to_string();
        let mut preview: Option<ScenePreview> = None;
        let mut outcome: Option<InteractionOutcome> = None;
        let mut history_step: Option<bool> = None;
        let mut variant_step: Option<u64> = None;
        let mut property_step: Option<u64> = None;
        // T1: 좌표 변환·hit test·상태 기계·key 해석.
        match *input {
            ReplayInput::Down { x, y } => {
                let view = Vec2::new(x, y).map_err(|_| "좌표")?;
                let target = match self.hit(view)? {
                    CanvasHit::Handle(hit) => PressTarget::Handle(hit.handle.kind),
                    CanvasHit::Node(node) => self
                        .edit_scope(node.source)
                        .map_or(PressTarget::Empty, PressTarget::Node),
                    CanvasHit::Empty => PressTarget::Empty,
                };
                let context = PressContext {
                    tool: self.tool,
                    camera: self.camera,
                    target,
                    selection: if self.selection_box.is_some() {
                        &self.selection
                    } else {
                        &[]
                    },
                    selection_box: self.selection_box,
                };
                self.controller
                    .pointer_down(view, &context)
                    .map_err(|e| format!("pointer down: {e}"))?;
            }
            ReplayInput::Move { x, y } => {
                let view = Vec2::new(x, y).map_err(|_| "좌표")?;
                if self.controller.is_active() {
                    match self
                        .controller
                        .pointer_move(view)
                        .map_err(|e| format!("pointer move: {e}"))?
                    {
                        InteractionStep::Updated(InteractionPreview::Camera { camera, .. }) => {
                            self.camera = camera
                        }
                        InteractionStep::Updated(InteractionPreview::Transform {
                            kind,
                            transform,
                        }) => {
                            let targets = self.controller.targets();
                            preview = Some(self.preview_for(targets, kind, transform)?);
                            if kind == GestureKind::Drag && targets != self.selection {
                                self.selection.clear();
                                self.selection.extend_from_slice(targets);
                            }
                        }
                        _ => {}
                    }
                } else {
                    // hover: 누르지 않은 이동은 hit test로 가리킨 node를 정합니다.
                    self.hovered = match self.hit(view)? {
                        CanvasHit::Node(node) => self.edit_scope(node.source),
                        CanvasHit::Handle(hit) => Some(hit.handle.target),
                        CanvasHit::Empty => None,
                    };
                }
            }
            ReplayInput::Up { x, y } => {
                let view = Vec2::new(x, y).map_err(|_| "좌표")?;
                match self.controller.pointer_up(view) {
                    InteractionStep::Completed(
                        InteractionOutcome::Pan { camera } | InteractionOutcome::Zoom { camera },
                    ) => self.camera = camera,
                    InteractionStep::Completed(InteractionOutcome::Click { target }) => {
                        match target {
                            Some(node) => self.select(node)?,
                            None => self.clear_selection(),
                        }
                    }
                    InteractionStep::Completed(done) => outcome = Some(done),
                    _ => {}
                }
            }
            ReplayInput::Wheel { dx, dy } => {
                let pan = Transform2D::new(1.0, 0.0, 0.0, 1.0, -dx, -dy).map_err(|_| "wheel")?;
                self.camera = self.camera.then(&pan).map_err(|_| "camera")?;
            }
            ReplayInput::Key { ref key, modifiers } => {
                // 해석하지 않는 key는 아무 일도 하지 않는 sample이 되어 통계를 흐리므로 거부합니다.
                if key == "z" && modifiers == UNDO {
                    history_step = Some(true);
                } else if key == "z" && modifiers == REDO {
                    history_step = Some(false);
                } else {
                    return Err(format!(
                        "core replay가 해석하지 않는 key입니다: {key} {}",
                        modifiers.to_text()
                    ));
                }
            }
            ReplayInput::Commit { step } => {
                // 확정 단계의 뜻은 시나리오가 정합니다. Variant Change와 Property Edit만 정의합니다.
                match self.scenario {
                    ReplayScenario::VariantChange => variant_step = Some(step),
                    ReplayScenario::PropertyEdit => property_step = Some(step),
                    _ => {
                        return Err(format!(
                            "{} 시나리오는 commit 단계를 정의하지 않습니다",
                            self.scenario.name()
                        ))
                    }
                }
            }
            ReplayInput::Text { .. } => {
                return Err(
                    "text 입력은 core replay가 아직 실행할 수 없습니다(Text scene 입력 미연결)"
                        .to_owned(),
                )
            }
        }
        trace.mark(Stage::T1, elapsed(&self.wall)).map_err(err)?;
        // T2: 확정 command 또는 history 재생.
        let mut change: Option<EventChange> = None;
        if let Some(done) = &outcome {
            let commands = self.commit_commands(done)?;
            if let Some(changes) = self.record_commands(commands)? {
                change = Some(EventChange {
                    changes,
                    extra: Vec::new(),
                });
            }
        }
        if let Some(undo) = history_step {
            let replayed = if undo {
                self.history.undo(&mut self.state, &mut self.view)
            } else {
                self.history.redo(&mut self.state, &mut self.view)
            }
            .map_err(|e| format!("history: {e:?}"))?;
            if let Some(changes) = replayed.and_then(|o| o.changes) {
                change = Some(EventChange {
                    changes,
                    extra: Vec::new(),
                });
            }
        }
        if let Some(step) = variant_step {
            let before = now(&self.wall);
            change = Some(self.switch_variant(step));
            timing.variant = now(&self.wall).saturating_sub(before);
        }
        if let Some(step) = property_step {
            let commands = self.property_commands(step)?;
            if let Some(changes) = self.record_commands(commands)? {
                change = Some(EventChange {
                    changes,
                    extra: Vec::new(),
                });
            }
        }
        trace.mark(Stage::T2, elapsed(&self.wall)).map_err(err)?;
        // T3: scene source 편집과 증분 layout.
        let mut commit: Option<(Vec<SourceEdit>, SceneDirtySet)> = None;
        if let Some(EventChange { changes, extra }) = &change {
            let model = self.state.model();
            let mut invalidations = scene_invalidations(model, changes);
            invalidations.extend(extra.iter().copied());
            if let Some(bindings) = &mut self.bindings {
                let before = now(&self.wall);
                let report = bindings.switch(self.variant.map(|i| &self.variants[i]))?;
                timing.visited = report.visited;
                timing.affected = report.affected;
                timing.evaluated = report.evaluated;
                timing.binding = now(&self.wall).saturating_sub(before);
            }
            let before = now(&self.wall);
            let mut last = before;
            let mut phase = None;
            let edits = bindings::with_options(
                model,
                &self.bindings,
                self.variant.map(|i| &self.variants[i]),
                false,
                |model, options| {
                    scene_edits_observed(model, &mut self.source, changes, options, |next| {
                        let at = now(&self.wall);
                        let duration = at.saturating_sub(last);
                        match phase.replace(next) {
                            Some(SceneEditPhase::Values) => timing.values += duration,
                            Some(SceneEditPhase::Layout) => timing.layout += duration,
                            _ => {}
                        }
                        last = at;
                    })
                },
            )
            .map_err(|e| format!("scene edits: {e}"))?;
            let after = now(&self.wall);
            timing.source = after.saturating_sub(before);
            if phase == Some(SceneEditPhase::Conversion) {
                timing.conversion = after.saturating_sub(last);
            }
            // 증분 layout은 scene_edits가 같은 change set으로 갱신했습니다(ADR-0125 결정 6).
            invalidations.extend(super::layout::invalidations(&self.source));
            let dirty = SceneDirtySet::from_invalidations(&invalidations, &self.source);
            commit = Some((edits, dirty));
        }
        trace.mark(Stage::T3, elapsed(&self.wall)).map_err(err)?;
        // T4: scene·render graph.
        let refresh_selection = commit.is_some()
            || preview.is_some()
            || (outcome.is_some() && !self.scene.preview().is_empty());
        let start = now(&self.wall);
        let update = if let Some((edits, dirty)) = commit {
            Some(
                self.scene
                    .commit(self.state.revision(), &edits, &dirty, &self.wall)
                    .map_err(|e| format!("scene commit: {e}"))?,
            )
        } else if let Some(preview) = preview {
            Some(
                self.scene
                    .set_preview(preview, &self.wall)
                    .map_err(|e| format!("scene preview: {e}"))?,
            )
        } else if outcome.is_some() && !self.scene.preview().is_empty() {
            Some(
                self.scene
                    .clear_preview(&self.wall)
                    .map_err(|e| format!("scene: {e}"))?,
            )
        } else {
            None
        };
        if let Some(built) = update {
            let indexed_at = now(&self.wall);
            timing.indexed = self.index.refresh(self.scene.snapshot());
            let after = now(&self.wall);
            timing.index = after.saturating_sub(indexed_at);
            timing.scene_update = after.saturating_sub(start);
            self.record_build(built);
        }
        if refresh_selection && !self.selection.is_empty() {
            self.refresh_selection()?;
        }
        if self.reference.is_some()
            && !matches!(
                self.scenario,
                ReplayScenario::Pan | ReplayScenario::Zoom | ReplayScenario::Hover
            )
        {
            self.reference = Some(self.full_index()?);
        }
        let plan = self.render()?;
        let t4 = elapsed(&self.wall);
        trace.mark(Stage::T4, t4).map_err(err)?;
        // T5: core에는 GPU 제출이 없습니다.
        trace.mark(Stage::T5, t4).map_err(err)?;
        trace.set_queue_depth(0);
        Ok((trace.validate().map_err(err)?, plan, timing))
    }
}

/// Resize 변환으로 선택 상자를 옮긴 world 축 정렬 상자(origin, size).
fn resized_box(quad: [Vec2; 4], transform: Transform2D) -> Result<(Vec2, Size2), String> {
    let mut min = (f32::INFINITY, f32::INFINITY);
    let mut max = (f32::NEG_INFINITY, f32::NEG_INFINITY);
    for corner in quad {
        let p = transform.apply(corner).map_err(|_| "resize 좌표")?;
        min = (min.0.min(p.x()), min.1.min(p.y()));
        max = (max.0.max(p.x()), max.1.max(p.y()));
    }
    Ok((
        Vec2::new(min.0, min.1).map_err(|_| "resize 좌표")?,
        Size2::new(max.0 - min.0, max.1 - min.1).map_err(|_| "resize 크기")?,
    ))
}

/// 재생 파일을 실행합니다. fixture content hash가 파일과 다르면 거부합니다.
pub fn run_replay(file: &ReplayFile, fixture: &VisibleFixture) -> Result<ReplayRun, String> {
    run_diagnostic(file, fixture, None, Diagnostic::Run, None)
}

/// Consumes the actual compiled plan outside core latency measurements.
pub(super) trait FrameObserver {
    fn begin_input(&mut self, _index: usize) -> Result<(), String> {
        Ok(())
    }

    fn workers(&self) -> Option<Arc<WorkerPool>>;

    fn draw(
        &mut self,
        plan: &FramePlan,
        viewport: &Viewport,
        sample: Option<usize>,
        core_ns: u64,
        graph_ns: u64,
        timing: &FrameTiming,
    ) -> Result<(), String>;
}

#[derive(Clone, Copy)]
pub(super) enum Diagnostic {
    Run,
    Compare,
    Bindings,
    CompareBindings,
    Layout { typeset: bool, compare: bool },
}

pub(super) fn run_diagnostic(
    file: &ReplayFile,
    fixture: &VisibleFixture,
    mut frames: Option<&mut String>,
    mode: Diagnostic,
    mut observer: Option<&mut dyn FrameObserver>,
) -> Result<ReplayRun, String> {
    if *fixture.content_hash.digest() != file.fixture_hash {
        return Err("fixture content hash가 재생 파일과 다릅니다".to_owned());
    }
    if let CoreReplay::NotConnected { missing } = file.scenario.core_replay() {
        return Err(format!(
            "{} 시나리오는 core replay가 아직 실행할 수 없습니다: {missing}",
            file.scenario.name()
        ));
    }
    let mut model = copy_model(&fixture.built.model)?;
    let layout = matches!(mode, Diagnostic::Layout { .. });
    let typeset = matches!(mode, Diagnostic::Layout { typeset: true, .. });
    let bindings = if layout || matches!(mode, Diagnostic::Bindings | Diagnostic::CompareBindings) {
        if file.scenario != ReplayScenario::VariantChange {
            return Err("binding replay requires variant-change".into());
        }
        Some(bindings::Bindings::new(
            &fixture.cards,
            layout.then_some((&mut model, fixture.root, typeset)),
        )?)
    } else {
        None
    };
    let nodes = model.node_count() as u64;
    let mut pipeline = Pipeline::new(
        model,
        fixture.root,
        &fixture.cards,
        file.viewport,
        file.scenario,
        bindings,
    )?;
    let workers = observer
        .as_ref()
        .and_then(|probe| probe.workers())
        .or_else(|| {
            WorkerPoolConfig::new(1)
                .ok()
                .and_then(|config| WorkerPool::new(config).ok())
                .map(Arc::new)
        });
    if let Some(workers) = workers {
        pipeline.compiler.set_reclaimer(workers);
    }
    let mut hit_counts = HitCounts::default();
    let mut observed = [false; 2];
    let probes = if matches!(
        mode,
        Diagnostic::Compare
            | Diagnostic::CompareBindings
            | Diagnostic::Layout { compare: true, .. }
    ) {
        pipeline.reference = Some(pipeline.full_index()?);
        Some(compare::Probes::new(
            &pipeline,
            fixture.cards.first().copied(),
        )?)
    } else {
        None
    };
    let dims = TraceDimensions {
        kind: file.scenario.kind(),
        document: DocumentSizeBucket::of(nodes),
        visible: VisibleNodeBucket::of(fixture.visible_nodes as u64),
        cache: file.cache,
    };
    let mut ids = InteractionTraceIds::new();
    let mut traces = Vec::with_capacity(file.events.len() - file.measure_from);
    // warm은 그리기 경로(render graph compiler)도 데운 상태입니다(XVI.2.6, ADR-0158 개정). setup event가 없는 warm
    // 시나리오는 측정 전에 frame 하나를 그리고 그 단계 기록은 버립니다. 그러지 않으면 첫 compile 비용이 측정 첫 sample에
    // 들어갔습니다(20만 node에서 그 sample 하나가 10 ms를 넘음).
    if file.cache == CacheState::Warm && file.measure_from == 0 {
        let plan = pipeline.render()?;
        if let Some(probe) = observer.as_deref_mut() {
            probe.draw(
                &plan,
                &pipeline.viewport()?,
                None,
                0,
                0,
                &FrameTiming::default(),
            )?;
        }
        pipeline.graph_traces.clear();
        pipeline.cull_nanos.clear();
    }
    // Validate all traces, but summarize only work in the declared sample.
    // Setup can contain arbitrary commands and even reopen the document.
    let mut first = (0, 0, 0);
    for (index, event) in file.events.iter().enumerate() {
        if index == file.measure_from {
            // cold(ADR-0170 결정 3): setup 뒤면 측정 직전에 문서를 다시 엽니다(측정 밖). setup이 없으면 방금 연 상태이고
            // 그리기 경로도 아직 비어 있습니다.
            if file.cache == CacheState::Cold && index > 0 {
                pipeline.reopen()?;
            }
            first = (
                pipeline.scene_traces.len(),
                pipeline.graph_traces.len(),
                pipeline.cull_nanos.len(),
            );
            pipeline.measuring = true;
        }
        if pipeline.measuring || file.cache == CacheState::Warm {
            if let Some(probe) = observer.as_deref_mut() {
                probe.begin_input(index)?;
            }
        }
        let before = pipeline.scene_traces.len();
        let (trace, plan, mut timing) = pipeline
            .event(&mut ids, dims, event.at_nanos, &event.input)
            .map_err(|e| format!("event {index}: {e}"))?;
        if let Some(points) = &probes {
            points
                .check(&pipeline, &event.input, &plan, &mut hit_counts)
                .map_err(|e| format!("event {index}: {e}"))?;
        }
        if matches!(mode, Diagnostic::Layout { compare: true, .. }) {
            let state = usize::from(pipeline.variant.is_some());
            if !observed[state] {
                if let Some(rows) = pipeline.bindings.as_ref().and_then(|b| b.layout.as_ref()) {
                    println!(
                        "event {index}, variant {state}, {}",
                        rows.describe(&pipeline.source)?
                    );
                }
                observed[state] = true;
            }
        }
        timing.targets = bindings::values(&pipeline.bindings)
            .bindings
            .map_or(0, |v| v.len());
        if let Some(probe) = observer.as_deref_mut() {
            if pipeline.measuring || file.cache == CacheState::Warm {
                let graph = pipeline.graph_traces.last().ok_or("missing graph trace")?;
                probe
                    .draw(
                        &plan,
                        &pipeline.viewport()?,
                        pipeline.measuring.then_some(index),
                        trace.logical_latency_nanos(),
                        graph.cpu_nanos,
                        &timing,
                    )
                    .map_err(|e| format!("event {index}: {e}"))?;
            }
        }
        if index >= file.measure_from {
            if let Some(csv) = frames.as_deref_mut() {
                let graph = pipeline.graph_traces.last().ok_or("missing graph trace")?;
                let cull = pipeline
                    .cull_nanos
                    .last()
                    .ok_or("missing visibility trace")?;
                let updates = &pipeline.scene_traces[before..];
                let build: u64 = updates
                    .iter()
                    .map(|t| t.end_nanos.saturating_sub(t.start_nanos))
                    .sum();
                let rebuilt: u64 = updates.iter().map(|t| t.stats.rebuilt).sum();
                let [input, command, layout, scene, present] =
                    StageSpan::ALL.map(|span| trace.span_nanos(span));
                let invalidation = layout
                    .saturating_sub(timing.source)
                    .saturating_sub(timing.binding);
                let FrameTiming {
                    targets,
                    variant,
                    source,
                    values,
                    layout: layout_ns,
                    conversion,
                    scene_update,
                    index: index_ns,
                    indexed,
                    binding,
                    visited,
                    affected,
                    evaluated,
                } = timing;
                let (candidates, visible) = pipeline.cull;
                writeln!(csv,
                    "{},{},{index},{},{nodes},{candidates},{visible},{},{rebuilt},{},{},{},{},\
                     {input},{command},{layout},{scene},{present},{build},{cull},{},{variant},{source},\
                     {values},{layout_ns},{conversion},{invalidation},{scene_update},{index_ns},{indexed},\
                     {binding},{visited},{affected},{evaluated},{targets}",
                    file.scenario.name(), file.cache.name(), trace.logical_latency_nanos(),
                    updates.len(), graph.pass_count, graph.draw_count, graph.batch_count, graph.layer_count,
                    graph.cpu_nanos,
                ).map_err(|e| e.to_string())?;
            }
            traces.push(trace);
        }
    }
    // 단계 trace는 schema를 지켜야 합니다(XI.2.6).
    for trace in &pipeline.scene_traces {
        let fields = trace.fields();
        validate(&TraceRecord {
            event: SceneBuildTrace::EVENT,
            fields: &fields,
        })
        .map_err(|e| e.to_string())?;
    }
    for trace in &pipeline.graph_traces {
        let fields = trace.fields();
        validate(&TraceRecord {
            event: RenderGraphCompileTrace::EVENT,
            fields: &fields,
        })
        .map_err(|e| e.to_string())?;
    }
    let p99 = |mut values: Vec<u64>| {
        values.sort_unstable();
        stellar_diagnostics::analyzer::percentile(&values, 99)
    };
    let (scene, graph, cull) = first;
    let scene_build_p99_nanos = p99(pipeline.scene_traces[scene..]
        .iter()
        .filter(|t| !t.stats.full)
        .map(|t| t.end_nanos.saturating_sub(t.start_nanos))
        .collect());
    let graph_compile_p99_nanos = p99(pipeline.graph_traces[graph..]
        .iter()
        .map(|t| t.cpu_nanos)
        .collect());
    let cache_observation = pipeline.observation;
    Ok(ReplayRun {
        hit_counts,
        open: pipeline.open,
        scene_build_p99_nanos,
        graph_compile_p99_nanos,
        cull_p99_nanos: p99(pipeline.cull_nanos[cull..].to_vec()),
        cull_candidates: pipeline.cull.0,
        cull_visible: pipeline.cull.1,
        scenario: file.scenario,
        traces,
        setup_events: file.measure_from,
        cache: file.cache,
        cache_consistent: check_cache_setup(file.cache, &cache_observation).is_ok(),
        cache_observation,
        scene_hash: pipeline.scene.snapshot().semantic_hash().0,
        document_revision: pipeline.state.revision(),
        scene_builds: pipeline.scene_traces.len(),
        graph_compiles: pipeline.graph_traces.len(),
    })
}
