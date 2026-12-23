//! Property drilling 계획 (IX.4.3).
//!
//! 사용자가 nested instance 안쪽 property를 상위 컴포넌트로 노출하려 할 때(IX.4.2 `RequiresDrilling`), 필요한 중간
//! property와 경계별 link(IX.4.1)를 계산합니다. **계산만 하고 적용하지 않습니다** — library·drilling 모음은 읽기만
//! 합니다. 적용은 승인 후 IX.4.5가 합니다.
//!
//! 입력 [`DrillingRequest`]: 노출을 받는 최상위 컴포넌트 `top`, `top` 정의 tree에서 대상 인스턴스까지의 nested
//! instance `path`(바깥 → 안쪽), 가장 안쪽 컴포넌트의 **공개** property.
//!
//! 계산(안쪽 → 바깥, 경계 `k = n-1 … 0`): 경계 `k`의 owner는 `components[k]`, 인스턴스는 `path[k]`, 값이 들어갈
//! 자리는 `components[k+1]`의 property입니다.
//!
//! - 그 자리에 owner가 소유한 **live link**가 이미 있으면 재사용합니다([`DrillingPlan::reused`]). link source가
//!   다음 바깥 경계의 자리가 됩니다. link source는 private이어도 저장 규칙상 허용되지만, 노출 자리로 쓰려면 공개여야
//!   하므로 private source link는 재사용하지 않고 [`DrillingError::PrivateProperty`]로 거부합니다(그 자리는 이미
//!   link가 채우고 있어 새 property를 따로 연결할 수도 없습니다).
//! - 없으면 owner에 새 공개 property를 계획하고([`NewProperty`]) 새 property → 자리 link를 계획합니다
//!   ([`PlannedLink`]). 새 property의 이름·타입·default는 현재 노출 중인 property(가장 안쪽 property 또는 재사용한
//!   link의 source)에서 가져옵니다 — 노출 전과 같은 값이 보이도록 default 값을 그대로 씁니다.
//! - 그 자리를 nested 인스턴스가 정적 override로 채우고 있으면 계획하지 않고 거부합니다(값 원천 두 개, IX.4.1).
//!
//! 결과의 `exposed`가 노출 후 `top`에서 쓰는 property입니다. 모든 경계가 이미 연결돼 있으면 새 항목 없는 계획이고
//! `exposed`는 기존 property입니다. 같은 입력(library·모음·요청)은 항상 같은 계획입니다.
//!
//! **preview**(IX.4.4, [`DrillingPlan::preview`]): 새 property마다 제안 이름, 타입, default, 컴포넌트 경로(top →
//! 그 컴포넌트, 표시 이름 포함)와 거치는 인스턴스 경로를 보여 줍니다. 제안 이름은 기준 이름이 그 컴포넌트의 기존
//! property 이름과 겹치면 **결정론적 suffix** `"{기준} {n}"`(n = 2, 3, …의 첫 빈 번호)를 붙입니다. 이름 길이 상한
//! ([`MAX_PROPERTY_NAME_BYTES`])을 넘으면 기준 이름을 문자 경계에서 줄입니다. 이름 선택은 기존 이름 **집합**만 보므로
//! property 선언 순서와 무관합니다.

use std::fmt;

use stellar_core_types::ids::StableId;
use stellar_core_types::reference::ComponentRef;
use stellar_core_types::typed_value::TypedValue;
use stellar_expressions::types::TypeSpec;

use std::collections::BTreeSet;

use super::definition::{ComponentEntry, ComponentLibrary, ComponentPropertyId};
use super::drilling::{resolve_path, DrillingBindingId, DrillingError, DrillingSet};
use super::instance::{ComponentInstancePayload, OverrideKey};
use super::property::MAX_PROPERTY_NAME_BYTES;

/// 노출 요청.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrillingRequest {
    /// 노출을 받는 최상위 컴포넌트.
    pub top: ComponentRef,
    /// `top` 정의 tree에서 대상 인스턴스까지의 nested instance chain(바깥 → 안쪽).
    pub path: Vec<StableId>,
    /// 가장 안쪽 컴포넌트의 공개 property.
    pub property: ComponentPropertyId,
}

/// 계획 안 property 참조.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PlannedProperty {
    /// 이미 있는 property.
    Existing(ComponentPropertyId),
    /// 경계 `boundary` 컴포넌트(`components[boundary]`)에 새로 만들 property.
    New {
        /// 컴포넌트 index.
        boundary: usize,
    },
}

/// 새로 만들 property.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProperty {
    /// 컴포넌트 index(`components[boundary]`, 0 = `top`).
    pub boundary: usize,
    /// 컴포넌트.
    pub component: ComponentRef,
    /// 기준 이름(노출하는 property 이름).
    pub base_name: String,
    /// 제안 이름(기존 이름과 겹치면 결정론적 suffix, IX.4.4).
    pub name: String,
    /// 선언 타입.
    pub value_type: TypeSpec,
    /// default 값(`None`이면 nullable 값 없음).
    pub default: Option<TypedValue>,
}

/// 새로 만들 경계 link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlannedLink {
    /// 경계 index.
    pub boundary: usize,
    /// link owner(`components[boundary]`).
    pub owner: ComponentRef,
    /// owner 정의 tree 안 nested 인스턴스(`path[boundary]`).
    pub instance: StableId,
    /// owner의 값 원천 property.
    pub source: PlannedProperty,
    /// 인스턴스 컴포넌트(`components[boundary + 1]`)의 대상 property.
    pub target: PlannedProperty,
}

/// 재사용하는 기존 link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReusedLink {
    /// 경계 index.
    pub boundary: usize,
    /// link.
    pub binding: DrillingBindingId,
}

/// drilling 계획.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrillingPlan {
    request: DrillingRequest,
    components: Vec<ComponentRef>,
    new_properties: Vec<NewProperty>,
    links: Vec<PlannedLink>,
    reused: Vec<ReusedLink>,
    exposed: PlannedProperty,
}

/// 계획 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DrillingPlanError {
    /// path·property 해석 오류(IX.4.1 규칙).
    Drilling(DrillingError),
    /// 경계 자리를 nested 인스턴스가 정적 override로 채우고 있습니다(먼저 reset 필요).
    StaticOverride {
        /// 경계 index.
        boundary: usize,
        /// 인스턴스.
        instance: StableId,
        /// property.
        property: ComponentPropertyId,
    },
}

impl fmt::Display for DrillingPlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DrillingPlanError::Drilling(err) => write!(f, "{err}"),
            DrillingPlanError::StaticOverride {
                boundary,
                instance,
                property,
            } => write!(
                f,
                "경계 {boundary}의 인스턴스 {instance}가 property {}를 정적 override합니다",
                property.stable_id()
            ),
        }
    }
}

impl std::error::Error for DrillingPlanError {}

impl From<DrillingError> for DrillingPlanError {
    fn from(err: DrillingError) -> DrillingPlanError {
        DrillingPlanError::Drilling(err)
    }
}

/// 현재 노출 중인 property의 이름·타입·default.
struct Exposed {
    property: PlannedProperty,
    name: String,
    value_type: TypeSpec,
    default: Option<TypedValue>,
}

impl DrillingPlan {
    /// 요청의 계획을 계산합니다. library·모음은 바뀌지 않습니다.
    pub fn compute(
        library: &ComponentLibrary,
        drilling: &DrillingSet,
        request: DrillingRequest,
    ) -> Result<DrillingPlan, DrillingPlanError> {
        if request.path.is_empty() {
            return Err(DrillingError::NoBoundary.into());
        }
        let mut components = vec![request.top];
        components.extend(resolve_path(library, request.top, &request.path)?);
        let depth = request.path.len();
        let innermost = components[depth];
        let leaf = library
            .get(innermost)
            .ok_or(DrillingError::UnknownComponent {
                component: innermost,
            })?;
        let record = leaf
            .property(request.property)
            .filter(|_| leaf.definition().properties().contains(&request.property))
            .ok_or(DrillingError::UnknownProperty {
                component: innermost,
                property: request.property,
            })?;
        if !record.is_public() {
            return Err(DrillingError::PrivateProperty {
                component: innermost,
                property: request.property,
            }
            .into());
        }
        let mut exposed = Exposed {
            property: PlannedProperty::Existing(request.property),
            name: record.name().to_string(),
            value_type: record.value_type(),
            default: record.default_value().cloned(),
        };
        let mut new_properties = Vec::new();
        let mut links = Vec::new();
        let mut reused = Vec::new();
        for boundary in (0..depth).rev() {
            let owner = components[boundary];
            let instance = request.path[boundary];
            if let PlannedProperty::Existing(target) = exposed.property {
                if let Some(link) = drilling
                    .link_into(owner, instance, target)
                    .filter(|link| !drilling.is_orphan(link.id()))
                {
                    let owner_entry = library
                        .get(owner)
                        .ok_or(DrillingError::UnknownComponent { component: owner })?;
                    let source = owner_entry
                        .property(link.source())
                        .filter(|_| {
                            owner_entry
                                .definition()
                                .properties()
                                .contains(&link.source())
                        })
                        .ok_or(DrillingError::UnknownProperty {
                            component: owner,
                            property: link.source(),
                        })?;
                    // link source는 owner 내부 property라 private이어도 되지만(IX.4.1), 노출 자리는 바깥 link의
                    // target이거나(경계 k ≥ 1) top 인스턴스가 override할 property(k = 0)이므로 공개여야 합니다.
                    if !source.is_public() {
                        return Err(DrillingError::PrivateProperty {
                            component: owner,
                            property: link.source(),
                        }
                        .into());
                    }
                    reused.push(ReusedLink {
                        boundary,
                        binding: link.id(),
                    });
                    exposed = Exposed {
                        property: PlannedProperty::Existing(link.source()),
                        name: source.name().to_string(),
                        value_type: source.value_type(),
                        default: source.default_value().cloned(),
                    };
                    continue;
                }
                let scope = library
                    .get(owner)
                    .ok_or(DrillingError::UnknownComponent { component: owner })?;
                let statically_set = scope
                    .tree()
                    .node(instance)
                    .and_then(|node| ComponentInstancePayload::decode(&node.payload).ok())
                    .is_some_and(|payload| {
                        payload
                            .property_override(&OverrideKey::direct(target))
                            .is_some()
                    });
                if statically_set {
                    return Err(DrillingPlanError::StaticOverride {
                        boundary,
                        instance,
                        property: target,
                    });
                }
            }
            let source = PlannedProperty::New { boundary };
            let owner_entry = library
                .get(owner)
                .ok_or(DrillingError::UnknownComponent { component: owner })?;
            new_properties.push(NewProperty {
                boundary,
                component: owner,
                name: propose_name(owner_entry, &exposed.name),
                base_name: exposed.name.clone(),
                value_type: exposed.value_type,
                default: exposed.default.clone(),
            });
            links.push(PlannedLink {
                boundary,
                owner,
                instance,
                source,
                target: exposed.property,
            });
            exposed.property = source;
        }
        new_properties.reverse();
        links.reverse();
        reused.reverse();
        Ok(DrillingPlan {
            request,
            components,
            new_properties,
            links,
            reused,
            exposed: exposed.property,
        })
    }

    /// 요청.
    pub fn request(&self) -> &DrillingRequest {
        &self.request
    }

    /// 경계별 컴포넌트(`[0]` = top, `[n]` = 가장 안쪽).
    pub fn components(&self) -> &[ComponentRef] {
        &self.components
    }

    /// 새로 만들 property(경계 index 오름차순 = 바깥 → 안쪽).
    pub fn new_properties(&self) -> &[NewProperty] {
        &self.new_properties
    }

    /// 경계 `boundary` 컴포넌트에 새로 만들 property.
    pub fn new_property(&self, boundary: usize) -> Option<&NewProperty> {
        self.new_properties.iter().find(|p| p.boundary == boundary)
    }

    /// 새로 만들 link(경계 index 오름차순).
    pub fn links(&self) -> &[PlannedLink] {
        &self.links
    }

    /// 재사용하는 기존 link(경계 index 오름차순).
    pub fn reused(&self) -> &[ReusedLink] {
        &self.reused
    }

    /// 노출 후 `top`에서 쓰는 property.
    pub fn exposed(&self) -> PlannedProperty {
        self.exposed
    }

    /// 새로 만들 항목이 없는지(이미 노출됨).
    pub fn is_noop(&self) -> bool {
        self.new_properties.is_empty() && self.links.is_empty()
    }

    /// 계획의 사용자 확인용 preview(IX.4.4). 같은 계획·library는 같은 preview입니다.
    pub fn preview(&self, library: &ComponentLibrary) -> DrillingPreview {
        let segment = |component: ComponentRef| ComponentPathSegment {
            component,
            display_name: library
                .get(component)
                .map(|entry| entry.definition().display_name().to_string())
                .unwrap_or_default(),
        };
        let properties = self
            .new_properties
            .iter()
            .map(|property| PreviewProperty {
                component_path: self.components[..=property.boundary]
                    .iter()
                    .map(|c| segment(*c))
                    .collect(),
                instance_path: self.request.path[..property.boundary].to_vec(),
                name: property.name.clone(),
                renamed: property.name != property.base_name,
                value_type: property.value_type,
                default: property.default.clone(),
            })
            .collect();
        let name_of = |planned: PlannedProperty, component: ComponentRef| -> String {
            match planned {
                PlannedProperty::New { boundary } => self
                    .new_property(boundary)
                    .map(|p| p.name.clone())
                    .unwrap_or_default(),
                PlannedProperty::Existing(id) => library
                    .get(component)
                    .and_then(|entry| entry.property(id))
                    .map(|p| p.name().to_string())
                    .unwrap_or_default(),
            }
        };
        let links = self
            .links
            .iter()
            .map(|link| PreviewLink {
                boundary: link.boundary,
                owner: segment(link.owner),
                instance: link.instance,
                source_name: name_of(link.source, link.owner),
                target_component: segment(self.components[link.boundary + 1]),
                target_name: name_of(link.target, self.components[link.boundary + 1]),
            })
            .collect();
        DrillingPreview { properties, links }
    }
}

/// 컴포넌트 경로 한 칸.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentPathSegment {
    /// 컴포넌트.
    pub component: ComponentRef,
    /// 표시 이름(식별에 사용 금지).
    pub display_name: String,
}

/// preview의 새 property 한 개.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewProperty {
    /// top → 이 property를 만들 컴포넌트까지의 컴포넌트 경로.
    pub component_path: Vec<ComponentPathSegment>,
    /// top 정의 tree에서 그 컴포넌트 인스턴스까지의 인스턴스 경로.
    pub instance_path: Vec<StableId>,
    /// 만들 이름.
    pub name: String,
    /// 이름 충돌로 suffix가 붙었는지.
    pub renamed: bool,
    /// 타입.
    pub value_type: TypeSpec,
    /// default 값.
    pub default: Option<TypedValue>,
}

/// preview의 새 link 한 개.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewLink {
    /// 경계 index.
    pub boundary: usize,
    /// link owner 컴포넌트.
    pub owner: ComponentPathSegment,
    /// owner 정의 tree 안 인스턴스.
    pub instance: StableId,
    /// owner 쪽 property 이름.
    pub source_name: String,
    /// 인스턴스 컴포넌트.
    pub target_component: ComponentPathSegment,
    /// 인스턴스 쪽 property 이름.
    pub target_name: String,
}

/// 계획 preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrillingPreview {
    /// 새 property(바깥 → 안쪽).
    pub properties: Vec<PreviewProperty>,
    /// 새 link(바깥 → 안쪽).
    pub links: Vec<PreviewLink>,
}

/// 기준 이름 `base`가 `entry`의 기존 이름과 겹치지 않게 결정론적 suffix를 붙인 이름.
pub fn propose_name(entry: &ComponentEntry, base: &str) -> String {
    let taken: BTreeSet<&str> = entry.property_records().map(|p| p.name()).collect();
    if !taken.contains(base) {
        return base.to_string();
    }
    // 이름 수는 유한하므로 taken.len() + 2 이전에 반드시 빈 번호가 있습니다.
    for n in 2..=taken.len() + 2 {
        let suffix = format!(" {n}");
        let candidate = format!(
            "{}{suffix}",
            truncate(base, MAX_PROPERTY_NAME_BYTES - suffix.len())
        );
        if !taken.contains(candidate.as_str()) {
            return candidate;
        }
    }
    format!("{base} {}", taken.len() + 3)
}

fn truncate(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}
