//! Stellar 자신의 저장이 만든 파일 event 식별 (XIII.2.4).
//!
//! 저장(V.5)은 chunk·manifest 파일을 쓰고 마지막에 `design/current`를 새 manifest hash로 바꿉니다.
//! 파일 감시기는 이 변화도 똑같이 보고하므로, 그대로 외부 변경으로 처리하면 "저장 → 감시 event →
//! reload → …" 고리가 생깁니다. 이를 막기 위해:
//!
//! - [`OwnSaveLedger`]: 이 session이 pointer 전환까지 성공한 저장의 (generation, manifest hash)를
//!   최근 [`OWN_SAVE_HISTORY`]개 기록합니다. 가장 최근 기록([`OwnSaveLedger::latest`])이 창의
//!   현재 saved generation입니다.
//! - [`CurrentPointerTracker`]: 감시 event가 current pointer를 바꿨을 수 있으면
//!   ([`may_change_current_pointer`]) 디스크의 pointer를 다시 읽어 마지막으로 본 값과 비교하고,
//!   새 hash가 **가장 최근 자기 저장**이면 [`PointerObservation::OwnSave`], 아니면
//!   [`PointerObservation::External`]로 판정합니다.
//!
//! 판정은 파일 이름·시각이 아니라 content-addressed manifest hash(ADR-0004)로 하므로, 다른 프로세스가
//! 창의 현재 saved generation과 같은 hash의 manifest를 만들었다면 내용이 같아 다시 읽을 필요도
//! 없습니다. 반대로 외부 도구(git checkout·reset·stash 등)가 pointer를 이 session이 **예전에**
//! 저장한 generation으로 되돌리면, 디스크는 창의 현재 saved generation과 다르므로 외부 변경입니다
//! (예전 자기 저장 기록은 자기 저장 판정에 쓰지 않음).

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};

use stellar_storage::generation::current::{
    current_pointer_path, read_current_pointer, CurrentPointerError,
};
use stellar_storage::hash::ContentHash;
use stellar_storage::save::commit::SavedGenerationState;

use super::event::{FileWatchEvent, WatchPath, WatchRootId};

/// 기억하는 최근 자기 저장 수.
pub const OWN_SAVE_HISTORY: usize = 64;

/// 이 session이 기록한 저장 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnSave {
    /// generation number.
    pub generation: u64,
    /// manifest content hash(current pointer에 기록된 값).
    pub manifest_hash: ContentHash,
}

/// 최근 자기 저장 기록.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnSaveLedger {
    recent: VecDeque<OwnSave>,
}

impl OwnSaveLedger {
    /// 빈 기록.
    pub fn new() -> OwnSaveLedger {
        OwnSaveLedger::default()
    }

    /// pointer 전환에 성공한 저장을 기록합니다. 이 기록이 가장 최근 자기 저장이 되며, 오래된
    /// 기록부터 버립니다.
    ///
    /// 같은 manifest hash가 이미 있으면 그 기록을 가장 최근으로 옮깁니다(같은 hash로 다시 전환한
    /// 저장도 현재 saved generation입니다). 처음 기록한 generation 번호는 유지합니다.
    pub fn record(&mut self, generation: u64, manifest_hash: ContentHash) {
        let save = match self
            .recent
            .iter()
            .position(|save| save.manifest_hash == manifest_hash)
            .and_then(|index| self.recent.remove(index))
        {
            Some(existing) => existing,
            None => OwnSave {
                generation,
                manifest_hash,
            },
        };
        if self.recent.len() == OWN_SAVE_HISTORY {
            self.recent.pop_front();
        }
        self.recent.push_back(save);
    }

    /// 저장 commit(V.5.4) 뒤의 in-memory saved generation을 기록합니다.
    ///
    /// 창의 in-memory saved generation이 바뀔 때마다(자기 저장 commit, 외부 generation reload 반영)
    /// 호출해 [`OwnSaveLedger::latest`]가 창의 현재 saved generation을 가리키게 합니다.
    pub fn record_saved(&mut self, state: &SavedGenerationState) {
        if let Some((generation, hash)) = state.saved() {
            self.record(generation, hash);
        }
    }

    /// manifest hash가 최근 기록(가장 최근이 아니어도) 중 자기 저장인지 찾습니다.
    ///
    /// pointer 판정에는 쓰지 않습니다. 예전 자기 저장으로 되돌아간 pointer는 외부 변경이기 때문입니다
    /// ([`OwnSaveLedger::latest`] 참고).
    pub fn find(&self, manifest_hash: &ContentHash) -> Option<OwnSave> {
        self.recent
            .iter()
            .find(|save| save.manifest_hash == *manifest_hash)
            .copied()
    }

    /// 가장 최근 자기 저장(창의 현재 saved generation). 기록이 없으면 `None`.
    pub fn latest(&self) -> Option<OwnSave> {
        self.recent.back().copied()
    }

    /// 기록 수.
    pub fn len(&self) -> usize {
        self.recent.len()
    }

    /// 기록이 없는지.
    pub fn is_empty(&self) -> bool {
        self.recent.is_empty()
    }
}

/// current pointer 관찰 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PointerObservation {
    /// 마지막으로 본 값과 같음(다시 읽을 필요 없음).
    Unchanged,
    /// 이 session의 가장 최근 저장이 만든 값.
    OwnSave(OwnSave),
    /// 다른 writer(외부 에디터·Git·다른 창 등)가 만든 새 값. 이 session이 예전에 저장한
    /// generation으로 되돌아간 값도 포함합니다.
    External {
        /// 새 manifest hash.
        manifest_hash: ContentHash,
    },
    /// pointer 파일이 없어짐.
    Missing,
    /// pointer 파일 형식이 잘못됨(손상 또는 기록 도중).
    Invalid {
        /// 원인.
        message: String,
    },
    /// pointer 파일을 읽지 못함.
    Unreadable {
        /// io 오류 종류.
        kind: io::ErrorKind,
    },
}

/// current pointer의 마지막 관찰 값을 추적합니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentPointerTracker {
    root: PathBuf,
    last_seen: Option<ContentHash>,
}

impl CurrentPointerTracker {
    /// 프로젝트 root와 열 때 읽은 pointer 값으로 만듭니다.
    pub fn new(root: &Path, initial: Option<ContentHash>) -> CurrentPointerTracker {
        CurrentPointerTracker {
            root: root.to_path_buf(),
            last_seen: initial,
        }
    }

    /// 마지막으로 본 pointer 값.
    pub fn last_seen(&self) -> Option<ContentHash> {
        self.last_seen
    }

    /// 디스크의 pointer를 다시 읽어 판정합니다. 새 값이면 마지막 관찰 값을 갱신합니다.
    ///
    /// 새 값이 ledger의 **가장 최근** 자기 저장일 때만 [`PointerObservation::OwnSave`]입니다. 예전
    /// 자기 저장 hash로 되돌아간 값은 창이 보여 주는 generation과 다르므로
    /// [`PointerObservation::External`]입니다.
    pub fn observe(&mut self, ledger: &OwnSaveLedger) -> PointerObservation {
        match read_current_pointer(&self.root) {
            Ok(hash) if self.last_seen == Some(hash) => PointerObservation::Unchanged,
            Ok(hash) => {
                self.last_seen = Some(hash);
                match ledger.latest() {
                    Some(save) if save.manifest_hash == hash => PointerObservation::OwnSave(save),
                    _ => PointerObservation::External {
                        manifest_hash: hash,
                    },
                }
            }
            Err(CurrentPointerError::Missing { .. }) if self.last_seen.is_none() => {
                PointerObservation::Unchanged
            }
            Err(CurrentPointerError::Missing { .. }) => {
                self.last_seen = None;
                PointerObservation::Missing
            }
            Err(CurrentPointerError::InvalidFormat { message }) => {
                PointerObservation::Invalid { message }
            }
            Err(CurrentPointerError::Io { source, .. }) => PointerObservation::Unreadable {
                kind: source.kind(),
            },
        }
    }
}

/// 프로젝트 root 기준 current pointer 경로(`design/current`).
pub fn current_pointer_watch_path() -> WatchPath {
    let relative = current_pointer_path(Path::new(""))
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    // storage의 고정 상수 경로라 규칙 위반이 없지만, 만약 실패하면 root 자신으로 대신합니다.
    WatchPath::new(WatchRootId::PROJECT, relative)
        .unwrap_or_else(|_| WatchPath::root_of(WatchRootId::PROJECT))
}

/// event가 current pointer를 바꿨을 수 있는지. 넘침은 알 수 없으므로 `true`입니다.
pub fn may_change_current_pointer(event: &FileWatchEvent) -> bool {
    let pointer = current_pointer_watch_path();
    match event {
        FileWatchEvent::Overflow(_) => true,
        other => other
            .paths()
            .iter()
            .any(|path| pointer.starts_with(path) || **path == pointer),
    }
}
