//! 성능 게이트 시나리오 목록과 cache setup 판정 (XVI.2.5, XVI.2.6, ADR-0096 결정 3·4·5, ADR-0170).
//!
//! - **시나리오**(XVI.2.5): 아키텍처 §38.1의 결정적 성능 게이트 시나리오 13개([`LatencyScenario::ALL`])와 §6.4 작업별 계약
//!   가운데 §38.1 목록 밖의 단일 속성 변경([`LatencyScenario::CONTRACT`])입니다. 시나리오 하나가 [`InteractionKind`]
//!   하나입니다. 모두 required이고 시나리오마다 판정에 쓰는 sample이 `scenario_min_samples`(performance-budgets, 1,000)
//!   이상이어야 합니다(ADR-0170 결정 2).
//! - **core 경로**: core replay(UI 없이 command → layout → scene → render graph)가 실행할 수 있는 시나리오와 아직
//!   엔진 경로가 문서 → scene에 이어지지 않은 시나리오를 [`CoreReplay`]로 구분합니다. 이어지지 않은 시나리오는
//!   재생 파일을 만들지 않고, release gate에서는 측정 위반과 구분한 `not_connected`로 남아 gate가 통과하지 않습니다
//!   (빼지 않음, ADR-0170 결정 1).
//! - **cache setup**(XVI.2.6, ADR-0170 결정 3): 문서를 열어 만든 상태(layout 전체 계산, scene 변환·build, 공간 인덱스)는
//!   cache가 아니라 열기 결과이고 측정 밖입니다. `warm`은 측정 전 setup event(없으면 frame 하나)로 그리기 경로
//!   (render graph compile 재사용)까지 채운 상태에서, `cold`는 연 직후 그리기 경로가 비어 있는 상태에서 측정합니다.
//!   측정 구간의 실제 scene hit·miss와 첫 render graph compile의 재사용([`CacheObservation`])이 선언한 setup과 맞는지
//!   [`check_cache_setup`]이 판정합니다. 맞지 않는 결과는 gate에서 실패합니다.

use std::fmt;

use crate::interaction::{CacheState, InteractionKind};

/// §38.1 성능 게이트 시나리오.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LatencyScenario {
    /// Pan.
    Pan,
    /// Zoom.
    Zoom,
    /// Drag.
    Drag,
    /// Resize.
    Resize,
    /// Rotate.
    Rotate,
    /// Hover.
    Hover,
    /// Select.
    Select,
    /// Text Edit.
    TextEdit,
    /// Token Propagation.
    TokenPropagation,
    /// Component Update(중첩 컴포넌트 갱신).
    ComponentUpdate,
    /// Variant Change(View Variant 변경).
    VariantChange,
    /// Undo.
    Undo,
    /// Redo.
    Redo,
    /// 단일 속성 변경(§6.4 작업별 계약, ADR-0158·ADR-0170): layout 속성·큰 컨테이너 변환·paint·변환 확정 편집을 번갈아
    /// 합니다.
    PropertyEdit,
}

/// core replay가 시나리오를 실행할 수 있는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreReplay {
    /// core replay가 실행합니다.
    Supported,
    /// 엔진 경로가 아직 문서 → scene에 이어지지 않았습니다.
    NotConnected {
        /// 빠진 연결.
        missing: &'static str,
    },
}

impl LatencyScenario {
    /// §38.1 성능 게이트 시나리오 전체(§38.1 순서).
    pub const ALL: [LatencyScenario; 13] = [
        LatencyScenario::Pan,
        LatencyScenario::Zoom,
        LatencyScenario::Drag,
        LatencyScenario::Resize,
        LatencyScenario::Rotate,
        LatencyScenario::Hover,
        LatencyScenario::Select,
        LatencyScenario::TextEdit,
        LatencyScenario::TokenPropagation,
        LatencyScenario::ComponentUpdate,
        LatencyScenario::VariantChange,
        LatencyScenario::Undo,
        LatencyScenario::Redo,
    ];

    /// §6.4 작업별 계약 가운데 §38.1 목록에 없는 시나리오(ADR-0170 결정 2). §38.1 시나리오처럼 required입니다.
    pub const CONTRACT: [LatencyScenario; 1] = [LatencyScenario::PropertyEdit];

    /// release gate가 판정하는 모든 시나리오: [`LatencyScenario::ALL`] 다음 [`LatencyScenario::CONTRACT`].
    pub fn every() -> impl Iterator<Item = LatencyScenario> {
        LatencyScenario::ALL
            .into_iter()
            .chain(LatencyScenario::CONTRACT)
    }

    /// trace dimension 종류의 시나리오([`LatencyScenario::kind`]의 역). 시나리오가 아닌 종류는 없습니다(1:1).
    pub fn from_kind(kind: InteractionKind) -> Option<LatencyScenario> {
        LatencyScenario::every().find(|s| s.kind() == kind)
    }

    /// trace dimension의 상호작용 종류(1:1).
    pub const fn kind(self) -> InteractionKind {
        match self {
            LatencyScenario::Pan => InteractionKind::Pan,
            LatencyScenario::Zoom => InteractionKind::Zoom,
            LatencyScenario::Drag => InteractionKind::Drag,
            LatencyScenario::Resize => InteractionKind::Resize,
            LatencyScenario::Rotate => InteractionKind::Rotate,
            LatencyScenario::Hover => InteractionKind::Hover,
            LatencyScenario::Select => InteractionKind::Select,
            LatencyScenario::TextEdit => InteractionKind::TextEdit,
            LatencyScenario::TokenPropagation => InteractionKind::TokenPropagation,
            LatencyScenario::ComponentUpdate => InteractionKind::ComponentUpdate,
            LatencyScenario::VariantChange => InteractionKind::VariantChange,
            LatencyScenario::Undo => InteractionKind::Undo,
            LatencyScenario::Redo => InteractionKind::Redo,
            LatencyScenario::PropertyEdit => InteractionKind::PropertyEdit,
        }
    }

    /// 재생 파일·CLI 이름(소문자·`-`).
    pub const fn name(self) -> &'static str {
        match self {
            LatencyScenario::Pan => "pan",
            LatencyScenario::Zoom => "zoom",
            LatencyScenario::Drag => "drag",
            LatencyScenario::Resize => "resize",
            LatencyScenario::Rotate => "rotate",
            LatencyScenario::Hover => "hover",
            LatencyScenario::Select => "select",
            LatencyScenario::TextEdit => "text-edit",
            LatencyScenario::TokenPropagation => "token-propagation",
            LatencyScenario::ComponentUpdate => "component-update",
            LatencyScenario::VariantChange => "variant-change",
            LatencyScenario::Undo => "undo",
            LatencyScenario::Redo => "redo",
            LatencyScenario::PropertyEdit => "property-edit",
        }
    }

    /// 이름에서 찾습니다([`LatencyScenario::every`]).
    pub fn parse(text: &str) -> Option<LatencyScenario> {
        LatencyScenario::every().find(|s| s.name() == text)
    }

    /// release gate required 여부. §38.1 시나리오와 §6.4 계약 시나리오가 모두 required입니다(ADR-0170 결정 2). 엔진
    /// 경로가 이어지지 않은 시나리오도 required이고, gate에서 `not_connected`로 남습니다.
    pub const fn required(self) -> bool {
        match self {
            LatencyScenario::Pan
            | LatencyScenario::Zoom
            | LatencyScenario::Drag
            | LatencyScenario::Resize
            | LatencyScenario::Rotate
            | LatencyScenario::Hover
            | LatencyScenario::Select
            | LatencyScenario::TextEdit
            | LatencyScenario::TokenPropagation
            | LatencyScenario::ComponentUpdate
            | LatencyScenario::VariantChange
            | LatencyScenario::Undo
            | LatencyScenario::Redo
            | LatencyScenario::PropertyEdit => true,
        }
    }

    /// core replay가 이 시나리오를 실행할 수 있는지([`CoreReplay::Supported`]).
    pub const fn connected(self) -> bool {
        matches!(self.core_replay(), CoreReplay::Supported)
    }

    /// core replay 실행 가능 여부. 이어지지 않은 시나리오의 연결 기준은 ADR-0170 결정 4입니다.
    pub const fn core_replay(self) -> CoreReplay {
        match self {
            LatencyScenario::TextEdit => CoreReplay::NotConnected {
                missing: "Text node의 scene 입력(text layout hook)을 만드는 창 글꼴 cache가 runtime 밖에 공개되지 \
                          않았습니다",
            },
            LatencyScenario::TokenPropagation => CoreReplay::NotConnected {
                missing: "binding 평가 결과를 문서 node 최종 값과 scene에 쓰는 경로가 없습니다",
            },
            LatencyScenario::ComponentUpdate => CoreReplay::NotConnected {
                missing: "컴포넌트 정의 편집을 command change set으로 내는 경로가 없습니다",
            },
            _ => CoreReplay::Supported,
        }
    }
}

/// scene build 한 번의 cache 사용량.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CacheBuild {
    /// 이전 결과를 그대로 쓴 node 수(hit).
    pub hits: u64,
    /// 다시 평가한 node 수(miss).
    pub misses: u64,
    /// 이전 결과 없이 처음부터 만든 build인지.
    pub full: bool,
}

/// render graph compile 한 번의 재사용(그리기 경로 cache, ADR-0170 결정 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CompileBuild {
    /// 이전 frame 결과를 그대로 쓴 조각 수: 재사용한 subtree 수이고, scene과 입력이 같아 직전 plan 전체를 다시 쓰면
    /// 1을 더합니다.
    pub reused: u64,
    /// 이전 compile 결과 없이 처음부터 한 compile인지(첫 compile, 효과 경계 방식·clip capability가 바뀐 뒤 첫 compile).
    pub full: bool,
}

/// 측정 구간에서 관측한 cache 사용량.
///
/// core replay의 cache는 두 가지입니다. 증분 scene build의 node 결과(이전 결과를 그대로 쓴 node가 hit, 다시 평가한
/// node가 miss)와 render graph compile의 이전 frame 조각(그리기 경로)입니다. 문서를 열 때 만드는 layout·scene·공간
/// 인덱스는 측정 밖입니다. GPU 쪽 cache(glyph atlas, texture)는 macOS full replay(XVI.2.3)가 같은 형식으로 더합니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CacheObservation {
    /// 측정 구간 전체 hit.
    pub hits: u64,
    /// 측정 구간 전체 miss.
    pub misses: u64,
    /// 측정 구간의 처음부터 만든 build 수.
    pub full_builds: u64,
    /// 측정 구간 첫 build(측정 시작 상태). build가 없으면 `None`.
    pub first: Option<CacheBuild>,
    /// 측정 구간 첫 render graph compile. compile이 없으면 `None`.
    pub first_compile: Option<CompileBuild>,
}

impl CacheObservation {
    /// build 하나를 더합니다.
    pub fn record(&mut self, build: CacheBuild) {
        self.hits = self.hits.saturating_add(build.hits);
        self.misses = self.misses.saturating_add(build.misses);
        if build.full {
            self.full_builds = self.full_builds.saturating_add(1);
        }
        if self.first.is_none() {
            self.first = Some(build);
        }
    }

    /// render graph compile 하나를 더합니다. 측정 구간 첫 compile만 남깁니다.
    pub fn record_compile(&mut self, compile: CompileBuild) {
        if self.first_compile.is_none() {
            self.first_compile = Some(compile);
        }
    }
}

/// cache setup 불일치.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheSetupMismatch {
    /// cold인데 측정 구간에 render graph compile이 없어 그리기 경로가 비어 있었는지 확인할 수 없습니다.
    NoCompile,
    /// cold인데 측정 구간에서 scene을 처음부터 만들었습니다. 열기는 측정 밖이어야 합니다.
    ColdFullBuild {
        /// 처음부터 만든 build 수.
        builds: u64,
    },
    /// cold인데 측정 구간 첫 render graph compile이 이전 frame 결과를 썼습니다.
    ColdDrawReused {
        /// 다시 쓴 조각 수(1 이상).
        reused: u64,
    },
    /// cold인데 측정 구간 첫 render graph compile이 이전 frame 조각은 쓰지 않았지만 처음부터 한 compile도 아닙니다
    /// (compiler에 이전 compile 결과가 남아 있었음).
    ColdDrawNotFull,
    /// warm인데 측정 구간에서 처음부터 만든 build가 있습니다.
    WarmFullBuild {
        /// 처음부터 만든 build 수.
        builds: u64,
    },
    /// warm인데 측정 시작 build가 이전 결과를 하나도 쓰지 않았습니다.
    WarmStartMissed {
        /// miss 수.
        misses: u64,
    },
    /// warm인데 측정 구간 첫 render graph compile이 처음부터 한 compile입니다.
    WarmDrawCold,
}

impl fmt::Display for CacheSetupMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CacheSetupMismatch::NoCompile => {
                f.write_str("cold setup인데 측정 구간에 render graph compile이 없습니다")
            }
            CacheSetupMismatch::ColdFullBuild { builds } => {
                write!(f, "cold setup인데 측정 구간에서 처음부터 만든 build {builds}개")
            }
            CacheSetupMismatch::ColdDrawReused { reused } => write!(
                f,
                "cold setup인데 측정 구간 첫 render graph compile이 이전 frame 조각 {reused}개를 썼습니다"
            ),
            CacheSetupMismatch::ColdDrawNotFull => f.write_str(
                "cold setup인데 측정 구간 첫 render graph compile이 처음부터 한 compile이 아닙니다",
            ),
            CacheSetupMismatch::WarmFullBuild { builds } => {
                write!(f, "warm setup인데 처음부터 만든 build {builds}개")
            }
            CacheSetupMismatch::WarmStartMissed { misses } => {
                write!(
                    f,
                    "warm setup인데 측정 시작 build가 hit 없이 miss {misses}개"
                )
            }
            CacheSetupMismatch::WarmDrawCold => f.write_str(
                "warm setup인데 측정 구간 첫 render graph compile이 처음부터 한 compile입니다",
            ),
        }
    }
}

impl std::error::Error for CacheSetupMismatch {}

/// 선언한 cache setup이 실제 관측과 맞는지 판정합니다(XVI.2.6, ADR-0170 결정 3).
///
/// - 공통: 측정 구간에 처음부터 만든 scene build가 없어야 합니다. 문서를 열어 layout·scene·공간 인덱스를 처음부터 만드는
///   일은 측정 밖입니다.
/// - `cold`: 측정 구간 첫 render graph compile이 있고, 처음부터 한 compile이며 이전 frame 조각을 쓰지 않았어야 합니다
///   (그리기 경로가 비어 있었음). compile이 없으면 확인할 수 없어 불일치입니다.
/// - `warm`: 측정 시작 scene build가 있으면 hit가 1 이상이어야 하고(setup이 채운 결과를 썼음), 첫 render graph compile이
///   있으면 처음부터 한 compile이 아니어야 합니다(그리기 경로도 데운 상태). 측정 중 편집이 만든 miss는 setup과 무관하므로
///   셉니다만 판정하지 않습니다.
pub fn check_cache_setup(
    state: CacheState,
    observed: &CacheObservation,
) -> Result<(), CacheSetupMismatch> {
    match state {
        CacheState::Cold => {
            if observed.full_builds > 0 {
                return Err(CacheSetupMismatch::ColdFullBuild {
                    builds: observed.full_builds,
                });
            }
            let first = observed
                .first_compile
                .ok_or(CacheSetupMismatch::NoCompile)?;
            if first.reused > 0 {
                Err(CacheSetupMismatch::ColdDrawReused {
                    reused: first.reused,
                })
            } else if !first.full {
                Err(CacheSetupMismatch::ColdDrawNotFull)
            } else {
                Ok(())
            }
        }
        CacheState::Warm => {
            if observed.full_builds > 0 {
                return Err(CacheSetupMismatch::WarmFullBuild {
                    builds: observed.full_builds,
                });
            }
            if let Some(first) = observed.first {
                if first.hits == 0 {
                    return Err(CacheSetupMismatch::WarmStartMissed {
                        misses: first.misses,
                    });
                }
            }
            match observed.first_compile {
                Some(compile) if compile.full => Err(CacheSetupMismatch::WarmDrawCold),
                _ => Ok(()),
            }
        }
    }
}
