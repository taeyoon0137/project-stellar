//! 전이 의존성 resolver (XV.2.2).
//!
//! 사용 프로젝트 선언에서 시작해 각 선택자를 exact commit으로 해석하고([`SelectorResolver`]), 그
//! commit의 library 매니페스트([`LibraryManifestSource`])에서 전이 선언을 읽어 [`DependencyGraph`]를
//! 만듭니다. 같은 [`DependencyNodeKey`]에 다시 도달하면 node는 재사용(dedup)하고 edge만 그 경로로
//! 추가합니다. 탐색은 명시적 stack을 쓰는 깊이 우선이라 깊은 체인에서도 호출 stack을 소모하지
//! 않습니다. 현재 탐색 체인의 조상 node에 다시 도달하면 전체 경로와 함께 순환 오류입니다(XV.2.3).
//!
//! 매니페스트 읽기(`git show <commit>:stellar.yaml` + 제한 YAML 파싱)는 project crate가 구현합니다.
//! library 매니페스트 안의 `local_override`는 무시합니다(override는 사용 프로젝트 선언에만 적용).

use std::collections::BTreeMap;
use std::fmt;

use crate::declaration::{
    CommitId, DependencyDeclaration, LibraryId, RepositoryUrl, VersionSelector,
};
use crate::graph::{
    DependencyEdge, DependencyGraph, DependencyNode, DependencyNodeKey, DependencyPath,
};
use crate::selection::{SelectorError, SelectorResolver};

/// exact commit에서 읽은 library 매니페스트 요약.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryManifest {
    /// library 프로젝트의 `project.id`.
    pub library_id: LibraryId,
    /// 매니페스트 schema version.
    pub schema_version: u32,
    /// library가 선언한 전이 의존성.
    pub dependencies: Vec<DependencyDeclaration>,
}

/// 매니페스트 읽기 실패.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManifestSourceError {
    /// commit 내용을 읽을 수 없음(캐시 없음·오프라인 등).
    Unavailable,
    /// commit root에 `stellar.yaml`이 없음(일반 Git 저장소).
    NotAStellarProject,
    /// `stellar.yaml`이 손상되었거나 스키마를 위반함.
    InvalidManifest,
}

impl fmt::Display for ManifestSourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ManifestSourceError::Unavailable => f.write_str("library 내용을 읽을 수 없습니다"),
            ManifestSourceError::NotAStellarProject => {
                f.write_str("Stellar 프로젝트가 아닌 저장소입니다")
            }
            ManifestSourceError::InvalidManifest => {
                f.write_str("library 매니페스트가 잘못되었습니다")
            }
        }
    }
}

impl std::error::Error for ManifestSourceError {}

/// exact commit의 library 매니페스트 공급자.
pub trait LibraryManifestSource {
    /// `repository`의 `commit`에서 매니페스트를 읽습니다.
    fn manifest_at(
        &mut self,
        repository: &RepositoryUrl,
        commit: &CommitId,
    ) -> Result<LibraryManifest, ManifestSourceError>;
}

/// resolve 실패. 모든 변형은 실패 지점까지의 dependency path를 담습니다(URL은 담지 않음).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveError {
    /// 선택자 해석 실패.
    Selector {
        /// 실패한 선언의 경로.
        path: DependencyPath,
        /// 원인.
        error: SelectorError,
    },
    /// 매니페스트 읽기 실패.
    Manifest {
        /// 실패한 선언의 경로.
        path: DependencyPath,
        /// 원인.
        error: ManifestSourceError,
    },
    /// 선언한 library id와 해석된 commit의 `project.id`가 다름.
    LibraryIdMismatch {
        /// 선언 경로.
        path: DependencyPath,
        /// 선언한 id.
        declared: LibraryId,
        /// commit 매니페스트의 id.
        found: LibraryId,
    },
    /// 전이 순환(XV.2.3): 탐색 중인 조상 node에 다시 도달함.
    Cycle {
        /// root에서 순환을 닫는 선언까지의 전체 경로(예: `a > b > a`).
        path: DependencyPath,
        /// 다시 도달한 node.
        node: DependencyNodeKey,
    },
}

impl fmt::Display for ResolveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ResolveError::Selector { path, error } => write!(f, "{path}: {error}"),
            ResolveError::Manifest { path, error } => write!(f, "{path}: {error}"),
            ResolveError::LibraryIdMismatch {
                path,
                declared,
                found,
            } => write!(
                f,
                "{path}: 선언한 library id {declared}와 저장소의 project id {found}가 다릅니다"
            ),
            ResolveError::Cycle { path, node } => {
                write!(f, "의존성 순환: {path} (다시 도달한 node {node})")
            }
        }
    }
}

impl std::error::Error for ResolveError {}

/// 탐색 stack frame: 한 부모의 선언 목록과 다음 처리 위치.
struct Frame {
    parent: Option<DependencyNodeKey>,
    path: DependencyPath,
    declarations: Vec<DependencyDeclaration>,
    next: usize,
}

/// 사용 프로젝트 선언에서 전이 의존성 그래프를 만듭니다.
///
/// 같은 `(repository 비교 키, 선택자)`는 한 번만 해석합니다(세션 memo).
pub fn resolve_dependency_graph<S, M>(
    root: &[DependencyDeclaration],
    selectors: &mut S,
    manifests: &mut M,
) -> Result<DependencyGraph, ResolveError>
where
    S: SelectorResolver + ?Sized,
    M: LibraryManifestSource + ?Sized,
{
    let mut graph = DependencyGraph::default();
    let mut memo: BTreeMap<(String, VersionSelector), CommitId> = BTreeMap::new();
    let mut stack = vec![Frame {
        parent: None,
        path: DependencyPath::root(),
        declarations: root.to_vec(),
        next: 0,
    }];

    while let Some(frame) = stack.last_mut() {
        let Some(declaration) = frame.declarations.get(frame.next).cloned() else {
            stack.pop();
            continue;
        };
        frame.next += 1;
        let parent = frame.parent.clone();
        let path = frame.path.child(&declaration.name);

        let memo_key = (
            declaration.repository.comparison_key(),
            declaration.version.clone(),
        );
        let commit = match memo.get(&memo_key) {
            Some(commit) => commit.clone(),
            None => {
                let commit = selectors
                    .resolve(&declaration.repository, &declaration.version)
                    .map_err(|error| ResolveError::Selector {
                        path: path.clone(),
                        error,
                    })?;
                memo.insert(memo_key, commit.clone());
                commit
            }
        };
        let key = DependencyNodeKey::new(declaration.library_id, commit);

        // 순환: 현재 탐색 체인(stack의 부모들)에 같은 node가 있으면 전체 경로와 함께 실패합니다.
        // 체인 밖에서 이미 해석된 node는 아래 dedup으로 재사용합니다(diamond).
        if stack.iter().any(|f| f.parent.as_ref() == Some(&key)) {
            return Err(ResolveError::Cycle { path, node: key });
        }

        graph.edges.push(DependencyEdge {
            parent: parent.clone(),
            child: key.clone(),
            path: path.clone(),
            repository: declaration.repository.clone(),
            requested: declaration.version.clone(),
        });
        if let Some(parent) = &parent {
            if let Some(node) = graph.nodes.get_mut(parent) {
                node.dependencies.insert(key.clone());
            }
        }
        if graph.nodes.contains_key(&key) {
            // 같은 resolved node: 재사용하고 하위는 다시 탐색하지 않습니다.
            continue;
        }

        let manifest = manifests
            .manifest_at(&declaration.repository, &key.commit)
            .map_err(|error| ResolveError::Manifest {
                path: path.clone(),
                error,
            })?;
        if manifest.library_id != declaration.library_id {
            return Err(ResolveError::LibraryIdMismatch {
                path,
                declared: declaration.library_id,
                found: manifest.library_id,
            });
        }
        graph.nodes.insert(
            key.clone(),
            DependencyNode {
                key: key.clone(),
                schema_version: manifest.schema_version,
                dependencies: Default::default(),
            },
        );
        stack.push(Frame {
            parent: Some(key),
            path,
            declarations: manifest.dependencies,
            next: 0,
        });
    }
    // dedup된 node 하위 edge 경로를 선언 순서와 무관하게 고정합니다(XV.2.6).
    graph.canonicalize_paths();
    Ok(graph)
}
