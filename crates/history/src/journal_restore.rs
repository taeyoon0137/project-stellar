//! 앱 재실행 후 history 복원과 journal 봉인 (XXV.1.3, 로드맵).
//!
//! [`JournalStore::restore_window`]는 창의 active journal을 읽어 **현재 저장 세대와 journal base가 같을
//! 때만** undo·redo stack과 다음 sequence를 복원합니다. 복원할 수 없는 journal은 지우지 않고 `sealed/`
//! 아래 별도 session 파일로 옮깁니다(봉인). 봉인된 journal은 자동으로 다시 복원하지 않으므로 이후 기록되는
//! history와 섞이지 않습니다.
//!
//! | active journal | 결과 |
//! |---|---|
//! | 없음 | 빈 history([`RestoreOutcome::Fresh`]) |
//! | base == 현재 세대, 편집 가능 | 복원([`RestoreOutcome::Restored`]) |
//! | base ≠ 현재 세대(generation 번호 또는 manifest hash가 다름) | 봉인 [`SealReason::BaseMismatch`] |
//! | 읽기 전용(최소 writer version이 이 writer보다 높음) | 봉인 [`SealReason::ReadOnly`] — 복원 후 이어 기록할 수 없음 |
//! | 읽을 수 없음(형식·버전·손상) | 봉인 [`SealReason::Unreadable`] — 새 reader가 읽을 수 있게 보존 |
//! | 이 앱이 모르는 command(새 codec·registry 밖 종류, ADR-0079) | 봉인 [`SealReason::UnknownCommand`] — 복원만 포기, 문서 원본은 그대로 |
//! | 파일 이름과 창 id가 다름 | 봉인 [`SealReason::WindowMismatch`] |
//!
//! 실행 중 checkout·merge·rebase 등으로 기준점이 바뀌면 복원과 별개로 active journal을 봉인합니다
//! ([`SealReason::BaseChanged`], XXV.1.4 `journal_base_change`).
//!
//! 봉인 파일: `sealed/<window>.<순번 6자리>.<사유>.stlhjnl`. 같은 디렉터리 안 rename이라 내용 bytes가 그대로
//! 보존되고, 프로젝트 내부 정책에서도 guard `.gitignore`(`*`)가 하위 디렉터리를 함께 제외합니다.

use std::path::PathBuf;

use stellar_commands::id::WindowSessionId;
use stellar_core_types::ids::StableId;

use crate::grouping::HistoryGroupingPolicy;
use crate::history::History;
use crate::journal::{HistoryJournal, JournalAccess, JournalBase, JOURNAL_SCHEMA_VERSION};
use crate::journal_base_change::BaseChangeKind;
use crate::journal_store::{JournalStore, JournalStoreError, JOURNAL_EXTENSION};
use crate::window::WindowHistory;

/// 봉인 디렉터리 이름(journal 디렉터리 아래).
pub const SEALED_DIR: &str = "sealed";

/// journal을 봉인한 사유. 파일 이름 token은 저장 계약입니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SealReason {
    /// journal base가 현재 저장 세대와 다릅니다.
    BaseMismatch,
    /// 이 writer가 이어 기록할 수 없습니다(V.8.1 읽기 전용).
    ReadOnly,
    /// 이 reader가 읽을 수 없습니다(형식·버전·손상).
    Unreadable,
    /// 파일 이름과 journal 안 창 id가 다릅니다.
    WindowMismatch,
    /// journal에 이 앱이 모르는 command가 있습니다(새 command codec, ADR-0079).
    UnknownCommand,
    /// 실행 중 기준점이 바뀌었습니다(checkout·merge·rebase 등, XXV.1.4).
    BaseChanged(BaseChangeKind),
}

impl SealReason {
    /// 모든 사유.
    pub const ALL: [SealReason; 13] = [
        SealReason::BaseMismatch,
        SealReason::ReadOnly,
        SealReason::Unreadable,
        SealReason::WindowMismatch,
        SealReason::UnknownCommand,
        SealReason::BaseChanged(BaseChangeKind::Checkout),
        SealReason::BaseChanged(BaseChangeKind::Merge),
        SealReason::BaseChanged(BaseChangeKind::Rebase),
        SealReason::BaseChanged(BaseChangeKind::CherryPick),
        SealReason::BaseChanged(BaseChangeKind::Revert),
        SealReason::BaseChanged(BaseChangeKind::Reset),
        SealReason::BaseChanged(BaseChangeKind::ApplyMailbox),
        SealReason::BaseChanged(BaseChangeKind::Other),
    ];

    /// 파일 이름 token.
    pub fn token(self) -> &'static str {
        match self {
            SealReason::BaseMismatch => "base-mismatch",
            SealReason::ReadOnly => "read-only",
            SealReason::Unreadable => "unreadable",
            SealReason::WindowMismatch => "window-mismatch",
            SealReason::UnknownCommand => "unknown-command",
            SealReason::BaseChanged(kind) => kind.token(),
        }
    }

    /// token에서 사유를 찾습니다.
    pub fn from_token(token: &str) -> Option<SealReason> {
        SealReason::ALL.into_iter().find(|r| r.token() == token)
    }
}

/// 봉인된 journal session 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedJournal {
    /// 파일 경로.
    pub path: PathBuf,
    /// 원래 창.
    pub window: WindowSessionId,
    /// 창별 봉인 순번(1부터).
    pub index: u32,
    /// 봉인 사유.
    pub reason: SealReason,
}

/// 복원 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreOutcome {
    /// active journal이 없어 빈 history입니다.
    Fresh,
    /// 복원했습니다.
    Restored {
        /// undo 항목 수.
        undo: usize,
        /// redo 항목 수.
        redo: usize,
    },
    /// 복원하지 않고 봉인했습니다. history는 비어 있습니다.
    Sealed(SealedJournal),
}

/// 복원한 창 history와 결과.
#[derive(Debug, Clone)]
pub struct RestoredWindow {
    /// 창 history(복원하지 않았으면 빈 history).
    pub history: WindowHistory,
    /// 결과.
    pub outcome: RestoreOutcome,
}

pub(crate) fn parse_sealed_name(name: &str) -> Option<(WindowSessionId, u32, SealReason)> {
    let stem = name.strip_suffix(&format!(".{JOURNAL_EXTENSION}"))?;
    let mut parts = stem.split('.');
    let window = parts.next()?.parse::<StableId>().ok()?;
    let index = parts.next()?;
    let reason = SealReason::from_token(parts.next()?)?;
    if parts.next().is_some() || index.len() != 6 {
        return None;
    }
    Some((
        WindowSessionId::from_stable_id(window),
        index.parse().ok()?,
        reason,
    ))
}

impl JournalStore {
    /// 봉인 디렉터리.
    pub fn sealed_dir(&self) -> PathBuf {
        self.dir().join(SEALED_DIR)
    }

    /// `sealed/` 안에서 봉인 이름 형식인 항목과 일반 파일인지 여부(symlink는 따라가지 않음).
    fn scan_sealed(&self) -> Result<Vec<(SealedJournal, bool)>, JournalStoreError> {
        let entries = match std::fs::read_dir(self.sealed_dir()) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry?;
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if let Some((window, index, reason)) = parse_sealed_name(&name) {
                let is_file = entry.file_type()?.is_file();
                out.push((
                    SealedJournal {
                        path: entry.path(),
                        window,
                        index,
                        reason,
                    },
                    is_file,
                ));
            }
        }
        Ok(out)
    }

    /// 봉인된 journal 목록(창, 순번 순). 이름이 형식과 같아도 일반 파일이 아니면(디렉터리·symlink) 봉인
    /// session이 아니므로 제외합니다(retention도 세거나 지우지 않음).
    pub fn list_sealed(&self) -> Result<Vec<SealedJournal>, JournalStoreError> {
        let mut out: Vec<SealedJournal> = self
            .scan_sealed()?
            .into_iter()
            .filter_map(|(sealed, is_file)| is_file.then_some(sealed))
            .collect();
        out.sort_by_key(|s| (s.window, s.index));
        Ok(out)
    }

    /// 창의 active journal을 봉인 session으로 옮깁니다. active journal이 없으면 `None`입니다. 봉인한 뒤
    /// 봉인 session 경계를 바로 적용합니다(방금 봉인한 session은 유지, XXV.1.5).
    pub fn seal(
        &self,
        window: WindowSessionId,
        reason: SealReason,
    ) -> Result<Option<SealedJournal>, JournalStoreError> {
        let sealed = self.seal_unpruned(window, reason)?;
        if let Some(sealed) = &sealed {
            self.prune_after_seal(&[sealed.path.as_path()]);
        }
        Ok(sealed)
    }

    /// [`JournalStore::seal`]과 같지만 봉인 session 경계를 적용하지 않습니다. 한 호출에서 여러 창을 봉인하는
    /// caller(XXV.1.4)는 끝에 한 번, 그 호출에서 봉인한 session을 모두 지키며 정리합니다.
    pub(crate) fn seal_unpruned(
        &self,
        window: WindowSessionId,
        reason: SealReason,
    ) -> Result<Option<SealedJournal>, JournalStoreError> {
        self.check_untracked()?;
        let active = self.journal_path(window);
        if !active.try_exists()? {
            return Ok(None);
        }
        std::fs::create_dir_all(self.sealed_dir())?;
        // 순번은 봉인 이름 형식인 모든 항목(일반 파일이 아닌 것 포함)을 피해 정합니다(rename 대상 충돌 방지).
        let index = self
            .scan_sealed()?
            .iter()
            .filter(|(s, _)| s.window == window)
            .map(|(s, _)| s.index)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .filter(|i| *i <= 999_999)
            .ok_or(JournalStoreError::Io {
                kind: std::io::ErrorKind::StorageFull,
            })?;
        let path = self.sealed_dir().join(format!(
            "{window}.{index:06}.{}.{JOURNAL_EXTENSION}",
            reason.token()
        ));
        std::fs::rename(&active, &path)?;
        // retention 나이는 봉인 시점부터 셉니다(XXV.1.5). 내용은 바꾸지 않고 수정 시각만 갱신하며, 실패해도
        // 봉인 자체는 끝났으므로 마지막 기록 시각 기준으로 남습니다(더 일찍 정리될 뿐 섞이지 않음).
        let _ = std::fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_modified(std::time::SystemTime::now()));
        Ok(Some(SealedJournal {
            path,
            window,
            index,
            reason,
        }))
    }

    /// 봉인된 journal을 읽습니다(보존 확인·진단용). 읽을 수 없는 사유로 봉인된 파일은 오류일 수 있습니다.
    pub fn read_sealed(&self, sealed: &SealedJournal) -> Result<HistoryJournal, JournalStoreError> {
        Ok(HistoryJournal::decode(&std::fs::read(&sealed.path)?)?)
    }

    /// 앱 재실행 후 창 history를 복원합니다. `current`는 지금 연 문서의 저장 세대(storage current pointer가
    /// 가리키는 세대)입니다. 복원하지 못하면 active journal을 봉인하고 빈 history를 돌려줍니다.
    pub fn restore_window(
        &self,
        window: WindowSessionId,
        current: JournalBase,
        policy: HistoryGroupingPolicy,
    ) -> Result<RestoredWindow, JournalStoreError> {
        let fresh = |outcome| RestoredWindow {
            history: WindowHistory::with_policy(window, policy),
            outcome,
        };
        let bytes = match std::fs::read(self.journal_path(window)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(fresh(RestoreOutcome::Fresh))
            }
            Err(e) => return Err(e.into()),
        };
        let reason = match HistoryJournal::decode(&bytes) {
            Err(error) if error.is_unknown_command() => SealReason::UnknownCommand,
            Err(_) => SealReason::Unreadable,
            Ok(journal) if journal.header.window != window => SealReason::WindowMismatch,
            Ok(journal)
                if journal.header.access(JOURNAL_SCHEMA_VERSION)? != JournalAccess::Editable =>
            {
                SealReason::ReadOnly
            }
            Ok(journal) if journal.header.base != current => SealReason::BaseMismatch,
            Ok(journal) => {
                let outcome = RestoreOutcome::Restored {
                    undo: journal.undo.len(),
                    redo: journal.redo.len(),
                };
                let history =
                    History::from_parts(policy, journal.undo, journal.redo, journal.next_sequence);
                return Ok(RestoredWindow {
                    history: WindowHistory::from_history(window, history),
                    outcome,
                });
            }
        };
        let sealed = self.seal(window, reason)?.ok_or(JournalStoreError::Io {
            kind: std::io::ErrorKind::NotFound,
        })?;
        Ok(fresh(RestoreOutcome::Sealed(sealed)))
    }
}
