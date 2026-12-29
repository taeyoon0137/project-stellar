//! 영향받는 binding만 위상 순서로 재평가하는 scheduler (VIII.6.4).
//!
//! [`BindingEvaluator`]는 통합 graph(VIII.6.2)의 node마다 현재 값을 보관합니다.
//!
//! - **source node**(binding 없는 속성·Component Property·환경 입력·정의 없는 토큰)의 값은 외부
//!   ([`SourceInputs`], [`BindingEvaluator::update_sources`])에서 주어집니다.
//! - **producer node**(토큰·binding target 속성)의 값은 그 표현식을 bytecode(VIII.4)로 평가해 얻습니다.
//!
//! 생성 시 graph가 비순환인지 확인하고(VIII.6.3) 전체 위상 순서(같은 단계는 node 번호 순, Kahn)를 한 번 계산합니다.
//! 변경이 들어오면
//!
//! 1. 바뀐 node에서 역방향 간선(dependents)을 따라 영향받는 producer 집합을 구하고(**affected**, 순회한 node 수 =
//!    **visited**),
//! 2. affected를 위상 순위 순으로 정렬해, 읽는 node 중 값이 실제로 바뀐 것이 있는 producer만 평가합니다
//!    (**evaluated**; 결과가 같으면 그 위로 전파하지 않는 early cutoff).
//!
//! 무관한 subtree의 producer는 affected에 들지 않으므로 평가하지 않으며, 평가 순서는 위상 순위로 고정되어
//! 결정적입니다. 모든 순회는 명시적 queue로 재귀 없이 진행합니다.
//!
//! **평가 오류 규칙(ADR-0163 결정 3)**: 살아 있는 binding(`Producer::Binding`)의 평가가 실패하면(0으로 나누기·비유한
//! 결과·컴파일 오류·읽은 값 오류) 그 target 값은 다음 순서의 대체 값이고, 실패는 [`BindingFailure`]로 남습니다.
//!
//! 1. target의 **선언 기본값**(orphan과 같은 값, 아키텍처 §14.4). [`BindingEvaluator::with_orphans`]가 받은 선언 기본값
//!    가운데 참조가 없는 닫힌 식만 씁니다(참조가 있는 기본값은 의존 간선이 없어 증분 재평가가 따라가지 못함).
//! 2. **binding 없는 값**: source 제공자([`SourceInputs::source_value`])가 그 target 속성에 준 저장 값.
//! 3. 둘 다 없으면 값은 오류로 남고(읽는 binding도 dependency 오류), 최종 값 계층은 binding 없는 값을 씁니다.
//!
//! 마지막으로 계산했던 정상 값은 쓰지 않습니다(§14.4와 같은 원칙).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use stellar_core_types::typed_value::TypedValue;
use stellar_expressions::ast::{ExpressionAst, ReferenceTarget};
use stellar_expressions::bytecode::{CompileError, Program};
use stellar_expressions::eval::{EvalError, EvalErrorKind, ReferenceValues};
use stellar_expressions::typecheck::ReferenceTypes;
use stellar_expressions::types::TypeSpec;
use stellar_expressions::vm::EvalLimits;

use crate::binding::BindingSet;
use crate::context::{route_node, ContextRoute};
use crate::graph::{
    BindingCycle, DependencyGraph, DependencyNode, GraphBuildError, NodeIndex, Producer,
    ProducerRecord,
};
use crate::registry::TokenRegistry;
use crate::token::TokenTypes;

/// source node의 타입과 값 제공자.
pub trait SourceInputs {
    /// source node 타입. 모르면 `None`.
    fn source_type(&self, node: &DependencyNode) -> Option<TypeSpec>;
    /// source node 값. `None` = 값이 주어지지 않음, `Some(None)` = 값 없음(null).
    fn source_value(&self, node: &DependencyNode) -> Option<Option<TypedValue>>;
}

/// 고정 source 입력(node → 타입·값). 테스트·도구용 간단한 [`SourceInputs`]입니다.
pub type StaticSources = BTreeMap<DependencyNode, (TypeSpec, Option<TypedValue>)>;

impl SourceInputs for StaticSources {
    fn source_type(&self, node: &DependencyNode) -> Option<TypeSpec> {
        self.get(node).map(|(spec, _)| *spec)
    }

    fn source_value(&self, node: &DependencyNode) -> Option<Option<TypedValue>> {
        self.get(node).map(|(_, value)| value.clone())
    }
}

/// node 평가 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeEvalError {
    /// source node에 값이 주어지지 않았습니다.
    MissingSource,
    /// producer 표현식 컴파일 실패(type 오류).
    Compile(CompileError),
    /// 평가 실패.
    Eval(EvalError),
    /// 실제로 읽은 node의 값이 오류입니다.
    Dependency(DependencyNode),
}

impl fmt::Display for NodeEvalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NodeEvalError::MissingSource => f.write_str("source 값이 주어지지 않았습니다"),
            NodeEvalError::Compile(error) => write!(f, "{error}"),
            NodeEvalError::Eval(error) => write!(f, "{error}"),
            NodeEvalError::Dependency(node) => write!(f, "읽은 node {node}의 값이 오류입니다"),
        }
    }
}

impl std::error::Error for NodeEvalError {}

/// node 값.
pub type NodeValue = Result<Option<TypedValue>, NodeEvalError>;

/// binding 평가 실패의 대체 값 출처(ADR-0163 결정 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FailureFallback {
    /// target의 선언 기본값(orphan과 같은 값).
    DeclaredDefault,
    /// binding 없는 값(source 제공자가 준 target 저장 값).
    Base,
    /// 대체 값이 없어 값이 오류로 남았습니다(최종 값 계층은 binding 없는 값).
    Unavailable,
}

/// 살아 있는 binding 하나의 평가 실패 기록.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingFailure {
    /// binding.
    pub binding: crate::binding::BindingId,
    /// 원인.
    pub error: NodeEvalError,
    /// 쓴 대체 값 출처.
    pub fallback: FailureFallback,
}

/// scheduler 호출 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchedulerError {
    /// graph에 cycle이 있습니다.
    Cycle(BindingCycle),
    /// graph 구성 실패(한 node에 producer 둘 등).
    Graph(GraphBuildError),
    /// graph에 없는 node.
    UnknownNode(DependencyNode),
    /// source 값 변경 대상이 producer node입니다(표현식으로 값이 정해짐).
    NotASource(DependencyNode),
    /// 표현식 교체 대상이 producer node가 아닙니다.
    NotAProducer(DependencyNode),
    /// 새 표현식의 참조가 기존 dependency와 달라 graph 재구성이 필요합니다.
    StructureChanged(DependencyNode),
}

impl fmt::Display for SchedulerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SchedulerError::Cycle(cycle) => write!(f, "{cycle}"),
            SchedulerError::Graph(error) => write!(f, "{error}"),
            SchedulerError::UnknownNode(node) => write!(f, "graph에 없는 node: {node}"),
            SchedulerError::NotASource(node) => write!(f, "{node}는 source node가 아닙니다"),
            SchedulerError::NotAProducer(node) => write!(f, "{node}는 producer node가 아닙니다"),
            SchedulerError::StructureChanged(node) => {
                write!(
                    f,
                    "{node}의 dependency가 바뀌어 graph를 다시 만들어야 합니다"
                )
            }
        }
    }
}

impl std::error::Error for SchedulerError {}

/// 한 번의 재평가 기록.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UpdateReport {
    /// 값이 실제로 바뀐 입력 node 수(source 값 변경 또는 표현식 교체).
    pub changed_inputs: usize,
    /// 영향받는 producer 수(변경 node에서 역방향으로 도달 가능한 producer, 교체한 producer 포함).
    pub affected: usize,
    /// 영향 범위를 구하며 순회한 node 수(변경 node 포함).
    pub visited: usize,
    /// 실제로 표현식을 평가한 producer 수.
    pub evaluated: usize,
    /// 평가한 producer 순서(위상 순위 순).
    pub order: Vec<NodeIndex>,
}

/// One byte per dense graph index. Only reached entries need clearing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Visit {
    Clear,
    Pending,
    Rewritten,
    Changed,
}

/// 통합 binding graph 값 저장소와 증분 scheduler (VIII.6.4).
#[derive(Debug, Clone)]
pub struct BindingEvaluator {
    graph: DependencyGraph,
    types: Vec<Option<TypeSpec>>,
    expressions: Vec<Option<ExpressionAst>>,
    programs: Vec<Option<Result<Program, CompileError>>>,
    values: Vec<NodeValue>,
    rank: Vec<u32>,
    visits: Vec<Visit>,
    topological: Vec<NodeIndex>,
    limits: EvalLimits,
    /// producer별 Context 경로표(XXX.7.3, ADR-0099 결정 3). 없으면 `Context(K)`는 key node입니다.
    routes: Vec<Option<ContextRoute>>,
    /// binding producer의 실패 대체 선언 기본값 program(닫힌 식만, ADR-0163 결정 3).
    fallbacks: Vec<Option<Program>>,
    /// binding producer target의 binding 없는 값(source 제공자가 준 값).
    bases: Vec<Option<Option<TypedValue>>>,
    /// 지금 실패한 binding producer.
    failures: BTreeMap<NodeIndex, BindingFailure>,
}

/// Context 경로표로 소비 binding을 해석 결과에 잇는 생성·재경로(XXX.7.3·XXX.7.6).
#[path = "context_scheduler.rs"]
mod context_scheduler;
pub use context_scheduler::RouteChange;

/// graph node 값을 표현식 참조 값으로 보는 view.
struct ValueView<'a> {
    graph: &'a DependencyGraph,
    values: &'a [NodeValue],
    route: Option<&'a ContextRoute>,
}

impl ReferenceValues for ValueView<'_> {
    fn reference_value(&self, target: &ReferenceTarget) -> Option<Option<TypedValue>> {
        let index = self.graph.index_of(&route_node(self.route, target))?;
        self.values[index.get()].as_ref().ok().cloned()
    }
}

/// graph node 타입을 표현식 참조 타입으로 보는 view.
struct TypeView<'a> {
    graph: &'a DependencyGraph,
    types: &'a [Option<TypeSpec>],
    route: Option<&'a ContextRoute>,
}

impl ReferenceTypes for TypeView<'_> {
    fn reference_type(&self, target: &ReferenceTarget) -> Option<TypeSpec> {
        let index = self.graph.index_of(&route_node(self.route, target))?;
        self.types[index.get()]
    }
}

/// producer node 하나의 명세: `node`의 값을 `producer`의 `expression`이 만들고, 결과 선언 타입은 `value_type`입니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProducerSpec {
    /// 값을 받는 node.
    pub node: DependencyNode,
    /// 값을 만드는 정의.
    pub producer: Producer,
    /// node 선언 타입(다른 표현식이 이 node를 읽을 때의 타입). 모르면 `None`.
    pub value_type: Option<TypeSpec>,
    /// 값을 계산하는 표현식.
    pub expression: ExpressionAst,
}

/// registry의 모든 토큰 정의 명세(scope·ID 순).
pub fn token_specs(tokens: &TokenRegistry) -> Vec<ProducerSpec> {
    tokens
        .tokens()
        .map(|(_, definition)| ProducerSpec {
            node: DependencyNode::Token(definition.id()),
            producer: Producer::Token(definition.id()),
            value_type: Some(definition.token_type().type_spec()),
            expression: definition.default_expression().clone(),
        })
        .collect()
}

/// 정의 없는(orphan 기록만 남은) 토큰 node는 마지막 타입으로 보고, 그 밖은 `inner`에 맡기는 source 제공자.
pub(crate) struct TokenAwareSources<'a> {
    pub(crate) tokens: &'a TokenRegistry,
    pub(crate) inner: &'a dyn SourceInputs,
}

impl SourceInputs for TokenAwareSources<'_> {
    fn source_type(&self, node: &DependencyNode) -> Option<TypeSpec> {
        match node {
            DependencyNode::Token(token) => self
                .tokens
                .token_type_of(*token)
                .map(|t| t.type_spec())
                .or_else(|| self.inner.source_type(node)),
            other => self.inner.source_type(other),
        }
    }

    fn source_value(&self, node: &DependencyNode) -> Option<Option<TypedValue>> {
        self.inner.source_value(node)
    }
}

impl BindingEvaluator {
    /// graph를 만들고 비순환을 확인한 뒤 모든 node를 위상 순서로 평가합니다(기본 평가 한도).
    pub fn new(
        tokens: &TokenRegistry,
        bindings: &BindingSet,
        sources: &dyn SourceInputs,
    ) -> Result<BindingEvaluator, SchedulerError> {
        BindingEvaluator::with_limits(tokens, bindings, sources, EvalLimits::DEFAULT)
    }

    /// 평가 한도를 지정해 만듭니다.
    pub fn with_limits(
        tokens: &TokenRegistry,
        bindings: &BindingSet,
        sources: &dyn SourceInputs,
        limits: EvalLimits,
    ) -> Result<BindingEvaluator, SchedulerError> {
        let mut specs = token_specs(tokens);
        specs.extend(bindings.iter().map(|binding| ProducerSpec {
            node: DependencyNode::Property(binding.target().clone()),
            producer: Producer::Binding(binding.id()),
            value_type: Some(binding.expected_type()),
            expression: binding.source().clone(),
        }));
        let sources = TokenAwareSources {
            tokens,
            inner: sources,
        };
        BindingEvaluator::from_specs(specs, &sources, limits)
    }

    /// producer 명세로 만듭니다. graph 구성(producer 중복 거부) → 비순환 확인 → 위상 순위 → 컴파일 → 전체 평가.
    pub fn from_specs(
        specs: Vec<ProducerSpec>,
        sources: &dyn SourceInputs,
        limits: EvalLimits,
    ) -> Result<BindingEvaluator, SchedulerError> {
        BindingEvaluator::from_specs_with_context(specs, BTreeMap::new(), sources, limits)
    }

    /// producer 명세와 producer node별 Context 경로표로 만듭니다(XXX.7.3). 경로표가 있는 producer의 `Context(K)` 읽기는
    /// 의존 간선·평가·타입 조회·provenance 모두 경로표가 가리키는 node(provision 또는 key default)를 씁니다.
    pub fn from_specs_with_context(
        specs: Vec<ProducerSpec>,
        routes: BTreeMap<DependencyNode, ContextRoute>,
        sources: &dyn SourceInputs,
        limits: EvalLimits,
    ) -> Result<BindingEvaluator, SchedulerError> {
        let records: Vec<ProducerRecord> = specs
            .iter()
            .map(|spec| ProducerRecord {
                node: spec.node.clone(),
                producer: spec.producer,
                dependencies: spec
                    .expression
                    .referenced_targets()
                    .into_iter()
                    .map(|target| route_node(routes.get(&spec.node), target))
                    .collect(),
            })
            .collect();
        let graph = DependencyGraph::from_records(records).map_err(SchedulerError::Graph)?;
        graph.ensure_acyclic().map_err(SchedulerError::Cycle)?;
        let count = graph.node_count();
        let mut types = vec![None; count];
        let mut expressions = vec![None; count];
        let mut values: Vec<NodeValue> = vec![Err(NodeEvalError::MissingSource); count];
        let mut node_routes: Vec<Option<ContextRoute>> = vec![None; count];
        for spec in specs {
            if let Some(index) = graph.index_of(&spec.node) {
                types[index.get()] = spec.value_type;
                expressions[index.get()] = Some(spec.expression);
            }
        }
        for (node, route) in routes {
            if let Some(index) = graph.index_of(&node) {
                node_routes[index.get()] = Some(route);
            }
        }
        let mut bases = vec![None; count];
        for index in graph.indices() {
            match graph.producer(index) {
                None => {
                    let node = graph.node(index);
                    types[index.get()] = sources.source_type(node);
                    if let Some(value) = sources.source_value(node) {
                        values[index.get()] = Ok(value);
                    }
                }
                // binding target의 저장 값은 실패 대체 값입니다(ADR-0163 결정 3).
                Some(Producer::Binding(_)) => {
                    bases[index.get()] = sources.source_value(graph.node(index));
                }
                Some(_) => {}
            }
        }
        let (rank, topological) = topological_ranks(&graph);
        let mut evaluator = BindingEvaluator {
            programs: vec![None; count],
            graph,
            types,
            expressions,
            values,
            rank,
            visits: vec![Visit::Clear; count],
            topological,
            limits,
            routes: node_routes,
            fallbacks: vec![None; count],
            bases,
            failures: BTreeMap::new(),
        };
        for index in evaluator.graph.indices() {
            evaluator.compile(index);
        }
        evaluator.evaluate_all();
        Ok(evaluator)
    }

    fn compile(&mut self, index: NodeIndex) {
        let at = index.get();
        let program = self.expressions[at].as_ref().map(|expression| {
            let types = TypeView {
                graph: &self.graph,
                types: &self.types,
                route: self.routes[at].as_ref(),
            };
            Program::compile(expression, &types)
        });
        self.programs[at] = program;
    }

    /// graph.
    pub fn graph(&self) -> &DependencyGraph {
        &self.graph
    }

    /// 평가 한도.
    pub const fn limits(&self) -> EvalLimits {
        self.limits
    }

    /// node 값.
    pub fn value(&self, node: &DependencyNode) -> Option<&NodeValue> {
        self.graph
            .index_of(node)
            .map(|index| &self.values[index.get()])
    }

    /// 번호의 node 값.
    pub fn value_at(&self, index: NodeIndex) -> &NodeValue {
        &self.values[index.get()]
    }

    /// producer node의 표현식.
    pub fn expression_at(&self, index: NodeIndex) -> Option<&ExpressionAst> {
        self.expressions[index.get()].as_ref()
    }

    /// node 타입(producer는 선언 타입, source는 입력 타입).
    pub fn type_at(&self, index: NodeIndex) -> Option<TypeSpec> {
        self.types[index.get()]
    }

    /// 전체 위상 순서(dependency가 먼저, 같은 단계는 번호 순).
    pub fn topological_order(&self) -> &[NodeIndex] {
        &self.topological
    }

    /// 모든 producer를 위상 순서로 다시 평가합니다.
    pub fn evaluate_all(&mut self) -> UpdateReport {
        let mut report = UpdateReport::default();
        let order: Vec<NodeIndex> = self
            .topological
            .iter()
            .copied()
            .filter(|index| self.graph.producer(*index).is_some())
            .collect();
        report.affected = order.len();
        report.visited = self.graph.node_count();
        self.failures.clear();
        for index in order {
            let value = self.evaluate_with_rule(index);
            self.values[index.get()] = value;
            report.evaluated += 1;
            report.order.push(index);
        }
        report
    }

    /// node의 binding 평가 실패 기록(실패하지 않았으면 `None`).
    pub fn failure(&self, node: &DependencyNode) -> Option<&BindingFailure> {
        self.failures.get(&self.graph.index_of(node)?)
    }

    /// 지금 실패한 binding producer(node 번호 순).
    pub fn failures(&self) -> impl Iterator<Item = (&DependencyNode, &BindingFailure)> + '_ {
        self.failures
            .iter()
            .map(|(index, failure)| (self.graph.node(*index), failure))
    }

    /// 살아 있는 binding target의 선언 기본값을 실패 대체 값으로 붙이고 다시 평가합니다(닫힌 식만, ADR-0163 결정 3).
    /// 참조가 있는 기본값과 컴파일되지 않는 기본값은 붙이지 않습니다.
    pub(crate) fn attach_declared_fallbacks(
        &mut self,
        defaults: impl IntoIterator<Item = (DependencyNode, ExpressionAst)>,
    ) {
        let mut attached = false;
        for (node, expression) in defaults {
            let Some(index) = self.graph.index_of(&node) else {
                continue;
            };
            if !matches!(self.graph.producer(index), Some(Producer::Binding(_)))
                || !expression.referenced_targets().is_empty()
            {
                continue;
            }
            let types = TypeView {
                graph: &self.graph,
                types: &self.types,
                route: None,
            };
            if let Ok(program) = Program::compile(&expression, &types) {
                self.fallbacks[index.get()] = Some(program);
                attached = true;
            }
        }
        if attached {
            self.evaluate_all();
        }
    }

    /// producer 하나를 평가하고, 살아 있는 binding이 실패하면 대체 값 규칙(모듈 문서)을 적용해 실패를 기록합니다.
    fn evaluate_with_rule(&mut self, index: NodeIndex) -> NodeValue {
        let value = self.evaluate_node(index);
        let Some(Producer::Binding(binding)) = self.graph.producer(index) else {
            return value;
        };
        let error = match value {
            Ok(value) => {
                self.failures.remove(&index);
                return Ok(value);
            }
            Err(error) => error,
        };
        let at = index.get();
        let declared = self.fallbacks[at].as_ref().and_then(|program| {
            let view = ValueView {
                graph: &self.graph,
                values: &self.values,
                route: None,
            };
            program
                .evaluate_with_limits(&view, self.limits)
                .ok()
                .map(|(value, _)| value)
        });
        let (value, fallback) = match (declared, &self.bases[at]) {
            (Some(value), _) => (Ok(value), FailureFallback::DeclaredDefault),
            (None, Some(base)) => (Ok(base.clone()), FailureFallback::Base),
            (None, None) => (Err(error.clone()), FailureFallback::Unavailable),
        };
        self.failures.insert(
            index,
            BindingFailure {
                binding,
                error,
                fallback,
            },
        );
        value
    }

    /// source node 값을 바꾸고 영향받는 producer만 재평가합니다. 값이 같은 변경은 무시합니다.
    pub fn update_sources(
        &mut self,
        changes: Vec<(DependencyNode, Option<TypedValue>)>,
    ) -> Result<UpdateReport, SchedulerError> {
        let mut resolved = Vec::with_capacity(changes.len());
        for (node, value) in changes {
            let index = self
                .graph
                .index_of(&node)
                .ok_or_else(|| SchedulerError::UnknownNode(node.clone()))?;
            if self.graph.producer(index).is_some() {
                return Err(SchedulerError::NotASource(node));
            }
            resolved.push((index, value));
        }
        let mut changed = Vec::new();
        for (index, value) in resolved {
            let new = Ok(value);
            if self.values[index.get()] != new {
                self.values[index.get()] = new;
                changed.push(index);
            }
        }
        Ok(self.propagate(&changed, &[]))
    }

    /// producer node의 표현식을 같은 dependency의 새 표현식으로 바꾸고 영향받는 node만 재평가합니다.
    ///
    /// 새 표현식의 참조가 기존 dependency와 다르면 graph 구조가 바뀌므로 [`SchedulerError::StructureChanged`]입니다.
    pub fn update_expression(
        &mut self,
        node: &DependencyNode,
        expression: ExpressionAst,
    ) -> Result<UpdateReport, SchedulerError> {
        let index = self
            .graph
            .index_of(node)
            .ok_or_else(|| SchedulerError::UnknownNode(node.clone()))?;
        if self.graph.producer(index).is_none() {
            return Err(SchedulerError::NotAProducer(node.clone()));
        }
        let route = self.routes[index.get()].as_ref();
        let references: BTreeSet<DependencyNode> = expression
            .referenced_targets()
            .into_iter()
            .map(|target| route_node(route, target))
            .collect();
        let current: BTreeSet<DependencyNode> = self
            .graph
            .dependencies(index)
            .iter()
            .map(|dep| self.graph.node(*dep).clone())
            .collect();
        if references != current {
            return Err(SchedulerError::StructureChanged(node.clone()));
        }
        self.expressions[index.get()] = Some(expression);
        self.compile(index);
        Ok(self.propagate(&[], &[index]))
    }

    /// 값이 바뀐 node(`changed`)와 표현식이 바뀐 producer(`rewritten`)에서 시작해 영향받는 producer를 재평가합니다.
    ///
    /// Use the queue both for discovery and as the list of marks to clear.
    /// No step scans unrelated nodes or allocates a per-update hash table.
    fn propagate(&mut self, changed: &[NodeIndex], rewritten: &[NodeIndex]) -> UpdateReport {
        let mut report = UpdateReport {
            changed_inputs: changed.len() + rewritten.len(),
            ..UpdateReport::default()
        };
        let mut queue = Vec::with_capacity(report.changed_inputs);
        for (&start, state) in changed
            .iter()
            .map(|node| (node, Visit::Changed))
            .chain(rewritten.iter().map(|node| (node, Visit::Rewritten)))
        {
            let mark = &mut self.visits[start.get()];
            if *mark == Visit::Clear {
                queue.push(start);
            }
            *mark = state;
        }
        let mut affected = Vec::new();
        while report.visited < queue.len() {
            let index = queue[report.visited];
            report.visited += 1;
            if self.visits[index.get()] != Visit::Changed && self.graph.producer(index).is_some() {
                affected.push(index);
            }
            for &dependent in self.graph.dependents(index) {
                let mark = &mut self.visits[dependent.get()];
                if *mark == Visit::Clear {
                    *mark = Visit::Pending;
                    queue.push(dependent);
                }
            }
        }
        affected.sort_unstable_by_key(|index| self.rank[index.get()]);
        report.affected = affected.len();
        // Predecessors have already run. An unchanged output cuts off
        // propagation, even when the expression itself was rewritten.
        affected.retain(|&index| {
            let at = index.get();
            if self.visits[at] != Visit::Rewritten
                && !self
                    .graph
                    .dependencies(index)
                    .iter()
                    .any(|dep| self.visits[dep.get()] == Visit::Changed)
            {
                return false;
            }
            let value = self.evaluate_with_rule(index);
            if self.values[at] != value {
                self.visits[at] = Visit::Changed;
            }
            self.values[at] = value;
            true
        });
        for index in queue {
            self.visits[index.get()] = Visit::Clear;
        }
        report.evaluated = affected.len();
        report.order = affected;
        report
    }

    /// producer 하나를 현재 값들로 평가합니다.
    fn evaluate_node(&self, index: NodeIndex) -> NodeValue {
        let at = index.get();
        let program = match &self.programs[at] {
            Some(Ok(program)) => program,
            Some(Err(error)) => return Err(NodeEvalError::Compile(error.clone())),
            None => return Err(NodeEvalError::MissingSource),
        };
        let view = ValueView {
            graph: &self.graph,
            values: &self.values,
            route: self.routes[at].as_ref(),
        };
        program
            .evaluate_with_limits(&view, self.limits)
            .map(|(value, _)| value)
            .map_err(|error| self.classify(index, error))
    }

    /// producer `index`가 읽는 참조 대상의 graph node(Context 경로표 반영).
    pub fn reference_node(&self, index: NodeIndex, target: &ReferenceTarget) -> DependencyNode {
        route_node(self.routes[index.get()].as_ref(), target)
    }

    /// producer `index`의 Context 경로표.
    pub fn context_route(&self, index: NodeIndex) -> Option<&ContextRoute> {
        self.routes[index.get()].as_ref()
    }

    /// 읽은 node의 값이 오류여서 난 평가 오류는 dependency 오류로 바꿉니다.
    fn classify(&self, index: NodeIndex, error: EvalError) -> NodeEvalError {
        if let EvalErrorKind::MissingReference(target) = &error.kind {
            let node = self.reference_node(index, target);
            if let Some(index) = self.graph.index_of(&node) {
                if self.values[index.get()].is_err() {
                    return NodeEvalError::Dependency(node);
                }
            }
        }
        NodeEvalError::Eval(error)
    }
}

/// 위상 순위(Kahn, 같은 단계는 번호 순)와 순서. graph는 비순환이어야 합니다.
fn topological_ranks(graph: &DependencyGraph) -> (Vec<u32>, Vec<NodeIndex>) {
    let count = graph.node_count();
    let mut remaining: Vec<usize> = graph
        .indices()
        .map(|index| graph.dependencies(index).len())
        .collect();
    let mut ready: BTreeSet<NodeIndex> = graph
        .indices()
        .filter(|index| remaining[index.get()] == 0)
        .collect();
    let mut rank = vec![u32::MAX; count];
    let mut order = Vec::with_capacity(count);
    while let Some(index) = ready.pop_first() {
        rank[index.get()] = order.len() as u32;
        order.push(index);
        for &dependent in graph.dependents(index) {
            let left = &mut remaining[dependent.get()];
            *left -= 1;
            if *left == 0 {
                ready.insert(dependent);
            }
        }
    }
    (rank, order)
}
