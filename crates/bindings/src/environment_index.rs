//! 환경 입력 reverse index와 환경 변경 무효화 (VIII.7.3).
//!
//! [`EnvironmentIndex`]는 환경 key → 그 key를 직접 참조하는 표현식(producer node: 토큰·binding) 목록입니다. 환경이
//! 바뀌면 [`EvaluationEnvironment::changed_keys`](VIII.7.2)로 평가 값이 실제로 바뀐 key만 구하고, 그 key를 읽는
//! 표현식과 그 위의 dependents만 scheduler(VIII.6.4)로 재평가합니다. 다른 key만 읽는 표현식(예: color scheme
//! 변경 시 viewport만 읽는 표현식)은 평가하지 않습니다.
//!
//! [`EnvironmentSources`]는 환경 node의 타입·값을 key registry(VIII.7.1)와 [`EvaluationEnvironment`]에서, 나머지
//! source는 다른 제공자에서 가져오는 [`SourceInputs`]입니다.

use std::collections::{BTreeMap, BTreeSet};

use stellar_core_types::typed_value::TypedValue;
use stellar_expressions::ast::EnvironmentKey;
use stellar_expressions::environment::{key_info, EvaluationEnvironment};
use stellar_expressions::types::TypeSpec;

use crate::graph::{DependencyGraph, DependencyNode, NodeIndex};
use crate::scheduler::{BindingEvaluator, SchedulerError, SourceInputs, UpdateReport};

/// 환경 key → 직접 참조하는 producer node reverse index (VIII.7.3).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnvironmentIndex {
    readers: BTreeMap<EnvironmentKey, Vec<NodeIndex>>,
}

impl EnvironmentIndex {
    /// graph의 환경 node마다 직접 읽는 producer를 모읍니다(번호 오름차순).
    pub fn build(graph: &DependencyGraph) -> EnvironmentIndex {
        let mut readers = BTreeMap::new();
        for index in graph.indices() {
            if let DependencyNode::Environment(key) = graph.node(index) {
                let direct: Vec<NodeIndex> = graph
                    .dependents(index)
                    .iter()
                    .copied()
                    .filter(|reader| graph.producer(*reader).is_some())
                    .collect();
                readers.insert(*key, direct);
            }
        }
        EnvironmentIndex { readers }
    }

    /// `key`를 직접 참조하는 표현식(producer node).
    pub fn readers(&self, key: EnvironmentKey) -> &[NodeIndex] {
        self.readers.get(&key).map(Vec::as_slice).unwrap_or(&[])
    }

    /// 어떤 표현식이든 참조하는 key(ID 순).
    pub fn keys(&self) -> impl Iterator<Item = EnvironmentKey> + '_ {
        self.readers.keys().copied()
    }

    /// `changed` key를 직접 참조하는 표현식 전체(번호 순).
    pub fn invalidated(&self, changed: &BTreeSet<EnvironmentKey>) -> BTreeSet<NodeIndex> {
        changed
            .iter()
            .flat_map(|key| self.readers(*key).iter().copied())
            .collect()
    }
}

/// 환경 node는 registry·환경에서, 그 밖의 source는 `others`에서 타입·값을 가져오는 source 제공자.
pub struct EnvironmentSources<'a> {
    /// 평가 환경.
    pub environment: &'a EvaluationEnvironment,
    /// 환경이 아닌 source 제공자.
    pub others: &'a dyn SourceInputs,
}

impl SourceInputs for EnvironmentSources<'_> {
    fn source_type(&self, node: &DependencyNode) -> Option<TypeSpec> {
        match node {
            DependencyNode::Environment(key) => {
                key_info(*key).map(|info| TypeSpec::required(info.value_type))
            }
            other => self.others.source_type(other),
        }
    }

    fn source_value(&self, node: &DependencyNode) -> Option<Option<TypedValue>> {
        match node {
            DependencyNode::Environment(key) => self.environment.value(*key).map(Some),
            other => self.others.source_value(other),
        }
    }
}

impl BindingEvaluator {
    /// 환경을 `previous`에서 `next`로 바꿉니다. 평가 값이 바뀐 key 중 표현식이 참조하는 key만 갱신하고, 그 key를
    /// 읽는 표현식과 dependents만 재평가합니다.
    pub fn apply_environment(
        &mut self,
        index: &EnvironmentIndex,
        previous: &EvaluationEnvironment,
        next: &EvaluationEnvironment,
    ) -> Result<UpdateReport, SchedulerError> {
        let changes: Vec<(DependencyNode, Option<TypedValue>)> = previous
            .changed_keys(next)
            .into_iter()
            .filter(|key| index.readers.contains_key(key))
            .map(|key| (DependencyNode::Environment(key), next.value(key)))
            .collect();
        self.update_sources(changes)
    }
}
