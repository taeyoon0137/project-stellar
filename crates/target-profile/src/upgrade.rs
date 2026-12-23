//! profile upgrade plan: old/new capability registry의 semantic diff와 영향받는 node·속성 (IX.10.9).
//!
//! [`plan_profile_upgrade`]는 profile 하나의 registry pin을 `from`(현재 pin)에서 `to`로 올릴 때의 영향을 미리 계산합니다.
//! 프로젝트는 읽기 전용 [`ProjectSnapshot`]으로만 받으므로 plan 계산은 문서 revision·매니페스트·View를 바꿀 수 없습니다.
//! 적용은 사용자가 plan을 승인한 뒤 IX.10.10이 합니다.
//!
//! **semantic diff**([`diff_registries`])는 이 profile에서 실제로 의미가 바뀌는 항목만 담습니다(subject 오름차순).
//!
//! | 종류 | code | 조건 |
//! |---|---|---|
//! | [`CapabilityChangeKind::AddCapability`] | 1 | new release에만 subject가 있음 |
//! | [`CapabilityChangeKind::RemoveCapability`] | 2 | old release에만 subject가 있음 |
//! | [`CapabilityChangeKind::ChangeStatus`] | 5 | 두 release에 있고 이 profile의 상태 또는 Deprecated 대체 subject가 다름 |
//!
//! code는 XIV.3.2 `SemanticChangeKind`의 AddObject(1)·RemoveObject(2)·SetProperty(5)와 같은 번호입니다(crate graph상
//! semantic-diff crate를 쓸 수 없어 지역 enum으로 둠). 다른 profile에만 영향이 있는 규칙 변경은 이 profile의 diff에 넣지
//! 않습니다.
//!
//! **영향받는 사용**([`AffectedUsage`])은 프로젝트 모든 View에서 이 profile이 쓰는 capability(IX.10.8
//! [`collect_usages`]) 중 diff에 있는 subject입니다(View 순서 → 사용 순서).

use std::collections::BTreeMap;
use std::fmt;

use stellar_core_types::revision::DocumentRevision;

use crate::capability::{CapabilityStatus, CapabilitySubject, CapabilityTable};
use crate::manifest::ProjectTargetProfiles;
use crate::overrides::VariantLayer;
use crate::profile::TargetProfileId;
use crate::registry::{ProfileRegistryVersion, RegistryCatalog};
use crate::spec::TargetProfile;
use crate::validate::{collect_usages, CapabilityUsage, PropertyCapabilityMap, ViewModel};

/// plan 계산이 읽는 프로젝트(읽기 전용).
pub trait ProjectSnapshot {
    /// 현재 문서 revision.
    fn revision(&self) -> DocumentRevision;
    /// 매니페스트 Target Profile 절.
    fn target_profiles(&self) -> &ProjectTargetProfiles;
    /// 프로젝트의 View(결정론적 순서).
    fn views(&self) -> &[ViewModel];
}

/// registry 변경 종류(XIV.3.2 code와 같은 번호).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum CapabilityChangeKind {
    /// subject 추가(AddObject).
    AddCapability = 1,
    /// subject 삭제(RemoveObject).
    RemoveCapability = 2,
    /// 상태·대체 subject 변경(SetProperty).
    ChangeStatus = 5,
}

impl CapabilityChangeKind {
    /// 안정 numeric code.
    pub const fn code(self) -> u8 {
        self as u8
    }
}

/// 이 profile에서의 registry 변경 하나.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CapabilityChange {
    /// 종류.
    pub kind: CapabilityChangeKind,
    /// 대상.
    pub subject: CapabilitySubject,
    /// old release의 상태(없으면 `None`).
    pub old_status: Option<CapabilityStatus>,
    /// new release의 상태(없으면 `None`).
    pub new_status: Option<CapabilityStatus>,
    /// new release에서 Deprecated일 때 대체 subject.
    pub new_replacement: Option<CapabilitySubject>,
}

/// 영향받는 사용 하나.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AffectedUsage {
    /// View index([`ProjectSnapshot::views`] 순서).
    pub view: usize,
    /// 사용(node·subject·path).
    pub usage: CapabilityUsage,
    /// 변경 종류.
    pub change: CapabilityChangeKind,
    /// old 상태.
    pub old_status: Option<CapabilityStatus>,
    /// new 상태.
    pub new_status: Option<CapabilityStatus>,
}

/// profile upgrade plan(미리보기).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpgradePlan {
    /// profile.
    pub profile: TargetProfileId,
    /// 현재 pin.
    pub from: ProfileRegistryVersion,
    /// 목표 release.
    pub to: ProfileRegistryVersion,
    /// plan을 계산한 문서 revision(적용 시 stale 검사).
    pub base_revision: DocumentRevision,
    /// plan을 계산한 매니페스트 절(적용 시 stale 검사).
    pub base_section: ProjectTargetProfiles,
    /// 이 profile의 registry semantic diff.
    pub registry_changes: Vec<CapabilityChange>,
    /// 영향받는 node·속성.
    pub affected: Vec<AffectedUsage>,
}

impl UpgradePlan {
    /// pin을 `to`로 바꾼 매니페스트 절(기준 절 기준, 다른 profile·기본 profile 보존).
    pub fn upgraded_section(&self) -> ProjectTargetProfiles {
        let mut section = self.base_section.clone();
        if let Some(profile) = section.get(&self.profile).cloned() {
            let mut upgraded = profile;
            upgraded.registry_version = self.to;
            section.replace_profile(upgraded);
        }
        section
    }
}

/// plan 계산 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpgradePlanError {
    /// 프로젝트에 없는 profile.
    UnknownProfile(TargetProfileId),
    /// 목표가 현재 pin보다 새 release가 아님.
    NotAnUpgrade {
        /// 현재 pin.
        pinned: ProfileRegistryVersion,
        /// 목표.
        target: ProfileRegistryVersion,
    },
    /// 앱에 없는 release(현재 pin 또는 목표).
    ReleaseUnavailable(ProfileRegistryVersion),
}

impl fmt::Display for UpgradePlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UpgradePlanError::UnknownProfile(id) => write!(f, "프로젝트에 없는 profile: {id}"),
            UpgradePlanError::NotAnUpgrade { pinned, target } => write!(
                f,
                "목표 registry 버전 {target}이 현재 pin {pinned}보다 새 버전이 아닙니다"
            ),
            UpgradePlanError::ReleaseUnavailable(version) => {
                write!(f, "앱에 registry 버전 {version}이 없습니다")
            }
        }
    }
}

impl std::error::Error for UpgradePlanError {}

/// 이 profile에서 old → new release의 semantic diff(subject 오름차순, 모듈 문서 표).
pub fn diff_registries(
    old: &CapabilityTable,
    new: &CapabilityTable,
    profile: &TargetProfile,
) -> Vec<CapabilityChange> {
    let replacement = |table: &CapabilityTable, subject| match table.status(profile, subject) {
        Some(CapabilityStatus::Deprecated) => table.rule(subject).and_then(|r| r.replacement),
        _ => None,
    };
    let (old_rules, new_rules) = (old.rules(), new.rules());
    let (mut i, mut j) = (0usize, 0usize);
    let mut changes = Vec::new();
    while i < old_rules.len() || j < new_rules.len() {
        let old_subject = old_rules.get(i).map(|r| r.subject);
        let new_subject = new_rules.get(j).map(|r| r.subject);
        let (subject, kind) = match (old_subject, new_subject) {
            (Some(a), Some(b)) if a == b => {
                i += 1;
                j += 1;
                (a, CapabilityChangeKind::ChangeStatus)
            }
            (Some(a), Some(b)) if a < b => {
                i += 1;
                (a, CapabilityChangeKind::RemoveCapability)
            }
            (Some(a), None) => {
                i += 1;
                (a, CapabilityChangeKind::RemoveCapability)
            }
            (_, Some(b)) => {
                j += 1;
                (b, CapabilityChangeKind::AddCapability)
            }
            (None, None) => break,
        };
        let old_status = old.status(profile, subject);
        let new_status = new.status(profile, subject);
        let new_replacement = replacement(new, subject);
        if kind == CapabilityChangeKind::ChangeStatus
            && old_status == new_status
            && replacement(old, subject) == new_replacement
        {
            continue;
        }
        changes.push(CapabilityChange {
            kind,
            subject,
            old_status,
            new_status,
            new_replacement,
        });
    }
    changes
}

/// profile 하나의 upgrade plan을 계산합니다. 프로젝트는 읽기만 합니다.
pub fn plan_profile_upgrade(
    project: &dyn ProjectSnapshot,
    map: &dyn PropertyCapabilityMap,
    catalog: &RegistryCatalog,
    profile_id: &TargetProfileId,
    target: ProfileRegistryVersion,
    variants: &VariantLayer,
) -> Result<UpgradePlan, UpgradePlanError> {
    let section = project.target_profiles();
    let profile = section
        .get(profile_id)
        .ok_or_else(|| UpgradePlanError::UnknownProfile(profile_id.clone()))?;
    let pinned = profile.registry_version;
    if target <= pinned {
        return Err(UpgradePlanError::NotAnUpgrade { pinned, target });
    }
    let old = catalog
        .get(pinned)
        .ok_or(UpgradePlanError::ReleaseUnavailable(pinned))?;
    let new = catalog
        .get(target)
        .ok_or(UpgradePlanError::ReleaseUnavailable(target))?;
    let registry_changes = diff_registries(old.capabilities(), new.capabilities(), profile);
    // subject → 첫 변경(사용마다 변경 목록을 선형 탐색하지 않음).
    let mut change_of: BTreeMap<CapabilitySubject, &CapabilityChange> = BTreeMap::new();
    for change in &registry_changes {
        change_of.entry(change.subject).or_insert(change);
    }
    let mut affected = Vec::new();
    for (index, view) in project.views().iter().enumerate() {
        for usage in collect_usages(view, map, profile, variants) {
            if let Some(change) = change_of.get(&usage.subject) {
                affected.push(AffectedUsage {
                    view: index,
                    usage,
                    change: change.kind,
                    old_status: change.old_status,
                    new_status: change.new_status,
                });
            }
        }
    }
    Ok(UpgradePlan {
        profile: profile_id.clone(),
        from: pinned,
        to: target,
        base_revision: project.revision(),
        base_section: section.clone(),
        registry_changes,
        affected,
    })
}
