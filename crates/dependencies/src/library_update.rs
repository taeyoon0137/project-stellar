//! library update 후보 준비 (XV.7.1).
//!
//! 사용 프로젝트의 의존성 하나를 update하려면 먼저 **현재 snapshot**(lock의 exact commit)과 **후보
//! snapshot**(선택자를 다시 해석한 commit)을 나란히 만듭니다. 이 단계는 검토용입니다.
//!
//! - lockfile·문서·in-memory 로드 상태를 바꾸지 않습니다. 적용(XV.7.4)은 사용자 승인 뒤의 별도 단계입니다.
//! - 선택자는 시스템 Git으로 다시 해석합니다([`SelectorResolver`], XV.2.4). 요청에 새 선택자가 있으면 그
//!   선택자를, 없으면 `stellar.yaml` 선언 선택자를 씁니다(branch 이동 확인).
//! - 현재 snapshot은 cache에서만 읽습니다(network 없음). 후보는 필요하면 fetch·materialize하고
//!   ProjectProbe·storage validator(XV.3.4)를 통과해야 합니다. 후보 materialize는 immutable 공용 cache에
//!   entry를 추가할 뿐 기존 entry를 바꾸지 않습니다.

use std::fmt;

use crate::cache_entry::{LibraryEntryStore, MaterializeError, Sha256Digest};
use crate::candidate_check::{
    check_candidate_usages, CandidateCheck, ExternalInstanceUsage, ExternalTokenUsage,
};
use crate::declaration::{
    CommitId, DependencyDeclaration, LogicalName, RepositoryUrl, VersionSelector,
};
use crate::entry_validation::{LibraryEntryRejection, LibraryProjectValidator};
use crate::git::GitCommandRunner;
use crate::git_refs::FetchedRefs;
use crate::graph::{DependencyNodeKey, DependencyPath};
use crate::library_snapshot::{
    load_cached_snapshot, LibraryExportSource, LibrarySnapshot, SnapshotLimits, SnapshotLoadError,
    SnapshotRequest,
};
use crate::lock::{LockDocument, LockEntry};
use crate::mirror::RepositoryKeyer;
use crate::selection::{SelectorError, SelectorResolver};

/// 의존성 update 요청.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryUpdateRequest {
    /// 사용 프로젝트 `stellar.yaml`의 의존성 logical name.
    pub dependency: LogicalName,
    /// 새 선택자(`None`이면 선언 선택자를 다시 해석).
    pub selector: Option<VersionSelector>,
}

/// lock에 고정된 현재 버전.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentLibrarySnapshot {
    /// 현재 lock entry(사용 프로젝트 root 선언).
    pub lock_entry: LockEntry,
    /// 현재 snapshot.
    pub snapshot: LibrarySnapshot,
}

/// 선택자를 다시 해석한 후보 버전.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidateLibrarySnapshot {
    /// 선언 repository.
    pub repository: RepositoryUrl,
    /// 해석에 쓴 선택자.
    pub requested: VersionSelector,
    /// 후보 snapshot.
    pub snapshot: LibrarySnapshot,
}

/// update 검토 후보.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryUpdateCandidate {
    /// 의존성 logical name.
    pub dependency: LogicalName,
    /// 현재 버전.
    pub current: CurrentLibrarySnapshot,
    /// 후보 버전.
    pub candidate: CandidateLibrarySnapshot,
}

impl LibraryUpdateCandidate {
    /// 현재 commit.
    pub fn current_commit(&self) -> &CommitId {
        self.current.snapshot.commit()
    }

    /// 후보 commit.
    pub fn candidate_commit(&self) -> &CommitId {
        self.candidate.snapshot.commit()
    }

    /// 후보가 현재와 같은 commit인지(바꿀 것 없음).
    pub fn is_same_commit(&self) -> bool {
        self.current_commit() == self.candidate_commit()
    }

    /// 선택자가 lock의 선언 선택자와 다른지.
    pub fn selector_changed(&self) -> bool {
        self.candidate.requested != self.current.lock_entry.requested
    }

    /// 적용 전에 사용 프로젝트의 외부 참조·instance override를 후보 snapshot에 대어 봅니다(XV.7.3).
    pub fn check_usages(
        &self,
        instances: &[ExternalInstanceUsage],
        tokens: &[ExternalTokenUsage],
    ) -> CandidateCheck {
        check_candidate_usages(
            &self.dependency,
            &self.candidate.snapshot,
            instances,
            tokens,
        )
    }
}

/// 후보 snapshot 준비 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CandidateLoadError {
    /// fetch·materialize 실패.
    Materialize(MaterializeError),
    /// ProjectProbe·storage validator 거부(일반 Git 저장소·다른 library id·손상).
    Rejected(LibraryEntryRejection),
    /// snapshot 읽기 실패.
    Load(SnapshotLoadError),
}

impl fmt::Display for CandidateLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CandidateLoadError::Materialize(e) => write!(f, "후보 library 다운로드 실패: {e}"),
            CandidateLoadError::Rejected(e) => write!(f, "후보 library 거부: {e}"),
            CandidateLoadError::Load(e) => write!(f, "후보 library 읽기 실패: {e}"),
        }
    }
}

impl std::error::Error for CandidateLoadError {}

/// update 후보 준비 실패. URL 원문은 담지 않습니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateError {
    /// 사용 프로젝트 `stellar.yaml`에 그 이름의 선언이 없음.
    UnknownDependency {
        /// 의존성 이름.
        dependency: LogicalName,
    },
    /// lock에 그 선언의 root entry가 없음(먼저 resolve 필요).
    NotLocked {
        /// 의존성 이름.
        dependency: LogicalName,
    },
    /// 선언 library id와 lock entry library id가 다름(lock이 선언보다 오래됨).
    LockMismatch {
        /// 의존성 이름.
        dependency: LogicalName,
    },
    /// 선택자 해석 실패.
    Selector {
        /// 의존성 이름.
        dependency: LogicalName,
        /// 원인.
        error: SelectorError,
    },
    /// 현재 버전 snapshot을 cache에서 읽지 못함.
    CurrentUnavailable(SnapshotLoadError),
    /// 후보 버전 snapshot을 준비하지 못함.
    Candidate(CandidateLoadError),
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UpdateError::UnknownDependency { dependency } => {
                write!(f, "stellar.yaml에 의존성 {dependency}가 없습니다")
            }
            UpdateError::NotLocked { dependency } => {
                write!(
                    f,
                    "lockfile에 의존성 {dependency}가 없습니다(먼저 resolve하세요)"
                )
            }
            UpdateError::LockMismatch { dependency } => write!(
                f,
                "의존성 {dependency}의 선언 library id와 lockfile이 다릅니다(먼저 resolve하세요)"
            ),
            UpdateError::Selector { dependency, error } => {
                write!(f, "의존성 {dependency} 선택자 해석 실패: {error}")
            }
            UpdateError::CurrentUnavailable(e) => write!(f, "현재 library를 읽지 못했습니다: {e}"),
            UpdateError::Candidate(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for UpdateError {}

/// update 검토용 snapshot 공급자.
pub trait UpdateSnapshotSource {
    /// lock에 기록된 현재 node snapshot(cache만, network 없음).
    fn current(&mut self, entry: &LockEntry) -> Result<LibrarySnapshot, SnapshotLoadError>;

    /// 후보 node snapshot(필요하면 fetch·materialize·검증).
    fn candidate(
        &mut self,
        repository: &RepositoryUrl,
        node: &DependencyNodeKey,
    ) -> Result<LibrarySnapshot, CandidateLoadError>;
}

/// 의존성 하나의 현재·후보 snapshot을 만듭니다. lock·문서는 바꾸지 않습니다.
pub fn prepare_library_update(
    declarations: &[DependencyDeclaration],
    lock: &LockDocument,
    request: &LibraryUpdateRequest,
    selectors: &mut dyn SelectorResolver,
    snapshots: &mut dyn UpdateSnapshotSource,
) -> Result<LibraryUpdateCandidate, UpdateError> {
    let dependency = request.dependency.clone();
    let declaration = declarations
        .iter()
        .find(|d| d.name == dependency)
        .ok_or_else(|| UpdateError::UnknownDependency {
            dependency: dependency.clone(),
        })?;
    let root_path = DependencyPath::from_names(vec![dependency.clone()]);
    let lock_entry = lock
        .entries()
        .iter()
        .find(|e| e.dependency_path == root_path)
        .ok_or_else(|| UpdateError::NotLocked {
            dependency: dependency.clone(),
        })?;
    if lock_entry.library_id != declaration.library_id {
        return Err(UpdateError::LockMismatch { dependency });
    }

    let requested = request
        .selector
        .clone()
        .unwrap_or_else(|| declaration.version.clone());
    let commit = selectors
        .resolve(&declaration.repository, &requested)
        .map_err(|error| UpdateError::Selector {
            dependency: dependency.clone(),
            error,
        })?;

    let current = snapshots
        .current(lock_entry)
        .map_err(UpdateError::CurrentUnavailable)?;
    let candidate_node = DependencyNodeKey::new(declaration.library_id, commit);
    let candidate = snapshots
        .candidate(&declaration.repository, &candidate_node)
        .map_err(UpdateError::Candidate)?;
    Ok(LibraryUpdateCandidate {
        dependency,
        current: CurrentLibrarySnapshot {
            lock_entry: lock_entry.clone(),
            snapshot: current,
        },
        candidate: CandidateLibrarySnapshot {
            repository: declaration.repository.clone(),
            requested,
            snapshot: candidate,
        },
    })
}

/// 공용 cache 기반 [`UpdateSnapshotSource`].
pub struct CacheUpdateSource<'a, H, K, R: ?Sized, F: ?Sized> {
    /// cache entry store.
    pub store: &'a mut LibraryEntryStore<H, K>,
    /// materialize용 Git 실행기.
    pub runner: &'a mut R,
    /// fetch된 mirror 공급자.
    pub mirrors: &'a mut F,
    /// 후보 entry 검증기(ProjectProbe·storage validator).
    pub validator: &'a mut dyn LibraryProjectValidator,
    /// export 공급자.
    pub exports: &'a mut dyn LibraryExportSource,
    /// snapshot 상한.
    pub limits: SnapshotLimits,
    /// 현재 시각(cache 최근 사용 기록).
    pub now_unix_ms: u64,
}

impl<H, K, R, F> UpdateSnapshotSource for CacheUpdateSource<'_, H, K, R, F>
where
    H: Sha256Digest,
    K: RepositoryKeyer,
    R: GitCommandRunner + ?Sized,
    F: FetchedRefs + ?Sized,
{
    fn current(&mut self, entry: &LockEntry) -> Result<LibrarySnapshot, SnapshotLoadError> {
        let node = entry.key();
        load_cached_snapshot(
            self.store,
            SnapshotRequest {
                repository: &entry.repository,
                node: &node,
                expected_content_hash: Some(&entry.content_hash),
            },
            self.validator,
            self.exports,
            &self.limits,
            self.now_unix_ms,
        )
    }

    fn candidate(
        &mut self,
        repository: &RepositoryUrl,
        node: &DependencyNodeKey,
    ) -> Result<LibrarySnapshot, CandidateLoadError> {
        let materialized = self
            .store
            .materialize(
                self.runner,
                self.mirrors,
                repository,
                &node.commit,
                self.now_unix_ms,
            )
            .map_err(CandidateLoadError::Materialize)?;
        // entry 검증(ProjectProbe·storage validator)과 디스크 bytes 재해시는 cache 읽기 경로 하나가 합니다.
        load_cached_snapshot(
            self.store,
            SnapshotRequest {
                repository,
                node,
                expected_content_hash: Some(&materialized.content_hash),
            },
            self.validator,
            self.exports,
            &self.limits,
            self.now_unix_ms,
        )
        .map_err(|error| match error {
            SnapshotLoadError::Rejected(rejection) => CandidateLoadError::Rejected(rejection),
            other => CandidateLoadError::Load(other),
        })
    }
}
