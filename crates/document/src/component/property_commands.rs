//! Component Property 생성·rename·default 변경·삭제 command (IX.1.3).
//!
//! [`PropertyCommand`]는 컴포넌트 정의의 Property 선언·record를 바꾸는 closed enum command입니다. 각 command는
//! 적용 전에 전부 검증하고(실패 시 library·drilling 모음 불변), 적용하면 정확히 되돌리는 **inverse command**를
//! 돌려줍니다.
//!
//! - [`PropertyCommand::Create`]: Property를 선언 목록의 지정 위치(기본: 끝)에 선언하고 record를 추가합니다.
//!   이름은 컴포넌트 안에서 유일해야 합니다. inverse는 `Delete`.
//! - [`PropertyCommand::Rename`]: 이름만 바꿉니다(식별은 StableId). inverse는 이전 이름 `Rename`.
//! - [`PropertyCommand::SetDefault`]: default expression을 바꿉니다. 닫힌 표현식·선언 타입 대입·평가 가능 규칙
//!   (IX.1.2)을 다시 검사합니다. inverse는 이전 AST `SetDefault`.
//! - [`PropertyCommand::Delete`]: 선언과 record를 지웁니다. 이 property를 쓰는 drilling binding(IX.4.1 — owner
//!   source, 경계 chain)은 **지우지 않고** orphan 정보([`DrillingOrphan`])를 붙여 남기고, 그 목록을 결과
//!   ([`PropertyCommandOutcome::orphaned`])로 돌려줍니다. inverse는 `Restore`.
//! - [`PropertyCommand::Restore`]: `Delete`의 inverse 전용입니다. record를 원래 위치에 되살리고 그 삭제가 orphan으로
//!   만든 binding의 orphan 표시만 지웁니다.
//! - [`PropertyCommand::Retype`](IX.4.6): 선언 타입과 default를 함께 바꿉니다. 바뀐 타입 때문에 값 흐름이 타입 규칙을
//!   어기는 drilling binding은 `PropertyRetyped`로 orphan이 됩니다. inverse는 `RestoreRecord`(inverse 전용: 이전
//!   record로 되돌리고 그 변경이 만든 orphan 표시를 지움).
//!
//! **상위 chain 전파**(IX.4.6): 삭제·타입 변경으로 직접 끊긴 binding뿐 아니라, 그 binding으로 값을 넘기는 상위 chain
//! 전체를 `UpstreamOfBreak { origin }`으로 orphan 표시합니다([`DrillingSet::orphan_chain`]). 아래쪽(끊긴 지점보다
//! 안쪽) binding은 그대로 live입니다. 어느 binding도 저장에서 지우지 않습니다.
//!
//! 삭제 거부: 같은 컴포넌트 상태 머신 표현식(initial·조건·action 값)이 property를 참조하거나, 다른 컴포넌트 정의
//! tree 안 nested 인스턴스가 그 property를 정적 override하면 거부합니다 — 둘 다 library 저장 검증(IX.5·IX.2.3)이
//! 받아들이지 않는 상태가 되기 때문입니다. scene 인스턴스의 override는 정의에서 사라진 property의 orphan
//! override로 남고(IX.2.4 reset으로 정리), 이 command는 scene을 보지 않습니다.
//!
//! Phase VII command 계층(`stellar-commands`) 등록은 후속입니다(document 계층 closed enum + inverse 반환).

use std::fmt;

use stellar_core_types::ids::StableId;
use stellar_core_types::reference::ComponentRef;
use stellar_expressions::ast::{ExpressionAst, ReferenceTarget};
use stellar_expressions::types::TypeSpec;

use super::definition::{ComponentEntry, ComponentLibrary, ComponentPropertyId};
use super::drilling::{
    BreakPoint, DrillingBindingId, DrillingError, DrillingOrphan, DrillingSet, OrphanCause,
};
use super::instance::{ComponentInstancePayload, OverrideKey};
use super::property::{ComponentProperty, ComponentPropertyError};
use super::state_machine::TransitionAction;
use crate::node_kind::NodeKind;

/// Property command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PropertyCommand {
    /// Property를 선언하고 record를 추가합니다.
    Create {
        /// 컴포넌트.
        component: ComponentRef,
        /// 새 property record.
        property: ComponentProperty,
        /// 선언 목록 위치(`None`이면 끝).
        index: Option<usize>,
    },
    /// 이름을 바꿉니다.
    Rename {
        /// 컴포넌트.
        component: ComponentRef,
        /// property.
        property: ComponentPropertyId,
        /// 새 이름.
        name: String,
    },
    /// default expression을 바꿉니다.
    SetDefault {
        /// 컴포넌트.
        component: ComponentRef,
        /// property.
        property: ComponentPropertyId,
        /// 새 default.
        default: ExpressionAst,
    },
    /// 선언과 record를 지웁니다. 이 property를 쓰는 drilling binding은 orphan이 됩니다.
    Delete {
        /// 컴포넌트.
        component: ComponentRef,
        /// property.
        property: ComponentPropertyId,
    },
    /// 선언 타입과 default를 함께 바꿉니다(IX.4.6). 끊긴 drilling chain은 orphan이 됩니다.
    Retype {
        /// 컴포넌트.
        component: ComponentRef,
        /// property.
        property: ComponentPropertyId,
        /// 새 선언 타입.
        value_type: TypeSpec,
        /// 새 타입에 맞는 default.
        default: ExpressionAst,
    },
    /// `Retype`의 inverse 전용: 이전 record로 되돌리고 그 변경이 만든 orphan 표시를 지웁니다.
    RestoreRecord {
        /// 컴포넌트.
        component: ComponentRef,
        /// 이전 record.
        property: ComponentProperty,
        /// orphan 표시를 지울 binding.
        revive: Vec<DrillingBindingId>,
    },
    /// `Delete`의 inverse 전용: record를 원래 위치에 되살리고 그 삭제가 만든 orphan 표시를 지웁니다.
    Restore {
        /// 컴포넌트.
        component: ComponentRef,
        /// 되살릴 record.
        property: ComponentProperty,
        /// 선언 목록 위치.
        index: usize,
        /// orphan 표시를 지울 binding.
        revive: Vec<DrillingBindingId>,
    },
}

/// command 적용 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyCommandOutcome {
    /// 정확히 되돌리는 command.
    pub inverse: PropertyCommand,
    /// 이 command가 orphan으로 만든 binding(id 오름차순).
    pub orphaned: Vec<(DrillingBindingId, DrillingOrphan)>,
}

/// Property command 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PropertyCommandError {
    /// 컴포넌트가 없습니다.
    ComponentNotFound {
        /// 컴포넌트.
        component: ComponentRef,
    },
    /// 컴포넌트에 선언된 property가 아닙니다.
    UnknownProperty {
        /// 컴포넌트.
        component: ComponentRef,
        /// property.
        property: ComponentPropertyId,
    },
    /// 같은 id의 property가 이미 있습니다.
    DuplicateProperty {
        /// 컴포넌트.
        component: ComponentRef,
        /// property.
        property: ComponentPropertyId,
    },
    /// 같은 컴포넌트 안에 같은 이름의 다른 property가 있습니다.
    DuplicateName {
        /// 컴포넌트.
        component: ComponentRef,
        /// 이름.
        name: String,
    },
    /// 선언 목록 위치가 범위를 벗어났습니다.
    IndexOutOfRange {
        /// 요청 위치.
        index: usize,
        /// 현재 선언 수.
        len: usize,
    },
    /// 이름·default 규칙 위반(IX.1.2).
    Property(ComponentPropertyError),
    /// 같은 컴포넌트 상태 머신 표현식이 property를 참조합니다.
    ReferencedByStateMachine {
        /// 컴포넌트.
        component: ComponentRef,
        /// property.
        property: ComponentPropertyId,
    },
    /// 다른 컴포넌트 정의 tree 안 nested 인스턴스가 property를 정적 override합니다.
    OverriddenInDefinition {
        /// 정의 tree 소유 컴포넌트.
        owner: ComponentRef,
        /// nested 인스턴스.
        instance: StableId,
        /// property.
        property: ComponentPropertyId,
    },
    /// restore할 binding이 이 삭제로 orphan이 된 상태가 아닙니다(inverse 적용 전제 위반).
    NotRevivable {
        /// binding.
        binding: DrillingBindingId,
    },
    /// drilling 모음 오류.
    Drilling(DrillingError),
}

impl fmt::Display for PropertyCommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PropertyCommandError::ComponentNotFound { component } => {
                write!(f, "컴포넌트 {}가 없습니다", component.id())
            }
            PropertyCommandError::UnknownProperty {
                component,
                property,
            } => write!(
                f,
                "컴포넌트 {}에 property {}가 없습니다",
                component.id(),
                property.stable_id()
            ),
            PropertyCommandError::DuplicateProperty {
                component,
                property,
            } => write!(
                f,
                "컴포넌트 {}에 property {}가 이미 있습니다",
                component.id(),
                property.stable_id()
            ),
            PropertyCommandError::DuplicateName { component, name } => write!(
                f,
                "컴포넌트 {}에 같은 이름의 property가 있습니다: {name}",
                component.id()
            ),
            PropertyCommandError::IndexOutOfRange { index, len } => {
                write!(f, "property 위치 {index}가 선언 수 {len}을 넘습니다")
            }
            PropertyCommandError::Property(err) => write!(f, "{err}"),
            PropertyCommandError::ReferencedByStateMachine {
                component,
                property,
            } => write!(
                f,
                "컴포넌트 {}의 상태 머신이 property {}를 참조합니다",
                component.id(),
                property.stable_id()
            ),
            PropertyCommandError::OverriddenInDefinition {
                owner,
                instance,
                property,
            } => write!(
                f,
                "컴포넌트 {} 정의의 인스턴스 {instance}가 property {}를 override합니다",
                owner.id(),
                property.stable_id()
            ),
            PropertyCommandError::NotRevivable { binding } => write!(
                f,
                "drilling binding {binding}는 이 삭제로 orphan이 된 상태가 아닙니다"
            ),
            PropertyCommandError::Drilling(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for PropertyCommandError {}

impl From<ComponentPropertyError> for PropertyCommandError {
    fn from(err: ComponentPropertyError) -> PropertyCommandError {
        PropertyCommandError::Property(err)
    }
}

impl From<DrillingError> for PropertyCommandError {
    fn from(err: DrillingError) -> PropertyCommandError {
        PropertyCommandError::Drilling(err)
    }
}

/// 상태 머신 표현식(initial·조건·SetState 값)이 property를 참조하는지.
pub(super) fn state_machine_uses(entry: &ComponentEntry, property: ComponentPropertyId) -> bool {
    let target = ReferenceTarget::ComponentProperty(property.stable_id());
    let machine = entry.state_machine();
    machine
        .variables()
        .any(|v| v.initial().references().contains(&target))
        || machine.transitions().iter().any(|t| {
            t.condition()
                .is_some_and(|c| c.references().contains(&target))
                || t.actions().iter().any(|a| match a {
                    TransitionAction::SetState { value, .. } => {
                        value.references().contains(&target)
                    }
                    TransitionAction::Emit { .. } => false,
                })
        })
}

/// 다른 컴포넌트 정의 tree 안에서 `component`의 `property`를 정적 override하는 첫 nested 인스턴스.
pub(super) fn definition_override_of(
    library: &ComponentLibrary,
    component: ComponentRef,
    property: ComponentPropertyId,
) -> Option<(ComponentRef, StableId)> {
    let key = OverrideKey::direct(property);
    library.iter().find_map(|entry| {
        entry.tree().iter().find_map(|node| {
            if node.kind != NodeKind::ComponentInstance {
                return None;
            }
            let payload = ComponentInstancePayload::decode(&node.payload).ok()?;
            (payload.component() == component && payload.property_override(&key).is_some())
                .then(|| (entry.definition().reference(), node.id))
        })
    })
}

fn entry_of(
    library: &ComponentLibrary,
    component: ComponentRef,
) -> Result<&ComponentEntry, PropertyCommandError> {
    library
        .get(component)
        .ok_or(PropertyCommandError::ComponentNotFound { component })
}

fn record_of(
    entry: &ComponentEntry,
    property: ComponentPropertyId,
) -> Result<&ComponentProperty, PropertyCommandError> {
    entry
        .property(property)
        .filter(|_| entry.definition().properties().contains(&property))
        .ok_or(PropertyCommandError::UnknownProperty {
            component: entry.definition().reference(),
            property,
        })
}

fn check_name_free(
    entry: &ComponentEntry,
    name: &str,
    except: Option<ComponentPropertyId>,
) -> Result<(), PropertyCommandError> {
    match entry.property_named(name) {
        Some(other) if Some(other.id()) != except => Err(PropertyCommandError::DuplicateName {
            component: entry.definition().reference(),
            name: name.to_string(),
        }),
        _ => Ok(()),
    }
}

fn check_insertable(
    entry: &ComponentEntry,
    property: &ComponentProperty,
    index: usize,
) -> Result<(), PropertyCommandError> {
    let component = entry.definition().reference();
    if entry.definition().properties().contains(&property.id())
        || entry.property(property.id()).is_some()
    {
        return Err(PropertyCommandError::DuplicateProperty {
            component,
            property: property.id(),
        });
    }
    check_name_free(entry, property.name(), None)?;
    let len = entry.definition().properties().len();
    if index > len {
        return Err(PropertyCommandError::IndexOutOfRange { index, len });
    }
    Ok(())
}

impl ComponentLibrary {
    /// property를 `index` 위치에 선언하고 record를 추가합니다(검사 후 적용).
    pub(super) fn insert_property_record(
        &mut self,
        component: ComponentRef,
        property: ComponentProperty,
        index: usize,
    ) -> Result<(), PropertyCommandError> {
        check_insertable(entry_of(self, component)?, &property, index)?;
        let entry = self
            .entry_mut(component)
            .ok_or(PropertyCommandError::ComponentNotFound { component })?;
        entry
            .definition_mut()
            .insert_property_at(index, property.id())
            .map_err(|_| PropertyCommandError::DuplicateProperty {
                component,
                property: property.id(),
            })?;
        entry.properties_map_mut().insert(property.id(), property);
        Ok(())
    }

    /// property 선언과 record를 지우고 (record, 선언 위치)를 돌려줍니다.
    pub(super) fn remove_property_record(
        &mut self,
        component: ComponentRef,
        property: ComponentPropertyId,
    ) -> Result<(ComponentProperty, usize), PropertyCommandError> {
        let entry = self
            .entry_mut(component)
            .ok_or(PropertyCommandError::ComponentNotFound { component })?;
        let index = entry
            .definition()
            .properties()
            .iter()
            .position(|p| *p == property)
            .ok_or(PropertyCommandError::UnknownProperty {
                component,
                property,
            })?;
        let record = entry.properties_map_mut().remove(&property).ok_or(
            PropertyCommandError::UnknownProperty {
                component,
                property,
            },
        )?;
        entry
            .definition_mut()
            .remove_property(property)
            .map_err(|_| PropertyCommandError::UnknownProperty {
                component,
                property,
            })?;
        Ok((record, index))
    }

    /// 같은 id의 record를 교체하고 이전 record를 돌려줍니다(이름 유일성 검사).
    pub(super) fn replace_property_record(
        &mut self,
        component: ComponentRef,
        record: ComponentProperty,
    ) -> Result<ComponentProperty, PropertyCommandError> {
        let entry = entry_of(self, component)?;
        record_of(entry, record.id())?;
        check_name_free(entry, record.name(), Some(record.id()))?;
        let entry = self
            .entry_mut(component)
            .ok_or(PropertyCommandError::ComponentNotFound { component })?;
        let previous = entry
            .properties_map_mut()
            .insert(record.id(), record.clone())
            .ok_or(PropertyCommandError::UnknownProperty {
                component,
                property: record.id(),
            })?;
        Ok(previous)
    }
}

impl PropertyCommand {
    /// 대상 컴포넌트.
    pub fn component(&self) -> ComponentRef {
        match self {
            PropertyCommand::Create { component, .. }
            | PropertyCommand::Rename { component, .. }
            | PropertyCommand::SetDefault { component, .. }
            | PropertyCommand::Delete { component, .. }
            | PropertyCommand::Retype { component, .. }
            | PropertyCommand::RestoreRecord { component, .. }
            | PropertyCommand::Restore { component, .. } => *component,
        }
    }

    /// 대상 property.
    pub fn property(&self) -> ComponentPropertyId {
        match self {
            PropertyCommand::Create { property, .. }
            | PropertyCommand::RestoreRecord { property, .. }
            | PropertyCommand::Restore { property, .. } => property.id(),
            PropertyCommand::Rename { property, .. }
            | PropertyCommand::SetDefault { property, .. }
            | PropertyCommand::Retype { property, .. }
            | PropertyCommand::Delete { property, .. } => *property,
        }
    }

    /// 적용 가능 여부를 검증합니다. 상태를 바꾸지 않습니다.
    pub fn validate(
        &self,
        library: &ComponentLibrary,
        drilling: &DrillingSet,
    ) -> Result<(), PropertyCommandError> {
        let component = self.component();
        let entry = entry_of(library, component)?;
        match self {
            PropertyCommand::Create {
                property, index, ..
            } => {
                let at = index.unwrap_or(entry.definition().properties().len());
                check_insertable(entry, property, at)
            }
            PropertyCommand::Rename { property, name, .. } => {
                let record = record_of(entry, *property)?;
                record.renamed(name.clone())?;
                check_name_free(entry, name, Some(*property))
            }
            PropertyCommand::SetDefault {
                property, default, ..
            } => {
                record_of(entry, *property)?.with_default(default.clone())?;
                Ok(())
            }
            PropertyCommand::Delete { property, .. } => {
                record_of(entry, *property)?;
                check_deletable(library, entry, *property)
            }
            PropertyCommand::Retype {
                property,
                value_type,
                default,
                ..
            } => {
                retyped(record_of(entry, *property)?, *value_type, default.clone())?;
                check_deletable(library, entry, *property)
            }
            PropertyCommand::RestoreRecord {
                property, revive, ..
            } => {
                record_of(entry, property.id())?;
                check_name_free(entry, property.name(), Some(property.id()))?;
                check_revivable(drilling, revive, |cause| {
                    matches!(cause, OrphanCause::PropertyRetyped { component: c, property: p, .. }
                        if *c == component && *p == property.id())
                })
            }
            PropertyCommand::Restore {
                property,
                index,
                revive,
                ..
            } => {
                check_insertable(entry, property, *index)?;
                check_revivable(drilling, revive, |cause| {
                    *cause
                        == OrphanCause::PropertyDeleted {
                            component,
                            property: property.id(),
                        }
                })
            }
        }
    }

    /// 검증 후 적용하고 inverse와 orphan 목록을 반환합니다. 검증 실패 시 상태는 바뀌지 않습니다.
    pub fn apply(
        &self,
        library: &mut ComponentLibrary,
        drilling: &mut DrillingSet,
    ) -> Result<PropertyCommandOutcome, PropertyCommandError> {
        self.validate(library, drilling)?;
        let component = self.component();
        let mut orphaned = Vec::new();
        let inverse = match self {
            PropertyCommand::Create {
                property, index, ..
            } => {
                let at = match index {
                    Some(at) => *at,
                    None => entry_of(library, component)?
                        .definition()
                        .properties()
                        .len(),
                };
                library.insert_property_record(component, property.clone(), at)?;
                PropertyCommand::Delete {
                    component,
                    property: property.id(),
                }
            }
            PropertyCommand::Rename { property, name, .. } => {
                let renamed =
                    record_of(entry_of(library, component)?, *property)?.renamed(name.clone())?;
                let previous = library.replace_property_record(component, renamed)?;
                PropertyCommand::Rename {
                    component,
                    property: *property,
                    name: previous.name().to_string(),
                }
            }
            PropertyCommand::SetDefault {
                property, default, ..
            } => {
                let updated = record_of(entry_of(library, component)?, *property)?
                    .with_default(default.clone())?;
                let previous = library.replace_property_record(component, updated)?;
                PropertyCommand::SetDefault {
                    component,
                    property: *property,
                    default: previous.default_expression().ast().clone(),
                }
            }
            PropertyCommand::Delete { property, .. } => {
                let fallback = record_of(entry_of(library, component)?, *property)?.value_type();
                let direct = typed_uses(library, drilling, component, *property, fallback);
                let (record, index) = library.remove_property_record(component, *property)?;
                orphaned = drilling.orphan_chain(
                    library,
                    direct,
                    OrphanCause::PropertyDeleted {
                        component,
                        property: *property,
                    },
                    None,
                )?;
                PropertyCommand::Restore {
                    component,
                    property: record,
                    index,
                    revive: orphaned.iter().map(|(id, _)| *id).collect(),
                }
            }
            PropertyCommand::Retype {
                property,
                value_type,
                default,
                ..
            } => {
                let current = record_of(entry_of(library, component)?, *property)?;
                let previous_type = current.value_type();
                let updated = retyped(current, *value_type, default.clone())?;
                let uses = typed_uses(library, drilling, component, *property, previous_type);
                let previous = library.replace_property_record(component, updated)?;
                // 바뀐 타입으로 다시 검증해 실패하는 사용처만 직접 끊긴 binding입니다.
                let direct: Vec<_> = uses
                    .into_iter()
                    .filter(|(id, _, _)| {
                        drilling
                            .get(*id)
                            .is_some_and(|binding| binding.validate(library, drilling).is_err())
                    })
                    .collect();
                orphaned = drilling.orphan_chain(
                    library,
                    direct,
                    OrphanCause::PropertyRetyped {
                        component,
                        property: *property,
                        previous: previous_type,
                        current: *value_type,
                    },
                    Some((component, *property, previous_type)),
                )?;
                PropertyCommand::RestoreRecord {
                    component,
                    property: previous,
                    revive: orphaned.iter().map(|(id, _)| *id).collect(),
                }
            }
            PropertyCommand::RestoreRecord {
                property, revive, ..
            } => {
                let current = library.replace_property_record(component, property.clone())?;
                for binding in revive {
                    drilling.clear_orphan(*binding);
                }
                PropertyCommand::Retype {
                    component,
                    property: property.id(),
                    value_type: current.value_type(),
                    default: current.default_expression().ast().clone(),
                }
            }
            PropertyCommand::Restore {
                property,
                index,
                revive,
                ..
            } => {
                library.insert_property_record(component, property.clone(), *index)?;
                for binding in revive {
                    drilling.clear_orphan(*binding);
                }
                PropertyCommand::Delete {
                    component,
                    property: property.id(),
                }
            }
        };
        Ok(PropertyCommandOutcome { inverse, orphaned })
    }
}

/// `property`를 직접 쓰는 live binding과 위치, 끊기기 전 target 타입.
fn typed_uses(
    library: &ComponentLibrary,
    drilling: &DrillingSet,
    component: ComponentRef,
    property: ComponentPropertyId,
    fallback: TypeSpec,
) -> Vec<(DrillingBindingId, BreakPoint, TypeSpec)> {
    drilling
        .uses_of(library, component, property)
        .into_iter()
        .map(|(binding, at)| {
            let last_valid_type = drilling.target_type(library, binding).unwrap_or(fallback);
            (binding, at, last_valid_type)
        })
        .collect()
}

/// 같은 id·이름·공개 여부로 타입과 default를 바꾼 record.
fn retyped(
    current: &ComponentProperty,
    value_type: TypeSpec,
    default: ExpressionAst,
) -> Result<ComponentProperty, PropertyCommandError> {
    Ok(ComponentProperty::new(
        current.id(),
        current.name().to_string(),
        value_type,
        default,
        current.visibility(),
    )?)
}

/// `revive`의 각 binding이 orphan이고, 원인이 `expected`이거나 `revive` 안 binding에서 전파된 것인지.
fn check_revivable(
    drilling: &DrillingSet,
    revive: &[DrillingBindingId],
    expected: impl Fn(&OrphanCause) -> bool,
) -> Result<(), PropertyCommandError> {
    for binding in revive {
        let revivable = drilling
            .orphan(*binding)
            .is_some_and(|orphan| match &orphan.cause {
                OrphanCause::UpstreamOfBreak { origin } => revive.contains(origin),
                cause => expected(cause),
            });
        if !revivable {
            return Err(PropertyCommandError::NotRevivable { binding: *binding });
        }
    }
    Ok(())
}

fn check_deletable(
    library: &ComponentLibrary,
    entry: &ComponentEntry,
    property: ComponentPropertyId,
) -> Result<(), PropertyCommandError> {
    let component = entry.definition().reference();
    if state_machine_uses(entry, property) {
        return Err(PropertyCommandError::ReferencedByStateMachine {
            component,
            property,
        });
    }
    if let Some((owner, instance)) = definition_override_of(library, component, property) {
        return Err(PropertyCommandError::OverriddenInDefinition {
            owner,
            instance,
            property,
        });
    }
    Ok(())
}
