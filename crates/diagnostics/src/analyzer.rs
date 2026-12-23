//! 성능 sample analyzer와 release gate (XVI.4.2~XVI.4.4, ADR-0084 결정 11).
//!
//! - **통계**(XVI.4.2): 통제 가능한 sample의 p50·p95·p99(nearest-rank, 정렬 후 `ceil(p × n / 100)`번째)와 최댓값,
//!   통제 가능 상한(`controllable_max_us`) 초과 수를 냅니다. 평균은 판정에 쓰지 않습니다(아키텍처 §6.3).
//! - **제외**(XVI.4.3): 운영체제 선점·장치 상실·절전 전환·드라이버 정지처럼 Stellar가 통제할 수 없는 지연은 사전
//!   정의한 [`ExclusionCode`]를 단 sample만 뺍니다. 코드가 없는 sample은 아무리 커도 그대로 셉니다(임의 outlier
//!   제거 금지).
//! - **release gate**(XVI.4.4): required scenario가 모두 `p50 ≤ 5`, `p95 ≤ 7`, `p99 ≤ 9`, `controllable max ≤ 10`
//!   ms를 지켜야 통과입니다. 경계값(같음)은 통과입니다. sample이 하나도 없는 required scenario는 실패입니다.
//!   판정 sample이 `scenario_min_samples`(1,000)보다 적거나, 선언한 cache setup이 실제 hit·miss와 맞지 않는 required
//!   scenario도 실패입니다(ADR-0096 결정 5·6). 통계가 그 scenario를 대표하지 못하기 때문입니다.
//! - **단계 예산 경고**(§6.2, ADR-0158): scenario마다 T 구간 p99를 그 구간의 단계 목표 합·상한 합과 비교해 넘은 구간을
//!   [`SpanBudgetWarning`]으로 냅니다. 판정 밖 경고라 release gate 결과를 바꾸지 않습니다(gate 기준은 위 4개 그대로,
//!   ADR-0084 결정 11). 전체 지연이 통과해도 한 단계가 예산을 넘은 사실이 묻히지 않게 합니다.

use std::fmt;

use crate::budget::InteractionBudget;
use crate::interaction::StageSpan;

/// 통제할 수 없는 지연의 사전 정의 코드. 이 코드가 있는 sample만 판정에서 뺍니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExclusionCode {
    /// 운영체제 선점(스레드가 실행되지 못한 구간이 측정됨).
    OsPreemption,
    /// GPU 장치 상실·재생성.
    DeviceLost,
    /// 절전·깨우기 전환.
    SleepTransition,
    /// GPU 드라이버 정지.
    DriverStall,
}

impl ExclusionCode {
    /// 모든 코드.
    pub const ALL: [ExclusionCode; 4] = [
        ExclusionCode::OsPreemption,
        ExclusionCode::DeviceLost,
        ExclusionCode::SleepTransition,
        ExclusionCode::DriverStall,
    ];

    /// 고정 이름.
    pub const fn name(self) -> &'static str {
        match self {
            ExclusionCode::OsPreemption => "os_preemption",
            ExclusionCode::DeviceLost => "device_lost",
            ExclusionCode::SleepTransition => "sleep_transition",
            ExclusionCode::DriverStall => "driver_stall",
        }
    }
}

/// sample 하나(Logical Interaction Latency).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LatencySample {
    /// T5 − T0(ns).
    pub latency_nanos: u64,
    /// 통제할 수 없는 지연 코드(있으면 제외).
    pub exclusion: Option<ExclusionCode>,
}

impl LatencySample {
    /// 통제 가능한 sample.
    pub const fn controllable(latency_nanos: u64) -> LatencySample {
        LatencySample {
            latency_nanos,
            exclusion: None,
        }
    }
}

/// 통계 결과(ns).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LatencyStats {
    /// 판정에 쓴 sample 수.
    pub count: u64,
    /// 제외한 sample 수(코드별, [`ExclusionCode::ALL`] 순서).
    pub excluded: [u64; 4],
    /// p50.
    pub p50_nanos: u64,
    /// p95.
    pub p95_nanos: u64,
    /// p99.
    pub p99_nanos: u64,
    /// 통제 가능한 최댓값.
    pub max_nanos: u64,
    /// 통제 가능 상한 초과 수.
    pub over_limit: u64,
}

/// 정렬된 값의 nearest-rank 백분위.
pub fn percentile(sorted: &[u64], percent: u64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let n = sorted.len() as u64;
    let rank = (percent * n).div_ceil(100).clamp(1, n);
    sorted[rank as usize - 1]
}

/// sample을 분석합니다(XVI.4.2, XVI.4.3).
pub fn analyze(samples: &[LatencySample], budget: &InteractionBudget) -> LatencyStats {
    let mut stats = LatencyStats::default();
    let mut values: Vec<u64> = Vec::with_capacity(samples.len());
    let limit = budget.controllable_max_us.saturating_mul(1_000);
    for sample in samples {
        match sample.exclusion {
            Some(code) => stats.excluded[code as usize] += 1,
            None => {
                values.push(sample.latency_nanos);
                if sample.latency_nanos > limit {
                    stats.over_limit += 1;
                }
            }
        }
    }
    values.sort_unstable();
    stats.count = values.len() as u64;
    stats.p50_nanos = percentile(&values, 50);
    stats.p95_nanos = percentile(&values, 95);
    stats.p99_nanos = percentile(&values, 99);
    stats.max_nanos = values.last().copied().unwrap_or(0);
    stats
}

/// gate 위반 지표.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GateMetric {
    /// sample 없음.
    NoSamples,
    /// p50.
    P50,
    /// p95.
    P95,
    /// p99.
    P99,
    /// 통제 가능한 최댓값.
    ControllableMax,
    /// 판정 sample이 `scenario_min_samples`보다 적음.
    TooFewSamples,
    /// 선언한 cache setup과 실제 hit·miss가 다름.
    CacheSetup,
    /// 엔진 경로가 이어지지 않아 잴 수 없는 required 시나리오(ADR-0170 결정 1). 측정 위반과 구분합니다.
    NotConnected,
}

impl GateMetric {
    /// 고정 이름.
    pub const fn name(self) -> &'static str {
        match self {
            GateMetric::NoSamples => "no_samples",
            GateMetric::P50 => "p50",
            GateMetric::P95 => "p95",
            GateMetric::P99 => "p99",
            GateMetric::ControllableMax => "controllable_max",
            GateMetric::TooFewSamples => "too_few_samples",
            GateMetric::CacheSetup => "cache_setup",
            GateMetric::NotConnected => "not_connected",
        }
    }
}

/// gate 위반 하나. sample 수 지표는 `value_nanos`·`limit_nanos`에 ns 대신 개수를, cache setup은 0을 씁니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GateViolation {
    /// scenario index.
    pub scenario: usize,
    /// 지표.
    pub metric: GateMetric,
    /// 측정값(ns).
    pub value_nanos: u64,
    /// 기준(ns).
    pub limit_nanos: u64,
}

impl fmt::Display for GateViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.metric {
            GateMetric::TooFewSamples => {
                return write!(
                    f,
                    "scenario {} {} sample {}개 < {}개",
                    self.scenario,
                    self.metric.name(),
                    self.value_nanos,
                    self.limit_nanos
                )
            }
            GateMetric::NoSamples | GateMetric::CacheSetup | GateMetric::NotConnected => {
                return write!(f, "scenario {} {}", self.scenario, self.metric.name())
            }
            _ => {}
        }
        write!(
            f,
            "scenario {} {} {}ns > {}ns",
            self.scenario,
            self.metric.name(),
            self.value_nanos,
            self.limit_nanos
        )
    }
}

/// scenario 하나의 gate 입력.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GateScenario {
    /// required scenario인지.
    pub required: bool,
    /// 통계.
    pub stats: LatencyStats,
    /// 선언한 cache setup이 실제 hit·miss와 맞는지([`crate::latency_scenario::check_cache_setup`]).
    pub cache_consistent: bool,
}

/// release gate 판정(ADR-0170 결정 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GateVerdict {
    /// 위반이 없습니다.
    Pass,
    /// 측정한 시나리오에 위반이 있습니다(`not_connected`가 아닌 위반이 하나 이상).
    Fail,
    /// 측정한 시나리오에는 위반이 없지만 엔진 경로가 이어지지 않은 required 시나리오가 있어 판정을 마칠 수 없습니다.
    /// 통과가 아닙니다.
    Incomplete,
}

impl GateVerdict {
    /// 위반 목록의 판정.
    pub fn of(violations: &[GateViolation]) -> GateVerdict {
        if violations.is_empty() {
            GateVerdict::Pass
        } else if violations
            .iter()
            .all(|v| v.metric == GateMetric::NotConnected)
        {
            GateVerdict::Incomplete
        } else {
            GateVerdict::Fail
        }
    }

    /// 고정 이름.
    pub const fn name(self) -> &'static str {
        match self {
            GateVerdict::Pass => "pass",
            GateVerdict::Fail => "fail",
            GateVerdict::Incomplete => "incomplete",
        }
    }
}

/// release gate(XVI.4.4). 위반 목록이 비어 있으면 통과입니다.
pub fn release_gate(scenarios: &[GateScenario], budget: &InteractionBudget) -> Vec<GateViolation> {
    let mut violations = Vec::new();
    for (index, scenario) in scenarios.iter().enumerate() {
        if !scenario.required {
            continue;
        }
        let stats = &scenario.stats;
        if !scenario.cache_consistent {
            violations.push(GateViolation {
                scenario: index,
                metric: GateMetric::CacheSetup,
                value_nanos: 0,
                limit_nanos: 0,
            });
        }
        if stats.count == 0 {
            violations.push(GateViolation {
                scenario: index,
                metric: GateMetric::NoSamples,
                value_nanos: 0,
                limit_nanos: 0,
            });
            continue;
        }
        if stats.count < budget.scenario_min_samples {
            violations.push(GateViolation {
                scenario: index,
                metric: GateMetric::TooFewSamples,
                value_nanos: stats.count,
                limit_nanos: budget.scenario_min_samples,
            });
        }
        for (metric, value, limit_us) in [
            (GateMetric::P50, stats.p50_nanos, budget.p50_us),
            (GateMetric::P95, stats.p95_nanos, budget.p95_us),
            (GateMetric::P99, stats.p99_nanos, budget.p99_us),
            (
                GateMetric::ControllableMax,
                stats.max_nanos,
                budget.controllable_max_us,
            ),
        ] {
            let limit_nanos = limit_us.saturating_mul(1_000);
            if value > limit_nanos {
                violations.push(GateViolation {
                    scenario: index,
                    metric,
                    value_nanos: value,
                    limit_nanos,
                });
            }
        }
    }
    violations
}

/// 단계 예산 경고가 넘은 기준.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SpanBudgetLevel {
    /// 구간 단계 목표 합을 넘었지만 상한 합 안입니다.
    Target,
    /// 구간 단계 상한 합을 넘었습니다.
    Limit,
}

impl SpanBudgetLevel {
    /// 고정 이름.
    pub const fn name(self) -> &'static str {
        match self {
            SpanBudgetLevel::Target => "target",
            SpanBudgetLevel::Limit => "limit",
        }
    }
}

/// 단계 예산 경고 하나(판정 밖).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpanBudgetWarning {
    /// scenario index.
    pub scenario: usize,
    /// T 구간.
    pub span: StageSpan,
    /// 넘은 기준.
    pub level: SpanBudgetLevel,
    /// 구간 p99(ns).
    pub value_nanos: u64,
    /// 넘은 기준 값(ns): `Target`이면 단계 목표 합, `Limit`이면 단계 상한 합.
    pub budget_nanos: u64,
}

impl fmt::Display for SpanBudgetWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "scenario {} {} p99 {}ns > {} {}ns",
            self.scenario,
            self.span.name(),
            self.value_nanos,
            self.level.name(),
            self.budget_nanos
        )
    }
}

/// scenario마다 T 구간 p99(`spans[i]`, [`StageSpan::ALL`] 순서)를 §6.2 단계 예산과 비교합니다(ADR-0158).
///
/// 상한 합을 넘으면 `Limit`, 상한 합 안이지만 목표 합을 넘으면 `Target` 경고 하나를 냅니다. 경계값(같음)은 넘지 않은
/// 것입니다. 단계 행이 없는 구간(예산 합 0)은 비교하지 않습니다. 순서는 (scenario, 구간)입니다.
pub fn span_budget_warnings(
    spans: &[[u64; 5]],
    budget: &InteractionBudget,
) -> Vec<SpanBudgetWarning> {
    let mut out = Vec::new();
    for (scenario, values) in spans.iter().enumerate() {
        for (span, &value_nanos) in StageSpan::ALL.iter().zip(values) {
            let target = budget.span_target_us(*span).saturating_mul(1_000);
            let limit = budget.span_limit_us(*span).saturating_mul(1_000);
            if limit == 0 {
                continue;
            }
            let (level, budget_nanos) = if value_nanos > limit {
                (SpanBudgetLevel::Limit, limit)
            } else if value_nanos > target {
                (SpanBudgetLevel::Target, target)
            } else {
                continue;
            };
            out.push(SpanBudgetWarning {
                scenario,
                span: *span,
                level,
                value_nanos,
                budget_nanos,
            });
        }
    }
    out
}
