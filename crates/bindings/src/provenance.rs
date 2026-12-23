//! 평가 값 provenance chain (VIII.6.5).
//!
//! 최종 값이 어떤 토큰·표현식 node·Component Property·환경 입력 branch를 거쳤는지를 기록합니다(아키텍처 §14.2
//! "출처 경로 표시"). [`BindingEvaluator::provenance`]는 요청한 node에서 시작해
//!
//! 1. producer 표현식을 현재 값으로 다시 평가하며 **실제로 읽은** 참조(표현식 node StableId + 대상 node)와 선택한
//!    branch(`if`/`match`/`and`/`or`)를 기록하고([`evaluate_ast_traced`]),
//! 2. 읽은 node를 같은 방식으로 따라가
//!
//! source node(환경 입력·Component Property·binding 없는 속성)에 닿을 때까지의 chain을 너비 우선 순서로 만듭니다.
//! 선택되지 않은 branch가 참조하는 node는 chain에 들지 않습니다. 각 node는 한 번만 나옵니다. provenance는 요청 시에만
//! 계산하며 평가 경로(VIII.6.4)에 비용을 더하지 않습니다.

use std::collections::{BTreeSet, VecDeque};

use stellar_core_types::typed_value::TypedValue;
use stellar_expressions::ast::{ExprNodeId, ReferenceTarget};
use stellar_expressions::ast_eval::{evaluate_ast_traced, BranchDecision};
use stellar_expressions::eval::ReferenceValues;
use stellar_expressions::typecheck::ReferenceTypes;
use stellar_expressions::types::TypeSpec;

use crate::graph::{DependencyNode, NodeIndex, Producer};
use crate::scheduler::{BindingEvaluator, NodeValue};

/// provenance chain의 한 단계.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvenanceStep {
    /// 값을 가진 node.
    pub node: DependencyNode,
    /// 값을 만든 정의(source node는 `None`).
    pub producer: Option<Producer>,
    /// 현재 값.
    pub value: NodeValue,
    /// producer 표현식에서 실제로 읽은 참조: (참조 표현식 node, 읽은 node), 평가 순서.
    pub reads: Vec<(ExprNodeId, DependencyNode)>,
    /// producer 표현식에서 선택한 branch(평가 순서).
    pub branches: Vec<BranchDecision>,
}

/// 최종 값 → 원본 provenance chain (너비 우선, 첫 단계 = 요청 node).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvenanceChain {
    /// 단계 목록.
    pub steps: Vec<ProvenanceStep>,
}

impl ProvenanceChain {
    /// node의 단계.
    pub fn step(&self, node: &DependencyNode) -> Option<&ProvenanceStep> {
        self.steps.iter().find(|step| &step.node == node)
    }

    /// chain에 든 node(순서대로).
    pub fn nodes(&self) -> Vec<&DependencyNode> {
        self.steps.iter().map(|step| &step.node).collect()
    }

    /// 원본(source) node(순서대로).
    pub fn origins(&self) -> Vec<&DependencyNode> {
        self.steps
            .iter()
            .filter(|step| step.producer.is_none())
            .map(|step| &step.node)
            .collect()
    }
}

/// producer `.1`의 참조를 그 producer의 Context 경로표로 해석해 현재 값을 읽는 view.
struct Values<'a>(&'a BindingEvaluator, NodeIndex);

impl ReferenceValues for Values<'_> {
    fn reference_value(&self, target: &ReferenceTarget) -> Option<Option<TypedValue>> {
        let graph = self.0.graph();
        let index = graph.index_of(&self.0.reference_node(self.1, target))?;
        self.0.value_at(index).as_ref().ok().cloned()
    }
}

struct Types<'a>(&'a BindingEvaluator, NodeIndex);

impl ReferenceTypes for Types<'_> {
    fn reference_type(&self, target: &ReferenceTarget) -> Option<TypeSpec> {
        let graph = self.0.graph();
        let index = graph.index_of(&self.0.reference_node(self.1, target))?;
        self.0.type_at(index)
    }
}

impl BindingEvaluator {
    /// `node`의 현재 값에 대한 provenance chain. graph에 없는 node면 `None`.
    pub fn provenance(&self, node: &DependencyNode) -> Option<ProvenanceChain> {
        let graph = self.graph();
        let start = graph.index_of(node)?;
        let mut seen: BTreeSet<NodeIndex> = BTreeSet::from([start]);
        let mut queue: VecDeque<NodeIndex> = VecDeque::from([start]);
        let mut steps = Vec::new();
        while let Some(index) = queue.pop_front() {
            let producer = graph.producer(index);
            let mut reads = Vec::new();
            let mut branches = Vec::new();
            if let (Some(_), Some(expression)) = (producer, self.expression_at(index)) {
                let (_, path) = evaluate_ast_traced(
                    expression,
                    &Types(self, index),
                    &Values(self, index),
                    self.limits(),
                );
                for read in path.reads {
                    let read_node = self.reference_node(index, &read.target);
                    if let Some(read_index) = graph.index_of(&read_node) {
                        if seen.insert(read_index) {
                            queue.push_back(read_index);
                        }
                    }
                    reads.push((read.node, read_node));
                }
                branches = path.branches;
            }
            steps.push(ProvenanceStep {
                node: graph.node(index).clone(),
                producer,
                value: self.value_at(index).clone(),
                reads,
                branches,
            });
        }
        Some(ProvenanceChain { steps })
    }
}
