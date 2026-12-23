//! current generation pointer 파일 (V.4.3).
//!
//! current pointer 파일(`.stellar/cache/chunks/current`, [`crate::location`])에는 **manifest content hash 하나만** 기록합니다
//! (ADR-0004 문자열 + LF, 총 72바이트). 전환은 temp write 후 atomic replace
//! (V.2.5)로만 수행하므로 어떤 시점에 읽어도 이전 hash 또는 새 hash 중
//! 하나만 보입니다 — partial 상태가 노출되지 않습니다.
//!
//! # 비신뢰 프로젝트 폴더 (보안 감사 STOR-1·4)
//!
//! - 읽기는 symlink를 따르되(기술 아키텍처 19.3) 연 handle이 **정규 파일**이고 72 bytes 이하일 때만
//!   읽습니다. `/dev/zero`·FIFO·거대한 파일을 가리키는 current pointer가 메모리를 끝없이
//!   쓰거나 열기를 멈추게 하지 못합니다(crate 내부 `fs_guard`).
//! - 쓰기는 cache 폴더 구성 요소(`.stellar`·`cache`·`chunks`)가 symlink면 따라가지 않고 거부합니다(프로젝트
//!   밖에 쓰지 않음). 없으면 한 단계씩 만들고, temp 생성·rename 직전에 같은 디렉터리인지 다시 확인합니다.

use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::atomic_file::{write_file_atomic_observed, NoopObserver, WriteObserver};
use crate::fs_guard::{ensure_real_dirs, read_regular_file, DirGuard, Link, Refusal};
use crate::hash::ContentHash;

/// current pointer 파일 크기(bytes): ADR-0004 hash 문자열(`sha256:` + hex 64자 = 71자) + LF.
///
/// 읽기 상한으로도 씁니다. 새 hash 알고리즘은 새 ADR로만 추가하므로(ADR-0004) 그때 함께 바꿉니다.
const CURRENT_POINTER_FILE_BYTES: u64 = 72;

/// current pointer 파일 절대 경로.
pub fn current_pointer_path(root: &Path) -> PathBuf {
    crate::location::cache_dir(root).join(crate::location::CURRENT_FILE)
}

/// current pointer 오류.
#[derive(Debug)]
pub enum CurrentPointerError {
    /// current pointer 파일이 없습니다(아직 저장된 세대 없음).
    Missing {
        /// 없는 경로.
        path: PathBuf,
    },
    /// 파일 내용이 `hash 문자열 + LF` 형식이 아닙니다.
    InvalidFormat {
        /// 원인 설명.
        message: String,
    },
    /// 파일시스템 I/O 실패.
    Io {
        /// 실패한 경로.
        path: PathBuf,
        /// 원인.
        source: std::io::Error,
    },
}

impl fmt::Display for CurrentPointerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CurrentPointerError::Missing { path } => {
                write!(f, "current pointer 파일이 없습니다: {}", path.display())
            }
            CurrentPointerError::InvalidFormat { message } => {
                write!(f, "current pointer 형식이 잘못되었습니다: {message}")
            }
            CurrentPointerError::Io { path, source } => {
                write!(f, "I/O 실패 ({}): {source}", path.display())
            }
        }
    }
}

impl std::error::Error for CurrentPointerError {}

/// current pointer를 atomic replace로 기록합니다.
pub fn write_current_pointer(root: &Path, hash: &ContentHash) -> Result<(), CurrentPointerError> {
    write_current_pointer_observed(root, hash, &mut NoopObserver)
}

/// [`write_current_pointer`]에 쓰기 단계 관찰자를 주입한 버전(fault injection 테스트용).
pub fn write_current_pointer_observed(
    root: &Path,
    hash: &ContentHash,
    observer: &mut dyn WriteObserver,
) -> Result<(), CurrentPointerError> {
    let path = current_pointer_path(root);
    // cache 폴더를 symlink를 따르지 않고 확인·생성합니다(`create_dir_all`은 symlink를 통과함).
    let dirs = ensure_real_dirs(root, &crate::location::CACHE_DIR)
        .map_err(|(path, source)| CurrentPointerError::Io { path, source })?;
    crate::location::ensure_cache_ignore(root).map_err(|source| CurrentPointerError::Io {
        path: root.join(".stellar/cache/.gitignore"),
        source,
    })?;
    let content = format!("{hash}\n");
    let mut guard = DirGuard::new(observer, dirs);
    write_file_atomic_observed(&path, content.as_bytes(), &mut guard).map_err(|source| {
        CurrentPointerError::Io {
            path: path.clone(),
            source,
        }
    })
}

/// current pointer를 읽습니다. 내용은 정확히 `hash 문자열 + LF`여야 합니다.
///
/// 정규 파일이 아니면(FIFO·장치·디렉터리) 읽지 않고 [`CurrentPointerError::Io`], 72 bytes를 넘으면
/// 읽지 않고 [`CurrentPointerError::InvalidFormat`]입니다.
pub fn read_current_pointer(root: &Path) -> Result<ContentHash, CurrentPointerError> {
    let path = current_pointer_path(root);
    let bytes = match read_regular_file(&path, CURRENT_POINTER_FILE_BYTES, Link::Follow) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Err(CurrentPointerError::Missing { path })
        }
        Err(e) if matches!(Refusal::of(&e), Some(Refusal::TooLarge { .. })) => {
            return Err(CurrentPointerError::InvalidFormat {
                message: format!("{CURRENT_POINTER_FILE_BYTES} bytes(hash 문자열 + LF)를 넘습니다"),
            })
        }
        Err(source) => return Err(CurrentPointerError::Io { path, source }),
    };
    // UTF-8이 아니면 이전(`read_to_string`)과 같이 InvalidData I/O 오류입니다.
    let content = String::from_utf8(bytes).map_err(|_| CurrentPointerError::Io {
        path: path.clone(),
        source: std::io::Error::new(ErrorKind::InvalidData, "UTF-8이 아닙니다"),
    })?;
    let Some(line) = content.strip_suffix('\n') else {
        return Err(CurrentPointerError::InvalidFormat {
            message: "마지막 LF가 없습니다".to_string(),
        });
    };
    if line.contains('\n') {
        return Err(CurrentPointerError::InvalidFormat {
            message: "hash 하나만 있어야 합니다(여러 줄 발견)".to_string(),
        });
    }
    line.parse()
        .map_err(
            |e: crate::hash::ParseContentHashError| CurrentPointerError::InvalidFormat {
                message: e.to_string(),
            },
        )
}
