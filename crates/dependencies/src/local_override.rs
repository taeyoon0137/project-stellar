//! local path override 매핑 (XV.6.1).
//!
//! 사용 프로젝트 `stellar.yaml`의 의존성 entry에 있는 `local_override`는 그 logical name을 로컬
//! Stellar 프로젝트 root로 매핑합니다(아키텍처 30.1 "로컬 개발 시 로컬 경로나 worktree override").
//! 상대 경로는 사용 프로젝트 root 기준이며, 결과 root는 사용 프로젝트 자신이나 그 내부일 수
//! 없습니다(자기 참조·프로젝트 안 의존성 checkout 금지, XV.3.1). library 매니페스트의 전이 선언에
//! 있는 override는 사용하지 않습니다(resolver가 무시).
//!
//! 매핑 단계(XV.6.1)의 위치 검사는 lexical 정규화 기준입니다. 대상 검증(XV.6.2,
//! [`validate_local_override`])은 symlink를 해석한 실제 경로로 위치를 다시 확인하고, ProjectProbe로
//! 일반 Git 저장소·손상 매니페스트·다른 library id를 거부합니다.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Component, Path, PathBuf};

use crate::declaration::{DependencyDeclaration, LibraryId, LocalOverridePath, LogicalName};
use crate::entry_validation::{LibraryProbeFailure, LibraryProjectValidator};
use crate::node::{invalid, join, SchemaError, ValueError};

/// logical name 하나의 override 대상.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalOverrideRoot {
    /// 선언 경로(원문).
    pub declared: LocalOverridePath,
    /// 사용 프로젝트 root 기준으로 lexical 정규화한 절대 경로.
    pub root: PathBuf,
}

/// logical name → override 대상.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalOverrideMap {
    overrides: BTreeMap<LogicalName, LocalOverrideRoot>,
}

impl LocalOverrideMap {
    /// override 대상 조회.
    pub fn get(&self, name: &LogicalName) -> Option<&LocalOverrideRoot> {
        self.overrides.get(name)
    }

    /// 모든 override(이름 순).
    pub fn iter(&self) -> impl Iterator<Item = (&LogicalName, &LocalOverrideRoot)> {
        self.overrides.iter()
    }

    /// override 수.
    pub fn len(&self) -> usize {
        self.overrides.len()
    }

    /// 비어 있는지.
    pub fn is_empty(&self) -> bool {
        self.overrides.is_empty()
    }
}

/// `..`·`.`을 lexical로 접습니다(파일 시스템을 읽지 않음).
fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// 사용 프로젝트 선언에서 override 매핑을 만들고 검증합니다.
///
/// `project_root`는 사용 프로젝트 root의 절대 경로입니다. 같은 logical name의 override가 두 번
/// 있으면 오류입니다(XV.1.3 중복 이름 판정과 일치).
pub fn local_overrides(
    declarations: &[DependencyDeclaration],
    project_root: &Path,
) -> Result<LocalOverrideMap, SchemaError> {
    let project = lexical_normalize(project_root);
    let mut map = LocalOverrideMap::default();
    for d in declarations {
        let Some(declared) = &d.local_override else {
            continue;
        };
        let path = join(&join("dependencies", d.name.as_str()), "local_override");
        let mut target = if declared.is_absolute() {
            PathBuf::from("/")
        } else {
            project.clone()
        };
        for part in declared.components() {
            target.push(part);
        }
        let target = lexical_normalize(&target);
        if target.starts_with(&project) {
            return Err(invalid(&path, ValueError::OverrideInsideProject));
        }
        if map.overrides.contains_key(&d.name) {
            return Err(invalid(&path, ValueError::Inconsistent));
        }
        map.overrides.insert(
            d.name.clone(),
            LocalOverrideRoot {
                declared: declared.clone(),
                root: target,
            },
        );
    }
    Ok(map)
}

/// local override 대상 거부 사유(XV.6.2). 경로 원문은 담지 않습니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalOverrideRejection {
    /// 대상 경로가 없거나 읽을 수 없음.
    Unavailable {
        /// io 오류 종류.
        kind: std::io::ErrorKind,
    },
    /// symlink 해석 후 사용 프로젝트 root 자신·내부를 가리킴.
    InsideProject,
    /// 일반 Git 저장소 또는 Stellar 프로젝트가 아님.
    NotAStellarProject,
    /// 대상 매니페스트 손상.
    CorruptManifest,
    /// 대상의 `project.id`가 선언한 library id와 다름.
    LibraryIdMismatch {
        /// 선언한 id.
        expected: LibraryId,
        /// 대상의 id.
        found: LibraryId,
    },
}

impl fmt::Display for LocalOverrideRejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LocalOverrideRejection::Unavailable { kind } => {
                write!(f, "local override 대상을 읽을 수 없습니다: {kind:?}")
            }
            LocalOverrideRejection::InsideProject => {
                f.write_str("local override가 사용 프로젝트 안을 가리킵니다(symlink 해석 후)")
            }
            LocalOverrideRejection::NotAStellarProject => {
                f.write_str("local override 대상이 Stellar 프로젝트가 아닙니다(일반 Git 저장소)")
            }
            LocalOverrideRejection::CorruptManifest => {
                f.write_str("local override 대상 매니페스트가 손상되었습니다")
            }
            LocalOverrideRejection::LibraryIdMismatch { expected, found } => write!(
                f,
                "local override 대상의 library id가 다릅니다: 선언 {expected}, 실제 {found}"
            ),
        }
    }
}

impl std::error::Error for LocalOverrideRejection {}

/// 검증을 통과한 local override 대상. [`validate_local_override`]만 만들 수 있습니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedLocalOverride {
    root: PathBuf,
    library_id: LibraryId,
    schema_version: u32,
}

impl ValidatedLocalOverride {
    /// symlink를 해석한 대상 root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 대상 library id.
    pub fn library_id(&self) -> LibraryId {
        self.library_id
    }

    /// 대상 매니페스트 schema version.
    pub fn schema_version(&self) -> u32 {
        self.schema_version
    }
}

/// local override 대상을 검증합니다(XV.6.2).
///
/// 1. 대상과 사용 프로젝트 root를 canonicalize(symlink 해석)하고 대상이 프로젝트 자신·내부면 거부.
/// 2. ProjectProbe로 일반 Git 저장소·손상 매니페스트 거부.
/// 3. probe `project.id`가 선언 library id와 다르면 거부.
pub fn validate_local_override(
    target: &LocalOverrideRoot,
    project_root: &Path,
    expected: LibraryId,
    validator: &mut dyn LibraryProjectValidator,
) -> Result<ValidatedLocalOverride, LocalOverrideRejection> {
    let unavailable = |e: std::io::Error| LocalOverrideRejection::Unavailable { kind: e.kind() };
    let root = std::fs::canonicalize(&target.root).map_err(unavailable)?;
    let project = std::fs::canonicalize(project_root).map_err(unavailable)?;
    if root.starts_with(&project) {
        return Err(LocalOverrideRejection::InsideProject);
    }
    let probed = validator.probe(&root).map_err(|failure| match failure {
        LibraryProbeFailure::NotAStellarProject => LocalOverrideRejection::NotAStellarProject,
        LibraryProbeFailure::CorruptManifest => LocalOverrideRejection::CorruptManifest,
        LibraryProbeFailure::Io { kind } => LocalOverrideRejection::Unavailable { kind },
    })?;
    if probed.project_id != expected {
        return Err(LocalOverrideRejection::LibraryIdMismatch {
            expected,
            found: probed.project_id,
        });
    }
    Ok(ValidatedLocalOverride {
        root,
        library_id: probed.project_id,
        schema_version: probed.schema_version,
    })
}
