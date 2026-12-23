//! 한 View를 여러 Target Profile에 대해 동시에 검사하는 capability validator (IX.10.8).
//!
//! 입력은 문서 계층에 의존하지 않는 지역 모델입니다.
//!
//! - [`ViewModel`]: node 목록(문서 순서, parent·element 종류·semantic contract)과 공통값·profile override.
//! - [`PropertyCapabilityMap`]: PropertyPath가 어떤 [`CapabilityPropertyId`]에 해당하는지 알려 주는 trait(문서 계층 구현).
//!
//! profile마다 pin한 registry release로 해석하고(IX.10.4), 공통값 + profile override + variant 층을 적용한 값
//! (IX.10.7)에서 사용 중인 element·contract·속성을 찾아 상태별 진단([`CapabilityFinding`])을 만듭니다. profile에서 제외한
//! node와 그 하위 node는 검사하지 않습니다. 같은 node에서 같은 속성 capability를 여러 path가 쓰면 path 오름차순 첫
//! path로 한 번만 보고합니다.
//!
//! | 상태 | 진단 code | 심각도 |
//! |---|---|---|
//! | Native | `Native`(1) | Note(코드 생성 입력용 기록) |
//! | Approximated | `Approximated`(2) | Info |
//! | Unsupported | `Unsupported`(3) | Error |
//! | Deprecated | `Deprecated`(4) | Warning |
//! | 미등록 | `NotRegistered`(5) | Error |
//!
//! profile이 pin한 release를 앱이 모르면 그 profile은 검사하지 않고 [`ProfileOutcome::RegistryUnavailable`]로 보고합니다.
//! 프로젝트에 없는 profile의 override는 [`MultiProfileReport::unknown_override_profiles`]로 보고합니다. 결과 순서는 입력
//! profile 순서 → node 문서 순서 → (element, contract 번호순, 속성 path순)으로 결정론적입니다.

use std::collections::{BTreeMap, BTreeSet};

use stellar_core_types::ids::StableId;
use stellar_core_types::property::PropertyPath;

use crate::capability::{
    CapabilityPropertyId, CapabilityStatus, CapabilitySubject, ContractCode, ElementKind,
};
use crate::manifest::ProjectTargetProfiles;
use crate::overrides::{resolve_for_profile, CommonValues, ProfileOverrideSet, VariantLayer};
use crate::profile::TargetProfileId;
use crate::registry::{ProfileRegistryVersion, RegistryCatalog, ResolveError};
use crate::spec::TargetProfile;

/// View의 node 하나.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ViewNode {
    /// node.
    pub id: StableId,
    /// 부모(root면 `None`).
    pub parent: Option<StableId>,
    /// element 종류.
    pub element: ElementKind,
    /// 붙은 semantic contract.
    pub contracts: Vec<ContractCode>,
}

/// 검사할 View.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ViewModel {
    /// node(문서 순서).
    pub nodes: Vec<ViewNode>,
    /// 공통값.
    pub common: CommonValues,
    /// profile별 override.
    pub overrides: ProfileOverrideSet,
}

/// PropertyPath → capability 속성 대응(문서 계층 구현).
pub trait PropertyCapabilityMap {
    /// path가 capability 검사 대상 속성이면 그 id.
    fn capability_of(&self, path: &PropertyPath) -> Option<CapabilityPropertyId>;
}

/// 진단 code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum CapabilityDiagnosticCode {
    /// Native.
    Native = 1,
    /// Approximated.
    Approximated = 2,
    /// Unsupported.
    Unsupported = 3,
    /// Deprecated.
    Deprecated = 4,
    /// registry에 없는 subject.
    NotRegistered = 5,
}

/// 진단 심각도.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    /// 기록(문제 아님).
    Note,
    /// 정보.
    Info,
    /// 경고.
    Warning,
    /// 오류.
    Error,
}

impl CapabilityDiagnosticCode {
    /// 상태(미등록은 `None`)의 진단 code.
    pub const fn for_status(status: Option<CapabilityStatus>) -> CapabilityDiagnosticCode {
        match status {
            Some(CapabilityStatus::Native) => CapabilityDiagnosticCode::Native,
            Some(CapabilityStatus::Approximated) => CapabilityDiagnosticCode::Approximated,
            Some(CapabilityStatus::Unsupported) => CapabilityDiagnosticCode::Unsupported,
            Some(CapabilityStatus::Deprecated) => CapabilityDiagnosticCode::Deprecated,
            None => CapabilityDiagnosticCode::NotRegistered,
        }
    }

    /// 심각도.
    pub const fn severity(self) -> Severity {
        match self {
            CapabilityDiagnosticCode::Native => Severity::Note,
            CapabilityDiagnosticCode::Approximated => Severity::Info,
            CapabilityDiagnosticCode::Deprecated => Severity::Warning,
            CapabilityDiagnosticCode::Unsupported | CapabilityDiagnosticCode::NotRegistered => {
                Severity::Error
            }
        }
    }
}

/// 사용 하나의 capability 진단.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CapabilityFinding {
    /// node.
    pub node: StableId,
    /// 대상.
    pub subject: CapabilitySubject,
    /// 속성이면 그 path.
    pub path: Option<PropertyPath>,
    /// 상태(미등록이면 `None`).
    pub status: Option<CapabilityStatus>,
    /// 진단 code.
    pub code: CapabilityDiagnosticCode,
    /// Deprecated의 대체 subject.
    pub replacement: Option<CapabilitySubject>,
}

/// profile 하나의 검사 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileOutcome {
    /// 검사함.
    Validated {
        /// 사용한 registry release(= pin).
        registry_version: ProfileRegistryVersion,
        /// 진단(결정론적 순서).
        findings: Vec<CapabilityFinding>,
    },
    /// pin한 release를 앱이 몰라 검사하지 않음.
    RegistryUnavailable {
        /// pin.
        pinned: ProfileRegistryVersion,
        /// 앱 최신 release.
        latest: ProfileRegistryVersion,
    },
}

/// profile 하나의 보고.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileReport {
    /// profile.
    pub profile: TargetProfileId,
    /// 결과.
    pub outcome: ProfileOutcome,
}

impl ProfileReport {
    /// 진단(검사하지 않았으면 빈 slice).
    pub fn findings(&self) -> &[CapabilityFinding] {
        match &self.outcome {
            ProfileOutcome::Validated { findings, .. } => findings,
            ProfileOutcome::RegistryUnavailable { .. } => &[],
        }
    }

    /// code별 개수.
    pub fn count(&self, code: CapabilityDiagnosticCode) -> usize {
        self.findings().iter().filter(|f| f.code == code).count()
    }

    /// Note가 아닌 진단(문제 목록).
    pub fn problems(&self) -> impl Iterator<Item = &CapabilityFinding> {
        self.findings()
            .iter()
            .filter(|f| f.code.severity() != Severity::Note)
    }
}

/// 여러 profile 검사 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiProfileReport {
    /// profile별 보고(입력 순서).
    pub profiles: Vec<ProfileReport>,
    /// 프로젝트에 없는 profile의 override.
    pub unknown_override_profiles: Vec<TargetProfileId>,
}

impl MultiProfileReport {
    /// profile의 보고.
    pub fn profile(&self, id: &TargetProfileId) -> Option<&ProfileReport> {
        self.profiles.iter().find(|r| &r.profile == id)
    }

    /// Error 심각도 진단이나 검사하지 못한 profile이 있는지.
    pub fn has_errors(&self) -> bool {
        self.profiles.iter().any(|report| match &report.outcome {
            ProfileOutcome::RegistryUnavailable { .. } => true,
            ProfileOutcome::Validated { findings, .. } => findings
                .iter()
                .any(|f| f.code.severity() == Severity::Error),
        })
    }
}

/// 프로젝트의 모든 profile에 대해 View를 동시에 검사합니다.
pub fn validate_view(
    view: &ViewModel,
    map: &dyn PropertyCapabilityMap,
    section: &ProjectTargetProfiles,
    catalog: &RegistryCatalog,
    variants: &VariantLayer,
) -> MultiProfileReport {
    let mut report = validate_profiles(view, map, section.profiles(), catalog, variants);
    report.unknown_override_profiles = view.overrides.unknown_profiles(section);
    report
}

/// 주어진 profile 목록(입력 순서)에 대해 View를 검사합니다.
pub fn validate_profiles(
    view: &ViewModel,
    map: &dyn PropertyCapabilityMap,
    profiles: &[TargetProfile],
    catalog: &RegistryCatalog,
    variants: &VariantLayer,
) -> MultiProfileReport {
    let reports = profiles
        .iter()
        .map(|profile| ProfileReport {
            profile: profile.id.clone(),
            outcome: validate_one(view, map, profile, catalog, variants),
        })
        .collect();
    MultiProfileReport {
        profiles: reports,
        unknown_override_profiles: Vec::new(),
    }
}

/// profile 하나에서 사용 중인 capability subject.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CapabilityUsage {
    /// node.
    pub node: StableId,
    /// 대상.
    pub subject: CapabilitySubject,
    /// 속성이면 그 path.
    pub path: Option<PropertyPath>,
}

/// profile 하나에서 View가 사용하는 element·contract·속성 capability를 결정론적 순서로 모읍니다(모듈 문서 규칙).
///
/// registry와 무관하므로 upgrade plan(IX.10.9)이 old/new release 비교에 같은 사용 목록을 씁니다.
pub fn collect_usages(
    view: &ViewModel,
    map: &dyn PropertyCapabilityMap,
    profile: &TargetProfile,
    variants: &VariantLayer,
) -> Vec<CapabilityUsage> {
    let parents: BTreeMap<StableId, Option<StableId>> =
        view.nodes.iter().map(|n| (n.id, n.parent)).collect();
    let values = resolve_for_profile(&view.common, &view.overrides, profile, variants);
    let parent_of = |id: StableId| parents.get(&id).copied().flatten();
    let excluded = values.excluded_among(view.nodes.iter().map(|n| n.id), parent_of);
    let included: BTreeSet<StableId> = view
        .nodes
        .iter()
        .map(|n| n.id)
        .filter(|id| !excluded.contains(id))
        .collect();

    // node별 속성 사용(path 오름차순 첫 path, capability 중복 제거).
    let mut properties: BTreeMap<StableId, Vec<(CapabilityPropertyId, PropertyPath)>> =
        BTreeMap::new();
    for path in values.values.keys() {
        let node = path.root();
        if !included.contains(&node) {
            continue;
        }
        let Some(id) = map.capability_of(path) else {
            continue;
        };
        let used = properties.entry(node).or_default();
        if !used.iter().any(|(existing, _)| *existing == id) {
            used.push((id, path.clone()));
        }
    }

    let mut usages = Vec::new();
    for node in view.nodes.iter().filter(|n| included.contains(&n.id)) {
        usages.push(CapabilityUsage {
            node: node.id,
            subject: CapabilitySubject::Element(node.element),
            path: None,
        });
        let mut contracts = node.contracts.clone();
        contracts.sort();
        contracts.dedup();
        for code in contracts {
            usages.push(CapabilityUsage {
                node: node.id,
                subject: CapabilitySubject::Contract(code),
                path: None,
            });
        }
        if let Some(used) = properties.get(&node.id) {
            for (id, path) in used {
                usages.push(CapabilityUsage {
                    node: node.id,
                    subject: CapabilitySubject::Property(*id),
                    path: Some(path.clone()),
                });
            }
        }
    }
    usages
}

fn validate_one(
    view: &ViewModel,
    map: &dyn PropertyCapabilityMap,
    profile: &TargetProfile,
    catalog: &RegistryCatalog,
    variants: &VariantLayer,
) -> ProfileOutcome {
    let resolved = match catalog.resolve(profile) {
        Ok(resolved) => resolved,
        Err(ResolveError::RegistryVersionUnavailable { pinned, latest, .. }) => {
            return ProfileOutcome::RegistryUnavailable { pinned, latest };
        }
    };
    let table = resolved.registry().capabilities();
    let findings = collect_usages(view, map, profile, variants)
        .into_iter()
        .map(|usage| {
            let status = table.status(profile, usage.subject);
            let replacement = match status {
                Some(CapabilityStatus::Deprecated) => {
                    table.rule(usage.subject).and_then(|r| r.replacement)
                }
                _ => None,
            };
            CapabilityFinding {
                node: usage.node,
                subject: usage.subject,
                path: usage.path,
                status,
                code: CapabilityDiagnosticCode::for_status(status),
                replacement,
            }
        })
        .collect();
    ProfileOutcome::Validated {
        registry_version: resolved.registry().version(),
        findings,
    }
}
