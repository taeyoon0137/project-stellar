//! nested 컴포넌트 상태 캡슐화 validator (IX.5.6).
//!
//! 상태 머신은 **자기 컴포넌트의** 상태만 읽고 씁니다. nested instance의 상태는 직접 수정할 수 없고,
//! 공개 Property(상위 정의가 drilling, IX.4)와 공개 Event chain(nested instance가 emit하는 semantic action에
//! 반응하는 [`Trigger::NestedAction`])으로만 연결합니다(기술 아키텍처 15.3).
//!
//! 거부하는 직접 경로:
//!
//! - **직접 write**: 다른 컴포넌트 상태 머신의 변수를 `SetState`로 씁니다([`StateEncapsulationError::ForeignStateWrite`]).
//! - **직접 read**: 조건·값 표현식이 다른 컴포넌트 상태 변수를 읽습니다([`StateEncapsulationError::ForeignStateRead`]).
//! - **내부 이벤트 관찰**: trigger source가 다른 컴포넌트 정의 tree의 node(nested instance 내부)입니다
//!   ([`StateEncapsulationError::ForeignEventSource`]).
//! - **인스턴스가 아닌 nested action source**: `NestedAction`의 node가 자기 정의 tree의 ComponentInstance가
//!   아닙니다([`StateEncapsulationError::NotNestedInstance`]).
//!
//! 어떤 컴포넌트에도 없는 node·action(삭제됨, 외부 library 갱신)은 오류가 아니라 IX.5.7 진단(missing
//! target)입니다.

use std::fmt;

use stellar_core_types::ids::StableId;
use stellar_core_types::reference::ComponentRef;
use stellar_expressions::ast::ExpressionAst;

use super::definition::ComponentLibrary;
use super::state_machine::{
    state_reference, ActionSpec, StateMachineError, StateVariableId, TransitionId, TransitionSpec,
    Trigger,
};
use crate::node_kind::NodeKind;

/// 상태 캡슐화 위반.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateEncapsulationError {
    /// 다른 컴포넌트의 상태 변수를 직접 씁니다.
    ForeignStateWrite {
        /// transition.
        transition: TransitionId,
        /// 변수.
        variable: StateVariableId,
        /// 변수를 소유한 컴포넌트.
        owner: ComponentRef,
    },
    /// 다른 컴포넌트의 상태 변수를 직접 읽습니다.
    ForeignStateRead {
        /// transition.
        transition: TransitionId,
        /// 변수.
        variable: StateVariableId,
        /// 변수를 소유한 컴포넌트.
        owner: ComponentRef,
    },
    /// trigger source가 다른 컴포넌트 정의 tree의 node입니다.
    ForeignEventSource {
        /// transition.
        transition: TransitionId,
        /// node.
        node: StableId,
        /// node를 소유한 컴포넌트.
        owner: ComponentRef,
    },
    /// nested action source가 자기 정의 tree의 ComponentInstance가 아닙니다.
    NotNestedInstance {
        /// transition.
        transition: TransitionId,
        /// node.
        node: StableId,
    },
}

impl fmt::Display for StateEncapsulationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StateEncapsulationError::ForeignStateWrite {
                transition,
                variable,
                owner,
            } => write!(
                f,
                "transition {}이 컴포넌트 {}의 상태 변수 {}를 직접 씁니다",
                transition.stable_id(),
                owner.id(),
                variable.stable_id()
            ),
            StateEncapsulationError::ForeignStateRead {
                transition,
                variable,
                owner,
            } => write!(
                f,
                "transition {}이 컴포넌트 {}의 상태 변수 {}를 직접 읽습니다",
                transition.stable_id(),
                owner.id(),
                variable.stable_id()
            ),
            StateEncapsulationError::ForeignEventSource {
                transition,
                node,
                owner,
            } => write!(
                f,
                "transition {}이 컴포넌트 {} 내부 node {node}의 이벤트를 직접 관찰합니다",
                transition.stable_id(),
                owner.id()
            ),
            StateEncapsulationError::NotNestedInstance { transition, node } => write!(
                f,
                "transition {}의 nested action source {node}가 nested instance가 아닙니다",
                transition.stable_id()
            ),
        }
    }
}

impl std::error::Error for StateEncapsulationError {}

impl ComponentLibrary {
    /// 상태 변수를 소유한 컴포넌트.
    pub fn state_variable_owner(&self, variable: StateVariableId) -> Option<ComponentRef> {
        self.iter()
            .find(|entry| entry.state_machine().variable(variable).is_some())
            .map(|entry| entry.definition().reference())
    }

    /// transition 입력이 `component`의 상태 캡슐화 규칙을 지키는지 검사합니다.
    pub fn check_state_encapsulation(
        &self,
        component: ComponentRef,
        spec: &TransitionSpec,
    ) -> Result<(), StateEncapsulationError> {
        let transition = spec.id;
        let foreign = |variable: StateVariableId| {
            self.state_variable_owner(variable)
                .filter(|owner| *owner != component)
        };
        match spec.trigger {
            Trigger::Event { source, .. } => {
                if let Some(owner) = self.owner_of(source).filter(|owner| *owner != component) {
                    return Err(StateEncapsulationError::ForeignEventSource {
                        transition,
                        node: source,
                        owner,
                    });
                }
            }
            Trigger::NestedAction { instance, .. } => {
                let own_node = self
                    .get(component)
                    .and_then(|entry| entry.tree().node(instance));
                match (own_node, self.owner_of(instance)) {
                    (Some(node), _) if node.kind != NodeKind::ComponentInstance => {
                        return Err(StateEncapsulationError::NotNestedInstance {
                            transition,
                            node: instance,
                        })
                    }
                    (None, Some(owner)) if owner != component => {
                        return Err(StateEncapsulationError::ForeignEventSource {
                            transition,
                            node: instance,
                            owner,
                        })
                    }
                    _ => {}
                }
            }
        }
        let reads = |ast: &ExpressionAst| -> Result<(), StateEncapsulationError> {
            for target in ast.referenced_targets() {
                if let Some(variable) = state_reference(target) {
                    if let Some(owner) = foreign(variable) {
                        return Err(StateEncapsulationError::ForeignStateRead {
                            transition,
                            variable,
                            owner,
                        });
                    }
                }
            }
            Ok(())
        };
        if let Some(condition) = &spec.condition {
            reads(condition)?;
        }
        for action in &spec.actions {
            if let ActionSpec::SetState { variable, value } = action {
                if let Some(owner) = foreign(*variable) {
                    return Err(StateEncapsulationError::ForeignStateWrite {
                        transition,
                        variable: *variable,
                        owner,
                    });
                }
                reads(value)?;
            }
        }
        Ok(())
    }

    /// `component` 상태 머신 끝에 transition을 추가합니다. 상태 캡슐화(IX.5.6)를 먼저 검사한 뒤 상태 머신
    /// 규칙(IX.5.3)을 검사합니다. 실패하면 library는 변경되지 않습니다.
    pub fn add_transition(
        &mut self,
        component: ComponentRef,
        spec: TransitionSpec,
    ) -> Result<(), StateMachineError> {
        self.check_state_encapsulation(component, &spec)
            .map_err(StateMachineError::Encapsulation)?;
        let entry = self
            .get(component)
            .ok_or(StateMachineError::ComponentNotFound { component })?;
        let mut machine = entry.state_machine().clone();
        machine.add_transition(entry, spec)?;
        self.set_state_machine(component, machine)?;
        Ok(())
    }

    /// library 전체 상태 머신의 캡슐화를 검사합니다(library 디코딩 경로).
    pub(super) fn validate_loaded_state_machines(&self) -> Result<(), StateMachineError> {
        for entry in self.iter() {
            let component = entry.definition().reference();
            for transition in entry.state_machine().transitions() {
                self.check_state_encapsulation(component, &transition.to_spec())
                    .map_err(StateMachineError::Encapsulation)?;
            }
        }
        Ok(())
    }
}
