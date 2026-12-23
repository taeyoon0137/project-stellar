//! library cache read lock과 fetch/write lock 분리 (XV.3.6).
//!
//! 여러 Stellar 프로젝트(프로세스)가 같은 공용 cache를 씁니다. lock은 역할별로 나눠, 읽는 쪽이
//! 오래 걸리는 fetch·materialize를 기다리지 않게 합니다. 모두 OS advisory file lock(`flock`)이며
//! lock 파일은 `<cache root>/locks/` 아래에 있고 지우지 않습니다(지우면 다른 프로세스가 옛 inode를
//! 잠그는 경쟁이 생김).
//!
//! | lock | 파일 | 모드 | 잡는 쪽 | 보유 시간 |
//! |---|---|---|---|---|
//! | entry read | `sha256-<hex>.entry.lock` | 공유 | entry를 읽는 프로젝트 | 사용하는 동안 |
//! | entry delete | 같은 파일 | 배타(try) | cache 정리(XV.8) | 삭제 동안 |
//! | fetch | `fetch-<repository key>.lock` | 배타 | mirror `init`·`fetch`(XV.3.2) | fetch 동안 |
//! | index | `index.lock` | 배타 | index·source config read-modify-write | 짧음 |
//!
//! - **read는 fetch/write와 독립**: entry를 여는 쪽은 entry read lock(공유)과 짧은 index lock만
//!   잡습니다. 같은 repository를 다른 프로세스가 fetch하거나 새 entry를 materialize하는 동안에도
//!   이미 공개된 entry를 읽을 수 있습니다(공개된 entry는 immutable, XV.3.3).
//! - **materialize는 entry 단위 배타 lock이 필요 없음**: staging은 프로세스마다 고유하고 공개는
//!   `rename` 한 번이며, 같은 내용이 먼저 공개되면 `ContentHit`으로 처리합니다.
//! - **중첩 금지**: 한 프로세스는 fetch lock을 잡은 채 index lock을 기다리지 않습니다(같은 프로세스의
//!   다른 fd끼리도 `flock`은 충돌하므로 중첩하면 스스로 막힙니다).

use std::fmt;
use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};

use crate::cache_root::LibraryCacheRoot;
use crate::content_hash::{ContentHashText, SHA256_PREFIX};
use crate::mirror::RepositoryKey;

/// cache root 아래 lock 디렉터리 이름.
pub const LOCKS_DIR: &str = "locks";
/// index lock 파일 이름.
pub const INDEX_LOCK_FILE: &str = "index.lock";

/// lock 실패.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheLockError {
    /// `try_*`에서 다른 보유자가 있어 즉시 얻지 못함.
    Busy,
    /// lock 파일 열기·잠금 실패.
    Io {
        /// io 오류 종류.
        kind: std::io::ErrorKind,
    },
}

impl fmt::Display for CacheLockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CacheLockError::Busy => f.write_str("cache lock을 다른 프로세스가 보유 중입니다"),
            CacheLockError::Io { kind } => write!(f, "cache lock 실패: {kind:?}"),
        }
    }
}

impl std::error::Error for CacheLockError {}

/// lock 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheLockKind {
    /// entry read(공유).
    EntryRead,
    /// entry delete(배타).
    EntryDelete,
    /// repository fetch(배타).
    Fetch,
    /// index read-modify-write(배타).
    Index,
}

/// 보유 중인 lock. drop하면 풀립니다(파일을 닫으면 `flock`이 해제됨).
#[derive(Debug)]
pub struct CacheLockGuard {
    file: File,
    kind: CacheLockKind,
}

impl CacheLockGuard {
    /// lock 종류.
    pub fn kind(&self) -> CacheLockKind {
        self.kind
    }
}

impl Drop for CacheLockGuard {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

/// cache lock 디렉터리.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheLocks {
    dir: PathBuf,
}

/// 잠금 방식.
#[derive(Clone, Copy)]
enum Mode {
    Shared,
    Exclusive,
}

impl CacheLocks {
    /// cache root의 lock 디렉터리(`<root>/locks`). 디스크는 잠글 때 만듭니다.
    pub fn new(root: &LibraryCacheRoot) -> CacheLocks {
        CacheLocks {
            dir: root.path().join(LOCKS_DIR),
        }
    }

    /// lock 디렉터리.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// entry lock 파일 경로.
    pub fn entry_lock_path(&self, hash: &ContentHashText) -> PathBuf {
        let hex = hash
            .as_str()
            .strip_prefix(SHA256_PREFIX)
            .unwrap_or(hash.as_str());
        self.dir.join(format!("sha256-{hex}.entry.lock"))
    }

    fn fetch_lock_path(&self, key: &RepositoryKey) -> PathBuf {
        self.dir.join(format!("fetch-{key}.lock"))
    }

    fn open(&self, path: &Path) -> Result<File, CacheLockError> {
        let io = |e: std::io::Error| CacheLockError::Io { kind: e.kind() };
        std::fs::create_dir_all(&self.dir).map_err(io)?;
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(io)
    }

    fn acquire(
        &self,
        path: &Path,
        mode: Mode,
        blocking: bool,
        kind: CacheLockKind,
    ) -> Result<CacheLockGuard, CacheLockError> {
        let file = self.open(path)?;
        let result = match (mode, blocking) {
            (Mode::Shared, true) => file.lock_shared().map_err(TryLockError::Error),
            (Mode::Exclusive, true) => file.lock().map_err(TryLockError::Error),
            (Mode::Shared, false) => file.try_lock_shared(),
            (Mode::Exclusive, false) => file.try_lock(),
        };
        match result {
            Ok(()) => Ok(CacheLockGuard { file, kind }),
            Err(TryLockError::WouldBlock) => Err(CacheLockError::Busy),
            Err(TryLockError::Error(e)) => Err(CacheLockError::Io { kind: e.kind() }),
        }
    }

    /// entry read lock(공유, 삭제 중이면 기다림). 여러 프로세스가 동시에 보유할 수 있습니다.
    pub fn read_entry(&self, hash: &ContentHashText) -> Result<CacheLockGuard, CacheLockError> {
        self.acquire(
            &self.entry_lock_path(hash),
            Mode::Shared,
            true,
            CacheLockKind::EntryRead,
        )
    }

    /// entry read lock을 기다리지 않고 시도합니다(삭제 중이면 `Busy`).
    pub fn try_read_entry(&self, hash: &ContentHashText) -> Result<CacheLockGuard, CacheLockError> {
        self.acquire(
            &self.entry_lock_path(hash),
            Mode::Shared,
            false,
            CacheLockKind::EntryRead,
        )
    }

    /// entry delete lock(배타)을 시도합니다. 읽는 프로세스가 하나라도 있으면 `Busy`입니다.
    pub fn try_delete_entry(
        &self,
        hash: &ContentHashText,
    ) -> Result<CacheLockGuard, CacheLockError> {
        self.acquire(
            &self.entry_lock_path(hash),
            Mode::Exclusive,
            false,
            CacheLockKind::EntryDelete,
        )
    }

    /// repository fetch lock(배타, 기다림).
    pub fn fetch(&self, key: &RepositoryKey) -> Result<CacheLockGuard, CacheLockError> {
        self.acquire(
            &self.fetch_lock_path(key),
            Mode::Exclusive,
            true,
            CacheLockKind::Fetch,
        )
    }

    /// repository fetch lock을 기다리지 않고 시도합니다.
    pub fn try_fetch(&self, key: &RepositoryKey) -> Result<CacheLockGuard, CacheLockError> {
        self.acquire(
            &self.fetch_lock_path(key),
            Mode::Exclusive,
            false,
            CacheLockKind::Fetch,
        )
    }

    /// index lock(배타, 기다림). index·source config read-modify-write 동안만 보유합니다.
    pub fn index(&self) -> Result<CacheLockGuard, CacheLockError> {
        self.acquire(
            &self.dir.join(INDEX_LOCK_FILE),
            Mode::Exclusive,
            true,
            CacheLockKind::Index,
        )
    }

    /// index lock을 기다리지 않고 시도합니다.
    pub fn try_index(&self) -> Result<CacheLockGuard, CacheLockError> {
        self.acquire(
            &self.dir.join(INDEX_LOCK_FILE),
            Mode::Exclusive,
            false,
            CacheLockKind::Index,
        )
    }
}
