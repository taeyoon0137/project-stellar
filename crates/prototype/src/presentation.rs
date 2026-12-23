//! View presentation 프리뷰 (XXX.4.3, ADR-0141 결정 2).
//!
//! 프리뷰는 View 하나를 **presentation 단위**로 엽니다. presentation은 View 정의를 복제하지 않는 캔버스 배치(IX.7.9
//! [`ViewPresentation`])이고, 프리뷰는 그 배치의 View 변수 assignment와 Target Profile 환경을 세션을 여는 순간 고정합니다.
//!
//! - **state 독립**: View subtree의 scene ComponentInstance마다 [`PreviewSession`] 하나를 둡니다(그 안의 nested
//!   instance는 세션이 펼침). 같은 View의 presentation 둘은 서로 다른 [`PresentationPreview`]이므로 상태 store·진행 중
//!   motion·입력 로그·값 trace를 공유하지 않습니다.
//! - **assignment 고정**: [`resolve_variants`](IX.7.4~IX.7.6)로 assignment에 맞는 Variant를 고르고, 그 결과를 열 때 한 번
//!   적용합니다. provision 값 경로(`(provision, PROVISION_VALUE)`)의 Variant 값은 Context 해석에, 그 밖의 속성 patch는 scene
//!   값에, `Delete` 구조 patch는 그 subtree 인스턴스를 세션에서 빼는 데 씁니다.
//! - **환경 고정**: [`FixedEnvironment`]의 환경 값(Target Profile의 `platform`·`os_version`·`api_level` 포함)을 모든 세션과
//!   scene binding이 같은 값으로 씁니다. Target Profile override를 넣은 Context가 필요하면 호출자가
//!   `stellar_ops::context::resolve_context_overrides`(profile → variant 우선순위)로 만든 set을
//!   [`FixedEnvironment::context`]로 넘깁니다. 없으면 문서 Context에 Variant 값만 넣습니다(같은 문서 함수
//!   `context::overrides::with_overrides`, profile override가 없는 경우의 같은 결과).
//! - **scene 값**: View subtree의 scene node를 대상으로 하는 binding은 고정 환경·Context로 열 때 한 번 평가합니다(상태가
//!   없으므로 tick마다 바뀌지 않음). Variant patch 값과 binding 결과는 노드 최종 값 규칙 하나
//!   (`stellar_document::component::final_values::value_table`, ADR-0163)로 합칩니다: binding 결과가 Variant 값을 이기고,
//!   binding 평가가 실패하면(0으로 나누기 등) binding 값이 없는 것으로 보고 Variant 값(없으면 문서 base 값)을 씁니다. 실패는
//!   [`PresentationPreview::binding_failures`]로 남습니다. scene binding 평가는 내보내기·render와 같은 함수
//!   [`evaluate_scene_bindings`]입니다.
//! - 문서는 공유 참조로만 읽습니다. 프리뷰는 문서·저장 bytes를 바꾸지 않습니다(XXX.3.6).
//!
//! tick은 모든 세션이 함께 나아갑니다([`PresentationPreview::advance`]). 값 trace는 열 때의 scene 값 뒤에 tick마다 세션의
//! trace를 인스턴스 순으로 잇습니다.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use stellar_bindings::binding::{BindingSet, ValueBinding};
use stellar_bindings::graph::DependencyNode;
use stellar_bindings::registry::TokenRegistry;
use stellar_bindings::scheduler::{
    BindingEvaluator, FailureFallback, SchedulerError, SourceInputs, StaticSources,
};
use stellar_core_types::ids::StableId;
use stellar_core_types::property::PropertyPath;
use stellar_core_types::typed_value::TypedValue;
use stellar_document::binding_record::BindingOwner;
use stellar_document::component::definition::ComponentLibrary;
use stellar_document::component::final_values::{
    value_table, BaseValues, BindingOutcome, BindingValues,
};
use stellar_document::component::variant_override::StructurePatch;
use stellar_document::context::overrides::{
    provision_of_path, variant_values, with_overrides, ContextOverrideError,
};
use stellar_document::context::resolve::{ContextResolver, ContextSite, ResolveError};
use stellar_document::context::set::{ContextKeys, ContextSet};
use stellar_document::model::DocumentModel;
use stellar_document::motion::MotionSet;
use stellar_document::records::NodePayload;
use stellar_document::view_variant::commands::ViewVariantModel;
use stellar_document::view_variant::condition::{Assignment, ConditionError};
use stellar_document::view_variant::presentation::ViewPresentation;
use stellar_document::view_variant::resolver::{
    resolve_variants, PatchKey, PatchValue, VariantResolution,
};
use stellar_document::view_variant::variable::ViewVariableSet;
use stellar_expressions::ast::EnvironmentKey;
use stellar_expressions::environment::{key_info, EvaluationEnvironment, ALL_KEYS};
use stellar_expressions::types::{ExpressionType, TypeSpec};
use stellar_expressions::vm::EvalLimits;

use crate::clock::Tick;
use crate::context::{binding_consumers, context_graph};
use crate::session::{
    PreviewSession, SessionConfig, SessionError, SessionOptions, SessionSubject, TickInput,
    TickReport,
};

/// 프리뷰가 읽는 문서(공유 참조).
#[derive(Clone, Copy)]
pub struct PreviewDocument<'a> {
    /// scene 문서 모델(View·scene node·Context·View 변수 model).
    pub model: &'a DocumentModel,
    /// 컴포넌트 library.
    pub library: &'a ComponentLibrary,
    /// 토큰.
    pub tokens: &'a TokenRegistry,
    /// value binding.
    pub bindings: &'a BindingSet,
    /// MotionSpec.
    pub motions: &'a MotionSet,
}

/// presentation 프리뷰의 고정 환경.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FixedEnvironment {
    /// Target Profile id(기록·표시용, 없으면 profile 없음 = generic).
    pub profile: Option<String>,
    /// 환경 입력(Target Profile 환경 포함).
    pub environment: EvaluationEnvironment,
    /// profile·Variant override를 넣은 Context(없으면 문서 Context + 이 assignment의 Variant 값).
    pub context: Option<ContextSet>,
}

/// presentation 프리뷰 오류.
#[derive(Debug, Clone, PartialEq)]
pub enum PresentationError {
    /// 문서에 없는 View.
    UnknownView {
        /// View.
        view: StableId,
    },
    /// assignment가 View 변수에 맞지 않습니다.
    Assignment(ConditionError),
    /// Variant 값을 Context에 넣지 못했습니다.
    ContextOverride(ContextOverrideError),
    /// Context 해석 오류.
    Context(ResolveError),
    /// scene binding 평가 오류.
    Scheduler(SchedulerError),
    /// 인스턴스 세션을 열지 못했습니다.
    Session {
        /// scene 인스턴스.
        instance: StableId,
        /// 원인.
        error: Box<SessionError>,
    },
}

impl fmt::Display for PresentationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PresentationError::UnknownView { view } => write!(f, "문서에 없는 View입니다: {view}"),
            PresentationError::Assignment(error) => {
                write!(f, "assignment가 View 변수에 맞지 않습니다: {error}")
            }
            PresentationError::ContextOverride(error) => {
                write!(f, "Variant 값을 Context에 넣지 못했습니다: {error}")
            }
            PresentationError::Context(error) => {
                write!(f, "Context를 해석하지 못했습니다: {error}")
            }
            PresentationError::Scheduler(error) => {
                write!(f, "scene binding을 평가하지 못했습니다: {error}")
            }
            PresentationError::Session { instance, error } => write!(
                f,
                "인스턴스 {instance}의 프리뷰 세션을 열지 못했습니다: {error:?}"
            ),
        }
    }
}

impl std::error::Error for PresentationError {}

/// presentation의 scene 인스턴스 하나에 보내는 tick 입력.
#[derive(Debug, Clone, PartialEq)]
pub struct PresentationInput {
    /// scene ComponentInstance node.
    pub instance: StableId,
    /// 그 인스턴스 세션의 입력.
    pub input: TickInput,
}

/// tick 하나의 결과.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PresentationTick {
    /// tick.
    pub tick: Tick,
    /// 인스턴스별 세션 결과(인스턴스 순).
    pub sessions: BTreeMap<StableId, TickReport>,
    /// 세션이 없는 인스턴스에 보낸 입력 수(버림).
    pub dropped_inputs: usize,
}

/// View presentation 하나의 프리뷰(문서를 쓰지 않음).
pub struct PresentationPreview<'a> {
    view: StableId,
    assignment: Assignment,
    resolution: VariantResolution,
    environment: FixedEnvironment,
    sessions: BTreeMap<StableId, PreviewSession<'a>>,
    scene_values: BTreeMap<PropertyPath, Option<TypedValue>>,
    bindings: BindingValues,
    tick: Tick,
    trace: Vec<u8>,
}

fn view_root(model: &DocumentModel, view: StableId) -> Option<StableId> {
    model
        .definition()
        .pages
        .iter()
        .flat_map(|page| page.views.iter())
        .find(|v| v.id == view)
        .map(|v| v.root_frame)
}

/// View subtree node(전위, 자식 순서).
fn subtree(model: &DocumentModel, root: StableId) -> Vec<StableId> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        out.push(node);
        let children = model.children_in_order(node);
        stack.extend(children.into_iter().rev());
    }
    out
}

fn put_value(out: &mut Vec<u8>, value: Option<&TypedValue>) {
    match value {
        Some(v) => {
            let bytes = v.to_bytes();
            out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            out.extend_from_slice(&bytes);
        }
        None => out.extend_from_slice(&u32::MAX.to_le_bytes()),
    }
}

impl<'a> PresentationPreview<'a> {
    /// 캔버스 배치 `presentation`(공유 정의와 assignment)을 고정 환경 `fixed`로 엽니다.
    pub fn open(
        doc: PreviewDocument<'a>,
        presentation: &ViewPresentation,
        fixed: FixedEnvironment,
        config: SessionConfig,
    ) -> Result<PresentationPreview<'a>, PresentationError> {
        PresentationPreview::open_assignment(
            doc,
            presentation.view(),
            Some(presentation.definition()),
            presentation.assignment().clone(),
            fixed,
            config,
        )
    }

    /// View `view`를 assignment로 엽니다. `definition`이 없으면 문서의 View 변수 model(없으면 변수·Variant 없음)을 씁니다.
    /// 입력 재생(XXX.4.2)은 기록한 View·assignment로 이 함수를 부릅니다.
    pub fn open_assignment(
        doc: PreviewDocument<'a>,
        view: StableId,
        definition: Option<&ViewVariantModel>,
        assignment: Assignment,
        fixed: FixedEnvironment,
        config: SessionConfig,
    ) -> Result<PresentationPreview<'a>, PresentationError> {
        let model = doc.model;
        let root = view_root(model, view).ok_or(PresentationError::UnknownView { view })?;
        let empty_variables = ViewVariableSet::new(view);
        let definition = definition.or_else(|| model.view_variants(view));
        let resolution = match definition {
            Some(definition) => {
                assignment
                    .validate(definition.variables())
                    .map_err(PresentationError::Assignment)?;
                resolve_variants(definition.variants(), &assignment, definition.variables())
            }
            None => {
                assignment
                    .validate(&empty_variables)
                    .map_err(PresentationError::Assignment)?;
                VariantResolution::default()
            }
        };

        // Context: 호출자가 profile·Variant override를 넣은 set을 주면 그대로, 아니면 문서 Context에 Variant 값만 넣습니다.
        let context = match &fixed.context {
            Some(set) => set.clone(),
            None => {
                let values = variant_values(&resolution);
                with_overrides(
                    model.context(),
                    &ContextKeys::new(model.context()),
                    values.iter().map(|(path, (_, value))| (path, value)),
                )
                .map_err(PresentationError::ContextOverride)?
            }
        };
        let resolver = ContextResolver::with_context(model, doc.library, &context);

        // Variant `Delete`로 숨긴 subtree.
        let hidden: BTreeSet<StableId> = resolution
            .applied
            .iter()
            .filter_map(|(key, (_, value))| match (key, value) {
                (PatchKey::Structure(node), PatchValue::Structure(StructurePatch::Delete)) => {
                    Some(*node)
                }
                _ => None,
            })
            .collect();
        let nodes = subtree(model, root);
        let visible: BTreeSet<StableId> = {
            let mut out = BTreeSet::new();
            let mut stack = vec![root];
            while let Some(node) = stack.pop() {
                if hidden.contains(&node) {
                    continue;
                }
                out.insert(node);
                stack.extend(model.children_in_order(node));
            }
            out
        };

        let mut sessions = BTreeMap::new();
        for node in &nodes {
            if !visible.contains(node) {
                continue;
            }
            let Some(NodePayload::ComponentInstance(payload)) = model.payload(*node) else {
                continue;
            };
            let subject =
                SessionSubject::scene_instance(doc.library, *node, payload).map_err(|error| {
                    PresentationError::Session {
                        instance: *node,
                        error: Box::new(error),
                    }
                })?;
            let session = PreviewSession::open(
                doc.library,
                doc.tokens,
                doc.bindings,
                doc.motions,
                subject,
                SessionOptions {
                    config,
                    environment: &fixed.environment,
                    context: Some(&resolver),
                },
            )
            .map_err(|error| PresentationError::Session {
                instance: *node,
                error: Box::new(error),
            })?;
            sessions.insert(*node, session);
        }

        let bindings = evaluate_scene_bindings(
            SceneBindingInputs {
                model,
                library: doc.library,
                tokens: Some(doc.tokens),
                bindings: doc.bindings,
                context: resolver.context(),
                environment: &fixed.environment,
                base: None,
            },
            |node| visible.contains(&node),
        );
        let scene_values = scene_values(&bindings, &visible, &resolution);
        let mut trace = Vec::new();
        trace.extend_from_slice(&(scene_values.len() as u32).to_le_bytes());
        for (path, value) in &scene_values {
            trace.extend_from_slice(&path.to_canonical_bytes());
            put_value(&mut trace, value.as_ref());
        }
        Ok(PresentationPreview {
            view,
            assignment,
            resolution,
            environment: fixed,
            sessions,
            scene_values,
            bindings,
            tick: 0,
            trace,
        })
    }

    /// View.
    pub fn view(&self) -> StableId {
        self.view
    }

    /// 고정한 assignment.
    pub fn assignment(&self) -> &Assignment {
        &self.assignment
    }

    /// 열 때 계산한 Variant resolution.
    pub fn resolution(&self) -> &VariantResolution {
        &self.resolution
    }

    /// 고정 환경.
    pub fn environment(&self) -> &FixedEnvironment {
        &self.environment
    }

    /// 지금 tick.
    pub fn tick(&self) -> Tick {
        self.tick
    }

    /// 세션이 있는 scene 인스턴스(순서대로).
    pub fn instances(&self) -> impl Iterator<Item = StableId> + '_ {
        self.sessions.keys().copied()
    }

    /// scene 인스턴스의 세션.
    pub fn session(&self, instance: StableId) -> Option<&PreviewSession<'a>> {
        self.sessions.get(&instance)
    }

    /// scene 인스턴스의 세션(가변: `set_reduced_motion` 등).
    pub fn session_mut(&mut self, instance: StableId) -> Option<&mut PreviewSession<'a>> {
        self.sessions.get_mut(&instance)
    }

    /// scene node 속성 값(scene binding 결과 또는 Variant patch). 둘 다 없으면 `None`(문서 base 값).
    pub fn scene_value(&self, path: &PropertyPath) -> Option<&Option<TypedValue>> {
        self.scene_values.get(path)
    }

    /// 평가가 실패한 scene binding(target 순). 그 속성은 Variant 값이나 문서 base 값입니다(ADR-0163 결정 3).
    pub fn binding_failures(&self) -> impl Iterator<Item = (&PropertyPath, &BindingOutcome)> + '_ {
        self.bindings.failures()
    }

    /// 한 tick 나아갑니다. 모든 세션이 같은 tick으로 나아가고, 입력은 그 인스턴스 세션에만 갑니다.
    pub fn advance(&mut self, inputs: Vec<PresentationInput>) -> PresentationTick {
        let mut by_instance: BTreeMap<StableId, Vec<TickInput>> = BTreeMap::new();
        let mut dropped = 0;
        for input in inputs {
            if self.sessions.contains_key(&input.instance) {
                by_instance
                    .entry(input.instance)
                    .or_default()
                    .push(input.input);
            } else {
                dropped += 1;
            }
        }
        self.tick += 1;
        let mut report = PresentationTick {
            tick: self.tick,
            dropped_inputs: dropped,
            ..PresentationTick::default()
        };
        for (instance, session) in self.sessions.iter_mut() {
            let inputs = by_instance.remove(instance).unwrap_or_default();
            report.sessions.insert(*instance, session.advance(inputs));
        }
        report
    }

    /// 값 trace canonical bytes: 열 때의 scene 값, 그 뒤 인스턴스 순으로 (인스턴스 id, 세션 trace 길이, 세션 trace).
    pub fn trace_bytes(&self) -> Vec<u8> {
        let mut out = self.trace.clone();
        out.extend_from_slice(&(self.sessions.len() as u32).to_le_bytes());
        for (instance, session) in &self.sessions {
            out.extend_from_slice(&instance.to_bytes());
            let trace = session.trace_bytes();
            out.extend_from_slice(&(trace.len() as u64).to_le_bytes());
            out.extend_from_slice(trace);
        }
        out
    }
}

/// scene node 속성 Binding 평가 입력(ADR-0163). 프리뷰와 render·내보내기가 같은 입력 모양을 씁니다.
pub struct SceneBindingInputs<'a> {
    /// 문서.
    pub model: &'a DocumentModel,
    /// 컴포넌트 library(Context 해석).
    pub library: &'a ComponentLibrary,
    /// 토큰(없으면 빈 registry: 토큰을 읽는 binding은 평가 오류 규칙을 따름).
    pub tokens: Option<&'a TokenRegistry>,
    /// scene node binding.
    pub bindings: &'a BindingSet,
    /// Context(profile·Variant override를 넣은 set 또는 문서 Context).
    pub context: &'a ContextSet,
    /// 환경 입력(Target Profile 환경 포함).
    pub environment: &'a EvaluationEnvironment,
    /// 다른 속성의 저장 값(binding이 읽는 속성 값과 실패 대체 값). 없으면 다른 속성을 읽는 binding은 평가 오류 규칙을 따릅니다.
    pub base: Option<&'a dyn BaseValues>,
}

/// 환경 입력과 저장 속성 값을 주는 source 제공자.
struct SceneSources<'a> {
    environment: StaticSources,
    base: Option<&'a dyn BaseValues>,
}

impl SourceInputs for SceneSources<'_> {
    fn source_type(&self, node: &DependencyNode) -> Option<TypeSpec> {
        if let Some(spec) = self.environment.source_type(node) {
            return Some(spec);
        }
        match node {
            DependencyNode::Property(path) => self
                .base?
                .base_value(path)
                .map(|value| TypeSpec::required(ExpressionType::of(&value))),
            _ => None,
        }
    }

    fn source_value(&self, node: &DependencyNode) -> Option<Option<TypedValue>> {
        if let Some(value) = self.environment.source_value(node) {
            return Some(value);
        }
        match node {
            DependencyNode::Property(path) => self.base?.base_value(path).map(Some),
            _ => None,
        }
    }
}

/// target root가 `include`인 scene node binding을 고정 환경·Context로 한 번 평가합니다(ADR-0163). 평가가 실패한 binding은
/// 선언 기본값이 있을 때만 값이 있고(bindings 평가 오류 규칙), 그 밖은 값 없이 실패만 남아 최종 값 계층이 binding 없는
/// 값을 씁니다.
///
/// 평가 graph를 만들지 못하는 구조 오류도 실패한 binding으로 냅니다(ADR-0163 결정 3 교차 검토 보완). View 전체를 거부하지
/// 않습니다.
/// - binding cycle: cycle 위 binding만 실패로 두고 빼낸 뒤 나머지를 다시 평가합니다. 뺀 binding의 target은 binding이 없는
///   속성이 되어, 그 target을 읽는 binding은 binding 없는 값(저장 값)을 읽습니다(실패 대체 값과 같은 값).
/// - 그 밖의 구조 오류(Context 해석·graph 구성): 범위 안 모든 binding이 실패입니다.
pub fn evaluate_scene_bindings(
    inputs: SceneBindingInputs<'_>,
    include: impl Fn(StableId) -> bool,
) -> BindingValues {
    let mut scoped = BindingSet::new();
    for binding in inputs.bindings.iter() {
        if include(binding.target().root()) {
            // 같은 모음에서 왔으므로 id·target 중복이 없습니다.
            let _ = scoped.insert(binding.clone());
        }
    }
    let mut out = BindingValues::new();
    if scoped.is_empty() {
        return out;
    }
    let mut environment = StaticSources::new();
    for key in ALL_KEYS {
        if let (Some(info), Some(value)) = (key_info(key), inputs.environment.value(key)) {
            environment.insert(
                DependencyNode::Environment(key),
                (TypeSpec::required(info.value_type), Some(value)),
            );
        }
    }
    let sources = SceneSources {
        environment,
        base: inputs.base,
    };
    let resolver = ContextResolver::with_context(inputs.model, inputs.library, inputs.context);
    let keys = ContextKeys::new(resolver.context());
    let empty = TokenRegistry::new();
    // cycle 하나마다 binding을 하나 이상 빼므로 binding 수만큼 돌면 끝납니다.
    loop {
        let consumers = binding_consumers(&scoped, |binding: &ValueBinding| {
            Some(ContextSite::scene(binding.target().root()))
        });
        let mut graph = match context_graph(&resolver, &keys, &consumers) {
            Ok(graph) => graph,
            Err(error) => {
                fail_all(
                    &scoped,
                    &format!("binding이 읽는 Context를 해석하지 못했습니다: {error}"),
                    &mut out,
                );
                return out;
            }
        };
        graph
            .provisions
            .retain(|provision| provision.node.instances.is_empty());
        let evaluator = match BindingEvaluator::with_context(
            inputs.tokens.unwrap_or(&empty),
            &scoped,
            &graph,
            &sources,
            EvalLimits::DEFAULT,
        ) {
            Ok(evaluator) => evaluator,
            Err(SchedulerError::Cycle(cycle)) => {
                let members: Vec<&ValueBinding> = scoped
                    .iter()
                    .filter(|binding| {
                        cycle
                            .path
                            .contains(&DependencyNode::Property(binding.target().clone()))
                    })
                    .collect();
                let message =
                    format!("binding이 서로를 읽는 순환에 있어 평가하지 못했습니다({cycle})");
                if members.is_empty() {
                    fail_all(&scoped, &message, &mut out);
                    return out;
                }
                let ids: Vec<_> = members.iter().map(|binding| binding.id()).collect();
                for binding in members {
                    out.insert(binding.target().clone(), failed(binding, &message));
                }
                for id in ids {
                    scoped.remove(id);
                }
                if scoped.is_empty() {
                    return out;
                }
                continue;
            }
            Err(error) => {
                fail_all(
                    &scoped,
                    &format!("binding 평가 graph를 만들지 못했습니다: {error}"),
                    &mut out,
                );
                return out;
            }
        };
        for binding in scoped.iter() {
            let node = DependencyNode::Property(binding.target().clone());
            let value = evaluator
                .value(&node)
                .and_then(|v| v.as_ref().ok().cloned());
            let outcome = match evaluator.failure(&node) {
                None => BindingOutcome {
                    binding: binding.id().stable_id(),
                    value,
                    failure: None,
                },
                Some(failure) => BindingOutcome {
                    binding: binding.id().stable_id(),
                    // 선언 기본값만 binding 값입니다. 저장 값 대체는 최종 값 계층이 binding 없는 값으로 다시 고릅니다.
                    value: (failure.fallback == FailureFallback::DeclaredDefault)
                        .then_some(value)
                        .flatten(),
                    failure: Some(failure.error.to_string()),
                },
            };
            out.insert(binding.target().clone(), outcome);
        }
        return out;
    }
}

/// 값 없이 실패만 있는 결과(최종 값 계층이 binding 없는 값을 씀).
fn failed(binding: &ValueBinding, message: &str) -> BindingOutcome {
    BindingOutcome {
        binding: binding.id().stable_id(),
        value: None,
        failure: Some(message.to_owned()),
    }
}

/// `scoped`의 모든 binding을 실패로 넣습니다.
fn fail_all(scoped: &BindingSet, message: &str, out: &mut BindingValues) {
    for binding in scoped.iter() {
        out.insert(binding.target().clone(), failed(binding, message));
    }
}

/// 문서의 scene node binding(owner가 node인 record)을 bindings 계층 binding으로 읽습니다(같은 canonical bytes, ADR-0162
/// 결정 2). 읽지 못한 record의 id를 함께 돌려줍니다(binding id 순).
pub fn model_bindings(model: &DocumentModel) -> (BindingSet, Vec<StableId>) {
    let mut set = BindingSet::new();
    let mut unreadable = Vec::new();
    for record in model.all_bindings() {
        if !matches!(record.owner, BindingOwner::Node(_)) {
            continue;
        }
        let inserted = ValueBinding::from_bytes(&record.encode())
            .ok()
            .is_some_and(|binding| set.insert(binding).is_ok());
        if !inserted {
            unreadable.push(record.id);
        }
    }
    unreadable.sort();
    (set, unreadable)
}

/// 환경 key 번호와 값으로 평가 환경을 만듭니다(Target Profile 환경 값, key 번호는 VIII.7.1 표와 같음).
pub fn environment_from_codes(
    values: impl IntoIterator<Item = (u32, TypedValue)>,
) -> Result<EvaluationEnvironment, String> {
    EvaluationEnvironment::from_values(
        values
            .into_iter()
            .map(|(code, value)| (EnvironmentKey::new(code), value)),
    )
    .map_err(|error| error.to_string())
}

/// View subtree의 scene 값 표: Variant 속성 patch(provision 값 경로 제외)와 scene binding 결과를 노드 최종 값 규칙으로
/// 합칩니다(ADR-0163).
fn scene_values(
    bindings: &BindingValues,
    visible: &BTreeSet<StableId>,
    resolution: &VariantResolution,
) -> BTreeMap<PropertyPath, Option<TypedValue>> {
    let variant = resolution
        .applied
        .iter()
        .filter_map(|(key, (_, value))| match (key, value) {
            (PatchKey::Property(path), PatchValue::Property(value))
                if provision_of_path(path).is_none() =>
            {
                Some((path, value))
            }
            _ => None,
        });
    value_table(variant, bindings, |node| visible.contains(&node))
}

#[cfg(test)]
mod tests {
    use super::*;
    use stellar_bindings::binding::{BindingId, ScopeOwner};
    use stellar_core_types::order_key::OrderKey;
    use stellar_core_types::property::PropertyKey;
    use stellar_core_types::reference::NodeRef;
    use stellar_core_types::value::FiniteF32;
    use stellar_document::definitions::{DocumentDefinition, PageDefinition, ViewDefinition};
    use stellar_document::frame::FramePayload;
    use stellar_document::records::NodeRecord;
    use stellar_document::view_variant::resolver::ViewVariantId;
    use stellar_expressions::ast::{ExprNode, ExprNodeId, ExpressionAst, ReferenceTarget};
    use stellar_expressions::ops::BinaryOp;

    fn sid(n: u64) -> StableId {
        StableId::new_v7(n, 0, n)
    }

    fn num(v: f32) -> TypedValue {
        TypedValue::Number(FiniteF32::new(v).unwrap())
    }

    fn model() -> DocumentModel {
        let mut definition = DocumentDefinition::new(sid(1), "문서".into());
        let mut page = PageDefinition::new(sid(2), "페이지".into());
        page.add_view(ViewDefinition::new(sid(3), "화면".into(), sid(10)))
            .unwrap();
        definition.add_page(page).unwrap();
        let mut model = DocumentModel::new(definition);
        model
            .insert_node(NodeRecord {
                id: sid(10),
                parent: None,
                order_key: OrderKey::from_bytes(vec![0x80]).unwrap(),
                visible: true,
                locked: false,
                display_name: String::new(),
                payload: NodePayload::Frame(FramePayload::default()),
            })
            .unwrap();
        model
    }

    fn path(key: u32) -> PropertyPath {
        PropertyPath::new(sid(10)).push(PropertyKey(key))
    }

    /// `lhs ÷ rhs`(rhs가 0이면 평가 오류)를 `target`에 두는 binding.
    fn divide(id: u64, target: PropertyPath, lhs: ExprNode, rhs: f32) -> ValueBinding {
        let n = |k: u64| ExprNodeId::new(sid(id * 10 + k));
        let lhs_id = lhs.id();
        let source = ExpressionAst::new(
            n(0),
            vec![
                lhs,
                ExprNode::literal(n(2), num(rhs)),
                ExprNode::binary(n(0), BinaryOp::Divide, lhs_id, n(2)),
            ],
        )
        .unwrap();
        ValueBinding::new(
            BindingId::new(sid(id)),
            target,
            source,
            TypeSpec::required(ExpressionType::Number),
            ScopeOwner::Node(NodeRef::new(sid(10))),
        )
    }

    struct Stored;

    impl BaseValues for Stored {
        fn base_value(&self, path: &PropertyPath) -> Option<TypedValue> {
            (path.keys() == [PropertyKey(0x0200)]).then(|| num(12.0))
        }
    }

    #[test]
    fn a_failing_scene_binding_keeps_the_variant_value_and_is_reported() {
        // ADR-0163 결정 3(앞 점검 I20): 0으로 나누는 binding은 같은 속성의 Variant 값을 가리지 않습니다.
        let model = model();
        let library = ComponentLibrary::new();
        let failing = path(0x0108);
        let working = path(0x0109);
        let mut bindings = BindingSet::new();
        bindings
            .insert(divide(
                700,
                failing.clone(),
                ExprNode::literal(ExprNodeId::new(sid(7001)), num(1.0)),
                0.0,
            ))
            .unwrap();
        // 다른 속성의 저장 값을 읽는 binding(12 ÷ 4).
        bindings
            .insert(divide(
                710,
                working.clone(),
                ExprNode::reference(
                    ExprNodeId::new(sid(7101)),
                    ReferenceTarget::Property(path(0x0200)),
                ),
                4.0,
            ))
            .unwrap();
        let environment = EvaluationEnvironment::new();
        let values = evaluate_scene_bindings(
            SceneBindingInputs {
                model: &model,
                library: &library,
                tokens: None,
                bindings: &bindings,
                context: model.context(),
                environment: &environment,
                base: Some(&Stored),
            },
            |_| true,
        );
        let failed = values.get(&failing).unwrap();
        assert_eq!(failed.value, None);
        assert!(failed.failure.is_some());
        assert_eq!(values.get(&working).unwrap().value, Some(Some(num(3.0))));
        assert_eq!(values.failures().count(), 1);

        let mut resolution = VariantResolution::default();
        resolution.applied.insert(
            PatchKey::Property(failing.clone()),
            (ViewVariantId::new(sid(800)), PatchValue::Property(num(5.0))),
        );
        let table = scene_values(&values, &BTreeSet::from([sid(10)]), &resolution);
        assert_eq!(table.get(&failing), Some(&Some(num(5.0))));
        assert_eq!(table.get(&working), Some(&Some(num(3.0))));

        // 저장 값을 주지 않으면 다른 속성을 읽는 binding도 평가 오류 규칙을 따릅니다(값 없음 + 실패).
        let values = evaluate_scene_bindings(
            SceneBindingInputs {
                model: &model,
                library: &library,
                tokens: None,
                bindings: &bindings,
                context: model.context(),
                environment: &environment,
                base: None,
            },
            |_| true,
        );
        assert_eq!(values.failures().count(), 2);
    }

    #[test]
    fn a_binding_cycle_fails_only_the_bindings_on_it() {
        // ADR-0163 결정 3 교차 검토 보완: cycle이 있으면 평가 graph를 만들지 못해 View 전체가 실패했습니다. 이제 cycle 위
        // binding만 실패이고(값 없음 → binding 없는 값), 다른 binding은 평가합니다.
        let model = model();
        let library = ComponentLibrary::new();
        let (a, b, c) = (path(0x0108), path(0x0109), path(0x010A));
        let read = |id: u64, from: &PropertyPath| {
            ExprNode::reference(
                ExprNodeId::new(sid(id)),
                ReferenceTarget::Property(from.clone()),
            )
        };
        let mut bindings = BindingSet::new();
        bindings
            .insert(divide(700, a.clone(), read(7001, &b), 1.0))
            .unwrap();
        bindings
            .insert(divide(710, b.clone(), read(7101, &a), 1.0))
            .unwrap();
        bindings
            .insert(divide(
                720,
                c.clone(),
                ExprNode::literal(ExprNodeId::new(sid(7201)), num(6.0)),
                2.0,
            ))
            .unwrap();
        let environment = EvaluationEnvironment::new();
        let values = evaluate_scene_bindings(
            SceneBindingInputs {
                model: &model,
                library: &library,
                tokens: None,
                bindings: &bindings,
                context: model.context(),
                environment: &environment,
                base: Some(&Stored),
            },
            |_| true,
        );
        for target in [&a, &b] {
            let outcome = values.get(target).unwrap();
            assert_eq!(outcome.value, None);
            assert!(
                outcome.failure.as_deref().unwrap().contains("순환"),
                "{outcome:?}"
            );
        }
        assert_eq!(values.get(&c).unwrap().value, Some(Some(num(3.0))));
        assert_eq!(values.failures().count(), 2);
        // 오류 문장은 사람이 읽는 문장입니다(Debug 출력 아님).
        let error = PresentationError::UnknownView { view: sid(3) }.to_string();
        assert!(error.starts_with("문서에 없는 View"), "{error}");
    }

    #[test]
    fn model_bindings_read_node_owned_records() {
        use stellar_document::binding_record::{BindingOwner, BindingRecord};
        let mut model = model();
        let binding = divide(
            700,
            path(0x0108),
            ExprNode::literal(ExprNodeId::new(sid(7001)), num(1.0)),
            2.0,
        );
        model
            .set_binding(BindingRecord {
                id: sid(700),
                target: path(0x0108),
                value_type: TypeSpec::required(ExpressionType::Number),
                owner: BindingOwner::Node(sid(10)),
                source: binding.source().clone(),
            })
            .unwrap();
        let (set, unreadable) = model_bindings(&model);
        assert!(unreadable.is_empty());
        assert_eq!(set.len(), 1);
        assert_eq!(set.iter().next().unwrap(), &binding);
        let environment =
            environment_from_codes([(3, TypedValue::Number(FiniteF32::new(35.0).unwrap()))])
                .unwrap();
        assert_eq!(
            environment.value(EnvironmentKey::new(3)),
            Some(TypedValue::Number(FiniteF32::new(35.0).unwrap()))
        );
    }
}
