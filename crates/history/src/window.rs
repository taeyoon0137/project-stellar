//! 창별 history (VII.5).
//!
//! 같은 프로젝트를 여러 창에서 열면 각 창은 독립된 인메모리 문서 상태와 undo/redo stack을 가집니다
//! (기술 아키텍처 §22.2·§23.2). [`WindowHistory`]는 창 하나([`WindowSessionId`])의 history와 그 창의
//! view 상태(선택)를 함께 소유하며, 다른 창의 항목을 담지 않습니다. [`WindowHistories`]는 열린 창마다
//! 하나씩 만들고 창을 닫으면 폐기합니다.

use std::collections::BTreeMap;

use stellar_commands::change::ChangeSet;
use stellar_commands::id::{CommandOrigin, WindowSessionId};
use stellar_commands::selection::{Selection, SelectionPolicy, SetSelection, WindowViewState};
use stellar_commands::state::DocumentState;
use stellar_commands::transaction::CommandTransaction;
use stellar_core_types::clock::MonotonicClock;

use crate::entry::{GroupingKey, HistoryError, HistorySequence};
use crate::grouping::HistoryGroupingPolicy;
use crate::history::{History, UndoOutcome};

/// 창 하나의 history와 view 상태.
#[derive(Debug, Clone)]
pub struct WindowHistory {
    window: WindowSessionId,
    history: History,
    view: WindowViewState,
    selection_policy: SelectionPolicy,
    /// preview 시작 시점 선택(확정 항목의 선택 복원 정보).
    preview_selection: Option<Selection>,
}

impl WindowHistory {
    /// 빈 history와 빈 선택으로 창을 엽니다.
    pub fn new(window: WindowSessionId) -> WindowHistory {
        WindowHistory::with_policy(window, HistoryGroupingPolicy::default())
    }

    /// grouping 정책을 지정해 엽니다.
    pub fn with_policy(window: WindowSessionId, policy: HistoryGroupingPolicy) -> WindowHistory {
        WindowHistory {
            window,
            history: History::with_policy(policy),
            view: WindowViewState::new(window),
            selection_policy: SelectionPolicy::default(),
            preview_selection: None,
        }
    }

    /// 복원한 history로 창을 엽니다(XXV.1.3). 현재 창 선택은 journal에 담지 않으므로 비어 있습니다(선택
    /// 복구는 복구 스냅샷 V.9.2의 몫).
    pub(crate) fn from_history(window: WindowSessionId, history: History) -> WindowHistory {
        WindowHistory {
            window,
            history,
            view: WindowViewState::new(window),
            selection_policy: SelectionPolicy::default(),
            preview_selection: None,
        }
    }

    /// 창 id.
    pub fn window(&self) -> WindowSessionId {
        self.window
    }

    /// 이 창의 history.
    pub fn history(&self) -> &History {
        &self.history
    }

    /// 이 창의 history(변경, journal 기준점 변경 XXV.1.4 전용).
    pub(crate) fn history_mut(&mut self) -> &mut History {
        &mut self.history
    }

    /// 다음 문서 편집의 lease 판정 입력을 바꿉니다([`History::set_leases`], ADR-0146 결정 1).
    pub fn set_leases(&mut self, leases: stellar_commands::lock::lease::LeaseTable) {
        self.history.set_leases(leases);
    }

    /// 이 창의 view 상태(선택).
    pub fn view(&self) -> &WindowViewState {
        &self.view
    }

    /// 이 창의 view 상태(변경). 확정 선택은 history 경로([`WindowHistory::record_selection`])로만 바뀌고, 이
    /// 참조로는 탭·viewport(XII.2.5)와 영역 선택 preview처럼 기록하지 않는 상태만 바꿉니다.
    pub fn view_mut(&mut self) -> &mut WindowViewState {
        &mut self.view
    }

    /// 선택 정책.
    pub fn selection_policy(&self) -> SelectionPolicy {
        self.selection_policy
    }

    /// 문서 transaction을 실행·기록하고 삭제된 node를 이 창 선택에서 정리합니다(system event).
    pub fn record_document(
        &mut self,
        doc: &mut DocumentState,
        transaction: &CommandTransaction,
        grouping: Option<GroupingKey>,
    ) -> Result<ChangeSet, HistoryError> {
        let before = self.view.selection().clone();
        let changes = self.history.record_document(doc, transaction, grouping)?;
        self.view.prune_removed(&changes);
        self.history
            .note_selection(before, self.view.selection().clone());
        Ok(changes)
    }

    /// 삽입 transaction에 새 선택을 함께 기록해 한 번의 undo/redo로 둘을 복원합니다.
    pub fn record_document_and_select(
        &mut self,
        doc: &mut DocumentState,
        transaction: &CommandTransaction,
        selection: &SetSelection,
    ) -> Result<ChangeSet, HistoryError> {
        let before = self.view.selection().clone();
        let changes = self.history.record_document(doc, transaction, None)?;
        selection.apply(&mut self.view, doc.model(), self.selection_policy);
        self.history
            .note_selection(before, self.view.selection().clone());
        Ok(changes)
    }

    /// 연속 입력 grouping 기록(VII.4.3·VII.4.4).
    pub fn record_grouped<C: MonotonicClock>(
        &mut self,
        doc: &mut DocumentState,
        transaction: &CommandTransaction,
        key: GroupingKey,
        clock: &C,
    ) -> Result<ChangeSet, HistoryError> {
        let before = self.view.selection().clone();
        let changes = self.history.record_grouped(doc, transaction, key, clock)?;
        self.view.prune_removed(&changes);
        self.history
            .note_selection(before, self.view.selection().clone());
        Ok(changes)
    }

    /// 새 node 삽입을 연속 입력 group의 첫 항목으로 기록하고 선택합니다. 이어지는 같은 key의 입력이 같은
    /// 항목에 합쳐지므로 Undo 한 번이 삽입과 입력을 함께 되돌립니다(VII.4.3).
    pub fn record_grouped_and_select<C: MonotonicClock>(
        &mut self,
        doc: &mut DocumentState,
        transaction: &CommandTransaction,
        key: GroupingKey,
        selection: &SetSelection,
        clock: &C,
    ) -> Result<ChangeSet, HistoryError> {
        let before = self.view.selection().clone();
        let changes = self.history.record_grouped(doc, transaction, key, clock)?;
        selection.apply(&mut self.view, doc.model(), self.selection_policy);
        self.history
            .note_selection(before, self.view.selection().clone());
        Ok(changes)
    }

    /// 선택 변경을 기록합니다(VII.4.6).
    pub fn record_selection(
        &mut self,
        doc: &DocumentState,
        event: &SetSelection,
    ) -> Result<Option<HistorySequence>, HistoryError> {
        self.history.record_selection(
            &mut self.view,
            doc,
            event,
            self.selection_policy,
            CommandOrigin::User,
        )
    }

    /// pointer gesture 시작(VII.4.2).
    pub fn begin_pointer_gesture(&mut self, gesture: u64) -> Result<(), HistoryError> {
        self.history.begin_pointer_gesture(gesture)?;
        self.preview_selection = Some(self.view.selection().clone());
        Ok(())
    }

    /// slider·scrub 시작(VII.4.5).
    pub fn begin_scrub(&mut self, control: u64) -> Result<(), HistoryError> {
        self.history.begin_scrub(control)?;
        self.preview_selection = Some(self.view.selection().clone());
        Ok(())
    }

    /// preview 교체(VII.4.2).
    pub fn update_preview(
        &mut self,
        doc: &mut DocumentState,
        transaction: &CommandTransaction,
    ) -> Result<ChangeSet, HistoryError> {
        let changes = self.history.update_preview(doc, transaction)?;
        self.view.prune_removed(&changes);
        Ok(changes)
    }

    /// preview 확정(VII.4.2).
    pub fn end_preview(&mut self) -> Result<Option<HistorySequence>, HistoryError> {
        let sequence = self.history.end_preview()?;
        let before = self.preview_selection.take();
        if let (Some(_), Some(before)) = (sequence, before) {
            self.history
                .note_selection(before, self.view.selection().clone());
        }
        Ok(sequence)
    }

    /// preview 취소(VII.4.5). 문서를 preview 전 상태로 되돌리고, preview 중 삭제 정리로 줄었을 수 있는
    /// 선택도 preview 시작 전 선택으로 복원합니다(기록 없음, 문서에 없는 id만 제외). 되돌리기가 실패하면
    /// 선택과 preview 시작 선택을 그대로 둡니다.
    pub fn cancel_preview(&mut self, doc: &mut DocumentState) -> Result<(), HistoryError> {
        self.history.cancel_preview(doc)?;
        if let Some(selection) = self.preview_selection.take() {
            self.view.restore_selection(&selection, doc.model());
        }
        Ok(())
    }

    /// 이 창에서 마지막으로 되돌린 항목을 다시 적용합니다(VII.5.3).
    pub fn redo(&mut self, doc: &mut DocumentState) -> Result<Option<UndoOutcome>, HistoryError> {
        self.history.redo(doc, &mut self.view)
    }

    /// undo하고, 선택 복원 직후 `on_selection_restored`(UI 선택 변경 알림)를 reentrancy guard 안에서
    /// 부릅니다(VII.5.5).
    pub fn undo_with<F>(
        &mut self,
        doc: &mut DocumentState,
        on_selection_restored: F,
    ) -> Result<Option<UndoOutcome>, HistoryError>
    where
        F: FnMut(&mut History, &mut WindowViewState, &DocumentState),
    {
        self.history
            .undo_with(doc, &mut self.view, on_selection_restored)
    }

    /// redo하고 선택 복원 직후 hook을 reentrancy guard 안에서 부릅니다(VII.5.5).
    pub fn redo_with<F>(
        &mut self,
        doc: &mut DocumentState,
        on_selection_restored: F,
    ) -> Result<Option<UndoOutcome>, HistoryError>
    where
        F: FnMut(&mut History, &mut WindowViewState, &DocumentState),
    {
        self.history
            .redo_with(doc, &mut self.view, on_selection_restored)
    }

    /// 이 창의 마지막 항목 하나를 이 창의 문서·선택에 되돌립니다(VII.5.2).
    ///
    /// 역 transaction은 **이 창의 인메모리 문서 상태**(`doc`)에만 적용합니다. 창끼리 문서 모델을 공유하지
    /// 않으므로(§22.2) 다른 창의 문서·revision과 무관하며, 역 transaction은 이 창 문서의 현재 revision으로
    /// rebase해 실행합니다.
    pub fn undo(&mut self, doc: &mut DocumentState) -> Result<Option<UndoOutcome>, HistoryError> {
        self.history.undo(doc, &mut self.view)
    }
}

/// 열린 창별 history 모음.
#[derive(Debug, Clone, Default)]
pub struct WindowHistories {
    windows: BTreeMap<WindowSessionId, WindowHistory>,
}

impl WindowHistories {
    /// 빈 모음.
    pub fn new() -> WindowHistories {
        WindowHistories::default()
    }

    /// 창의 history를 엽니다. 이미 열려 있으면 기존 것을 돌려줍니다.
    pub fn open(&mut self, window: WindowSessionId) -> &mut WindowHistory {
        self.windows
            .entry(window)
            .or_insert_with(|| WindowHistory::new(window))
    }

    /// 열린 창의 history.
    pub fn get(&self, window: WindowSessionId) -> Option<&WindowHistory> {
        self.windows.get(&window)
    }

    /// 열린 창의 history(변경).
    pub fn get_mut(&mut self, window: WindowSessionId) -> Option<&mut WindowHistory> {
        self.windows.get_mut(&window)
    }

    /// 창 `saved_by`가 새 generation을 저장했음을 알립니다(VII.5.3).
    ///
    /// 다른 창의 history는 **즉시 폐기하지 않습니다** — 그 창들은 저장 충돌·재로드 정책(§22.2, XII.7)에서
    /// 처리하도록 stale 후보 목록만 돌려줍니다. 저장한 창 자신은 목록에 없습니다.
    pub fn on_generation_saved(&self, saved_by: WindowSessionId) -> Vec<WindowSessionId> {
        self.windows
            .keys()
            .copied()
            .filter(|window| *window != saved_by)
            .collect()
    }

    /// 창을 닫습니다(VII.5.4): 그 창의 history(undo·redo)와 선택을 폐기합니다. history는 세션 메모리
    /// 전용이라 프로젝트 파일에 아무것도 기록하지 않습니다(§23.1). 열려 있지 않았으면 `false`.
    pub fn close(&mut self, window: WindowSessionId) -> bool {
        self.windows.remove(&window).is_some()
    }

    /// 열린 창 history를 모두 돌려줍니다(창 id 순, 변경 가능).
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut WindowHistory> {
        self.windows.values_mut()
    }

    /// 열린 창 수.
    pub fn len(&self) -> usize {
        self.windows.len()
    }

    /// 열린 창이 없는지.
    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::test_fixtures::{sid, small_state, tx};
    use stellar_commands::command::Command;
    use stellar_commands::selection::Selection;

    fn window(n: u64) -> WindowSessionId {
        WindowSessionId::from_stable_id(sid(500 + n))
    }

    fn snapshot(doc: &DocumentState) -> String {
        stellar_commands::document::test_support::semantic_snapshot::model_snapshot_json(
            doc.model(),
        )
        .unwrap()
    }

    #[test]
    fn redo_branch_is_discarded_by_new_commit_but_not_by_other_window_save() {
        // 검증 기준(VII.5.3): branch history fixture 통과.
        let mut histories = WindowHistories::new();
        let (a, b) = (window(1), window(2));
        let mut doc_a = small_state();
        let mut doc_b = small_state();
        histories.open(b);
        let original = snapshot(&doc_a);
        let mut states = vec![original.clone()];
        for (i, name) in ["e1", "e2", "e3"].iter().enumerate() {
            let t = tx(
                &doc_a,
                1_000 + i as u64,
                Command::rename_node(sid(11), *name),
            );
            histories
                .open(a)
                .record_document(&mut doc_a, &t, None)
                .unwrap();
            states.push(snapshot(&doc_a));
        }
        let wa = histories.get_mut(a).unwrap();
        wa.undo(&mut doc_a).unwrap();
        wa.undo(&mut doc_a).unwrap();
        assert_eq!(snapshot(&doc_a), states[1]);
        assert_eq!(wa.history().redo_len(), 2);

        // 다른 창(B)의 저장은 A의 history를 폐기하지 않습니다.
        let stale = histories.on_generation_saved(b);
        assert_eq!(stale, vec![a]);
        let wa = histories.get_mut(a).unwrap();
        assert_eq!(wa.history().len(), 1);
        assert_eq!(wa.history().redo_len(), 2);
        // B 자신의 편집도 A의 redo에 영향이 없습니다.
        let tb = tx(&doc_b, 2_000, Command::rename_node(sid(12), "B"));
        histories
            .get_mut(b)
            .unwrap()
            .record_document(&mut doc_b, &tb, None)
            .unwrap();
        let wa = histories.get_mut(a).unwrap();
        assert_eq!(wa.history().redo_len(), 2);

        // redo 한 번 → e2 상태, 다시 undo.
        wa.redo(&mut doc_a).unwrap().unwrap();
        assert_eq!(snapshot(&doc_a), states[2]);
        wa.undo(&mut doc_a).unwrap();
        assert_eq!(snapshot(&doc_a), states[1]);

        // 같은 창에서 새 command(e4) 확정 → redo 갈래(e2, e3) 폐기.
        let t = tx(&doc_a, 1_010, Command::rename_node(sid(12), "e4"));
        wa.record_document(&mut doc_a, &t, None).unwrap();
        assert_eq!(wa.history().redo_len(), 0);
        assert_eq!(wa.redo(&mut doc_a).unwrap(), None);
        assert_eq!(wa.history().len(), 2, "e1, e4");
        // 끝까지 undo하면 원래 문서.
        wa.undo(&mut doc_a).unwrap();
        wa.undo(&mut doc_a).unwrap();
        assert_eq!(snapshot(&doc_a), original);
        // 끝까지 redo하면 e1 → e4 순서로 재적용.
        wa.redo(&mut doc_a).unwrap();
        wa.redo(&mut doc_a).unwrap();
        assert_eq!(doc_a.model().record(sid(11)).unwrap().display_name, "e1");
        assert_eq!(doc_a.model().record(sid(12)).unwrap().display_name, "e4");
    }

    #[test]
    fn cancel_preview_restores_selection_from_before_the_preview() {
        // 회귀(review PREVIEW-CANCEL-SELECTION): preview가 선택된 node를 지워 선택이 정리돼도, 취소하면
        // 문서와 함께 preview 시작 전 선택이 돌아옵니다. history 항목은 생기지 않습니다.
        use stellar_commands::node_ops::DeleteSubtree;
        let mut history = WindowHistory::new(window(6));
        let mut doc = small_state();
        let before_doc = snapshot(&doc);
        let pick = SetSelection::new(Selection::new([sid(13), sid(12)], Some(sid(13))));
        history.record_selection(&doc, &pick).unwrap();
        let selected = history.view().selection().clone();
        assert_eq!(selected.ids(), &[sid(13), sid(12)]);
        let entries = history.history().len();

        for begin_scrub in [false, true] {
            if begin_scrub {
                history.begin_scrub(7).unwrap();
            } else {
                history.begin_pointer_gesture(7).unwrap();
            }
            // 13을 포함한 subtree(11) 삭제 preview → 선택에서 13 정리.
            let t = tx(
                &doc,
                7_000,
                Command::DeleteSubtree(DeleteSubtree { root: sid(11) }),
            );
            history.update_preview(&mut doc, &t).unwrap();
            assert_eq!(history.view().selection().ids(), &[sid(12)]);
            // 다른 preview로 교체(12 삭제): 13은 문서에 돌아오지만 선택은 정리된 채이고 12도 빠집니다.
            // 취소 기준은 그래도 preview 시작 전 선택입니다.
            let t = tx(
                &doc,
                7_001,
                Command::DeleteSubtree(DeleteSubtree { root: sid(12) }),
            );
            history.update_preview(&mut doc, &t).unwrap();
            assert!(history.view().selection().is_empty());

            history.cancel_preview(&mut doc).unwrap();
            assert_eq!(snapshot(&doc), before_doc, "문서 원복");
            assert_eq!(
                history.view().selection(),
                &selected,
                "preview 전 선택 복원(primary 포함)"
            );
            assert_eq!(history.history().len(), entries, "취소는 기록하지 않음");
        }
        // 취소 뒤 undo는 마지막 선택 항목을 되돌립니다.
        history.undo(&mut doc).unwrap().unwrap();
        assert!(history.view().selection().is_empty());
    }
}
