//! checkout·merge·rebase 등 기준점 변경 시 journal 봉인 (XXV.1.4, 로드맵).
//!
//! 앱이 실행 중일 때 Git 작업(checkout·merge·rebase·cherry-pick·revert·reset·am 등)으로 프로젝트의 저장
//! 기준점이 바뀌면, 그 전 기준점에서 기록한 journal은 새 기준점의 history와 섞이면 안 됩니다.
//! [`JournalStore::seal_for_base_change`]는 두 가지를 함께 합니다.
//!
//! 1. **메모리 창 history에 새 journal session 시작**: 각 열린 창의 journal 하한을 지금의 다음 sequence로
//!    올리고 열린 grouping을 닫습니다([`History::journal_stacks`]). 이후 저장 시점 기록에는 기준점 변경
//!    뒤 항목만 들어갑니다. 메모리 undo·redo stack은 그대로라 같은 실행 세션에서는 기준점 변경을 적용한
//!    synthetic command도 계속 undo할 수 있습니다(기술 아키텍처 §22.5).
//! 2. **active journal 봉인**: 프로젝트 journal 디렉터리의 active journal을 **열려 있지 않은 창 것까지
//!    모두** `sealed/<window>.<순번>.<작업 token>.stlhjnl`로 옮깁니다(bytes 보존, 자동 복원 없음, XXV.1.3과
//!    같은 봉인 경로). 그래서 같은 base로 되돌아와도(A→B→A) 봉인 전 session을 다시 복원하지 않습니다.
//!    봉인 session 경계(XXV.1.5)는 모두 봉인한 뒤 한 번 적용하며, 이 호출에서 봉인한 session은 지우지 않아
//!    결과([`BaseChangeOutcome::sealed`])의 경로가 모두 남습니다.
//!
//! 순서는 1 → 2입니다. 봉인 중 I/O가 실패해도 메모리 session은 이미 나뉘어 이후 기록이 섞이지 않으며,
//! 창 없이 다시 부르면 남은 active journal만 봉인합니다.
//!
//! **호출 시점 계약**: caller(project·runtime)는 Git 작업 뒤 창 문서를 새 기준점 snapshot으로 바꾼 직후
//! 부릅니다(synthetic command로 적용했다면 그 항목을 기록한 뒤). 무엇이 기준점 변경인지(HEAD commit 변경,
//! `RepositoryStatus` 진행 중 작업 XIV.2.2 등)는 git-porcelain을 쓰는 caller가 판정해 [`BaseChangeKind`]로
//! 넘깁니다(history는 git-porcelain에 의존하지 않음). 마지막 저장 시점 뒤의 미저장 메모리 항목은 journal에
//! 기록되지 않았으므로 봉인 session에도 없습니다.

use stellar_commands::id::WindowSessionId;
use stellar_core_types::ids::StableId;

use crate::entry::HistoryError;
use crate::journal_restore::{SealReason, SealedJournal};
use crate::journal_store::{JournalStore, JournalStoreError, JOURNAL_EXTENSION};
use crate::window::WindowHistory;

/// 기준점을 바꾼 작업 종류. 봉인 파일 이름 token은 저장 계약입니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BaseChangeKind {
    /// branch·commit checkout(switch 포함).
    Checkout,
    /// merge(fast-forward 포함).
    Merge,
    /// rebase.
    Rebase,
    /// cherry-pick.
    CherryPick,
    /// revert.
    Revert,
    /// reset(HEAD 이동).
    Reset,
    /// `git am`.
    ApplyMailbox,
    /// 그 밖의 외부 기준점 교체(stash 적용·외부 도구 등).
    Other,
}

impl BaseChangeKind {
    /// 모든 종류.
    pub const ALL: [BaseChangeKind; 8] = [
        BaseChangeKind::Checkout,
        BaseChangeKind::Merge,
        BaseChangeKind::Rebase,
        BaseChangeKind::CherryPick,
        BaseChangeKind::Revert,
        BaseChangeKind::Reset,
        BaseChangeKind::ApplyMailbox,
        BaseChangeKind::Other,
    ];

    /// 봉인 파일 이름 token.
    pub fn token(self) -> &'static str {
        match self {
            BaseChangeKind::Checkout => "checkout",
            BaseChangeKind::Merge => "merge",
            BaseChangeKind::Rebase => "rebase",
            BaseChangeKind::CherryPick => "cherry-pick",
            BaseChangeKind::Revert => "revert",
            BaseChangeKind::Reset => "reset",
            BaseChangeKind::ApplyMailbox => "apply-mailbox",
            BaseChangeKind::Other => "base-changed",
        }
    }
}

/// 기준점 변경 처리 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseChangeOutcome {
    /// 새 journal session을 시작한 창과 그 journal 하한(창 id 순).
    pub sessions: Vec<(WindowSessionId, u64)>,
    /// 봉인한 active journal(창 id 순). 열려 있지 않은 창의 journal도 포함합니다.
    pub sealed: Vec<SealedJournal>,
}

fn session_error(error: HistoryError) -> JournalStoreError {
    match error {
        HistoryError::Replaying => JournalStoreError::Replaying,
        _ => JournalStoreError::PreviewActive,
    }
}

/// active journal 파일 이름(`<window>.stlhjnl`)에서 창 id를 읽습니다. 정확히 같은 형식으로 다시 쓴 이름일
/// 때만 인정합니다(임시 파일·guard·다른 파일 제외).
pub(crate) fn parse_active_name(name: &str) -> Option<WindowSessionId> {
    let stem = name.strip_suffix(&format!(".{JOURNAL_EXTENSION}"))?;
    let window = WindowSessionId::from_stable_id(stem.parse::<StableId>().ok()?);
    (format!("{window}.{JOURNAL_EXTENSION}") == name).then_some(window)
}

impl JournalStore {
    /// active journal이 있는 창 목록(창 id 순). 임시 파일·guard·봉인 디렉터리·형식이 아닌 이름은 제외합니다.
    pub fn list_active(&self) -> Result<Vec<WindowSessionId>, JournalStoreError> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(self.dir())? {
            let entry = entry?;
            if !entry.file_type()?.is_file() {
                continue;
            }
            if let Some(window) = entry.file_name().to_str().and_then(parse_active_name) {
                out.push(window);
            }
        }
        out.sort();
        Ok(out)
    }

    /// 기준점 변경(checkout·merge·rebase 등) 뒤 history 혼합을 막습니다(모듈 설명 참고): 열린 창마다 새
    /// journal session을 시작하고, active journal을 모두 `kind` 사유로 봉인합니다.
    ///
    /// preview·undo 재생 중인 창이 하나라도 있으면 아무것도 바꾸지 않고 거부합니다(caller가 preview를
    /// 취소한 뒤 다시 부름). Git 추적 금지 검사도 먼저 합니다.
    pub fn seal_for_base_change<'a, I>(
        &self,
        kind: BaseChangeKind,
        windows: I,
    ) -> Result<BaseChangeOutcome, JournalStoreError>
    where
        I: IntoIterator<Item = &'a mut WindowHistory>,
    {
        let mut windows: Vec<&'a mut WindowHistory> = windows.into_iter().collect();
        self.check_untracked()?;
        for window in &windows {
            window
                .history()
                .check_journal_session()
                .map_err(session_error)?;
        }
        let mut sessions = Vec::with_capacity(windows.len());
        for window in &mut windows {
            let floor = window
                .history_mut()
                .begin_journal_session()
                .map_err(session_error)?;
            sessions.push((window.window(), floor));
        }
        sessions.sort();
        let mut sealed = Vec::new();
        let result = self.list_active().and_then(|active| {
            for window in active {
                if let Some(journal) = self.seal_unpruned(window, SealReason::BaseChanged(kind))? {
                    sealed.push(journal);
                }
            }
            Ok(())
        });
        // 봉인 session 경계는 끝에 한 번 적용하고 이 호출에서 봉인한 session은 모두 지킵니다(창마다 정리하면
        // 뒤 창의 봉인이 앞 창의 봉인을 지울 수 있음). 중간에 실패해도 이미 봉인한 것까지 정리합니다.
        if !sealed.is_empty() {
            let keep: Vec<&std::path::Path> = sealed.iter().map(|s| s.path.as_path()).collect();
            self.prune_after_seal(&keep);
        }
        result?;
        Ok(BaseChangeOutcome { sessions, sealed })
    }
}
