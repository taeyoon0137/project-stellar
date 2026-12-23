//! 인스턴스 PropertyOverride 생성·변경·reset command (IX.2.4).
//!
//! scene 인스턴스의 PropertyOverride map을 바꾸는 closed enum command입니다. 각 command는 적용 전에
//! 전부 검증하고(실패 시 scene 불변), 적용하면 정확히 되돌리는 **inverse command**를 돌려줍니다.
//!
//! - [`PropertyOverrideCommand::Set`]: 공개 property override를 만들거나 값을 바꿉니다. IX.2.3 규칙
//!   (공개·선언·타입 일치)을 검사합니다. 대상은 **이 인스턴스 정의의 property id**뿐이며 nested
//!   instance 경로를 받는 인자가 없습니다 — nested property를 상위 인스턴스에서 직접 바꾸는 API는
//!   제공하지 않습니다(IX.4.2).
//! - [`PropertyOverrideCommand::Reset`]: map entry를 **삭제**해 정의 default로 돌아갑니다. 희소 저장이므로
//!   reset 후 payload bytes는 override를 만든 적 없는 인스턴스와 같습니다. 정의에서 사라진 property의
//!   orphan override도 지울 수 있습니다.
//! - [`PropertyOverrideCommand::Restore`]: `Reset`의 inverse 전용입니다. 규칙을 다시 검사하지 않고
//!   지웠던 값을 그대로 되살립니다(orphan override의 undo도 정확히 복원). entry가 없는 상태에서만
//!   적용됩니다.
//!
//! Phase VII command 계층이 생기면 이 enum을 그 closed enum의 한 갈래로 등록합니다.

use std::fmt;

use stellar_core_types::ids::StableId;
use stellar_core_types::typed_value::TypedValue;

use super::definition::{ComponentLibrary, ComponentPropertyId};
use super::expansion::{ExpansionError, SceneIndex, ScenePayloads};
use super::instance::{ComponentInstancePayload, OverrideKey};
use super::override_rules::{check_override, PropertyOverrideError};
use crate::node_columns::NodeColumns;

/// PropertyOverride command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PropertyOverrideCommand {
    /// 공개 property override를 만들거나 바꿉니다.
    Set {
        /// scene 인스턴스.
        instance: StableId,
        /// 인스턴스 정의의 property.
        property: ComponentPropertyId,
        /// 새 값.
        value: TypedValue,
    },
    /// override entry를 삭제해 default로 돌아갑니다.
    Reset {
        /// scene 인스턴스.
        instance: StableId,
        /// property.
        property: ComponentPropertyId,
    },
    /// `Reset`의 inverse: 지운 값을 규칙 재검사 없이 되살립니다(entry가 없을 때만).
    Restore {
        /// scene 인스턴스.
        instance: StableId,
        /// property.
        property: ComponentPropertyId,
        /// 되살릴 값.
        value: TypedValue,
    },
}

/// PropertyOverride command 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverrideCommandError {
    /// override 규칙 위반(IX.2.3).
    Rule(PropertyOverrideError),
    /// reset할 override가 없습니다.
    NotOverridden {
        /// 인스턴스.
        instance: StableId,
        /// property.
        property: ComponentPropertyId,
    },
    /// restore 대상 entry가 이미 있습니다(inverse 적용 전제 위반).
    AlreadyOverridden {
        /// 인스턴스.
        instance: StableId,
        /// property.
        property: ComponentPropertyId,
    },
}

impl fmt::Display for OverrideCommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OverrideCommandError::Rule(err) => write!(f, "{err}"),
            OverrideCommandError::NotOverridden { instance, property } => write!(
                f,
                "인스턴스 {instance}에 property {} override가 없습니다",
                property.stable_id()
            ),
            OverrideCommandError::AlreadyOverridden { instance, property } => write!(
                f,
                "인스턴스 {instance}에 property {} override가 이미 있습니다",
                property.stable_id()
            ),
        }
    }
}

impl std::error::Error for OverrideCommandError {}

impl From<PropertyOverrideError> for OverrideCommandError {
    fn from(err: PropertyOverrideError) -> OverrideCommandError {
        OverrideCommandError::Rule(err)
    }
}

impl From<ExpansionError> for OverrideCommandError {
    fn from(err: ExpansionError) -> OverrideCommandError {
        OverrideCommandError::Rule(PropertyOverrideError::Expansion(err))
    }
}

impl PropertyOverrideCommand {
    /// 대상 인스턴스.
    pub fn instance(&self) -> StableId {
        match self {
            PropertyOverrideCommand::Set { instance, .. }
            | PropertyOverrideCommand::Reset { instance, .. }
            | PropertyOverrideCommand::Restore { instance, .. } => *instance,
        }
    }

    /// 대상 property.
    pub fn property(&self) -> ComponentPropertyId {
        match self {
            PropertyOverrideCommand::Set { property, .. }
            | PropertyOverrideCommand::Reset { property, .. }
            | PropertyOverrideCommand::Restore { property, .. } => *property,
        }
    }

    /// 적용 가능 여부를 검증하고 현재 payload를 돌려줍니다. 상태를 바꾸지 않습니다.
    fn check(
        &self,
        library: &ComponentLibrary,
        columns: &NodeColumns,
        payloads: &ScenePayloads,
    ) -> Result<ComponentInstancePayload, OverrideCommandError> {
        let index = SceneIndex::build(columns, payloads);
        let instance = self.instance();
        let property = self.property();
        let payload = index.instance_payload(instance)?;
        let key = OverrideKey::direct(property);
        match self {
            PropertyOverrideCommand::Set { value, .. } => {
                let entry = library.get(payload.component()).ok_or(
                    PropertyOverrideError::UnresolvedComponent {
                        instance,
                        component: payload.component(),
                    },
                )?;
                check_override(entry, instance, &key, value)?;
            }
            PropertyOverrideCommand::Reset { .. } => {
                if payload.property_override(&key).is_none() {
                    return Err(OverrideCommandError::NotOverridden { instance, property });
                }
            }
            PropertyOverrideCommand::Restore { .. } => {
                if payload.property_override(&key).is_some() {
                    return Err(OverrideCommandError::AlreadyOverridden { instance, property });
                }
            }
        }
        Ok(payload)
    }

    /// 적용 가능 여부를 검증합니다. 상태를 바꾸지 않습니다.
    pub fn validate(
        &self,
        library: &ComponentLibrary,
        columns: &NodeColumns,
        payloads: &ScenePayloads,
    ) -> Result<(), OverrideCommandError> {
        self.check(library, columns, payloads).map(|_| ())
    }

    /// 검증 후 적용하고 inverse command를 반환합니다. 검증 실패 시 scene은 바뀌지 않습니다.
    pub fn apply(
        &self,
        library: &ComponentLibrary,
        columns: &NodeColumns,
        payloads: &mut ScenePayloads,
    ) -> Result<PropertyOverrideCommand, OverrideCommandError> {
        let mut payload = self.check(library, columns, payloads)?;
        let instance = self.instance();
        let property = self.property();
        let key = OverrideKey::direct(property);
        let inverse = match self {
            PropertyOverrideCommand::Set { value, .. }
            | PropertyOverrideCommand::Restore { value, .. } => {
                match payload.set_property_override(key, value.clone()) {
                    Some(previous) => PropertyOverrideCommand::Set {
                        instance,
                        property,
                        value: previous,
                    },
                    None => PropertyOverrideCommand::Reset { instance, property },
                }
            }
            PropertyOverrideCommand::Reset { .. } => match payload.remove_property_override(&key) {
                Some(previous) => PropertyOverrideCommand::Restore {
                    instance,
                    property,
                    value: previous,
                },
                None => return Err(OverrideCommandError::NotOverridden { instance, property }),
            },
        };
        payloads.insert(instance, payload.encode());
        Ok(inverse)
    }
}
