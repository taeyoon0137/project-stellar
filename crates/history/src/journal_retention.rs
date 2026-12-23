//! journal retention 크기·나이 정책과 compaction (XXV.1.5, 로드맵).
//!
//! history journal 디렉터리가 끝없이 커지지 않도록 세 경계를 둡니다([`JournalRetention`]).
//!
//! - **journal 하나**: 기록할 때마다(`JournalStore::write`) 항목 수·bytes 상한을 넘으면 현재 위치에서 가장 먼
//!   항목부터 버립니다([`HistoryJournal::encode_bounded`]). 남은 항목은 현재 위치 앞뒤로 연속이라 그대로
//!   undo·redo할 수 있습니다. 메모리 history는 줄이지 않습니다(세션 안 undo는 그대로). 이미 있는 active
//!   journal도 정리 때 두 상한 중 하나라도 넘으면 같은 규칙으로 다시 기록합니다(느슨한 정책으로 기록된
//!   journal 포함, 항목 수는 항목을 디코딩하지 않고 길이 프리픽스로 셈).
//! - **나이**: 봉인 session은 봉인 시각(파일 수정 시각, 봉인 때 갱신)부터 `max_sealed_age`, 열려 있지 않은
//!   창의 active journal은 마지막 기록부터 `max_active_age`가 지나면 지웁니다. 크래시로 남은 임시 파일은
//!   `temp_grace`가 지나면 지웁니다.
//! - **개수·전체 bytes**: 봉인 session 수가 `max_sealed_sessions`, 디렉터리 journal bytes 합(active +
//!   봉인)이 `max_total_bytes`를 넘으면 가장 오래된 봉인 session부터, 그다음 열려 있지 않은 창의 가장
//!   오래된 active journal을 지웁니다. **열린 창의 active journal은 지우지 않습니다**(그 창의 다음 저장
//!   시점 기록을 덮어쓰지 않기 위함). 그래서 정리 뒤 전체 bytes는 `max(max_total_bytes, 열린 창 수 ×
//!   max_journal_bytes)` 이하입니다.
//!
//! 정리 시점: [`JournalStore::apply_retention`]을 프로젝트를 열 때(그리고 caller가 원할 때) 부릅니다. 봉인
//! 경로(XXV.1.3·XXV.1.4)는 봉인 호출마다 봉인 session 경계를 바로 적용합니다. 그 호출에서 봉인한 session은
//! 모두 유지합니다(XXV.1.4가 한 번에 여러 창을 봉인해도 서로 지우지 않음, best-effort). journal 디렉터리의
//! 다른 파일(guard `.gitignore`, 사용자가 둔 파일, 이름이 형식과 같아도 일반 파일이 아닌 디렉터리·symlink)은
//! 세지도 지우지도 않습니다. 나이는 파일 수정 시각(wall clock)으로 재며, 미래 시각은 나이 0으로 봅니다.
//!
//! 기본값은 잠정치입니다. 실제 사용 데이터·디스크 사용량 측정으로 조정합니다.

use std::collections::BTreeSet;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use stellar_commands::id::WindowSessionId;

use crate::journal::{
    HistoryJournal, JournalAccess, JournalCompaction, JOURNAL_EMPTY_LEN, JOURNAL_SCHEMA_VERSION,
};
use crate::journal_restore::SealedJournal;
use crate::journal_store::{JournalStore, JournalStoreError, TEMP_MARKER};

/// 하루.
pub const DAY: Duration = Duration::from_secs(86_400);
/// 기본 journal 하나 상한 bytes(32 MiB).
pub const DEFAULT_MAX_JOURNAL_BYTES: u64 = 32 << 20;
/// 기본 journal 하나 항목 상한.
pub const DEFAULT_MAX_JOURNAL_ENTRIES: usize = 10_000;
/// 기본 디렉터리 전체 상한 bytes(256 MiB).
pub const DEFAULT_MAX_TOTAL_BYTES: u64 = 256 << 20;
/// 기본 봉인 session 수 상한.
pub const DEFAULT_MAX_SEALED_SESSIONS: usize = 64;

/// journal retention 정책.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalRetention {
    /// journal 하나의 최대 bytes. 넘으면 기록 시 compaction합니다.
    pub max_journal_bytes: u64,
    /// journal 하나의 최대 항목 수(undo + redo).
    pub max_journal_entries: usize,
    /// 디렉터리 journal bytes 합(active + 봉인)의 상한.
    pub max_total_bytes: u64,
    /// 봉인 session 수 상한.
    pub max_sealed_sessions: usize,
    /// 봉인 session 최대 나이(봉인 시각부터).
    pub max_sealed_age: Duration,
    /// 열려 있지 않은 창 active journal의 최대 나이(마지막 기록부터).
    pub max_active_age: Duration,
    /// 남은 임시 파일을 지우기 전 유예(다른 기록이 진행 중일 수 있음).
    pub temp_grace: Duration,
}

impl Default for JournalRetention {
    fn default() -> JournalRetention {
        JournalRetention {
            max_journal_bytes: DEFAULT_MAX_JOURNAL_BYTES,
            max_journal_entries: DEFAULT_MAX_JOURNAL_ENTRIES,
            max_total_bytes: DEFAULT_MAX_TOTAL_BYTES,
            max_sealed_sessions: DEFAULT_MAX_SEALED_SESSIONS,
            max_sealed_age: 30 * DAY,
            max_active_age: 90 * DAY,
            temp_grace: Duration::from_secs(3_600),
        }
    }
}

impl JournalRetention {
    /// 정책 값이 서로 맞는지 확인합니다.
    pub fn validate(&self) -> Result<(), JournalStoreError> {
        let invalid = |reason| Err(JournalStoreError::InvalidRetention { reason });
        if self.max_journal_bytes < JOURNAL_EMPTY_LEN as u64 {
            return invalid("journal 하나 상한이 빈 journal 길이보다 작습니다");
        }
        if self.max_total_bytes < self.max_journal_bytes {
            return invalid("전체 상한이 journal 하나 상한보다 작습니다");
        }
        Ok(())
    }
}

/// 정리 결과.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RetentionReport {
    /// 지운 임시 파일 수.
    pub removed_temp: usize,
    /// 지운 active journal의 창(창 id 순).
    pub removed_active: Vec<WindowSessionId>,
    /// 지운 봉인 session(창, 순번 순).
    pub removed_sealed: Vec<SealedJournal>,
    /// compaction한 active journal(창 id 순).
    pub compacted: Vec<(WindowSessionId, JournalCompaction)>,
    /// 정리 뒤 journal bytes 합(active + 봉인).
    pub total_bytes: u64,
    /// 정리 뒤 봉인 session 수.
    pub sealed_sessions: usize,
    /// 정리 뒤 모든 경계 안인지. 열린 창 journal만으로 전체 상한을 넘으면 `false`입니다.
    pub within_budget: bool,
}

#[derive(Debug, Clone, Copy)]
struct FileInfo {
    len: u64,
    modified: SystemTime,
}

fn file_info(path: &Path, now: SystemTime) -> Result<FileInfo, JournalStoreError> {
    let metadata = std::fs::metadata(path)?;
    Ok(FileInfo {
        len: metadata.len(),
        // 수정 시각을 줄 수 없는 파일시스템은 지금(나이 0)으로 봅니다.
        modified: metadata.modified().unwrap_or(now),
    })
}

fn age(now: SystemTime, modified: SystemTime) -> Duration {
    now.duration_since(modified).unwrap_or(Duration::ZERO)
}

/// active journal이 항목 상한 `max_entries`를 넘는지. 길이 `len`으로 넘을 수 없으면(항목마다 길이 프리픽스
/// 4 bytes) 파일을 열지 않고, 아니면 항목 수만 셉니다. 이 형식으로 셀 수 없으면 `false`(그대로 둠)입니다.
fn exceeds_entry_cap(path: &Path, len: u64, max_entries: usize) -> Result<bool, JournalStoreError> {
    let min_len_over_cap = (max_entries as u64)
        .saturating_add(1)
        .saturating_mul(4)
        .saturating_add(JOURNAL_EMPTY_LEN as u64);
    if len < min_len_over_cap {
        return Ok(false);
    }
    let mut reader = BufReader::new(std::fs::File::open(path)?);
    Ok(HistoryJournal::read_entry_counts(&mut reader)?
        .is_some_and(|(undo, redo)| undo.saturating_add(redo) > max_entries))
}

/// 파일을 지웁니다. 이미 없으면 성공입니다.
fn remove_file(path: &Path) -> Result<(), JournalStoreError> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// 봉인 session 정리 결과(내부).
struct SealedPrune {
    removed: Vec<SealedJournal>,
    remaining: usize,
    remaining_bytes: u64,
}

impl JournalStore {
    /// `dir` 안에서 `temp_grace`보다 오래된 journal 임시 파일(`.<name>.tmp-…`)을 지웁니다.
    fn remove_stale_temp(&self, dir: &Path, now: SystemTime) -> Result<usize, JournalStoreError> {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(e.into()),
        };
        let mut removed = 0;
        for entry in entries {
            let entry = entry?;
            let is_temp = entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with('.') && name.contains(TEMP_MARKER));
            if !is_temp || !entry.file_type()?.is_file() {
                continue;
            }
            let path = entry.path();
            if age(now, file_info(&path, now)?.modified) > self.retention().temp_grace {
                remove_file(&path)?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// active journal bytes 합.
    fn active_bytes(&self) -> Result<u64, JournalStoreError> {
        let mut total = 0;
        for window in self.list_active()? {
            total += std::fs::metadata(self.journal_path(window))?.len();
        }
        Ok(total)
    }

    /// 봉인 session에 나이·개수·전체 bytes 경계를 적용합니다. `keep`(방금 봉인한 파일들)은 지우지 않고,
    /// `other_bytes`는 전체 bytes 상한 계산에 더할 active journal bytes입니다.
    fn prune_sealed(
        &self,
        now: SystemTime,
        keep: &[&Path],
        other_bytes: u64,
    ) -> Result<SealedPrune, JournalStoreError> {
        let retention = self.retention().clone();
        let mut removed = Vec::new();
        let mut sealed = Vec::new();
        for journal in self.list_sealed()? {
            let info = file_info(&journal.path, now)?;
            let kept = keep.contains(&journal.path.as_path());
            if !kept && age(now, info.modified) > retention.max_sealed_age {
                remove_file(&journal.path)?;
                removed.push(journal);
            } else {
                sealed.push((journal, info, kept));
            }
        }
        // 가장 오래된 것부터(같은 시각이면 창·순번 순).
        sealed.sort_by(|(a, ai, _), (b, bi, _)| {
            (ai.modified, a.window, a.index).cmp(&(bi.modified, b.window, b.index))
        });
        let mut bytes: u64 = sealed.iter().map(|(_, info, _)| info.len).sum();
        while sealed.len() > retention.max_sealed_sessions
            || other_bytes + bytes > retention.max_total_bytes
        {
            let Some(pos) = sealed.iter().position(|(_, _, kept)| !kept) else {
                break;
            };
            let (journal, info, _) = sealed.remove(pos);
            remove_file(&journal.path)?;
            bytes -= info.len;
            removed.push(journal);
        }
        Ok(SealedPrune {
            removed,
            remaining: sealed.len(),
            remaining_bytes: bytes,
        })
    }

    /// 봉인 직후 봉인 session 경계를 적용합니다(방금 봉인한 `keep`은 모두 유지). 실패해도 봉인은 끝났으므로
    /// 무시하고, 다음 [`JournalStore::apply_retention`]이 다시 정리합니다.
    pub(crate) fn prune_after_seal(&self, keep: &[&Path]) {
        let _ = self
            .active_bytes()
            .and_then(|active| self.prune_sealed(SystemTime::now(), keep, active));
    }

    /// 상한을 넘는 active journal을 다시 기록해 줄입니다. 읽을 수 없거나 이 writer가 이어 기록할 수 없으면
    /// 그대로 둡니다(복원 때 봉인됨, XXV.1.3). compaction은 새 기록이 아니므로 나이 기준인 수정 시각을
    /// `modified`(원래 값)로 되돌립니다(best-effort).
    fn compact_active(
        &self,
        window: WindowSessionId,
        modified: SystemTime,
    ) -> Result<Option<JournalCompaction>, JournalStoreError> {
        let Ok(Some(journal)) = self.read(window) else {
            return Ok(None);
        };
        if journal.header.access(JOURNAL_SCHEMA_VERSION) != Ok(JournalAccess::Editable) {
            return Ok(None);
        }
        let (path, compaction) = self.write_reporting(&journal)?;
        let _ = std::fs::File::options()
            .write(true)
            .open(path)
            .and_then(|file| file.set_modified(modified));
        Ok(Some(compaction))
    }

    /// retention 정책을 적용합니다(모듈 설명 참고). `now`는 현재 wall clock, `open_windows`는 지금 열려 있는
    /// 창입니다(그 active journal은 지우지 않음). journal 기록과 같은 thread에서 부릅니다.
    pub fn apply_retention(
        &self,
        now: SystemTime,
        open_windows: &[WindowSessionId],
    ) -> Result<RetentionReport, JournalStoreError> {
        self.check_untracked()?;
        let retention = self.retention().clone();
        let open: BTreeSet<WindowSessionId> = open_windows.iter().copied().collect();
        let mut report = RetentionReport::default();
        for dir in [self.dir().to_path_buf(), self.sealed_dir()] {
            report.removed_temp += self.remove_stale_temp(&dir, now)?;
        }

        // active: 나이 초과(열린 창 제외) 삭제, 상한 초과 compaction.
        let mut active: Vec<(WindowSessionId, PathBuf, FileInfo)> = Vec::new();
        for window in self.list_active()? {
            let path = self.journal_path(window);
            let mut info = file_info(&path, now)?;
            if !open.contains(&window) && age(now, info.modified) > retention.max_active_age {
                remove_file(&path)?;
                report.removed_active.push(window);
                continue;
            }
            if info.len > retention.max_journal_bytes
                || exceeds_entry_cap(&path, info.len, retention.max_journal_entries)?
            {
                if let Some(compaction) = self.compact_active(window, info.modified)? {
                    report.compacted.push((window, compaction));
                    info = file_info(&path, now)?;
                }
            }
            active.push((window, path, info));
        }
        let mut active_bytes: u64 = active.iter().map(|(_, _, info)| info.len).sum();

        // 봉인 session: 나이·개수·전체 bytes.
        let pruned = self.prune_sealed(now, &[], active_bytes)?;
        report.removed_sealed = pruned.removed;

        // 그래도 넘치면 열려 있지 않은 창의 가장 오래된 active journal부터.
        active.sort_by_key(|(window, _, info)| (info.modified, *window));
        while active_bytes + pruned.remaining_bytes > retention.max_total_bytes {
            let Some(pos) = active
                .iter()
                .position(|(window, _, _)| !open.contains(window))
            else {
                break;
            };
            let (window, path, info) = active.remove(pos);
            remove_file(&path)?;
            active_bytes -= info.len;
            report.removed_active.push(window);
        }

        report.removed_active.sort();
        report
            .removed_sealed
            .sort_by_key(|journal| (journal.window, journal.index));
        report.total_bytes = active_bytes + pruned.remaining_bytes;
        report.sealed_sessions = pruned.remaining;
        report.within_budget = report.total_bytes <= retention.max_total_bytes
            && pruned.remaining <= retention.max_sealed_sessions;
        Ok(report)
    }
}
