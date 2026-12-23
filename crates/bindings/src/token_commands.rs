//! 토큰 생성·삭제·rename·expression 변경 command (VIII.5.5).
//!
//! [`TokenCommand`]는 직렬화 가능한 닫힌 enum이며 `validate`·`apply`를 제공합니다. `apply`는 먼저 검증하고, 성공하면
//! 적용 직후 상태를 되돌리는 **inverse command**를 돌려줍니다(`apply(forward)` 후 `apply(inverse)`는 원래 registry와
//! 같은 상태). 검증에 실패하면 registry를 바꾸지 않습니다.
//!
//! **참조 정책**
//!
//! - 새 default expression(생성·expression 변경)은 type 검사를 통과하고, 참조하는 토큰이 모두 존재하며 그 scope에서
//!   보여야 하고(VIII.5.2), cycle을 만들지 않아야 합니다(VIII.5.3). 삭제된(orphan) 토큰을 새로 참조할 수 없습니다.
//! - inbound 참조가 있는 토큰의 삭제는 **orphan plan** 없이는 거부합니다. inbound 참조는 그 토큰을 default
//!   expression에서 읽는 다른 토큰과, source에서 읽는 binding(live·orphan 모두, [`BindingStore`])입니다. plan은 현재
//!   inbound 참조 토큰·binding 목록과 정확히 같아야 합니다(오래된 plan 거부, [`TokenOrphanPlan::current`]). plan으로
//!   삭제하면 참조 표현식과 binding source는 바꾸지 않고, 삭제된 토큰의 ID·scope·이름·마지막 타입을
//!   [`TokenTombstone`]으로 보존합니다(§14.4, 자동 삭제 금지). 그 토큰을 읽던 live binding은 binding validator(VIII.8.1
//!   `orphan_broken`)가 orphan으로 옮깁니다.
//! - 라이브러리 scope 토큰은 사용 프로젝트에서 읽기 전용입니다(외부 라이브러리 수정 정책).
//!
//! 이 command는 Phase VII command 기반(CommandId·origin·base revision·transaction)이 생기기 전의 토큰 전용 형태입니다.
//! Phase VII가 구현되면 그 command enum의 variant로 옮깁니다.

use std::collections::BTreeSet;
use std::fmt;

use stellar_core_types::reference::TokenRef;
use stellar_expressions::ast::ExpressionAst;
use stellar_expressions::typecheck::ReferenceTypes;

use crate::binding::BindingId;
use crate::graph_view::TokenGraphView;
use crate::orphan::BindingStore;
use crate::registry::{ReferenceIssue, RegistryError, TokenRegistry, TokenScope, TokenTombstone};
use crate::token::{
    check_expression, TokenDefinition, TokenName, TokenReferenceTypes, TokenSetError, TokenType,
    TokenTypeError,
};
use crate::token_graph::TokenCycle;

/// inbound 참조가 있는 토큰 삭제를 허용하는 명시 계획. 참조를 끊지 않고 orphan 상태로 둡니다.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TokenOrphanPlan {
    /// 삭제로 orphan 참조가 될 토큰(현재 inbound 참조와 정확히 같아야 함).
    pub referrers: BTreeSet<TokenRef>,
    /// 삭제로 orphan 참조가 될 binding(live·orphan, 현재 inbound binding 참조와 정확히 같아야 함).
    pub bindings: BTreeSet<BindingId>,
}

impl TokenOrphanPlan {
    /// `token`의 현재 inbound 참조(토큰 default expression과 live·orphan binding source)로 만든 plan.
    pub fn current(
        registry: &TokenRegistry,
        bindings: &BindingStore,
        token: TokenRef,
    ) -> TokenOrphanPlan {
        // binding 쪽은 저장소의 토큰 역참조 index로 그 토큰을 읽는 binding만 봅니다(XVI.4.8).
        TokenOrphanPlan {
            referrers: registry.referrers(token),
            bindings: bindings.bindings_reading(token),
        }
    }

    /// inbound 참조가 하나도 없으면 `true`.
    pub fn is_empty(&self) -> bool {
        self.referrers.is_empty() && self.bindings.is_empty()
    }
}

/// 토큰 command (VIII.5.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenCommand {
    /// scope에 토큰을 만듭니다.
    Create {
        /// 대상 scope.
        scope: TokenScope,
        /// 정의.
        definition: TokenDefinition,
    },
    /// 토큰을 삭제합니다. inbound 참조가 있으면 `orphan_plan`이 필요합니다. plan이 있으면 orphan 기록을 남깁니다.
    Delete {
        /// 대상 토큰.
        token: TokenRef,
        /// orphan plan.
        orphan_plan: Option<TokenOrphanPlan>,
    },
    /// 이름을 바꿉니다(참조는 ID라 그대로).
    Rename {
        /// 대상 토큰.
        token: TokenRef,
        /// 새 이름.
        name: TokenName,
    },
    /// default expression을 바꿉니다.
    SetExpression {
        /// 대상 토큰.
        token: TokenRef,
        /// 새 default expression.
        expression: ExpressionAst,
    },
}

/// command 검증·적용 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenCommandError {
    /// scope·ID·이름 오류(registry 규칙).
    Registry(RegistryError),
    /// 라이브러리 scope는 읽기 전용입니다.
    ReadOnlyScope(TokenScope),
    /// default expression type 오류.
    Type(TokenTypeError),
    /// 새 표현식의 토큰 참조가 없거나(`Dangling`), 보이지 않거나(`NotVisible`), 삭제된 토큰(`Orphaned`)입니다.
    InvalidReference(ReferenceIssue),
    /// 표현식이 토큰 cycle을 만듭니다.
    Cycle(TokenCycle),
    /// inbound 참조가 있는데 orphan plan이 없습니다.
    InboundReferences {
        /// 삭제하려는 토큰.
        token: TokenRef,
        /// 현재 inbound 참조(토큰·binding).
        inbound: TokenOrphanPlan,
    },
    /// orphan plan의 참조 목록이 현재 inbound 참조와 다릅니다.
    StaleOrphanPlan {
        /// 삭제하려는 토큰.
        token: TokenRef,
        /// 현재 inbound 참조.
        actual: TokenOrphanPlan,
        /// plan이 가정한 참조.
        planned: TokenOrphanPlan,
    },
    /// orphan 기록이 있는 ID를 다른 scope·이름·타입으로 다시 만들려고 합니다.
    TombstoneMismatch(TokenTombstone),
}

impl fmt::Display for TokenCommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TokenCommandError::Registry(error) => write!(f, "{error}"),
            TokenCommandError::ReadOnlyScope(scope) => write!(f, "{scope}는 읽기 전용입니다"),
            TokenCommandError::Type(error) => write!(f, "{error}"),
            TokenCommandError::InvalidReference(issue) => write!(f, "잘못된 토큰 참조: {issue:?}"),
            TokenCommandError::Cycle(cycle) => write!(f, "{cycle}"),
            TokenCommandError::InboundReferences { token, inbound } => write!(
                f,
                "토큰 {}를 토큰 {}개·binding {}개가 참조해 orphan plan 없이 삭제할 수 없습니다",
                token.id(),
                inbound.referrers.len(),
                inbound.bindings.len()
            ),
            TokenCommandError::StaleOrphanPlan { token, .. } => {
                write!(
                    f,
                    "토큰 {}의 orphan plan이 현재 참조와 다릅니다",
                    token.id()
                )
            }
            TokenCommandError::TombstoneMismatch(tombstone) => write!(
                f,
                "삭제된 토큰 {}는 같은 scope·이름·타입으로만 다시 만들 수 있습니다",
                tombstone.token.id()
            ),
        }
    }
}

impl std::error::Error for TokenCommandError {}

impl From<RegistryError> for TokenCommandError {
    fn from(error: RegistryError) -> TokenCommandError {
        TokenCommandError::Registry(error)
    }
}

fn unknown(token: TokenRef) -> TokenCommandError {
    TokenCommandError::Registry(RegistryError::Set(TokenSetError::UnknownToken(token)))
}

/// 편집 가능한 토큰의 scope(라이브러리 거부).
fn writable_scope(
    registry: &TokenRegistry,
    token: TokenRef,
) -> Result<TokenScope, TokenCommandError> {
    let scope = registry.scope_of(token).ok_or_else(|| unknown(token))?;
    if matches!(scope, TokenScope::Library(_)) {
        return Err(TokenCommandError::ReadOnlyScope(scope));
    }
    Ok(scope)
}

/// `token`(scope `scope`)의 새 default expression을 검사합니다: 참조 존재·가시성, cycle, type.
fn check_new_expression(
    registry: &TokenRegistry,
    scope: TokenScope,
    token: TokenRef,
    token_type: TokenType,
    expression: &ExpressionAst,
    others: &dyn ReferenceTypes,
) -> Result<(), TokenCommandError> {
    let references: BTreeSet<TokenRef> = expression
        .referenced_targets()
        .into_iter()
        .filter_map(|target| match target {
            stellar_expressions::ast::ReferenceTarget::Token(t) => Some(*t),
            _ => None,
        })
        .collect();
    if references.contains(&token) {
        return Err(TokenCommandError::Cycle(TokenCycle {
            path: vec![token, token],
        }));
    }
    for &target in &references {
        match registry.scope_of(target) {
            Some(target_scope) if registry.is_visible(scope, target_scope) => {}
            Some(target_scope) => {
                return Err(TokenCommandError::InvalidReference(
                    ReferenceIssue::NotVisible {
                        token,
                        from: scope,
                        target,
                        target_scope,
                    },
                ))
            }
            None if registry.tombstone(target).is_some() => {
                return Err(TokenCommandError::InvalidReference(
                    ReferenceIssue::Orphaned { token, target },
                ))
            }
            None => {
                return Err(TokenCommandError::InvalidReference(
                    ReferenceIssue::Dangling { token, target },
                ))
            }
        }
    }
    if let Some(cycle) = TokenGraphView::new(registry).cycle_if_references(token, &references) {
        return Err(TokenCommandError::Cycle(cycle));
    }
    let types = TokenReferenceTypes {
        tokens: registry,
        others,
    };
    check_expression(token_type, expression, &types).map_err(TokenCommandError::Type)
}

impl TokenCommand {
    /// registry를 바꾸지 않고 command를 검증합니다. `bindings`는 토큰을 읽는 binding(삭제 inbound 참조 검사),
    /// `others`는 토큰이 아닌 참조의 타입 제공자입니다.
    pub fn validate(
        &self,
        registry: &TokenRegistry,
        bindings: &BindingStore,
        others: &dyn ReferenceTypes,
    ) -> Result<(), TokenCommandError> {
        match self {
            TokenCommand::Create { scope, definition } => {
                let id = definition.id();
                if matches!(scope, TokenScope::Library(_)) {
                    return Err(TokenCommandError::ReadOnlyScope(*scope));
                }
                let set = registry
                    .set(*scope)
                    .ok_or(RegistryError::UnknownScope(*scope))?;
                if let Some(existing) = registry.scope_of(id) {
                    return Err(RegistryError::IdInOtherScope {
                        token: id,
                        existing,
                    }
                    .into());
                }
                if let Some(existing) = set.by_name(definition.name().as_str()) {
                    return Err(RegistryError::Set(TokenSetError::DuplicateName {
                        name: definition.name().clone(),
                        existing: existing.id(),
                    })
                    .into());
                }
                if let Some(tombstone) = registry.tombstone(id) {
                    if tombstone.scope != *scope
                        || &tombstone.name != definition.name()
                        || tombstone.token_type != definition.token_type()
                    {
                        return Err(TokenCommandError::TombstoneMismatch(tombstone.clone()));
                    }
                }
                check_new_expression(
                    registry,
                    *scope,
                    id,
                    definition.token_type(),
                    definition.default_expression(),
                    others,
                )
            }
            TokenCommand::Delete { token, orphan_plan } => {
                writable_scope(registry, *token)?;
                let inbound = TokenOrphanPlan::current(registry, bindings, *token);
                match orphan_plan {
                    None if !inbound.is_empty() => Err(TokenCommandError::InboundReferences {
                        token: *token,
                        inbound,
                    }),
                    Some(plan) if *plan != inbound => Err(TokenCommandError::StaleOrphanPlan {
                        token: *token,
                        actual: inbound,
                        planned: plan.clone(),
                    }),
                    _ => Ok(()),
                }
            }
            TokenCommand::Rename { token, name } => {
                let scope = writable_scope(registry, *token)?;
                match registry
                    .set(scope)
                    .and_then(|set| set.by_name(name.as_str()))
                {
                    Some(existing) if existing.id() != *token => {
                        Err(RegistryError::Set(TokenSetError::DuplicateName {
                            name: name.clone(),
                            existing: existing.id(),
                        })
                        .into())
                    }
                    _ => Ok(()),
                }
            }
            TokenCommand::SetExpression { token, expression } => {
                let scope = writable_scope(registry, *token)?;
                let token_type = registry
                    .resolve(*token)
                    .map(|resolved| resolved.definition.token_type())
                    .ok_or_else(|| unknown(*token))?;
                check_new_expression(registry, scope, *token, token_type, expression, others)
            }
        }
    }

    /// 검증 후 적용하고 inverse command를 돌려줍니다. 검증에 실패하면 registry는 그대로입니다. binding은 읽기만
    /// 합니다(삭제로 끊긴 live binding의 orphan 전환은 binding validator의 몫).
    pub fn apply(
        self,
        registry: &mut TokenRegistry,
        bindings: &BindingStore,
        others: &dyn ReferenceTypes,
    ) -> Result<TokenCommand, TokenCommandError> {
        self.validate(registry, bindings, others)?;
        match self {
            TokenCommand::Create { scope, definition } => {
                let id = definition.id();
                let restored = registry.remove_tombstone(id);
                if let Err(error) = registry.insert(scope, definition) {
                    if let Some(tombstone) = restored {
                        registry.insert_tombstone(tombstone);
                    }
                    return Err(error.into());
                }
                let orphan_plan =
                    restored.map(|_| TokenOrphanPlan::current(registry, bindings, id));
                Ok(TokenCommand::Delete {
                    token: id,
                    orphan_plan,
                })
            }
            TokenCommand::Delete { token, orphan_plan } => {
                let (scope, definition) = registry.remove(token).ok_or_else(|| unknown(token))?;
                if orphan_plan.is_some() {
                    registry.insert_tombstone(TokenTombstone {
                        token,
                        scope,
                        name: definition.name().clone(),
                        token_type: definition.token_type(),
                    });
                }
                Ok(TokenCommand::Create { scope, definition })
            }
            TokenCommand::Rename { token, name } => {
                let previous = registry.rename(token, name)?;
                Ok(TokenCommand::Rename {
                    token,
                    name: previous,
                })
            }
            TokenCommand::SetExpression { token, expression } => {
                let previous = registry.replace_expression(token, expression)?;
                Ok(TokenCommand::SetExpression {
                    token,
                    expression: previous,
                })
            }
        }
    }
}
