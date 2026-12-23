//! 상태 머신 진단 (IX.5.7).
//!
//! 저장을 막지 않는 작성 단계 진단입니다. 결과 순서는 transition 목록 순서(우선순위) → 진단 종류 순서라
//! 결정적입니다.
//!
//! - **unreachable transition**: 같은 trigger의 앞선 transition이 항상 참(조건 없음, 또는 참조 없는 조건이
//!   `true`로 평가)이면 뒤 transition은 실행될 수 없습니다(dispatch는 처음 참인 transition 하나만 실행,
//!   IX.5.5). 참조 없는 조건이 `false`로 평가되는 transition도 실행될 수 없습니다.
//! - **duplicate condition**: 같은 trigger의 앞선 transition과 조건식이 같습니다(node id를 무시한 구조 bytes
//!   동일 — [`CheckedExpression::structural_bytes`]). 앞 transition이 거짓이면 뒤도 거짓이라 뒤 transition은
//!   실행되지 않습니다.
//! - **missing target**: trigger가 가리키는 대상이 없습니다 — source node가 정의 tree에 없음, nested instance
//!   node가 없음, nested instance의 컴포넌트가 library에 없음(미해결 참조), nested 컴포넌트가 그 semantic
//!   action을 선언하지 않음. 정의 tree·다른 컴포넌트는 상태 머신과 따로 바뀌므로 오류가 아니라 진단입니다.

use std::collections::BTreeMap;

use stellar_core_types::ids::StableId;
use stellar_core_types::reference::ComponentRef;
use stellar_core_types::typed_value::TypedValue;
use stellar_expressions::ast::ReferenceTarget;

use super::definition::ComponentLibrary;
use super::instance::ComponentInstancePayload;
use super::state_machine::{SemanticActionId, Transition, TransitionId, Trigger};
use super::typed_expr::CheckedExpression;
use crate::node_kind::NodeKind;

/// missing target 종류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MissingTarget {
    /// 이벤트 source node가 정의 tree에 없습니다.
    SourceNode {
        /// node.
        node: StableId,
    },
    /// nested instance node가 정의 tree에 없습니다.
    NestedInstance {
        /// node.
        node: StableId,
    },
    /// nested instance가 참조하는 컴포넌트가 library에 없습니다.
    NestedComponent {
        /// nested instance.
        instance: StableId,
        /// 참조 컴포넌트.
        component: ComponentRef,
    },
    /// nested 컴포넌트가 semantic action을 선언하지 않습니다.
    NestedAction {
        /// nested instance.
        instance: StableId,
        /// 없는 action.
        action: SemanticActionId,
    },
}

/// 상태 머신 진단 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateDiagnostic {
    /// 실행될 수 없는 transition.
    Unreachable {
        /// 실행될 수 없는 transition.
        transition: TransitionId,
        /// 가리는 앞 transition(`None`이면 조건이 항상 거짓).
        shadowed_by: Option<TransitionId>,
    },
    /// 같은 trigger의 앞 transition과 조건이 같습니다.
    DuplicateCondition {
        /// 뒤 transition.
        transition: TransitionId,
        /// 같은 조건의 앞 transition.
        duplicate_of: TransitionId,
    },
    /// trigger 대상이 없습니다.
    MissingTarget {
        /// transition.
        transition: TransitionId,
        /// 없는 대상.
        target: MissingTarget,
    },
}

/// 참조 없는 조건의 상수 값(참조가 있거나 평가 실패면 `None`).
fn constant_truth(condition: &CheckedExpression) -> Option<bool> {
    if !condition.references().is_empty() {
        return None;
    }
    let none: BTreeMap<ReferenceTarget, Option<TypedValue>> = BTreeMap::new();
    match condition.evaluate(&none) {
        Ok(Some(TypedValue::Boolean(value))) => Some(value),
        _ => None,
    }
}

/// transition이 항상 참인지(조건 없음 또는 상수 참).
fn always_true(transition: &Transition) -> bool {
    match transition.condition() {
        None => true,
        Some(condition) => constant_truth(condition) == Some(true),
    }
}

/// `component` 상태 머신을 진단합니다. 컴포넌트가 없으면 빈 목록입니다.
pub fn diagnose_state_machine(
    library: &ComponentLibrary,
    component: ComponentRef,
) -> Vec<StateDiagnostic> {
    let Some(entry) = library.get(component) else {
        return Vec::new();
    };
    let transitions = entry.state_machine().transitions();
    let mut out = Vec::new();
    for (index, transition) in transitions.iter().enumerate() {
        let id = transition.id();
        let earlier = transitions[..index]
            .iter()
            .filter(|t| t.trigger() == transition.trigger());
        // unreachable / duplicate.
        let mut shadow = None;
        let mut duplicate = None;
        for previous in earlier {
            if shadow.is_none() && always_true(previous) {
                shadow = Some(previous.id());
            }
            if duplicate.is_none() {
                if let (Some(a), Some(b)) = (previous.condition(), transition.condition()) {
                    if a.structural_bytes() == b.structural_bytes() {
                        duplicate = Some(previous.id());
                    }
                }
            }
        }
        if let Some(shadowed_by) = shadow {
            out.push(StateDiagnostic::Unreachable {
                transition: id,
                shadowed_by: Some(shadowed_by),
            });
        } else if transition
            .condition()
            .is_some_and(|c| constant_truth(c) == Some(false))
        {
            out.push(StateDiagnostic::Unreachable {
                transition: id,
                shadowed_by: None,
            });
        }
        if let Some(duplicate_of) = duplicate {
            out.push(StateDiagnostic::DuplicateCondition {
                transition: id,
                duplicate_of,
            });
        }
        // missing target.
        let missing = match transition.trigger() {
            Trigger::Event { source, .. } => (!entry.tree().contains(source))
                .then_some(MissingTarget::SourceNode { node: source }),
            Trigger::NestedAction { instance, action } => match entry.tree().node(instance) {
                None => Some(MissingTarget::NestedInstance { node: instance }),
                Some(node) if node.kind != NodeKind::ComponentInstance => {
                    // 캡슐화 validator(IX.5.6)가 거부하는 상태라 저장된 머신에는 없습니다.
                    Some(MissingTarget::NestedInstance { node: instance })
                }
                Some(node) => match ComponentInstancePayload::decode(&node.payload) {
                    Err(_) => Some(MissingTarget::NestedInstance { node: instance }),
                    Ok(payload) => match library.get(payload.component()) {
                        None => Some(MissingTarget::NestedComponent {
                            instance,
                            component: payload.component(),
                        }),
                        Some(nested) => nested
                            .state_machine()
                            .action(action)
                            .is_none()
                            .then_some(MissingTarget::NestedAction { instance, action }),
                    },
                },
            },
        };
        if let Some(target) = missing {
            out.push(StateDiagnostic::MissingTarget {
                transition: id,
                target,
            });
        }
    }
    out
}
