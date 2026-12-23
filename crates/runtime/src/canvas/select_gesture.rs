//! 한 제스처 한 history (XII.10.40, ADR-0104 결정 5).
//!
//! pointer gesture 하나는 history 항목을 많아야 하나 만듭니다.
//!
//! - 제스처가 문서 항목을 만들면 그 항목의 `SelectionRestore`가 제스처 전·후 선택을 담고 Selection 항목은 만들지
//!   않습니다(선택하지 않은 node를 눌러 바로 끌기: undo 한 번이 편집과 선택을 함께 되돌림).
//! - 편집 없이 끝나고 선택이 바뀌었으면 Selection 항목 하나를 기록합니다(움직이지 않은 클릭).
//! - 취소하면 문서와 선택을 제스처 전으로 돌리고 기록하지 않습니다.
//!
//! [`GestureRecorder`]는 `WindowHistory` 공개 API(`begin_pointer_gesture`, `update_preview`, `end_preview`,
//! `cancel_preview`, `record_selection`)와 `WindowViewState::restore_selection`으로 이 규칙을 냅니다. history의
//! `HistoryEntry` 타입은 바꾸지 않습니다. 제스처 중 선택 반영은 이 기록기만 합니다. preview 중
//! `record_selection`은 `PreviewActive`로 거부되므로, 제스처 중 선택은 항목 없이 view에만 반영하고 끝에서 정합니다.

use stellar_commands::change::ChangeSet;
use stellar_commands::selection::{Selection, SetSelection};
use stellar_commands::state::DocumentState;
use stellar_commands::transaction::CommandTransaction;
use stellar_history::entry::{HistoryError, HistorySequence};
use stellar_history::window::WindowHistory;

/// 제스처가 남긴 history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GestureRecord {
    /// 문서 항목 하나(제스처 전·후 선택 포함).
    Document(HistorySequence),
    /// 선택 항목 하나.
    Selection(HistorySequence),
    /// 기록 없음(바뀐 것이 없음).
    Nothing,
}

/// 진행 중인 pointer gesture의 history 기록기.
#[derive(Debug)]
#[must_use = "제스처는 finish 또는 cancel로 끝내야 합니다"]
pub struct GestureRecorder {
    before: Selection,
}

impl GestureRecorder {
    /// pointer down: history preview를 시작하고 제스처 전 선택을 잡습니다.
    pub fn begin(
        history: &mut WindowHistory,
        gesture: u64,
    ) -> Result<GestureRecorder, HistoryError> {
        let before = history.view().selection().clone();
        history.begin_pointer_gesture(gesture)?;
        Ok(GestureRecorder { before })
    }

    /// 제스처 전 선택.
    pub fn before(&self) -> &Selection {
        &self.before
    }

    /// 제스처 중 선택 변경(누름에서 고른 node 등): 항목 없이 view에 반영합니다. 숨김 정책·문서에 없는 id는
    /// `SetSelection`과 같은 규칙으로 거릅니다.
    pub fn select(&self, history: &mut WindowHistory, doc: &DocumentState, selection: &Selection) {
        let filtered =
            SetSelection::new(selection.clone()).filtered(doc.model(), history.selection_policy());
        history.view_mut().restore_selection(&filtered, doc.model());
    }

    /// pointer move의 문서 preview(직전 preview를 대신함).
    pub fn preview(
        &self,
        history: &mut WindowHistory,
        doc: &mut DocumentState,
        transaction: &CommandTransaction,
    ) -> Result<ChangeSet, HistoryError> {
        history.update_preview(doc, transaction)
    }

    /// pointer up: 규칙대로 항목 하나 또는 없음을 기록합니다.
    pub fn finish(
        self,
        history: &mut WindowHistory,
        doc: &DocumentState,
    ) -> Result<GestureRecord, HistoryError> {
        if let Some(sequence) = history.end_preview()? {
            return Ok(GestureRecord::Document(sequence));
        }
        let after = history.view().selection().clone();
        if after == self.before {
            return Ok(GestureRecord::Nothing);
        }
        // 편집 없이 선택만 바뀜: 제스처 전 선택에서 기록해 undo가 그 선택으로 돌아가게 합니다.
        history
            .view_mut()
            .restore_selection(&self.before, doc.model());
        Ok(
            match history.record_selection(doc, &SetSelection::new(after))? {
                Some(sequence) => GestureRecord::Selection(sequence),
                None => GestureRecord::Nothing,
            },
        )
    }

    /// 취소(Escape, pointer cancel, 초점 상실): 문서·선택을 제스처 전으로 돌리고 기록하지 않습니다.
    pub fn cancel(
        self,
        history: &mut WindowHistory,
        doc: &mut DocumentState,
    ) -> Result<(), HistoryError> {
        history.cancel_preview(doc)?;
        history
            .view_mut()
            .restore_selection(&self.before, doc.model());
        Ok(())
    }
}
