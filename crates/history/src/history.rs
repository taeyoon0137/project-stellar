//! 창 하나의 history stack (VII.4).
//!
//! [`History`]는 확정된 [`HistoryEntry`]를 시간순으로 쌓습니다. 문서 편집은 transaction을
//! 실행한 뒤 정방향·역방향을 함께 기록합니다.
//!
//! **preview(VII.4.2)**: pointer gesture(drag·resize·rotate)는 `begin → update* → end`로 한
//! 항목을 만듭니다. `update`는 직전 preview transaction을 되돌리고 새 transaction을 적용하는 일을
//! **한 원자 transaction**으로 수행하므로 문서에는 항상 마지막 preview만 반영되고 history에는
//! 아무것도 쌓이지 않습니다. `end`에서 마지막 preview를 한 항목으로 확정합니다. slider·scrub
//! (VII.4.5)도 같은 경로이며, `cancel`은 preview 전 상태로 되돌리고 항목을 만들지 않습니다(§23.3:
//! 취소된 조작은 기록하지 않음).

use stellar_commands::change::ChangeSet;
use stellar_commands::id::CommandOrigin;
use stellar_commands::lock::lease::{execute_leased_as, Actor, LeaseTable, LeasedExecutionError};
use stellar_commands::selection::{SelectionPolicy, SetSelection, WindowViewState};
use stellar_commands::state::DocumentState;
use stellar_commands::transaction::{AppliedTransaction, CommandTransaction};
use stellar_core_types::clock::MonotonicClock;

use crate::entry::{
    GroupingKey, HistoryEntry, HistoryError, HistoryPayload, HistorySequence, SelectionRestore,
    SequenceAllocator,
};
use crate::grouping::HistoryGroupingPolicy;
use stellar_commands::selection::Selection;

/// 적용 중인 preview transaction과 그 역(gesture 시작 전 상태로 되돌림).
#[derive(Debug, Clone)]
struct AppliedPreview {
    forward: CommandTransaction,
    inverse: CommandTransaction,
}

/// 재생 방향.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Direction {
    Undo,
    Redo,
}

/// undo 한 번의 결과(VII.4.6).
#[derive(Debug, Clone, PartialEq)]
pub struct UndoOutcome {
    /// 되돌린 항목.
    pub entry: HistoryEntry,
    /// 문서 항목이면 역 transaction의 change set, 선택 항목이면 `None`.
    pub changes: Option<ChangeSet>,
}

/// 마지막 항목에 이어 합칠 수 있는 입력 묶음(VII.4.3~).
#[derive(Debug, Clone, Copy)]
struct OpenGroup {
    key: GroupingKey,
    last_nanos: u64,
}

/// 진행 중인 preview 조작.
#[derive(Debug, Clone)]
struct Preview {
    key: GroupingKey,
    applied: Option<AppliedPreview>,
}

/// 창 하나의 history.
#[derive(Debug, Clone, Default)]
pub struct History {
    entries: Vec<HistoryEntry>,
    redo: Vec<HistoryEntry>,
    sequences: SequenceAllocator,
    preview: Option<Preview>,
    policy: HistoryGroupingPolicy,
    open_group: Option<OpenGroup>,
    /// undo·redo 재생 중인지(VII.5.5 reentrancy guard).
    replaying: bool,
    /// 이 sequence 미만 항목은 journal에 기록하지 않습니다(XXV.1.4 기준점 변경 이전 항목).
    journal_floor: u64,
    /// 문서 편집 판정에 쓰는 이 프로젝트의 활성 에이전트 lease(XIX.4.3, ADR-0146 결정 1). 비어 있으면 판정 없이
    /// 실행합니다. 창 세션이 commit 전에 조정자에서 읽어 넣습니다([`History::set_leases`]).
    leases: LeaseTable,
}

impl History {
    /// 빈 history.
    pub fn new() -> History {
        History::default()
    }

    /// grouping 정책을 지정한 빈 history.
    pub fn with_policy(policy: HistoryGroupingPolicy) -> History {
        History {
            policy,
            ..History::default()
        }
    }

    /// journal에서 복원한 stack으로 history를 만듭니다(XXV.1.3). 열린 grouping·preview는 없고, 새 항목은
    /// `next_sequence`부터 이어 할당합니다. sequence 무결성은 journal 디코딩이 이미 확인했습니다.
    pub(crate) fn from_parts(
        policy: HistoryGroupingPolicy,
        undo: Vec<HistoryEntry>,
        redo: Vec<HistoryEntry>,
        next_sequence: u64,
    ) -> History {
        History {
            entries: undo,
            redo,
            sequences: SequenceAllocator::starting_at(next_sequence),
            policy,
            ..History::default()
        }
    }

    /// 다음 문서 편집의 lease 판정 입력을 바꿉니다(XIX.4.3·XIX.4.5, ADR-0146 결정 1). 기록·preview·Undo·Redo가
    /// 모두 이 목록으로 [`execute_leased_as`] 판정을 거칩니다.
    pub fn set_leases(&mut self, leases: LeaseTable) {
        self.leases = leases;
    }

    /// 지금 lease 판정 입력.
    pub fn leases(&self) -> &LeaseTable {
        &self.leases
    }

    /// grouping 정책.
    pub fn policy(&self) -> HistoryGroupingPolicy {
        self.policy
    }

    /// 확정된 항목(오래된 것부터). undo stack입니다.
    pub fn entries(&self) -> &[HistoryEntry] {
        &self.entries
    }

    /// redo stack(다음에 redo할 항목이 마지막).
    pub fn redo_entries(&self) -> &[HistoryEntry] {
        &self.redo
    }

    /// redo 가능한 항목 수.
    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }

    /// 다음 항목에 할당할 sequence 값(journal 기록용, XXV.1.1).
    pub fn next_sequence(&self) -> u64 {
        self.sequences.peek()
    }

    /// journal 기록 하한(XXV.1.4). 이 값 미만 sequence의 항목은 마지막 기준점 변경 이전 항목이라 journal에
    /// 기록하지 않습니다. 기준점 변경이 없었으면 0입니다.
    pub fn journal_floor(&self) -> u64 {
        self.journal_floor
    }

    /// journal에 기록할 undo·redo stack(XXV.1.4). 메모리 history는 그대로 두고, 기준점 변경 이후 항목만
    /// 고릅니다.
    ///
    /// - undo: sequence가 하한 이상인 항목(undo는 sequence 증가 순이라 항상 뒤쪽 연속 구간).
    /// - redo: 다음 redo(맨 위)가 하한 이상일 때만 전부. 맨 위가 하한 미만이면 현재 위치가 기준점 변경
    ///   이전이라 하한 이상 redo 항목도 그 앞 항목 없이는 다시 적용할 수 없으므로 기록하지 않습니다.
    ///
    /// 두 경우 모두 기록한 항목을 전부 undo하면 기준점 변경 직후 상태 또는 현재 상태에 머물러, 이전 기준점의
    /// history와 섞이지 않습니다.
    pub fn journal_stacks(&self) -> (&[HistoryEntry], &[HistoryEntry]) {
        let floor = self.journal_floor;
        let start = self.entries.partition_point(|e| e.sequence.get() < floor);
        let redo = match self.redo.last() {
            Some(next) if next.sequence.get() < floor => &self.redo[..0],
            _ => &self.redo[..],
        };
        (&self.entries[start..], redo)
    }

    /// 기준점 변경(checkout·merge·rebase 등) 뒤 새 journal session을 시작합니다(XXV.1.4). 이후 journal에는
    /// 지금의 다음 sequence 이상 항목만 기록되고, 열린 grouping을 닫아 새 입력이 이전 항목에 합쳐지지
    /// 않게 합니다. 메모리 undo·redo stack은 그대로입니다(§22.5 synthetic command undo). preview·재생
    /// 중에는 완료된 상태가 아니라 거부합니다. 새 하한을 돌려줍니다.
    pub(crate) fn begin_journal_session(&mut self) -> Result<u64, HistoryError> {
        self.check_journal_session()?;
        self.open_group = None;
        self.journal_floor = self.sequences.peek();
        Ok(self.journal_floor)
    }

    /// [`History::begin_journal_session`]을 할 수 있는지(상태는 바꾸지 않음).
    pub(crate) fn check_journal_session(&self) -> Result<(), HistoryError> {
        if self.replaying {
            return Err(HistoryError::Replaying);
        }
        if self.preview.is_some() {
            return Err(HistoryError::PreviewActive);
        }
        Ok(())
    }

    /// 항목 수.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// 비어 있는지.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 문서 transaction을 실행하고 한 항목으로 기록합니다. 실패하면 문서와 history 모두
    /// 실행 전 상태입니다.
    pub fn record_document(
        &mut self,
        doc: &mut DocumentState,
        transaction: &CommandTransaction,
        grouping: Option<GroupingKey>,
    ) -> Result<ChangeSet, HistoryError> {
        if self.replaying {
            return Err(HistoryError::Replaying);
        }
        if self.preview.is_some() {
            return Err(HistoryError::PreviewActive);
        }
        let mut sequences = self.sequences.clone();
        let sequence = sequences.allocate()?;
        let applied = execute(&self.leases, doc, transaction, false)?;
        self.sequences = sequences;
        self.open_group = None;
        // 같은 창에서 새 command가 확정되면 redo 갈래는 폐기됩니다(VII.5.3).
        self.redo.clear();
        self.entries.push(HistoryEntry {
            sequence,
            origin: transaction.origin,
            grouping,
            payload: HistoryPayload::Document {
                forward: transaction.clone(),
                inverse: applied.inverse,
            },
            selection: None,
        });
        Ok(applied.changes)
    }

    /// 이미 적용된 문서 변경을 다시 실행하지 않고 한 항목으로 확정합니다(에이전트 작업 그룹·되돌리기 전용,
    /// `crate::agent`, ADR-0100). 새 항목이 확정되므로 redo 갈래와 열린 grouping을 닫습니다. preview·재생
    /// 중이면 거부하고 아무것도 바꾸지 않습니다.
    pub(crate) fn push_applied_document(
        &mut self,
        origin: CommandOrigin,
        forward: CommandTransaction,
        inverse: CommandTransaction,
    ) -> Result<HistorySequence, HistoryError> {
        if self.replaying {
            return Err(HistoryError::Replaying);
        }
        if self.preview.is_some() {
            return Err(HistoryError::PreviewActive);
        }
        let sequence = self.sequences.allocate()?;
        self.open_group = None;
        self.redo.clear();
        self.entries.push(HistoryEntry {
            sequence,
            origin,
            grouping: None,
            payload: HistoryPayload::Document { forward, inverse },
            selection: None,
        });
        Ok(sequence)
    }

    /// grouping key를 가진 연속 입력을 실행하고, 정책([`HistoryGroupingPolicy`])이 허락하면 마지막
    /// 항목에 합칩니다(VII.4.3~). 합치면 정방향은 뒤에 이어 붙이고 역방향은 앞에 붙여, 항목 하나의
    /// undo가 묶음 전체를 되돌립니다.
    pub fn record_grouped<C: MonotonicClock>(
        &mut self,
        doc: &mut DocumentState,
        transaction: &CommandTransaction,
        key: GroupingKey,
        clock: &C,
    ) -> Result<ChangeSet, HistoryError> {
        if self.replaying {
            return Err(HistoryError::Replaying);
        }
        if self.preview.is_some() {
            return Err(HistoryError::PreviewActive);
        }
        let now = clock.now_nanos();
        let merge = self.open_group.is_some_and(|open| {
            self.policy
                .should_merge(&open.key, open.last_nanos, &key, now)
        }) && self.entries.last().is_some_and(HistoryEntry::is_document);
        if !merge {
            let changes = self.record_document(doc, transaction, Some(key))?;
            self.open_group = Some(OpenGroup {
                key,
                last_nanos: now,
            });
            return Ok(changes);
        }
        let applied = execute(&self.leases, doc, transaction, false)?;
        self.redo.clear();
        if let Some(HistoryEntry {
            grouping,
            payload: HistoryPayload::Document { forward, inverse },
            ..
        }) = self.entries.last_mut()
        {
            forward
                .requests
                .extend(transaction.requests.iter().cloned());
            let mut merged = applied.inverse.requests;
            merged.append(&mut inverse.requests);
            inverse.requests = merged;
            *grouping = Some(key);
        }
        self.open_group = Some(OpenGroup {
            key,
            last_nanos: now,
        });
        Ok(applied.changes)
    }

    /// 선택 변경 event를 view 상태에 적용하고 문서 편집과 **같은 시간순 stack**에 한 항목으로
    /// 기록합니다(VII.4.6). 걸러진 결과가 현재 선택과 같으면 기록하지 않고 `None`입니다.
    pub fn record_selection(
        &mut self,
        view: &mut WindowViewState,
        doc: &DocumentState,
        event: &SetSelection,
        policy: SelectionPolicy,
        origin: CommandOrigin,
    ) -> Result<Option<HistorySequence>, HistoryError> {
        // undo·redo가 복원한 선택에 반응한 재진입 기록은 새 항목을 만들지 않습니다(VII.5.5).
        if self.replaying {
            return Ok(None);
        }
        if self.preview.is_some() {
            return Err(HistoryError::PreviewActive);
        }
        if event.filtered(doc.model(), policy) == *view.selection() {
            return Ok(None);
        }
        let sequence = self.sequences.allocate()?;
        let applied = event.apply(view, doc.model(), policy);
        self.open_group = None;
        self.redo.clear();
        self.entries.push(HistoryEntry {
            sequence,
            origin,
            grouping: None,
            payload: HistoryPayload::Selection {
                forward: applied.forward,
                inverse: applied.inverse,
            },
            selection: None,
        });
        Ok(Some(sequence))
    }

    /// 마지막 항목 하나를 종류와 무관하게 되돌립니다(VII.4.6).
    ///
    /// 문서 항목은 역 transaction을 현재 revision으로 rebase해 실행하고, 그 결과 사라진 node를 선택에서
    /// 정리합니다(system event, 항목 없음). 선택 복원 정보가 있으면 편집 직전 선택을 복원합니다(VII.5.5).
    /// 선택 항목은 이전 선택으로 되돌립니다. 되돌릴 항목이 없으면 `None`, 역 실행이 실패하면 항목을
    /// stack에 그대로 두고 오류를 반환합니다.
    pub fn undo(
        &mut self,
        doc: &mut DocumentState,
        view: &mut WindowViewState,
    ) -> Result<Option<UndoOutcome>, HistoryError> {
        self.undo_with(doc, view, |_, _, _| {})
    }

    /// [`History::undo`]와 같고, 선택을 복원한 직후 `on_selection_restored`를 **reentrancy guard 안에서**
    /// 부릅니다(VII.5.5). UI의 선택 변경 알림을 본뜬 hook으로, 그 안에서 `record_selection`을 불러도 새
    /// 항목이 생기지 않고 문서 기록은 [`HistoryError::Replaying`]으로 거부됩니다.
    pub fn undo_with<F>(
        &mut self,
        doc: &mut DocumentState,
        view: &mut WindowViewState,
        on_selection_restored: F,
    ) -> Result<Option<UndoOutcome>, HistoryError>
    where
        F: FnMut(&mut History, &mut WindowViewState, &DocumentState),
    {
        self.replay(doc, view, Direction::Undo, on_selection_restored)
    }

    /// 마지막으로 되돌린 항목을 다시 적용합니다(VII.5.3). 문서 항목은 정방향을 현재 revision으로
    /// rebase해 실행하고(선택 복원 정보가 있으면 편집 직후 선택 복원), 선택 항목은 정방향 선택을
    /// 적용합니다. 다시 적용할 항목이 없으면 `None`, 실행이 실패하면 항목을 redo stack에 그대로 두고
    /// 오류를 반환합니다.
    pub fn redo(
        &mut self,
        doc: &mut DocumentState,
        view: &mut WindowViewState,
    ) -> Result<Option<UndoOutcome>, HistoryError> {
        self.redo_with(doc, view, |_, _, _| {})
    }

    /// [`History::redo`]와 같고 선택 복원 직후 hook을 reentrancy guard 안에서 부릅니다(VII.5.5).
    pub fn redo_with<F>(
        &mut self,
        doc: &mut DocumentState,
        view: &mut WindowViewState,
        on_selection_restored: F,
    ) -> Result<Option<UndoOutcome>, HistoryError>
    where
        F: FnMut(&mut History, &mut WindowViewState, &DocumentState),
    {
        self.replay(doc, view, Direction::Redo, on_selection_restored)
    }

    /// undo·redo 재생 중인지(VII.5.5).
    pub fn is_replaying(&self) -> bool {
        self.replaying
    }

    /// 마지막 문서 항목의 선택 복원 정보를 기록합니다(창 history 전용). 이미 있으면(병합) 편집 직전
    /// 선택은 처음 값을 유지하고 직후 선택만 갱신합니다.
    pub(crate) fn note_selection(&mut self, before: Selection, after: Selection) {
        if let Some(entry) = self.entries.last_mut() {
            if !entry.is_document() {
                return;
            }
            match &mut entry.selection {
                Some(restore) => restore.after = after,
                None => entry.selection = Some(SelectionRestore { before, after }),
            }
        }
    }

    fn replay<F>(
        &mut self,
        doc: &mut DocumentState,
        view: &mut WindowViewState,
        direction: Direction,
        mut on_selection_restored: F,
    ) -> Result<Option<UndoOutcome>, HistoryError>
    where
        F: FnMut(&mut History, &mut WindowViewState, &DocumentState),
    {
        if self.preview.is_some() {
            return Err(HistoryError::PreviewActive);
        }
        if self.replaying {
            return Err(HistoryError::Replaying);
        }
        let source = match direction {
            Direction::Undo => &mut self.entries,
            Direction::Redo => &mut self.redo,
        };
        let Some(entry) = source.pop() else {
            return Ok(None);
        };
        self.open_group = None;
        let changes = match &entry.payload {
            HistoryPayload::Document { forward, inverse } => {
                let transaction = match direction {
                    Direction::Undo => inverse,
                    Direction::Redo => forward,
                };
                let rebased = transaction.rebased(doc.revision());
                match execute(&self.leases, doc, &rebased, true) {
                    Ok(applied) => {
                        view.prune_removed(&applied.changes);
                        Some(applied.changes)
                    }
                    Err(error) => {
                        match direction {
                            Direction::Undo => self.entries.push(entry),
                            Direction::Redo => self.redo.push(entry),
                        }
                        return Err(error);
                    }
                }
            }
            HistoryPayload::Selection { forward, inverse } => {
                // 기록 당시의 선택 상태를 그대로 복원합니다(숨김 정책 재적용 없음, VII.5.5).
                let event = match direction {
                    Direction::Undo => inverse,
                    Direction::Redo => forward,
                };
                view.restore_selection(&event.selection, doc.model());
                None
            }
        };
        // 선택 복원: 문서 항목의 복원 정보만 적용하며 history에 기록하지 않습니다.
        if let Some(restore) = &entry.selection {
            let selection = match direction {
                Direction::Undo => restore.before.clone(),
                Direction::Redo => restore.after.clone(),
            };
            view.restore_selection(&selection, doc.model());
        }
        self.replaying = true;
        on_selection_restored(self, view, doc);
        self.replaying = false;
        match direction {
            Direction::Undo => self.redo.push(entry.clone()),
            Direction::Redo => self.entries.push(entry.clone()),
        }
        Ok(Some(UndoOutcome { entry, changes }))
    }

    /// preview가 진행 중인지.
    pub fn preview_active(&self) -> bool {
        self.preview.is_some()
    }

    /// preview 조작을 시작합니다(pointer down). 문서는 바뀌지 않습니다.
    pub fn begin_preview(&mut self, key: GroupingKey) -> Result<(), HistoryError> {
        if self.preview.is_some() {
            return Err(HistoryError::PreviewActive);
        }
        self.preview = Some(Preview { key, applied: None });
        Ok(())
    }

    /// pointer gesture(drag·resize·rotate)를 시작합니다(VII.4.2).
    pub fn begin_pointer_gesture(&mut self, gesture: u64) -> Result<(), HistoryError> {
        self.begin_preview(GroupingKey::PointerGesture { gesture })
    }

    /// slider·scrub 조작을 시작합니다(VII.4.5). update·end는 pointer gesture와 같고, 취소는
    /// [`History::cancel_preview`]입니다.
    pub fn begin_scrub(&mut self, control: u64) -> Result<(), HistoryError> {
        self.begin_preview(GroupingKey::Scrub { control })
    }

    /// preview를 취소합니다(VII.4.5): 적용 중인 preview를 되돌려 시작 전 상태로 돌아가고 history
    /// 항목을 만들지 않습니다. 되돌리기가 실패하면 문서는 그대로이고 preview도 유지되어 다시 시도할
    /// 수 있습니다.
    pub fn cancel_preview(&mut self, doc: &mut DocumentState) -> Result<(), HistoryError> {
        let preview = self.preview.as_ref().ok_or(HistoryError::NoPreview)?;
        if let Some(applied) = &preview.applied {
            doc.execute_transaction(&applied.inverse.rebased(doc.revision()))?;
        }
        self.preview = None;
        Ok(())
    }

    /// preview transaction을 교체합니다(pointer move).
    ///
    /// 직전 preview의 역과 새 transaction을 **한 transaction**으로 실행하므로, 실패하면 문서와
    /// preview가 모두 이전 상태로 남습니다. 새 transaction의 base revision은 현재 문서 revision이어야
    /// 합니다.
    pub fn update_preview(
        &mut self,
        doc: &mut DocumentState,
        transaction: &CommandTransaction,
    ) -> Result<ChangeSet, HistoryError> {
        let preview = self.preview.as_mut().ok_or(HistoryError::NoPreview)?;
        if transaction.requests.is_empty() {
            return Err(stellar_commands::transaction::TransactionError {
                index: 0,
                error: stellar_commands::command::CommandError::EmptyTransaction,
            }
            .into());
        }
        let mut combined = CommandTransaction::new(transaction.id, transaction.origin);
        if let Some(previous) = &preview.applied {
            combined
                .requests
                .extend(previous.inverse.rebased(doc.revision()).requests);
        }
        combined
            .requests
            .extend(transaction.requests.iter().cloned());
        let applied = execute(&self.leases, doc, &combined, false)?;
        // 결합 역 transaction의 앞쪽 n개가 새 transaction의 역입니다(역순 실행).
        let mut inverse = applied.inverse;
        inverse.requests.truncate(transaction.requests.len());
        preview.applied = Some(AppliedPreview {
            forward: transaction.clone(),
            inverse,
        });
        Ok(applied.changes)
    }

    /// preview를 끝내고(pointer up) 마지막 preview를 **한 항목**으로 확정합니다. update가 한 번도
    /// 없었으면 기록할 것이 없어 `None`입니다.
    pub fn end_preview(&mut self) -> Result<Option<HistorySequence>, HistoryError> {
        let preview = self.preview.as_ref().ok_or(HistoryError::NoPreview)?;
        let Some(applied) = preview.applied.clone() else {
            self.preview = None;
            return Ok(None);
        };
        let sequence = self.sequences.allocate()?;
        let key = preview.key;
        self.preview = None;
        self.open_group = None;
        self.redo.clear();
        self.entries.push(HistoryEntry {
            sequence,
            origin: applied.forward.origin,
            grouping: Some(key),
            payload: HistoryPayload::Document {
                forward: applied.forward,
                inverse: applied.inverse,
            },
            selection: None,
        });
        Ok(Some(sequence))
    }
}

/// transaction을 lease 판정과 함께 실행합니다. 사용자 출처이거나 `replay`이면 사용자 편집으로 판정합니다
/// (Undo·Redo는 지금 키를 누른 사용자의 편집, ADR-0146 결정 1). 판정 거부는 문서와 revision을 실행 전으로
/// 되돌린 뒤 [`HistoryError::Lease`]입니다.
fn execute(
    leases: &LeaseTable,
    doc: &mut DocumentState,
    transaction: &CommandTransaction,
    replay: bool,
) -> Result<AppliedTransaction, HistoryError> {
    // 기록·preview는 사용자 출처만 판정합니다. 에이전트 출처 편집은 자기 lease로 판정하는 `crate::agent` 경로가
    // 적용하고, 시스템·migration 출처는 판정 대상이 아닙니다(`Actor::of`).
    let actor = if replay || transaction.origin == CommandOrigin::User {
        Some(Actor::User)
    } else {
        None
    };
    execute_leased_as(doc, transaction, leases, actor).map_err(|error| match error {
        LeasedExecutionError::Transaction(error) => HistoryError::Transaction(error),
        other => HistoryError::Lease(other),
    })
}

#[cfg(test)]
pub(crate) mod test_fixtures {
    //! history unit test 공용 fixture.

    use stellar_commands::command::Command;
    use stellar_commands::document::definitions::{
        DocumentDefinition, PageDefinition, ViewDefinition,
    };
    use stellar_commands::document::frame::FramePayload;
    use stellar_commands::document::model::DocumentModel;
    use stellar_commands::document::records::{NodePayload, NodeRecord};
    use stellar_commands::id::{CommandId, CommandOrigin};
    use stellar_commands::state::DocumentState;
    use stellar_commands::transaction::CommandTransaction;
    use stellar_core_types::ids::StableId;
    use stellar_core_types::order_key::OrderKey;

    /// 결정론적 id.
    pub fn sid(n: u64) -> StableId {
        StableId::new_v7(n, 0, n)
    }

    /// Frame 레코드.
    pub fn frame(id: u64, parent: Option<u64>, key: u8) -> NodeRecord {
        NodeRecord {
            id: sid(id),
            parent: parent.map(sid),
            order_key: OrderKey::from_bytes(vec![key]).expect("key"),
            visible: true,
            locked: false,
            display_name: format!("n{id}"),
            payload: NodePayload::Frame(FramePayload::default()),
        }
    }

    /// root(10) 아래 11·12, 11 아래 13.
    pub fn small_state() -> DocumentState {
        let mut definition = DocumentDefinition::new(sid(1), String::new());
        let mut page = PageDefinition::new(sid(2), String::new());
        page.add_view(ViewDefinition::new(sid(3), String::new(), sid(10)))
            .expect("view");
        definition.add_page(page).expect("page");
        let mut model = DocumentModel::new(definition);
        model.insert_node(frame(10, None, 0x10)).expect("root");
        model.insert_node(frame(11, Some(10), 0x10)).expect("11");
        model.insert_node(frame(12, Some(10), 0x20)).expect("12");
        model.insert_node(frame(13, Some(11), 0x10)).expect("13");
        DocumentState::new(model)
    }

    /// 현재 revision 기준 command 하나짜리 사용자 transaction.
    pub fn tx(doc: &DocumentState, id: u64, command: Command) -> CommandTransaction {
        CommandTransaction::new(CommandId::from_stable_id(sid(id)), CommandOrigin::User)
            .with_command(doc.revision(), command)
    }
}

#[cfg(test)]
mod tests {
    use super::test_fixtures::*;
    use super::*;
    use stellar_commands::command::Command;

    mod lease {
        //! 사용자 편집 lease 판정(XIX.4.3, ADR-0146 결정 1).

        use super::*;
        use stellar_commands::id::WindowSessionId;
        use stellar_commands::lock::lease::{
            Lease, LeaseId, LeaseTable, SubtreeLock, ViolationReason,
        };

        fn table(doc: &DocumentState, root: u64) -> LeaseTable {
            let mut table = LeaseTable::new();
            table
                .insert(Lease {
                    id: LeaseId(sid(700)),
                    subtrees: vec![SubtreeLock::capture(doc.model(), sid(root)).unwrap()],
                    externals: Vec::new(),
                })
                .unwrap();
            table
        }

        fn rejected(error: HistoryError) -> ViolationReason {
            match error {
                HistoryError::Lease(LeasedExecutionError::Lease(violation)) => violation.reason,
                other => panic!("lease 거부가 아님: {other:?}"),
            }
        }

        #[test]
        fn record_preview_and_undo_inside_a_lease_are_rejected_without_effect() {
            let mut doc = small_state();
            let mut view = WindowViewState::new(WindowSessionId::from_stable_id(sid(500)));
            let mut history = History::new();
            // lease 전 사용자 편집 하나(13 이름).
            let t = tx(&doc, 900, Command::rename_node(sid(13), "전"));
            history.record_document(&mut doc, &t, None).unwrap();
            history.set_leases(table(&doc, 11));
            let revision = doc.revision();

            // 잠긴 subtree(11 아래 13)의 기록은 거부되고 문서·history가 그대로입니다.
            let t = tx(&doc, 901, Command::rename_node(sid(13), "후"));
            let error = history.record_document(&mut doc, &t, None).unwrap_err();
            assert_eq!(rejected(error), ViolationReason::Leased(LeaseId(sid(700))));
            assert_eq!(doc.revision(), revision);
            assert_eq!(doc.model().record(sid(13)).unwrap().display_name, "전");
            assert_eq!(history.len(), 1);

            // 연속 입력 grouping과 preview도 같은 판정입니다.
            let clock = stellar_core_types::clock::ManualClock::new(0);
            let key = GroupingKey::PointerGesture { gesture: 1 };
            let error = history
                .record_grouped(&mut doc, &t, key, &clock)
                .unwrap_err();
            assert!(matches!(error, HistoryError::Lease(_)));
            history.begin_pointer_gesture(2).unwrap();
            let error = history.update_preview(&mut doc, &t).unwrap_err();
            assert!(matches!(error, HistoryError::Lease(_)));
            history.cancel_preview(&mut doc).unwrap();
            assert_eq!(doc.revision(), revision);

            // lease 밖(12) 편집은 그대로 됩니다.
            let t = tx(&doc, 902, Command::rename_node(sid(12), "밖"));
            history.record_document(&mut doc, &t, None).unwrap();
            assert_eq!(history.len(), 2);

            // Undo는 출처와 관계없이 사용자 편집입니다: 12 되돌리기는 되고, 그다음 13 되돌리기는 거부되며 항목이 남습니다.
            history.undo(&mut doc, &mut view).unwrap();
            let revision = doc.revision();
            let error = history.undo(&mut doc, &mut view).unwrap_err();
            assert!(matches!(error, HistoryError::Lease(_)));
            assert_eq!(doc.revision(), revision);
            assert_eq!(history.len(), 1, "거부된 항목은 undo stack에 남습니다");

            // lease가 풀리면 같은 Undo가 됩니다.
            history.set_leases(LeaseTable::new());
            history.undo(&mut doc, &mut view).unwrap();
            assert_ne!(doc.model().record(sid(13)).unwrap().display_name, "전");
        }
    }
}
