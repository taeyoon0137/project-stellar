//! 셸→코어 입력 대기열과 연속 이벤트 coalescing (XII.3.4).
//!
//! 셸이 제출한 [`InputEvent`]를 FIFO로 보관합니다. 소비자가 아직 꺼내지 않은 **마지막** 이벤트와
//! 새 이벤트가 같은 연속 동작이면 하나로 합칩니다. 합치는 대상은 대기열 끝 하나뿐이므로
//! pointer down/up·cancel, key, text composition, focus, resize 이벤트의 상대 순서는 바뀌지 않습니다
//! (이들은 병합하지 않고, 앞뒤 move/wheel의 병합을 끊는 경계가 됩니다).
//!
//! # 병합 규칙
//!
//! - **pointer move**: phase가 둘 다 `Move`이고 button·device·modifier가 같으면 최신 이벤트(위치·시각)만
//!   남깁니다. 중간 위치는 버립니다.
//! - **wheel**: phase가 같고 그 phase가 `Changed`·`Momentum`·`Discrete`이며 단위·modifier가 같으면 delta를
//!   더하고 위치·시각은 최신 값을 씁니다(scroll 거리 보존). gesture 경계인 `Began`·`Ended`는 병합하지
//!   않습니다. 합이 `f32` 범위를 넘으면 병합하지 않고 따로 넣습니다.
//! - 그 밖의 조합은 병합하지 않습니다.
//!
//! # 수신 기록 (XII.3.5)
//!
//! 항목마다 T0 후보([`InputReceipt`]: 운영체제 이벤트 시각, 코어 수신 시각)를 함께 보관합니다. 병합하면
//! 이벤트 값은 최신으로 바뀌지만 receipt는 묶음에서 **가장 이른** 값을 유지하고 병합 수를 셉니다
//! ([`InputReceipt::absorb`]). 아직 반영되지 않은 가장 오래된 입력 기준으로 지연을 재기 위해서입니다.

use std::collections::VecDeque;

use stellar_core_types::value::Vec2;
use stellar_runtime::input_trace::InputReceipt;

use crate::input::{InputEvent, InputEventKind, PointerPhase, WheelPhase};

/// [`InputQueue::push`] 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushOutcome {
    /// 새 항목으로 넣음.
    Queued,
    /// 대기열 끝 항목에 병합함(항목 수 변화 없음).
    Coalesced,
    /// 용량이 가득 차 버림.
    Full,
}

/// 대기열 항목: 이벤트와 그 수신 기록.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Queued {
    event: InputEvent,
    receipt: InputReceipt,
}

/// 용량 고정 FIFO 입력 대기열.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputQueue {
    events: VecDeque<Queued>,
    capacity: usize,
    coalesced: u64,
}

impl InputQueue {
    /// `capacity`개까지 보관하는 빈 대기열을 만듭니다.
    pub fn new(capacity: usize) -> InputQueue {
        InputQueue {
            events: VecDeque::new(),
            capacity,
            coalesced: 0,
        }
    }

    /// 이벤트를 넣습니다. 수신 시각을 따로 재지 않은 호출자(재생·테스트)용이며, 이벤트 시각을 수신
    /// 시각으로 씁니다. 셸 경계는 [`InputQueue::push_received`]를 씁니다.
    pub fn push(&mut self, event: InputEvent) -> PushOutcome {
        let time = event.timestamp().get();
        self.push_received(event, InputReceipt::new(time, time))
    }

    /// 수신 기록과 함께 이벤트를 넣습니다. 끝 항목과 병합할 수 있으면 병합하고(receipt는 이른 값 유지),
    /// 아니면 용량 안에서 새 항목으로 넣습니다.
    pub fn push_received(&mut self, event: InputEvent, receipt: InputReceipt) -> PushOutcome {
        if let Some(last) = self.events.back_mut() {
            if let Some(merged) = coalesce(&last.event, &event) {
                last.event = merged;
                last.receipt = last.receipt.absorb(receipt);
                self.coalesced = self.coalesced.saturating_add(1);
                return PushOutcome::Coalesced;
            }
        }
        if self.events.len() >= self.capacity {
            return PushOutcome::Full;
        }
        self.events.push_back(Queued { event, receipt });
        PushOutcome::Queued
    }

    /// 가장 오래된 이벤트.
    pub fn front(&self) -> Option<&InputEvent> {
        self.events.front().map(|queued| &queued.event)
    }

    /// 가장 오래된 이벤트의 수신 기록.
    pub fn front_receipt(&self) -> Option<InputReceipt> {
        self.events.front().map(|queued| queued.receipt)
    }

    /// 가장 오래된 이벤트를 꺼냅니다.
    pub fn pop(&mut self) -> Option<InputEvent> {
        self.pop_received().map(|(event, _)| event)
    }

    /// 가장 오래된 이벤트를 수신 기록과 함께 꺼냅니다.
    pub fn pop_received(&mut self) -> Option<(InputEvent, InputReceipt)> {
        self.events
            .pop_front()
            .map(|queued| (queued.event, queued.receipt))
    }

    /// 대기 중 이벤트 수.
    pub fn len(&self) -> usize {
        self.events.len()
    }

    /// 대기 중 이벤트가 없는지.
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// 지금까지 병합된 이벤트 수(진단용).
    pub fn coalesced_count(&self) -> u64 {
        self.coalesced
    }
}

/// `last` 뒤에 온 `next`를 `last`에 병합한 결과. 병합할 수 없으면 `None`.
fn coalesce(last: &InputEvent, next: &InputEvent) -> Option<InputEvent> {
    match (last.kind(), next.kind()) {
        (InputEventKind::Pointer(a), InputEventKind::Pointer(b)) => {
            let mergeable = a.phase == PointerPhase::Move
                && b.phase == PointerPhase::Move
                && a.button == b.button
                && a.device == b.device
                && a.modifiers == b.modifiers;
            mergeable.then(|| next.clone())
        }
        (InputEventKind::Wheel(a), InputEventKind::Wheel(b)) => {
            let continuous = matches!(
                a.phase,
                WheelPhase::Changed | WheelPhase::Momentum | WheelPhase::Discrete
            );
            if !(continuous && a.phase == b.phase && a.unit == b.unit && a.modifiers == b.modifiers)
            {
                return None;
            }
            // f32 합이 범위를 넘으면(비유한) 병합하지 않습니다.
            let delta = Vec2::new(a.delta.x() + b.delta.x(), a.delta.y() + b.delta.y()).ok()?;
            let mut merged = *b;
            merged.delta = delta;
            InputEvent::new(next.timestamp(), InputEventKind::Wheel(merged)).ok()
        }
        _ => None,
    }
}
