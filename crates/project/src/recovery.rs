//! 복구 스냅샷 저장소 인터페이스 (V.9.1).
//!
//! 복구 스냅샷은 **프로젝트 저장소 밖** OS 사용자 앱 데이터 영역에 둡니다.
//! 키는 [`ProjectIdentity`](IV.2.3) + [`WindowSessionId`]입니다.
//!
//! 경로 정책(개인정보): 디렉터리·파일 이름에 프로젝트 이름이나 경로 텍스트를
//! 노출하지 않습니다. 프로젝트 식별 디렉터리는 identity의 canonical 인코딩에
//! 대한 content hash로, 스냅샷 파일 이름은 window session UUID로만 만듭니다.

use std::fmt;
use std::path::{Path, PathBuf};

use stellar_core_types::ids::WindowSessionId;
use stellar_storage::atomic_file::write_file_atomic;
use stellar_storage::canonical::encode::CanonicalEncoder;
use stellar_storage::hash::ContentHash;

use crate::identity::ProjectIdentity;

/// 스냅샷 파일 확장자.
const SNAPSHOT_EXTENSION: &str = "starrecovery";
/// 폐기 표식 확장자. 지우려던 스냅샷 bytes의 hash를 담습니다(XIII.8.7, ADR-0120 결정 2).
const DISCARDED_EXTENSION: &str = "discarded";

/// 복구 스냅샷 저장소 오류.
#[derive(Debug)]
pub enum RecoveryStoreError {
    /// 파일 I/O 실패.
    Io {
        /// 대상 경로.
        path: PathBuf,
        /// 원인.
        source: std::io::Error,
    },
}

impl fmt::Display for RecoveryStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RecoveryStoreError::Io { path, source } => {
                write!(f, "복구 저장소 I/O 실패({}): {source}", path.display())
            }
        }
    }
}

impl std::error::Error for RecoveryStoreError {}

/// OS 앱 데이터 영역의 복구 스냅샷 저장소.
///
/// `base_dir`(플랫폼 셸이 주입하는 앱 데이터 경로) 아래
/// `recovery/<identity-hash>/<window-session-uuid>.starrecovery` 구조를
/// 사용합니다. payload 형식은 V.9.2에서 정의합니다.
#[derive(Debug, Clone)]
pub struct RecoverySnapshotStore {
    base_dir: PathBuf,
}

impl RecoverySnapshotStore {
    /// 앱 데이터 영역 경로로 저장소를 만듭니다. 디스크는 건드리지 않습니다.
    pub fn new(app_data_dir: &Path) -> RecoverySnapshotStore {
        RecoverySnapshotStore {
            base_dir: app_data_dir.to_path_buf(),
        }
    }

    /// identity를 텍스트 노출 없는 디렉터리 이름으로 변환합니다.
    ///
    /// project StableId(16바이트) + canonical target 경로 bytes를 canonical
    /// 인코딩해 content hash를 취합니다 — 같은 프로젝트(동일 target)의 다른
    /// symlink 경로도 같은 디렉터리로 모입니다.
    fn identity_dir_name(identity: &ProjectIdentity) -> String {
        let mut enc = CanonicalEncoder::new();
        enc.put_fixed_raw(&identity.project_id().to_bytes());
        enc.put_bytes(identity.canonical_target().as_os_str().as_encoded_bytes())
            .expect("경로 길이는 u32 범위");
        let hash = ContentHash::compute(enc.bytes());
        format!("{}-{}", hash.algorithm().name(), hash.digest_hex())
    }

    /// 한 프로젝트의 스냅샷 디렉터리.
    pub fn project_dir(&self, identity: &ProjectIdentity) -> PathBuf {
        self.base_dir
            .join("recovery")
            .join(RecoverySnapshotStore::identity_dir_name(identity))
    }

    /// 한 (프로젝트, 창 세션)의 스냅샷 파일 경로.
    pub fn snapshot_path(
        &self,
        identity: &ProjectIdentity,
        window_session: WindowSessionId,
    ) -> PathBuf {
        self.project_dir(identity)
            .join(format!("{window_session}.{SNAPSHOT_EXTENSION}"))
    }

    /// 한 (프로젝트, 창 세션)의 폐기 표식 경로. 내용은 폐기한 스냅샷 bytes의 content hash 문자열입니다.
    pub fn discarded_marker_path(
        &self,
        identity: &ProjectIdentity,
        window_session: WindowSessionId,
    ) -> PathBuf {
        self.project_dir(identity)
            .join(format!("{window_session}.{DISCARDED_EXTENSION}"))
    }

    /// 스냅샷 bytes를 atomic write로 기록합니다(V.2.5 정책).
    pub fn write_snapshot(
        &self,
        identity: &ProjectIdentity,
        window_session: WindowSessionId,
        payload: &[u8],
    ) -> Result<(), RecoveryStoreError> {
        let path = self.snapshot_path(identity, window_session);
        let parent = path.parent().expect("스냅샷 경로는 항상 부모가 있음");
        std::fs::create_dir_all(parent).map_err(|source| RecoveryStoreError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
        write_file_atomic(&path, payload).map_err(|source| RecoveryStoreError::Io {
            path: path.clone(),
            source,
        })
    }

    /// 스냅샷 bytes를 읽습니다. 없으면 `Ok(None)`.
    pub fn read_snapshot(
        &self,
        identity: &ProjectIdentity,
        window_session: WindowSessionId,
    ) -> Result<Option<Vec<u8>>, RecoveryStoreError> {
        let path = self.snapshot_path(identity, window_session);
        match std::fs::read(&path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(source) => Err(RecoveryStoreError::Io { path, source }),
        }
    }

    /// 한 프로젝트의 스냅샷 세션 목록.
    pub fn list_sessions(
        &self,
        identity: &ProjectIdentity,
    ) -> Result<Vec<String>, RecoveryStoreError> {
        let dir = self.project_dir(identity);
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(source) => return Err(RecoveryStoreError::Io { path: dir, source }),
        };
        let mut sessions: Vec<String> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_str()?.to_string();
                name.strip_suffix(&format!(".{SNAPSHOT_EXTENSION}"))
                    .map(str::to_string)
            })
            .collect();
        sessions.sort_unstable();
        Ok(sessions)
    }

    /// 한 프로젝트의 스냅샷 세션 목록을 최근에 기록한 것부터 돌려줍니다(XIII.8.3 "최신 snapshot").
    ///
    /// 순서는 스냅샷 파일 수정 시각 내림차순이고, 시각이 같거나 읽을 수 없으면 세션 이름 내림차순입니다.
    /// 수정 시각을 읽지 못한 파일은 가장 오래된 것으로 봅니다. 창 세션 UUID 순서는 창을 연 순서일 뿐
    /// 마지막 기록 순서가 아니므로 이름만으로 정렬하지 않습니다.
    pub fn list_sessions_newest_first(
        &self,
        identity: &ProjectIdentity,
    ) -> Result<Vec<String>, RecoveryStoreError> {
        let mut sessions: Vec<(Option<std::time::SystemTime>, String)> = self
            .list_sessions(identity)?
            .into_iter()
            .map(|name| {
                let path = self
                    .project_dir(identity)
                    .join(format!("{name}.{SNAPSHOT_EXTENSION}"));
                let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
                (modified, name)
            })
            .collect();
        sessions.sort_unstable_by(|a, b| b.cmp(a));
        Ok(sessions.into_iter().map(|(_, name)| name).collect())
    }

    /// 스냅샷 파일의 마지막 수정 시각. 없거나 읽을 수 없으면 `None`.
    pub fn snapshot_modified(
        &self,
        identity: &ProjectIdentity,
        window_session: WindowSessionId,
    ) -> Option<std::time::SystemTime> {
        std::fs::metadata(self.snapshot_path(identity, window_session))
            .and_then(|m| m.modified())
            .ok()
    }

    /// 스냅샷을 삭제합니다. 없으면 아무 일도 하지 않습니다.
    pub fn remove_snapshot(
        &self,
        identity: &ProjectIdentity,
        window_session: WindowSessionId,
    ) -> Result<(), RecoveryStoreError> {
        let path = self.snapshot_path(identity, window_session);
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(RecoveryStoreError::Io { path, source }),
        }
    }
}
