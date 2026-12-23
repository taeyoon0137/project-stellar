//! 컴포넌트 경계를 넘는 drilling binding (IX.4.1).
//!
//! 컴포넌트 경계를 넘는 값은 공개 Component Property를 통해서만 전달합니다(기술 아키텍처 14.3). 상위
//! ComponentDefinition이 자기 Property를 만들고, 정의 tree 안 nested instance의 Property에 **명시적으로**
//! binding합니다. [`DrillingBinding`]이 그 binding입니다:
//!
//! - **owner**: binding을 소유하는 상위 컴포넌트(scope owner). 값 원천 **source**는 owner의 Property입니다.
//! - **path**: owner 정의 tree에서 시작하는 nested instance chain(바깥 → 안쪽). `path[0]`은 owner 정의 tree의
//!   ComponentInstance node, `path[k]`는 `path[k-1]`이 참조하는 컴포넌트의 정의 tree node입니다. path 길이가
//!   넘는 **경계 수**입니다.
//! - **target**: 가장 안쪽 인스턴스가 참조하는 컴포넌트의 Property.
//! - **chain**: 경계마다 값이 지나가는 ComponentProperty StableId입니다. `chain[k]`는 `path[k]`가 참조하는
//!   컴포넌트의 Property이며 `chain`의 마지막은 `target`입니다. **chain은 필수**입니다 — 경계 수만큼 property가
//!   없으면 만들 수도, 디코딩할 수도 없습니다([`DrillingError::MissingChain`]).
//!
//! 경계 하나를 넘는 binding(`path.len() == 1`)이 기본 단위 **link**입니다. 둘 이상을 넘는 binding은 중간 경계마다
//! 그 컴포넌트가 소유한 link(`chain[k-1]` → `path[k]`의 `chain[k]`)가 이미 있어야 합니다
//! ([`DrillingError::MissingIntermediateLink`]) — 모든 경계에 Property와 binding이 명시적으로 존재해야 한다는
//! 규칙(14.3)을 저장 모델이 그대로 표현합니다.
//!
//! [`DrillingSet`]은 문서의 drilling binding 모음입니다. 첫 경계의 값 자리(owner, `path[0]`, `chain[0]`)마다
//! binding은 하나뿐입니다. 저장은 canonical binary(id 오름차순)이며, library에 대한 의미 검증은
//! [`DrillingSet::validate`]가 합니다(디코딩은 구조 규칙만 검사).
//!
//! 일반 Frame·Fragment는 drilling 경계가 아닙니다. 경계 안쪽 binding(경계 0개)은 값 binding 계층
//! (`stellar-bindings`, VIII.6)의 몫이라 여기서는 표현하지 않습니다([`DrillingError::NoBoundary`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use stellar_core_types::ids::StableId;
use stellar_core_types::reference::ComponentRef;
use stellar_expressions::types::TypeSpec;

use super::codec::{capacity_hint, put_count, put_id, put_u8, Malformed, Reader};
use super::definition::{ComponentEntry, ComponentLibrary, ComponentPropertyId};
use super::expansion::MAX_INSTANCE_NESTING;
use super::instance::{ComponentInstancePayload, InstancePayloadError, OverrideKey};
use super::typed_expr::{assignable, put_type_spec};
use crate::node_kind::NodeKind;

/// drilling binding이 넘을 수 있는 경계 수 상한(인스턴스 중첩 상한과 같음).
pub const MAX_DRILLING_DEPTH: usize = MAX_INSTANCE_NESTING;

/// drilling binding 식별자.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DrillingBindingId(StableId);

impl DrillingBindingId {
    /// `StableId`로 만듭니다.
    pub const fn new(id: StableId) -> DrillingBindingId {
        DrillingBindingId(id)
    }

    /// 내부 `StableId`.
    pub const fn stable_id(&self) -> StableId {
        self.0
    }
}

impl fmt::Display for DrillingBindingId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// drilling binding·모음 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DrillingError {
    /// 경계를 넘지 않습니다(path가 비었음). 경계 안쪽 binding은 drilling이 아닙니다.
    NoBoundary,
    /// 경계 수가 상한을 넘습니다.
    TooDeep {
        /// 경계 수.
        depth: usize,
    },
    /// path에 같은 인스턴스가 두 번 나옵니다.
    RepeatedInstance {
        /// 인스턴스.
        instance: StableId,
    },
    /// 경계마다 property가 있어야 하는데 chain이 짧습니다(chain 누락).
    MissingChain {
        /// 경계 수(path 길이).
        boundaries: usize,
        /// chain property 수.
        properties: usize,
    },
    /// chain이 경계 수보다 깁니다.
    ExtraChain {
        /// 경계 수(path 길이).
        boundaries: usize,
        /// chain property 수.
        properties: usize,
    },
    /// chain 마지막 property가 target과 다릅니다.
    ChainTargetMismatch {
        /// target.
        target: ComponentPropertyId,
        /// chain 마지막.
        last: ComponentPropertyId,
    },
    /// 컴포넌트가 library에 없습니다.
    UnknownComponent {
        /// 컴포넌트.
        component: ComponentRef,
    },
    /// 컴포넌트에 선언되지 않은 property입니다.
    UnknownProperty {
        /// 컴포넌트.
        component: ComponentRef,
        /// property.
        property: ComponentPropertyId,
    },
    /// 경계 안쪽 property가 private입니다(공개 property만 drilling 대상).
    PrivateProperty {
        /// 컴포넌트.
        component: ComponentRef,
        /// property.
        property: ComponentPropertyId,
    },
    /// 경계 `boundary`의 인스턴스가 바로 바깥 컴포넌트 정의 tree에 없습니다.
    InstanceOutOfScope {
        /// 경계 index(0 = owner 정의 tree).
        boundary: usize,
        /// 인스턴스.
        instance: StableId,
        /// 인스턴스가 있어야 하는 컴포넌트.
        scope: ComponentRef,
    },
    /// path node가 ComponentInstance가 아닙니다.
    NotAnInstance {
        /// node.
        instance: StableId,
        /// 실제 종류.
        kind: NodeKind,
    },
    /// nested 인스턴스 payload가 잘못됐습니다.
    InstancePayload {
        /// 인스턴스.
        instance: StableId,
        /// 원인.
        error: InstancePayloadError,
    },
    /// nested 인스턴스가 참조하는 컴포넌트가 library에 없습니다.
    UnresolvedComponent {
        /// 인스턴스.
        instance: StableId,
        /// 참조 컴포넌트.
        component: ComponentRef,
    },
    /// 경계 `boundary`로 들어가는 값의 타입이 그 경계 property 타입에 대입되지 않습니다.
    TypeMismatch {
        /// 경계 index.
        boundary: usize,
        /// 경계 property 선언 타입.
        expected: TypeSpec,
        /// 들어오는 값 타입.
        found: TypeSpec,
    },
    /// 중간 경계 `boundary`(≥ 1)에 그 바깥 컴포넌트가 소유한 link가 없습니다.
    MissingIntermediateLink {
        /// 경계 index.
        boundary: usize,
    },
    /// 첫 경계 인스턴스가 같은 property를 정적 override로도 지정합니다(값 원천 두 개).
    StaticOverrideConflict {
        /// 인스턴스.
        instance: StableId,
        /// property.
        property: ComponentPropertyId,
    },
    /// 같은 id의 binding이 이미 있습니다.
    DuplicateBinding {
        /// binding.
        binding: DrillingBindingId,
    },
    /// 같은 값 자리(owner, 첫 인스턴스, 첫 경계 property)를 다른 binding이 이미 채웁니다.
    DuplicateTarget {
        /// 기존 binding.
        existing: DrillingBindingId,
    },
    /// binding이 없습니다.
    UnknownBinding {
        /// binding.
        binding: DrillingBindingId,
    },
    /// 입력이 부족하거나 형식이 아닙니다.
    Malformed {
        /// 원인.
        reason: &'static str,
    },
}

impl fmt::Display for DrillingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DrillingError::NoBoundary => {
                f.write_str("drilling binding은 컴포넌트 경계를 하나 이상 넘어야 합니다")
            }
            DrillingError::TooDeep { depth } => write!(
                f,
                "drilling 경계 수 {depth}가 상한 {MAX_DRILLING_DEPTH}을 넘습니다"
            ),
            DrillingError::RepeatedInstance { instance } => {
                write!(f, "drilling path에 인스턴스 {instance}가 반복됩니다")
            }
            DrillingError::MissingChain {
                boundaries,
                properties,
            } => write!(
                f,
                "경계 {boundaries}개를 넘는 binding에 경계 property가 {properties}개뿐입니다(chain 누락)"
            ),
            DrillingError::ExtraChain {
                boundaries,
                properties,
            } => write!(
                f,
                "경계 {boundaries}개를 넘는 binding의 chain이 {properties}개로 깁니다"
            ),
            DrillingError::ChainTargetMismatch { target, last } => write!(
                f,
                "chain 마지막 property {}가 target {}와 다릅니다",
                last.stable_id(),
                target.stable_id()
            ),
            DrillingError::UnknownComponent { component } => {
                write!(f, "컴포넌트 {}가 없습니다", component.id())
            }
            DrillingError::UnknownProperty {
                component,
                property,
            } => write!(
                f,
                "컴포넌트 {}에 property {}가 없습니다",
                component.id(),
                property.stable_id()
            ),
            DrillingError::PrivateProperty {
                component,
                property,
            } => write!(
                f,
                "컴포넌트 {}의 private property {}는 drilling 대상이 아닙니다",
                component.id(),
                property.stable_id()
            ),
            DrillingError::InstanceOutOfScope {
                boundary,
                instance,
                scope,
            } => write!(
                f,
                "경계 {boundary}의 인스턴스 {instance}가 컴포넌트 {} 정의 tree에 없습니다",
                scope.id()
            ),
            DrillingError::NotAnInstance { instance, kind } => write!(
                f,
                "drilling path node {instance}는 ComponentInstance가 아닙니다({})",
                kind.name()
            ),
            DrillingError::InstancePayload { instance, error } => {
                write!(f, "인스턴스 {instance} payload 오류: {error}")
            }
            DrillingError::UnresolvedComponent {
                instance,
                component,
            } => write!(
                f,
                "인스턴스 {instance}의 컴포넌트 {}를 찾을 수 없습니다",
                component.id()
            ),
            DrillingError::TypeMismatch {
                boundary,
                expected,
                found,
            } => write!(
                f,
                "경계 {boundary}로 들어가는 값 타입 {found}가 property 타입 {expected}에 맞지 않습니다"
            ),
            DrillingError::MissingIntermediateLink { boundary } => {
                write!(f, "중간 경계 {boundary}에 drilling link가 없습니다")
            }
            DrillingError::StaticOverrideConflict { instance, property } => write!(
                f,
                "인스턴스 {instance}가 property {}를 정적 override로도 지정합니다",
                property.stable_id()
            ),
            DrillingError::DuplicateBinding { binding } => {
                write!(f, "drilling binding {binding}가 이미 있습니다")
            }
            DrillingError::DuplicateTarget { existing } => write!(
                f,
                "같은 nested property 자리를 drilling binding {existing}가 이미 채웁니다"
            ),
            DrillingError::UnknownBinding { binding } => {
                write!(f, "drilling binding {binding}가 없습니다")
            }
            DrillingError::Malformed { reason } => {
                write!(f, "drilling binding binary 형식 위반: {reason}")
            }
        }
    }
}

impl std::error::Error for DrillingError {}

impl From<Malformed> for DrillingError {
    fn from(err: Malformed) -> DrillingError {
        DrillingError::Malformed { reason: err.0 }
    }
}

/// 첫 경계의 값 자리: owner 컴포넌트, 첫 nested 인스턴스, 그 인스턴스 컴포넌트의 property.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DrillingSlot {
    /// owner 컴포넌트.
    pub owner: ComponentRef,
    /// owner 정의 tree 안 nested 인스턴스.
    pub instance: StableId,
    /// 인스턴스 컴포넌트의 property.
    pub property: ComponentPropertyId,
}

/// 컴포넌트 경계를 넘는 binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrillingBinding {
    id: DrillingBindingId,
    owner: ComponentRef,
    source: ComponentPropertyId,
    path: Vec<StableId>,
    target: ComponentPropertyId,
    chain: Vec<ComponentPropertyId>,
}

impl DrillingBinding {
    /// binding을 만듭니다. path가 비었거나, 너무 깊거나, 인스턴스가 반복되거나, chain이 경계 수와 다르거나
    /// chain 마지막이 target이 아니면 거부합니다.
    pub fn new(
        id: DrillingBindingId,
        owner: ComponentRef,
        source: ComponentPropertyId,
        path: Vec<StableId>,
        target: ComponentPropertyId,
        chain: Vec<ComponentPropertyId>,
    ) -> Result<DrillingBinding, DrillingError> {
        if path.is_empty() {
            return Err(DrillingError::NoBoundary);
        }
        if path.len() > MAX_DRILLING_DEPTH {
            return Err(DrillingError::TooDeep { depth: path.len() });
        }
        let mut seen = BTreeSet::new();
        if let Some(instance) = path.iter().find(|id| !seen.insert(**id)) {
            return Err(DrillingError::RepeatedInstance {
                instance: *instance,
            });
        }
        if chain.len() < path.len() {
            return Err(DrillingError::MissingChain {
                boundaries: path.len(),
                properties: chain.len(),
            });
        }
        if chain.len() > path.len() {
            return Err(DrillingError::ExtraChain {
                boundaries: path.len(),
                properties: chain.len(),
            });
        }
        match chain.last() {
            Some(last) if *last == target => {}
            Some(last) => {
                return Err(DrillingError::ChainTargetMismatch {
                    target,
                    last: *last,
                })
            }
            None => {
                return Err(DrillingError::MissingChain {
                    boundaries: path.len(),
                    properties: 0,
                })
            }
        }
        Ok(DrillingBinding {
            id,
            owner,
            source,
            path,
            target,
            chain,
        })
    }

    /// 경계 하나를 넘는 link: owner의 `source` → owner 정의 tree 안 `instance`의 `target`.
    pub fn link(
        id: DrillingBindingId,
        owner: ComponentRef,
        source: ComponentPropertyId,
        instance: StableId,
        target: ComponentPropertyId,
    ) -> DrillingBinding {
        DrillingBinding {
            id,
            owner,
            source,
            path: vec![instance],
            target,
            chain: vec![target],
        }
    }

    /// 식별자.
    pub fn id(&self) -> DrillingBindingId {
        self.id
    }

    /// owner 컴포넌트(scope owner).
    pub fn owner(&self) -> ComponentRef {
        self.owner
    }

    /// 값 원천: owner의 property.
    pub fn source(&self) -> ComponentPropertyId {
        self.source
    }

    /// nested instance chain(바깥 → 안쪽).
    pub fn path(&self) -> &[StableId] {
        &self.path
    }

    /// 가장 안쪽 컴포넌트의 대상 property.
    pub fn target(&self) -> ComponentPropertyId {
        self.target
    }

    /// 경계별 property chain(`chain[k]`는 `path[k]` 인스턴스 컴포넌트의 property).
    pub fn chain(&self) -> &[ComponentPropertyId] {
        &self.chain
    }

    /// 넘는 경계 수.
    pub fn boundaries(&self) -> usize {
        self.path.len()
    }

    /// 경계 하나만 넘는 link인지.
    pub fn is_link(&self) -> bool {
        self.path.len() == 1
    }

    /// 첫 경계의 값 자리.
    pub fn slot(&self) -> DrillingSlot {
        DrillingSlot {
            owner: self.owner,
            instance: self.path[0],
            property: self.chain[0],
        }
    }

    /// path 각 경계 인스턴스가 참조하는 컴포넌트(바깥 → 안쪽)를 해석합니다.
    ///
    /// `path[0]`은 owner 정의 tree의 ComponentInstance여야 하고, `path[k]`는 `path[k-1]` 컴포넌트 정의 tree의
    /// ComponentInstance여야 합니다.
    pub fn resolve_components(
        &self,
        library: &ComponentLibrary,
    ) -> Result<Vec<ComponentRef>, DrillingError> {
        resolve_path(library, self.owner, &self.path)
    }

    /// binding을 library와 같은 모음의 다른 binding(중간 link)에 대해 검증합니다.
    ///
    /// - owner·source가 있어야 합니다(source는 owner 내부 property라 private이어도 됩니다).
    /// - path가 해석돼야 하고 `chain[k]`는 `path[k]` 컴포넌트의 **공개** property여야 합니다.
    /// - 값이 source → `chain[0]` → … → `chain[last]`로 흐르며 각 단계 타입이 대입 가능해야 합니다.
    /// - 중간 경계 `k ≥ 1`마다 `path[k-1]` 컴포넌트가 소유한 link(`chain[k-1]` → `path[k]`의 `chain[k]`)가
    ///   `links`에 있어야 합니다.
    /// - 첫 경계 인스턴스 payload가 같은 property를 정적 override로도 지정하면 거부합니다.
    pub fn validate(
        &self,
        library: &ComponentLibrary,
        links: &DrillingSet,
    ) -> Result<(), DrillingError> {
        let owner = library
            .get(self.owner)
            .ok_or(DrillingError::UnknownComponent {
                component: self.owner,
            })?;
        let source = declared_property(owner, self.source)?;
        let components = self.resolve_components(library)?;
        let mut incoming = source.value_type();
        for (boundary, (component, property)) in components.iter().zip(&self.chain).enumerate() {
            let entry = library
                .get(*component)
                .ok_or(DrillingError::UnknownComponent {
                    component: *component,
                })?;
            let record = declared_property(entry, *property)?;
            if !record.is_public() {
                return Err(DrillingError::PrivateProperty {
                    component: *component,
                    property: *property,
                });
            }
            if !assignable(incoming, record.value_type()) {
                return Err(DrillingError::TypeMismatch {
                    boundary,
                    expected: record.value_type(),
                    found: incoming,
                });
            }
            if boundary >= 1 {
                let link_owner = components[boundary - 1];
                let has_link = links
                    .link_into(link_owner, self.path[boundary], *property)
                    .is_some_and(|link| {
                        link.source == self.chain[boundary - 1] && !links.is_orphan(link.id)
                    });
                if !has_link {
                    return Err(DrillingError::MissingIntermediateLink { boundary });
                }
            }
            incoming = record.value_type();
        }
        let first = nested_payload(owner, self.path[0])?;
        if first
            .property_override(&OverrideKey::direct(self.chain[0]))
            .is_some()
        {
            return Err(DrillingError::StaticOverrideConflict {
                instance: self.path[0],
                property: self.chain[0],
            });
        }
        Ok(())
    }

    fn encode_into(&self, buf: &mut Vec<u8>) {
        put_id(buf, self.id.stable_id());
        put_id(buf, self.owner.id());
        put_id(buf, self.source.stable_id());
        put_count(buf, self.path.len());
        for instance in &self.path {
            put_id(buf, *instance);
        }
        put_id(buf, self.target.stable_id());
        put_count(buf, self.chain.len());
        for property in &self.chain {
            put_id(buf, property.stable_id());
        }
    }

    fn decode_from(reader: &mut Reader<'_>) -> Result<DrillingBinding, DrillingError> {
        let id = DrillingBindingId::new(reader.id()?);
        let owner = ComponentRef::new(reader.id()?);
        let source = ComponentPropertyId::new(reader.id()?);
        let path_len = reader.count()?;
        if path_len > MAX_DRILLING_DEPTH {
            return Err(DrillingError::TooDeep { depth: path_len });
        }
        let mut path = Vec::with_capacity(capacity_hint(path_len));
        for _ in 0..path_len {
            path.push(reader.id()?);
        }
        let target = ComponentPropertyId::new(reader.id()?);
        let chain_len = reader.count()?;
        if chain_len > MAX_DRILLING_DEPTH {
            return Err(DrillingError::ExtraChain {
                boundaries: path_len,
                properties: chain_len,
            });
        }
        let mut chain = Vec::with_capacity(capacity_hint(chain_len));
        for _ in 0..chain_len {
            chain.push(ComponentPropertyId::new(reader.id()?));
        }
        DrillingBinding::new(id, owner, source, path, target, chain)
    }

    /// canonical binary bytes.
    pub fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        self.encode_into(&mut buf);
        buf
    }

    /// binary bytes에서 디코딩하고 생성 규칙(chain 필수 포함)으로 재검증합니다.
    pub fn decode(bytes: &[u8]) -> Result<DrillingBinding, DrillingError> {
        let mut reader = Reader::new(bytes);
        let binding = DrillingBinding::decode_from(&mut reader)?;
        reader.expect_end()?;
        Ok(binding)
    }
}

fn declared_property(
    entry: &ComponentEntry,
    property: ComponentPropertyId,
) -> Result<&super::property::ComponentProperty, DrillingError> {
    entry
        .property(property)
        .filter(|_| entry.definition().properties().contains(&property))
        .ok_or(DrillingError::UnknownProperty {
            component: entry.definition().reference(),
            property,
        })
}

fn nested_payload(
    scope: &ComponentEntry,
    instance: StableId,
) -> Result<ComponentInstancePayload, DrillingError> {
    let node = scope
        .tree()
        .node(instance)
        .ok_or(DrillingError::InstanceOutOfScope {
            boundary: 0,
            instance,
            scope: scope.definition().reference(),
        })?;
    ComponentInstancePayload::decode_for(node.kind, &node.payload).map_err(|error| match error {
        InstancePayloadError::KindMismatch { kind } => {
            DrillingError::NotAnInstance { instance, kind }
        }
        error => DrillingError::InstancePayload { instance, error },
    })
}

/// owner 정의 tree에서 시작하는 nested instance `path`의 경계별 컴포넌트(바깥 → 안쪽)를 해석합니다.
pub fn resolve_path(
    library: &ComponentLibrary,
    owner: ComponentRef,
    path: &[StableId],
) -> Result<Vec<ComponentRef>, DrillingError> {
    if path.len() > MAX_DRILLING_DEPTH {
        return Err(DrillingError::TooDeep { depth: path.len() });
    }
    let mut scope = library
        .get(owner)
        .ok_or(DrillingError::UnknownComponent { component: owner })?;
    let mut components = Vec::with_capacity(path.len());
    for (boundary, instance) in path.iter().enumerate() {
        let payload = nested_payload(scope, *instance).map_err(|error| match error {
            DrillingError::InstanceOutOfScope {
                instance, scope, ..
            } => DrillingError::InstanceOutOfScope {
                boundary,
                instance,
                scope,
            },
            other => other,
        })?;
        let component = payload.component();
        scope = library
            .get(component)
            .ok_or(DrillingError::UnresolvedComponent {
                instance: *instance,
                component,
            })?;
        components.push(component);
    }
    Ok(components)
}

/// binding이 끊긴 원인.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrphanCause {
    /// binding이 쓰는 property가 삭제됐습니다.
    PropertyDeleted {
        /// 컴포넌트.
        component: ComponentRef,
        /// 삭제된 property.
        property: ComponentPropertyId,
    },
    /// binding이 쓰는 property의 타입이 바뀌어 값 흐름이 타입 규칙을 어깁니다(IX.4.6).
    PropertyRetyped {
        /// 컴포넌트.
        component: ComponentRef,
        /// property.
        property: ComponentPropertyId,
        /// 이전 타입.
        previous: TypeSpec,
        /// 새 타입.
        current: TypeSpec,
    },
    /// 이 binding이 값을 넘기는 아래쪽 chain이 끊겼습니다(상위 chain 전파, IX.4.6).
    UpstreamOfBreak {
        /// 직접 끊긴 binding(break point를 가진 binding).
        origin: DrillingBindingId,
    },
}

impl OrphanCause {
    const fn tag(&self) -> u8 {
        match self {
            OrphanCause::PropertyDeleted { .. } => 0x01,
            OrphanCause::PropertyRetyped { .. } => 0x02,
            OrphanCause::UpstreamOfBreak { .. } => 0x03,
        }
    }

    fn encode_into(&self, buf: &mut Vec<u8>) {
        put_u8(buf, self.tag());
        match self {
            OrphanCause::PropertyDeleted {
                component,
                property,
            } => {
                put_id(buf, component.id());
                put_id(buf, property.stable_id());
            }
            OrphanCause::PropertyRetyped {
                component,
                property,
                previous,
                current,
            } => {
                put_id(buf, component.id());
                put_id(buf, property.stable_id());
                put_type_spec(buf, *previous);
                put_type_spec(buf, *current);
            }
            OrphanCause::UpstreamOfBreak { origin } => put_id(buf, origin.stable_id()),
        }
    }

    fn decode_from(reader: &mut Reader<'_>) -> Result<OrphanCause, DrillingError> {
        match reader.u8()? {
            0x01 => Ok(OrphanCause::PropertyDeleted {
                component: ComponentRef::new(reader.id()?),
                property: ComponentPropertyId::new(reader.id()?),
            }),
            0x02 => Ok(OrphanCause::PropertyRetyped {
                component: ComponentRef::new(reader.id()?),
                property: ComponentPropertyId::new(reader.id()?),
                previous: reader.type_spec()?,
                current: reader.type_spec()?,
            }),
            0x03 => Ok(OrphanCause::UpstreamOfBreak {
                origin: DrillingBindingId::new(reader.id()?),
            }),
            _ => Err(DrillingError::Malformed {
                reason: "알 수 없는 orphan cause tag",
            }),
        }
    }
}

/// binding 안에서 끊긴 위치.
///
/// 직접 끊긴 binding은 끊긴 property 위치입니다. 상위 chain 전파로 orphan이 된 binding
/// ([`OrphanCause::UpstreamOfBreak`])은 끊긴 아래쪽 chain으로 값을 넘기는 경계 위치(`Boundary(k)`)입니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BreakPoint {
    /// 값 원천(owner의 source property).
    Source,
    /// 경계 `k`의 chain property.
    Boundary(usize),
}

impl BreakPoint {
    fn encode_into(&self, buf: &mut Vec<u8>) {
        match self {
            BreakPoint::Source => put_u8(buf, 0x01),
            BreakPoint::Boundary(k) => {
                put_u8(buf, 0x02);
                put_count(buf, *k);
            }
        }
    }

    fn decode_from(reader: &mut Reader<'_>) -> Result<BreakPoint, DrillingError> {
        match reader.u8()? {
            0x01 => Ok(BreakPoint::Source),
            0x02 => Ok(BreakPoint::Boundary(reader.count()?)),
            _ => Err(DrillingError::Malformed {
                reason: "알 수 없는 break point tag",
            }),
        }
    }
}

/// orphan 상태 정보. binding 자체(원래 ID·owner·path·chain)는 모음에 그대로 남습니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrillingOrphan {
    /// 원인.
    pub cause: OrphanCause,
    /// 끊긴 위치.
    pub break_point: BreakPoint,
    /// 끊기기 전 binding 값 타입(target property 선언 타입).
    pub last_valid_type: TypeSpec,
}

impl DrillingOrphan {
    fn encode_into(&self, buf: &mut Vec<u8>) {
        self.cause.encode_into(buf);
        self.break_point.encode_into(buf);
        put_type_spec(buf, self.last_valid_type);
    }

    fn decode_from(reader: &mut Reader<'_>) -> Result<DrillingOrphan, DrillingError> {
        Ok(DrillingOrphan {
            cause: OrphanCause::decode_from(reader)?,
            break_point: BreakPoint::decode_from(reader)?,
            last_valid_type: reader.type_spec()?,
        })
    }

    /// orphan 정보가 binding `id` 구조와 맞는지 검사합니다(library 없이 판정할 수 있는 규칙만).
    ///
    /// - `Boundary(k)`는 binding 경계 수 안이어야 합니다.
    /// - 상위 chain 전파([`OrphanCause::UpstreamOfBreak`])는 경계 위치이고 origin이 자기 자신이 아닙니다.
    /// - 직접 끊긴 원인(삭제·타입 변경)의 property는 break point 위치의 property입니다(`Source`면 owner·source,
    ///   `Boundary(k)`면 `chain[k]`).
    ///
    /// origin binding의 존재·orphan 여부는 검사하지 않습니다. origin binding은 `DrillingCommand::Remove`로 따로 지울 수
    /// 있어(상위 chain orphan은 원인 기록으로 남음) 정상 편집으로도 없는 origin을 가리킬 수 있기 때문입니다.
    fn check_against(
        &self,
        id: DrillingBindingId,
        binding: &DrillingBinding,
    ) -> Result<(), DrillingError> {
        let malformed = |reason| Err(DrillingError::Malformed { reason });
        if let BreakPoint::Boundary(k) = self.break_point {
            if k >= binding.boundaries() {
                return malformed("orphan break point가 binding 경계 수를 넘음");
            }
        }
        match (&self.cause, self.break_point) {
            (OrphanCause::UpstreamOfBreak { origin }, _) if *origin == id => {
                malformed("상위 chain orphan의 origin이 자기 자신")
            }
            (OrphanCause::UpstreamOfBreak { .. }, BreakPoint::Source) => {
                malformed("상위 chain orphan의 break point가 source")
            }
            (
                OrphanCause::PropertyDeleted {
                    component,
                    property,
                }
                | OrphanCause::PropertyRetyped {
                    component,
                    property,
                    ..
                },
                BreakPoint::Source,
            ) if binding.owner != *component || binding.source != *property => {
                malformed("orphan 원인 property가 binding source와 다름")
            }
            (
                OrphanCause::PropertyDeleted { property, .. }
                | OrphanCause::PropertyRetyped { property, .. },
                BreakPoint::Boundary(k),
            ) if binding.chain[k] != *property => {
                malformed("orphan 원인 property가 break point의 chain property와 다름")
            }
            _ => Ok(()),
        }
    }
}

/// 문서의 drilling binding 모음.
///
/// id 오름차순으로 순회·직렬화합니다. 첫 경계 값 자리([`DrillingSlot`])마다 binding은 하나뿐입니다. 끊긴 binding은
/// 지우지 않고 orphan 정보([`DrillingOrphan`])를 붙여 보존합니다(기술 아키텍처 14.4). orphan binding은 검증·중간
/// link 판정에서 제외됩니다.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DrillingSet {
    bindings: BTreeMap<DrillingBindingId, DrillingBinding>,
    slots: BTreeMap<DrillingSlot, DrillingBindingId>,
    orphans: BTreeMap<DrillingBindingId, DrillingOrphan>,
}

impl DrillingSet {
    /// 빈 모음.
    pub fn new() -> DrillingSet {
        DrillingSet::default()
    }

    /// binding을 추가합니다. 같은 id나 같은 값 자리가 있으면 거부하고 모음은 바뀌지 않습니다.
    pub fn insert(&mut self, binding: DrillingBinding) -> Result<(), DrillingError> {
        if self.bindings.contains_key(&binding.id) {
            return Err(DrillingError::DuplicateBinding {
                binding: binding.id,
            });
        }
        let slot = binding.slot();
        if let Some(existing) = self.slots.get(&slot) {
            return Err(DrillingError::DuplicateTarget {
                existing: *existing,
            });
        }
        self.slots.insert(slot, binding.id);
        self.bindings.insert(binding.id, binding);
        Ok(())
    }

    /// binding을 제거하고 반환합니다.
    pub fn remove(&mut self, id: DrillingBindingId) -> Result<DrillingBinding, DrillingError> {
        let binding = self
            .bindings
            .remove(&id)
            .ok_or(DrillingError::UnknownBinding { binding: id })?;
        self.slots.remove(&binding.slot());
        self.orphans.remove(&id);
        Ok(binding)
    }

    /// binding의 orphan 정보(live면 `None`).
    pub fn orphan(&self, id: DrillingBindingId) -> Option<&DrillingOrphan> {
        self.orphans.get(&id)
    }

    /// binding이 orphan 상태인지.
    pub fn is_orphan(&self, id: DrillingBindingId) -> bool {
        self.orphans.contains_key(&id)
    }

    /// orphan binding(id 오름차순).
    pub fn orphans(&self) -> impl Iterator<Item = (DrillingBindingId, &DrillingOrphan)> + '_ {
        self.orphans.iter().map(|(id, orphan)| (*id, orphan))
    }

    /// live binding(id 오름차순).
    pub fn live(&self) -> impl Iterator<Item = &DrillingBinding> + '_ {
        self.bindings
            .values()
            .filter(|binding| !self.orphans.contains_key(&binding.id))
    }

    /// binding을 orphan으로 표시합니다. 없는 binding이면 오류, 이미 orphan이면 기존 정보를 바꾸지 않고 `false`.
    pub(crate) fn mark_orphan(
        &mut self,
        id: DrillingBindingId,
        orphan: DrillingOrphan,
    ) -> Result<bool, DrillingError> {
        if !self.bindings.contains_key(&id) {
            return Err(DrillingError::UnknownBinding { binding: id });
        }
        if self.orphans.contains_key(&id) {
            return Ok(false);
        }
        self.orphans.insert(id, orphan);
        Ok(true)
    }

    /// orphan 표시를 지우고 정보를 반환합니다.
    pub(crate) fn clear_orphan(&mut self, id: DrillingBindingId) -> Option<DrillingOrphan> {
        self.orphans.remove(&id)
    }

    /// `component`의 `property`를 쓰는 live binding과 그 위치(id 오름차순).
    ///
    /// owner가 `component`이고 source가 `property`면 [`BreakPoint::Source`], 경계 `k` 컴포넌트가 `component`이고
    /// `chain[k]`가 `property`면 [`BreakPoint::Boundary`]입니다. path를 해석할 수 없는 binding은 source만 비교합니다.
    pub fn uses_of(
        &self,
        library: &ComponentLibrary,
        component: ComponentRef,
        property: ComponentPropertyId,
    ) -> Vec<(DrillingBindingId, BreakPoint)> {
        let mut out = Vec::new();
        for binding in self.live() {
            if binding.owner == component && binding.source == property {
                out.push((binding.id, BreakPoint::Source));
                continue;
            }
            let Ok(components) = binding.resolve_components(library) else {
                continue;
            };
            if let Some(k) = components
                .iter()
                .zip(&binding.chain)
                .position(|(c, p)| *c == component && *p == property)
            {
                out.push((binding.id, BreakPoint::Boundary(k)));
            }
        }
        out
    }

    /// 직접 끊긴 binding을 `cause`로 orphan 표시하고, 그 binding으로 값을 넘기는 **상위 chain 전체**를 따라 올라가며
    /// [`OrphanCause::UpstreamOfBreak`]로 표시합니다(IX.4.6). 저장에서 지우지 않습니다.
    ///
    /// binding `X`(owner `O`, source `s`)로 값을 넘기는 binding은 경계 chain에 (`O`, `s`)가 있는 binding입니다. 이미
    /// orphan인 binding은 정보를 덮어쓰지 않지만 전파는 계속합니다. 각 binding은 한 번만 방문합니다(반복, 재귀 없음).
    /// `library`는 변경 **후** 상태입니다(정의 tree는 바뀌지 않으므로 path 해석은 같습니다). `retyped`(타입이 바뀐
    /// property와 이전 타입)가 주어지면 그 property가 target인 binding의 마지막 유효 타입은 이전 타입입니다. 새로 표시한
    /// binding을 id 오름차순으로 돌려줍니다.
    ///
    /// 비용: 시작할 때 binding마다 경로를 한 번 해석해 경계 자리 색인을 만들고, 전파는 색인 조회로 합니다. 경로 해석은
    /// binding 수 B에 대해 최대 2B번(색인 B + 표시한 binding의 target 타입 조회)이고 전체 O(B·d)입니다(d = 경계 수).
    pub(crate) fn orphan_chain(
        &mut self,
        library: &ComponentLibrary,
        direct: Vec<(DrillingBindingId, BreakPoint, TypeSpec)>,
        cause: OrphanCause,
        retyped: Option<(ComponentRef, ComponentPropertyId, TypeSpec)>,
    ) -> Result<Vec<(DrillingBindingId, DrillingOrphan)>, DrillingError> {
        // 경로 해석은 binding마다 한 번: (경계 컴포넌트, 경계 chain property) → 그 자리를 처음 지나는 경계와 이전
        // 타입(target이 바뀐 property면). 목록은 id 오름차순입니다. 탐색 중 library·binding 목록은 바뀌지 않습니다.
        type Feeder = (DrillingBindingId, usize, Option<TypeSpec>);
        let mut feeders_of: BTreeMap<(ComponentRef, ComponentPropertyId), Vec<Feeder>> =
            BTreeMap::new();
        for binding in self.bindings.values() {
            let Ok(components) = binding.resolve_components(library) else {
                continue;
            };
            let previous = retyped.and_then(|(c, p, previous)| {
                (components.last() == Some(&c) && binding.target == p).then_some(previous)
            });
            let mut seen = BTreeSet::new();
            for (k, key) in components
                .iter()
                .copied()
                .zip(binding.chain.iter().copied())
                .enumerate()
            {
                if seen.insert(key) {
                    feeders_of
                        .entry(key)
                        .or_default()
                        .push((binding.id, k, previous));
                }
            }
        }
        let mut newly = BTreeMap::new();
        let mut visited = BTreeSet::new();
        let mut work: Vec<(DrillingBindingId, DrillingBindingId, TypeSpec)> = Vec::new();
        for (id, break_point, last_valid_type) in direct {
            let orphan = DrillingOrphan {
                cause: cause.clone(),
                break_point,
                last_valid_type,
            };
            if self.mark_orphan(id, orphan.clone())? {
                newly.insert(id, orphan);
            }
            if visited.insert(id) {
                work.push((id, id, last_valid_type));
            }
        }
        while let Some((id, origin, fallback)) = work.pop() {
            let Some(broken) = self.bindings.get(&id) else {
                continue;
            };
            let feeders: Vec<Feeder> = feeders_of
                .get(&(broken.owner, broken.source))
                .into_iter()
                .flatten()
                .filter(|(feeder, ..)| !visited.contains(feeder))
                .copied()
                .collect();
            for (feeder, k, previous) in feeders {
                visited.insert(feeder);
                let last_valid_type = previous
                    .or_else(|| self.target_type(library, feeder))
                    .unwrap_or(fallback);
                let orphan = DrillingOrphan {
                    cause: OrphanCause::UpstreamOfBreak { origin },
                    break_point: BreakPoint::Boundary(k),
                    last_valid_type,
                };
                if self.mark_orphan(feeder, orphan.clone())? {
                    newly.insert(feeder, orphan);
                }
                work.push((feeder, origin, last_valid_type));
            }
        }
        Ok(newly.into_iter().collect())
    }

    /// 직접 끊긴 `origin`과 그 상위 chain 전파로 orphan이 된 binding(id 오름차순, `origin` 포함).
    pub fn affected_chain(&self, origin: DrillingBindingId) -> Vec<DrillingBindingId> {
        self.orphans
            .iter()
            .filter(|(id, orphan)| {
                **id == origin || orphan.cause == OrphanCause::UpstreamOfBreak { origin }
            })
            .map(|(id, _)| *id)
            .collect()
    }

    /// binding의 target property 선언 타입(path를 해석할 수 없거나 property가 없으면 `None`).
    pub fn target_type(
        &self,
        library: &ComponentLibrary,
        id: DrillingBindingId,
    ) -> Option<TypeSpec> {
        let binding = self.bindings.get(&id)?;
        let components = binding.resolve_components(library).ok()?;
        let inner = library.get(*components.last()?)?;
        inner.property(binding.target).map(|p| p.value_type())
    }

    /// binding.
    pub fn get(&self, id: DrillingBindingId) -> Option<&DrillingBinding> {
        self.bindings.get(&id)
    }

    /// 값 자리를 채우는 binding.
    pub fn at_slot(&self, slot: &DrillingSlot) -> Option<&DrillingBinding> {
        self.slots.get(slot).and_then(|id| self.bindings.get(id))
    }

    /// `owner`가 소유한, 정의 tree 안 `instance`의 `property`로 들어가는 link(경계 하나).
    pub fn link_into(
        &self,
        owner: ComponentRef,
        instance: StableId,
        property: ComponentPropertyId,
    ) -> Option<&DrillingBinding> {
        self.at_slot(&DrillingSlot {
            owner,
            instance,
            property,
        })
        .filter(|binding| binding.is_link())
    }

    /// id 오름차순 순회.
    pub fn iter(&self) -> impl Iterator<Item = &DrillingBinding> + '_ {
        self.bindings.values()
    }

    /// binding 수.
    pub fn len(&self) -> usize {
        self.bindings.len()
    }

    /// 비어 있는지.
    pub fn is_empty(&self) -> bool {
        self.bindings.is_empty()
    }

    /// 모든 binding을 library에 대해 검증합니다(id 오름차순, 첫 위반 반환).
    pub fn validate(
        &self,
        library: &ComponentLibrary,
    ) -> Result<(), (DrillingBindingId, DrillingError)> {
        for binding in self.live() {
            binding
                .validate(library, self)
                .map_err(|error| (binding.id, error))?;
        }
        Ok(())
    }

    /// canonical binary bytes(id 오름차순): binding 목록 + orphan 정보(id 오름차순).
    pub fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        put_count(&mut buf, self.bindings.len());
        for binding in self.bindings.values() {
            binding.encode_into(&mut buf);
        }
        put_count(&mut buf, self.orphans.len());
        for (id, orphan) in &self.orphans {
            put_id(&mut buf, id.stable_id());
            orphan.encode_into(&mut buf);
        }
        buf
    }

    /// binary bytes에서 디코딩합니다. 생성 규칙·id 오름차순·값 자리 유일성과, orphan 정보가 그 binding 구조와 맞는지
    /// (break point 범위·원인 위치)를 검사합니다.
    pub fn decode(bytes: &[u8]) -> Result<DrillingSet, DrillingError> {
        let mut reader = Reader::new(bytes);
        let count = reader.count()?;
        let mut set = DrillingSet::new();
        let mut previous: Option<DrillingBindingId> = None;
        for _ in 0..count {
            let binding = DrillingBinding::decode_from(&mut reader)?;
            if previous.is_some_and(|p| p >= binding.id) {
                return Err(DrillingError::Malformed {
                    reason: "drilling binding이 id 오름차순이 아님",
                });
            }
            previous = Some(binding.id);
            set.insert(binding)?;
        }
        let orphan_count = reader.count()?;
        let mut previous: Option<DrillingBindingId> = None;
        for _ in 0..orphan_count {
            let id = DrillingBindingId::new(reader.id()?);
            if previous.is_some_and(|p| p >= id) {
                return Err(DrillingError::Malformed {
                    reason: "orphan 정보가 id 오름차순이 아님",
                });
            }
            previous = Some(id);
            let orphan = DrillingOrphan::decode_from(&mut reader)?;
            let binding = set
                .bindings
                .get(&id)
                .ok_or(DrillingError::UnknownBinding { binding: id })?;
            orphan.check_against(id, binding)?;
            set.mark_orphan(id, orphan)?;
        }
        reader.expect_end()?;
        Ok(set)
    }
}
