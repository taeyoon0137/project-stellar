//! 외부 참조 해석과 전이 resource ref (XV.5.4).
//!
//! 외부 참조(XV.5.2)는 선언 이름 + LibraryId + StableId만 갖습니다. 어떤 commit의 resource인지는 그
//! 참조가 **속한 scope**가 정합니다.
//!
//! - 사용 프로젝트 문서의 참조는 [`RefScope::Project`]: 사용 프로젝트 `stellar.yaml` 선언 이름을 lock의
//!   root edge로 찾습니다.
//! - library resource 안의 참조는 [`RefScope::Library`]`(그 node)`: 그 library commit의 선언 이름을 같은
//!   dependency graph의 그 node에서 나가는 edge로 찾습니다.
//!
//! 그래서 같은 그래프 instance 안에서 `a → c v1`, `b → c v2`이면 a의 resource가 가리키는 c는 v1, b의
//! resource가 가리키는 c는 v2입니다. 같은 StableId라도 섞이지 않습니다(아키텍처 30.3 버전별 격리). 사용
//! 프로젝트는 직접 선언하지 않은 전이 library를 참조할 수 없습니다.
//!
//! scope 표([`DependencyScopes`])는 resolver 그래프나 `stellar.lock.yaml`에서 만듭니다. lock에서는 각
//! entry의 canonical dependency path(XV.2.6)로 부모를 찾습니다. 전이 closure는 명시적 stack과 방문
//! 집합으로 계산하므로 깊은 chain에서도 호출 stack을 쓰지 않습니다.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::declaration::{LibraryId, LogicalName};
use crate::external_ref::{ExternalComponentRef, ExternalResourceRef, ExternalTokenRef};
use crate::graph::{DependencyGraph, DependencyNodeKey, DependencyPath};
use crate::library_snapshot::{
    LibraryComponent, LibraryResourceKey, LibraryResourceKind, LibrarySnapshot, LibraryToken,
};
use crate::lock::LockDocument;

/// 참조가 속한 scope.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RefScope {
    /// 사용 프로젝트 문서.
    Project,
    /// library node의 resource.
    Library(DependencyNodeKey),
}

impl fmt::Display for RefScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RefScope::Project => f.write_str("<project>"),
            RefScope::Library(node) => node.fmt(f),
        }
    }
}

/// lock에서 scope 표를 만들 수 없음.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScopeError {
    /// entry 경로의 부모 경로를 가진 entry가 없음.
    MissingParent {
        /// entry 경로.
        path: DependencyPath,
    },
    /// 같은 scope의 같은 선언 이름이 서로 다른 node를 가리킴.
    Conflict {
        /// entry 경로.
        path: DependencyPath,
    },
    /// 같은 경로가 서로 다른 node를 가리킴.
    DuplicatePath {
        /// 경로.
        path: DependencyPath,
    },
}

impl fmt::Display for ScopeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScopeError::MissingParent { path } => {
                write!(f, "{path}: lock에 부모 경로 entry가 없습니다")
            }
            ScopeError::Conflict { path } => {
                write!(
                    f,
                    "{path}: 같은 선언 이름이 서로 다른 library node를 가리킵니다"
                )
            }
            ScopeError::DuplicatePath { path } => {
                write!(f, "{path}: 같은 경로가 서로 다른 library node를 가리킵니다")
            }
        }
    }
}

impl std::error::Error for ScopeError {}

/// (scope, 선언 이름) → node 표.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DependencyScopes {
    children: BTreeMap<(RefScope, LogicalName), DependencyNodeKey>,
}

impl DependencyScopes {
    /// resolver 그래프의 edge에서 만듭니다.
    ///
    /// [`from_lock`](Self::from_lock)과 같은 규칙으로, 같은 scope의 같은 선언 이름이 서로 다른 node를
    /// 가리키면 덮어쓰지 않고 [`ScopeError::Conflict`]로 거부합니다. 같은 node를 가리키는 중복 edge(같은
    /// 부모 node에 여러 경로로 도달)는 허용합니다.
    pub fn from_graph(graph: &DependencyGraph) -> Result<DependencyScopes, ScopeError> {
        let mut children = BTreeMap::new();
        for edge in graph.edges() {
            let scope = match &edge.parent {
                None => RefScope::Project,
                Some(parent) => RefScope::Library(parent.clone()),
            };
            let Some(name) = edge.path.last() else {
                continue;
            };
            match children.insert((scope, name.clone()), edge.child.clone()) {
                Some(existing) if existing != edge.child => {
                    return Err(ScopeError::Conflict {
                        path: edge.path.clone(),
                    })
                }
                _ => {}
            }
        }
        Ok(DependencyScopes { children })
    }

    /// lock entry에서 만듭니다. 부모는 entry 경로에서 마지막 이름을 뺀 경로의 entry입니다.
    pub fn from_lock(lock: &LockDocument) -> Result<DependencyScopes, ScopeError> {
        let mut by_path: BTreeMap<&DependencyPath, DependencyNodeKey> = BTreeMap::new();
        for entry in lock.entries() {
            let key = entry.key();
            if let Some(existing) = by_path.insert(&entry.dependency_path, key.clone()) {
                if existing != key {
                    return Err(ScopeError::DuplicatePath {
                        path: entry.dependency_path.clone(),
                    });
                }
            }
        }
        let mut children = BTreeMap::new();
        for entry in lock.entries() {
            let names = entry.dependency_path.names();
            let Some((name, parent_names)) = names.split_last() else {
                continue;
            };
            let scope = if parent_names.is_empty() {
                RefScope::Project
            } else {
                let parent_path = DependencyPath::from_names(parent_names.to_vec());
                let parent =
                    by_path
                        .get(&parent_path)
                        .ok_or_else(|| ScopeError::MissingParent {
                            path: entry.dependency_path.clone(),
                        })?;
                RefScope::Library(parent.clone())
            };
            let key = entry.key();
            match children.insert((scope, name.clone()), key.clone()) {
                Some(existing) if existing != key => {
                    return Err(ScopeError::Conflict {
                        path: entry.dependency_path.clone(),
                    })
                }
                _ => {}
            }
        }
        Ok(DependencyScopes { children })
    }

    /// scope에서 선언 이름이 가리키는 node.
    pub fn child(&self, scope: &RefScope, name: &LogicalName) -> Option<&DependencyNodeKey> {
        self.children.get(&(scope.clone(), name.clone()))
    }

    /// `scope`가 직접 선언한 (선언 이름, node)(이름 순).
    pub fn children_of<'a>(
        &'a self,
        scope: &'a RefScope,
    ) -> impl Iterator<Item = (&'a LogicalName, &'a DependencyNodeKey)> + 'a {
        self.children
            .iter()
            .filter(move |((owner, _), _)| owner == scope)
            .map(|((_, name), node)| (name, node))
    }

    /// 표에 나오는 모든 node(정렬, 중복 제거).
    pub fn nodes(&self) -> BTreeSet<DependencyNodeKey> {
        self.children.values().cloned().collect()
    }
}

/// 참조 해석 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefResolutionError {
    /// scope가 그 이름의 의존성을 선언하지 않음(전이 library 직접 참조 포함).
    UnknownDependency {
        /// 참조 scope.
        scope: RefScope,
        /// 선언 이름.
        dependency: LogicalName,
    },
    /// 선언 이름이 참조와 다른 library를 가리킴.
    LibraryMismatch {
        /// 참조 scope.
        scope: RefScope,
        /// 선언 이름.
        dependency: LogicalName,
        /// 참조가 기대한 library.
        expected: LibraryId,
        /// 선언이 가리키는 library.
        found: LibraryId,
    },
    /// 대상 node의 snapshot이 로드되지 않음.
    SnapshotNotLoaded {
        /// 대상 node.
        node: DependencyNodeKey,
    },
    /// snapshot에 resource가 없음.
    MissingResource {
        /// 대상 전역 key.
        key: LibraryResourceKey,
        /// 기대 종류.
        expected: LibraryResourceKind,
    },
    /// StableId가 다른 종류의 resource임.
    WrongKind {
        /// 대상 전역 key.
        key: LibraryResourceKey,
        /// 기대 종류.
        expected: LibraryResourceKind,
        /// 실제 종류.
        found: LibraryResourceKind,
    },
}

impl fmt::Display for RefResolutionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RefResolutionError::UnknownDependency { scope, dependency } => {
                write!(f, "{scope}에 의존성 {dependency} 선언이 없습니다")
            }
            RefResolutionError::LibraryMismatch {
                scope,
                dependency,
                expected,
                found,
            } => write!(
                f,
                "{scope}의 의존성 {dependency}는 library {found}이지만 참조는 {expected}를 기대합니다"
            ),
            RefResolutionError::SnapshotNotLoaded { node } => {
                write!(f, "library {node}가 로드되지 않았습니다")
            }
            RefResolutionError::MissingResource { key, expected } => {
                write!(f, "library {} {key}가 없습니다", expected.as_str())
            }
            RefResolutionError::WrongKind {
                key,
                expected,
                found,
            } => write!(
                f,
                "{key}는 {}가 아니라 {}입니다",
                expected.as_str(),
                found.as_str()
            ),
        }
    }
}

impl std::error::Error for RefResolutionError {}

/// 해석된 resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedTarget<'a> {
    /// component.
    Component(LibraryComponent<'a>),
    /// token.
    Token(LibraryToken<'a>),
}

impl<'a> ResolvedTarget<'a> {
    /// 전역 key.
    pub fn key(&self) -> LibraryResourceKey {
        match self {
            ResolvedTarget::Component(c) => c.key(),
            ResolvedTarget::Token(t) => t.key(),
        }
    }

    /// 이 resource가 자기 library scope에서 가진 외부 참조.
    pub fn references(&self) -> &'a [ExternalResourceRef] {
        match self {
            ResolvedTarget::Component(c) => &c.export().references,
            ResolvedTarget::Token(t) => &t.export().references,
        }
    }
}

/// 한 dependency graph instance: scope 표와 node별 읽기 전용 snapshot, 사용 프로젝트가 저장한 외부 component 참조.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LibraryGraphInstance {
    scopes: DependencyScopes,
    snapshots: BTreeMap<DependencyNodeKey, LibrarySnapshot>,
    imports: crate::component_imports::ComponentImports,
}

impl LibraryGraphInstance {
    /// scope 표와 snapshot으로 만듭니다. 같은 node의 snapshot이 여럿이면 마지막 것을 씁니다.
    pub fn new(
        scopes: DependencyScopes,
        snapshots: impl IntoIterator<Item = LibrarySnapshot>,
    ) -> LibraryGraphInstance {
        LibraryGraphInstance {
            scopes,
            snapshots: snapshots
                .into_iter()
                .map(|s| (s.node().clone(), s))
                .collect(),
            imports: Default::default(),
        }
    }

    /// 사용 프로젝트 `stellar.yaml`이 저장한 외부 component 참조를 붙입니다(ADR-0137 결정 1).
    pub fn with_imports(
        mut self,
        imports: crate::component_imports::ComponentImports,
    ) -> LibraryGraphInstance {
        self.imports = imports;
        self
    }

    /// 사용 프로젝트가 저장한 외부 component 참조.
    pub fn imports(&self) -> &crate::component_imports::ComponentImports {
        &self.imports
    }

    /// scope 표.
    pub fn scopes(&self) -> &DependencyScopes {
        &self.scopes
    }

    /// node snapshot.
    pub fn snapshot(&self, node: &DependencyNodeKey) -> Option<&LibrarySnapshot> {
        self.snapshots.get(node)
    }

    /// 모든 snapshot(node 순).
    pub fn snapshots(&self) -> impl Iterator<Item = &LibrarySnapshot> {
        self.snapshots.values()
    }

    /// 참조의 선언 이름을 scope에서 node로 바꿉니다(LibraryId 확인 포함).
    pub fn node_for(
        &self,
        scope: &RefScope,
        reference: &ExternalResourceRef,
    ) -> Result<&DependencyNodeKey, RefResolutionError> {
        let node = self
            .scopes
            .child(scope, reference.dependency())
            .ok_or_else(|| RefResolutionError::UnknownDependency {
                scope: scope.clone(),
                dependency: reference.dependency().clone(),
            })?;
        if node.library_id != reference.library_id() {
            return Err(RefResolutionError::LibraryMismatch {
                scope: scope.clone(),
                dependency: reference.dependency().clone(),
                expected: reference.library_id(),
                found: node.library_id,
            });
        }
        Ok(node)
    }

    /// 참조 하나를 scope 안에서 해석합니다.
    pub fn resolve(
        &self,
        scope: &RefScope,
        reference: &ExternalResourceRef,
    ) -> Result<ResolvedTarget<'_>, RefResolutionError> {
        let node = self.node_for(scope, reference)?;
        let snapshot = self
            .snapshots
            .get(node)
            .ok_or_else(|| RefResolutionError::SnapshotNotLoaded { node: node.clone() })?;
        let id = reference.resource();
        let expected = reference.kind();
        let found = match reference {
            ExternalResourceRef::Component(r) => snapshot
                .component(r.component())
                .map(ResolvedTarget::Component),
            ExternalResourceRef::Token(r) => snapshot.token(r.token()).map(ResolvedTarget::Token),
        };
        found.ok_or_else(|| match snapshot.kind_of(id) {
            Some(kind) => RefResolutionError::WrongKind {
                key: snapshot.key_of(id),
                expected,
                found: kind,
            },
            None => RefResolutionError::MissingResource {
                key: snapshot.key_of(id),
                expected,
            },
        })
    }

    /// 참조와 그 resource가 전이적으로 참조하는 모든 library resource를 해석합니다(key 순, 중복 제거).
    ///
    /// 각 library resource의 참조는 그 resource가 속한 node scope에서 해석합니다. 해석에 실패하면 실패한
    /// 참조의 scope를 담은 오류를 반환합니다.
    pub fn resolve_transitive(
        &self,
        scope: &RefScope,
        reference: &ExternalResourceRef,
    ) -> Result<Vec<ResolvedTarget<'_>>, RefResolutionError> {
        let first = self.resolve(scope, reference)?;
        let mut found: BTreeMap<LibraryResourceKey, ResolvedTarget<'_>> = BTreeMap::new();
        let mut stack = vec![first];
        while let Some(target) = stack.pop() {
            let key = target.key();
            if found.contains_key(&key) {
                continue;
            }
            let inner = RefScope::Library(key.node.clone());
            for child in target.references() {
                let resolved = self.resolve(&inner, child)?;
                if !found.contains_key(&resolved.key()) {
                    stack.push(resolved);
                }
            }
            found.insert(key, target);
        }
        Ok(found.into_values().collect())
    }

    /// component 참조를 해석합니다.
    pub fn component(
        &self,
        scope: &RefScope,
        reference: &ExternalComponentRef,
    ) -> Result<LibraryComponent<'_>, RefResolutionError> {
        match self.resolve(scope, &ExternalResourceRef::Component(reference.clone()))? {
            ResolvedTarget::Component(c) => Ok(c),
            ResolvedTarget::Token(t) => Err(RefResolutionError::WrongKind {
                key: t.key(),
                expected: LibraryResourceKind::Component,
                found: LibraryResourceKind::Token,
            }),
        }
    }

    /// token 참조를 해석합니다.
    pub fn token(
        &self,
        scope: &RefScope,
        reference: &ExternalTokenRef,
    ) -> Result<LibraryToken<'_>, RefResolutionError> {
        match self.resolve(scope, &ExternalResourceRef::Token(reference.clone()))? {
            ResolvedTarget::Token(t) => Ok(t),
            ResolvedTarget::Component(c) => Err(RefResolutionError::WrongKind {
                key: c.key(),
                expected: LibraryResourceKind::Token,
                found: LibraryResourceKind::Component,
            }),
        }
    }
}
