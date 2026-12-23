//! 접근성 트리 (IX.8.2).
//!
//! [`AccessibilityTree`]는 시각 tree와 **별도의** parent/child 관계를 가집니다. 접근성 의미에 맞게 시각 계층을
//! 건너뛰거나 다시 묶을 수 있습니다(예: Button 합성 Radio를 radio group 아래에 직접 둠, 기술 아키텍처 §18).
//! 대신 각 접근성 node는 **정확히 하나의** source(시각 node)를 가집니다.
//!
//! - node는 source StableId를 key로 저장합니다. 한 source에서 접근성 node가 둘 생길 수 없고(삽입 시
//!   [`TreeError::DuplicateSource`]), node 하나는 source 하나만 가집니다.
//! - [`AccessibilityTree::validate`]는 source가 시각 tree에 없으면(orphan source) 오류를 냅니다. 시각 tree는
//!   [`SourceIndex`]로 조회합니다.
//! - [`AccessibilityTree::validate_structure`]는 접근성 관계가 forest인지 검사합니다: 없는 자식, 중복 자식,
//!   부모 둘 이상, 부모가 있는 root, 중복 root, cycle, root에서 도달 불가.
//! - cycle은 강결합 요소(Tarjan)마다 대표 cycle **하나**로 보고합니다: 요소에서 StableId가 가장 작은 node에서
//!   시작하는 최단 cycle(자식 목록 순 BFS). back edge마다 경로를 복사하지 않으므로, 형식만 맞는 임의 입력
//!   ([`AccessibilityTree::from_bytes`])에서도 시간·보고 크기가 node·간선 수에 비례합니다.
//!
//! 검사는 모두 반복(비재귀) 순회이며 node·간선을 StableId·목록 순으로 방문해 결과가 결정론적입니다.
//!
//! canonical binary 형식:
//!
//! ```text
//! tree := version:u16 (= 1) ++ count:u32 ++ root[16]*
//!         ++ count:u32 ++ (node ++ count:u32 ++ child[16]*)*   (node source 오름차순, 중복 없음)
//! ```
//!
//! `node`는 [`AccessibilityNode`] 본문 형식(IX.8.1)입니다. 디코더는 형식만 검사하고 관계 유효성은
//! `validate`가 맡습니다.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use stellar_core_types::ids::StableId;

use crate::codec::{put_count, put_id, put_u16, CodecError, Reader};
use crate::node::AccessibilityNode;

/// tree binary 형식 버전.
pub const TREE_FORMAT_VERSION: u16 = 1;

/// 시각 tree의 node 존재 조회.
pub trait SourceIndex {
    /// 시각 tree에 `id` node가 있는지.
    fn contains_source(&self, id: StableId) -> bool;
}

impl SourceIndex for BTreeSet<StableId> {
    fn contains_source(&self, id: StableId) -> bool {
        self.contains(&id)
    }
}

/// tree 변경 오류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeError {
    /// 같은 source의 접근성 node가 이미 있습니다.
    DuplicateSource {
        /// source.
        source: StableId,
    },
}

impl fmt::Display for TreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TreeError::DuplicateSource { source } => {
                write!(f, "source {source}의 접근성 node가 이미 있습니다")
            }
        }
    }
}

impl std::error::Error for TreeError {}

/// tree 유효성 문제.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeIssue {
    /// 접근성 node의 source가 시각 tree에 없습니다.
    OrphanSource {
        /// 접근성 node(source).
        node: StableId,
    },
    /// root 또는 자식 목록이 없는 접근성 node를 가리킵니다.
    MissingNode {
        /// 가리키는 부모(root 목록이면 `None`).
        parent: Option<StableId>,
        /// 없는 node.
        node: StableId,
    },
    /// 한 부모의 자식 목록에 같은 node가 두 번 있습니다.
    DuplicateChild {
        /// 부모.
        parent: StableId,
        /// 자식.
        child: StableId,
    },
    /// root 목록에 같은 node가 두 번 있습니다.
    DuplicateRoot {
        /// root.
        node: StableId,
    },
    /// node의 부모가 둘 이상입니다.
    MultipleParents {
        /// node.
        node: StableId,
        /// 부모(StableId 오름차순).
        parents: Vec<StableId>,
    },
    /// root가 부모를 가집니다.
    RootHasParent {
        /// root.
        node: StableId,
        /// 부모.
        parent: StableId,
    },
    /// parent/child cycle. 강결합 요소마다 하나이며, 요소에서 StableId가 가장 작은 node에서 시작하는 최단
    /// cycle입니다. 경로는 시작 node로 끝납니다(예: `[a, b, a]`).
    Cycle {
        /// cycle 경로.
        path: Vec<StableId>,
    },
    /// 자식 목록의 부모가 접근성 tree에 없습니다.
    MissingParent {
        /// 없는 부모.
        parent: StableId,
    },
    /// root에서 도달할 수 없는 node([`TreeIssue::Cycle`] 경로에 있는 node는 cycle로만 보고).
    Unreachable {
        /// node.
        node: StableId,
    },
}

impl fmt::Display for TreeIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TreeIssue::OrphanSource { node } => {
                write!(f, "접근성 node {node}의 source가 시각 tree에 없습니다")
            }
            TreeIssue::MissingNode { parent, node } => match parent {
                Some(parent) => write!(f, "부모 {parent}의 자식 {node}가 접근성 tree에 없습니다"),
                None => write!(f, "root {node}가 접근성 tree에 없습니다"),
            },
            TreeIssue::MissingParent { parent } => {
                write!(f, "자식 목록의 부모 {parent}가 접근성 tree에 없습니다")
            }
            TreeIssue::DuplicateChild { parent, child } => {
                write!(f, "부모 {parent}의 자식 목록에 {child}가 중복됩니다")
            }
            TreeIssue::DuplicateRoot { node } => write!(f, "root 목록에 {node}가 중복됩니다"),
            TreeIssue::MultipleParents { node, parents } => {
                write!(f, "접근성 node {node}의 부모가 {}개입니다", parents.len())
            }
            TreeIssue::RootHasParent { node, parent } => {
                write!(f, "root {node}가 부모 {parent}를 가집니다")
            }
            TreeIssue::Cycle { path } => {
                write!(
                    f,
                    "접근성 parent/child cycle(길이 {})",
                    path.len().saturating_sub(1)
                )
            }
            TreeIssue::Unreachable { node } => {
                write!(f, "접근성 node {node}는 root에서 도달할 수 없습니다")
            }
        }
    }
}

/// 강결합 요소 분해 결과([`AccessibilityTree::components`]). node는 dense index(StableId 오름차순 위치)로
/// 가리킵니다.
pub(crate) struct Components {
    /// dense index → node StableId(오름차순).
    pub(crate) ids: Vec<StableId>,
    /// dense index → 자식 dense index(자식 목록 순, 접근성 node가 없는 자식 제외).
    pub(crate) adjacency: Vec<Vec<usize>>,
    /// dense index → 요소 번호.
    pub(crate) component: Vec<usize>,
    /// 요소 번호 → 구성 dense index. 역위상 순서: 한 요소에서 도달하는 다른 요소는 항상 그 요소보다 앞에 옵니다.
    pub(crate) members: Vec<Vec<usize>>,
}

/// 접근성 트리: source StableId → node, 접근성 parent/child 관계, root 목록.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AccessibilityTree {
    roots: Vec<StableId>,
    nodes: BTreeMap<StableId, AccessibilityNode>,
    children: BTreeMap<StableId, Vec<StableId>>,
}

impl AccessibilityTree {
    /// 빈 tree.
    pub fn new() -> AccessibilityTree {
        AccessibilityTree::default()
    }

    /// node를 추가합니다. 같은 source의 node가 이미 있으면 거부합니다.
    pub fn insert(&mut self, node: AccessibilityNode) -> Result<(), TreeError> {
        if self.nodes.contains_key(&node.source) {
            return Err(TreeError::DuplicateSource {
                source: node.source,
            });
        }
        self.nodes.insert(node.source, node);
        Ok(())
    }

    /// root 목록 끝에 추가합니다(검사는 [`AccessibilityTree::validate_structure`]).
    pub fn push_root(&mut self, node: StableId) {
        self.roots.push(node);
    }

    /// `parent`의 자식 목록 끝에 추가합니다(검사는 [`AccessibilityTree::validate_structure`]).
    pub fn push_child(&mut self, parent: StableId, child: StableId) {
        self.children.entry(parent).or_default().push(child);
    }

    /// `parent`의 자식 목록을 바꿉니다.
    pub fn set_children(&mut self, parent: StableId, children: Vec<StableId>) {
        if children.is_empty() {
            self.children.remove(&parent);
        } else {
            self.children.insert(parent, children);
        }
    }

    /// root 목록.
    pub fn roots(&self) -> &[StableId] {
        &self.roots
    }

    /// node.
    pub fn node(&self, source: StableId) -> Option<&AccessibilityNode> {
        self.nodes.get(&source)
    }

    /// node(수정 가능).
    pub fn node_mut(&mut self, source: StableId) -> Option<&mut AccessibilityNode> {
        self.nodes.get_mut(&source)
    }

    /// node 목록(source 오름차순).
    pub fn nodes(&self) -> impl Iterator<Item = &AccessibilityNode> + '_ {
        self.nodes.values()
    }

    /// 자식 목록(없으면 빈 slice).
    pub fn children(&self, parent: StableId) -> &[StableId] {
        self.children.get(&parent).map(Vec::as_slice).unwrap_or(&[])
    }

    /// node 수.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// 비어 있는지.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// 자식 → 첫 부모(자식 목록 순회 순서상 처음 나온 부모). 부모 둘 이상은 검사가 보고합니다.
    pub fn parents(&self) -> BTreeMap<StableId, StableId> {
        let mut parents = BTreeMap::new();
        for (parent, children) in &self.children {
            for child in children {
                parents.entry(*child).or_insert(*parent);
            }
        }
        parents
    }

    /// 관계와 source를 모두 검사합니다. 빈 목록이면 유효합니다.
    pub fn validate(&self, sources: &dyn SourceIndex) -> Vec<TreeIssue> {
        let mut issues: Vec<TreeIssue> = self
            .nodes
            .keys()
            .filter(|source| !sources.contains_source(**source))
            .map(|source| TreeIssue::OrphanSource { node: *source })
            .collect();
        issues.extend(self.validate_structure());
        issues
    }

    /// 접근성 parent/child 관계가 forest인지 검사합니다. 빈 목록이면 유효합니다.
    pub fn validate_structure(&self) -> Vec<TreeIssue> {
        let mut issues = Vec::new();

        // root 목록: 없는 node·중복.
        let mut seen_roots = BTreeSet::new();
        for root in &self.roots {
            if !self.nodes.contains_key(root) {
                issues.push(TreeIssue::MissingNode {
                    parent: None,
                    node: *root,
                });
            }
            if !seen_roots.insert(*root) {
                issues.push(TreeIssue::DuplicateRoot { node: *root });
            }
        }

        // 자식 목록: 없는 부모·자식, 중복 자식, 부모 수.
        let mut parents_of: BTreeMap<StableId, BTreeSet<StableId>> = BTreeMap::new();
        for (parent, children) in &self.children {
            if !self.nodes.contains_key(parent) {
                issues.push(TreeIssue::MissingParent { parent: *parent });
            }
            let mut seen = BTreeSet::new();
            for child in children {
                if !self.nodes.contains_key(child) {
                    issues.push(TreeIssue::MissingNode {
                        parent: Some(*parent),
                        node: *child,
                    });
                }
                if !seen.insert(*child) {
                    issues.push(TreeIssue::DuplicateChild {
                        parent: *parent,
                        child: *child,
                    });
                }
                parents_of.entry(*child).or_default().insert(*parent);
            }
        }
        for (node, parents) in &parents_of {
            if parents.len() > 1 {
                issues.push(TreeIssue::MultipleParents {
                    node: *node,
                    parents: parents.iter().copied().collect(),
                });
            }
            if seen_roots.contains(node) {
                if let Some(parent) = parents.iter().next() {
                    issues.push(TreeIssue::RootHasParent {
                        node: *node,
                        parent: *parent,
                    });
                }
            }
        }

        // cycle: 강결합 요소마다 대표 cycle 하나(반복 Tarjan + BFS).
        let cycles = self.find_cycles();
        let in_cycle: BTreeSet<StableId> = cycles.iter().flatten().copied().collect();
        issues.extend(cycles.into_iter().map(|path| TreeIssue::Cycle { path }));

        // 도달성: root에서 반복 순회.
        let reachable = self.reachable_from_roots();
        for node in self.nodes.keys() {
            if !reachable.contains(node) && !in_cycle.contains(node) {
                issues.push(TreeIssue::Unreachable { node: *node });
            }
        }
        issues
    }

    /// root에서 도달 가능한 node 집합(반복 순회, 방문 집합으로 cycle에도 종료).
    pub(crate) fn reachable_from_roots(&self) -> BTreeSet<StableId> {
        let mut reachable = BTreeSet::new();
        let mut stack: Vec<StableId> = self.roots.iter().rev().copied().collect();
        while let Some(node) = stack.pop() {
            if !self.nodes.contains_key(&node) || !reachable.insert(node) {
                continue;
            }
            stack.extend(self.children(node).iter().rev().copied());
        }
        reachable
    }

    /// 강결합 요소 분해(Tarjan, 반복). 시간·메모리는 node·간선 수에 비례합니다.
    pub(crate) fn components(&self) -> Components {
        const UNSEEN: usize = usize::MAX;
        let ids: Vec<StableId> = self.nodes.keys().copied().collect();
        let adjacency: Vec<Vec<usize>> = ids
            .iter()
            .map(|id| {
                self.children(*id)
                    .iter()
                    .filter_map(|child| ids.binary_search(child).ok())
                    .collect()
            })
            .collect();
        let count = ids.len();
        let mut order = vec![UNSEEN; count];
        let mut low = vec![0; count];
        let mut on_stack = vec![false; count];
        let mut component = vec![UNSEEN; count];
        let mut members: Vec<Vec<usize>> = Vec::new();
        let mut pending: Vec<usize> = Vec::new();
        let mut next = 0;
        for start in 0..count {
            if order[start] != UNSEEN {
                continue;
            }
            order[start] = next;
            low[start] = next;
            next += 1;
            pending.push(start);
            on_stack[start] = true;
            // (node, 다음에 볼 자식 index)
            let mut frames: Vec<(usize, usize)> = vec![(start, 0)];
            while let Some(frame) = frames.last_mut() {
                let (node, edge) = *frame;
                if let Some(&child) = adjacency[node].get(edge) {
                    frame.1 += 1;
                    if order[child] == UNSEEN {
                        order[child] = next;
                        low[child] = next;
                        next += 1;
                        pending.push(child);
                        on_stack[child] = true;
                        frames.push((child, 0));
                    } else if on_stack[child] {
                        low[node] = low[node].min(order[child]);
                    }
                    continue;
                }
                frames.pop();
                if let Some(&(parent, _)) = frames.last() {
                    low[parent] = low[parent].min(low[node]);
                }
                if low[node] == order[node] {
                    let number = members.len();
                    let mut group = Vec::new();
                    while let Some(member) = pending.pop() {
                        on_stack[member] = false;
                        component[member] = number;
                        group.push(member);
                        if member == node {
                            break;
                        }
                    }
                    members.push(group);
                }
            }
        }
        Components {
            ids,
            adjacency,
            component,
            members,
        }
    }

    /// 강결합 요소마다 대표 cycle 하나(시작 node StableId 순). 시작 node는 요소에서 StableId가 가장 작은 node이고,
    /// 경로는 자식 목록 순 BFS로 찾은 최단 cycle입니다. 보고 크기는 node 수에 비례합니다.
    fn find_cycles(&self) -> Vec<Vec<StableId>> {
        const NONE: usize = usize::MAX;
        let Components {
            ids,
            adjacency,
            component,
            members,
        } = self.components();
        let mut starts: Vec<usize> = members
            .iter()
            .filter_map(|group| {
                let start = *group.iter().min()?;
                (group.len() > 1 || adjacency[start].contains(&start)).then_some(start)
            })
            .collect();
        starts.sort_unstable();
        // BFS 이전 node. 요소끼리 겹치지 않으므로 배열 하나를 같이 씁니다.
        let mut previous = vec![NONE; ids.len()];
        let mut cycles = Vec::with_capacity(starts.len());
        for start in starts {
            let own = component[start];
            previous[start] = start;
            let mut queue = VecDeque::from([start]);
            let mut closing = None;
            'search: while let Some(node) = queue.pop_front() {
                for &child in &adjacency[node] {
                    if child == start {
                        closing = Some(node);
                        break 'search;
                    }
                    if component[child] == own && previous[child] == NONE {
                        previous[child] = node;
                        queue.push_back(child);
                    }
                }
            }
            // 강결합 요소라 항상 찾지만, 못 찾으면 보고하지 않습니다(panic 없음).
            let Some(mut node) = closing else {
                continue;
            };
            let mut reversed = Vec::new();
            while node != start {
                reversed.push(ids[node]);
                node = previous[node];
            }
            let mut path = Vec::with_capacity(reversed.len() + 2);
            path.push(ids[start]);
            path.extend(reversed.into_iter().rev());
            path.push(ids[start]);
            cycles.push(path);
        }
        cycles
    }

    /// canonical bytes. 자식 목록은 부모 node에 속해 기록되므로, 접근성 node가 없는 부모의 자식
    /// 목록([`TreeIssue::MissingParent`])은 기록하지 않습니다.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        put_u16(&mut buf, TREE_FORMAT_VERSION);
        put_count(&mut buf, self.roots.len());
        for root in &self.roots {
            put_id(&mut buf, *root);
        }
        put_count(&mut buf, self.nodes.len());
        for (source, node) in &self.nodes {
            node.encode_into(&mut buf);
            let children = self.children(*source);
            put_count(&mut buf, children.len());
            for child in children {
                put_id(&mut buf, *child);
            }
        }
        buf
    }

    /// [`AccessibilityTree::to_bytes`]의 역. 형식만 검사합니다(관계 유효성은 `validate`).
    pub fn from_bytes(bytes: &[u8]) -> Result<AccessibilityTree, CodecError> {
        let mut reader = Reader::new(bytes);
        if reader.u16()? != TREE_FORMAT_VERSION {
            return Err(CodecError::new("지원하지 않는 tree 형식 버전"));
        }
        let mut tree = AccessibilityTree::new();
        let root_count = reader.count(16)?;
        for _ in 0..root_count {
            tree.roots.push(reader.id()?);
        }
        let node_count = reader.count(16)?;
        let mut previous: Option<StableId> = None;
        for _ in 0..node_count {
            let node = AccessibilityNode::decode_from(&mut reader)?;
            if previous.is_some_and(|p| p >= node.source) {
                return Err(CodecError::new("node source가 오름차순이 아님"));
            }
            previous = Some(node.source);
            let source = node.source;
            let child_count = reader.count(16)?;
            let mut children = Vec::with_capacity(child_count);
            for _ in 0..child_count {
                children.push(reader.id()?);
            }
            tree.nodes.insert(source, node);
            tree.set_children(source, children);
        }
        reader.expect_end()?;
        if tree.to_bytes() != bytes {
            return Err(CodecError::new("canonical 형식이 아님"));
        }
        Ok(tree)
    }
}
