//! 프로젝트 Target Profile 만들기·바꾸기·지우기와 기본 profile 정하기(`stellar target-profile`, MCP
//! `document.propose_target_platforms`, ADR-0166 결정 4).
//!
//! `stellar.yaml`의 Target Profile 절(ADR-0159 결정 4)을 target-profile crate의 절 모델 하나로 편집합니다
//! ([`ProjectTargetProfiles`]의 `add_profile`·`recreate_legacy`·`replace_profile`·`remove`·`set_default`). 키와 값 문법은
//! 파일과 같습니다.
//!
//! - **만들기**: 앱에 내장한 최신 profile registry의 새 profile 기본값으로 만들고 그 버전으로 pin합니다
//!   (`RegistryCatalog::new_profile`). 값은 그 종류의 키(`baseline`·`capability_set_version`, `apple_platform`·
//!   `minimum_os`, `api_level`·`ui_system_version`)로 바꿉니다. Apple은 `apple_platform`이 필요합니다.
//! - **바꾸기**: 현재 형식 profile의 종류별 키만 바꿉니다. 종류·registry pin은 바꾸지 않습니다(pin 변경은 registry
//!   upgrade 흐름, IX.10.9).
//! - **옛 형식 항목**: 값을 지어낼 수 없으므로 바꾸거나 자동 변환하지 않습니다. 사용자가 만들기에 `recreate_legacy`를 주어
//!   현재 형식 값으로 다시 만들면 그 자리(저장 순서)를 바꿉니다.
//! - **기본 profile**: 첫 현재 형식 profile은 기본 profile을 암시적으로 고르지 않으므로 만들 때 기본으로 정해야 합니다.
//!
//! 쓰기([`write_target_profiles`])는 프로젝트 저장 잠금([`crate::lock`])을 잡고 `stellar.yaml`을 다시 읽어 편집한 뒤, 읽은
//! bytes hash가 그대로일 때만 씁니다(`style_defaults` 선택 쓰기와 같은 방식). 편집이 매니페스트의 뜻을 바꿀 때만 canonical
//! 텍스트로 다시 씁니다(`Manifest::write`). 뜻이 같은 편집은 쓰지 않습니다. 계획([`plan_target_profiles`])은 파일을 쓰지
//! 않습니다(CLI `--dry-run`, MCP 제안).

use std::fmt;
use std::io;
use std::path::Path;

use stellar_project::identity::parse_project_id;
use stellar_project::manifest::Manifest;
use stellar_project::root::MANIFEST_FILE;
use stellar_project::yaml::load_restricted;
use stellar_project::yaml::loader::MAX_INPUT_BYTES;
use stellar_storage::hash::ContentHash;
use stellar_storage::source_file;
use stellar_target_profile::builtin::catalog;
/// 절 모델과 편집 오류(상위 도구가 target-profile crate에 직접 의존하지 않고 결과를 읽게 함).
pub use stellar_target_profile::manifest::{ProjectTargetProfiles, SectionError};
use stellar_target_profile::node::ManifestNode;
use stellar_target_profile::profile::{TargetProfileId, TargetProfileKind};
use stellar_target_profile::registry::NewProfileKind;
use stellar_target_profile::spec::{ApplePlatform, ProfileSpec, TargetProfile};

use crate::lock::{LockError, LockPolicy, SaveLock};

/// Target Profile 편집 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetProfileEdit {
    /// 새 profile을 만듭니다.
    Add {
        /// profile id.
        id: String,
        /// 플랫폼(`web`·`apple`·`android`, 파일 `platform` 키 값).
        platform: String,
        /// 종류별 키 값(파일 키 이름, 값 문법).
        fields: Vec<(String, String)>,
        /// 기본 profile로 정하는지.
        make_default: bool,
        /// 같은 id의 옛 형식 항목을 이 profile로 다시 만드는지.
        recreate_legacy: bool,
    },
    /// 현재 형식 profile의 종류별 키 값을 바꿉니다.
    Set {
        /// profile id.
        id: String,
        /// 바꿀 키 값.
        fields: Vec<(String, String)>,
    },
    /// 항목(현재 형식·옛 형식)을 지웁니다.
    Remove {
        /// 항목 id.
        id: String,
    },
    /// 기본 profile을 정합니다.
    Default {
        /// profile id.
        id: String,
    },
}

/// Target Profile 편집 실패.
#[derive(Debug)]
pub enum TargetProfileWriteError {
    /// `stellar.yaml`을 읽거나 쓰지 못했습니다(쓰기 직전 다른 writer가 바꾼 경우 포함).
    Io(io::Error),
    /// `stellar.yaml`이 매니페스트로 읽히지 않습니다.
    Manifest(String),
    /// 편집 입력(id·플랫폼·키·값)이 잘못됐습니다.
    Input(String),
    /// 편집이 절 규칙을 어깁니다.
    Section(SectionError),
    /// 프로젝트 저장 잠금을 잡지 못했습니다.
    Lock(LockError),
}

impl TargetProfileWriteError {
    /// 안정 진단 코드.
    pub fn code(&self) -> &'static str {
        match self {
            TargetProfileWriteError::Io(_) => "manifest-io",
            TargetProfileWriteError::Manifest(_) => "manifest-invalid",
            TargetProfileWriteError::Input(_) => "target-profile-input",
            TargetProfileWriteError::Section(SectionError::UnknownProfile) => {
                "unknown-target-profile"
            }
            TargetProfileWriteError::Section(SectionError::LegacyEntry) => "legacy-target-profile",
            TargetProfileWriteError::Section(_) => "target-profile-rule",
            TargetProfileWriteError::Lock(_) => "lock",
        }
    }
}

impl fmt::Display for TargetProfileWriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TargetProfileWriteError::Io(e) => write!(f, "{MANIFEST_FILE}: {e}"),
            TargetProfileWriteError::Manifest(e) => write!(f, "{MANIFEST_FILE}: {e}"),
            TargetProfileWriteError::Input(e) => f.write_str(e),
            TargetProfileWriteError::Section(e) => write!(f, "{e}"),
            TargetProfileWriteError::Lock(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for TargetProfileWriteError {}

fn input(message: impl Into<String>) -> TargetProfileWriteError {
    TargetProfileWriteError::Input(message.into())
}

/// 편집한 절과 새 `stellar.yaml` 텍스트.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetProfilePlan {
    /// 편집 전 절.
    pub before: ProjectTargetProfiles,
    /// 편집 뒤 절.
    pub after: ProjectTargetProfiles,
    /// 새 `stellar.yaml` 텍스트(canonical). 편집 전 매니페스트와 뜻이 같으면 `None`입니다(파일을 쓰지 않음).
    pub manifest: Option<String>,
}

fn profile_id(id: &str) -> Result<TargetProfileId, TargetProfileWriteError> {
    TargetProfileId::new(id).map_err(|e| input(format!("profile id {id:?}: {e}")))
}

/// `profile`의 종류별 키를 `fields`로 바꿉니다(파일 키·값 문법, 같은 검사).
fn with_fields(
    profile: TargetProfile,
    fields: &[(String, String)],
) -> Result<TargetProfile, TargetProfileWriteError> {
    let keys = ProfileSpec::keys(profile.kind());
    let ManifestNode::Mapping(mut pairs) = profile.to_node() else {
        unreachable!("profile 노드는 매핑입니다");
    };
    for (key, value) in fields {
        if !keys.contains(&key.as_str()) {
            return Err(input(format!(
                "{key}는 {} profile에서 바꿀 수 있는 키가 아닙니다({})",
                profile.kind().name(),
                keys.join(", ")
            )));
        }
        let slot = pairs
            .iter_mut()
            .find(|(k, _)| k == key)
            .expect("종류별 키는 노드에 있음");
        slot.1 = ManifestNode::scalar(value.as_str());
    }
    TargetProfile::from_node(&ManifestNode::Mapping(pairs), "target_profiles[]")
        .map_err(|e| input(e.to_string()))
}

/// 절 `section`에 `edit`을 적용합니다(파일을 읽거나 쓰지 않음).
pub fn edit_section(
    section: &ProjectTargetProfiles,
    edit: &TargetProfileEdit,
) -> Result<ProjectTargetProfiles, TargetProfileWriteError> {
    let mut next = section.clone();
    let rule = TargetProfileWriteError::Section;
    match edit {
        TargetProfileEdit::Add {
            id,
            platform,
            fields,
            make_default,
            recreate_legacy,
        } => {
            let id = profile_id(id)?;
            let kind = match TargetProfileKind::from_name(platform) {
                Some(TargetProfileKind::Web) => NewProfileKind::Web,
                Some(TargetProfileKind::Android) => NewProfileKind::Android,
                Some(TargetProfileKind::Apple) => {
                    let name = fields
                        .iter()
                        .find(|(key, _)| key == "apple_platform")
                        .map(|(_, value)| value.as_str())
                        .ok_or_else(|| input("apple profile에는 apple_platform이 필요합니다"))?;
                    NewProfileKind::Apple(
                        ApplePlatform::from_name(name)
                            .ok_or_else(|| input(format!("모르는 apple_platform {name:?}")))?,
                    )
                }
                None => {
                    return Err(input(format!(
                        "모르는 platform {platform:?}(web·apple·android)"
                    )))
                }
            };
            let catalog = catalog().map_err(|e| input(format!("내장 profile registry: {e:?}")))?;
            let profile = with_fields(catalog.new_profile(id, kind), fields)?;
            if *recreate_legacy {
                next.recreate_legacy(profile, *make_default).map_err(rule)?;
            } else {
                next.add_profile(profile, *make_default).map_err(rule)?;
            }
        }
        TargetProfileEdit::Set { id, fields } => {
            if next.is_legacy(id) {
                return Err(rule(SectionError::LegacyEntry));
            }
            let current = next
                .get(&profile_id(id)?)
                .cloned()
                .ok_or(rule(SectionError::UnknownProfile))?;
            let changed = with_fields(current, fields)?;
            next.replace_profile(changed);
        }
        TargetProfileEdit::Remove { id } => next.remove(id).map_err(rule)?,
        TargetProfileEdit::Default { id } => {
            if next.is_legacy(id) {
                return Err(rule(SectionError::LegacyEntry));
            }
            next.set_default(profile_id(id)?).map_err(rule)?;
        }
    }
    Ok(next)
}

/// 매니페스트 `manifest`에 `edit`을 적용한 계획입니다(파일을 쓰지 않음). 바뀌었는지는 매니페스트의 뜻으로 판정합니다: 뜻이
/// 같으면 원본 텍스트가 canonical 표기가 아니어도 쓸 것이 없습니다(CLI·MCP가 같은 답, 편집과 무관한 표기만 다시 쓰지 않음).
pub fn plan_manifest(
    manifest: &Manifest,
    edit: &TargetProfileEdit,
) -> Result<TargetProfilePlan, TargetProfileWriteError> {
    let after = edit_section(&manifest.target_profiles, edit)?;
    let mut next = manifest.clone();
    next.target_profiles = after.clone();
    let written = if next == *manifest {
        None
    } else {
        Some(
            next.write()
                .map_err(|e| TargetProfileWriteError::Manifest(e.to_string()))?,
        )
    };
    Ok(TargetProfilePlan {
        before: manifest.target_profiles.clone(),
        after,
        manifest: written,
    })
}

/// `stellar.yaml`을 읽어 (매니페스트, bytes) 를 돌려줍니다. symlink가 아닌 정규 파일이어야 합니다.
fn read_manifest(root: &Path) -> Result<(Manifest, Vec<u8>), TargetProfileWriteError> {
    let path = root.join(MANIFEST_FILE);
    let meta = std::fs::symlink_metadata(&path).map_err(TargetProfileWriteError::Io)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(TargetProfileWriteError::Manifest(
            "정규 파일이어야 합니다".into(),
        ));
    }
    let bytes =
        source_file::read(&path, MAX_INPUT_BYTES as u64).map_err(TargetProfileWriteError::Io)?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| TargetProfileWriteError::Manifest("UTF-8이 아닙니다".into()))?;
    let value =
        load_restricted(text).map_err(|e| TargetProfileWriteError::Manifest(e.to_string()))?;
    let manifest = Manifest::from_yaml(&value)
        .map_err(|e| TargetProfileWriteError::Manifest(e.to_string()))?;
    if manifest.schema_version != stellar_project::manifest::CURRENT_SCHEMA_VERSION {
        return Err(TargetProfileWriteError::Manifest(format!(
            "지원하지 않는 프로젝트 schema 버전 {}",
            manifest.schema_version
        )));
    }
    Ok((manifest, bytes))
}

/// `root` 프로젝트의 `stellar.yaml`을 읽어 `edit`의 계획을 만듭니다(파일을 쓰지 않음).
pub fn plan_target_profiles(
    root: &Path,
    edit: &TargetProfileEdit,
) -> Result<TargetProfilePlan, TargetProfileWriteError> {
    let (manifest, _) = read_manifest(root)?;
    plan_manifest(&manifest, edit)
}

/// 프로젝트 저장 잠금 안에서 `edit`을 `stellar.yaml`에 씁니다(모듈 문서). 바뀌는 것이 없으면 파일을 쓰지 않습니다.
pub fn write_target_profiles(
    root: &Path,
    edit: &TargetProfileEdit,
    lock: &LockPolicy,
) -> Result<TargetProfilePlan, TargetProfileWriteError> {
    let root = std::fs::canonicalize(root).map_err(TargetProfileWriteError::Io)?;
    let _guard = match lock {
        LockPolicy::Required { dir } => {
            let (manifest, _) = read_manifest(&root)?;
            let project = parse_project_id(&manifest.project.id).ok_or_else(|| {
                TargetProfileWriteError::Manifest(format!(
                    "project.id {}가 UUID가 아닙니다",
                    manifest.project.id
                ))
            })?;
            Some(
                SaveLock::try_acquire(dir, project, &root)
                    .map_err(TargetProfileWriteError::Lock)?,
            )
        }
        LockPolicy::None => None,
    };
    let (manifest, bytes) = read_manifest(&root)?;
    let plan = plan_manifest(&manifest, edit)?;
    if let Some(text) = &plan.manifest {
        source_file::write_checked(
            &root.join(MANIFEST_FILE),
            text.as_bytes(),
            Some(ContentHash::compute(&bytes)),
            MAX_INPUT_BYTES as u64,
        )
        .map_err(TargetProfileWriteError::Io)?;
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{scaffold_project, TempDir};

    fn add(id: &str, platform: &str, fields: &[(&str, &str)], default: bool) -> TargetProfileEdit {
        TargetProfileEdit::Add {
            id: id.into(),
            platform: platform.into(),
            fields: fields
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            make_default: default,
            recreate_legacy: false,
        }
    }

    fn read(root: &Path) -> String {
        std::fs::read_to_string(root.join(MANIFEST_FILE)).unwrap()
    }

    /// 검증 기준(ADR-0166 결정 4): 만들기·바꾸기·기본 정하기·지우기가 `stellar.yaml`의 절만 바꾸고, 다시 읽은 절이 같으며,
    /// 규칙을 어기는 편집과 dry-run은 파일을 바꾸지 않습니다.
    #[test]
    fn edits_write_only_the_target_profile_section() {
        let dir = TempDir::new("target-profile-write");
        let root = dir.path.join("project");
        scaffold_project(&root);
        let none = LockPolicy::None;
        let original = read(&root);
        // 첫 profile은 기본으로 정해야 합니다(암시적 기본 없음). 실패하면 파일은 그대로입니다.
        let error =
            write_target_profiles(&root, &add("web", "web", &[], false), &none).unwrap_err();
        assert_eq!(error.code(), "target-profile-rule");
        assert_eq!(read(&root), original);
        // 계획(dry-run)은 쓰지 않습니다.
        let plan =
            plan_target_profiles(&root, &add("web", "web", &[("baseline", "2025")], true)).unwrap();
        assert!(plan.manifest.is_some());
        assert_eq!(read(&root), original);
        write_target_profiles(
            &root,
            &add("web", "web", &[("baseline", "2025")], true),
            &none,
        )
        .unwrap();
        write_target_profiles(
            &root,
            &add("phone", "apple", &[("apple_platform", "ios")], false),
            &none,
        )
        .unwrap();
        let written = read(&root);
        assert!(written.contains("baseline: \"2025\""), "{written}");
        assert!(written.contains("default_target_profile: web"), "{written}");
        assert!(written.contains("apple_platform: ios"), "{written}");
        // 다시 읽은 매니페스트의 절이 계획과 같습니다.
        let (manifest, _) = read_manifest(&root).unwrap();
        assert_eq!(manifest.target_profiles.len(), 2);
        // 바꾸기: 종류별 키만, 잘못된 키·값은 거부합니다.
        write_target_profiles(
            &root,
            &TargetProfileEdit::Set {
                id: "phone".into(),
                fields: vec![("minimum_os".into(), "27.1".into())],
            },
            &none,
        )
        .unwrap();
        assert!(read(&root).contains("minimum_os: \"27.1\""));
        for fields in [
            vec![("baseline".to_string(), "2024".to_string())],
            vec![("minimum_os".to_string(), "x".to_string())],
        ] {
            let before = read(&root);
            let error = write_target_profiles(
                &root,
                &TargetProfileEdit::Set {
                    id: "phone".into(),
                    fields,
                },
                &none,
            )
            .unwrap_err();
            assert_eq!(error.code(), "target-profile-input", "{error}");
            assert_eq!(read(&root), before);
        }
        // 기본 profile 바꾸기와 지우기.
        let error = write_target_profiles(
            &root,
            &TargetProfileEdit::Remove { id: "web".into() },
            &none,
        )
        .unwrap_err();
        assert_eq!(error.code(), "target-profile-rule");
        write_target_profiles(
            &root,
            &TargetProfileEdit::Default { id: "phone".into() },
            &none,
        )
        .unwrap();
        write_target_profiles(
            &root,
            &TargetProfileEdit::Remove { id: "web".into() },
            &none,
        )
        .unwrap();
        let (manifest, _) = read_manifest(&root).unwrap();
        assert_eq!(
            manifest
                .target_profiles
                .default_id()
                .map(TargetProfileId::as_str),
            Some("phone")
        );
        // 같은 편집을 다시 하면 바뀌는 것이 없어 파일을 쓰지 않습니다.
        let plan = write_target_profiles(
            &root,
            &TargetProfileEdit::Default { id: "phone".into() },
            &none,
        )
        .unwrap();
        assert!(plan.manifest.is_none());
    }

    /// 검증 기준(ADR-0159 결정 4, ADR-0166 결정 4): 옛 형식 항목은 값을 바꾸거나 기본으로 정하지 않고, 같은 id로 다시 만들
    /// 때만 그 자리를 현재 형식으로 바꿉니다.
    #[test]
    fn legacy_entries_are_recreated_not_converted() {
        let dir = TempDir::new("target-profile-legacy");
        let root = dir.path.join("project");
        scaffold_project(&root);
        let text = read(&root).replace(
            "target_profiles: []",
            "target_profiles:\n  -\n    id: old-web\n    platform: web\n    baseline: \"2020\"",
        );
        assert_ne!(text, read(&root), "fixture가 빈 목록을 씀");
        std::fs::write(root.join(MANIFEST_FILE), &text).unwrap();
        let none = LockPolicy::None;
        for edit in [
            TargetProfileEdit::Set {
                id: "old-web".into(),
                fields: vec![("baseline".into(), "2024".into())],
            },
            TargetProfileEdit::Default {
                id: "old-web".into(),
            },
            add("old-web", "web", &[], true),
        ] {
            let error = write_target_profiles(&root, &edit, &none).unwrap_err();
            assert_eq!(error.code(), "legacy-target-profile", "{edit:?}: {error}");
            assert_eq!(read(&root), text);
        }
        let recreate = TargetProfileEdit::Add {
            id: "old-web".into(),
            platform: "web".into(),
            fields: vec![("baseline".into(), "2024".into())],
            make_default: true,
            recreate_legacy: true,
        };
        let plan = write_target_profiles(&root, &recreate, &none).unwrap();
        assert!(!plan.after.has_legacy());
        let written = read(&root);
        assert!(written.contains("profile_schema_version"), "{written}");
        assert!(
            written.contains("default_target_profile: old-web"),
            "{written}"
        );
    }
}
