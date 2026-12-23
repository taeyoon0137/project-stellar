//! MotionSpec 생성·변경·삭제 command (XXX.1.6, ADR-0094 결정 4).
//!
//! [`MotionCommand`]는 document 계층 closed enum command입니다(Component Property command와 같은 방식). 적용 전에
//! 전부 검증하고(실패하면 모음 불변), 적용하면 정확히 되돌리는 inverse command를 돌려줍니다.
//!
//! - `Create`: 새 spec을 추가합니다. 대상이 있고 보간할 수 있는지, 시작 조건 변수가 있는지 검사합니다. inverse는 `Delete`.
//! - `Replace`: 같은 id의 spec을 바꿉니다(소유자는 바꿀 수 없음). 새 spec을 `Create`와 같이 검사합니다. inverse는 이전
//!   spec의 `Restore`.
//! - `Delete`: spec을 지웁니다. inverse는 `Restore`.
//! - `Restore`: inverse 전용입니다. 대상 검사 없이 spec을 되살리거나(없을 때) 이전 값으로 되돌립니다(있을 때). 대상이
//!   이미 사라진 spec도 그대로 되살아나 orphan 진단으로 남습니다.
//!
//! 대상 속성·node가 삭제되어도 이 command 계층은 MotionSpec을 지우지 않습니다. 남은 spec은 [`super::world::diagnose`]가
//! `motion-orphan-target`으로 보고합니다.

use std::fmt;

use super::set::{MotionSet, MotionSetError};
use super::spec::{MotionSpec, MotionSpecId};
use super::world::{check_targets, diagnose, MotionCheckError, MotionDiagnostic, MotionWorld};

/// MotionSpec command.
#[derive(Debug, Clone, PartialEq)]
pub enum MotionCommand {
    /// 추가합니다.
    Create(MotionSpec),
    /// 같은 id의 spec을 바꿉니다.
    Replace(MotionSpec),
    /// 지웁니다.
    Delete(MotionSpecId),
    /// inverse 전용: 검사 없이 되살리거나 되돌립니다.
    Restore(MotionSpec),
}

/// command 오류.
#[derive(Debug, Clone, PartialEq)]
pub enum MotionCommandError {
    /// 모음 오류(id 중복·없음).
    Set(MotionSetError),
    /// 대상·조건 검사 실패.
    Check(MotionCheckError),
    /// `Replace`가 소유자를 바꾸려 했습니다.
    OwnerChanged(MotionSpecId),
}

impl fmt::Display for MotionCommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MotionCommandError::Set(e) => e.fmt(f),
            MotionCommandError::Check(e) => e.fmt(f),
            MotionCommandError::OwnerChanged(id) => {
                write!(f, "MotionSpec 소유자는 바꿀 수 없습니다: {id}")
            }
        }
    }
}

impl std::error::Error for MotionCommandError {}

impl From<MotionSetError> for MotionCommandError {
    fn from(e: MotionSetError) -> MotionCommandError {
        MotionCommandError::Set(e)
    }
}

/// 적용 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct MotionCommandOutcome {
    /// 정확히 되돌리는 command.
    pub inverse: MotionCommand,
    /// 적용 뒤 바뀐 spec의 진단(삭제면 빈 목록).
    pub diagnostics: Vec<MotionDiagnostic>,
}

impl MotionCommand {
    /// 대상 spec id.
    pub fn id(&self) -> MotionSpecId {
        match self {
            MotionCommand::Create(spec)
            | MotionCommand::Replace(spec)
            | MotionCommand::Restore(spec) => spec.id(),
            MotionCommand::Delete(id) => *id,
        }
    }

    /// 모음을 바꾸지 않고 검증합니다.
    pub fn validate(
        &self,
        set: &MotionSet,
        world: &dyn MotionWorld,
    ) -> Result<(), MotionCommandError> {
        match self {
            MotionCommand::Create(spec) => {
                if set.get(spec.id()).is_some() {
                    return Err(MotionSetError::DuplicateId(spec.id()).into());
                }
                check_targets(spec, world).map_err(MotionCommandError::Check)
            }
            MotionCommand::Replace(spec) => {
                let current = set
                    .get(spec.id())
                    .ok_or(MotionSetError::UnknownId(spec.id()))?;
                if current.owner() != spec.owner() {
                    return Err(MotionCommandError::OwnerChanged(spec.id()));
                }
                check_targets(spec, world).map_err(MotionCommandError::Check)
            }
            MotionCommand::Delete(id) => {
                set.get(*id).ok_or(MotionSetError::UnknownId(*id))?;
                Ok(())
            }
            MotionCommand::Restore(_) => Ok(()),
        }
    }

    /// 검증 후 적용하고 inverse를 돌려줍니다. 실패하면 모음은 바뀌지 않습니다.
    pub fn apply(
        &self,
        set: &mut MotionSet,
        world: &dyn MotionWorld,
    ) -> Result<MotionCommandOutcome, MotionCommandError> {
        self.validate(set, world)?;
        let (inverse, changed) = match self {
            MotionCommand::Create(spec) => {
                set.insert(spec.clone())?;
                (MotionCommand::Delete(spec.id()), Some(spec))
            }
            MotionCommand::Replace(spec) => {
                let previous = set.replace(spec.clone())?;
                (MotionCommand::Restore(previous), Some(spec))
            }
            MotionCommand::Delete(id) => {
                let removed = set.remove(*id)?;
                (MotionCommand::Restore(removed), None)
            }
            MotionCommand::Restore(spec) => {
                let inverse = match set.get(spec.id()) {
                    Some(_) => MotionCommand::Restore(set.replace(spec.clone())?),
                    None => {
                        set.insert(spec.clone())?;
                        MotionCommand::Delete(spec.id())
                    }
                };
                (inverse, Some(spec))
            }
        };
        Ok(MotionCommandOutcome {
            inverse,
            diagnostics: changed.map(|s| diagnose(s, world)).unwrap_or_default(),
        })
    }
}
