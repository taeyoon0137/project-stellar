//! 읽기 전용 library snapshot (XV.5.1).
//!
//! library 프로젝트가 export한 ComponentDefinition·TokenSet index를 한 resolved node(LibraryId +
//! exact commit) 단위로 메모리에 고정합니다(아키텍처 30.1 "읽기 전용으로 로드", 30.3 "여러 버전
//! 동시 로드").
//!
//! - **resource key**: 모든 resource는 [`LibraryResourceKey`] = LibraryId + resolved commit +
//!   resource StableId로 식별합니다. 같은 library의 v1·v2가 같은 StableId를 export해도 commit이
//!   달라 key가 충돌하지 않습니다(버전별 격리, 자동 단일 버전 통합 금지).
//! - **형식 중립 export record**: ComponentDefinition(document crate)·TokenSet(bindings crate)은 이
//!   crate가 의존할 수 없는 crate에 있습니다(crate 의존 방향: dependencies → core-types만). library
//!   저장 데이터를 읽어 [`LibraryExports`]로 바꾸는 일은 [`LibraryExportSource`] 구현이 담당하고,
//!   이 crate는 그 결과를 검증해 snapshot으로 만듭니다(ADR-0027).
//! - **읽기 전용**: snapshot 필드는 비공개이고 변경 API가 없습니다. 검증을 통과한 결과만
//!   [`LibrarySnapshot::new`]로 만들 수 있습니다.
//! - **비신뢰 입력 상한**: export는 외부 저장소에서 옵니다. resource 수·이름 길이·fingerprint
//!   크기와 전체 합계(property·slot·외부 참조·byte)를 [`SnapshotLimits`]로 제한하고, 같은 library 안
//!   StableId 중복을 거부합니다. 상한은 [`LibraryExportSource`]에도 전달되어 공급자가 읽는 동안 멈출 수
//!   있습니다(읽기 중 메모리 상한은 공급자 책임, snapshot 생성은 같은 상한을 다시 검사).
//! - **cache 읽기**: [`load_cached_snapshot`]은 cache entry를 공유 read lock(XV.3.6)을 잡은 채
//!   디스크 bytes의 content hash를 다시 계산하고(XV.4.4), ProjectProbe·storage validator(XV.3.4)를 통과한
//!   entry에서만 export를 읽은 뒤 lock을 풉니다(ADR-0119 결정 1). snapshot은 cache 파일을 참조하지 않으므로 이후 entry
//!   정리(XV.8)와 무관합니다.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use stellar_core_types::ids::StableId;
use stellar_core_types::reference::{ComponentRef, TokenRef};

use crate::cache_entry::{EntryCorruption, LibraryEntryStore, MaterializeError, Sha256Digest};
use crate::content_hash::ContentHashText;
use crate::declaration::{CommitId, LibraryId, RepositoryUrl};
use crate::entry_validation::{
    validate_library_entry, LibraryEntryRejection, LibraryProjectValidator,
};
use crate::external_ref::ExternalResourceRef;
use crate::graph::DependencyNodeKey;
use crate::mirror::RepositoryKeyer;

/// library resource 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LibraryResourceKind {
    /// ComponentDefinition.
    Component,
    /// TokenSet.
    TokenSet,
    /// TokenDefinition.
    Token,
}

impl LibraryResourceKind {
    /// 종류 이름.
    pub fn as_str(self) -> &'static str {
        match self {
            LibraryResourceKind::Component => "component",
            LibraryResourceKind::TokenSet => "token-set",
            LibraryResourceKind::Token => "token",
        }
    }
}

/// library resource 전역 key: LibraryId + resolved commit + resource StableId.
///
/// 정렬은 LibraryId → commit → StableId 순입니다.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LibraryResourceKey {
    /// resolved library node(LibraryId + exact commit).
    pub node: DependencyNodeKey,
    /// library 안 resource StableId.
    pub resource: StableId,
}

impl LibraryResourceKey {
    /// key를 만듭니다.
    pub fn new(node: DependencyNodeKey, resource: StableId) -> LibraryResourceKey {
        LibraryResourceKey { node, resource }
    }

    /// library 식별자.
    pub fn library_id(&self) -> LibraryId {
        self.node.library_id
    }

    /// resolved commit.
    pub fn commit(&self) -> &CommitId {
        &self.node.commit
    }
}

impl fmt::Display for LibraryResourceKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", self.node, self.resource)
    }
}

/// producer가 정한 canonical encoding bytes. 이 crate는 같음 비교(diff, XV.7.2)에만 씁니다.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ExportFingerprint(Vec<u8>);

impl ExportFingerprint {
    /// bytes로 만듭니다(상한은 snapshot 검증에서 확인).
    pub fn new(bytes: Vec<u8>) -> ExportFingerprint {
        ExportFingerprint(bytes)
    }

    /// bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

/// component property 공개 여부.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExportVisibility {
    /// 사용 프로젝트 instance가 override할 수 있음.
    Public,
    /// library 내부 전용(override 불가).
    Private,
}

/// export된 component property 하나(ComponentProperty 요약).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedProperty {
    /// ComponentPropertyId의 StableId.
    pub id: StableId,
    /// 표시 이름(식별에 사용 금지).
    pub name: String,
    /// 선언 타입의 canonical 표기(같은 표기 = 같은 타입).
    pub type_signature: String,
    /// 공개 여부.
    pub visibility: ExportVisibility,
    /// default expression의 canonical encoding.
    pub default: ExportFingerprint,
}

/// export된 ComponentDefinition 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedComponent {
    /// component StableId.
    pub id: ComponentRef,
    /// 표시 이름(식별에 사용 금지).
    pub name: String,
    /// property(선언 순서).
    pub properties: Vec<ExportedProperty>,
    /// slot StableId(선언 순서).
    pub slots: Vec<StableId>,
    /// 정의가 참조하는 다른 library resource(이 library의 의존성, XV.5.4). 이 library의
    /// `stellar.yaml` 선언 이름 기준입니다.
    pub references: Vec<ExternalResourceRef>,
    /// 이 컴포넌트가 owner인 Component Context 선언(requirement·component provision·Slot 공개 목록과 그 항목이 가리키는
    /// key 선언)의 producer canonical bytes입니다(ADR-0165 결정 2). 선언이 없으면 빈 bytes입니다. 이 crate는 bytes를
    /// 해석하지 않고 같음 비교(diff)와 상한 검사에만 씁니다. 사용 프로젝트는 producer의 형식으로 다시 읽습니다.
    pub context: ExportFingerprint,
}

impl ExportedComponent {
    /// property를 StableId로 찾습니다.
    pub fn property(&self, id: StableId) -> Option<&ExportedProperty> {
        self.properties.iter().find(|p| p.id == id)
    }
}

/// export된 TokenDefinition 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedToken {
    /// token StableId.
    pub id: TokenRef,
    /// 표시 이름(한 set 안에서 유일).
    pub name: String,
    /// token 타입의 canonical 표기.
    pub type_signature: String,
    /// default expression의 canonical encoding.
    pub value: ExportFingerprint,
    /// default expression이 참조하는 다른 library token(이 library의 의존성, XV.5.4).
    pub references: Vec<ExternalResourceRef>,
}

/// export된 TokenSet 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedTokenSet {
    /// TokenSet StableId.
    pub id: StableId,
    /// token(검증 후 StableId 순).
    pub tokens: Vec<ExportedToken>,
}

/// library 프로젝트 export index(검증 전 원본).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LibraryExports {
    /// export된 ComponentDefinition.
    pub components: Vec<ExportedComponent>,
    /// export된 TokenSet.
    pub token_sets: Vec<ExportedTokenSet>,
}

/// snapshot 입력 상한.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotLimits {
    /// 최대 component 수.
    pub max_components: usize,
    /// component당 최대 property 수.
    pub max_properties_per_component: usize,
    /// component당 최대 slot 수.
    pub max_slots_per_component: usize,
    /// 최대 TokenSet 수.
    pub max_token_sets: usize,
    /// 모든 set을 합한 최대 token 수.
    pub max_tokens: usize,
    /// 이름 최대 byte 수.
    pub max_name_bytes: usize,
    /// 타입 표기 최대 byte 수.
    pub max_type_signature_bytes: usize,
    /// fingerprint 하나의 최대 byte 수.
    pub max_fingerprint_bytes: usize,
    /// resource 하나가 가진 외부 참조 최대 수.
    pub max_references_per_resource: usize,
    /// 모든 component를 합한 최대 property 수.
    pub max_total_properties: usize,
    /// 모든 component를 합한 최대 slot 수.
    pub max_total_slots: usize,
    /// 모든 component·token을 합한 최대 외부 참조 수.
    pub max_total_references: usize,
    /// 이름·타입 표기·fingerprint를 모두 합한 최대 byte 수.
    pub max_total_bytes: usize,
}

impl Default for SnapshotLimits {
    fn default() -> SnapshotLimits {
        SnapshotLimits {
            max_components: 100_000,
            max_properties_per_component: 4_096,
            max_slots_per_component: 4_096,
            max_token_sets: 10_000,
            max_tokens: 1_000_000,
            max_name_bytes: 1_024,
            max_type_signature_bytes: 256,
            max_fingerprint_bytes: 1024 * 1024,
            max_references_per_resource: 65_536,
            max_total_properties: 1_000_000,
            max_total_slots: 1_000_000,
            max_total_references: 1_000_000,
            max_total_bytes: 256 * 1024 * 1024,
        }
    }
}

/// export 전체 합계 상한 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportTotal {
    /// property 합계.
    Properties,
    /// slot 합계.
    Slots,
    /// 외부 참조 합계.
    References,
    /// 이름·타입 표기·fingerprint byte 합계.
    Bytes,
}

impl ExportTotal {
    /// 종류 이름.
    pub fn as_str(self) -> &'static str {
        match self {
            ExportTotal::Properties => "property",
            ExportTotal::Slots => "slot",
            ExportTotal::References => "외부 참조",
            ExportTotal::Bytes => "byte",
        }
    }
}

/// export 검증 실패. 이름·값 원문은 담지 않습니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotError {
    /// component 수 상한 초과.
    TooManyComponents {
        /// 상한.
        max: usize,
    },
    /// component의 property 수 상한 초과.
    TooManyProperties {
        /// component.
        component: StableId,
        /// 상한.
        max: usize,
    },
    /// component의 slot 수 상한 초과.
    TooManySlots {
        /// component.
        component: StableId,
        /// 상한.
        max: usize,
    },
    /// TokenSet 수 상한 초과.
    TooManyTokenSets {
        /// 상한.
        max: usize,
    },
    /// token 수 상한 초과.
    TooManyTokens {
        /// 상한.
        max: usize,
    },
    /// 같은 library 안에서 두 resource가 같은 StableId를 씀.
    DuplicateResource {
        /// 중복 StableId.
        id: StableId,
    },
    /// 한 component 안 property StableId 중복.
    DuplicateProperty {
        /// component.
        component: StableId,
        /// 중복 property.
        property: StableId,
    },
    /// 한 component 안 slot StableId 중복.
    DuplicateSlot {
        /// component.
        component: StableId,
        /// 중복 slot.
        slot: StableId,
    },
    /// 한 TokenSet 안 token 이름 중복.
    DuplicateTokenName {
        /// TokenSet.
        set: StableId,
        /// 뒤에 나온 token.
        token: StableId,
    },
    /// 이름이 상한을 넘음.
    NameTooLong {
        /// 대상 resource·property.
        id: StableId,
    },
    /// 타입 표기가 비었거나 상한을 넘거나 제어 문자를 포함함.
    InvalidTypeSignature {
        /// 대상 property·token.
        id: StableId,
    },
    /// fingerprint가 상한을 넘음.
    FingerprintTooLarge {
        /// 대상 property·token.
        id: StableId,
    },
    /// resource의 외부 참조 수가 상한을 넘음.
    TooManyReferences {
        /// 대상 component·token.
        id: StableId,
        /// 상한.
        max: usize,
    },
    /// export 전체 합계가 상한을 넘음.
    TotalLimitExceeded {
        /// 합계 종류.
        total: ExportTotal,
        /// 상한.
        max: usize,
    },
}

impl fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SnapshotError::TooManyComponents { max } => {
                write!(f, "component 수가 {max}개를 넘습니다")
            }
            SnapshotError::TooManyProperties { component, max } => {
                write!(
                    f,
                    "component {component}의 property 수가 {max}개를 넘습니다"
                )
            }
            SnapshotError::TooManySlots { component, max } => {
                write!(f, "component {component}의 slot 수가 {max}개를 넘습니다")
            }
            SnapshotError::TooManyTokenSets { max } => {
                write!(f, "TokenSet 수가 {max}개를 넘습니다")
            }
            SnapshotError::TooManyTokens { max } => write!(f, "token 수가 {max}개를 넘습니다"),
            SnapshotError::DuplicateResource { id } => {
                write!(f, "library 안에서 resource StableId {id}가 중복됩니다")
            }
            SnapshotError::DuplicateProperty {
                component,
                property,
            } => write!(
                f,
                "component {component}에서 property {property}가 중복됩니다"
            ),
            SnapshotError::DuplicateSlot { component, slot } => {
                write!(f, "component {component}에서 slot {slot}이 중복됩니다")
            }
            SnapshotError::DuplicateTokenName { set, token } => {
                write!(f, "TokenSet {set}에서 token {token}의 이름이 중복됩니다")
            }
            SnapshotError::NameTooLong { id } => write!(f, "{id}의 이름이 너무 깁니다"),
            SnapshotError::InvalidTypeSignature { id } => {
                write!(f, "{id}의 타입 표기가 잘못되었습니다")
            }
            SnapshotError::FingerprintTooLarge { id } => {
                write!(f, "{id}의 값 encoding이 너무 큽니다")
            }
            SnapshotError::TooManyReferences { id, max } => {
                write!(f, "{id}의 외부 참조 수가 {max}개를 넘습니다")
            }
            SnapshotError::TotalLimitExceeded { total, max } => {
                write!(f, "export 전체 {} 합계가 {max}를 넘습니다", total.as_str())
            }
        }
    }
}

impl std::error::Error for SnapshotError {}

/// resolved node 하나의 읽기 전용 export index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibrarySnapshot {
    node: DependencyNodeKey,
    content_hash: ContentHashText,
    components: BTreeMap<StableId, ExportedComponent>,
    token_sets: BTreeMap<StableId, ExportedTokenSet>,
    /// token → 소속 TokenSet.
    token_owner: BTreeMap<StableId, StableId>,
}

/// snapshot 안 component 하나와 전역 key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LibraryComponent<'a> {
    snapshot: &'a LibrarySnapshot,
    export: &'a ExportedComponent,
}

impl<'a> LibraryComponent<'a> {
    /// 전역 key.
    pub fn key(&self) -> LibraryResourceKey {
        self.snapshot.key_of(self.export.id.id())
    }

    /// export record.
    pub fn export(&self) -> &'a ExportedComponent {
        self.export
    }
}

/// snapshot 안 token 하나와 전역 key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LibraryToken<'a> {
    snapshot: &'a LibrarySnapshot,
    set: StableId,
    export: &'a ExportedToken,
}

impl<'a> LibraryToken<'a> {
    /// 전역 key.
    pub fn key(&self) -> LibraryResourceKey {
        self.snapshot.key_of(self.export.id.id())
    }

    /// 소속 TokenSet의 전역 key.
    pub fn set_key(&self) -> LibraryResourceKey {
        self.snapshot.key_of(self.set)
    }

    /// export record.
    pub fn export(&self) -> &'a ExportedToken {
        self.export
    }
}

fn check_name(name: &str, id: StableId, limits: &SnapshotLimits) -> Result<(), SnapshotError> {
    if name.len() > limits.max_name_bytes {
        return Err(SnapshotError::NameTooLong { id });
    }
    Ok(())
}

fn check_type(signature: &str, id: StableId, limits: &SnapshotLimits) -> Result<(), SnapshotError> {
    if signature.is_empty()
        || signature.len() > limits.max_type_signature_bytes
        || signature.chars().any(char::is_control)
    {
        return Err(SnapshotError::InvalidTypeSignature { id });
    }
    Ok(())
}

fn check_references(
    references: &[ExternalResourceRef],
    id: StableId,
    limits: &SnapshotLimits,
) -> Result<(), SnapshotError> {
    if references.len() > limits.max_references_per_resource {
        return Err(SnapshotError::TooManyReferences {
            id,
            max: limits.max_references_per_resource,
        });
    }
    Ok(())
}

fn check_fingerprint(
    value: &ExportFingerprint,
    id: StableId,
    limits: &SnapshotLimits,
) -> Result<(), SnapshotError> {
    if value.as_bytes().len() > limits.max_fingerprint_bytes {
        return Err(SnapshotError::FingerprintTooLarge { id });
    }
    Ok(())
}

/// export 전체 합계(property·slot·외부 참조·byte)를 resource별 검증 전에 확인합니다.
///
/// 개별 상한만으로는 component 수 × component당 property 수처럼 곱으로 커지는 입력을 막지 못합니다.
/// 덧셈 overflow도 초과로 봅니다.
fn check_totals(exports: &LibraryExports, limits: &SnapshotLimits) -> Result<(), SnapshotError> {
    fn add(sum: &mut usize, n: usize, total: ExportTotal, max: usize) -> Result<(), SnapshotError> {
        *sum = sum
            .checked_add(n)
            .filter(|v| *v <= max)
            .ok_or(SnapshotError::TotalLimitExceeded { total, max })?;
        Ok(())
    }
    let (mut properties, mut slots, mut references, mut bytes) = (0, 0, 0, 0);
    let max_bytes = limits.max_total_bytes;
    for component in &exports.components {
        add(
            &mut properties,
            component.properties.len(),
            ExportTotal::Properties,
            limits.max_total_properties,
        )?;
        add(
            &mut slots,
            component.slots.len(),
            ExportTotal::Slots,
            limits.max_total_slots,
        )?;
        add(
            &mut references,
            component.references.len(),
            ExportTotal::References,
            limits.max_total_references,
        )?;
        for n in [component.name.len(), component.context.as_bytes().len()] {
            add(&mut bytes, n, ExportTotal::Bytes, max_bytes)?;
        }
        for property in &component.properties {
            for n in [
                property.name.len(),
                property.type_signature.len(),
                property.default.as_bytes().len(),
            ] {
                add(&mut bytes, n, ExportTotal::Bytes, max_bytes)?;
            }
        }
    }
    for token in exports.token_sets.iter().flat_map(|set| &set.tokens) {
        add(
            &mut references,
            token.references.len(),
            ExportTotal::References,
            limits.max_total_references,
        )?;
        for n in [
            token.name.len(),
            token.type_signature.len(),
            token.value.as_bytes().len(),
        ] {
            add(&mut bytes, n, ExportTotal::Bytes, max_bytes)?;
        }
    }
    Ok(())
}

impl LibrarySnapshot {
    /// export index를 검증해 snapshot을 만듭니다.
    ///
    /// 거부: 상한(개별·전체 합계) 초과, 같은 library 안 resource(component·TokenSet·token) StableId 중복, component 안
    /// property·slot 중복, TokenSet 안 token 이름 중복, 잘못된 타입 표기. token은 set 안에서
    /// StableId 순으로 정렬합니다(property·slot은 선언 순서 유지).
    pub fn new(
        node: DependencyNodeKey,
        content_hash: ContentHashText,
        exports: LibraryExports,
        limits: &SnapshotLimits,
    ) -> Result<LibrarySnapshot, SnapshotError> {
        if exports.components.len() > limits.max_components {
            return Err(SnapshotError::TooManyComponents {
                max: limits.max_components,
            });
        }
        if exports.token_sets.len() > limits.max_token_sets {
            return Err(SnapshotError::TooManyTokenSets {
                max: limits.max_token_sets,
            });
        }
        exports
            .token_sets
            .iter()
            .try_fold(0usize, |acc, set| acc.checked_add(set.tokens.len()))
            .filter(|n| *n <= limits.max_tokens)
            .ok_or(SnapshotError::TooManyTokens {
                max: limits.max_tokens,
            })?;
        check_totals(&exports, limits)?;

        let mut seen: BTreeSet<StableId> = BTreeSet::new();
        let mut claim = |id: StableId| {
            if seen.insert(id) {
                Ok(())
            } else {
                Err(SnapshotError::DuplicateResource { id })
            }
        };

        let mut components = BTreeMap::new();
        for component in exports.components {
            let id = component.id.id();
            claim(id)?;
            check_name(&component.name, id, limits)?;
            if component.properties.len() > limits.max_properties_per_component {
                return Err(SnapshotError::TooManyProperties {
                    component: id,
                    max: limits.max_properties_per_component,
                });
            }
            check_references(&component.references, id, limits)?;
            check_fingerprint(&component.context, id, limits)?;
            if component.slots.len() > limits.max_slots_per_component {
                return Err(SnapshotError::TooManySlots {
                    component: id,
                    max: limits.max_slots_per_component,
                });
            }
            let mut properties = BTreeSet::new();
            for property in &component.properties {
                if !properties.insert(property.id) {
                    return Err(SnapshotError::DuplicateProperty {
                        component: id,
                        property: property.id,
                    });
                }
                check_name(&property.name, property.id, limits)?;
                check_type(&property.type_signature, property.id, limits)?;
                check_fingerprint(&property.default, property.id, limits)?;
            }
            let mut slots = BTreeSet::new();
            for slot in &component.slots {
                if !slots.insert(*slot) {
                    return Err(SnapshotError::DuplicateSlot {
                        component: id,
                        slot: *slot,
                    });
                }
            }
            components.insert(id, component);
        }

        let mut token_sets = BTreeMap::new();
        let mut token_owner = BTreeMap::new();
        for mut set in exports.token_sets {
            claim(set.id)?;
            {
                let mut names: BTreeSet<&str> = BTreeSet::new();
                for token in &set.tokens {
                    let id = token.id.id();
                    claim(id)?;
                    check_name(&token.name, id, limits)?;
                    check_type(&token.type_signature, id, limits)?;
                    check_fingerprint(&token.value, id, limits)?;
                    check_references(&token.references, id, limits)?;
                    if !names.insert(token.name.as_str()) {
                        return Err(SnapshotError::DuplicateTokenName {
                            set: set.id,
                            token: id,
                        });
                    }
                    token_owner.insert(id, set.id);
                }
            }
            set.tokens.sort_by_key(|t| t.id);
            token_sets.insert(set.id, set);
        }

        Ok(LibrarySnapshot {
            node,
            content_hash,
            components,
            token_sets,
            token_owner,
        })
    }

    /// resolved node(LibraryId + commit).
    pub fn node(&self) -> &DependencyNodeKey {
        &self.node
    }

    /// library 식별자.
    pub fn library_id(&self) -> LibraryId {
        self.node.library_id
    }

    /// resolved commit.
    pub fn commit(&self) -> &CommitId {
        &self.node.commit
    }

    /// 읽은 cache entry content hash.
    pub fn content_hash(&self) -> &ContentHashText {
        &self.content_hash
    }

    /// 이 snapshot 안 StableId의 전역 key.
    pub fn key_of(&self, resource: StableId) -> LibraryResourceKey {
        LibraryResourceKey::new(self.node.clone(), resource)
    }

    /// StableId의 resource 종류(없으면 `None`).
    pub fn kind_of(&self, resource: StableId) -> Option<LibraryResourceKind> {
        if self.components.contains_key(&resource) {
            Some(LibraryResourceKind::Component)
        } else if self.token_sets.contains_key(&resource) {
            Some(LibraryResourceKind::TokenSet)
        } else if self.token_owner.contains_key(&resource) {
            Some(LibraryResourceKind::Token)
        } else {
            None
        }
    }

    /// component를 찾습니다.
    pub fn component(&self, id: ComponentRef) -> Option<LibraryComponent<'_>> {
        self.components
            .get(&id.id())
            .map(|export| LibraryComponent {
                snapshot: self,
                export,
            })
    }

    /// 모든 component(StableId 순).
    pub fn components(&self) -> impl Iterator<Item = LibraryComponent<'_>> {
        self.components
            .values()
            .map(move |export| LibraryComponent {
                snapshot: self,
                export,
            })
    }

    /// TokenSet을 찾습니다.
    pub fn token_set(&self, id: StableId) -> Option<&ExportedTokenSet> {
        self.token_sets.get(&id)
    }

    /// 모든 TokenSet(StableId 순).
    pub fn token_sets(&self) -> impl Iterator<Item = &ExportedTokenSet> {
        self.token_sets.values()
    }

    /// token을 찾습니다.
    pub fn token(&self, id: TokenRef) -> Option<LibraryToken<'_>> {
        let set = *self.token_owner.get(&id.id())?;
        let tokens = &self.token_sets.get(&set)?.tokens;
        let index = tokens.binary_search_by_key(&id, |t| t.id).ok()?;
        Some(LibraryToken {
            snapshot: self,
            set,
            export: &tokens[index],
        })
    }

    /// 모든 token(StableId 순).
    pub fn tokens(&self) -> impl Iterator<Item = LibraryToken<'_>> {
        self.token_owner
            .keys()
            .filter_map(move |id| self.token(TokenRef::new(*id)))
    }

    /// 모든 resource key(component·TokenSet·token, key 순).
    pub fn resource_keys(&self) -> Vec<LibraryResourceKey> {
        let mut ids: Vec<StableId> = self
            .components
            .keys()
            .chain(self.token_sets.keys())
            .chain(self.token_owner.keys())
            .copied()
            .collect();
        ids.sort();
        ids.into_iter().map(|id| self.key_of(id)).collect()
    }
}

/// export index 읽기 실패. 경로·원문은 담지 않습니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportReadFailure {
    /// export 저장 데이터가 손상됨.
    Corrupt,
    /// 지원하지 않는 library 저장 schema.
    UnsupportedSchema,
    /// 읽는 동안 [`SnapshotLimits`]를 넘어 읽기를 멈춤.
    LimitExceeded,
    /// entry가 ProjectProbe·storage validator를 통과하지 못해 export를 읽지 않음(일반 Git 저장소·손상 library,
    /// XV.3.4).
    InvalidLibrary(LibraryEntryRejection),
    /// 읽기 실패.
    Io {
        /// io 오류 종류.
        kind: std::io::ErrorKind,
    },
}

impl fmt::Display for ExportReadFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExportReadFailure::Corrupt => f.write_str("library export 데이터가 손상되었습니다"),
            ExportReadFailure::UnsupportedSchema => {
                f.write_str("지원하지 않는 library 저장 schema입니다")
            }
            ExportReadFailure::LimitExceeded => {
                f.write_str("library export가 상한을 넘어 읽기를 멈췄습니다")
            }
            ExportReadFailure::InvalidLibrary(e) => write!(f, "{e}"),
            ExportReadFailure::Io { kind } => write!(f, "library export 읽기 실패: {kind:?}"),
        }
    }
}

impl std::error::Error for ExportReadFailure {}

/// 읽기 전용 library project root에서 export index를 읽는 공급자.
///
/// 운영 구현은 storage generation loader와 document·bindings codec을 쓰는 쪽(project 통합)이
/// 제공합니다. 구현은 `root` 아래를 쓰지 않아야 합니다(cache entry는 읽기 전용).
///
/// export는 비신뢰 입력이므로 구현은 `limits`를 **읽는 동안** 적용해야 합니다. 개수·크기·합계 상한을
/// 넘는 순간 더 읽거나 할당하지 말고 [`ExportReadFailure::LimitExceeded`]를 돌려줍니다. snapshot
/// 생성([`LibrarySnapshot::new`])은 같은 상한을 다시 검사하지만, 그 검사는 이미 메모리에 올라온 결과에만
/// 적용되므로 읽기 중 메모리·CPU 상한은 구현의 책임입니다.
pub trait LibraryExportSource {
    /// `root`의 library 프로젝트(`library`)에서 `limits` 안의 export index를 읽습니다.
    fn read_exports(
        &mut self,
        root: &Path,
        library: LibraryId,
        limits: &SnapshotLimits,
    ) -> Result<LibraryExports, ExportReadFailure>;
}

/// cache snapshot 읽기 요청.
#[derive(Debug, Clone, Copy)]
pub struct SnapshotRequest<'a> {
    /// node를 선언한 repository.
    pub repository: &'a RepositoryUrl,
    /// 읽을 node.
    pub node: &'a DependencyNodeKey,
    /// 기대 content hash(lock entry 값). 있으면 cache index 값과 같아야 합니다.
    pub expected_content_hash: Option<&'a ContentHashText>,
}

/// cache snapshot 읽기 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotLoadError {
    /// cache에 entry가 없음(미 materialize·offline·정리됨).
    MissingEntry,
    /// cache entry content hash가 기대 값과 다름(손상, 다른 commit 자동 선택 금지).
    ContentHashMismatch {
        /// 기대 값.
        expected: ContentHashText,
        /// cache index 값.
        found: ContentHashText,
    },
    /// cache index·lock 실패.
    Cache(MaterializeError),
    /// 디스크 entry bytes가 entry 주소(content hash)와 다름(손상, XV.4.4). 다른 commit을 고르지 않습니다.
    Corrupted(EntryCorruption),
    /// entry가 ProjectProbe·storage validator를 통과하지 못함(일반 Git 저장소·손상 library, XV.3.4).
    Rejected(LibraryEntryRejection),
    /// export 읽기 실패.
    Export(ExportReadFailure),
    /// export 검증 실패.
    Invalid(SnapshotError),
}

impl fmt::Display for SnapshotLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SnapshotLoadError::MissingEntry => f.write_str("cache에 library entry가 없습니다"),
            SnapshotLoadError::ContentHashMismatch { expected, found } => write!(
                f,
                "cache entry content hash {found}가 기대 값 {expected}와 다릅니다"
            ),
            SnapshotLoadError::Cache(e) => write!(f, "library cache 오류: {e}"),
            SnapshotLoadError::Corrupted(EntryCorruption::ContentMismatch { found }) => write!(
                f,
                "cache entry 내용이 손상되었습니다(다시 계산한 content hash {found})"
            ),
            SnapshotLoadError::Corrupted(EntryCorruption::UnexpectedEntry) => {
                f.write_str("cache entry에 예상하지 않은 항목이 있습니다(손상)")
            }
            SnapshotLoadError::Corrupted(EntryCorruption::Io { kind }) => {
                write!(f, "cache entry를 읽지 못했습니다: {kind:?}")
            }
            SnapshotLoadError::Rejected(e) => write!(f, "{e}"),
            SnapshotLoadError::Export(e) => write!(f, "{e}"),
            SnapshotLoadError::Invalid(e) => write!(f, "library export 검증 실패: {e}"),
        }
    }
}

impl std::error::Error for SnapshotLoadError {}

/// materialize된 cache entry에서 snapshot을 읽습니다.
///
/// entry 공유 read lock을 잡은 동안 아래 순서로 검사하고, 모두 통과한 entry에서만 export를 읽습니다. snapshot을
/// 만든 뒤 lock을 풉니다. Git·network를 쓰지 않습니다(offline에서도 cache만 있으면 동작).
///
/// 1. 기대 content hash(lock 값)와 entry 주소가 다르면 [`SnapshotLoadError::ContentHashMismatch`].
/// 2. 디스크 bytes에서 다시 계산한 content hash가 entry 주소와 다르면 [`SnapshotLoadError::Corrupted`](XV.4.4).
/// 3. ProjectProbe → library id → storage validator([`validate_library_entry`], XV.3.4)가 거부하면
///    [`SnapshotLoadError::Rejected`].
///
/// 어느 실패에서도 다른 commit의 entry를 찾지 않습니다(ADR-0119 결정 1).
pub fn load_cached_snapshot<H: Sha256Digest, K: RepositoryKeyer>(
    store: &LibraryEntryStore<H, K>,
    request: SnapshotRequest<'_>,
    validator: &mut dyn LibraryProjectValidator,
    source: &mut dyn LibraryExportSource,
    limits: &SnapshotLimits,
    now_unix_ms: u64,
) -> Result<LibrarySnapshot, SnapshotLoadError> {
    let opened = store
        .open_entry(request.repository, &request.node.commit, now_unix_ms)
        .map_err(SnapshotLoadError::Cache)?
        .ok_or(SnapshotLoadError::MissingEntry)?;
    if let Some(expected) = request.expected_content_hash {
        if expected != opened.content_hash() {
            return Err(SnapshotLoadError::ContentHashMismatch {
                expected: expected.clone(),
                found: opened.content_hash().clone(),
            });
        }
    }
    store
        .verify_entry_bytes(&opened)
        .map_err(SnapshotLoadError::Corrupted)?;
    validate_library_entry(opened.dir(), request.node.library_id, validator)
        .map_err(SnapshotLoadError::Rejected)?;
    let exports = source
        .read_exports(opened.dir(), request.node.library_id, limits)
        .map_err(SnapshotLoadError::Export)?;
    let snapshot = LibrarySnapshot::new(
        request.node.clone(),
        opened.content_hash().clone(),
        exports,
        limits,
    )
    .map_err(SnapshotLoadError::Invalid)?;
    drop(opened);
    Ok(snapshot)
}
