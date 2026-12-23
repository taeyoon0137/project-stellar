//! 이벤트 dispatch·조건 평가·action commit (IX.5.5).
//!
//! 한 이벤트의 처리는 **원자적**입니다:
//!
//! 1. 이벤트 payload가 이벤트 종류(IX.5.2)와 맞는지 확인합니다.
//! 2. 인스턴스의 현재 상태를 snapshot으로 고정합니다.
//! 3. 그 이벤트를 trigger로 가진 transition을 **목록 순서(우선순위)** 로 보며 조건을 평가합니다. 조건이 없으면
//!    참입니다. 처음 참인 transition 하나만 실행합니다(결정론).
//! 4. 그 transition의 모든 `SetState` 값을 **snapshot 기준으로** 평가합니다. 앞 action의 결과가 뒤 action의
//!    입력이 되지 않으므로 action 순서가 값 계산을 바꾸지 않습니다. emit 목록은 action 순서를 따릅니다.
//! 5. 모든 값이 준비된 뒤에만 store에 한꺼번에 commit합니다.
//!
//! 조건·값 평가 중 하나라도 오류(0으로 나누기, 한도 초과 등)면 상태를 전혀 바꾸지 않고 오류를 돌려줍니다.

use std::collections::BTreeMap;
use std::fmt;

use stellar_core_types::reference::ComponentRef;
use stellar_core_types::typed_value::TypedValue;
use stellar_expressions::ast::ReferenceTarget;
use stellar_expressions::eval::EvalError;

use super::definition::ComponentLibrary;
use super::state_machine::{
    event_payload_path, state_value_path, SemanticActionId, StateVariableId, TransitionAction,
    TransitionId, Trigger,
};
use super::state_store::{InstanceKey, PreviewSessionId, StateStore, StateStoreError};

/// dispatch 결과.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DispatchOutcome {
    /// 실행한 transition(없으면 반응한 transition 없음).
    pub fired: Option<TransitionId>,
    /// emit한 semantic action(action 순서).
    pub emitted: Vec<SemanticActionId>,
    /// commit한 상태 값(action 순서).
    pub committed: Vec<(StateVariableId, Option<TypedValue>)>,
}

/// dispatch 오류. 어떤 오류든 상태는 바뀌지 않습니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DispatchError {
    /// store·인스턴스 오류.
    Store(StateStoreError),
    /// 이벤트 payload가 이벤트 종류와 맞지 않습니다.
    PayloadMismatch {
        /// 이벤트.
        event: Trigger,
    },
    /// 조건식 평가 오류.
    Condition {
        /// transition.
        transition: TransitionId,
        /// 원인.
        error: Box<EvalError>,
    },
    /// set 값 평가 오류.
    Action {
        /// transition.
        transition: TransitionId,
        /// 변수.
        variable: StateVariableId,
        /// 원인.
        error: Box<EvalError>,
    },
}

impl fmt::Display for DispatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DispatchError::Store(err) => write!(f, "{err}"),
            DispatchError::PayloadMismatch { event } => {
                write!(f, "이벤트 payload가 이벤트 종류와 맞지 않습니다: {event:?}")
            }
            DispatchError::Condition { transition, error } => write!(
                f,
                "transition {} 조건 평가 실패: {error}",
                transition.stable_id()
            ),
            DispatchError::Action {
                transition,
                variable,
                error,
            } => write!(
                f,
                "transition {}의 상태 변수 {} 값 평가 실패: {error}",
                transition.stable_id(),
                variable.stable_id()
            ),
        }
    }
}

impl std::error::Error for DispatchError {}

impl From<StateStoreError> for DispatchError {
    fn from(err: StateStoreError) -> DispatchError {
        DispatchError::Store(err)
    }
}

/// 이벤트 하나를 인스턴스 상태 머신에 dispatch합니다.
///
/// `event`는 trigger와 같은 형식의 이벤트 식별(`Event { kind, source }` 또는 nested action)이고
/// `payload`는 이벤트 값입니다. `properties`는 인스턴스의 유효 Property 값입니다
/// ([`effective_property_values`](super::state_store::effective_property_values)).
#[allow(clippy::too_many_arguments)]
pub fn dispatch(
    store: &mut StateStore,
    session: PreviewSessionId,
    library: &ComponentLibrary,
    component: ComponentRef,
    key: &InstanceKey,
    properties: &BTreeMap<ReferenceTarget, Option<TypedValue>>,
    event: Trigger,
    payload: Option<TypedValue>,
) -> Result<DispatchOutcome, DispatchError> {
    let accepted = match event {
        Trigger::Event { kind, .. } => kind.accepts_payload(payload.as_ref()),
        Trigger::NestedAction { .. } => payload.is_none(),
    };
    if !accepted {
        return Err(DispatchError::PayloadMismatch { event });
    }
    let entry = library
        .get(component)
        .ok_or(StateStoreError::ComponentNotFound { component })?;
    let snapshot = store
        .state(session, key)
        .ok_or_else(|| StateStoreError::UnknownInstance {
            instance: key.clone(),
        })?
        .clone();

    // 평가 입력: 유효 Property 값 + snapshot 상태 값 + 이벤트 payload(transition별 경로).
    let mut values = properties.clone();
    for (variable, value) in &snapshot {
        values.insert(
            ReferenceTarget::Property(state_value_path(*variable)),
            value.clone(),
        );
    }

    let machine = entry.state_machine();
    let mut fired = None;
    for transition in machine.transitions() {
        if transition.trigger() != event {
            continue;
        }
        let payload_target = ReferenceTarget::Property(event_payload_path(transition.id()));
        if transition.payload_type().is_some() {
            values.insert(payload_target.clone(), payload.clone());
        }
        let truth = match transition.condition() {
            None => true,
            Some(condition) => {
                let value =
                    condition
                        .evaluate(&values)
                        .map_err(|error| DispatchError::Condition {
                            transition: transition.id(),
                            error: Box::new(error),
                        })?;
                value == Some(TypedValue::Boolean(true))
            }
        };
        if truth {
            fired = Some(transition);
            break;
        }
        values.remove(&payload_target);
    }
    let Some(transition) = fired else {
        return Ok(DispatchOutcome::default());
    };

    let mut committed = Vec::new();
    let mut emitted = Vec::new();
    for action in transition.actions() {
        match action {
            TransitionAction::SetState { variable, value } => {
                let result = value
                    .evaluate(&values)
                    .map_err(|error| DispatchError::Action {
                        transition: transition.id(),
                        variable: *variable,
                        error: Box::new(error),
                    })?;
                committed.push((*variable, result));
            }
            TransitionAction::Emit { action } => emitted.push(*action),
        }
    }
    store.commit(session, library, component, key, &committed)?;
    Ok(DispatchOutcome {
        fired: Some(transition.id()),
        emitted,
        committed,
    })
}
