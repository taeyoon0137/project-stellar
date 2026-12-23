//! 승인된 profile upgrade 적용과 undo (IX.10.10).
//!
//! 흐름: [`UpgradePlan`](IX.10.9) → 사용자 결정([`UsageResolution`])과 함께 [`approve`] → [`apply_upgrade`] →
//! (필요하면) [`undo_upgrade`].
//!
//! - **원자 단위**: [`UpgradeTransaction`]은 문서 편집([`OverrideEdit`] — profile override 값·node 제외)과 매니페스트 절
//!   교체(pin 변경)를 함께 담습니다. host([`UpgradeHost`])는 문서 편집을 **하나의 `CommandTransaction`**(VII.1.6, 전부
//!   성공 또는 전부 롤백)으로 실행하고 같은 단위에서 `stellar.yaml`을 working tree에 기록합니다. 실패하면 아무것도
//!   바꾸지 않습니다.
//! - **자동 commit 없음**: [`UpgradeHost`]에는 Git commit 수단이 없습니다. 적용 결과는 working tree 변경(`stellar.yaml`
//!   수정, 문서 파일 수정)으로만 남고 commit은 사용자가 Git 화면에서 직접 합니다.
//! - **stale 검사**: 적용은 plan을 계산한 revision·매니페스트 절이 host의 현재 상태와 같을 때만 합니다. undo는 적용 직후
//!   revision·절일 때만 합니다.
//! - **undo**: 적용한 transaction의 역(편집 역순·각 편집의 역, 매니페스트 이전 절)을 같은 host 경로로 실행합니다.

use std::collections::BTreeSet;
use std::fmt;

use stellar_core_types::ids::StableId;
use stellar_core_types::property::PropertyPath;
use stellar_core_types::revision::DocumentRevision;
use stellar_core_types::typed_value::TypedValue;

use crate::manifest::ProjectTargetProfiles;
use crate::overrides::OverrideScope;
use crate::profile::TargetProfileId;
use crate::upgrade::{ProjectSnapshot, UpgradePlan};

/// 영향받는 사용 하나에 대한 사용자 결정.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UsageResolution {
    /// 그대로 둡니다(새 release의 진단만 받음).
    Keep,
    /// 이 profile에서 사용 node를 제외합니다(구조 override).
    ExcludeNode,
    /// 이 profile의 `Always` override 값을 지웁니다(사용이 profile override에서 온 속성일 때만).
    ClearProfileOverride,
}

/// 승인된 upgrade.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedUpgrade {
    plan: UpgradePlan,
    resolutions: Vec<(usize, UsageResolution)>,
}

impl ApprovedUpgrade {
    /// plan.
    pub fn plan(&self) -> &UpgradePlan {
        &self.plan
    }

    /// (영향 index, 결정)(index 오름차순).
    pub fn resolutions(&self) -> &[(usize, UsageResolution)] {
        &self.resolutions
    }
}

/// 승인 오류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalError {
    /// 영향 목록 밖 index.
    InvalidIndex(usize),
    /// 같은 index에 결정이 두 번.
    DuplicateResolution(usize),
    /// 속성 사용이 아닌 항목에 override 지우기.
    NotAPropertyUsage(usize),
}

impl fmt::Display for ApprovalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApprovalError::InvalidIndex(index) => write!(f, "영향 목록에 없는 index {index}"),
            ApprovalError::DuplicateResolution(index) => {
                write!(f, "index {index}에 결정이 두 번 있습니다")
            }
            ApprovalError::NotAPropertyUsage(index) => {
                write!(
                    f,
                    "index {index}는 속성 사용이 아니라 override를 지울 수 없습니다"
                )
            }
        }
    }
}

impl std::error::Error for ApprovalError {}

/// plan을 사용자 결정과 함께 승인합니다. 결정이 없는 영향은 [`UsageResolution::Keep`]입니다.
pub fn approve(
    plan: UpgradePlan,
    mut resolutions: Vec<(usize, UsageResolution)>,
) -> Result<ApprovedUpgrade, ApprovalError> {
    resolutions.sort_by_key(|(index, _)| *index);
    let mut seen = BTreeSet::new();
    for (index, resolution) in &resolutions {
        let affected = plan
            .affected
            .get(*index)
            .ok_or(ApprovalError::InvalidIndex(*index))?;
        if !seen.insert(*index) {
            return Err(ApprovalError::DuplicateResolution(*index));
        }
        if *resolution == UsageResolution::ClearProfileOverride && affected.usage.path.is_none() {
            return Err(ApprovalError::NotAPropertyUsage(*index));
        }
    }
    Ok(ApprovedUpgrade { plan, resolutions })
}

/// 문서 편집 하나(profile override). host가 `CommandRequest`로 바꿉니다.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum OverrideEdit {
    /// override 값 변경(`None` = 없음).
    Value {
        /// View index.
        view: usize,
        /// profile.
        profile: TargetProfileId,
        /// 범위.
        scope: OverrideScope,
        /// path.
        path: PropertyPath,
        /// 이전 값.
        before: Option<TypedValue>,
        /// 이후 값.
        after: Option<TypedValue>,
    },
    /// node 제외 여부 변경.
    Exclusion {
        /// View index.
        view: usize,
        /// profile.
        profile: TargetProfileId,
        /// node.
        node: StableId,
        /// 이후 제외 여부(이전은 반대).
        excluded: bool,
    },
}

impl OverrideEdit {
    /// 역 편집.
    pub fn inverse(&self) -> OverrideEdit {
        match self {
            OverrideEdit::Value {
                view,
                profile,
                scope,
                path,
                before,
                after,
            } => OverrideEdit::Value {
                view: *view,
                profile: profile.clone(),
                scope: *scope,
                path: path.clone(),
                before: after.clone(),
                after: before.clone(),
            },
            OverrideEdit::Exclusion {
                view,
                profile,
                node,
                excluded,
            } => OverrideEdit::Exclusion {
                view: *view,
                profile: profile.clone(),
                node: *node,
                excluded: !excluded,
            },
        }
    }
}

/// 원자 적용 단위(모듈 문서).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpgradeTransaction {
    /// 적용 기준 revision.
    pub base_revision: DocumentRevision,
    /// 문서 편집(순서대로).
    pub edits: Vec<OverrideEdit>,
    /// 적용 전 매니페스트 절.
    pub manifest_before: ProjectTargetProfiles,
    /// 적용 후 매니페스트 절.
    pub manifest_after: ProjectTargetProfiles,
}

impl UpgradeTransaction {
    /// `base`(적용 후 revision)를 기준으로 하는 역 transaction.
    pub fn inverse(&self, base: DocumentRevision) -> UpgradeTransaction {
        UpgradeTransaction {
            base_revision: base,
            edits: self.edits.iter().rev().map(OverrideEdit::inverse).collect(),
            manifest_before: self.manifest_after.clone(),
            manifest_after: self.manifest_before.clone(),
        }
    }
}

/// host 실행 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostError {
    /// 기준 revision이 현재와 다름.
    StaleRevision,
    /// 편집을 적용할 수 없음(이전 값 불일치·없는 View 등). 아무것도 바뀌지 않았습니다.
    Rejected {
        /// 편집 index.
        index: usize,
    },
    /// working tree 매니페스트 기록 실패. 문서도 되돌렸습니다.
    ManifestWrite,
}

impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HostError::StaleRevision => f.write_str("기준 revision이 현재 문서와 다릅니다"),
            HostError::Rejected { index } => write!(f, "편집 #{index}를 적용할 수 없습니다"),
            HostError::ManifestWrite => f.write_str("stellar.yaml을 기록하지 못했습니다"),
        }
    }
}

impl std::error::Error for HostError {}

/// upgrade를 실행하는 host(문서 command 계층 + 프로젝트 working tree). commit 수단은 없습니다.
pub trait UpgradeHost: ProjectSnapshot {
    /// transaction을 원자 적용하고 새 revision을 돌려줍니다. 문서 편집은 하나의 `CommandTransaction`으로, 매니페스트는
    /// working tree `stellar.yaml` 기록으로 반영합니다. 실패하면 아무것도 바꾸지 않습니다.
    fn apply_transaction(
        &mut self,
        transaction: &UpgradeTransaction,
    ) -> Result<DocumentRevision, HostError>;
}

/// 적용 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedUpgrade {
    /// 적용한 transaction.
    pub transaction: UpgradeTransaction,
    /// 적용 후 revision.
    pub new_revision: DocumentRevision,
    /// undo transaction.
    pub undo: UpgradeTransaction,
}

/// 적용·undo 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyError {
    /// plan 이후 문서가 바뀜.
    StaleRevision,
    /// plan 이후 매니페스트 절이 바뀜.
    StaleManifest,
    /// override 지우기 대상 값이 profile override에 없음.
    NotAnOverride {
        /// 영향 index.
        index: usize,
    },
    /// 영향의 View index가 프로젝트에 없음.
    UnknownView {
        /// 영향 index.
        index: usize,
    },
    /// host 실행 실패(아무것도 바뀌지 않음).
    Host(HostError),
}

impl From<HostError> for ApplyError {
    fn from(error: HostError) -> ApplyError {
        ApplyError::Host(error)
    }
}

impl fmt::Display for ApplyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApplyError::StaleRevision => f.write_str("plan 이후 문서가 바뀌었습니다"),
            ApplyError::StaleManifest => {
                f.write_str("plan 이후 stellar.yaml profile 절이 바뀌었습니다")
            }
            ApplyError::NotAnOverride { index } => {
                write!(f, "영향 #{index}의 값은 profile override가 아닙니다")
            }
            ApplyError::UnknownView { index } => write!(f, "영향 #{index}의 View가 없습니다"),
            ApplyError::Host(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ApplyError {}

/// 승인된 upgrade를 원자 적용합니다(자동 commit 없음).
pub fn apply_upgrade(
    host: &mut dyn UpgradeHost,
    approved: &ApprovedUpgrade,
) -> Result<AppliedUpgrade, ApplyError> {
    let plan = &approved.plan;
    if host.revision() != plan.base_revision {
        return Err(ApplyError::StaleRevision);
    }
    if host.target_profiles() != &plan.base_section {
        return Err(ApplyError::StaleManifest);
    }
    let mut edits = Vec::new();
    let mut excluded: BTreeSet<(usize, StableId)> = BTreeSet::new();
    for (index, resolution) in &approved.resolutions {
        let Some(affected) = plan.affected.get(*index) else {
            continue;
        };
        let view = host
            .views()
            .get(affected.view)
            .ok_or(ApplyError::UnknownView { index: *index })?;
        let overrides = view.overrides.profile(&plan.profile);
        match resolution {
            UsageResolution::Keep => {}
            UsageResolution::ExcludeNode => {
                let node = affected.usage.node;
                let already = overrides.is_some_and(|po| po.excluded_nodes().contains(&node));
                if !already && excluded.insert((affected.view, node)) {
                    edits.push(OverrideEdit::Exclusion {
                        view: affected.view,
                        profile: plan.profile.clone(),
                        node,
                        excluded: true,
                    });
                }
            }
            UsageResolution::ClearProfileOverride => {
                let path = affected
                    .usage
                    .path
                    .as_ref()
                    .ok_or(ApplyError::NotAnOverride { index: *index })?;
                let before = overrides
                    .and_then(|po| po.get(OverrideScope::Always, path))
                    .cloned()
                    .ok_or(ApplyError::NotAnOverride { index: *index })?;
                edits.push(OverrideEdit::Value {
                    view: affected.view,
                    profile: plan.profile.clone(),
                    scope: OverrideScope::Always,
                    path: path.clone(),
                    before: Some(before),
                    after: None,
                });
            }
        }
    }
    let transaction = UpgradeTransaction {
        base_revision: plan.base_revision,
        edits,
        manifest_before: plan.base_section.clone(),
        manifest_after: plan.upgraded_section(),
    };
    let new_revision = host.apply_transaction(&transaction)?;
    let undo = transaction.inverse(new_revision);
    Ok(AppliedUpgrade {
        transaction,
        new_revision,
        undo,
    })
}

/// 적용한 upgrade를 되돌립니다(적용 직후 상태일 때만). 새 revision을 돌려줍니다.
pub fn undo_upgrade(
    host: &mut dyn UpgradeHost,
    applied: &AppliedUpgrade,
) -> Result<DocumentRevision, ApplyError> {
    if host.revision() != applied.new_revision {
        return Err(ApplyError::StaleRevision);
    }
    if host.target_profiles() != &applied.transaction.manifest_after {
        return Err(ApplyError::StaleManifest);
    }
    Ok(host.apply_transaction(&applied.undo)?)
}
