//! `stellar.yaml` 프로젝트 Target Profile 목록과 기본 profile (IX.10.3, ADR-0159 결정 4).
//!
//! 매니페스트 최상위 매핑의 두 키를 다룹니다. `stellar.yaml`의 Target Profile 형식은 이 절 하나입니다. project crate의
//! 매니페스트 모델(`stellar_project::manifest`)이 제한 YAML을 형식 중립 트리로 바꿔 이 절로 읽고 씁니다.
//!
//! | 키 | 필수 | 형식 |
//! |---|---|---|
//! | `target_profiles` | 예 | 항목의 시퀀스(저장 순서 보존) |
//! | `default_target_profile` | 현재 형식 profile이 1개 이상이면 예 | 스칼라, 현재 형식 profile의 id |
//!
//! 항목은 두 가지입니다.
//!
//! - **현재 형식**([`TargetProfile`], [`crate::spec`]): `id`·`platform`·`profile_schema_version`·`registry_version`과 종류별
//!   키. 쓰기는 이 형식만 만듭니다.
//! - **옛 형식**([`LegacyTargetProfile`]): ADR-0159 전 project crate가 쓰던 `id`·`platform`(필수)·`minimum_os`·`baseline`
//!   (선택) 자유 문자열 항목. 현재 형식에만 있는 키([`CURRENT_ONLY_KEYS`])가 하나도 없는 매핑을 옛 형식으로 읽습니다. 그래서
//!   옛 항목의 오타 키는 그 항목의 모르는 키(`UnknownKey`)로 알립니다. 종류별 필수 값(`apple_platform`, Web baseline
//!   연도 등)과 registry pin이 없어 profile로 해석할 수 없으므로, 값을 지어내 바꾸지 않고 읽은 그대로 보존해 다시
//!   씁니다. 해석이 필요한 호출자는 [`ProjectTargetProfiles::has_legacy`]로 알아보고 사용자가 현재 형식으로 다시 만들게
//!   합니다.
//!
//! 규칙(저장 전·열기 시 동일):
//!
//! - 현재 형식 profile의 id는 목록 안에서 유일하고 옛 형식 항목의 id와도 겹치지 않습니다([`SectionError::DuplicateId`]).
//!   현재 형식 profile은 최대 [`MAX_PROFILES`]개입니다. 옛 형식 항목끼리는 ADR-0159 전 parser처럼 개수·id 중복을 검사하지
//!   않습니다(그때 읽히던 파일은 계속 읽힘, 크기는 제한 YAML loader 상한이 막음).
//! - 현재 형식 profile이 있으면 기본 profile이 반드시 있어야 하고([`SectionError::MissingDefault`]), 현재 형식 profile이
//!   아닌 id를 기본으로 지정하면 거부합니다([`SectionError::UnknownDefault`], 빈 목록 + 기본값, 옛 형식 id 포함). 기본값을
//!   암시적으로(예: 첫 항목) 고르지 않습니다. 옛 형식 항목만 있는 목록(ADR-0159 전 파일)은 기본 profile 없이 받습니다.
//!
//! 다른 최상위 키(`schema_version`, `project`, `dependencies` …)는 project crate의 매니페스트 모델이 소유합니다.
//! [`ProjectTargetProfiles::write_into_root`]는 두 키만 교체·삽입·삭제하고 나머지 키와 순서를 보존합니다. 새 기본
//! profile 키는 `target_profiles` 바로 뒤에 넣습니다.

use std::collections::BTreeSet;
use std::fmt;

use crate::node::{
    expect_mapping, expect_scalar, invalid, join, required_scalar, ManifestNode, SchemaError,
};
use crate::profile::TargetProfileId;
use crate::spec::TargetProfile;

/// 최상위 키: profile 목록.
pub const KEY_TARGET_PROFILES: &str = "target_profiles";
/// 최상위 키: 기본 profile id.
pub const KEY_DEFAULT_TARGET_PROFILE: &str = "default_target_profile";
/// 프로젝트당 최대 현재 형식 profile 수(입력 상한).
pub const MAX_PROFILES: usize = 64;
/// 옛 형식 항목의 키(기록 순서).
pub const LEGACY_KEYS: [&str; 4] = ["id", "platform", "minimum_os", "baseline"];
/// 현재 형식 항목에만 있는 키([`crate::spec`]의 키 가운데 [`LEGACY_KEYS`]에 없는 것). 이 가운데 하나라도 있으면 현재
/// 형식으로 읽습니다.
pub const CURRENT_ONLY_KEYS: [&str; 6] = [
    "profile_schema_version",
    "registry_version",
    "apple_platform",
    "api_level",
    "ui_system_version",
    "capability_set_version",
];

/// Target Profile 절 오류. 입력 값은 담지 않습니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SectionError {
    /// 노드 스키마 위반.
    Schema(SchemaError),
    /// 같은 id의 profile이 두 번 이상 나타남.
    DuplicateId {
        /// 두 번째로 나타난 entry 경로(예: `target_profiles[2].id`).
        path: String,
    },
    /// profile 수 상한 초과.
    TooManyProfiles {
        /// 상한.
        max: usize,
    },
    /// 현재 형식 profile이 있는데 기본 profile이 없음.
    MissingDefault,
    /// 기본 profile id가 현재 형식 profile 목록에 없음.
    UnknownDefault,
}

impl From<SchemaError> for SectionError {
    fn from(error: SchemaError) -> SectionError {
        SectionError::Schema(error)
    }
}

impl fmt::Display for SectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SectionError::Schema(error) => error.fmt(f),
            SectionError::DuplicateId { path } => write!(f, "profile id 중복: {path}"),
            SectionError::TooManyProfiles { max } => {
                write!(f, "target profile은 최대 {max}개입니다")
            }
            SectionError::MissingDefault => {
                write!(
                    f,
                    "{KEY_DEFAULT_TARGET_PROFILE}가 필요합니다(profile이 1개 이상)"
                )
            }
            SectionError::UnknownDefault => {
                write!(
                    f,
                    "{KEY_DEFAULT_TARGET_PROFILE}가 {KEY_TARGET_PROFILES}의 현재 형식 profile id가 아닙니다"
                )
            }
        }
    }
}

impl std::error::Error for SectionError {}

/// ADR-0159 전 형식의 `target_profiles[i]` 항목. 값은 자유 문자열이며 읽은 그대로 보존합니다(profile로 해석하지 않음).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LegacyTargetProfile {
    /// 항목 id(형식 검사 없음).
    pub id: String,
    /// 플랫폼 이름(형식 검사 없음).
    pub platform: String,
    /// 최소 OS 버전 문자열(있으면).
    pub minimum_os: Option<String>,
    /// baseline 문자열(있으면).
    pub baseline: Option<String>,
}

impl LegacyTargetProfile {
    /// 매핑이 옛 형식 항목인지: 매핑이고 [`CURRENT_ONLY_KEYS`]의 키가 하나도 없습니다. 두 형식 어디에도 없는 키(오타)는
    /// 판정에 쓰지 않으므로, 옛 항목의 오타는 [`LegacyTargetProfile::from_node`]가 `UnknownKey`로 알립니다. 현재 형식
    /// 항목은 늘 `profile_schema_version`·`registry_version`을 가지므로 옛 형식으로 오인되지 않고, 둘 중 하나가 빠져도
    /// 종류별 키가 있으면 현재 형식으로 읽어 빠진 키를 알립니다.
    pub fn matches(node: &ManifestNode) -> bool {
        node.as_mapping().is_some_and(|pairs| {
            !pairs
                .iter()
                .any(|(key, _)| CURRENT_ONLY_KEYS.contains(&key.as_str()))
        })
    }

    /// 매핑을 읽습니다. `id`·`platform`이 없으면 [`SchemaError::MissingField`], 값이 스칼라가 아니면
    /// [`SchemaError::WrongType`]입니다.
    pub fn from_node(node: &ManifestNode, path: &str) -> Result<LegacyTargetProfile, SchemaError> {
        let pairs = expect_mapping(node, path)?;
        crate::node::reject_unknown_keys(pairs, path, &LEGACY_KEYS)?;
        let optional = |key: &str| -> Result<Option<String>, SchemaError> {
            node.get(key)
                .map(|value| expect_scalar(value, &join(path, key)).map(str::to_string))
                .transpose()
        };
        Ok(LegacyTargetProfile {
            id: required_scalar(node, path, "id")?.to_string(),
            platform: required_scalar(node, path, "platform")?.to_string(),
            minimum_os: optional("minimum_os")?,
            baseline: optional("baseline")?,
        })
    }

    /// 읽은 키 순서와 상관없이 [`LEGACY_KEYS`] 순서로 씁니다(없는 선택 키는 쓰지 않음).
    pub fn to_node(&self) -> ManifestNode {
        let mut pairs = vec![
            ("id".to_string(), ManifestNode::scalar(self.id.as_str())),
            (
                "platform".to_string(),
                ManifestNode::scalar(self.platform.as_str()),
            ),
        ];
        for (key, value) in [
            ("minimum_os", &self.minimum_os),
            ("baseline", &self.baseline),
        ] {
            if let Some(value) = value {
                pairs.push((key.to_string(), ManifestNode::scalar(value.as_str())));
            }
        }
        ManifestNode::Mapping(pairs)
    }
}

/// `target_profiles` 목록의 항목 하나(저장 순서 보존용).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntryRef {
    /// [`ProjectTargetProfiles::profiles`]의 위치.
    Current(usize),
    /// [`ProjectTargetProfiles::legacy`]의 위치.
    Legacy(usize),
}

/// 조회 출력(CLI `inspect`, MCP `stellar://target-profiles`)용 항목 요약. 두 형식을 같은 키로 펼칩니다. 해당 종류에 없는
/// 값은 `None`입니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileSummary {
    /// id.
    pub id: String,
    /// 플랫폼 이름(`web`·`apple`·`android`, 옛 형식은 저장된 문자열).
    pub platform: String,
    /// 옛 형식 항목인지(profile로 해석할 수 없음).
    pub legacy: bool,
    /// 기본 profile인지.
    pub default: bool,
    /// 항목 형식 버전(현재 형식).
    pub profile_schema_version: Option<u32>,
    /// profile registry pin(현재 형식).
    pub registry_version: Option<u32>,
    /// Apple 최소 OS(현재 형식 canonical 텍스트) 또는 옛 형식 `minimum_os`.
    pub minimum_os: Option<String>,
    /// Web baseline 연도 또는 옛 형식 `baseline`.
    pub baseline: Option<String>,
    /// Apple 대상 플랫폼.
    pub apple_platform: Option<&'static str>,
    /// Android API level.
    pub api_level: Option<u16>,
    /// Android UI 시스템 버전.
    pub ui_system_version: Option<String>,
    /// Web capability 집합 버전.
    pub capability_set_version: Option<u32>,
}

/// 프로젝트 Target Profile 목록과 기본 profile. 생성 시 절 규칙을 검사하므로 항상 유효합니다.
///
/// 내용은 heap에 둡니다. 매니페스트 모델(`stellar_project::manifest::Manifest`)을 담는 값들이 커지지 않게 하기 위함입니다.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProjectTargetProfiles {
    section: Box<Section>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Section {
    profiles: Vec<TargetProfile>,
    legacy: Vec<LegacyTargetProfile>,
    /// 저장 순서. 현재 형식만 만든 절은 `profiles` 순서와 같습니다.
    order: Vec<EntryRef>,
    default: Option<TargetProfileId>,
}

impl Default for ProjectTargetProfiles {
    fn default() -> ProjectTargetProfiles {
        ProjectTargetProfiles::empty()
    }
}

impl ProjectTargetProfiles {
    /// profile이 없는 절(새 프로젝트).
    pub fn empty() -> ProjectTargetProfiles {
        ProjectTargetProfiles {
            section: Box::new(Section {
                profiles: Vec::new(),
                legacy: Vec::new(),
                order: Vec::new(),
                default: None,
            }),
        }
    }

    /// 현재 형식 profile만으로 규칙을 검사해 만듭니다.
    pub fn new(
        profiles: Vec<TargetProfile>,
        default: Option<TargetProfileId>,
    ) -> Result<ProjectTargetProfiles, SectionError> {
        let order = (0..profiles.len()).map(EntryRef::Current).collect();
        ProjectTargetProfiles::from_parts(profiles, Vec::new(), order, default)
    }

    /// 옛 형식 항목만으로 만듭니다(ADR-0159 전 파일과 같은 절, 기본 profile 없음).
    pub fn from_legacy(
        legacy: Vec<LegacyTargetProfile>,
    ) -> Result<ProjectTargetProfiles, SectionError> {
        let order = (0..legacy.len()).map(EntryRef::Legacy).collect();
        ProjectTargetProfiles::from_parts(Vec::new(), legacy, order, None)
    }

    fn from_parts(
        profiles: Vec<TargetProfile>,
        legacy: Vec<LegacyTargetProfile>,
        order: Vec<EntryRef>,
        default: Option<TargetProfileId>,
    ) -> Result<ProjectTargetProfiles, SectionError> {
        let section = ProjectTargetProfiles {
            section: Box::new(Section {
                profiles,
                legacy,
                order,
                default,
            }),
        };
        section.validate()?;
        Ok(section)
    }

    /// 현재 형식 profile 목록(저장 순서).
    pub fn profiles(&self) -> &[TargetProfile] {
        &self.section.profiles
    }

    /// 옛 형식 항목(저장 순서). profile로 해석할 수 없으며 읽은 그대로 다시 씁니다.
    pub fn legacy(&self) -> &[LegacyTargetProfile] {
        &self.section.legacy
    }

    /// 두 형식을 합친 저장 순서.
    pub fn order(&self) -> &[EntryRef] {
        &self.section.order
    }

    /// 항목이 하나도 없는지(두 형식 합계).
    pub fn is_empty(&self) -> bool {
        self.section.order.is_empty()
    }

    /// 항목 수(두 형식 합계).
    pub fn len(&self) -> usize {
        self.section.order.len()
    }

    /// 옛 형식 항목이 있는지.
    pub fn has_legacy(&self) -> bool {
        !self.section.legacy.is_empty()
    }

    /// 기본 profile id.
    pub fn default_id(&self) -> Option<&TargetProfileId> {
        self.section.default.as_ref()
    }

    /// 기본 profile.
    pub fn default_profile(&self) -> Option<&TargetProfile> {
        self.section.default.as_ref().and_then(|id| self.get(id))
    }

    /// id로 현재 형식 profile을 찾습니다.
    pub fn get(&self, id: &TargetProfileId) -> Option<&TargetProfile> {
        self.section.profiles.iter().find(|p| &p.id == id)
    }

    /// 기본 profile을 바꿉니다. 현재 형식 profile이 아닌 id는 거부하고 절은 그대로입니다.
    pub fn set_default(&mut self, id: TargetProfileId) -> Result<(), SectionError> {
        if self.get(&id).is_none() {
            return Err(SectionError::UnknownDefault);
        }
        self.section.default = Some(id);
        Ok(())
    }

    /// 같은 id의 현재 형식 profile을 교체합니다(목록 위치 보존). 없는 id면 `false`이고 절은 그대로입니다.
    pub fn replace_profile(&mut self, profile: TargetProfile) -> bool {
        match self
            .section
            .profiles
            .iter_mut()
            .find(|p| p.id == profile.id)
        {
            Some(slot) => {
                *slot = profile;
                true
            }
            None => false,
        }
    }

    /// 저장 순서의 항목 요약.
    pub fn summaries(&self) -> Vec<ProfileSummary> {
        use crate::spec::ProfileSpec;
        self.section
            .order
            .iter()
            .map(|entry| match *entry {
                EntryRef::Current(index) => {
                    let profile = &self.section.profiles[index];
                    let mut summary = ProfileSummary {
                        id: profile.id.as_str().to_string(),
                        platform: profile.kind().name().to_string(),
                        legacy: false,
                        default: self.section.default.as_ref() == Some(&profile.id),
                        profile_schema_version: Some(profile.schema_version.get()),
                        registry_version: Some(profile.registry_version.get()),
                        minimum_os: None,
                        baseline: None,
                        apple_platform: None,
                        api_level: None,
                        ui_system_version: None,
                        capability_set_version: None,
                    };
                    match profile.spec {
                        ProfileSpec::Apple(apple) => {
                            summary.apple_platform = Some(apple.platform.name());
                            summary.minimum_os = Some(apple.minimum_os.to_string());
                        }
                        ProfileSpec::Android(android) => {
                            summary.api_level = Some(android.api_level.get());
                            summary.ui_system_version = Some(android.ui_system_version.to_string());
                        }
                        ProfileSpec::Web(web) => {
                            summary.baseline = Some(web.baseline.year().to_string());
                            summary.capability_set_version = Some(web.capability_set_version.get());
                        }
                    }
                    summary
                }
                EntryRef::Legacy(index) => {
                    let legacy = &self.section.legacy[index];
                    ProfileSummary {
                        id: legacy.id.clone(),
                        platform: legacy.platform.clone(),
                        legacy: true,
                        default: false,
                        profile_schema_version: None,
                        registry_version: None,
                        minimum_os: legacy.minimum_os.clone(),
                        baseline: legacy.baseline.clone(),
                        apple_platform: None,
                        api_level: None,
                        ui_system_version: None,
                        capability_set_version: None,
                    }
                }
            })
            .collect()
    }

    /// `target_profiles` 값: 저장 순서의 항목 매핑 시퀀스.
    pub fn list_node(&self) -> ManifestNode {
        ManifestNode::Sequence(
            self.section
                .order
                .iter()
                .map(|entry| match *entry {
                    EntryRef::Current(index) => self.section.profiles[index].to_node(),
                    EntryRef::Legacy(index) => self.section.legacy[index].to_node(),
                })
                .collect(),
        )
    }

    /// 두 최상위 키의 canonical (키, 값) 목록. 기본 profile이 없으면 `default_target_profile`을 쓰지 않습니다.
    pub fn to_entries(&self) -> Vec<(String, ManifestNode)> {
        let mut entries = vec![(KEY_TARGET_PROFILES.to_string(), self.list_node())];
        if let Some(default) = &self.section.default {
            entries.push((
                KEY_DEFAULT_TARGET_PROFILE.to_string(),
                ManifestNode::scalar(default.as_str()),
            ));
        }
        entries
    }

    /// 매니페스트 최상위 매핑에서 절을 읽습니다. 다른 최상위 키는 검사하지 않습니다(project 소유).
    pub fn from_root(root: &ManifestNode) -> Result<ProjectTargetProfiles, SectionError> {
        expect_mapping(root, "<root>")?;
        let list = root
            .get(KEY_TARGET_PROFILES)
            .ok_or_else(|| SchemaError::MissingField {
                path: KEY_TARGET_PROFILES.to_string(),
            })?;
        let items = list.as_sequence().ok_or_else(|| SchemaError::WrongType {
            path: KEY_TARGET_PROFILES.to_string(),
            expected: "sequence",
        })?;
        let mut profiles = Vec::new();
        let mut legacy = Vec::new();
        let mut order = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            let path = format!("{KEY_TARGET_PROFILES}[{index}]");
            if LegacyTargetProfile::matches(item) {
                order.push(EntryRef::Legacy(legacy.len()));
                legacy.push(LegacyTargetProfile::from_node(item, &path)?);
            } else {
                if profiles.len() == MAX_PROFILES {
                    return Err(SectionError::TooManyProfiles { max: MAX_PROFILES });
                }
                order.push(EntryRef::Current(profiles.len()));
                profiles.push(TargetProfile::from_node(item, &path)?);
            }
        }
        let default = match root.get(KEY_DEFAULT_TARGET_PROFILE) {
            None => None,
            Some(node) => {
                let text = expect_scalar(node, KEY_DEFAULT_TARGET_PROFILE)?;
                Some(
                    TargetProfileId::new(text)
                        .map_err(|e| invalid(KEY_DEFAULT_TARGET_PROFILE, e))?,
                )
            }
        };
        ProjectTargetProfiles::from_parts(profiles, legacy, order, default)
    }

    /// 최상위 매핑에 절을 기록합니다. 두 키만 교체·삽입·삭제하고 다른 키와 순서를 보존합니다.
    pub fn write_into_root(&self, root: &mut ManifestNode) -> Result<(), SchemaError> {
        let ManifestNode::Mapping(pairs) = root else {
            return Err(SchemaError::WrongType {
                path: "<root>".to_string(),
                expected: "mapping",
            });
        };
        let mut entries = self.to_entries().into_iter();
        if let Some((key, value)) = entries.next() {
            set_or_insert(pairs, key, value, None);
        }
        match entries.next() {
            Some((key, value)) => set_or_insert(pairs, key, value, Some(KEY_TARGET_PROFILES)),
            None => pairs.retain(|(key, _)| key != KEY_DEFAULT_TARGET_PROFILE),
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), SectionError> {
        if self.section.profiles.len() > MAX_PROFILES {
            return Err(SectionError::TooManyProfiles { max: MAX_PROFILES });
        }
        // 현재 형식 id끼리, 그리고 현재 형식과 옛 형식 사이의 중복만 봅니다(옛 형식끼리는 ADR-0159 전처럼 허용).
        let mut current = BTreeSet::new();
        let mut legacy = BTreeSet::new();
        for (index, entry) in self.section.order.iter().enumerate() {
            let duplicate = match *entry {
                EntryRef::Current(i) => {
                    let id = self.section.profiles[i].id.as_str();
                    !current.insert(id) || legacy.contains(id)
                }
                EntryRef::Legacy(i) => {
                    let id = self.section.legacy[i].id.as_str();
                    legacy.insert(id);
                    current.contains(id)
                }
            };
            if duplicate {
                return Err(SectionError::DuplicateId {
                    path: format!("{KEY_TARGET_PROFILES}[{index}].id"),
                });
            }
        }
        match &self.section.default {
            None if self.section.profiles.is_empty() => Ok(()),
            None => Err(SectionError::MissingDefault),
            Some(id) if self.get(id).is_some() => Ok(()),
            Some(_) => Err(SectionError::UnknownDefault),
        }
    }
}

/// 키가 있으면 값을 교체하고, 없으면 `after` 키 바로 뒤(없으면 끝)에 넣습니다.
fn set_or_insert(
    pairs: &mut Vec<(String, ManifestNode)>,
    key: String,
    value: ManifestNode,
    after: Option<&str>,
) {
    if let Some(slot) = pairs.iter_mut().find(|(k, _)| *k == key) {
        slot.1 = value;
        return;
    }
    let position = after
        .and_then(|anchor| pairs.iter().position(|(k, _)| k == anchor))
        .map_or(pairs.len(), |index| index + 1);
    pairs.insert(position, (key, value));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::ValueError;
    use crate::registry::ProfileRegistryVersion;
    use crate::spec::{
        AndroidApiLevel, AndroidProfile, ApplePlatform, AppleProfile, CapabilitySetVersion,
        DottedVersion, ProfileSpec, WebBaseline, WebProfile,
    };

    fn id(text: &str) -> TargetProfileId {
        TargetProfileId::new(text).expect("유효한 id")
    }

    fn apple(name: &str) -> TargetProfile {
        TargetProfile::new(
            id(name),
            ProfileRegistryVersion::new(1).expect("v1"),
            ProfileSpec::Apple(AppleProfile {
                platform: ApplePlatform::Ios,
                minimum_os: DottedVersion::new(26, 0, 0),
            }),
        )
    }

    fn android(name: &str) -> TargetProfile {
        TargetProfile::new(
            id(name),
            ProfileRegistryVersion::new(1).expect("v1"),
            ProfileSpec::Android(AndroidProfile {
                api_level: AndroidApiLevel::new(35).expect("api"),
                ui_system_version: DottedVersion::new(1, 7, 0),
            }),
        )
    }

    fn web(name: &str) -> TargetProfile {
        TargetProfile::new(
            id(name),
            ProfileRegistryVersion::new(1).expect("v1"),
            ProfileSpec::Web(WebProfile {
                baseline: WebBaseline::new(2024).expect("baseline"),
                capability_set_version: CapabilitySetVersion::new(1).expect("set"),
            }),
        )
    }

    fn section() -> ProjectTargetProfiles {
        ProjectTargetProfiles::new(
            vec![
                apple("apple-phone"),
                android("android-phone"),
                web("web-modern"),
            ],
            Some(id("web-modern")),
        )
        .expect("유효한 절")
    }

    /// project가 소유하는 키를 포함한 매니페스트 최상위 노드.
    fn root_with(section_entries: Vec<(String, ManifestNode)>) -> ManifestNode {
        let mut pairs = vec![
            ("schema_version".to_string(), ManifestNode::scalar("1")),
            (
                "project".to_string(),
                ManifestNode::Mapping(vec![
                    ("id".to_string(), ManifestNode::scalar("0195c530")),
                    ("name".to_string(), ManifestNode::scalar("Demo")),
                ]),
            ),
        ];
        pairs.extend(section_entries);
        pairs.push((
            "dependencies".to_string(),
            ManifestNode::Mapping(Vec::new()),
        ));
        ManifestNode::Mapping(pairs)
    }

    #[test]
    fn manifest_round_trip_preserves_section_and_other_keys() {
        let section = section();
        let root = root_with(section.to_entries());
        let keys: Vec<&str> = root
            .as_mapping()
            .expect("매핑")
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(
            keys,
            vec![
                "schema_version",
                "project",
                "target_profiles",
                "default_target_profile",
                "dependencies"
            ]
        );
        // 노드 → 모델 → 노드: 최상위 전체가 bytes 단위로 같습니다.
        let restored = ProjectTargetProfiles::from_root(&root).expect("읽기");
        assert_eq!(restored, section);
        let mut rewritten = root.clone();
        restored.write_into_root(&mut rewritten).expect("기록");
        assert_eq!(rewritten.canonical_bytes(), root.canonical_bytes());
        assert_eq!(
            restored.default_profile().map(|p| p.id.as_str()),
            Some("web-modern")
        );
        // 모델 → 노드 → 모델.
        assert_eq!(
            ProjectTargetProfiles::from_root(&rewritten).expect("재읽기"),
            section
        );
    }

    #[test]
    fn write_inserts_default_after_profiles_and_removes_it_when_empty() {
        // 기본 profile 키가 없던 매니페스트(새 프로젝트)에 profile을 추가합니다.
        let mut root = root_with(vec![(
            KEY_TARGET_PROFILES.to_string(),
            ManifestNode::Sequence(Vec::new()),
        )]);
        assert_eq!(
            ProjectTargetProfiles::from_root(&root),
            Ok(ProjectTargetProfiles::empty())
        );
        let section = section();
        section.write_into_root(&mut root).expect("기록");
        assert_eq!(root, root_with(section.to_entries()));
        // 다시 비우면 기본 profile 키를 지웁니다.
        ProjectTargetProfiles::empty()
            .write_into_root(&mut root)
            .expect("기록");
        assert_eq!(
            root,
            root_with(vec![(
                KEY_TARGET_PROFILES.to_string(),
                ManifestNode::Sequence(Vec::new()),
            )])
        );
        assert!(matches!(
            ProjectTargetProfiles::empty().write_into_root(&mut ManifestNode::scalar("x")),
            Err(SchemaError::WrongType { .. })
        ));
    }

    #[test]
    fn invalid_default_fixtures_are_rejected() {
        let profiles = || {
            ManifestNode::Sequence(vec![
                apple("apple-phone").to_node(),
                web("web-modern").to_node(),
            ])
        };
        let root = |default: Option<ManifestNode>, list: ManifestNode| {
            let mut entries = vec![(KEY_TARGET_PROFILES.to_string(), list)];
            if let Some(default) = default {
                entries.push((KEY_DEFAULT_TARGET_PROFILE.to_string(), default));
            }
            root_with(entries)
        };
        // 존재하지 않는 기본 profile.
        assert_eq!(
            ProjectTargetProfiles::from_root(&root(
                Some(ManifestNode::scalar("android-phone")),
                profiles()
            )),
            Err(SectionError::UnknownDefault)
        );
        // 빈 목록 + 기본 profile.
        assert_eq!(
            ProjectTargetProfiles::from_root(&root(
                Some(ManifestNode::scalar("web-modern")),
                ManifestNode::Sequence(Vec::new())
            )),
            Err(SectionError::UnknownDefault)
        );
        // profile이 있는데 기본 profile 없음(첫 항목을 암시적으로 고르지 않음).
        assert_eq!(
            ProjectTargetProfiles::from_root(&root(None, profiles())),
            Err(SectionError::MissingDefault)
        );
        // 형식이 잘못된 기본 profile 값.
        assert_eq!(
            ProjectTargetProfiles::from_root(&root(Some(ManifestNode::scalar("")), profiles())),
            Err(SectionError::Schema(SchemaError::InvalidValue {
                path: KEY_DEFAULT_TARGET_PROFILE.to_string(),
                error: ValueError::Empty
            }))
        );
        assert_eq!(
            ProjectTargetProfiles::from_root(&root(
                Some(ManifestNode::Sequence(Vec::new())),
                profiles()
            )),
            Err(SectionError::Schema(SchemaError::WrongType {
                path: KEY_DEFAULT_TARGET_PROFILE.to_string(),
                expected: "scalar"
            }))
        );
        // 모델 API도 같은 규칙을 강제합니다.
        assert_eq!(
            ProjectTargetProfiles::new(vec![apple("a")], Some(id("b"))),
            Err(SectionError::UnknownDefault)
        );
        let mut section = section();
        assert_eq!(
            section.set_default(id("missing")),
            Err(SectionError::UnknownDefault)
        );
        assert_eq!(
            section.default_id().map(TargetProfileId::as_str),
            Some("web-modern")
        );
        assert_eq!(section.set_default(id("apple-phone")), Ok(()));
        assert_eq!(
            section.default_profile().map(|p| p.id.as_str()),
            Some("apple-phone")
        );
    }

    #[test]
    fn section_structure_violations_are_rejected() {
        let duplicate = root_with(vec![
            (
                KEY_TARGET_PROFILES.to_string(),
                ManifestNode::Sequence(vec![
                    apple("same").to_node(),
                    web("other").to_node(),
                    android("same").to_node(),
                ]),
            ),
            (
                KEY_DEFAULT_TARGET_PROFILE.to_string(),
                ManifestNode::scalar("same"),
            ),
        ]);
        assert_eq!(
            ProjectTargetProfiles::from_root(&duplicate),
            Err(SectionError::DuplicateId {
                path: "target_profiles[2].id".to_string()
            })
        );
        let too_many: Vec<ManifestNode> = (0..=MAX_PROFILES)
            .map(|n| web(&format!("w{n}")).to_node())
            .collect();
        assert_eq!(
            ProjectTargetProfiles::from_root(&root_with(vec![(
                KEY_TARGET_PROFILES.to_string(),
                ManifestNode::Sequence(too_many)
            )])),
            Err(SectionError::TooManyProfiles { max: MAX_PROFILES })
        );
        assert_eq!(
            ProjectTargetProfiles::from_root(&root_with(Vec::new())),
            Err(SectionError::Schema(SchemaError::MissingField {
                path: KEY_TARGET_PROFILES.to_string()
            }))
        );
        assert_eq!(
            ProjectTargetProfiles::from_root(&root_with(vec![(
                KEY_TARGET_PROFILES.to_string(),
                ManifestNode::Mapping(Vec::new())
            )])),
            Err(SectionError::Schema(SchemaError::WrongType {
                path: KEY_TARGET_PROFILES.to_string(),
                expected: "sequence"
            }))
        );
        // entry 오류는 index 경로를 포함합니다.
        let broken = root_with(vec![(
            KEY_TARGET_PROFILES.to_string(),
            ManifestNode::Sequence(vec![web("ok").to_node(), ManifestNode::scalar("x")]),
        )]);
        assert_eq!(
            ProjectTargetProfiles::from_root(&broken),
            Err(SectionError::Schema(SchemaError::WrongType {
                path: "target_profiles[1]".to_string(),
                expected: "mapping"
            }))
        );
    }

    #[test]
    fn replace_profile_keeps_position() {
        let mut section = section();
        let mut updated = android("android-phone");
        if let ProfileSpec::Android(fields) = &mut updated.spec {
            fields.api_level = AndroidApiLevel::new(36).expect("api");
        }
        assert!(section.replace_profile(updated.clone()));
        assert_eq!(section.profiles()[1], updated);
        assert!(!section.replace_profile(android("missing")));
        assert_eq!(section.profiles().len(), 3);
    }

    fn legacy(
        id: &str,
        platform: &str,
        minimum_os: Option<&str>,
        baseline: Option<&str>,
    ) -> LegacyTargetProfile {
        LegacyTargetProfile {
            id: id.to_string(),
            platform: platform.to_string(),
            minimum_os: minimum_os.map(str::to_string),
            baseline: baseline.map(str::to_string),
        }
    }

    #[test]
    fn legacy_entries_are_read_and_written_back_unchanged() {
        // ADR-0159 전 project crate 형식: 자유 문자열 네 키, 기본 profile 없음.
        let list = ManifestNode::Sequence(vec![
            ManifestNode::Mapping(vec![
                ("platform".to_string(), ManifestNode::scalar("apple")),
                ("id".to_string(), ManifestNode::scalar("apple-desktop")),
                ("minimum_os".to_string(), ManifestNode::scalar("26.0")),
            ]),
            ManifestNode::Mapping(vec![
                ("id".to_string(), ManifestNode::scalar("web-modern")),
                ("platform".to_string(), ManifestNode::scalar("web")),
                ("baseline".to_string(), ManifestNode::scalar("modern")),
            ]),
        ]);
        let root = root_with(vec![(KEY_TARGET_PROFILES.to_string(), list)]);
        let section = ProjectTargetProfiles::from_root(&root).expect("옛 형식 읽기");
        assert!(section.profiles().is_empty());
        assert!(section.has_legacy());
        assert_eq!(section.len(), 2);
        assert_eq!(section.default_id(), None);
        assert_eq!(
            section.legacy(),
            &[
                legacy("apple-desktop", "apple", Some("26.0"), None),
                legacy("web-modern", "web", None, Some("modern")),
            ]
        );
        // 다시 쓰면 값은 그대로이고 키는 canonical 순서(id, platform, minimum_os, baseline)입니다.
        assert_eq!(
            section.list_node(),
            ManifestNode::Sequence(vec![
                legacy("apple-desktop", "apple", Some("26.0"), None).to_node(),
                legacy("web-modern", "web", None, Some("modern")).to_node(),
            ])
        );
        assert_eq!(
            ProjectTargetProfiles::from_root(&root_with(section.to_entries())),
            Ok(section.clone())
        );
        assert_eq!(
            ProjectTargetProfiles::from_legacy(section.legacy().to_vec()),
            Ok(section)
        );
    }

    #[test]
    fn mixed_list_keeps_order_and_default_must_be_a_current_profile() {
        let list = || {
            ManifestNode::Sequence(vec![
                web("web-modern").to_node(),
                legacy("old", "apple", Some("26.0"), None).to_node(),
                apple("apple-phone").to_node(),
            ])
        };
        let with_default = |default: &str| {
            root_with(vec![
                (KEY_TARGET_PROFILES.to_string(), list()),
                (
                    KEY_DEFAULT_TARGET_PROFILE.to_string(),
                    ManifestNode::scalar(default),
                ),
            ])
        };
        let section = ProjectTargetProfiles::from_root(&with_default("apple-phone")).expect("읽기");
        assert_eq!(
            section.order(),
            &[
                EntryRef::Current(0),
                EntryRef::Legacy(0),
                EntryRef::Current(1)
            ]
        );
        assert_eq!(section.list_node(), list());
        assert_eq!(
            section.default_profile().map(|p| p.id.as_str()),
            Some("apple-phone")
        );
        // 옛 형식 항목은 profile이 아니므로 기본 profile이 될 수 없습니다.
        assert_eq!(
            ProjectTargetProfiles::from_root(&with_default("old")),
            Err(SectionError::UnknownDefault)
        );
        // 현재 형식 profile이 있으면 기본 profile이 필요합니다.
        assert_eq!(
            ProjectTargetProfiles::from_root(&root_with(vec![(
                KEY_TARGET_PROFILES.to_string(),
                list()
            )])),
            Err(SectionError::MissingDefault)
        );
    }

    #[test]
    fn legacy_duplicates_stay_readable_but_current_ids_must_be_unique_across_forms() {
        let duplicate_legacy = root_with(vec![(
            KEY_TARGET_PROFILES.to_string(),
            ManifestNode::Sequence(vec![
                legacy("same", "apple", None, None).to_node(),
                legacy("same", "web", None, None).to_node(),
            ]),
        )]);
        assert_eq!(
            ProjectTargetProfiles::from_root(&duplicate_legacy).map(|s| s.len()),
            Ok(2)
        );
        let collision = root_with(vec![
            (
                KEY_TARGET_PROFILES.to_string(),
                ManifestNode::Sequence(vec![
                    legacy("web-modern", "web", None, None).to_node(),
                    web("web-modern").to_node(),
                ]),
            ),
            (
                KEY_DEFAULT_TARGET_PROFILE.to_string(),
                ManifestNode::scalar("web-modern"),
            ),
        ]);
        assert_eq!(
            ProjectTargetProfiles::from_root(&collision),
            Err(SectionError::DuplicateId {
                path: "target_profiles[1].id".to_string()
            })
        );
    }

    #[test]
    fn current_entry_missing_its_version_is_not_mistaken_for_legacy() {
        // registry_version 같은 현재 형식 키가 있으면 현재 형식으로 읽어 빠진 키를 알립니다.
        let mut node = web("web-modern").to_node();
        if let ManifestNode::Mapping(pairs) = &mut node {
            pairs.retain(|(key, _)| key != "profile_schema_version");
        }
        let root = root_with(vec![
            (
                KEY_TARGET_PROFILES.to_string(),
                ManifestNode::Sequence(vec![node]),
            ),
            (
                KEY_DEFAULT_TARGET_PROFILE.to_string(),
                ManifestNode::scalar("web-modern"),
            ),
        ]);
        assert_eq!(
            ProjectTargetProfiles::from_root(&root),
            Err(SectionError::Schema(SchemaError::MissingField {
                path: "target_profiles[0].profile_schema_version".to_string()
            }))
        );
        // 옛 형식 키만 있어도 필수 키가 없으면 그 경로를 알립니다.
        let missing = root_with(vec![(
            KEY_TARGET_PROFILES.to_string(),
            ManifestNode::Sequence(vec![ManifestNode::Mapping(vec![(
                "id".to_string(),
                ManifestNode::scalar("x"),
            )])]),
        )]);
        assert_eq!(
            ProjectTargetProfiles::from_root(&missing),
            Err(SectionError::Schema(SchemaError::MissingField {
                path: "target_profiles[0].platform".to_string()
            }))
        );
    }

    /// 리뷰 지적: 옛 형식 항목의 오타 키는 ADR-0159 전처럼 그 키의 `UnknownKey`로 알립니다(현재 형식 필수 키 누락으로
    /// 잘못 알리지 않음).
    #[test]
    fn legacy_entry_with_an_unknown_key_reports_that_key() {
        let entry = |extra: &str| {
            root_with(vec![(
                KEY_TARGET_PROFILES.to_string(),
                ManifestNode::Sequence(vec![ManifestNode::Mapping(vec![
                    ("id".to_string(), ManifestNode::scalar("a")),
                    ("platform".to_string(), ManifestNode::scalar("web")),
                    (extra.to_string(), ManifestNode::scalar("x")),
                ])]),
            )])
        };
        assert_eq!(
            ProjectTargetProfiles::from_root(&entry("typo")),
            Err(SectionError::Schema(SchemaError::UnknownKey {
                path: "target_profiles[0].typo".to_string()
            }))
        );
        // 현재 형식에만 있는 키가 있으면 현재 형식으로 읽고 빠진 필수 키를 알립니다.
        assert_eq!(
            ProjectTargetProfiles::from_root(&entry("registry_version")),
            Err(SectionError::Schema(SchemaError::MissingField {
                path: "target_profiles[0].profile_schema_version".to_string()
            }))
        );
    }

    /// 현재 형식 writer가 쓰는 키는 모두 [`LEGACY_KEYS`]나 [`CURRENT_ONLY_KEYS`] 안에 있고, 현재 형식 항목은 옛 형식으로
    /// 판정되지 않습니다.
    #[test]
    fn current_keys_are_covered_by_the_legacy_split() {
        for profile in [
            apple("apple-desktop"),
            android("android-phone"),
            web("web-modern"),
        ] {
            let node = profile.to_node();
            assert!(!LegacyTargetProfile::matches(&node), "{node:?}");
            for (key, _) in node.as_mapping().unwrap() {
                assert!(
                    LEGACY_KEYS.contains(&key.as_str())
                        || CURRENT_ONLY_KEYS.contains(&key.as_str()),
                    "{key}"
                );
            }
        }
    }
}
