//! 통합 binding dependency graph (VIII.6.2).
//!
//! 토큰·속성·Component Property·환경 입력을 하나의 node 타입 [`DependencyNode`]로 표현합니다(아키텍처 §14.2
//! `ValueNode`). 간선 `a → b`는 "a의 값이 b를 읽는다"(a가 b에 의존)입니다.
//!
//! - 토큰 node는 그 토큰 정의가 값을 만들고(producer = [`Producer::Token`]), default expression의 참조로 간선을 냅니다.
//! - 속성 node는 그 속성을 target으로 하는 binding이 값을 만들고(producer = [`Producer::Binding`]), binding source의
//!   참조로 간선을 냅니다. binding이 없는 속성은 외부에서 값이 주어지는 source node입니다.
//! - Component Property와 환경 입력 node는 binding graph 밖에서 값이 주어지는 source node입니다(producer 없음).
//! - Context(XXX.7.3, ADR-0099): [`DependencyNode::ContextKey`]는 key default 값이고(producer =
//!   [`Producer::ContextDefault`]), [`DependencyNode::ContextProvision`]은 provision 하나의 인스턴스 chain별 값입니다
//!   (producer = [`Producer::ContextProvision`]). 표현식의 `Context(K)` 참조는 소비 지점마다 해석 결과로 연결합니다
//!   ([`crate::context`]). 해석 정보 없이 만든 graph에서는 `Context(K)`가 key node(default)로 연결됩니다.
//!
//! node는 [`DependencyNode`] 정렬 순서로 [`NodeIndex`]를 받으므로 index 순서 = node 정렬 순서이고, 간선 목록도 index
//! 오름차순입니다. 같은 입력은 항상 같은 graph가 됩니다. 인접 목록은 index 기반 `Vec`이라 대규모 graph(VIII.9.1)에서도
//! 순회가 가볍습니다.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use stellar_core_types::ids::StableId;
use stellar_core_types::property::PropertyPath;
use stellar_core_types::reference::TokenRef;
use stellar_expressions::ast::{EnvironmentKey, ReferenceTarget};

use crate::binding::{BindingId, BindingSet};
use crate::registry::TokenRegistry;

/// 통합 graph의 node.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DependencyNode {
    /// 디자인 토큰.
    Token(TokenRef),
    /// 속성 값.
    Property(PropertyPath),
    /// Component Property(StableId).
    ComponentProperty(StableId),
    /// 환경 입력.
    Environment(EnvironmentKey),
    /// ContextKey의 default 값(XXX.7.3). 값은 key StableId입니다.
    ContextKey(StableId),
    /// ContextProvision 하나가 인스턴스 chain 한 곳에서 내는 값(XXX.7.3).
    ContextProvision(ContextProvisionNode),
}

/// ContextProvision 값 node의 식별: provision StableId와 provider node를 펼친 인스턴스 chain(scene 인스턴스부터
/// 바깥 → 안쪽, scene node에 붙은 provision이면 빈 chain). 정의 tree node에 붙은 provision은 인스턴스마다 값이 다를
/// 수 있어(값 식이 다른 Context·Component Property를 읽음) chain으로 구분합니다.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContextProvisionNode {
    /// provision StableId.
    pub provision: StableId,
    /// provider node를 펼친 인스턴스 chain.
    pub instances: Vec<StableId>,
}

impl DependencyNode {
    /// node 종류.
    pub const fn kind(&self) -> DependencyKind {
        match self {
            DependencyNode::Token(_) => DependencyKind::Token,
            DependencyNode::Property(_) => DependencyKind::Property,
            DependencyNode::ComponentProperty(_) => DependencyKind::ComponentProperty,
            DependencyNode::Environment(_) => DependencyKind::Environment,
            DependencyNode::ContextKey(_) => DependencyKind::ContextKey,
            DependencyNode::ContextProvision(_) => DependencyKind::ContextProvision,
        }
    }

    /// 표현식 참조 대상에 대응하는 node.
    pub fn from_target(target: &ReferenceTarget) -> DependencyNode {
        match target {
            ReferenceTarget::Token(token) => DependencyNode::Token(*token),
            ReferenceTarget::Property(path) => DependencyNode::Property(path.clone()),
            ReferenceTarget::ComponentProperty(id) => DependencyNode::ComponentProperty(*id),
            ReferenceTarget::Environment(key) => DependencyNode::Environment(*key),
            ReferenceTarget::Context(key) => DependencyNode::ContextKey(*key),
        }
    }

    /// node에 대응하는 표현식 참조 대상. provision 값 node는 표현식이 직접 가리키지 않으므로 `None`입니다.
    pub fn to_target(&self) -> Option<ReferenceTarget> {
        Some(match self {
            DependencyNode::Token(token) => ReferenceTarget::Token(*token),
            DependencyNode::Property(path) => ReferenceTarget::Property(path.clone()),
            DependencyNode::ComponentProperty(id) => ReferenceTarget::ComponentProperty(*id),
            DependencyNode::Environment(key) => ReferenceTarget::Environment(*key),
            DependencyNode::ContextKey(key) => ReferenceTarget::Context(*key),
            DependencyNode::ContextProvision(_) => return None,
        })
    }
}

impl fmt::Display for DependencyNode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self, self.to_target()) {
            (_, Some(target)) => write!(f, "{target}"),
            (DependencyNode::ContextProvision(node), None) => {
                write!(f, "context provision {}", node.provision)?;
                for instance in &node.instances {
                    write!(f, " @{instance}")?;
                }
                Ok(())
            }
            (_, None) => f.write_str("?"),
        }
    }
}

/// node 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DependencyKind {
    /// 토큰.
    Token,
    /// 속성.
    Property,
    /// Component Property.
    ComponentProperty,
    /// 환경 입력.
    Environment,
    /// ContextKey default(XXX.7.3).
    ContextKey,
    /// ContextProvision 값(XXX.7.3).
    ContextProvision,
}

/// node 값을 만드는 정의.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Producer {
    /// 토큰 정의의 default expression.
    Token(TokenRef),
    /// 속성을 target으로 하는 binding의 source.
    Binding(BindingId),
    /// orphan binding(VIII.8.1) target 속성의 선언 기본값(VIII.8.2). 값은 orphan의 ID로 구분합니다.
    OrphanDefault(BindingId),
    /// ContextKey의 닫힌 default expression(XXX.7.3). 값은 key StableId입니다.
    ContextDefault(StableId),
    /// ContextProvision의 값 expression(XXX.7.3). 값은 provision StableId입니다.
    ContextProvision(StableId),
}

/// graph 안의 node 번호. node 정렬 순서와 같습니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeIndex(u32);

impl NodeIndex {
    /// 0부터 시작하는 번호.
    pub const fn get(&self) -> usize {
        self.0 as usize
    }
}

/// graph 구성 입력 하나: `node`의 값을 `producer`가 `dependencies`를 읽어 만듭니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProducerRecord {
    /// 값을 받는 node.
    pub node: DependencyNode,
    /// 값을 만드는 정의.
    pub producer: Producer,
    /// 읽는 node.
    pub dependencies: Vec<DependencyNode>,
}

/// graph 구성 오류.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum GraphBuildError {
    /// 같은 node에 producer가 둘 이상 있습니다.
    DuplicateProducer(DependencyNode),
    /// node 수가 `u32` 범위를 넘습니다.
    TooManyNodes,
}

impl fmt::Display for GraphBuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GraphBuildError::DuplicateProducer(node) => {
                write!(f, "node {node}에 producer가 둘 이상 있습니다")
            }
            GraphBuildError::TooManyNodes => f.write_str("node 수가 u32 범위를 넘습니다"),
        }
    }
}

impl std::error::Error for GraphBuildError {}

/// 통합 dependency graph (VIII.6.2).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DependencyGraph {
    nodes: Vec<DependencyNode>,
    index: BTreeMap<DependencyNode, NodeIndex>,
    dependencies: Vec<Vec<NodeIndex>>,
    dependents: Vec<Vec<NodeIndex>>,
    producers: Vec<Option<Producer>>,
    edge_count: usize,
}

impl DependencyGraph {
    /// 토큰 registry와 binding 모음으로 graph를 만듭니다.
    pub fn build(tokens: &TokenRegistry, bindings: &BindingSet) -> DependencyGraph {
        let mut records = Vec::with_capacity(tokens.len() + bindings.len());
        for (_, definition) in tokens.tokens() {
            records.push(ProducerRecord {
                node: DependencyNode::Token(definition.id()),
                producer: Producer::Token(definition.id()),
                dependencies: definition
                    .references()
                    .iter()
                    .map(DependencyNode::from_target)
                    .collect(),
            });
        }
        for binding in bindings.iter() {
            records.push(ProducerRecord {
                node: DependencyNode::Property(binding.target().clone()),
                producer: Producer::Binding(binding.id()),
                dependencies: binding
                    .references()
                    .iter()
                    .map(DependencyNode::from_target)
                    .collect(),
            });
        }
        // 토큰 ID는 registry에서 유일하고 binding target은 BindingSet에서 유일하므로 producer 중복은 없습니다.
        DependencyGraph::from_records(records).unwrap_or_default()
    }

    /// 구성 입력으로 graph를 만듭니다. 한 node에 producer가 둘이면 거부합니다.
    pub fn from_records(records: Vec<ProducerRecord>) -> Result<DependencyGraph, GraphBuildError> {
        let mut all: BTreeSet<&DependencyNode> = BTreeSet::new();
        for record in &records {
            all.insert(&record.node);
            all.extend(record.dependencies.iter());
        }
        if u32::try_from(all.len()).is_err() {
            return Err(GraphBuildError::TooManyNodes);
        }
        let nodes: Vec<DependencyNode> = all.into_iter().cloned().collect();
        let index: BTreeMap<DependencyNode, NodeIndex> = nodes
            .iter()
            .enumerate()
            .map(|(i, node)| (node.clone(), NodeIndex(i as u32)))
            .collect();
        let count = nodes.len();
        let mut dependencies: Vec<Vec<NodeIndex>> = vec![Vec::new(); count];
        let mut producers: Vec<Option<Producer>> = vec![None; count];
        for record in &records {
            let at = index[&record.node].get();
            if producers[at].is_some() {
                return Err(GraphBuildError::DuplicateProducer(record.node.clone()));
            }
            producers[at] = Some(record.producer);
            let mut deps: Vec<NodeIndex> =
                record.dependencies.iter().map(|dep| index[dep]).collect();
            deps.sort_unstable();
            deps.dedup();
            dependencies[at] = deps;
        }
        let mut dependents: Vec<Vec<NodeIndex>> = vec![Vec::new(); count];
        let mut edge_count = 0;
        for (from, deps) in dependencies.iter().enumerate() {
            edge_count += deps.len();
            for dep in deps {
                dependents[dep.get()].push(NodeIndex(from as u32));
            }
        }
        // from을 오름차순으로 돌았으므로 dependents도 오름차순입니다.
        Ok(DependencyGraph {
            nodes,
            index,
            dependencies,
            dependents,
            producers,
            edge_count,
        })
    }

    /// node 수.
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// 간선 수(중복 제거 후).
    pub fn edge_count(&self) -> usize {
        self.edge_count
    }

    /// node의 번호.
    pub fn index_of(&self, node: &DependencyNode) -> Option<NodeIndex> {
        self.index.get(node).copied()
    }

    /// 번호의 node.
    pub fn node(&self, index: NodeIndex) -> &DependencyNode {
        &self.nodes[index.get()]
    }

    /// 모든 node(정렬 순서 = 번호 순).
    pub fn nodes(&self) -> &[DependencyNode] {
        &self.nodes
    }

    /// `index`가 읽는 node(번호 오름차순).
    pub fn dependencies(&self, index: NodeIndex) -> &[NodeIndex] {
        &self.dependencies[index.get()]
    }

    /// `index`를 읽는 node(번호 오름차순).
    pub fn dependents(&self, index: NodeIndex) -> &[NodeIndex] {
        &self.dependents[index.get()]
    }

    /// `index`의 값을 만드는 정의. source node는 `None`.
    pub fn producer(&self, index: NodeIndex) -> Option<Producer> {
        self.producers[index.get()]
    }

    /// 모든 번호(오름차순).
    pub fn indices(&self) -> impl Iterator<Item = NodeIndex> {
        (0..self.nodes.len() as u32).map(NodeIndex)
    }
}

/// 통합 graph의 cycle(VIII.6.3). 경로는 시작 node로 닫힙니다(`[a, …, a]`, 자기 참조는 `[a, a]`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BindingCycle {
    /// cycle 경로.
    pub path: Vec<DependencyNode>,
}

impl fmt::Display for BindingCycle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("binding cycle: ")?;
        for (index, node) in self.path.iter().enumerate() {
            if index > 0 {
                f.write_str(" → ")?;
            }
            write!(f, "{node}")?;
        }
        Ok(())
    }
}

impl std::error::Error for BindingCycle {}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Unvisited,
    Open,
    Done,
}

impl DependencyGraph {
    /// 첫 cycle을 찾습니다(VIII.6.3). 토큰·속성·Component Property·환경 입력이 섞인 cycle도 같은 방식으로 찾습니다.
    ///
    /// 반복(비재귀) 3색 DFS이며 node·간선을 번호(= node 정렬) 순으로 방문해 같은 graph는 같은 경로를 보고합니다.
    pub fn find_cycle(&self) -> Option<BindingCycle> {
        let mut marks = vec![Mark::Unvisited; self.nodes.len()];
        for start in 0..self.nodes.len() {
            if marks[start] != Mark::Unvisited {
                continue;
            }
            marks[start] = Mark::Open;
            // (node, 다음에 볼 dependency 위치)
            let mut stack: Vec<(usize, usize)> = vec![(start, 0)];
            while let Some(&(at, next)) = stack.last() {
                let Some(child) = self.dependencies[at].get(next).map(NodeIndex::get) else {
                    marks[at] = Mark::Done;
                    stack.pop();
                    continue;
                };
                if let Some(top) = stack.last_mut() {
                    top.1 += 1;
                }
                match marks[child] {
                    Mark::Done => {}
                    Mark::Open => {
                        let from = stack
                            .iter()
                            .position(|(open, _)| *open == child)
                            .unwrap_or(0);
                        let mut path: Vec<DependencyNode> = stack[from..]
                            .iter()
                            .map(|(open, _)| self.nodes[*open].clone())
                            .collect();
                        path.push(self.nodes[child].clone());
                        return Some(BindingCycle { path });
                    }
                    Mark::Unvisited => {
                        marks[child] = Mark::Open;
                        stack.push((child, 0));
                    }
                }
            }
        }
        None
    }

    /// cycle이 없으면 `Ok`, 있으면 첫 cycle 오류입니다(저장·적용 전 거부용).
    pub fn ensure_acyclic(&self) -> Result<(), BindingCycle> {
        match self.find_cycle() {
            Some(cycle) => Err(cycle),
            None => Ok(()),
        }
    }

    /// `node`가 `new_dependencies`를 읽도록 바꾸면 생기는 cycle(있으면). 경로는 `[node, …, node]`입니다.
    ///
    /// 바꾸기 전 graph에서 새 dependency가 `node`에 도달하는지 반복 BFS(번호 순)로 확인합니다. graph에 없는 node는
    /// 아직 아무것도 읽지 않으므로 cycle에 들 수 없습니다.
    pub fn cycle_if_dependencies(
        &self,
        node: &DependencyNode,
        new_dependencies: &BTreeSet<DependencyNode>,
    ) -> Option<BindingCycle> {
        if new_dependencies.contains(node) {
            return Some(BindingCycle {
                path: vec![node.clone(), node.clone()],
            });
        }
        let target = self.index_of(node)?;
        // 판정·경로는 저장소 view(XVI.4.9)와 같은 BFS를 씁니다.
        let starts = new_dependencies.iter().filter_map(|dep| self.index_of(dep));
        let path = crate::graph_view::first_cycle_path(&target, starts, |current| {
            self.dependencies(*current).iter().copied()
        })?;
        Some(BindingCycle {
            path: path.into_iter().map(|i| self.node(i).clone()).collect(),
        })
    }
}
