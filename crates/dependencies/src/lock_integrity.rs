//! lockfile content hash와 cache entry 무결성 검사 (XV.4.4).
//!
//! lock의 각 node(LibraryId + exact commit)에 대해 cache entry 내용으로 content hash를 **다시 계산**해
//! lock 값과 비교합니다. 다르면 cache 손상(`Corrupted`)으로 즉시 실패합니다. 이 검사는 선택자
//! 해석기를 받지 않으므로 구조적으로 **다른 commit을 자동 선택할 수 없습니다** — 손상 복구(재fetch·
//! 재materialize 또는 사용자의 명시적 update)는 호출자가 결정합니다.
//!
//! hash 재계산(materialize된 entry bytes의 SHA-256)은 cache entry store(XV.3.3)와 storage SHA-256을
//! 쓰는 project가 [`CachedContentSource`]로 구현합니다.

use std::collections::BTreeSet;
use std::fmt;

use crate::content_hash::ContentHashText;
use crate::declaration::{CommitId, RepositoryUrl};
use crate::graph::{DependencyNodeKey, DependencyPath};
use crate::lock::LockDocument;

/// cache entry 읽기 실패.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheReadFailure {
    /// io 오류 종류.
    pub kind: std::io::ErrorKind,
}

/// cache entry 내용 hash 재계산기.
pub trait CachedContentSource {
    /// `(repository, commit)` cache entry 내용에서 content hash를 다시 계산합니다. entry가 없으면
    /// `Ok(None)`.
    fn recompute_content_hash(
        &mut self,
        repository: &RepositoryUrl,
        commit: &CommitId,
    ) -> Result<Option<ContentHashText>, CacheReadFailure>;
}

/// lock-cache 무결성 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockIntegrityError {
    /// cache entry 내용 hash가 lock 값과 다름(손상·변조).
    Corrupted {
        /// 대상 node.
        node: DependencyNodeKey,
        /// lock entry 경로.
        path: DependencyPath,
    },
    /// lock이 가리키는 cache entry가 없음.
    MissingEntry {
        /// 대상 node.
        node: DependencyNodeKey,
        /// lock entry 경로.
        path: DependencyPath,
    },
    /// cache entry를 읽지 못함.
    ReadFailed {
        /// 대상 node.
        node: DependencyNodeKey,
        /// 원인.
        failure: CacheReadFailure,
    },
}

impl fmt::Display for LockIntegrityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LockIntegrityError::Corrupted { node, path } => write!(
                f,
                "{path}: cache entry {node}의 content hash가 lockfile과 다릅니다(손상)"
            ),
            LockIntegrityError::MissingEntry { node, path } => {
                write!(f, "{path}: cache entry {node}가 없습니다")
            }
            LockIntegrityError::ReadFailed { node, failure } => {
                write!(f, "cache entry {node} 읽기 실패: {:?}", failure.kind)
            }
        }
    }
}

impl std::error::Error for LockIntegrityError {}

/// lock의 모든 node를 cache와 대조합니다. 성공하면 검증한 node 목록(정렬, 중복 제거)을 반환합니다.
///
/// node마다 한 번만 재계산하고, 첫 불일치에서 멈춥니다. lock에 없는 commit은 읽지 않습니다.
pub fn verify_lock_against_cache(
    lock: &LockDocument,
    cache: &mut dyn CachedContentSource,
) -> Result<Vec<DependencyNodeKey>, LockIntegrityError> {
    let mut verified = BTreeSet::new();
    for entry in lock.entries() {
        let node = entry.key();
        if verified.contains(&node) {
            continue;
        }
        let actual = cache
            .recompute_content_hash(&entry.repository, &entry.exact_commit)
            .map_err(|failure| LockIntegrityError::ReadFailed {
                node: node.clone(),
                failure,
            })?;
        match actual {
            None => {
                return Err(LockIntegrityError::MissingEntry {
                    node,
                    path: entry.dependency_path.clone(),
                })
            }
            Some(hash) if hash != entry.content_hash => {
                return Err(LockIntegrityError::Corrupted {
                    node,
                    path: entry.dependency_path.clone(),
                })
            }
            Some(_) => {
                verified.insert(node);
            }
        }
    }
    Ok(verified.into_iter().collect())
}
