//! GC scheduler interface (V.7.4).
//!
//! GC(mark+sweep)는 프로젝트 open 직후가 아니라 **idle 상태이고 저장이 진행
//! 중이지 않을 때만** 시작할 수 있습니다:
//!
//! - 저장 파이프라인은 [`GcScheduler::begin_save`]로 RAII guard를 잡습니다.
//!   guard가 살아 있는 동안 [`GcScheduler::try_begin_gc`]는 항상 `None`입니다.
//! - 사용자 활동은 [`GcScheduler::note_activity`]로 기록하고, 마지막 활동 이후
//!   idle threshold가 지나야 GC를 시작할 수 있습니다.
//! - GC 자체도 한 번에 하나만 실행됩니다(`GcGuard`).
//! - idle chunk 병합(V.6.5)도 같은 `GcGuard`를 잡고 실행하므로 GC와 동시에 돌지
//!   않습니다. 저장은 guard와 무관하게 언제든 시작할 수 있고, idle 작업은
//!   [`GcGuard::save_started_since`]로 그 사이 저장이 시작됐는지 확인해 결과를
//!   폐기합니다.
//!
//! 시각은 인자로 주입해(단조 `Instant`) 테스트를 결정론적으로 만듭니다.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// scheduler 내부 상태.
#[derive(Debug)]
struct State {
    active_saves: usize,
    gc_running: bool,
    last_activity: Instant,
    /// 저장 시작마다 1씩 증가하는 번호(wrapping).
    save_epoch: u64,
}

/// GC 시작 조건 판정자.
#[derive(Debug)]
pub struct GcScheduler {
    idle_threshold: Duration,
    state: Mutex<State>,
}

/// 저장 진행 중 표시 RAII guard. drop되면 저장 종료로 간주합니다.
#[derive(Debug)]
pub struct SaveGuard<'a> {
    scheduler: &'a GcScheduler,
}

impl Drop for SaveGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.scheduler.state.lock().expect("poisoned");
        state.active_saves -= 1;
    }
}

/// GC 실행 중 표시 RAII guard. drop되면 GC 종료로 간주합니다.
#[derive(Debug)]
pub struct GcGuard<'a> {
    scheduler: &'a GcScheduler,
    /// guard를 잡은 시점의 저장 번호.
    save_epoch_at_start: u64,
}

impl GcGuard<'_> {
    /// guard를 잡은 뒤 저장이 하나라도 시작됐는지 여부입니다.
    ///
    /// guard는 활성 저장이 없을 때만 잡히므로, 참이면 이 idle 작업과 겹친 저장이
    /// 있었다는 뜻입니다(그 저장이 이미 끝났어도 참). 결과가 저장과 겹치면 안 되는
    /// 작업(V.6.5 chunk 병합)은 이 값이 참이면 결과를 폐기합니다.
    pub fn save_started_since(&self) -> bool {
        let state = self.scheduler.state.lock().expect("poisoned");
        state.save_epoch != self.save_epoch_at_start
    }
}

impl Drop for GcGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.scheduler.state.lock().expect("poisoned");
        state.gc_running = false;
    }
}

impl GcScheduler {
    /// scheduler를 만듭니다. `now`는 시작 시각(직후는 idle이 아님 — open 직후
    /// GC 시작을 막습니다).
    pub fn new(idle_threshold: Duration, now: Instant) -> GcScheduler {
        GcScheduler {
            idle_threshold,
            state: Mutex::new(State {
                active_saves: 0,
                gc_running: false,
                last_activity: now,
                save_epoch: 0,
            }),
        }
    }

    /// 사용자 활동을 기록합니다(idle 타이머 리셋).
    pub fn note_activity(&self, now: Instant) {
        let mut state = self.state.lock().expect("poisoned");
        if now > state.last_activity {
            state.last_activity = now;
        }
    }

    /// 저장 시작을 표시합니다. 반환된 guard가 살아 있는 동안 GC는 시작될 수
    /// 없습니다. 저장 자체도 활동으로 기록합니다.
    pub fn begin_save(&self, now: Instant) -> SaveGuard<'_> {
        let mut state = self.state.lock().expect("poisoned");
        state.active_saves += 1;
        state.save_epoch = state.save_epoch.wrapping_add(1);
        if now > state.last_activity {
            state.last_activity = now;
        }
        SaveGuard { scheduler: self }
    }

    /// GC 시작을 시도합니다. idle threshold 경과 + 저장 없음 + GC 미실행일 때만
    /// guard를 반환합니다.
    pub fn try_begin_gc(&self, now: Instant) -> Option<GcGuard<'_>> {
        let mut state = self.state.lock().expect("poisoned");
        if state.active_saves > 0 || state.gc_running {
            return None;
        }
        if now.duration_since(state.last_activity) < self.idle_threshold {
            return None;
        }
        state.gc_running = true;
        Some(GcGuard {
            scheduler: self,
            save_epoch_at_start: state.save_epoch,
        })
    }
}
