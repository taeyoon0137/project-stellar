//! 외부 변경 event coalescing (XIII.2.5).
//!
//! 저장 한 번은 chunk·manifest·임시 파일·current pointer 등 여러 파일 event를 만듭니다. 이 event들을
//! 하나씩 처리하지 않고 **조용한 구간**(마지막 event 뒤 `quiet_window_nanos`)이 지날 때까지 모은 뒤,
//! root manifest의 **current pointer 변화 단위**로 하나의 [`ExternalChange`]로 바꿉니다.
//!
//! - 저장소 영역(`design/` — chunk·manifest·임시 파일) event만으로는 reload하지 않습니다. 그 영역의
//!   변화는 current pointer가 외부의 새 generation을 가리킬 때만 [`ExternalChange::Generation`] 하나로
//!   나옵니다(자기 저장은 XIII.2.4로 제외).
//! - 새 generation은 manifest와 모든 chunk가 갖춰졌을 때만(V.4.4 검증 통과) 내보냅니다. pointer가
//!   먼저 바뀌고 chunk가 아직 없으면 다음 event를 기다립니다(완성된 snapshot 단위 전환, 기술 아키텍처
//!   22.5). 손상된 generation은 [`ExternalChange::InvalidGeneration`]입니다.
//! - 저장소 밖 파일(`stellar.yaml`, 에셋, 외부 symlink target)의 변화는 조용한 구간마다
//!   [`ExternalChange::Files`] 하나로 묶습니다.
//! - 시간은 단조 nanoseconds로 주입합니다(`MonotonicClock`·`ManualClock`과 같은 단위).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use stellar_core_types::ids::StableId;
use stellar_storage::generation::loader::{verify_generation, LoadError};
use stellar_storage::hash::ContentHash;

use super::event::{FileWatchEvent, WatchPath, WatchRootId};
use super::own_save::{
    current_pointer_watch_path, may_change_current_pointer, CurrentPointerTracker, OwnSaveLedger,
    PointerObservation,
};

/// coalescing 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExternalChange {
    /// 외부 writer가 만든 새 정상 generation(조용한 구간 하나에 하나).
    Generation {
        /// 새 manifest hash.
        manifest_hash: ContentHash,
        /// generation number.
        generation: u64,
        /// 이 변화에 묶인 저장소 영역 경로(정렬, 중복 제거).
        paths: Vec<WatchPath>,
    },
    /// current pointer가 가리키는 generation이 손상됨(자동 reload 금지).
    InvalidGeneration {
        /// manifest hash.
        manifest_hash: ContentHash,
        /// 검증 실패 사유.
        reason: String,
    },
    /// current pointer를 읽을 수 없음(없음·형식 오류·I/O).
    PointerUnavailable(PointerObservation),
    /// 저장소 밖 파일 변화(정렬, 중복 제거).
    Files {
        /// 바뀐 경로.
        paths: Vec<WatchPath>,
    },
}

/// event를 모아 current pointer 변화 단위로 묶는 coalescer.
#[derive(Debug, Clone)]
pub struct ChangeCoalescer {
    root: PathBuf,
    project_id: StableId,
    quiet_window_nanos: u64,
    tracker: CurrentPointerTracker,
    storage_dir: WatchPath,
    pending_storage: BTreeSet<WatchPath>,
    pending_files: BTreeSet<WatchPath>,
    pointer_dirty: bool,
    /// pointer는 바뀌었지만 chunk·manifest가 아직 갖춰지지 않은 외부 generation.
    awaiting: Option<ContentHash>,
    last_event_at: Option<u64>,
}

impl ChangeCoalescer {
    /// 프로젝트 root, project id, 열 때 읽은 current pointer, 조용한 구간 길이로 만듭니다.
    pub fn new(
        root: &Path,
        project_id: StableId,
        initial_pointer: Option<ContentHash>,
        quiet_window_nanos: u64,
    ) -> ChangeCoalescer {
        let pointer = current_pointer_watch_path();
        let storage_dir = parent_of(&pointer);
        ChangeCoalescer {
            root: root.to_path_buf(),
            project_id,
            quiet_window_nanos,
            tracker: CurrentPointerTracker::new(root, initial_pointer),
            storage_dir,
            pending_storage: BTreeSet::new(),
            pending_files: BTreeSet::new(),
            pointer_dirty: false,
            awaiting: None,
            last_event_at: None,
        }
    }

    /// 마지막으로 확인한 current pointer.
    pub fn current_pointer(&self) -> Option<ContentHash> {
        self.tracker.last_seen()
    }

    /// 아직 묶지 않은 event가 있는지.
    pub fn has_pending(&self) -> bool {
        self.last_event_at.is_some() || self.awaiting.is_some()
    }

    /// 감시 event를 받습니다(`now`는 단조 nanoseconds).
    pub fn push(&mut self, events: &[FileWatchEvent], now: u64) {
        if events.is_empty() {
            return;
        }
        for event in events {
            if may_change_current_pointer(event) {
                self.pointer_dirty = true;
            }
            for path in event.paths() {
                if self.is_storage_path(path) {
                    self.pending_storage.insert(path.clone());
                } else {
                    self.pending_files.insert(path.clone());
                }
            }
        }
        self.last_event_at = Some(now);
    }

    /// 조용한 구간이 지났으면 모은 event를 [`ExternalChange`]로 바꿉니다.
    pub fn poll(&mut self, now: u64, ledger: &OwnSaveLedger) -> Vec<ExternalChange> {
        let Some(last) = self.last_event_at else {
            return Vec::new();
        };
        if now.saturating_sub(last) < self.quiet_window_nanos {
            return Vec::new();
        }
        self.last_event_at = None;
        let mut out = Vec::new();
        if self.pointer_dirty || self.awaiting.is_some() {
            self.pointer_dirty = false;
            self.settle_pointer(ledger, &mut out);
        }
        if self.awaiting.is_none() {
            // 기다리는 generation이 없으면 저장소 영역 event는 여기서 끝납니다.
            self.pending_storage.clear();
        }
        if !self.pending_files.is_empty() {
            out.push(ExternalChange::Files {
                paths: std::mem::take(&mut self.pending_files)
                    .into_iter()
                    .collect(),
            });
        }
        out
    }

    /// 조용한 구간을 기다리지 않고 current pointer를 지금 다시 확인합니다(넘침 rescan, XIII.2.6).
    ///
    /// 모아 둔 저장소 영역 경로는 결과에 포함하고, 저장소 밖 파일 event는 그대로 남겨 다음
    /// [`ChangeCoalescer::poll`]에 맡깁니다.
    pub fn rescan_pointer(&mut self, ledger: &OwnSaveLedger) -> Vec<ExternalChange> {
        let mut out = Vec::new();
        self.pointer_dirty = false;
        self.settle_pointer(ledger, &mut out);
        if self.awaiting.is_none() {
            self.pending_storage.clear();
        }
        if self.pending_files.is_empty() && self.awaiting.is_none() {
            self.last_event_at = None;
        }
        out
    }

    /// current pointer를 확인하고 외부의 완성된 generation이면 하나로 내보냅니다.
    fn settle_pointer(&mut self, ledger: &OwnSaveLedger, out: &mut Vec<ExternalChange>) {
        let candidate = match self.tracker.observe(ledger) {
            PointerObservation::External { manifest_hash } => Some(manifest_hash),
            PointerObservation::Unchanged => self.awaiting,
            PointerObservation::OwnSave(_) => None,
            other => {
                self.awaiting = None;
                out.push(ExternalChange::PointerUnavailable(other));
                return;
            }
        };
        let Some(manifest_hash) = candidate else {
            self.awaiting = None;
            return;
        };
        match verify_generation(&self.root, &manifest_hash, self.project_id) {
            Ok(loaded) => {
                self.awaiting = None;
                out.push(ExternalChange::Generation {
                    manifest_hash,
                    generation: loaded.manifest.generation,
                    paths: std::mem::take(&mut self.pending_storage)
                        .into_iter()
                        .collect(),
                });
            }
            // 아직 기록 중일 수 있음: 다음 event 뒤 다시 확인합니다.
            Err(LoadError::MissingManifest { .. } | LoadError::MissingChunk { .. }) => {
                self.awaiting = Some(manifest_hash);
            }
            Err(error) => {
                self.awaiting = None;
                out.push(ExternalChange::InvalidGeneration {
                    manifest_hash,
                    reason: error.to_string(),
                });
            }
        }
    }

    /// 저장소 영역(`design/`) 경로인지.
    fn is_storage_path(&self, path: &WatchPath) -> bool {
        path.root() == WatchRootId::PROJECT
            && path.starts_with(&self.storage_dir)
            && !path.is_root()
    }
}

/// 경로의 부모(root 자신이면 그대로).
fn parent_of(path: &WatchPath) -> WatchPath {
    match path.relative().rsplit_once('/') {
        Some((parent, _)) => {
            WatchPath::new(path.root(), parent).unwrap_or_else(|_| WatchPath::root_of(path.root()))
        }
        None => WatchPath::root_of(path.root()),
    }
}
