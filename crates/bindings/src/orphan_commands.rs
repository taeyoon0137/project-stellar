//! orphaned binding 재연결·명시 삭제 command (VIII.8.4).
//!
//! orphan(VIII.8.1)은 자동으로 다시 연결되거나 삭제되지 않습니다. 사용자가 명시적으로
//!
//! - [`OrphanCommand::Reconnect`] — 새 source(와 기대 타입)로 다시 연결해 live binding으로 되돌리거나,
//! - [`OrphanCommand::Delete`] — orphan을 삭제합니다.
//!
//! 두 command의 inverse는 각각 [`OrphanCommand::Orphanize`](재연결 전 orphan 그대로 복원)와
//! [`OrphanCommand::Restore`](삭제한 orphan 복원)입니다. `apply(forward)` 후 `apply(inverse)`는 원래 저장소와 같은
//! 상태입니다. 검증 실패 시 저장소는 바뀌지 않습니다.
//!
//! 재연결 검증: orphan이 있어야 하고, 같은 target에 live binding이 없어야 하며, 다시 연결한 binding이 현재 상태
//! ([`BindingWorld`])에서 깨지지 않아야 하고([`break_cause`]: target·참조 존재, type), cycle을 만들지 않아야 합니다.
//!
//! 토큰·binding command(VIII.5.5·VIII.6.6)와 같이 Phase VII command 기반이 생기기 전의 전용 형태입니다.

use std::collections::BTreeSet;
use std::fmt;

use stellar_expressions::ast::ExpressionAst;
use stellar_expressions::types::TypeSpec;

use crate::binding::{BindingId, BindingSetError};
use crate::graph::{BindingCycle, DependencyNode};
use crate::graph_view::BindingGraphView;
use crate::orphan::{break_cause, BindingStore, BindingWorld, OrphanCause, OrphanedBinding};
use crate::registry::TokenRegistry;

/// orphan command (VIII.8.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrphanCommand {
    /// orphan을 새 source와 기대 타입으로 다시 연결합니다(ID·target·owner 유지).
    Reconnect {
        /// orphan binding.
        binding: BindingId,
        /// 새 source.
        source: ExpressionAst,
        /// 새 기대 타입(target 속성의 현재 선언 타입).
        expected_type: TypeSpec,
    },
    /// orphan을 명시적으로 삭제합니다.
    Delete {
        /// orphan binding.
        binding: BindingId,
    },
    /// live binding을 주어진 orphan 상태로 되돌립니다(Reconnect의 inverse).
    Orphanize(OrphanedBinding),
    /// 삭제한 orphan을 복원합니다(Delete의 inverse).
    Restore(OrphanedBinding),
}

/// orphan command 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrphanCommandError {
    /// orphan이 없습니다.
    UnknownOrphan(BindingId),
    /// live binding이 없습니다.
    UnknownLive(BindingId),
    /// 같은 ID·target 규칙 위반.
    Set(BindingSetError),
    /// 다시 연결한 binding이 현재 상태에서 여전히 깨져 있습니다.
    StillBroken(OrphanCause),
    /// 다시 연결하면 cycle이 생깁니다.
    Cycle(BindingCycle),
    /// orphan으로 되돌릴 live binding과 orphan의 target·owner가 다릅니다.
    TargetMismatch(BindingId),
    /// 재연결 기대 타입이 target 속성의 현재 선언 타입과 다릅니다(target이 없으면 `declared`는 `None`).
    ExpectedTypeMismatch {
        /// 현재 선언 타입.
        declared: Option<TypeSpec>,
        /// 주어진 기대 타입.
        given: TypeSpec,
    },
}

impl fmt::Display for OrphanCommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OrphanCommandError::UnknownOrphan(id) => write!(f, "orphan binding이 없습니다: {id}"),
            OrphanCommandError::UnknownLive(id) => write!(f, "live binding이 없습니다: {id}"),
            OrphanCommandError::Set(error) => write!(f, "{error}"),
            OrphanCommandError::StillBroken(cause) => {
                write!(f, "다시 연결해도 깨져 있습니다: {cause}")
            }
            OrphanCommandError::Cycle(cycle) => write!(f, "{cycle}"),
            OrphanCommandError::TargetMismatch(id) => {
                write!(f, "binding {id}의 target·owner가 orphan과 다릅니다")
            }
            OrphanCommandError::ExpectedTypeMismatch { given, .. } => {
                write!(f, "기대 타입 {given}이 target 선언 타입과 다릅니다")
            }
        }
    }
}

impl std::error::Error for OrphanCommandError {}

impl OrphanCommand {
    /// 저장소를 바꾸지 않고 검증합니다.
    pub fn validate(
        &self,
        store: &BindingStore,
        tokens: &TokenRegistry,
        world: &dyn BindingWorld,
    ) -> Result<(), OrphanCommandError> {
        match self {
            OrphanCommand::Reconnect {
                binding,
                source,
                expected_type,
            } => {
                let orphan = store
                    .orphan(*binding)
                    .ok_or(OrphanCommandError::UnknownOrphan(*binding))?;
                if let Some(existing) = store.live().by_target(orphan.target()) {
                    return Err(OrphanCommandError::Set(BindingSetError::DuplicateTarget {
                        target: orphan.target().clone(),
                        existing: existing.id(),
                    }));
                }
                let next = orphan.binding().with_source(source.clone(), *expected_type);
                // 기대 타입은 target 속성의 현재 선언 타입이어야 합니다(target이 없으면 아래 판정이 TargetMissing).
                let declared = world.target_type(next.target());
                if declared.is_some_and(|declared| declared != *expected_type) {
                    return Err(OrphanCommandError::ExpectedTypeMismatch {
                        declared,
                        given: *expected_type,
                    });
                }
                let node = DependencyNode::Property(next.target().clone());
                let dependencies: BTreeSet<DependencyNode> = next
                    .references()
                    .iter()
                    .map(DependencyNode::from_target)
                    .collect();
                if let Some(cycle) = BindingGraphView::new(tokens, store.live())
                    .cycle_if_dependencies(&node, &dependencies)
                {
                    return Err(OrphanCommandError::Cycle(cycle));
                }
                match break_cause(&next, world) {
                    Some(cause) => Err(OrphanCommandError::StillBroken(cause)),
                    None => Ok(()),
                }
            }
            OrphanCommand::Delete { binding } => store
                .orphan(*binding)
                .map(|_| ())
                .ok_or(OrphanCommandError::UnknownOrphan(*binding)),
            OrphanCommand::Orphanize(orphan) => {
                let live = store
                    .live()
                    .get(orphan.id())
                    .ok_or(OrphanCommandError::UnknownLive(orphan.id()))?;
                if live.target() != orphan.target()
                    || live.scope_owner() != orphan.binding().scope_owner()
                {
                    return Err(OrphanCommandError::TargetMismatch(orphan.id()));
                }
                Ok(())
            }
            OrphanCommand::Restore(orphan) => {
                if store.orphan(orphan.id()).is_some() || store.live().get(orphan.id()).is_some() {
                    return Err(OrphanCommandError::Set(BindingSetError::DuplicateId(
                        orphan.id(),
                    )));
                }
                Ok(())
            }
        }
    }

    /// 검증 후 적용하고 inverse command를 돌려줍니다.
    pub fn apply(
        self,
        store: &mut BindingStore,
        tokens: &TokenRegistry,
        world: &dyn BindingWorld,
    ) -> Result<OrphanCommand, OrphanCommandError> {
        self.validate(store, tokens, world)?;
        match self {
            OrphanCommand::Reconnect {
                binding,
                source,
                expected_type,
            } => {
                let orphan = store
                    .remove_orphan(binding)
                    .ok_or(OrphanCommandError::UnknownOrphan(binding))?;
                let next = orphan.binding().with_source(source, expected_type);
                if let Err(error) = store.insert_live(next) {
                    store.insert_orphan(orphan);
                    return Err(OrphanCommandError::Set(error));
                }
                Ok(OrphanCommand::Orphanize(orphan))
            }
            OrphanCommand::Delete { binding } => {
                let orphan = store
                    .remove_orphan(binding)
                    .ok_or(OrphanCommandError::UnknownOrphan(binding))?;
                Ok(OrphanCommand::Restore(orphan))
            }
            OrphanCommand::Orphanize(orphan) => {
                let live = store
                    .remove_live(orphan.id())
                    .ok_or(OrphanCommandError::UnknownLive(orphan.id()))?;
                let inverse = OrphanCommand::Reconnect {
                    binding: orphan.id(),
                    source: live.source().clone(),
                    expected_type: live.expected_type(),
                };
                store.insert_orphan(orphan);
                Ok(inverse)
            }
            OrphanCommand::Restore(orphan) => {
                let id = orphan.id();
                store.insert_orphan(orphan);
                Ok(OrphanCommand::Delete { binding: id })
            }
        }
    }
}
