//! 인스턴스 PropertyOverride validator (IX.2.3).
//!
//! 인스턴스는 자기가 참조하는 정의의 **공개(Public)** Property만 override할 수 있습니다(기술 아키텍처
//! 15.1). 다음은 모두 거부합니다:
//!
//! - **nested property 직접 접근**: 경로가 있는 [`OverrideKey`](nested instance chain을 거치는 key).
//!   nested 인스턴스의 값은 상위 정의가 Property를 만들고 명시적으로 drilling해야 바꿀 수
//!   있습니다(14.3). 저장 형식은 이 key를 표현할 수 있지만 validator가 받아들이지 않습니다.
//! - **private property**: 정의 내부 전용 property.
//! - **선언되지 않은 property**: 정의에 record가 없는 property id.
//! - **타입 불일치**: override 값의 타입이 property 선언 타입과 다름.
//!
//! scene 인스턴스는 [`validate_scene_property_overrides`], 정의 tree 안 nested 인스턴스는
//! [`validate_definition_property_overrides`]로 검사합니다. 참조 컴포넌트가 library에 없으면
//! (미해결 참조, III.2.4) scene 검사는 [`PropertyOverrideError::UnresolvedComponent`]를 돌려주고,
//! library 디코딩 경로는 그 인스턴스를 건너뜁니다(slot 투영 검사와 같은 규칙).

use std::fmt;

use stellar_core_types::ids::StableId;
use stellar_core_types::reference::ComponentRef;
use stellar_core_types::typed_value::TypedValue;
use stellar_expressions::types::{ExpressionType, TypeSpec};

use super::definition::{ComponentEntry, ComponentLibrary, ComponentPropertyId};
use super::expansion::{ExpansionError, SceneIndex};
use super::instance::{ComponentInstancePayload, OverrideKey};
use crate::node_kind::NodeKind;

/// PropertyOverride 규칙 위반.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PropertyOverrideError {
    /// 인스턴스·payload를 해석할 수 없습니다.
    Expansion(ExpansionError),
    /// 참조 컴포넌트가 library에 없습니다(미해결 참조, III.2.4).
    UnresolvedComponent {
        /// 인스턴스.
        instance: StableId,
        /// 참조 컴포넌트.
        component: ComponentRef,
    },
    /// nested instance 경로를 거치는 직접 접근입니다(drilling 필요).
    NestedAccess {
        /// 인스턴스.
        instance: StableId,
        /// 거부된 key.
        key: OverrideKey,
    },
    /// 정의에 없는 property입니다.
    UnknownProperty {
        /// 인스턴스.
        instance: StableId,
        /// property.
        property: ComponentPropertyId,
    },
    /// private property는 인스턴스에서 override할 수 없습니다.
    PrivateProperty {
        /// 인스턴스.
        instance: StableId,
        /// property.
        property: ComponentPropertyId,
    },
    /// override 값 타입이 property 선언 타입과 다릅니다.
    ValueTypeMismatch {
        /// 인스턴스.
        instance: StableId,
        /// property.
        property: ComponentPropertyId,
        /// 선언 타입.
        expected: TypeSpec,
        /// 값 타입.
        found: ExpressionType,
    },
}

impl fmt::Display for PropertyOverrideError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PropertyOverrideError::Expansion(err) => write!(f, "{err}"),
            PropertyOverrideError::UnresolvedComponent {
                instance,
                component,
            } => write!(
                f,
                "인스턴스 {instance}의 컴포넌트 {}를 찾을 수 없습니다",
                component.id()
            ),
            PropertyOverrideError::NestedAccess { instance, key } => write!(
                f,
                "인스턴스 {instance}가 nested instance property {}에 직접 접근합니다(drilling 필요)",
                key.property().stable_id()
            ),
            PropertyOverrideError::UnknownProperty { instance, property } => write!(
                f,
                "인스턴스 {instance}의 컴포넌트에 property {}가 없습니다",
                property.stable_id()
            ),
            PropertyOverrideError::PrivateProperty { instance, property } => write!(
                f,
                "인스턴스 {instance}는 private property {}를 override할 수 없습니다",
                property.stable_id()
            ),
            PropertyOverrideError::ValueTypeMismatch {
                instance,
                property,
                expected,
                found,
            } => write!(
                f,
                "인스턴스 {instance}의 property {} override 타입 {found}가 선언 타입 {expected}와 다릅니다",
                property.stable_id()
            ),
        }
    }
}

impl std::error::Error for PropertyOverrideError {}

impl From<ExpansionError> for PropertyOverrideError {
    fn from(err: ExpansionError) -> PropertyOverrideError {
        PropertyOverrideError::Expansion(err)
    }
}

/// override 하나(key·값)가 정의 `entry`의 규칙을 지키는지 검사합니다.
pub fn check_override(
    entry: &ComponentEntry,
    instance: StableId,
    key: &OverrideKey,
    value: &TypedValue,
) -> Result<(), PropertyOverrideError> {
    if !key.is_direct() {
        return Err(PropertyOverrideError::NestedAccess {
            instance,
            key: key.clone(),
        });
    }
    let property = key.property();
    let record = entry
        .property(property)
        .filter(|_| entry.definition().properties().contains(&property))
        .ok_or(PropertyOverrideError::UnknownProperty { instance, property })?;
    if !record.is_public() {
        return Err(PropertyOverrideError::PrivateProperty { instance, property });
    }
    if !record.value_type().accepts(Some(value)) {
        return Err(PropertyOverrideError::ValueTypeMismatch {
            instance,
            property,
            expected: record.value_type(),
            found: ExpressionType::of(value),
        });
    }
    Ok(())
}

/// payload의 모든 PropertyOverride를 정의 `entry`에 대해 검사합니다(key 오름차순, 첫 위반 반환).
pub fn check_payload_overrides(
    entry: &ComponentEntry,
    payload: &ComponentInstancePayload,
    instance: StableId,
) -> Result<(), PropertyOverrideError> {
    for (key, value) in payload.property_overrides() {
        check_override(entry, instance, key, value)?;
    }
    Ok(())
}

/// scene 인스턴스의 PropertyOverride를 검사합니다.
pub fn validate_scene_property_overrides(
    library: &ComponentLibrary,
    scene: &SceneIndex<'_>,
    instance: StableId,
) -> Result<(), PropertyOverrideError> {
    let payload = scene.instance_payload(instance)?;
    let entry =
        library
            .get(payload.component())
            .ok_or(PropertyOverrideError::UnresolvedComponent {
                instance,
                component: payload.component(),
            })?;
    check_payload_overrides(entry, &payload, instance)
}

/// 컴포넌트 정의 tree 안 nested 인스턴스들의 PropertyOverride를 검사합니다.
pub fn validate_definition_property_overrides(
    library: &ComponentLibrary,
    component: ComponentRef,
) -> Result<(), PropertyOverrideError> {
    check_definition_overrides(library, component, false)
}

/// [`validate_definition_property_overrides`] 본체. `skip_unresolved`면 library에 없는 컴포넌트를
/// 참조하는 nested 인스턴스는 건너뜁니다(library 디코딩 경로).
pub(super) fn check_definition_overrides(
    library: &ComponentLibrary,
    component: ComponentRef,
    skip_unresolved: bool,
) -> Result<(), PropertyOverrideError> {
    let entry = library
        .get(component)
        .ok_or(ExpansionError::NodeNotFound { id: component.id() })?;
    for node in entry.tree().iter() {
        if node.kind != NodeKind::ComponentInstance {
            continue;
        }
        let payload = ComponentInstancePayload::decode(&node.payload).map_err(|error| {
            ExpansionError::Payload {
                node: node.id,
                error,
            }
        })?;
        let Some(nested) = library.get(payload.component()) else {
            if skip_unresolved {
                continue;
            }
            return Err(PropertyOverrideError::UnresolvedComponent {
                instance: node.id,
                component: payload.component(),
            });
        };
        check_payload_overrides(nested, &payload, node.id)?;
    }
    Ok(())
}
