//! lock 기준 library 로드와 부분 열기 (XV.5.5).
//!
//! 프로젝트를 열 때 `stellar.lock.yaml`의 모든 node를 공용 cache에서 읽기 전용 snapshot으로 로드합니다.
//! Git·network를 쓰지 않습니다. cache에 entry가 없거나(offline·미 materialize·정리됨) 읽을 수 없는 node는
//! **오류가 아니라** [`LibraryUnavailableDiagnostic`]으로 남기고, 나머지 library와 프로젝트 기본 데이터는
//! 그대로 엽니다(부분 열기, 아키텍처 30.1 "오프라인에서는 캐시 사용").
//!
//! 사용할 수 없는 library를 가리키는 참조는 [`ResourceResolution::Unavailable`]이 되고, 문서 쪽에는 원래
//! 참조 전체(선언 이름·LibraryId·종류·StableId)와 발견 위치를 보존한 [`UnresolvedExternalRef`]로 남깁니다.
//! core-types `UnresolvedRef`(III.2.4)는 선언 이름과 LibraryId를 담지 못해 cache가 돌아온 뒤 원래
//! 의존성에 다시 연결할 수 없으므로 문서 저장에 쓰지 않습니다(진단 집계용 변환만 제공). 참조를 지우거나
//! 다른 버전으로 바꾸지 않습니다. 오류·진단 문자열에는 repository URL을 넣지 않습니다(XV.1.4).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use stellar_core_types::property::PropertyPath;
use stellar_core_types::reference::{ExpectedRefType, UnresolvedRef};

use crate::cache_entry::{EntryCorruption, LibraryEntryStore, Sha256Digest};
use crate::entry_validation::LibraryProjectValidator;
use crate::external_ref::ExternalResourceRef;
use crate::graph::{DependencyNodeKey, DependencyPath};
use crate::library_snapshot::{
    load_cached_snapshot, ExportReadFailure, LibraryExportSource, SnapshotError, SnapshotLimits,
    SnapshotLoadError, SnapshotRequest,
};
use crate::lock::LockDocument;
use crate::mirror::RepositoryKeyer;
use crate::ref_resolution::{
    DependencyScopes, LibraryGraphInstance, RefResolutionError, RefScope, ResolvedTarget,
    ScopeError,
};

/// library를 사용할 수 없는 이유.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnavailableReason {
    /// cache에 entry가 없음(offline·미 materialize·정리됨).
    MissingCacheEntry,
    /// cache entry content hash가 lock 값과 다르거나, 디스크 bytes에서 다시 계산한 hash가 entry 주소(= lock 값)와
    /// 다름(손상, XV.4.4). 다른 commit을 고르지 않습니다.
    ContentHashMismatch,
    /// 같은 node의 lock entry들이 content hash·schema version·전이 의존성에서 서로 다름(손상).
    InconsistentLockEntries,
    /// cache index·lock 읽기 실패.
    CacheFailure,
    /// export 읽기 실패.
    ExportUnreadable(ExportReadFailure),
    /// export 검증 실패.
    InvalidExports(SnapshotError),
}

impl fmt::Display for UnavailableReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UnavailableReason::MissingCacheEntry => {
                f.write_str("공용 cache에 없습니다(offline 또는 미 다운로드)")
            }
            UnavailableReason::ContentHashMismatch => {
                f.write_str("cache 내용이 lockfile content hash와 다릅니다(손상)")
            }
            UnavailableReason::InconsistentLockEntries => {
                f.write_str("lockfile에서 같은 library node의 entry들이 서로 다릅니다(손상)")
            }
            UnavailableReason::CacheFailure => f.write_str("cache를 읽지 못했습니다"),
            UnavailableReason::ExportUnreadable(e) => write!(f, "{e}"),
            UnavailableReason::InvalidExports(e) => write!(f, "export 검증 실패: {e}"),
        }
    }
}

impl UnavailableReason {
    fn from_load_error(error: SnapshotLoadError) -> UnavailableReason {
        match error {
            SnapshotLoadError::MissingEntry => UnavailableReason::MissingCacheEntry,
            SnapshotLoadError::ContentHashMismatch { .. } => UnavailableReason::ContentHashMismatch,
            SnapshotLoadError::Cache(_) => UnavailableReason::CacheFailure,
            SnapshotLoadError::Corrupted(EntryCorruption::Io { .. }) => {
                UnavailableReason::CacheFailure
            }
            // 디스크 bytes가 entry 주소(= lock content hash)와 다름: lock content hash 불일치와 같은 손상입니다.
            SnapshotLoadError::Corrupted(_) => UnavailableReason::ContentHashMismatch,
            SnapshotLoadError::Rejected(e) => {
                UnavailableReason::ExportUnreadable(ExportReadFailure::InvalidLibrary(e))
            }
            SnapshotLoadError::Export(e) => UnavailableReason::ExportUnreadable(e),
            SnapshotLoadError::Invalid(e) => UnavailableReason::InvalidExports(e),
        }
    }
}

/// library 하나를 사용할 수 없음(경고, 프로젝트는 계속 열림).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryUnavailableDiagnostic {
    /// 대상 node.
    pub node: DependencyNodeKey,
    /// 이 node에 도달한 lock 경로(정렬).
    pub paths: Vec<DependencyPath>,
    /// 이유.
    pub reason: UnavailableReason,
}

impl fmt::Display for LibraryUnavailableDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let paths: Vec<String> = self.paths.iter().map(ToString::to_string).collect();
        write!(
            f,
            "library {} ({})를 사용할 수 없습니다: {}",
            self.node,
            paths.join(", "),
            self.reason
        )
    }
}

/// 사용할 수 없는 library의 resource를 가리킨 참조(library resource unavailable).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceUnavailable<'a> {
    /// 참조가 속한 scope.
    pub scope: RefScope,
    /// 참조.
    pub reference: ExternalResourceRef,
    /// 대상 library 진단.
    pub library: &'a LibraryUnavailableDiagnostic,
}

impl ResourceUnavailable<'_> {
    /// 문서에 남길 미해결 외부 참조(원래 참조 전체·위치 보존).
    pub fn unresolved_at(&self, location: PropertyPath) -> UnresolvedExternalRef {
        unresolved_external(&self.reference, location)
    }
}

impl fmt::Display for ResourceUnavailable<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}의 library resource {}를 사용할 수 없습니다: {}",
            self.scope, self.reference, self.library
        )
    }
}

/// 해석할 수 없는 외부 참조(III.2.4 미해결 참조의 외부 library판).
///
/// 원래 [`ExternalResourceRef`] 전체(선언 이름·LibraryId·종류·StableId)와 발견 위치를 그대로 보존합니다.
/// 그래서 cache가 돌아오거나 의존성을 다시 받은 뒤 [`reference`](Self::reference)를 그대로 다시 해석하면
/// 원래 resource에 연결됩니다. 저장할 때는 참조의 canonical 텍스트(ADR-0027 결정 7)와 위치를 함께
/// 씁니다.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UnresolvedExternalRef {
    reference: ExternalResourceRef,
    location: PropertyPath,
}

impl UnresolvedExternalRef {
    /// 미해결 외부 참조를 만듭니다.
    pub fn new(reference: ExternalResourceRef, location: PropertyPath) -> UnresolvedExternalRef {
        UnresolvedExternalRef {
            reference,
            location,
        }
    }

    /// 원래 외부 참조(선언 이름·LibraryId·StableId).
    pub fn reference(&self) -> &ExternalResourceRef {
        &self.reference
    }

    /// 참조가 발견된 위치.
    pub fn location(&self) -> &PropertyPath {
        &self.location
    }

    /// 기대했던 참조 종류.
    pub fn expected(&self) -> ExpectedRefType {
        self.reference.expected_ref_type()
    }

    /// 진단 집계용 core-types 미해결 참조.
    ///
    /// **손실 변환**입니다. 선언 이름과 LibraryId가 빠지므로 문서에 저장하거나 다시 연결하는 데 쓰지
    /// 않습니다.
    pub fn diagnostic_ref(&self) -> UnresolvedRef {
        UnresolvedRef::new(
            self.reference.resource(),
            self.expected(),
            self.location.clone(),
        )
    }
}

/// 외부 참조를 미해결 외부 참조로 바꿉니다(원래 참조 전체·위치 보존).
pub fn unresolved_external(
    reference: &ExternalResourceRef,
    location: PropertyPath,
) -> UnresolvedExternalRef {
    UnresolvedExternalRef::new(reference.clone(), location)
}

/// 참조 해석 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResourceResolution<'a> {
    /// 해석됨.
    Resolved(ResolvedTarget<'a>),
    /// 대상 library를 사용할 수 없음(offline·손상).
    Unavailable(ResourceUnavailable<'a>),
    /// 해석 실패(선언 없음·없는 resource 등).
    Unresolved(RefResolutionError),
}

/// 부분 전이 해석 결과.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PartialClosure<'a> {
    /// 해석된 resource(key 순).
    pub resolved: Vec<ResolvedTarget<'a>>,
    /// 사용할 수 없는 library를 가리킨 참조(scope·참조 순).
    pub unavailable: Vec<ResourceUnavailable<'a>>,
    /// 해석 실패(scope·참조·오류).
    pub unresolved: Vec<(RefScope, ExternalResourceRef, RefResolutionError)>,
}

/// lock 기준으로 로드한 library 집합.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedLibraries {
    instance: LibraryGraphInstance,
    unavailable: BTreeMap<DependencyNodeKey, LibraryUnavailableDiagnostic>,
}

impl LoadedLibraries {
    /// 로드된 graph instance.
    pub fn instance(&self) -> &LibraryGraphInstance {
        &self.instance
    }

    /// 사용할 수 없는 library 진단(node 순).
    pub fn unavailable(&self) -> impl Iterator<Item = &LibraryUnavailableDiagnostic> {
        self.unavailable.values()
    }

    /// 모든 lock node를 로드했는지.
    pub fn is_complete(&self) -> bool {
        self.unavailable.is_empty()
    }

    /// 참조 하나를 해석합니다.
    pub fn resolve(
        &self,
        scope: &RefScope,
        reference: &ExternalResourceRef,
    ) -> ResourceResolution<'_> {
        match self.instance.resolve(scope, reference) {
            Ok(target) => ResourceResolution::Resolved(target),
            Err(error) => self.classify(scope, reference, error),
        }
    }

    fn classify(
        &self,
        scope: &RefScope,
        reference: &ExternalResourceRef,
        error: RefResolutionError,
    ) -> ResourceResolution<'_> {
        if let RefResolutionError::SnapshotNotLoaded { node } = &error {
            if let Some(library) = self.unavailable.get(node) {
                return ResourceResolution::Unavailable(ResourceUnavailable {
                    scope: scope.clone(),
                    reference: reference.clone(),
                    library,
                });
            }
        }
        ResourceResolution::Unresolved(error)
    }

    /// 참조의 전이 closure를 사용할 수 있는 부분까지 해석합니다.
    ///
    /// 사용할 수 없는 library를 만나면 그 참조를 `unavailable`에 남기고 나머지를 계속 해석합니다.
    pub fn resolve_transitive_partial(
        &self,
        scope: &RefScope,
        reference: &ExternalResourceRef,
    ) -> PartialClosure<'_> {
        let mut closure = PartialClosure::default();
        let mut found: BTreeMap<_, ResolvedTarget<'_>> = BTreeMap::new();
        let mut seen_refs: BTreeSet<(RefScope, ExternalResourceRef)> = BTreeSet::new();
        let mut pending = vec![(scope.clone(), reference.clone())];
        while let Some((scope, reference)) = pending.pop() {
            if !seen_refs.insert((scope.clone(), reference.clone())) {
                continue;
            }
            match self.resolve(&scope, &reference) {
                ResourceResolution::Resolved(target) => {
                    let key = target.key();
                    if found.contains_key(&key) {
                        continue;
                    }
                    let inner = RefScope::Library(key.node.clone());
                    for child in target.references() {
                        pending.push((inner.clone(), child.clone()));
                    }
                    found.insert(key, target);
                }
                ResourceResolution::Unavailable(missing) => closure.unavailable.push(missing),
                ResourceResolution::Unresolved(error) => {
                    closure.unresolved.push((scope, reference, error))
                }
            }
        }
        closure.resolved = found.into_values().collect();
        closure
            .unavailable
            .sort_by(|a, b| (&a.scope, &a.reference).cmp(&(&b.scope, &b.reference)));
        closure
            .unresolved
            .sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
        closure
    }
}

/// lock의 모든 node를 cache에서 로드합니다(Git·network 없음).
///
/// 같은 node의 lock entry(다른 경로로 도달)는 content hash·schema version·전이 의존성이 모두 같아야
/// 합니다. 다르면 어느 값이 맞는지 정할 수 없으므로 첫 entry를 조용히 쓰지 않고 그 node를
/// [`UnavailableReason::InconsistentLockEntries`] 진단으로 남깁니다. 일치하면 entry를 순서대로 시도해
/// cache에서 찾은 첫 entry를 씁니다(같은 node를 다른 repository 표기로 선언한 경우). 모두 실패하면 node를
/// 진단으로 남깁니다. lock 구조(부모 경로)가 잘못된 경우만 오류입니다.
pub fn load_locked_libraries<H: Sha256Digest, K: RepositoryKeyer>(
    lock: &LockDocument,
    store: &LibraryEntryStore<H, K>,
    validator: &mut dyn LibraryProjectValidator,
    source: &mut dyn LibraryExportSource,
    limits: &SnapshotLimits,
    now_unix_ms: u64,
) -> Result<LoadedLibraries, ScopeError> {
    let scopes = DependencyScopes::from_lock(lock)?;
    let mut by_node: BTreeMap<DependencyNodeKey, Vec<&crate::lock::LockEntry>> = BTreeMap::new();
    for entry in lock.entries() {
        by_node.entry(entry.key()).or_default().push(entry);
    }
    let mut snapshots = Vec::new();
    let mut unavailable = BTreeMap::new();
    for (node, entries) in by_node {
        let mut outcome = Err(UnavailableReason::MissingCacheEntry);
        // 불일치 entry는 어느 것도 시도하지 않음.
        let candidates: &[&crate::lock::LockEntry] = if entries_agree(&entries) {
            &entries
        } else {
            outcome = Err(UnavailableReason::InconsistentLockEntries);
            &[]
        };
        for entry in candidates {
            let request = SnapshotRequest {
                repository: &entry.repository,
                node: &node,
                expected_content_hash: Some(&entry.content_hash),
            };
            match load_cached_snapshot(store, request, validator, source, limits, now_unix_ms) {
                Ok(snapshot) => {
                    outcome = Ok(snapshot);
                    break;
                }
                Err(SnapshotLoadError::MissingEntry) => continue,
                Err(other) => {
                    outcome = Err(UnavailableReason::from_load_error(other));
                    break;
                }
            }
        }
        match outcome {
            Ok(snapshot) => snapshots.push(snapshot),
            Err(reason) => {
                let mut paths: Vec<DependencyPath> =
                    entries.iter().map(|e| e.dependency_path.clone()).collect();
                paths.sort();
                paths.dedup();
                unavailable.insert(
                    node.clone(),
                    LibraryUnavailableDiagnostic {
                        node,
                        paths,
                        reason,
                    },
                );
            }
        }
    }
    Ok(LoadedLibraries {
        instance: LibraryGraphInstance::new(scopes, snapshots),
        unavailable,
    })
}

/// 같은 node의 entry들이 node 자체를 같은 값으로 기록하는지(content hash·schema version·전이 의존성).
///
/// repository 표기와 선택자는 선언한 부모마다 다를 수 있으므로 비교하지 않습니다.
fn entries_agree(entries: &[&crate::lock::LockEntry]) -> bool {
    entries.windows(2).all(|pair| {
        let (a, b) = (pair[0], pair[1]);
        a.content_hash == b.content_hash
            && a.schema_version == b.schema_version
            && a.dependencies == b.dependencies
    })
}
