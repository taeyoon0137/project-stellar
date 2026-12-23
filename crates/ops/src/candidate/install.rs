//! merge driver 등록 (XXIV.2.3, ADR-0081 결정 9).
//!
//! 사용자가 명시적으로 부른 등록 명령만 이 함수를 씁니다. 저장소 로컬 config(`merge.stellar.name`·
//! `merge.stellar.driver`)와 프로젝트 `.gitattributes`의 한 줄만 바꾸며, 전역·시스템 config는 포트에 쓰기 동작이 없어
//! 바꿀 수 없습니다. 같은 값이 이미 있으면 아무것도 쓰지 않습니다(멱등).

use std::fmt;
use std::path::{Path, PathBuf};

use stellar_storage::hash::ContentHash;
use stellar_storage::source_file;

use super::component_file::COMPONENT_SOURCE_PATTERN;
use super::git_port::{GitPortError, MergeGit};

/// `.gitattributes`의 merge driver 이름.
pub const DRIVER_NAME: &str = "stellar";
/// `merge.<이름>.name` 값.
pub const DRIVER_DESCRIPTION: &str = "Stellar semantic merge";
/// `.gitattributes` 크기 상한.
const MAX_ATTRIBUTES_BYTES: u64 = 1024 * 1024;

/// 등록 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallReport {
    /// 새로 쓰거나 바꾼 저장소 로컬 config key.
    pub config_changed: Vec<String>,
    /// `.gitattributes` 경로.
    pub attributes_path: PathBuf,
    /// `.gitattributes`에 줄을 더했는지.
    pub attributes_added: bool,
    /// 등록한 driver 명령.
    pub driver: String,
}

/// 등록 실패. 실패 전에 쓴 항목은 보고에 남지 않으므로 다시 실행하면 이어서 맞춥니다(멱등).
#[derive(Debug)]
pub enum InstallError {
    /// 프로젝트 루트(`stellar.yaml`)가 아님.
    NotProject,
    /// Git 실패.
    Git(GitPortError),
    /// `.gitattributes` 입출력 실패.
    Io(std::io::Error),
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InstallError::NotProject => {
                f.write_str("stellar.yaml이 있는 프로젝트 루트가 필요합니다")
            }
            InstallError::Git(e) => write!(f, "{e}"),
            InstallError::Io(e) => write!(f, ".gitattributes를 쓸 수 없습니다: {e}"),
        }
    }
}

impl std::error::Error for InstallError {}

/// 프로젝트 `.gitattributes`에 더하는 컴포넌트 원본 줄.
pub fn attributes_line() -> String {
    format!("{COMPONENT_SOURCE_PATTERN} merge={DRIVER_NAME}")
}

/// 프로젝트 `.gitattributes`에 더하는 줄 전체: 텍스트 원본 경로(ADR-0113 결정 5), 컴포넌트 interface·추가 root 문서
/// 경로(ADR-0145 결정 4)와 컴포넌트 원본 줄. 컴포넌트 줄이 마지막입니다.
pub fn attributes_lines() -> Vec<String> {
    crate::merge_text::ATTRIBUTE_PATTERNS
        .iter()
        .chain(&crate::git_merge_sources::ATTRIBUTE_PATTERNS)
        .map(|pattern| format!("{pattern} merge={DRIVER_NAME}"))
        .chain(std::iter::once(attributes_line()))
        .collect()
}

/// driver를 저장소 로컬에 등록합니다. `driver_command`는 Git이 shell로 실행할 명령(`… %O %A %B %P`)입니다.
pub fn install_driver(
    git: &dyn MergeGit,
    project: &Path,
    driver_command: &str,
) -> Result<InstallReport, InstallError> {
    if !project.join("stellar.yaml").is_file() {
        return Err(InstallError::NotProject);
    }
    let mut changed = Vec::new();
    // driver 명령을 이름보다 먼저 씁니다. `merge.stellar.name`만 있고 `merge.stellar.driver`가 없으면 Git은
    // `merge=stellar` 파일이 걸린 병합을 "custom merge driver stellar lacks command line"으로 아예 멈춥니다(Git 2.54
    // 실험, ADR-0153 개정). 이름 쓰기가 실패해 driver만 남으면 Git은 driver를 그대로 씁니다.
    for (key, value) in [
        (format!("merge.{DRIVER_NAME}.driver"), driver_command),
        (format!("merge.{DRIVER_NAME}.name"), DRIVER_DESCRIPTION),
    ] {
        let current = git.local_config(project, &key).map_err(InstallError::Git)?;
        if current.as_deref() != Some(value) {
            git.set_local_config(project, &key, value)
                .map_err(InstallError::Git)?;
            changed.push(key);
        }
    }
    let attributes_path = project.join(".gitattributes");
    let existing = match source_file::read(&attributes_path, MAX_ATTRIBUTES_BYTES) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(InstallError::Io(e)),
    };
    // Use the lossy text only to look for the line. Writing keeps bytes that are not UTF-8.
    let text = existing
        .as_deref()
        .map(String::from_utf8_lossy)
        .unwrap_or_default();
    let missing: Vec<String> = attributes_lines()
        .into_iter()
        .filter(|line| !text.lines().any(|l| l.trim() == line))
        .collect();
    let present = missing.is_empty();
    if !present {
        let mut next = existing.clone().unwrap_or_default();
        if !next.is_empty() && !next.ends_with(b"\n") {
            next.push(b'\n');
        }
        for line in &missing {
            next.extend_from_slice(line.as_bytes());
            next.push(b'\n');
        }
        let expected = existing.as_deref().map(ContentHash::compute);
        source_file::write_checked(&attributes_path, &next, expected, MAX_ATTRIBUTES_BYTES)
            .map_err(InstallError::Io)?;
    }
    Ok(InstallReport {
        config_changed: changed,
        attributes_path,
        attributes_added: !present,
        driver: driver_command.to_owned(),
    })
}
