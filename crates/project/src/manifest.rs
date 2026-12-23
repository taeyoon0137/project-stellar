//! `stellar.yaml` 매니페스트 데이터 모델 (IV.1.1).
//!
//! 사용자가 관리하는 프로젝트 설정과 의존성 선언을 표현합니다(기술 아키텍처 20장). 본 모듈은
//! 데이터 구조와 [`YamlValue`] 사이의 변환(`to_yaml`/`from_yaml`)을 정의합니다. 텍스트 파싱은
//! IV.1.2 제한 loader, canonical 기록은 IV.1.5 writer가 담당합니다.
//!
//! 필수 최상위 필드: `schema_version`, `project`, `target_profiles`, `dependencies`.
//! 선택 최상위 필드: `default_target_profile`(현재 형식 Target Profile이 있으면 필수), `style_defaults`(활성 기본값 세트
//! 이름, ADR-0082 결정 4, ADR-0086). `style_defaults`가 없으면 `css`입니다. 알 수 없는 키는 거부합니다(제한 스키마).
//!
//! `target_profiles`·`default_target_profile` 절의 형식은 Target Profile 모델(IX.10.3, `stellar-target-profile`의
//! [`ProjectTargetProfiles`]) 하나입니다(ADR-0159 결정 4). 이 모듈은 두 키를 형식 중립 트리로 바꿔 그 모델로 검증·기록합니다.
//! ADR-0159 전 형식 항목(`id`·`platform`·`minimum_os`·`baseline` 자유 문자열)은 [`LegacyTargetProfile`]로 읽어 그대로
//! 다시 씁니다.
//!
//! `dependencies` 절의 entry 스키마는 의존성 모델(XV.1.1, `stellar-dependencies`)이 정의합니다:
//! logical name(매핑 키), `source`(Git), `library_id`, `repository`, `version`(tag 스칼라 또는
//! `{branch: ...}`·`{commit: ...}`), 선택 `local_override`(XV.6.1). 이 모듈은 [`YamlValue`]를
//! 형식 중립 트리로 바꿔([`crate::manifest_node`]) 그 모델로 검증·기록하므로 `stellar.yaml`
//! 의존성 형식은 하나뿐입니다.
//!
//! ```yaml
//! dependencies:
//!   design-system:
//!     source: git
//!     library_id: 0195c530-3acd-7bc1-8414-c213f61cb965
//!     repository: git@github.com:example/design-system.git
//!     version: v2.4.0
//!   icons:
//!     source: git
//!     library_id: 0195c530-3acd-7bc1-8414-c213f61cb966
//!     repository: https://example.com/icons.git
//!     version:
//!       branch: main
//!     local_override: ../icons
//! ```

use std::path::Path;

use stellar_dependencies::declaration::{dependencies_from_node, dependencies_to_node};
use stellar_dependencies::local_override::{local_overrides, LocalOverrideMap};
use stellar_dependencies::node::{SchemaError, ValueError};
use stellar_dependencies::validation::{validate_declarations, DeclarationReport};

use stellar_target_profile::manifest::{
    SectionError, KEY_DEFAULT_TARGET_PROFILE, KEY_TARGET_PROFILES,
};
use stellar_target_profile::node::{
    ManifestNode as ProfileNode, SchemaError as ProfileSchemaError,
};

use crate::manifest_node::{node_to_yaml, yaml_to_node, NodeConversionError, MAX_NODE_DEPTH};
use crate::yaml::YamlValue;

/// 의존성 선언 entry(XV.1.1 모델). `stellar.yaml` `dependencies` 절의 유일한 표현입니다.
pub use stellar_dependencies::declaration::DependencyDeclaration as Dependency;
/// `stellar.yaml` Target Profile 절(ADR-0159 결정 4)과 그 항목.
pub use stellar_target_profile::manifest::{EntryRef, LegacyTargetProfile, ProjectTargetProfiles};
/// 현재 형식 Target Profile 항목(IX.10.2).
pub use stellar_target_profile::spec::TargetProfile;

/// 현재 매니페스트 스키마 버전.
pub const CURRENT_SCHEMA_VERSION: u32 = 1;

/// 매니페스트 파싱 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManifestError {
    /// 필수 필드 누락.
    MissingField {
        /// 누락된 필드의 경로(예: `project.id`).
        path: String,
    },
    /// 타입 불일치.
    WrongType {
        /// 필드 경로.
        path: String,
        /// 기대한 종류(`mapping`/`sequence`/`scalar`).
        expected: &'static str,
    },
    /// `schema_version`가 음이 아닌 정수가 아님.
    InvalidSchemaVersion {
        /// 원본 값.
        value: String,
    },
    /// 알 수 없는 키(제한 스키마).
    UnknownKey {
        /// 키가 나타난 경로.
        path: String,
    },
    /// 의존성 선언 값 규칙 위반(XV.1.1). 입력 값은 담지 않습니다(XV.1.4).
    InvalidValue {
        /// 필드 경로(예: `dependencies.design-system.library_id`).
        path: String,
        /// 위반한 규칙.
        error: ValueError,
    },
    /// 컨테이너 중첩 깊이 초과.
    TooDeep {
        /// 상한을 넘은 위치.
        path: String,
    },
    /// `style_defaults` 값이 세트 이름 형식이 아닙니다.
    InvalidStyleDefaults {
        /// 원본 값.
        value: String,
    },
    /// Target Profile 절의 값·규칙 위반(값 형식, id 중복, 개수 상한, 기본 profile). 입력 값은 담지 않습니다.
    TargetProfiles(SectionError),
}

impl From<SectionError> for ManifestError {
    fn from(error: SectionError) -> ManifestError {
        // 구조 오류는 매니페스트의 다른 절과 같은 종류로 알립니다.
        match error {
            SectionError::Schema(ProfileSchemaError::MissingField { path }) => {
                ManifestError::MissingField { path }
            }
            SectionError::Schema(ProfileSchemaError::WrongType { path, expected }) => {
                ManifestError::WrongType { path, expected }
            }
            SectionError::Schema(ProfileSchemaError::UnknownKey { path }) => {
                ManifestError::UnknownKey { path }
            }
            other => ManifestError::TargetProfiles(other),
        }
    }
}

impl From<SchemaError> for ManifestError {
    fn from(error: SchemaError) -> ManifestError {
        match error {
            SchemaError::MissingField { path } => ManifestError::MissingField { path },
            SchemaError::WrongType { path, expected } => {
                ManifestError::WrongType { path, expected }
            }
            SchemaError::UnknownKey { path } => ManifestError::UnknownKey { path },
            SchemaError::InvalidValue { path, error } => {
                ManifestError::InvalidValue { path, error }
            }
        }
    }
}

impl From<NodeConversionError> for ManifestError {
    fn from(error: NodeConversionError) -> ManifestError {
        match error {
            NodeConversionError::NonScalarKey { path } => ManifestError::WrongType {
                path: format!("{path} 키"),
                expected: "scalar",
            },
            NodeConversionError::TooDeep { path } => ManifestError::TooDeep { path },
        }
    }
}

impl std::fmt::Display for ManifestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ManifestError::MissingField { path } => write!(f, "필수 필드 누락: {path}"),
            ManifestError::WrongType { path, expected } => {
                write!(f, "타입 불일치: {path}는 {expected}여야 합니다")
            }
            ManifestError::InvalidSchemaVersion { value } => {
                write!(f, "schema_version가 음이 아닌 정수가 아닙니다: {value}")
            }
            ManifestError::UnknownKey { path } => write!(f, "알 수 없는 키: {path}"),
            ManifestError::InvalidValue { path, error } => {
                write!(f, "잘못된 값({path}): {error}")
            }
            ManifestError::TooDeep { path } => write!(f, "중첩 깊이 상한 초과: {path}"),
            ManifestError::InvalidStyleDefaults { value } => {
                write!(f, "style_defaults 값 {value}은 세트 이름 형식이 아닙니다")
            }
            ManifestError::TargetProfiles(error) => write!(f, "Target Profile 절 오류: {error}"),
        }
    }
}

impl std::error::Error for ManifestError {}

/// 프로젝트 식별 정보.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectMeta {
    /// 프로젝트 ID(UUID 텍스트, StableId 매핑은 IV.2.3).
    pub id: String,
    /// 사람이 읽는 이름.
    pub name: String,
}

/// `stellar.yaml` 매니페스트.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    /// 스키마 버전.
    pub schema_version: u32,
    /// 프로젝트 정보.
    pub project: ProjectMeta,
    /// Target Profile 절(`target_profiles`와 `default_target_profile`, 저장 순서 보존, ADR-0159 결정 4).
    pub target_profiles: ProjectTargetProfiles,
    /// 의존성 선언(저장 순서 보존, XV.1.1 모델).
    pub dependencies: Vec<Dependency>,
    /// 활성 기본값 세트 이름(`style_defaults`). `None`이면 `css`입니다(ADR-0082 결정 4).
    pub style_defaults: Option<String>,
}

impl Manifest {
    /// 매니페스트를 [`YamlValue`] 트리로 변환합니다(키 순서 고정).
    pub fn to_yaml(&self) -> YamlValue {
        let top: Vec<(YamlValue, YamlValue)> = vec![
            (
                YamlValue::scalar("schema_version"),
                YamlValue::scalar(self.schema_version.to_string()),
            ),
            (
                YamlValue::scalar("project"),
                YamlValue::Mapping(vec![
                    (
                        YamlValue::scalar("id"),
                        YamlValue::scalar(self.project.id.clone()),
                    ),
                    (
                        YamlValue::scalar("name"),
                        YamlValue::scalar(self.project.name.clone()),
                    ),
                ]),
            ),
        ];
        let mut top = top;
        // `target_profiles` 다음에 (있으면) `default_target_profile`.
        for (key, value) in self.target_profiles.to_entries() {
            top.push((YamlValue::scalar(key), profile_node_to_yaml(&value)));
        }
        top.push((
            YamlValue::scalar("dependencies"),
            node_to_yaml(&dependencies_to_node(&self.dependencies)),
        ));
        if let Some(name) = &self.style_defaults {
            top.push((
                YamlValue::scalar("style_defaults"),
                YamlValue::scalar(name.clone()),
            ));
        }
        YamlValue::Mapping(top)
    }

    /// 의존성 선언 충돌을 검사합니다(XV.1.3: 같은 logical name 중복, 같은 LibraryId 다른 선택자,
    /// 다른 LibraryId 같은 repository). 스키마 검증([`Manifest::from_yaml`])과 별개의 의미 검사라
    /// 프로젝트 열기를 막지 않고 진단으로 보고합니다.
    pub fn validate_dependencies(&self) -> DeclarationReport {
        validate_declarations(&self.dependencies)
    }

    /// `local_override`를 logical name → 로컬 프로젝트 root로 매핑합니다(XV.6.1).
    ///
    /// `project_root`는 이 매니페스트가 있는 사용 프로젝트 root의 절대 경로입니다. 대상이 사용
    /// 프로젝트 자신·내부이거나 같은 이름 override가 두 번이면 경로와 함께 거부합니다.
    pub fn local_overrides(&self, project_root: &Path) -> Result<LocalOverrideMap, ManifestError> {
        Ok(local_overrides(&self.dependencies, project_root)?)
    }

    /// 매니페스트를 loader 제한을 강제하며 canonical 텍스트로 기록합니다.
    ///
    /// 제한 loader가 다시 읽지 못할 출력(같은 이름의 의존성 → 중복 키, `<<` 이름, 크기·선읽기 상한
    /// 초과)은 텍스트를 만들지 않고 [`WriteError`](crate::yaml::WriteError)로 거부합니다.
    pub fn write(&self) -> Result<String, crate::yaml::WriteError> {
        crate::yaml::write_canonical_checked(&self.to_yaml())
    }

    /// [`YamlValue`] 트리에서 매니페스트를 만듭니다. 알 수 없는 키와 타입 불일치를 거부합니다.
    pub fn from_yaml(value: &YamlValue) -> Result<Manifest, ManifestError> {
        let top = expect_mapping(value, "<root>")?;
        reject_unknown_keys(
            top,
            "<root>",
            &[
                "schema_version",
                "project",
                KEY_TARGET_PROFILES,
                KEY_DEFAULT_TARGET_PROFILE,
                "dependencies",
                "style_defaults",
            ],
        )?;

        let schema_version = parse_schema_version(require(value, "schema_version")?)?;
        let project = parse_project(require(value, "project")?)?;
        require(value, KEY_TARGET_PROFILES)?;
        let target_profiles = parse_target_profiles(value)?;
        let dependencies = parse_dependencies(require(value, "dependencies")?)?;
        let style_defaults = match value.get("style_defaults") {
            None => None,
            Some(node) => {
                let name = expect_scalar(node, "style_defaults")?;
                if !stellar_document::css::style_defaults::is_valid_set_name(name) {
                    return Err(ManifestError::InvalidStyleDefaults {
                        value: name.to_string(),
                    });
                }
                Some(name.to_string())
            }
        };

        Ok(Manifest {
            schema_version,
            project,
            target_profiles,
            dependencies,
            style_defaults,
        })
    }
}

/// Target Profile 절 노드를 YAML 값으로 바꿉니다. 입력은 [`ProjectTargetProfiles::to_entries`]가 만든 고정 깊이(3 이하)
/// 트리뿐입니다.
fn profile_node_to_yaml(node: &ProfileNode) -> YamlValue {
    match node {
        ProfileNode::Scalar(text) => YamlValue::Scalar(text.clone()),
        ProfileNode::Sequence(items) => {
            YamlValue::Sequence(items.iter().map(profile_node_to_yaml).collect())
        }
        ProfileNode::Mapping(pairs) => YamlValue::Mapping(
            pairs
                .iter()
                .map(|(key, value)| (YamlValue::scalar(key.clone()), profile_node_to_yaml(value)))
                .collect(),
        ),
    }
}

/// YAML 값을 Target Profile 형식 중립 트리로 1:1 바꿉니다(스칼라는 문자열 그대로, 매핑 키는 스칼라만, 깊이는
/// [`MAX_NODE_DEPTH`]까지 — 의존성 절 변환([`yaml_to_node`])과 같은 규칙).
fn yaml_to_profile_node(
    value: &YamlValue,
    path: &str,
    depth: usize,
) -> Result<ProfileNode, ManifestError> {
    let enter = || {
        if depth + 1 > MAX_NODE_DEPTH {
            Err(ManifestError::TooDeep {
                path: path.to_string(),
            })
        } else {
            Ok(depth + 1)
        }
    };
    Ok(match value {
        YamlValue::Scalar(text) => ProfileNode::Scalar(text.clone()),
        YamlValue::Sequence(items) => {
            let depth = enter()?;
            ProfileNode::Sequence(
                items
                    .iter()
                    .enumerate()
                    .map(|(index, item)| {
                        yaml_to_profile_node(item, &format!("{path}[{index}]"), depth)
                    })
                    .collect::<Result<_, _>>()?,
            )
        }
        YamlValue::Mapping(pairs) => {
            let depth = enter()?;
            let mut out = Vec::with_capacity(pairs.len());
            for (key, child) in pairs {
                let name = key.as_scalar().ok_or_else(|| ManifestError::WrongType {
                    path: format!("{path} 키"),
                    expected: "scalar",
                })?;
                out.push((
                    name.to_string(),
                    yaml_to_profile_node(child, &format!("{path}.{name}"), depth)?,
                ));
            }
            ProfileNode::Mapping(out)
        }
    })
}

fn require<'a>(value: &'a YamlValue, key: &str) -> Result<&'a YamlValue, ManifestError> {
    value.get(key).ok_or_else(|| ManifestError::MissingField {
        path: key.to_string(),
    })
}

fn expect_mapping<'a>(
    value: &'a YamlValue,
    path: &str,
) -> Result<&'a [(YamlValue, YamlValue)], ManifestError> {
    value.as_mapping().ok_or_else(|| ManifestError::WrongType {
        path: path.to_string(),
        expected: "mapping",
    })
}

fn expect_scalar<'a>(value: &'a YamlValue, path: &str) -> Result<&'a str, ManifestError> {
    value.as_scalar().ok_or_else(|| ManifestError::WrongType {
        path: path.to_string(),
        expected: "scalar",
    })
}

fn reject_unknown_keys(
    pairs: &[(YamlValue, YamlValue)],
    parent: &str,
    allowed: &[&str],
) -> Result<(), ManifestError> {
    for (key, _) in pairs {
        let Some(name) = key.as_scalar() else {
            return Err(ManifestError::WrongType {
                path: format!("{parent} 키"),
                expected: "scalar",
            });
        };
        if !allowed.contains(&name) {
            return Err(ManifestError::UnknownKey {
                path: join(parent, name),
            });
        }
    }
    Ok(())
}

fn parse_schema_version(value: &YamlValue) -> Result<u32, ManifestError> {
    let text = expect_scalar(value, "schema_version")?;
    // 엄격 정수 해석(IV.1.4): 암묵 타입 추론 없이 canonical base-10만 허용.
    // 부호·소수점·공백·leading-zero(`01`)·진법 접두·`yes` 등은 거부(`0`은 허용).
    crate::yaml::scalar::parse_u32(text).ok_or_else(|| ManifestError::InvalidSchemaVersion {
        value: text.to_string(),
    })
}

fn parse_project(value: &YamlValue) -> Result<ProjectMeta, ManifestError> {
    let pairs = expect_mapping(value, "project")?;
    reject_unknown_keys(pairs, "project", &["id", "name"])?;
    let id = expect_scalar(require(value, "id").map_err(at("project"))?, "project.id")?;
    let name = expect_scalar(
        require(value, "name").map_err(at("project"))?,
        "project.name",
    )?;
    Ok(ProjectMeta {
        id: id.to_string(),
        name: name.to_string(),
    })
}

/// 최상위 매핑의 `target_profiles`·`default_target_profile` 두 키를 Target Profile 모델로 읽습니다(ADR-0159 결정 4).
fn parse_target_profiles(root: &YamlValue) -> Result<ProjectTargetProfiles, ManifestError> {
    let mut pairs = Vec::new();
    for key in [KEY_TARGET_PROFILES, KEY_DEFAULT_TARGET_PROFILE] {
        if let Some(value) = root.get(key) {
            pairs.push((key.to_string(), yaml_to_profile_node(value, key, 0)?));
        }
    }
    Ok(ProjectTargetProfiles::from_root(&ProfileNode::Mapping(
        pairs,
    ))?)
}

fn parse_dependencies(value: &YamlValue) -> Result<Vec<Dependency>, ManifestError> {
    // 의존성 entry 스키마는 의존성 모델 하나가 정의합니다(XV.1.1). 같은 logical name 중복은
    // 보존하고 판정은 XV.1.3 validation이 합니다(제한 loader는 중복 키를 이미 거부합니다).
    let node = yaml_to_node(value, "dependencies")?;
    Ok(dependencies_from_node(&node)?)
}

fn join(parent: &str, child: &str) -> String {
    format!("{parent}.{child}")
}

/// `require`가 반환한 누락 오류의 경로 앞에 부모 경로를 붙입니다.
fn at(parent: &'static str) -> impl Fn(ManifestError) -> ManifestError {
    move |err| match err {
        ManifestError::MissingField { path } => ManifestError::MissingField {
            path: join(parent, &path),
        },
        other => other,
    }
}
