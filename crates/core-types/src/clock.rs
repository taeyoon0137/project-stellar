//! 단조 시계 추상화.
//!
//! 성능 측정과 히스토리 순서에는 시스템 wall clock을 사용하지 않고 [`MonotonicClock`]을
//! 사용합니다. 테스트는 [`ManualClock`]으로 결정론적 시간을 주입합니다.

/// 단조(monotonic) 시계. 되돌아가지 않는 nanosecond 카운터를 제공합니다.
pub trait MonotonicClock {
    /// 기준 시점부터의 경과 nanoseconds.
    fn now_nanos(&self) -> u64;
}

/// 테스트용 수동 시계. 같은 입력(시작값·advance)이면 항상 같은 값을 생성합니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManualClock {
    nanos: u64,
}

impl ManualClock {
    /// 시작 nanoseconds로 시계를 만듭니다.
    pub fn new(start_nanos: u64) -> Self {
        ManualClock { nanos: start_nanos }
    }

    /// 시간을 delta nanoseconds만큼 진행합니다.
    pub fn advance(&mut self, delta_nanos: u64) {
        self.nanos = self.nanos.saturating_add(delta_nanos);
    }
}

impl MonotonicClock for ManualClock {
    fn now_nanos(&self) -> u64 {
        self.nanos
    }
}
