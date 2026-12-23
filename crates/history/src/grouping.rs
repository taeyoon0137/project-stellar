//! history grouping 정책 (VII.4.3~VII.4.5).
//!
//! 도구별 병합 예외는 공통 [`HistoryGroupingPolicy`]만을 통해 정의합니다(기술 아키텍처 §23.3).
//! 시간 조건은 wall clock이 아니라 주입한 [`MonotonicClock`](stellar_core_types::clock::MonotonicClock)
//! 의 nanoseconds로 판단하므로 테스트는 `ManualClock`으로 결정론적으로 재현합니다.
//!
//! - **텍스트 입력(VII.4.3)**: 같은 Text node, 같은 입력 종류, 인접 caret(새 입력의 편집 전 caret
//!   = 직전 입력의 편집 후 caret), 직전 입력 뒤 [`GroupingConfig::text_merge_interval_nanos`] 이내.
//!
//! - **키보드 이동·크기 조절 반복(VII.4.4)**: 같은 [`CommandSignature`](종류·대상·속성), 직전 입력 뒤
//!   [`GroupingConfig::keyboard_repeat_interval_nanos`] 이내.
//!
//! 간격 값은 [`GroupingConfig`]에 둡니다. 기본값은 사용성 벤치마크 전 잠정값입니다.

use stellar_commands::command::Command;
use stellar_commands::text_edit::ReplaceText;
use stellar_commands::transaction::CommandTransaction;

use crate::entry::{CommandSignature, GroupingKey, TextInputKind};

impl CommandSignature {
    /// 요청 하나짜리 속성·이동 transaction의 signature. 그 밖의 transaction은 반복 병합 대상이
    /// 아니라 `None`입니다.
    pub fn of(transaction: &CommandTransaction) -> Option<CommandSignature> {
        let [request] = transaction.requests.as_slice() else {
            return None;
        };
        let kind = request.command.kind();
        match &request.command {
            Command::SetProperty(command) => Some(CommandSignature {
                kind,
                target: command.node,
                key: Some(command.key),
            }),
            Command::SetModifierProperty(command) => Some(CommandSignature {
                kind,
                target: command.modifier.stable_id(),
                key: Some(command.key),
            }),
            Command::MoveNode(command) => Some(CommandSignature {
                kind,
                target: command.node,
                key: None,
            }),
            _ => None,
        }
    }
}

impl GroupingKey {
    /// 키보드 반복 입력의 grouping key(signature가 없으면 `None`).
    pub fn keyboard(transaction: &CommandTransaction) -> Option<GroupingKey> {
        CommandSignature::of(transaction).map(GroupingKey::KeyboardRepeat)
    }

    /// 확정한 Text 편집 하나의 grouping key(XII.10.32). caret은 scalar index입니다.
    ///
    /// | 입력 종류 | 편집 전 caret | 편집 후 caret |
    /// |---|---|---|
    /// | `Insert`·`Replace` | 범위 끝 | 범위 시작 + 확정 문자열 길이 |
    /// | `DeleteBackward` | 범위 끝 | 범위 시작 |
    /// | `DeleteForward` | 범위 시작 | 범위 시작 |
    ///
    /// 빈 범위에 넣는 입력이면 `Insert`, 선택을 지우는 입력이면 삭제 종류, 선택을 다른 문자열로 바꾸면
    /// `Replace`를 씁니다. IME 조합 중 문자열은 command가 아니므로 확정 문자열만 넘깁니다.
    pub fn text_edit(edit: &ReplaceText, kind: TextInputKind) -> GroupingKey {
        let (start, end) = (edit.range.start.0, edit.range.end.0);
        let typed = stellar_commands::document::text::scalar_len(&edit.replacement);
        let (caret_before, caret_after) = match kind {
            TextInputKind::Insert | TextInputKind::Replace => (end, start.saturating_add(typed)),
            TextInputKind::DeleteBackward => (end, start),
            TextInputKind::DeleteForward => (start, start),
        };
        GroupingKey::TextInput {
            node: edit.node,
            kind,
            caret_before,
            caret_after,
        }
    }
}

/// grouping 시간 조건 설정.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupingConfig {
    /// 텍스트 연속 입력 병합 간격(ns). 직전 입력 뒤 이 시간 안의 입력만 합칩니다.
    pub text_merge_interval_nanos: u64,
    /// 키보드 이동·크기 조절 반복 병합 간격(ns).
    pub keyboard_repeat_interval_nanos: u64,
}

impl GroupingConfig {
    /// 기본 텍스트 병합 간격: 1초(잠정값).
    pub const DEFAULT_TEXT_MERGE_INTERVAL_NANOS: u64 = 1_000_000_000;

    /// 기본 키보드 반복 병합 간격: 0.5초(잠정값, OS key repeat 간격보다 깁니다).
    pub const DEFAULT_KEYBOARD_REPEAT_INTERVAL_NANOS: u64 = 500_000_000;
}

impl Default for GroupingConfig {
    fn default() -> GroupingConfig {
        GroupingConfig {
            text_merge_interval_nanos: GroupingConfig::DEFAULT_TEXT_MERGE_INTERVAL_NANOS,
            keyboard_repeat_interval_nanos: GroupingConfig::DEFAULT_KEYBOARD_REPEAT_INTERVAL_NANOS,
        }
    }
}

/// 공통 grouping 정책.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HistoryGroupingPolicy {
    config: GroupingConfig,
}

impl HistoryGroupingPolicy {
    /// 설정으로 정책을 만듭니다.
    pub fn new(config: GroupingConfig) -> HistoryGroupingPolicy {
        HistoryGroupingPolicy { config }
    }

    /// 설정.
    pub fn config(&self) -> GroupingConfig {
        self.config
    }

    /// 직전 항목(`previous`, 마지막 입력 시각 `previous_nanos`)에 새 입력(`next`, `now_nanos`)을
    /// 합칠지 판단합니다.
    pub fn should_merge(
        &self,
        previous: &GroupingKey,
        previous_nanos: u64,
        next: &GroupingKey,
        now_nanos: u64,
    ) -> bool {
        let Some(elapsed) = now_nanos.checked_sub(previous_nanos) else {
            return false;
        };
        match (previous, next) {
            (
                GroupingKey::TextInput {
                    node: prev_node,
                    kind: prev_kind,
                    caret_after: prev_after,
                    ..
                },
                GroupingKey::TextInput {
                    node,
                    kind,
                    caret_before,
                    ..
                },
            ) => {
                *kind != TextInputKind::Replace
                    && prev_node == node
                    && prev_kind == kind
                    && prev_after == caret_before
                    && elapsed <= self.config.text_merge_interval_nanos
            }
            (GroupingKey::KeyboardRepeat(previous), GroupingKey::KeyboardRepeat(next)) => {
                previous == next && elapsed <= self.config.keyboard_repeat_interval_nanos
            }
            _ => false,
        }
    }
}
