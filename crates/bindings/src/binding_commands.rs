//! binding 생성·교체·삭제 command (VIII.6.6).
//!
//! [`BindingCommand`]는 닫힌 enum이며 `validate`·`apply`를 제공합니다. `apply`는 먼저 검증하고 성공하면 inverse
//! command를 돌려줍니다. 검증 실패 시 binding 모음은 바뀌지 않습니다.
//!
//! 검증 규칙:
//!
//! - **type**: source 결과 타입이 target 기대 타입에 대입 가능해야 합니다(VIII.6.1 [`assignable`](crate::binding::assignable)).
//!   type mismatch는 적용 전 `validate`에서 거부합니다.
//! - **구조**: target 속성 하나에 binding 하나(VIII.6.2 [`BindingSet`]), 교체는 같은 target·owner 유지.
//! - **cycle**: 새 source가 통합 graph에 cycle을 만들면 거부합니다(VIII.6.3).
//! - **target 경로**: 호출자 검사([`BindingContext::targets`])가 거부한 target은 받지 않습니다. 문서 registry의 묶음
//!   key(`bundle-key-reference`, ADR-0075 결정 1)가 그 예입니다. bindings는 crate graph상 문서 crate에 의존하지
//!   않으므로 검사 함수(`stellar_document::css::bundle::bundle_key_reference`)를 호출자가 넘깁니다.
//!
//! 참조 타입은 토큰은 registry, binding이 있는 속성은 그 binding의 기대 타입, 나머지(binding 없는 속성·Component
//! Property·환경 입력)는 호출자 제공자([`BindingContext::others`])로 해석합니다.
//!
//! 토큰 command(VIII.5.5)와 같이 Phase VII command 기반이 생기기 전의 binding 전용 형태입니다.

use std::collections::BTreeSet;
use std::fmt;

use stellar_core_types::property::PropertyPath;

use stellar_expressions::ast::{ExpressionAst, ReferenceTarget};
use stellar_expressions::typecheck::ReferenceTypes;
use stellar_expressions::types::TypeSpec;

use crate::binding::{
    check_source, BindingId, BindingSet, BindingSetError, BindingTypeError, ValueBinding,
};
use crate::graph::{BindingCycle, DependencyNode};
use crate::graph_view::BindingGraphView;
use crate::registry::TokenRegistry;
use crate::token::TokenTypes;

/// binding command 검증 입력.
pub struct BindingContext<'a> {
    /// 토큰 registry(토큰 참조 타입·graph).
    pub tokens: &'a TokenRegistry,
    /// 토큰·binding 있는 속성 밖의 참조 타입.
    pub others: &'a dyn ReferenceTypes,
    /// target 속성 경로 검사(문서 registry 쪽 규칙, 호출자 제공).
    pub targets: &'a dyn TargetCheck,
}

/// binding target 경로 검사. 문서 쪽 구현은 묶음 key 참조를 `bundle_key_reference`로 진단합니다.
pub trait TargetCheck {
    /// `target`을 binding target으로 받을 수 없으면 이유를 돌려줍니다.
    fn reject_target(&self, target: &PropertyPath) -> Option<TargetRejection>;
}

/// target 거부 이유.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetRejection {
    /// 진단 코드(예: `bundle-key-reference`).
    pub code: &'static str,
    /// 사람이 읽는 이유.
    pub message: String,
}

/// 토큰·binding·호출자 제공자를 합친 참조 타입 view.
struct ContextTypes<'a> {
    context: &'a BindingContext<'a>,
    bindings: &'a BindingSet,
}

impl ReferenceTypes for ContextTypes<'_> {
    fn reference_type(&self, target: &ReferenceTarget) -> Option<TypeSpec> {
        match target {
            ReferenceTarget::Token(token) => self
                .context
                .tokens
                .token_type_of(*token)
                .map(|t| t.type_spec()),
            ReferenceTarget::Property(path) => match self.bindings.by_target(path) {
                Some(binding) => Some(binding.expected_type()),
                None => self.context.others.reference_type(target),
            },
            other => self.context.others.reference_type(other),
        }
    }
}

/// binding command (VIII.6.6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindingCommand {
    /// binding을 만듭니다.
    Create(ValueBinding),
    /// binding의 source와 기대 타입을 바꿉니다(target·owner 유지).
    Replace {
        /// 대상 binding.
        binding: BindingId,
        /// 새 source.
        source: ExpressionAst,
        /// 새 기대 타입.
        expected_type: TypeSpec,
    },
    /// binding을 삭제합니다.
    Delete(BindingId),
}

/// binding command 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindingCommandError {
    /// ID·target 구조 오류.
    Set(BindingSetError),
    /// type mismatch 또는 source 표현식 type 오류.
    Type(BindingTypeError),
    /// 새 source가 cycle을 만듭니다.
    Cycle(BindingCycle),
    /// target 경로를 호출자 검사가 거부했습니다.
    Target {
        /// target.
        target: PropertyPath,
        /// 이유.
        rejection: TargetRejection,
    },
}

impl fmt::Display for BindingCommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BindingCommandError::Set(error) => write!(f, "{error}"),
            BindingCommandError::Type(error) => write!(f, "{error}"),
            BindingCommandError::Cycle(cycle) => write!(f, "{cycle}"),
            BindingCommandError::Target { target, rejection } => write!(
                f,
                "{}: binding target {target:?}: {}",
                rejection.code, rejection.message
            ),
        }
    }
}

impl std::error::Error for BindingCommandError {}

impl From<BindingSetError> for BindingCommandError {
    fn from(error: BindingSetError) -> BindingCommandError {
        BindingCommandError::Set(error)
    }
}

/// `binding`(적용 후 모습)을 현재 모음에서 검사합니다: target 경로 → cycle(자기 참조 포함) → type.
fn check_binding(
    binding: &ValueBinding,
    bindings: &BindingSet,
    context: &BindingContext<'_>,
) -> Result<(), BindingCommandError> {
    if let Some(rejection) = context.targets.reject_target(binding.target()) {
        return Err(BindingCommandError::Target {
            target: binding.target().clone(),
            rejection,
        });
    }
    let node = DependencyNode::Property(binding.target().clone());
    let dependencies: BTreeSet<DependencyNode> = binding
        .references()
        .iter()
        .map(DependencyNode::from_target)
        .collect();
    if let Some(cycle) =
        BindingGraphView::new(context.tokens, bindings).cycle_if_dependencies(&node, &dependencies)
    {
        return Err(BindingCommandError::Cycle(cycle));
    }
    let types = ContextTypes { context, bindings };
    check_source(binding.expected_type(), binding.source(), &types)
        .map_err(BindingCommandError::Type)?;
    Ok(())
}

impl BindingCommand {
    /// 모음을 바꾸지 않고 검증합니다.
    pub fn validate(
        &self,
        bindings: &BindingSet,
        context: &BindingContext<'_>,
    ) -> Result<(), BindingCommandError> {
        match self {
            BindingCommand::Create(binding) => {
                if bindings.get(binding.id()).is_some() {
                    return Err(BindingSetError::DuplicateId(binding.id()).into());
                }
                if let Some(existing) = bindings.by_target(binding.target()) {
                    return Err(BindingSetError::DuplicateTarget {
                        target: binding.target().clone(),
                        existing: existing.id(),
                    }
                    .into());
                }
                check_binding(binding, bindings, context)
            }
            BindingCommand::Replace {
                binding,
                source,
                expected_type,
            } => {
                let current = bindings
                    .get(*binding)
                    .ok_or(BindingSetError::UnknownBinding(*binding))?;
                let next = current.with_source(source.clone(), *expected_type);
                check_binding(&next, bindings, context)
            }
            BindingCommand::Delete(binding) => {
                bindings
                    .get(*binding)
                    .ok_or(BindingSetError::UnknownBinding(*binding))?;
                Ok(())
            }
        }
    }

    /// 검증 후 적용하고 inverse command를 돌려줍니다.
    pub fn apply(
        self,
        bindings: &mut BindingSet,
        context: &BindingContext<'_>,
    ) -> Result<BindingCommand, BindingCommandError> {
        self.validate(bindings, context)?;
        match self {
            BindingCommand::Create(binding) => {
                let id = binding.id();
                bindings.insert(binding)?;
                Ok(BindingCommand::Delete(id))
            }
            BindingCommand::Replace {
                binding,
                source,
                expected_type,
            } => {
                let current = bindings
                    .get(binding)
                    .ok_or(BindingSetError::UnknownBinding(binding))?;
                let next = current.with_source(source, expected_type);
                let previous = bindings.replace(next)?;
                Ok(BindingCommand::Replace {
                    binding,
                    source: previous.source().clone(),
                    expected_type: previous.expected_type(),
                })
            }
            BindingCommand::Delete(binding) => {
                let removed = bindings
                    .remove(binding)
                    .ok_or(BindingSetError::UnknownBinding(binding))?;
                Ok(BindingCommand::Create(removed))
            }
        }
    }
}
