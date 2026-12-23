//! chunk object 경로 생성 (V.2.3).
//!
//! content hash에서 `.stellar/cache/chunks/objects/<prefix>/<hash>.starchunk` 상대 경로를 만듭니다(ADR-0122).
//! 입력은 [`ContentHash`] 타입으로만 받아 path traversal 문자열이 타입상 불가능합니다.
//! 경로 문자는 소문자 16진수·알고리즘 이름(`[a-z0-9]`)·`-`·`.`뿐이라 모든 플랫폼에서
//! 안전합니다(Windows 금지 문자 `:`는 파일명에서 `-`로 대체).

use std::fmt;
use std::path::PathBuf;

use crate::hash::ContentHash;

/// chunk object 디렉터리(프로젝트 root 기준) 고정 구성 요소(ADR-0122 cache 위치).
pub(crate) const OBJECTS_DIR: [&str; 4] = [
    crate::location::CACHE_DIR[0],
    crate::location::CACHE_DIR[1],
    crate::location::CACHE_DIR[2],
    crate::location::OBJECTS_DIR,
];

/// chunk object 파일 확장자.
const CHUNK_EXTENSION: &str = "starchunk";

/// content hash로부터 만들어진 chunk object 상대 경로.
///
/// [`ContentHash`]에서만 생성할 수 있습니다. 임의 문자열 입력 경로가 없으므로
/// path traversal(`..`, 구분자 삽입)이 타입상 불가능합니다.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChunkObjectPath {
    /// shard prefix — digest 소문자 hex 앞 2자.
    prefix: String,
    /// 파일 이름 — `<algorithm>-<hex64>.starchunk`.
    file_name: String,
}

impl ChunkObjectPath {
    /// content hash에서 경로를 만듭니다.
    pub fn for_hash(hash: &ContentHash) -> ChunkObjectPath {
        let hex = hash.digest_hex();
        ChunkObjectPath {
            prefix: hex[..2].to_string(),
            file_name: format!("{}-{}.{}", hash.algorithm().name(), hex, CHUNK_EXTENSION),
        }
    }

    /// shard prefix(digest hex 앞 2자).
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// 파일 이름.
    pub fn file_name(&self) -> &str {
        &self.file_name
    }

    /// 프로젝트 root 기준 상대 경로(`.stellar/cache/chunks/objects/<prefix>/<file>`)를
    /// 플랫폼 구분자로 만듭니다.
    pub fn to_relative_path(&self) -> PathBuf {
        let mut path = PathBuf::new();
        for dir in OBJECTS_DIR {
            path.push(dir);
        }
        path.push(&self.prefix);
        path.push(&self.file_name);
        path
    }
}

impl fmt::Display for ChunkObjectPath {
    /// `/` 구분자의 정규 표기(로그·manifest 표시용).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}/{}/{}",
            OBJECTS_DIR.join("/"),
            self.prefix,
            self.file_name
        )
    }
}
