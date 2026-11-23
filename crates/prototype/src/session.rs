//! 프리뷰 세션과 tick 처리 순서 (XXX.3.3~XXX.3.6, ADR-0025 결정 2.7~2.9, ADR-0094 결정 6).
//!
//! [`PreviewSession`]은 컴포넌트 인스턴스 하나(와 그 nested instance)의 프리뷰 상태를 **세션 메모리에만** 둡니다. 문서
//! 원본(library·binding·MotionSpec)은 공유 참조로만 읽으므로 프리뷰 조작이 저장 bytes를 바꿀 수 없습니다(XXX.3.6).
//!
//! tick 하나의 처리 순서는 고정입니다([`PreviewSession::advance`]).
//!
//! 1. **입력 이벤트**: 입력 순서대로 포인터 입력을 제스처 판정기(이벤트 원천 node별)에 넣어 이벤트로 바꾸고, 직접 이벤트를
//!    더합니다. 그 뒤 판정기마다(원천 StableId 순) tick 끝 판정(long press)을 더합니다.
//! 2. **펄스 dispatch**: 이벤트를 차례로 dispatch(IX.5.5)하고, emit된 semantic action을 [`PulseRouter`]가 정한 다음 펄스로
//!    이어 너비 우선으로 처리합니다. 모든 dispatch는 작업 사본에 하고, 끝나면 한꺼번에 commit합니다(원자). 연쇄 깊이가
//!    [`SessionConfig::max_dispatch_depth`]를 넘으면 [`SessionDiagnostic::PulseDepthExceeded`]를 내고 그 tick의 상태 변화를
//!    모두 버립니다.
//! 3. **MotionSpec 시작·재지정**: 바뀐 상태 변수에 대해 시작 조건이 성립한 MotionSpec(id 순)의 대상마다, 지금 표시 중인 값을
//!    시작값으로 잡습니다(진행 중인 motion이면 그 현재 값에서 재지정).
//! 4. **binding 재평가**: 바뀐 상태 변수에 영향받는 binding만 scheduler(VIII.6.4)로 재평가하고, 그 값을 3의 끝값으로
//!    씁니다. 상태 변화가 없는 tick은 binding을 하나도 평가하지 않습니다(XXX.3.4).
//! 5. **보간**: 진행 중인 motion만 그 tick의 값으로 표본을 뽑습니다(XXX.3.2). 끝난 motion은 지웁니다.
//!
//! 환경 key `reduced_motion`이 켜져 있으면 대체 동작이 `instant`인 MotionSpec은 끝값으로 바로 바꿉니다(XXX.3.5).
//!
//! # 세션 열기 (XXX.4.3, ADR-0141 결정 2)
//!
//! [`PreviewSession::open`]은 인스턴스 하나([`SessionSubject`])를 고정 환경([`SessionOptions`])으로 엽니다.
//!
//! - **환경 고정**: 등록된 환경 key 전부를 세션을 열 때의 [`EvaluationEnvironment`] 값(명시 값 또는 registry 기본값)으로
//!   binding source에 넣습니다. Target Profile 환경(`platform`·`os_version`·`api_level`)은 호출자가 profile 환경 값으로
//!   이 환경을 만들어 넘깁니다. 세션 중 바꿀 수 있는 key는 `reduced_motion`([`PreviewSession::set_reduced_motion`])뿐입니다.
//! - **Context**: 해석기([`ContextResolver`])를 주면 루트 인스턴스 정의의 binding 가운데 Context를 읽는 것을 그 인스턴스
//!   chain의 site로 해석해 binding graph에 잇습니다([`crate::context`]와 같은 함수). provision producer는 scene node의
//!   것과 이 인스턴스 chain 안의 것만 둡니다.
//! - **nested instance**: 루트 정의 tree 안 ComponentInstance node를 재귀로 펼쳐 상태를 초기화합니다(인스턴스 payload의
//!   Property override 반영, 깊이 상한 [`MAX_NESTING_DEPTH`]). nested instance가 emit한 action은 부모의 `NestedAction`이
//!   됩니다.

use std::collections::{BTreeMap, VecDeque};

use stellar_bindings::binding::BindingSet;
use stellar_bindings::binding::ValueBinding;
use stellar_bindings::graph::DependencyNode;
use stellar_bindings::registry::TokenRegistry;
use stellar_bindings::scheduler::{BindingEvaluator, SchedulerError, StaticSources};
use stellar_core_types::ids::StableId;
use stellar_core_types::property::PropertyPath;
use stellar_core_types::reference::ComponentRef;
use stellar_core_types::typed_value::TypedValue;
use stellar_document::component::definition::ComponentLibrary;
use stellar_document::component::instance::ComponentInstancePayload;
use stellar_document::component::state_dispatch::{dispatch, DispatchError};
use stellar_document::component::state_machine::{
    state_value_path, SemanticActionId, StateVariableId, Trigger,
};
use stellar_document::component::state_store::{
    effective_property_values, InstanceKey, InstanceState, PreviewSessionId, StateStore,
    StateStoreError,
};
use stellar_document::context::resolve::{ContextResolver, ContextSite, ResolveError};
use stellar_document::context::set::ContextKeys;
use stellar_document::motion::{
    check_endpoints, EndpointError, MotionOwner, MotionSet, MotionSpec, MotionSpecId, ReducedMotion,
};
use stellar_document::node_kind::NodeKind;
use stellar_expressions::ast::{EnvironmentKey, ReferenceTarget};
use stellar_expressions::environment::{key_info, EvaluationEnvironment, ALL_KEYS, REDUCED_MOTION};
use stellar_expressions::types::TypeSpec;
use stellar_expressions::vm::EvalLimits;

use crate::clock::{ticks_to_ms, PreviewClock, Tick};
use crate::context::{binding_consumers, context_graph};
use crate::gesture::{GestureRecognizer, OutOfOrder, PointerInput, PointerSample};
use crate::timing::sample;

/// 세션 설정.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionConfig {
    /// 펄스 연쇄 dispatch 깊이 상한(첫 이벤트가 깊이 0).
    pub max_dispatch_depth: u32,
    /// 환경 key `reduced_motion`.
    pub reduced_motion: bool,
}

impl Default for SessionConfig {
    fn default() -> SessionConfig {
        SessionConfig {
            max_dispatch_depth: 16,
            reduced_motion: false,
        }
    }
}

/// tick 하나의 입력.
#[derive(Debug, Clone, PartialEq)]
pub enum TickInput {
    /// 이벤트 원천 node의 포인터 입력(제스처 판정을 거칩니다).
    Pointer {
        /// 원천 node.
        source: StableId,
        /// 입력.
        input: PointerInput,
    },
    /// 루트 인스턴스에 바로 보내는 이벤트.
    Event {
        /// trigger.
        trigger: Trigger,
        /// payload.
        payload: Option<TypedValue>,
    },
    /// nested instance(또는 루트) 하나의 이벤트 원천 node 포인터 입력(제스처 판정을 거칩니다).
    InstancePointer {
        /// 인스턴스.
        instance: InstanceKey,
        /// 그 인스턴스 정의 tree의 원천 node.
        source: StableId,
        /// 입력.
        input: PointerInput,
    },
    /// nested instance(또는 루트) 하나에 바로 보내는 이벤트.
    InstanceEvent {
        /// 인스턴스.
        instance: InstanceKey,
        /// trigger.
        trigger: Trigger,
        /// payload.
        payload: Option<TypedValue>,
    },
}

/// nested instance 펼침 깊이 상한(루트 아래 단계 수).
pub const MAX_NESTING_DEPTH: usize = 64;

/// 세션을 여는 인스턴스.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionSubject {
    /// 컴포넌트.
    pub component: ComponentRef,
    /// 루트 인스턴스 key(scene 인스턴스면 [`InstanceKey::scene`]).
    pub instance: InstanceKey,
    /// 인스턴스의 유효 Property 값(override 또는 default).
    pub properties: BTreeMap<ReferenceTarget, Option<TypedValue>>,
}

impl SessionSubject {
    /// 컴포넌트 정의 하나를 Property default로 여는 대상. 루트 key는 컴포넌트 StableId입니다.
    pub fn component(library: &ComponentLibrary, component: ComponentRef) -> SessionSubject {
        SessionSubject {
            component,
            instance: InstanceKey::scene(component.id()),
            properties: property_values(library, component),
        }
    }

    /// scene ComponentInstance node 하나(payload의 Property override 반영).
    pub fn scene_instance(
        library: &ComponentLibrary,
        instance: StableId,
        payload: &ComponentInstancePayload,
    ) -> Result<SessionSubject, SessionError> {
        let component = payload.component();
        let entry = library.get(component).ok_or(SessionError::Store(
            StateStoreError::ComponentNotFound { component },
        ))?;
        Ok(SessionSubject {
            component,
            instance: InstanceKey::scene(instance),
            properties: effective_property_values(entry, payload),
        })
    }
}

/// 세션을 여는 고정 환경.
#[derive(Clone, Copy)]
pub struct SessionOptions<'c> {
    /// 설정. `reduced_motion`은 `environment`의 값으로 덮어씁니다.
    pub config: SessionConfig,
    /// 환경 입력(세션 동안 고정, `reduced_motion`만 바꿀 수 있음).
    pub environment: &'c EvaluationEnvironment,
    /// Context 해석기(없으면 Context를 잇지 않음).
    pub context: Option<&'c ContextResolver<'c>>,
}

/// 펄스 하나: 어느 인스턴스의 어떤 trigger인지.
#[derive(Debug, Clone, PartialEq)]
pub struct Pulse {
    /// 인스턴스.
    pub instance: InstanceKey,
    /// trigger.
    pub trigger: Trigger,
    /// payload.
    pub payload: Option<TypedValue>,
}

/// emit된 semantic action을 다음 펄스로 잇는 규칙.
pub trait PulseRouter {
    /// `instance`가 `action`을 emit했을 때 이어지는 펄스(순서대로 처리).
    fn route(&self, instance: &InstanceKey, action: SemanticActionId) -> Vec<Pulse>;
}

/// 기본 규칙: nested instance가 emit한 action은 부모 인스턴스의 `NestedAction` trigger가 됩니다.
#[derive(Debug, Clone, Default)]
pub struct ParentRouter {
    parents: BTreeMap<InstanceKey, (InstanceKey, StableId)>,
}

impl PulseRouter for ParentRouter {
    fn route(&self, instance: &InstanceKey, action: SemanticActionId) -> Vec<Pulse> {
        match self.parents.get(instance) {
            Some((parent, node)) => vec![Pulse {
                instance: parent.clone(),
                trigger: Trigger::NestedAction {
                    instance: *node,
                    action,
                },
                payload: None,
            }],
            None => Vec::new(),
        }
    }
}

/// 세션 진단.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionDiagnostic {
    /// 펄스 연쇄 깊이 상한 초과. 그 tick의 상태 변화는 버렸습니다.
    PulseDepthExceeded {
        /// 상한.
        limit: u32,
    },
    /// 이벤트 하나의 dispatch 실패(그 이벤트의 상태 변화 없음).
    Dispatch(DispatchError),
    /// 보간할 수 없는 끝값. 끝값으로 바로 바꿨습니다.
    Endpoint {
        /// MotionSpec.
        motion: MotionSpecId,
        /// 대상.
        target: PropertyPath,
        /// 원인.
        error: EndpointError,
    },
    /// 포인터 입력 tick 순서 오류.
    OutOfOrder(OutOfOrder),
    /// binding 재평가 실패(그 tick의 표시 값은 앞 값을 유지).
    Scheduler(SchedulerError),
}

/// 진행 중인 motion.
#[derive(Debug, Clone, PartialEq)]
struct ActiveMotion {
    motion: MotionSpecId,
    start: TypedValue,
    end: TypedValue,
    start_tick: Tick,
}

/// tick 하나의 결과.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TickReport {
    /// tick.
    pub tick: Tick,
    /// dispatch한 펄스 수.
    pub dispatched: usize,
    /// commit한 상태 변화(변수 id 순).
    pub state_changes: Vec<(StateVariableId, Option<TypedValue>)>,
    /// 이 tick에 평가한 binding 수.
    pub binding_evaluations: usize,
    /// 시작(또는 재지정)한 motion.
    pub motions_started: Vec<(MotionSpecId, PropertyPath)>,
    /// 진행 중인 motion 수(보간 후).
    pub active_motions: usize,
    /// 진단.
    pub diagnostics: Vec<SessionDiagnostic>,
}

/// 세션 생성 오류.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionError {
    /// 상태 store 오류.
    Store(StateStoreError),
    /// binding scheduler 오류.
    Scheduler(SchedulerError),
    /// Context 해석 오류.
    Context(ResolveError),
    /// nested instance payload를 읽을 수 없습니다.
    NestedPayload {
        /// 정의 tree의 ComponentInstance node.
        node: StableId,
    },
    /// nested instance가 [`MAX_NESTING_DEPTH`]보다 깊습니다.
    NestingTooDeep {
        /// 넘은 인스턴스.
        instance: InstanceKey,
    },
}

/// 프리뷰 세션(문서를 쓰지 않음).
pub struct PreviewSession<'a> {
    library: &'a ComponentLibrary,
    motions: Vec<&'a MotionSpec>,
    session: PreviewSessionId,
    root: InstanceKey,
    instances: BTreeMap<InstanceKey, ComponentRef>,
    properties: BTreeMap<InstanceKey, BTreeMap<ReferenceTarget, Option<TypedValue>>>,
    parents: ParentRouter,
    router: Option<Box<dyn PulseRouter + 'a>>,
    store: StateStore,
    evaluator: BindingEvaluator,
    targets: Vec<PropertyPath>,
    clock: PreviewClock,
    recognizers: BTreeMap<(InstanceKey, StableId), GestureRecognizer>,
    environment: EvaluationEnvironment,
    active: BTreeMap<PropertyPath, ActiveMotion>,
    displayed: BTreeMap<PropertyPath, Option<TypedValue>>,
    config: SessionConfig,
    input_log: Vec<(Tick, TickInput)>,
    motion_log: Vec<(Tick, bool)>,
    trace: Vec<u8>,
}

fn reduced_motion_key() -> Option<EnvironmentKey> {
    Some(REDUCED_MOTION)
}

fn reduced_motion_of(environment: &EvaluationEnvironment) -> bool {
    environment.value(REDUCED_MOTION) == Some(TypedValue::Boolean(true))
}

/// 루트 정의 tree를 대상으로 하는 binding만 고릅니다.
fn scope_bindings(bindings: &BindingSet, entry_contains: impl Fn(StableId) -> bool) -> BindingSet {
    let mut scoped = BindingSet::new();
    for binding in bindings.iter() {
        if entry_contains(binding.target().root()) {
            // 같은 모음에서 왔으므로 id·target 중복이 없습니다.
            let _ = scoped.insert(binding.clone());
        }
    }
    scoped
}

fn property_values(
    library: &ComponentLibrary,
    component: ComponentRef,
) -> BTreeMap<ReferenceTarget, Option<TypedValue>> {
    library
        .get(component)
        .map(|entry| {
            entry
                .property_records()
                .map(|record| {
                    (
                        ReferenceTarget::ComponentProperty(record.id().stable_id()),
                        record.default_value().cloned(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

impl<'a> PreviewSession<'a> {
    /// 컴포넌트 `component` 인스턴스 하나의 세션을 엽니다. binding은 그 정의 tree를 대상으로 하는 것만 씁니다. 환경은
    /// registry 기본값에 `config.reduced_motion`만 넣은 값이고 Context는 잇지 않습니다([`PreviewSession::open`]의 간단형).
    pub fn new(
        library: &'a ComponentLibrary,
        tokens: &'a TokenRegistry,
        bindings: &'a BindingSet,
        motions: &'a MotionSet,
        component: ComponentRef,
        config: SessionConfig,
    ) -> Result<PreviewSession<'a>, SessionError> {
        let environment = EvaluationEnvironment::new()
            .with(REDUCED_MOTION, TypedValue::Boolean(config.reduced_motion))
            .unwrap_or_default();
        PreviewSession::open(
            library,
            tokens,
            bindings,
            motions,
            SessionSubject::component(library, component),
            SessionOptions {
                config,
                environment: &environment,
                context: None,
            },
        )
    }

    /// 인스턴스 `subject`의 세션을 고정 환경 `options`로 엽니다(module 문서 "세션 열기").
    pub fn open(
        library: &'a ComponentLibrary,
        tokens: &'a TokenRegistry,
        bindings: &'a BindingSet,
        motions: &'a MotionSet,
        subject: SessionSubject,
        options: SessionOptions<'_>,
    ) -> Result<PreviewSession<'a>, SessionError> {
        let SessionSubject {
            component,
            instance: root,
            properties,
        } = subject;
        let mut config = options.config;
        let environment = options.environment.clone();
        config.reduced_motion = reduced_motion_of(&environment);
        let session_id = root
            .ids()
            .first()
            .copied()
            .unwrap_or_else(|| component.id());
        let session = PreviewSessionId::new(session_id);
        let mut store = StateStore::new();
        store.open_session(session).map_err(SessionError::Store)?;
        let state = store
            .initialize(session, library, component, root.clone(), &properties)
            .map_err(SessionError::Store)?
            .clone();
        let entry = library.get(component).ok_or(SessionError::Store(
            StateStoreError::ComponentNotFound { component },
        ))?;
        let scoped = scope_bindings(bindings, |id| entry.tree().contains(id));
        let mut sources = StaticSources::new();
        for variable in entry.state_machine().variables() {
            sources.insert(
                DependencyNode::Property(state_value_path(variable.id())),
                (
                    variable.value_type(),
                    state.get(&variable.id()).cloned().flatten(),
                ),
            );
        }
        for record in entry.property_records() {
            let target = ReferenceTarget::ComponentProperty(record.id().stable_id());
            let value = properties
                .get(&target)
                .cloned()
                .unwrap_or_else(|| record.default_value().cloned());
            sources.insert(
                DependencyNode::ComponentProperty(record.id().stable_id()),
                (record.value_type(), value),
            );
        }
        // 등록된 환경 key 전부를 세션을 열 때의 값으로 고정합니다(VIII.7.2 missing 기본값 포함).
        for key in ALL_KEYS {
            if let (Some(info), Some(value)) = (key_info(key), environment.value(key)) {
                sources.insert(
                    DependencyNode::Environment(key),
                    (TypeSpec::required(info.value_type), Some(value)),
                );
            }
        }
        let evaluator = match options.context {
            Some(resolver) => {
                let chain = root.ids().to_vec();
                let consumers = binding_consumers(&scoped, |binding: &ValueBinding| {
                    Some(ContextSite::virtual_node(
                        chain.clone(),
                        binding.target().root(),
                    ))
                });
                let keys = ContextKeys::new(resolver.context());
                let mut graph =
                    context_graph(resolver, &keys, &consumers).map_err(SessionError::Context)?;
                graph.provisions.retain(|provision| {
                    provision.node.instances.is_empty()
                        || provision.node.instances.starts_with(&chain)
                });
                BindingEvaluator::with_context(
                    tokens,
                    &scoped,
                    &graph,
                    &sources,
                    EvalLimits::DEFAULT,
                )
            }
            None => BindingEvaluator::new(tokens, &scoped, &sources),
        }
        .map_err(SessionError::Scheduler)?;
        let mut targets: Vec<PropertyPath> = scoped.iter().map(|b| b.target().clone()).collect();
        targets.sort();
        let mut displayed = BTreeMap::new();
        for target in &targets {
            displayed.insert(target.clone(), base_value(&evaluator, target));
        }
        let mut instances = BTreeMap::new();
        instances.insert(root.clone(), component);
        let mut by_instance = BTreeMap::new();
        by_instance.insert(root.clone(), properties);
        let mut motions: Vec<&MotionSpec> = motions
            .owned_by(MotionOwner::Component(component))
            .collect();
        motions.sort_by_key(|m| m.id());
        let mut opened = PreviewSession {
            library,
            motions,
            session,
            root: root.clone(),
            instances,
            properties: by_instance,
            parents: ParentRouter::default(),
            router: None,
            store,
            evaluator,
            targets,
            clock: PreviewClock::new(),
            recognizers: BTreeMap::new(),
            environment,
            active: BTreeMap::new(),
            displayed,
            config,
            input_log: Vec::new(),
            motion_log: Vec::new(),
            trace: Vec::new(),
        };
        opened.register_nested(&root, component, 0)?;
        Ok(opened)
    }

    /// `parent` 인스턴스(컴포넌트 `component`) 정의 tree 안 ComponentInstance node를 재귀로 펼칩니다(StableId 순).
    fn register_nested(
        &mut self,
        parent: &InstanceKey,
        component: ComponentRef,
        depth: usize,
    ) -> Result<(), SessionError> {
        let library = self.library;
        let Some(entry) = library.get(component) else {
            return Ok(());
        };
        for node in entry.tree().iter() {
            if node.kind != NodeKind::ComponentInstance {
                continue;
            }
            let payload = ComponentInstancePayload::decode_for(node.kind, &node.payload)
                .map_err(|_| SessionError::NestedPayload { node: node.id })?;
            let child = payload.component();
            let child_entry = library.get(child).ok_or(SessionError::Store(
                StateStoreError::ComponentNotFound { component: child },
            ))?;
            if depth >= MAX_NESTING_DEPTH {
                let mut chain = parent.ids().to_vec();
                chain.push(node.id);
                return Err(SessionError::NestingTooDeep {
                    instance: InstanceKey::chain(chain),
                });
            }
            let properties = effective_property_values(child_entry, &payload);
            let key = self.insert_nested(parent.clone(), node.id, child, properties)?;
            self.register_nested(&key, child, depth + 1)?;
        }
        Ok(())
    }

    fn insert_nested(
        &mut self,
        parent: InstanceKey,
        node: StableId,
        component: ComponentRef,
        properties: BTreeMap<ReferenceTarget, Option<TypedValue>>,
    ) -> Result<InstanceKey, SessionError> {
        let mut chain = parent.ids().to_vec();
        chain.push(node);
        let key = InstanceKey::chain(chain);
        self.store
            .initialize(
                self.session,
                self.library,
                component,
                key.clone(),
                &properties,
            )
            .map_err(SessionError::Store)?;
        self.instances.insert(key.clone(), component);
        self.properties.insert(key.clone(), properties);
        self.parents.parents.insert(key.clone(), (parent, node));
        Ok(key)
    }

    /// nested instance를 더합니다(Property default). 그 인스턴스가 emit한 action은 부모의 `NestedAction`이 됩니다.
    /// [`PreviewSession::open`]은 정의 tree의 nested instance를 이미 펼치므로, 이 함수는 정의 tree 밖 연결(시험·호스트
    /// 연결)에만 씁니다.
    pub fn add_nested_instance(
        &mut self,
        parent: InstanceKey,
        node: StableId,
        component: ComponentRef,
    ) -> Result<InstanceKey, SessionError> {
        let properties = property_values(self.library, component);
        self.insert_nested(parent, node, component, properties)
    }

    /// 펼친 인스턴스 key(루트 포함, key 순).
    pub fn instances(&self) -> impl Iterator<Item = &InstanceKey> + '_ {
        self.instances.keys()
    }

    /// 세션을 연 순간의 고정 환경. 세션 중 `reduced_motion` 변경은 여기 반영하지 않고
    /// [`PreviewSession::motion_preference_log`]와 [`PreviewSession::reduced_motion`]이 답합니다.
    pub fn environment(&self) -> &EvaluationEnvironment {
        &self.environment
    }

    /// 지금 `reduced_motion` 값(열 때 값 + 세션 중 변경).
    pub fn reduced_motion(&self) -> bool {
        self.config.reduced_motion
    }

    /// 펄스 연결 규칙을 바꿉니다(기본은 [`ParentRouter`]).
    pub fn set_router(&mut self, router: Box<dyn PulseRouter + 'a>) {
        self.router = Some(router);
    }

    /// 루트 인스턴스 key.
    pub fn root(&self) -> &InstanceKey {
        &self.root
    }

    /// 지금 tick.
    pub fn tick(&self) -> Tick {
        self.clock.tick()
    }

    /// 인스턴스 상태.
    pub fn state(&self, instance: &InstanceKey) -> Option<&InstanceState> {
        self.store.state(self.session, instance)
    }

    /// 표시 중인 속성 값.
    pub fn displayed(&self, target: &PropertyPath) -> Option<&Option<TypedValue>> {
        self.displayed.get(target)
    }

    /// `reduced_motion` 변경 로그(세션 메모리): (바꾼 시점의 tick, 값). tick `t`의 변경은 tick `t`를 처리한 뒤, `t + 1`
    /// 전에 적용된 것입니다(0이면 첫 tick 전). 입력 기록(XXX.4.2)이 함께 적습니다.
    pub fn motion_preference_log(&self) -> &[(Tick, bool)] {
        &self.motion_log
    }

    /// 입력 로그(세션 메모리).
    pub fn input_log(&self) -> &[(Tick, TickInput)] {
        &self.input_log
    }

    /// 값 trace canonical bytes(tick마다 표시 값과 루트 상태).
    pub fn trace_bytes(&self) -> &[u8] {
        &self.trace
    }

    /// 환경 key `reduced_motion`을 바꿉니다. 그 key를 읽는 binding만 재평가합니다. 켜면 진행 중인 motion 중 대체 동작이
    /// `instant`인 것은 끝값으로 바로 바꿉니다.
    pub fn set_reduced_motion(&mut self, on: bool) -> usize {
        self.motion_log.push((self.clock.tick(), on));
        // 여는 순간의 환경(`environment`)은 그대로 둡니다. 기록은 그 값을 환경 줄로, 이 변경은 로그로 적습니다.
        self.config.reduced_motion = on;
        if on {
            let motions = &self.motions;
            let instant: Vec<(PropertyPath, TypedValue)> = self
                .active
                .iter()
                .filter(|(_, active)| {
                    motions.iter().any(|m| {
                        m.id() == active.motion && m.reduced_motion() == ReducedMotion::Instant
                    })
                })
                .map(|(target, active)| (target.clone(), active.end.clone()))
                .collect();
            for (target, end) in instant {
                self.active.remove(&target);
                self.displayed.insert(target, Some(end));
            }
        }
        let Some(key) = reduced_motion_key() else {
            return 0;
        };
        let node = DependencyNode::Environment(key);
        if self.evaluator.graph().index_of(&node).is_none() {
            return 0;
        }
        let evaluated = self
            .evaluator
            .update_sources(vec![(node, Some(TypedValue::Boolean(on)))])
            .map(|r| r.evaluated)
            .unwrap_or(0);
        self.refresh_unanimated();
        evaluated
    }

    /// 끝값이 바뀐 진행 중 motion을 취소하고, motion이 없는 대상의 표시 값을 binding 값으로 맞춥니다.
    fn refresh_unanimated(&mut self) {
        let stale: Vec<PropertyPath> = self
            .active
            .iter()
            .filter(|(target, motion)| {
                base_value(&self.evaluator, target).as_ref() != Some(&motion.end)
            })
            .map(|(target, _)| target.clone())
            .collect();
        for target in stale {
            self.active.remove(&target);
        }
        for target in &self.targets {
            if !self.active.contains_key(target) {
                self.displayed
                    .insert(target.clone(), base_value(&self.evaluator, target));
            }
        }
    }

    fn route(&self, instance: &InstanceKey, action: SemanticActionId) -> Vec<Pulse> {
        match &self.router {
            Some(router) => router.route(instance, action),
            None => self.parents.route(instance, action),
        }
    }

    /// 한 tick 나아갑니다(처리 순서는 module 문서).
    pub fn advance(&mut self, inputs: Vec<TickInput>) -> TickReport {
        let tick = self.clock.advance();
        let mut report = TickReport {
            tick,
            ..TickReport::default()
        };

        // 1. 입력 이벤트.
        let mut pulses: Vec<Pulse> = Vec::new();
        for input in inputs {
            self.input_log.push((tick, input.clone()));
            let (instance, source, input) = match input {
                TickInput::Pointer { source, input } => (self.root.clone(), source, input),
                TickInput::InstancePointer {
                    instance,
                    source,
                    input,
                } => (instance, source, input),
                TickInput::Event { trigger, payload } => {
                    pulses.push(Pulse {
                        instance: self.root.clone(),
                        trigger,
                        payload,
                    });
                    continue;
                }
                TickInput::InstanceEvent {
                    instance,
                    trigger,
                    payload,
                } => {
                    pulses.push(Pulse {
                        instance,
                        trigger,
                        payload,
                    });
                    continue;
                }
            };
            let recognizer = self
                .recognizers
                .entry((instance.clone(), source))
                .or_default();
            match recognizer.push(PointerSample { tick, input }) {
                Ok(events) => pulses.extend(events.into_iter().map(|e| Pulse {
                    instance: instance.clone(),
                    trigger: Trigger::Event {
                        kind: e.kind,
                        source,
                    },
                    payload: e.payload,
                })),
                Err(e) => report.diagnostics.push(SessionDiagnostic::OutOfOrder(e)),
            }
        }
        for ((instance, source), recognizer) in self.recognizers.iter_mut() {
            for e in recognizer.finish_tick(tick) {
                pulses.push(Pulse {
                    instance: instance.clone(),
                    trigger: Trigger::Event {
                        kind: e.kind,
                        source: *source,
                    },
                    payload: e.payload,
                });
            }
        }

        // 2. 펄스 dispatch(작업 사본, 원자 commit).
        let before = self.state(&self.root).cloned().unwrap_or_default();
        let mut work = self.store.clone();
        let mut queue: VecDeque<(Pulse, u32)> = pulses.into_iter().map(|p| (p, 0)).collect();
        let mut exceeded = false;
        while let Some((pulse, depth)) = queue.pop_front() {
            if depth > self.config.max_dispatch_depth {
                exceeded = true;
                break;
            }
            let Some(component) = self.instances.get(&pulse.instance).copied() else {
                continue;
            };
            let empty = BTreeMap::new();
            let properties = self.properties.get(&pulse.instance).unwrap_or(&empty);
            report.dispatched += 1;
            match dispatch(
                &mut work,
                self.session,
                self.library,
                component,
                &pulse.instance,
                properties,
                pulse.trigger,
                pulse.payload,
            ) {
                Ok(outcome) => {
                    for action in outcome.emitted {
                        for next in self.route(&pulse.instance, action) {
                            queue.push_back((next, depth + 1));
                        }
                    }
                }
                Err(error) => report.diagnostics.push(SessionDiagnostic::Dispatch(error)),
            }
        }
        if exceeded {
            report
                .diagnostics
                .push(SessionDiagnostic::PulseDepthExceeded {
                    limit: self.config.max_dispatch_depth,
                });
        } else {
            self.store = work;
        }
        let after = self.state(&self.root).cloned().unwrap_or_default();
        let changed: Vec<(StateVariableId, Option<TypedValue>)> = after
            .iter()
            .filter(|(var, value)| before.get(var) != Some(value))
            .map(|(var, value)| (*var, value.clone()))
            .collect();
        report.state_changes = changed.clone();

        // 3. MotionSpec 시작·재지정: 시작값은 지금 표시 중인 값.
        let mut pending: Vec<(MotionSpecId, PropertyPath, Option<TypedValue>)> = Vec::new();
        for spec in &self.motions {
            let variable = spec.start().variable();
            if !changed.iter().any(|(v, _)| *v == variable) {
                continue;
            }
            let old = before.get(&variable).cloned().flatten();
            let new = after.get(&variable).cloned().flatten();
            if !spec.start().fires(old.as_ref(), new.as_ref()) {
                continue;
            }
            for target in spec.targets() {
                if pending.iter().any(|(_, t, _)| t == target) {
                    // 같은 대상을 둘 이상의 MotionSpec이 잡으면 id가 앞선 것이 이깁니다.
                    continue;
                }
                let current = self.displayed.get(target).cloned().flatten();
                pending.push((spec.id(), target.clone(), current));
            }
        }

        // 4. binding 재평가(바뀐 상태 변수에 영향받는 binding만).
        let updates: Vec<(DependencyNode, Option<TypedValue>)> = changed
            .iter()
            .map(|(var, value)| {
                (
                    DependencyNode::Property(state_value_path(*var)),
                    value.clone(),
                )
            })
            .filter(|(node, _)| self.evaluator.graph().index_of(node).is_some())
            .collect();
        if !updates.is_empty() {
            match self.evaluator.update_sources(updates) {
                Ok(update) => report.binding_evaluations = update.evaluated,
                Err(error) => report.diagnostics.push(SessionDiagnostic::Scheduler(error)),
            }
        }
        for (motion, target, start) in pending {
            let end = base_value(&self.evaluator, &target);
            let spec = self.motions.iter().find(|m| m.id() == motion).copied();
            let instant = self.config.reduced_motion
                && spec.is_some_and(|s| s.reduced_motion() == ReducedMotion::Instant);
            report.motions_started.push((motion, target.clone()));
            if instant || start == end {
                self.active.remove(&target);
                self.displayed.insert(target, end);
                continue;
            }
            match check_endpoints(start.as_ref(), end.as_ref()) {
                Ok(_) => {
                    let (Some(start), Some(end)) = (start, end) else {
                        continue;
                    };
                    self.active.insert(
                        target,
                        ActiveMotion {
                            motion,
                            start,
                            end,
                            start_tick: tick,
                        },
                    );
                }
                Err(error) => {
                    report.diagnostics.push(SessionDiagnostic::Endpoint {
                        motion,
                        target: target.clone(),
                        error,
                    });
                    self.active.remove(&target);
                    self.displayed.insert(target, end);
                }
            }
        }
        // motion 없이 값이 바뀐 대상은 바로 바꿉니다. 진행 중인 motion의 끝값이 바뀌었는데 이 tick에 새 motion이 시작되지
        // 않았으면 그 motion을 취소하고 새 값으로 바로 바꿉니다(CSS transition: 끝값이 바뀌고 새 transition이 없으면 진행
        // 중인 transition은 취소됩니다).
        if report.binding_evaluations > 0 {
            self.refresh_unanimated();
        }

        // 5. 진행 중인 motion 보간.
        let mut finished = Vec::new();
        for (target, motion) in &self.active {
            let Some(spec) = self.motions.iter().find(|m| m.id() == motion.motion) else {
                finished.push(target.clone());
                continue;
            };
            let elapsed = ticks_to_ms(tick - motion.start_tick);
            match sample(spec, &motion.start, &motion.end, elapsed) {
                Ok((value, done)) => {
                    self.displayed.insert(target.clone(), Some(value));
                    if done {
                        finished.push(target.clone());
                    }
                }
                Err(error) => {
                    report.diagnostics.push(SessionDiagnostic::Endpoint {
                        motion: motion.motion,
                        target: target.clone(),
                        error,
                    });
                    self.displayed
                        .insert(target.clone(), Some(motion.end.clone()));
                    finished.push(target.clone());
                }
            }
        }
        for target in finished {
            self.active.remove(&target);
        }
        report.active_motions = self.active.len();
        self.record_trace(tick);
        report
    }

    fn record_trace(&mut self, tick: Tick) {
        let out = &mut self.trace;
        out.extend_from_slice(&tick.to_le_bytes());
        out.extend_from_slice(&(self.displayed.len() as u32).to_le_bytes());
        for (target, value) in &self.displayed {
            out.extend_from_slice(&target.to_canonical_bytes());
            put_value(out, value.as_ref());
        }
        let state = self
            .store
            .state(self.session, &self.root)
            .cloned()
            .unwrap_or_default();
        put_state(out, &state);
        // nested instance 상태(key 순, 루트 제외).
        let nested: Vec<&InstanceKey> =
            self.instances.keys().filter(|k| **k != self.root).collect();
        out.extend_from_slice(&(nested.len() as u32).to_le_bytes());
        for key in nested {
            out.extend_from_slice(&(key.ids().len() as u32).to_le_bytes());
            for id in key.ids() {
                out.extend_from_slice(&id.to_bytes());
            }
            let state = self
                .store
                .state(self.session, key)
                .cloned()
                .unwrap_or_default();
            put_state(out, &state);
        }
    }
}

fn put_state(out: &mut Vec<u8>, state: &InstanceState) {
    out.extend_from_slice(&(state.len() as u32).to_le_bytes());
    for (var, value) in state.iter() {
        out.extend_from_slice(&var.stable_id().to_bytes());
        put_value(out, value.as_ref());
    }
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

fn base_value(evaluator: &BindingEvaluator, target: &PropertyPath) -> Option<TypedValue> {
    evaluator
        .value(&DependencyNode::Property(target.clone()))
        .and_then(|v| v.as_ref().ok().cloned())
        .flatten()
}
