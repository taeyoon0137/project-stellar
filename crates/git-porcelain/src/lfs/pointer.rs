//! LFS pointer만 있고 object가 없는 asset 진단 (XIII.7.5).
//!
//! Git LFS가 smudge하지 못한 파일(object를 받지 않았거나 LFS가 없음)은 작업 트리에 실제 내용 대신 LFS
//! pointer 텍스트가 남습니다. Stellar는 이 상태를 일반 "파일 없음"과 다른 진단으로 구분해, 문서는 열되
//! 누락 asset으로 표시할 수 있게 합니다(아키텍처 29.2).
//!
//! pointer 형식(Git LFS spec v1): `version <url>` 줄이 먼저 오고, 그 뒤 key가 사전순인 `key SP value LF`
//! 줄들(`ext-*`, `oid sha256:<64 hex>`, `size <10진수>`)이 옵니다. 마지막은 LF로 끝나며 전체는
//! [`MAX_POINTER_SIZE`] byte 미만입니다. 형식이 하나라도 다르면 pointer가 아닙니다(일반 파일로 판정).
//!
//! 로컬 LFS 저장소에 object가 있는지는 확인하지 않습니다. Stellar가 LFS 저장 경로를 추측하지 않으며,
//! 작업 트리에 pointer만 있으면 어느 경우든 asset 내용을 쓸 수 없기 때문입니다(`git lfs pull`
//! 또는 `git lfs checkout`으로 해결).

use std::path::Path;

use crate::decode::GitPath;
use crate::snapshot::working_tree::{checked_local_path, read_regular_no_follow};

/// pointer 파일 최대 크기(이 값 이상이면 pointer가 아님).
pub const MAX_POINTER_SIZE: u64 = 1024;

/// 허용 version URL(현행·구 이름).
const VERSIONS: [&[u8]; 2] = [
    b"https://git-lfs.github.com/spec/v1",
    b"https://hawser.github.com/spec/v1",
];

/// 해석한 LFS pointer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LfsPointer {
    /// object ID(`sha256:` 뒤 소문자 16진수 64자).
    pub oid: String,
    /// 실제 content 크기(byte).
    pub size: u64,
}

fn valid_key(key: &[u8]) -> bool {
    !key.is_empty()
        && key
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'.' || *b == b'-')
}

/// 바이트가 LFS pointer이면 해석합니다(엄격: 형식이 하나라도 다르면 `None`).
pub fn parse_lfs_pointer(bytes: &[u8]) -> Option<LfsPointer> {
    if bytes.len() as u64 >= MAX_POINTER_SIZE {
        return None;
    }
    let body = bytes.strip_suffix(b"\n")?;
    let mut lines = body.split(|b| *b == b'\n');
    let version = lines.next()?.strip_prefix(b"version ")?;
    if !VERSIONS.contains(&version) {
        return None;
    }
    let mut previous: Option<&[u8]> = None;
    let (mut oid, mut size) = (None, None);
    for line in lines {
        let space = line.iter().position(|b| *b == b' ')?;
        let (key, value) = (&line[..space], &line[space + 1..]);
        if !valid_key(key) || value.is_empty() || value.contains(&b'\r') {
            return None;
        }
        // version 뒤 key는 엄격한 사전순이며 중복 없음.
        if previous.is_some_and(|p| p >= key) {
            return None;
        }
        previous = Some(key);
        match key {
            b"oid" => {
                let hex = value.strip_prefix(b"sha256:")?;
                if hex.len() != 64
                    || !hex
                        .iter()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
                {
                    return None;
                }
                oid = Some(String::from_utf8(hex.to_vec()).ok()?);
            }
            b"size" => {
                if !value.iter().all(u8::is_ascii_digit) || (value.len() > 1 && value[0] == b'0') {
                    return None;
                }
                size = Some(std::str::from_utf8(value).ok()?.parse().ok()?);
            }
            other if other.starts_with(b"ext-") => {}
            _ => return None,
        }
    }
    Some(LfsPointer {
        oid: oid?,
        size: size?,
    })
}

/// asset 파일 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetFileState {
    /// 실제 내용이 있음.
    Present {
        /// 파일 크기.
        len: u64,
    },
    /// 파일이 없음(일반 missing file).
    Missing,
    /// LFS pointer만 있고 object 내용이 없음.
    LfsObjectMissing {
        /// 작업 트리에 남은 pointer.
        pointer: LfsPointer,
    },
    /// 읽을 수 없음(일반 파일이 아님·상위 symlink·권한 등).
    Unreadable {
        /// io 오류 종류.
        kind: std::io::ErrorKind,
    },
}

impl AssetFileState {
    /// 일반 missing file 진단 코드.
    pub const MISSING_CODE: &'static str = "asset-file-missing";
    /// missing LFS object 진단 코드(일반 missing과 다름).
    pub const LFS_OBJECT_MISSING_CODE: &'static str = "asset-lfs-object-missing";
    /// 읽기 실패 진단 코드.
    pub const UNREADABLE_CODE: &'static str = "asset-file-unreadable";

    /// 진단 코드(정상이면 `None`).
    pub fn diagnostic_code(&self) -> Option<&'static str> {
        match self {
            AssetFileState::Present { .. } => None,
            AssetFileState::Missing => Some(Self::MISSING_CODE),
            AssetFileState::LfsObjectMissing { .. } => Some(Self::LFS_OBJECT_MISSING_CODE),
            AssetFileState::Unreadable { .. } => Some(Self::UNREADABLE_CODE),
        }
    }
}

/// `root` 아래 asset 파일 상태를 확인합니다(symlink를 따르지 않음).
///
/// `expected_size`(AssetRecord의 content 크기)가 파일 크기와 같으면 내용이 pointer처럼 보여도 실제
/// 내용으로 봅니다. [`MAX_POINTER_SIZE`] 이상인 파일은 읽지 않고 실제 내용으로 봅니다.
pub fn inspect_asset_file(
    root: &Path,
    path: &GitPath,
    expected_size: Option<u64>,
) -> AssetFileState {
    let local = match checked_local_path(root, path) {
        Ok(local) => local,
        Err(std::io::ErrorKind::NotFound) => return AssetFileState::Missing,
        Err(kind) => return AssetFileState::Unreadable { kind },
    };
    let meta = match std::fs::symlink_metadata(&local) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return AssetFileState::Missing,
        Err(e) => return AssetFileState::Unreadable { kind: e.kind() },
    };
    if !meta.is_file() {
        return AssetFileState::Unreadable {
            kind: std::io::ErrorKind::InvalidInput,
        };
    }
    let len = meta.len();
    if len >= MAX_POINTER_SIZE || expected_size == Some(len) {
        return AssetFileState::Present { len };
    }
    match read_regular_no_follow(&local, MAX_POINTER_SIZE) {
        Ok(bytes) => match parse_lfs_pointer(&bytes) {
            Some(pointer) => AssetFileState::LfsObjectMissing { pointer },
            None => AssetFileState::Present {
                len: bytes.len() as u64,
            },
        },
        Err(std::io::ErrorKind::NotFound) => AssetFileState::Missing,
        Err(kind) => AssetFileState::Unreadable { kind },
    }
}
