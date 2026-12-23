//! resolve 결과 `stellar.lock.yaml` 기록 transaction (XV.4.5).
//!
//! resolve가 성공하면 resolver 결과([`LockDocument`])만으로 canonical lock 텍스트를 만들어 사용
//! 프로젝트 root의 `stellar.lock.yaml`에 기록합니다. 이 기록은 문서 자동 저장(XIII.1, `design/`
//! generation)과 **별도의** project file transaction이며 다음을 지킵니다.
//!
//! - **입력은 resolver 결과뿐**: [`LockDocument`] → [`Lockfile::write_checked`]. 사용자 편집 필드를
//!   받는 경로가 없고, 다시 읽히지 않을 모델·텍스트는 파일을 건드리기 전에 거부합니다(IV.1.7).
//! - **원자적 교체**: 같은 디렉터리 임시 파일 → `fsync` → `rename` → 부모 디렉터리 `fsync`. 실패하면
//!   임시 파일을 지우고 기존 lockfile을 그대로 둡니다.
//! - **변화 없으면 쓰지 않음**: 기존 bytes가 같으면 파일을 다시 쓰지 않습니다(mtime·Git status 불변).
//! - **기존 권한 유지**: 기존 lockfile의 권한 bit를 새 파일에 옮겨 Git mode 변경을 만들지 않습니다.
//! - **symlink는 교체하지 않음**: lockfile이 symlink면 rename이 링크를 일반 파일로 바꿔 Git 항목
//!   종류가 달라지므로 거부합니다.
//! - **자동 commit 없음**: Git을 실행하지 않습니다. 변경은 사용자가 검토·commit합니다.

use std::fmt;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use stellar_dependencies::lock::LockDocument;

use crate::lock::{LockWriteError, Lockfile};

/// 잠금 파일 이름(사용 프로젝트 root 기준).
pub const LOCK_FILE: &str = "stellar.lock.yaml";

/// 기록 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockfileWriteOutcome {
    /// 기존 lockfile과 bytes가 같아 쓰지 않음.
    Unchanged,
    /// 새 lockfile을 원자적으로 기록함.
    Written,
}

/// 기록 실패. 경로 원문은 담지 않습니다(XV.1.4 경로 민감값).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockfileWriteError {
    /// lock 모델·텍스트 생성 실패(파일은 건드리지 않음).
    Encode(LockWriteError),
    /// 기존 lockfile이 symlink라 교체하지 않음.
    SymlinkLockfile,
    /// 파일 시스템 작업 실패(기존 lockfile 유지).
    Io {
        /// 실패한 단계.
        stage: &'static str,
        /// io 오류 종류.
        kind: io::ErrorKind,
    },
}

impl fmt::Display for LockfileWriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LockfileWriteError::Encode(e) => write!(f, "{e}"),
            LockfileWriteError::SymlinkLockfile => {
                f.write_str("stellar.lock.yaml이 symlink라 교체하지 않습니다")
            }
            LockfileWriteError::Io { stage, kind } => {
                write!(f, "stellar.lock.yaml 기록 실패({stage}): {kind:?}")
            }
        }
    }
}

impl std::error::Error for LockfileWriteError {}

fn io_error(stage: &'static str) -> impl Fn(io::Error) -> LockfileWriteError {
    move |e| LockfileWriteError::Io {
        stage,
        kind: e.kind(),
    }
}

/// resolve 결과를 `project_root/stellar.lock.yaml`에 canonical 텍스트로 기록합니다.
pub fn write_resolved_lockfile(
    project_root: &Path,
    document: &LockDocument,
) -> Result<LockfileWriteOutcome, LockfileWriteError> {
    let text = Lockfile::from_document(document.clone())
        .write_checked()
        .map_err(LockfileWriteError::Encode)?;
    let target = project_root.join(LOCK_FILE);

    let existing = match std::fs::symlink_metadata(&target) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(LockfileWriteError::SymlinkLockfile)
        }
        Ok(meta) => Some(meta),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(io_error("stat")(e)),
    };
    if existing.is_some() {
        let current = std::fs::read(&target).map_err(io_error("read"))?;
        if current == text.as_bytes() {
            return Ok(LockfileWriteOutcome::Unchanged);
        }
    }

    let tmp = temp_path(project_root);
    let result = write_and_replace(&tmp, &target, text.as_bytes(), existing.as_ref());
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result?;
    sync_dir(project_root).map_err(io_error("sync-dir"))?;
    Ok(LockfileWriteOutcome::Written)
}

/// 같은 디렉터리의 고유 임시 경로(`.stellar.lock.yaml.tmp-<pid>-<n>`).
fn temp_path(project_root: &Path) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    project_root.join(format!(
        ".{LOCK_FILE}.tmp-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

fn write_and_replace(
    tmp: &Path,
    target: &Path,
    bytes: &[u8],
    existing: Option<&std::fs::Metadata>,
) -> Result<(), LockfileWriteError> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(tmp)
        .map_err(io_error("create-temp"))?;
    file.write_all(bytes).map_err(io_error("write-temp"))?;
    if let Some(meta) = existing {
        file.set_permissions(meta.permissions())
            .map_err(io_error("permissions"))?;
    }
    stellar_core_types::durable::sync(&file).map_err(io_error("sync-temp"))?;
    drop(file);
    std::fs::rename(tmp, target).map_err(io_error("rename"))
}

/// 디렉터리 항목을 디스크에 반영합니다(Unix fsync, Windows는 ADR-0006 보류로 생략).
fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        stellar_core_types::durable::sync(&std::fs::File::open(dir)?)
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        Ok(())
    }
}
