//! 프로젝트 열기 loader (V.4.4).
//!
//! `current pointer → manifest → chunks` 순으로 검증합니다:
//!
//! 1. `design/current`에서 manifest hash를 읽습니다(V.4.3).
//! 2. `design/generations/<algo>-<hex>.starmanifest`를 읽어 bytes 전체 hash가
//!    주소와 일치하는지 확인하고 디코딩·검증합니다(V.4.1/V.4.2).
//! 3. manifest의 project id가 기대값(`stellar.yaml`)과 일치하는지 확인합니다.
//! 4. 모든 chunk pointer의 대상 파일 존재를 확인합니다. chunk **내용** 검증은
//!    읽기 경로(V.2.6)가 수행합니다 — 지연 로딩(V.6.6)과 호환되도록 열기 시점에는
//!    전체 payload를 읽지 않습니다.
//!
//! manifest 파일 읽기·쓰기는 chunk 저장소와 같은 규칙입니다(보안 감사 STOR-1·4,
//! [`crate::chunk::store`] 모듈 문서): 읽기는 symlink를 따르되 정규 파일이고
//! [`MAX_MANIFEST_FILE_BYTES`] 이하일 때만 읽고, 쓰기는 `design`·`design/generations`가 symlink면
//! 거부하며, dedup 검증은 기존 항목을 따라가지 않습니다.

use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use stellar_core_types::ids::StableId;

use crate::chunk::path::ChunkObjectPath;
use crate::fs_guard::{ensure_real_dirs, read_regular_file, DirGuard, FileIdentity, Link, Refusal};
use crate::hash::ContentHash;

use super::current::{read_current_pointer, CurrentPointerError};
use super::manifest::{GenerationManifest, ManifestError};

/// manifest 파일 디렉터리(프로젝트 root 기준) 구성 요소(ADR-0122 cache 위치).
const GENERATIONS_DIR: [&str; 4] = [
    crate::location::CACHE_DIR[0],
    crate::location::CACHE_DIR[1],
    crate::location::CACHE_DIR[2],
    crate::location::GENERATIONS_DIR,
];

/// manifest 파일 확장자.
const MANIFEST_EXTENSION: &str = "starmanifest";

/// generation manifest 파일 하나의 크기 상한(bytes, 보안 감사 STOR-1).
///
/// 제품 예산이 아니라 비신뢰 입력 방어 상한입니다. chunk pointer 하나가 백 bytes 안팎이라 수십만 개
/// 이상의 chunk를 담고, project loader 기본 상한(`DEFAULT_MAX_MANIFEST_BYTES`, XIV.2.7)과 같은
/// 값입니다. 읽기는 이 값을 넘는 파일을 읽지 않고, 쓰기는 이 값을 넘는 manifest를 기록하지 않습니다.
const MAX_MANIFEST_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// manifest content hash의 파일 절대 경로.
///
/// `.stellar/cache/chunks/generations/<algorithm>-<hex64>.starmanifest`. 경로 입력은
/// [`ContentHash`] 타입뿐이라 path traversal이 불가능합니다(V.2.3과 같은 원리).
pub fn manifest_path(root: &Path, hash: &ContentHash) -> PathBuf {
    let mut path = root.to_path_buf();
    for dir in GENERATIONS_DIR {
        path.push(dir);
    }
    path.push(format!(
        "{}-{}.{}",
        hash.algorithm().name(),
        hash.digest_hex(),
        MANIFEST_EXTENSION
    ));
    path
}

/// loader 오류.
#[derive(Debug)]
pub enum LoadError {
    /// current pointer 읽기 실패.
    CurrentPointer(CurrentPointerError),
    /// manifest 파일이 없습니다.
    MissingManifest {
        /// 없는 경로.
        path: PathBuf,
    },
    /// manifest bytes의 hash가 주소와 다릅니다(corruption).
    ManifestHashMismatch {
        /// 기대 hash(주소).
        expected: ContentHash,
        /// 실제 bytes hash.
        found: ContentHash,
    },
    /// manifest 디코딩·검증 실패.
    Manifest(ManifestError),
    /// manifest의 project id가 기대값과 다릅니다.
    WrongProjectId {
        /// 기대 project id (`stellar.yaml`).
        expected: StableId,
        /// manifest에 기록된 id.
        found: StableId,
    },
    /// manifest가 가리키는 chunk 파일이 없습니다.
    MissingChunk {
        /// 없는 chunk의 상대 경로.
        path: ChunkObjectPath,
    },
    /// 파일시스템 I/O 실패.
    Io {
        /// 실패한 경로.
        path: PathBuf,
        /// 원인.
        source: std::io::Error,
    },
    /// 같은 경로의 기존 manifest 파일이 기대 bytes와 다릅니다(불변성 위반).
    CorruptExistingManifest {
        /// 대상 경로.
        path: PathBuf,
    },
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::CurrentPointer(e) => write!(f, "current pointer 오류: {e}"),
            LoadError::MissingManifest { path } => {
                write!(f, "manifest 파일이 없습니다: {}", path.display())
            }
            LoadError::ManifestHashMismatch { expected, found } => {
                write!(f, "manifest hash 불일치: 기대 {expected}, 실제 {found}")
            }
            LoadError::Manifest(e) => write!(f, "manifest 오류: {e}"),
            LoadError::WrongProjectId { expected, found } => {
                write!(f, "project id 불일치: 기대 {expected}, manifest {found}")
            }
            LoadError::MissingChunk { path } => {
                write!(f, "chunk 파일이 없습니다: {path}")
            }
            LoadError::Io { path, source } => {
                write!(f, "I/O 실패 ({}): {source}", path.display())
            }
            LoadError::CorruptExistingManifest { path } => {
                write!(
                    f,
                    "기존 manifest 파일이 기대 내용과 다릅니다(불변성 위반): {}",
                    path.display()
                )
            }
        }
    }
}

impl std::error::Error for LoadError {}

impl From<CurrentPointerError> for LoadError {
    fn from(e: CurrentPointerError) -> LoadError {
        LoadError::CurrentPointer(e)
    }
}

impl From<ManifestError> for LoadError {
    fn from(e: ManifestError) -> LoadError {
        LoadError::Manifest(e)
    }
}

/// manifest를 content-addressed 파일로 기록합니다(immutable, V.2.4와 같은 규칙).
///
/// 같은 hash 파일이 있으면 내용 검증 후 재사용하고, 다르면 불변성 위반 오류를
/// 반환합니다(그 자리가 symlink이거나 정규 파일이 아니어도 같은 오류, 따라가지 않음). 기록은
/// atomic write(V.2.5)를 사용합니다. 저장소 디렉터리가 symlink이거나 manifest가
/// [`MAX_MANIFEST_FILE_BYTES`]를 넘으면 [`LoadError::Io`]입니다(기록하지 않음).
pub fn write_manifest_file(
    root: &Path,
    manifest: &GenerationManifest,
) -> Result<ContentHash, LoadError> {
    write_manifest_file_observed(root, manifest, &mut crate::atomic_file::NoopObserver)
}

/// [`write_manifest_file`]에 atomic write 단계 관찰자를 주입한 버전
/// (fault injection 테스트용, V.5.6).
pub fn write_manifest_file_observed(
    root: &Path,
    manifest: &GenerationManifest,
    observer: &mut dyn crate::atomic_file::WriteObserver,
) -> Result<ContentHash, LoadError> {
    write_manifest_file_limited(root, manifest, observer, MAX_MANIFEST_FILE_BYTES)
}

/// [`write_manifest_file_observed`] 본체. `limit`는 manifest 파일 크기 상한입니다(테스트가 작은
/// 상한을 주는 지점이며, 실제 경로는 [`MAX_MANIFEST_FILE_BYTES`]).
fn write_manifest_file_limited(
    root: &Path,
    manifest: &GenerationManifest,
    observer: &mut dyn crate::atomic_file::WriteObserver,
    limit: u64,
) -> Result<ContentHash, LoadError> {
    let (bytes, hash) = manifest.encode_with_hash()?;
    let path = manifest_path(root, &hash);
    let io_error = |source| LoadError::Io {
        path: path.clone(),
        source,
    };
    let expected_len = bytes.len() as u64;
    if expected_len > limit {
        return Err(io_error(Refusal::TooLarge { limit }.into_io()));
    }
    // manifest 폴더를 symlink를 따르지 않고 확인·생성합니다.
    let dirs = ensure_real_dirs(root, &GENERATIONS_DIR)
        .map_err(|(path, source)| LoadError::Io { path, source })?;
    crate::location::ensure_cache_ignore(root).map_err(io_error)?;
    match FileIdentity::lstat(&path) {
        Ok(_) => {
            return match read_regular_file(&path, expected_len, Link::NoFollow) {
                Ok(existing) if existing == bytes => Ok(hash),
                Ok(_) => Err(LoadError::CorruptExistingManifest { path }),
                // symlink·정규 파일 아님·크기 다름: 불변 manifest 파일이 아닙니다(덮어쓰지 않음).
                Err(e)
                    if matches!(
                        Refusal::of(&e),
                        Some(
                            Refusal::SymlinkFile
                                | Refusal::NotRegularFile
                                | Refusal::TooLarge { .. }
                        )
                    ) =>
                {
                    Err(LoadError::CorruptExistingManifest { path })
                }
                Err(source) => Err(io_error(source)),
            };
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(source) => return Err(io_error(source)),
    }
    let mut guard = DirGuard::new(observer, dirs);
    crate::atomic_file::write_file_atomic_observed(&path, &bytes, &mut guard).map_err(io_error)?;
    Ok(hash)
}

/// hash 주소의 manifest 파일을 읽고 검증(주소 일치 + 디코딩)합니다.
///
/// 파일은 symlink를 따라 읽되(19.3) 정규 파일이어야 하고 [`MAX_MANIFEST_FILE_BYTES`] 이하여야
/// 합니다. 아니면 읽지 않고 [`LoadError::Io`]입니다.
pub fn read_manifest_file(
    root: &Path,
    hash: &ContentHash,
) -> Result<GenerationManifest, LoadError> {
    read_manifest_file_limited(root, hash, MAX_MANIFEST_FILE_BYTES)
}

/// [`read_manifest_file`] 본체. `limit`는 파일 크기 상한입니다(테스트가 작은 상한을 주는 지점).
fn read_manifest_file_limited(
    root: &Path,
    hash: &ContentHash,
    limit: u64,
) -> Result<GenerationManifest, LoadError> {
    let path = manifest_path(root, hash);
    let bytes = match read_regular_file(&path, limit, Link::Follow) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Err(LoadError::MissingManifest { path })
        }
        Err(source) => return Err(LoadError::Io { path, source }),
    };
    let actual = ContentHash::compute(&bytes);
    if actual != *hash {
        return Err(LoadError::ManifestHashMismatch {
            expected: *hash,
            found: actual,
        });
    }
    Ok(GenerationManifest::decode(&bytes)?)
}

/// 열기 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedGeneration {
    /// current manifest의 content hash.
    pub manifest_hash: ContentHash,
    /// 검증된 manifest.
    pub manifest: GenerationManifest,
}

/// hash 주소의 세대 하나를 검증합니다: manifest 읽기·검증 → project id →
/// chunk 존재 확인. loader(V.4.4)와 fallback scanner(V.4.5)가 공유합니다.
pub fn verify_generation(
    root: &Path,
    manifest_hash: &ContentHash,
    expected_project_id: StableId,
) -> Result<LoadedGeneration, LoadError> {
    let manifest = read_manifest_file(root, manifest_hash)?;
    if manifest.project_id != expected_project_id {
        return Err(LoadError::WrongProjectId {
            expected: expected_project_id,
            found: manifest.project_id,
        });
    }
    for pointer in &manifest.chunk_pointers {
        let chunk_path = ChunkObjectPath::for_hash(&pointer.content_hash);
        if !root.join(chunk_path.to_relative_path()).is_file() {
            return Err(LoadError::MissingChunk { path: chunk_path });
        }
    }
    Ok(LoadedGeneration {
        manifest_hash: *manifest_hash,
        manifest,
    })
}

/// current generation을 열고 검증합니다 (V.4.4).
pub fn load_current_generation(
    root: &Path,
    expected_project_id: StableId,
) -> Result<LoadedGeneration, LoadError> {
    // 1. current pointer → 2. manifest → 3. project id → 4. chunk 존재.
    let manifest_hash = read_current_pointer(root)?;
    verify_generation(root, &manifest_hash, expected_project_id)
}
