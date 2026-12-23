//! 의존성 resolver 그래프 (XV.2).
//!
//! node는 [`DependencyNodeKey`](LibraryId + 해석된 exact commit)로 식별합니다. 같은 library의 여러
//! 버전은 서로 다른 node입니다(아키텍처 30.3 "여러 버전 동시 로드", 자동 단일 버전 통합 금지).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::declaration::{CommitId, LibraryId, LogicalName, RepositoryUrl, VersionSelector};
use crate::selection::LockPin;

/// 해석된 의존성 node 식별자(XV.2.1).
///
/// 정렬은 LibraryId → commit 순서입니다. 같은 LibraryId라도 commit이 다르면 다른 key입니다.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DependencyNodeKey {
    /// 라이브러리 식별자.
    pub library_id: LibraryId,
    /// 해석된 exact commit.
    pub commit: CommitId,
}

impl DependencyNodeKey {
    /// key를 만듭니다.
    pub fn new(library_id: LibraryId, commit: CommitId) -> DependencyNodeKey {
        DependencyNodeKey { library_id, commit }
    }

    /// lock pin의 node key.
    pub fn of_pin(pin: &LockPin) -> DependencyNodeKey {
        DependencyNodeKey::new(pin.library_id, pin.commit.clone())
    }
}

impl fmt::Display for DependencyNodeKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.library_id, self.commit)
    }
}

/// 사용 프로젝트 root에서 한 의존성까지의 logical name 경로(XV.2.2).
///
/// 첫 요소는 사용 프로젝트 `stellar.yaml`의 선언, 이후 요소는 각 library의 전이 선언입니다.
/// 정렬은 요소별 사전식입니다.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DependencyPath(Vec<LogicalName>);

impl DependencyPath {
    /// 빈 경로(사용 프로젝트 root).
    pub fn root() -> DependencyPath {
        DependencyPath(Vec::new())
    }

    /// 요소 목록으로 만듭니다.
    pub fn from_names(names: Vec<LogicalName>) -> DependencyPath {
        DependencyPath(names)
    }

    /// 끝에 이름을 붙인 새 경로.
    pub fn child(&self, name: &LogicalName) -> DependencyPath {
        let mut names = self.0.clone();
        names.push(name.clone());
        DependencyPath(names)
    }

    /// 요소.
    pub fn names(&self) -> &[LogicalName] {
        &self.0
    }

    /// 마지막 요소(root면 `None`).
    pub fn last(&self) -> Option<&LogicalName> {
        self.0.last()
    }

    /// 요소 수.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// root 경로인지.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Display for DependencyPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            return f.write_str("<root>");
        }
        for (i, name) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str(" > ")?;
            }
            f.write_str(name.as_str())?;
        }
        Ok(())
    }
}

/// 의존성 edge 하나: 부모(사용 프로젝트 root 또는 library node)의 선언 한 건(XV.2.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyEdge {
    /// 부모 node(`None`이면 사용 프로젝트 root).
    pub parent: Option<DependencyNodeKey>,
    /// 해석된 자식 node.
    pub child: DependencyNodeKey,
    /// root에서 자식까지의 경로(마지막 요소 = 부모가 선언한 logical name).
    pub path: DependencyPath,
    /// 부모가 선언한 repository.
    pub repository: RepositoryUrl,
    /// 부모가 선언한 선택자.
    pub requested: VersionSelector,
}

/// 해석된 library node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyNode {
    /// node key.
    pub key: DependencyNodeKey,
    /// 해당 commit의 library 매니페스트 schema version.
    pub schema_version: u32,
    /// 직접 의존하는 node(전이 의존성, 정렬·중복 제거).
    pub dependencies: BTreeSet<DependencyNodeKey>,
}

/// resolver 그래프. 같은 key의 node는 하나만 존재하고(dedup), edge는 도달한 경로마다 기록합니다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DependencyGraph {
    pub(crate) nodes: BTreeMap<DependencyNodeKey, DependencyNode>,
    pub(crate) edges: Vec<DependencyEdge>,
}

impl DependencyGraph {
    /// node 조회.
    pub fn node(&self, key: &DependencyNodeKey) -> Option<&DependencyNode> {
        self.nodes.get(key)
    }

    /// 모든 node(key 순).
    pub fn nodes(&self) -> impl Iterator<Item = &DependencyNode> {
        self.nodes.values()
    }

    /// node 수.
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// 모든 edge(해석 순서).
    pub fn edges(&self) -> &[DependencyEdge] {
        &self.edges
    }

    /// 특정 node로 들어오는 edge.
    pub fn edges_to<'a>(
        &'a self,
        key: &'a DependencyNodeKey,
    ) -> impl Iterator<Item = &'a DependencyEdge> + 'a {
        self.edges.iter().filter(move |e| &e.child == key)
    }

    /// edge 경로를 선언 순서와 무관한 canonical 경로로 다시 씁니다(XV.2.6).
    ///
    /// dedup된 node의 하위 edge는 처음 도달한 경로를 물려받으므로 탐색 순서에 따라 달라질 수
    /// 있습니다. 각 node의 canonical 경로를 root에서의 최소 경로(길이 → 사전식)로 정하고, edge
    /// 경로를 `canonical(부모) + 선언 이름`으로 바꿉니다. edge 집합(부모, 이름, 자식)은 각 node를
    /// 한 번만 전개하므로 선언 순서와 무관하고, 따라서 결과 경로도 결정적입니다.
    pub(crate) fn canonicalize_paths(&mut self) {
        let mut children: BTreeMap<Option<&DependencyNodeKey>, Vec<usize>> = BTreeMap::new();
        for (i, edge) in self.edges.iter().enumerate() {
            children.entry(edge.parent.as_ref()).or_default().push(i);
        }
        let mut best: BTreeMap<DependencyNodeKey, DependencyPath> = BTreeMap::new();
        let mut queue: BTreeSet<(usize, DependencyPath, DependencyNodeKey)> = BTreeSet::new();
        let push = |queue: &mut BTreeSet<_>, prefix: &DependencyPath, edge: &DependencyEdge| {
            if let Some(name) = edge.path.last() {
                let path = prefix.child(name);
                queue.insert((path.len(), path, edge.child.clone()));
            }
        };
        for &i in children.get(&None).into_iter().flatten() {
            push(&mut queue, &DependencyPath::root(), &self.edges[i]);
        }
        // (길이, 경로) 최소 우선 — 경로를 늘리면 항상 커지므로 처음 확정된 경로가 최소입니다.
        while let Some((_, path, node)) = queue.pop_first() {
            if best.contains_key(&node) {
                continue;
            }
            for &i in children.get(&Some(&node)).into_iter().flatten() {
                if !best.contains_key(&self.edges[i].child) {
                    push(&mut queue, &path, &self.edges[i]);
                }
            }
            best.insert(node, path);
        }
        for edge in &mut self.edges {
            let prefix = match &edge.parent {
                None => Some(DependencyPath::root()),
                Some(parent) => best.get(parent).cloned(),
            };
            if let (Some(prefix), Some(name)) = (prefix, edge.path.last().cloned()) {
                edge.path = prefix.child(&name);
            }
        }
    }

    /// resolver 결과를 LibraryId → commit → dependency path 순으로 정렬한 entry 목록(XV.2.6).
    ///
    /// edge 하나가 entry 하나입니다(같은 library가 서로 다른 경로·버전으로 여러 번 등장 가능).
    pub fn sorted_entries(&self) -> Vec<ResolvedEntry> {
        let mut entries: Vec<ResolvedEntry> = self
            .edges
            .iter()
            .map(|edge| {
                let node = self.nodes.get(&edge.child);
                ResolvedEntry {
                    key: edge.child.clone(),
                    path: edge.path.clone(),
                    requested: edge.requested.clone(),
                    repository: edge.repository.clone(),
                    schema_version: node.map(|n| n.schema_version).unwrap_or_default(),
                    dependencies: node
                        .map(|n| n.dependencies.iter().cloned().collect())
                        .unwrap_or_default(),
                }
            })
            .collect();
        entries.sort_by(|a, b| {
            (&a.key.library_id, &a.key.commit, &a.path).cmp(&(
                &b.key.library_id,
                &b.key.commit,
                &b.path,
            ))
        });
        entries
    }

    /// 같은 LibraryId의 resolved commit이 둘 이상인 library마다 경고 하나(XV.2.5).
    ///
    /// 다중 버전은 오류가 아닙니다(아키텍처 30.3: 버전별 격리, 자동 단일 버전 통합 금지). 결과는
    /// LibraryId 순, 각 경고의 버전은 commit 순, 경로는 경로 순으로 정렬합니다.
    pub fn duplicate_library_versions(&self) -> Vec<DuplicateLibraryVersionWarning> {
        let mut by_library: BTreeMap<LibraryId, Vec<&DependencyNodeKey>> = BTreeMap::new();
        for key in self.nodes.keys() {
            by_library.entry(key.library_id).or_default().push(key);
        }
        by_library
            .into_iter()
            .filter(|(_, keys)| keys.len() > 1)
            .map(|(library_id, keys)| DuplicateLibraryVersionWarning {
                library_id,
                versions: keys
                    .into_iter()
                    .map(|key| {
                        let mut paths: Vec<DependencyPath> =
                            self.edges_to(key).map(|e| e.path.clone()).collect();
                        paths.sort();
                        paths.dedup();
                        DuplicateVersion {
                            commit: key.commit.clone(),
                            paths,
                        }
                    })
                    .collect(),
            })
            .collect()
    }
}

/// 정렬된 resolver 결과 한 건(lockfile resolved entry의 원천, XV.2.6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedEntry {
    /// resolved node.
    pub key: DependencyNodeKey,
    /// canonical dependency path.
    pub path: DependencyPath,
    /// 선언 선택자.
    pub requested: VersionSelector,
    /// 선언 repository.
    pub repository: RepositoryUrl,
    /// commit 매니페스트 schema version.
    pub schema_version: u32,
    /// 직접 의존 node(전이 의존성, 정렬).
    pub dependencies: Vec<DependencyNodeKey>,
}

/// 다중 버전 경고의 버전 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateVersion {
    /// resolved commit.
    pub commit: CommitId,
    /// 이 버전에 도달한 dependency path(정렬).
    pub paths: Vec<DependencyPath>,
}

/// 같은 LibraryId가 여러 resolved commit으로 그래프에 존재함(경고, XV.2.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateLibraryVersionWarning {
    /// library 식별자.
    pub library_id: LibraryId,
    /// 버전별 commit과 경로(commit 순).
    pub versions: Vec<DuplicateVersion>,
}

impl fmt::Display for DuplicateLibraryVersionWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "library {}가 {}개 버전으로 함께 로드됩니다",
            self.library_id,
            self.versions.len()
        )?;
        for version in &self.versions {
            let paths: Vec<String> = version.paths.iter().map(ToString::to_string).collect();
            write!(f, "; {} ← {}", version.commit, paths.join(", "))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::declaration::RefName;
    use stellar_core_types::ids::StableId;

    fn key(library: u64, commit: &str) -> DependencyNodeKey {
        DependencyNodeKey::new(
            LibraryId::from_stable_id(StableId::new_v7(1, 1, library)),
            commit.repeat(20).parse().unwrap(),
        )
    }

    /// 같은 library의 다른 commit만 경고 하나가 되고, 경고는 버전마다 도달한 경로를 담습니다.
    #[test]
    fn two_versions_of_one_library_yield_exactly_one_warning() {
        let (old, new, other) = (key(1, "a1"), key(1, "b2"), key(2, "c3"));
        let mut graph = DependencyGraph::default();
        for (name, child) in [("old", &old), ("new", &new), ("other", &other)] {
            graph.nodes.insert(
                child.clone(),
                DependencyNode {
                    key: child.clone(),
                    schema_version: 1,
                    dependencies: BTreeSet::new(),
                },
            );
            graph.edges.push(DependencyEdge {
                parent: None,
                child: child.clone(),
                path: DependencyPath::root().child(&LogicalName::new(name).unwrap()),
                repository: RepositoryUrl::new("https://example.invalid/a.git").unwrap(),
                requested: VersionSelector::Tag(RefName::new(name).unwrap()),
            });
        }
        let warnings = graph.duplicate_library_versions();
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].library_id, old.library_id);
        let versions: Vec<_> = warnings[0]
            .versions
            .iter()
            .map(|v| (v.commit.clone(), v.paths[0].to_string()))
            .collect();
        assert_eq!(
            versions,
            [(old.commit, "old".to_string()), (new.commit, "new".into())]
        );
    }
}
