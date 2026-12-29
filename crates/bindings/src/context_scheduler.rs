//! Context 해석이 바뀐 소비 binding만 다시 평가하는 재경로(XXX.7.6, ADR-0099 결정 6).
//!
//! provision 추가·삭제·값 변경, key default 변경, 구조 변경(reparent·instance 교체·slot 콘텐츠·Slot 공개 목록·View
//! Variant 구조 patch·Fragment 묶기)은 graph에서 보면 (1) producer 추가·삭제·표현식 교체와 (2) 소비 producer의 경로표
//! 교체입니다. [`BindingEvaluator::apply_context_change`]는 graph를 새 간선으로 다시 만들되 **값은 그대로 두고**, 바뀐
//! producer에서 시작해 위상 순서로 영향받는 producer만 평가합니다. 무관한 subtree의 소비 binding은 affected에 들지 않아
//! 평가 수가 0입니다.

use std::collections::{BTreeMap, BTreeSet};

use stellar_core_types::ids::StableId;

use super::{
    topological_ranks, BindingEvaluator, NodeEvalError, NodeValue, ProducerSpec, SchedulerError,
    SourceInputs, UpdateReport,
};
use crate::context::{routes_of, ContextGraph, ContextKeyInput, ContextRoute, ProvisionInput};
use crate::graph::{
    ContextProvisionNode, DependencyGraph, DependencyNode, NodeIndex, Producer, ProducerRecord,
};

/// graph 한 번의 Context 변경.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RouteChange {
    /// 추가하거나 표현식을 바꿀 producer와 그 경로표.
    pub upsert: Vec<(ProducerSpec, Option<ContextRoute>)>,
    /// 지울 producer node.
    pub remove: Vec<DependencyNode>,
    /// 경로표만 바꿀 producer node.
    pub reroute: Vec<(DependencyNode, ContextRoute)>,
}

impl RouteChange {
    /// 문서 변경 전후의 graph 입력 차이를 증분 변경으로 만듭니다(XXX.7.6, ADR-0114 결정 5). key·provision producer는
    /// 새로 생기거나 바뀐 것만 upsert하고 사라진 provision은 지웁니다. 소비 producer는 무효화 조건이 고른 `affected`만
    /// 경로표를 다시 씁니다(무관한 소비는 평가하지 않음). 사라진 key node는 남겨 둡니다. 그 key를 읽던 소비 binding은 orphan
    /// validator(VIII.8.1, [`crate::context::ContextBindingWorld`])가 `OrphanedBinding`으로 바꿉니다.
    pub fn between(
        before: &ContextGraph,
        after: &ContextGraph,
        affected: &BTreeSet<DependencyNode>,
    ) -> RouteChange {
        let mut change = RouteChange::default();
        let old_keys: BTreeMap<StableId, &ContextKeyInput> =
            before.keys.iter().map(|k| (k.key, k)).collect();
        for key in &after.keys {
            if old_keys.get(&key.key) != Some(&key) {
                change.upsert.push((
                    ProducerSpec {
                        node: DependencyNode::ContextKey(key.key),
                        producer: Producer::ContextDefault(key.key),
                        value_type: Some(key.value_type),
                        expression: key.default.clone(),
                    },
                    None,
                ));
            }
        }
        let old: BTreeMap<&ContextProvisionNode, &ProvisionInput> =
            before.provisions.iter().map(|p| (&p.node, p)).collect();
        let new: BTreeMap<&ContextProvisionNode, &ProvisionInput> =
            after.provisions.iter().map(|p| (&p.node, p)).collect();
        for (node, provision) in &new {
            if old.get(node) != Some(provision) {
                change.upsert.push((
                    ProducerSpec {
                        node: DependencyNode::ContextProvision((*node).clone()),
                        producer: Producer::ContextProvision(node.provision),
                        value_type: Some(provision.value_type),
                        expression: provision.value.clone(),
                    },
                    Some(routes_of(&provision.hops)),
                ));
            }
        }
        for node in old.keys() {
            if !new.contains_key(node) {
                change
                    .remove
                    .push(DependencyNode::ContextProvision((*node).clone()));
            }
        }
        for (node, hops) in &after.consumers {
            if affected.contains(node) {
                change.reroute.push((node.clone(), routes_of(hops)));
            }
        }
        change
    }
}

impl BindingEvaluator {
    /// Context 변경을 적용하고 영향받는 producer만 다시 평가합니다(XXX.7.6). 새 graph에 cycle이 있으면 아무것도 바꾸지 않고
    /// [`SchedulerError::Cycle`]입니다. 새로 생긴 source node의 값은 `sources`에서 읽습니다.
    pub fn apply_context_change(
        &mut self,
        change: RouteChange,
        sources: &dyn SourceInputs,
    ) -> Result<UpdateReport, SchedulerError> {
        // 현재 producer 명세를 node 기준으로 모읍니다.
        let mut specs: BTreeMap<DependencyNode, (ProducerSpec, Option<ContextRoute>)> =
            BTreeMap::new();
        for index in self.graph.indices() {
            let at = index.get();
            if let (Some(producer), Some(expression)) =
                (self.graph.producer(index), self.expressions[at].clone())
            {
                let node = self.graph.node(index).clone();
                specs.insert(
                    node.clone(),
                    (
                        ProducerSpec {
                            node,
                            producer,
                            value_type: self.types[at],
                            expression,
                        },
                        self.routes[at].clone(),
                    ),
                );
            }
        }
        let mut rewritten: BTreeSet<DependencyNode> = BTreeSet::new();
        for node in &change.remove {
            if specs.remove(node).is_none() {
                return Err(SchedulerError::UnknownNode(node.clone()));
            }
            rewritten.insert(node.clone());
        }
        for (spec, route) in change.upsert {
            rewritten.insert(spec.node.clone());
            specs.insert(spec.node.clone(), (spec, route));
        }
        for (node, route) in change.reroute {
            let entry = specs
                .get_mut(&node)
                .ok_or_else(|| SchedulerError::NotAProducer(node.clone()))?;
            entry.1 = Some(route);
            rewritten.insert(node);
        }
        let records: Vec<ProducerRecord> = specs
            .values()
            .map(|(spec, route)| ProducerRecord {
                node: spec.node.clone(),
                producer: spec.producer,
                dependencies: spec
                    .expression
                    .referenced_targets()
                    .into_iter()
                    .map(|target| crate::context::route_node(route.as_ref(), target))
                    .collect(),
            })
            .collect();
        let graph = DependencyGraph::from_records(records).map_err(SchedulerError::Graph)?;
        graph.ensure_acyclic().map_err(SchedulerError::Cycle)?;
        let count = graph.node_count();
        let mut types = vec![None; count];
        let mut expressions = vec![None; count];
        let mut routes = vec![None; count];
        let mut values: Vec<NodeValue> = vec![Err(NodeEvalError::MissingSource); count];
        let mut programs = vec![None; count];
        let mut fallbacks = vec![None; count];
        let mut bases = vec![None; count];
        let mut failures = BTreeMap::new();
        for index in graph.indices() {
            let node = graph.node(index);
            let at = index.get();
            if let Some((spec, route)) = specs.remove(node) {
                types[at] = spec.value_type;
                expressions[at] = Some(spec.expression);
                routes[at] = route;
            }
            // 값은 같은 node면 그대로 둡니다(바뀐 producer는 아래 propagate가 다시 평가).
            if let Some(old) = self.graph.index_of(node) {
                values[at] = std::mem::replace(
                    &mut self.values[old.get()],
                    Err(NodeEvalError::MissingSource),
                );
                programs[at] = self.programs[old.get()].take();
                // A route change can renumber even unrelated bindings. Move
                // their fallback and failure state with the target, never
                // with its previous dense index.
                if let Some(Producer::Binding(binding)) = graph.producer(index) {
                    fallbacks[at] = self.fallbacks[old.get()].take();
                    if self.graph.producer(old) == Some(Producer::Binding(binding)) {
                        bases[at] = self.bases[old.get()].take();
                        if let Some(failure) = self.failures.remove(&old) {
                            failures.insert(index, failure);
                        }
                    } else {
                        bases[at] = sources.source_value(node);
                    }
                }
                if graph.producer(index).is_none() {
                    types[at] = self.types[old.get()];
                }
            } else if matches!(graph.producer(index), Some(Producer::Binding(_))) {
                bases[at] = sources.source_value(node);
            } else if graph.producer(index).is_none() {
                types[at] = sources.source_type(node);
                if let Some(value) = sources.source_value(node) {
                    values[at] = Ok(value);
                }
            }
        }
        let (rank, topological) = topological_ranks(&graph);
        self.graph = graph;
        self.types = types;
        self.expressions = expressions;
        self.routes = routes;
        self.values = values;
        self.rank = rank;
        self.topological = topological;
        self.programs = programs;
        self.fallbacks = fallbacks;
        self.bases = bases;
        self.failures = failures;
        self.visits.resize(count, super::Visit::Clear);
        let mut starts: Vec<NodeIndex> = Vec::new();
        for index in self.graph.indices() {
            let node = self.graph.node(index).clone();
            if rewritten.contains(&node) {
                self.compile(index);
                if self.graph.producer(index).is_some() {
                    starts.push(index);
                }
            } else if self.programs[index.get()].is_none() {
                self.compile(index);
            }
        }
        // 지운 producer를 읽던 node는 이제 source node입니다. 그 값이 사라졌으니 읽는 쪽을 다시 평가합니다.
        let mut changed: Vec<NodeIndex> = Vec::new();
        for node in &change.remove {
            if let Some(index) = self.graph.index_of(node) {
                self.values[index.get()] = Err(NodeEvalError::MissingSource);
                changed.push(index);
            }
        }
        Ok(self.propagate(&changed, &starts))
    }
}
