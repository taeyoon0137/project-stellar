//! Git capability probe (XIV.1.3).
//!
//! 시스템 Git이 제공하는 기능을 [`GitCapabilities`]로 기록합니다. 초기 UI가 쓰지 않는 기능도
//! capability로만 저장하며, 기능 사용 여부 결정은 호출자가 합니다.
//!
//! - Git 내장 기능(porcelain v2, pathspec-from-file, `update-index --index-info`, worktree)은
//!   `git --version`(IV.3.2 parser)의 버전과 기능 도입 버전표로 판정합니다. 도움말 문구처럼
//!   locale·버전마다 바뀌는 출력은 해석하지 않습니다.
//! - LFS는 Git 버전과 무관한 별도 도구이므로 `git lfs version` 실행 결과로 판정합니다.
//!
//! probe는 **중립 디렉터리**(시스템 임시 디렉터리)에서 [`GitRunner::isolated_from_repositories`]로
//! 저장소 탐색을 끈 채(`GIT_DIR`=null device, `GIT_CEILING_DIRECTORIES`) 실행합니다. 저장소 config를
//! 읽으면 LFS 미설치 시 저장소 config의 alias가 실행될 수 있기 때문입니다. 임시 디렉터리가 우연히
//! 저장소 안에 있어도 그 저장소를 발견하지 않습니다.

use std::path::Path;

use crate::command::{GitCommandFailure, GitCommandResult};
use crate::lfs::classify_lfs_output;
use crate::runner::{argv, GitOutput, GitRunError, GitRunner};
use crate::version::{parse_git_version_output, GitVersion};

/// 기록하는 Git capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum GitCapability {
    /// `git status --porcelain=v2`.
    StatusPorcelainV2,
    /// `--pathspec-from-file`(add·reset·commit·rm 등).
    PathspecFromFile,
    /// `git update-index --index-info`.
    UpdateIndexIndexInfo,
    /// `git worktree`(add·`list --porcelain`).
    Worktree,
    /// Git LFS(`git lfs`) 사용 가능.
    Lfs,
}

impl GitCapability {
    /// 정의된 모든 capability(고정 순서).
    pub const ALL: [GitCapability; 5] = [
        GitCapability::StatusPorcelainV2,
        GitCapability::PathspecFromFile,
        GitCapability::UpdateIndexIndexInfo,
        GitCapability::Worktree,
        GitCapability::Lfs,
    ];

    /// 안정적인 이름(진단·저장용).
    pub fn as_str(self) -> &'static str {
        match self {
            GitCapability::StatusPorcelainV2 => "status-porcelain-v2",
            GitCapability::PathspecFromFile => "pathspec-from-file",
            GitCapability::UpdateIndexIndexInfo => "update-index-index-info",
            GitCapability::Worktree => "worktree",
            GitCapability::Lfs => "lfs",
        }
    }

    /// Git 내장 기능의 최소 도입 버전(major, minor, patch). LFS는 별도 도구라 `None`.
    ///
    /// - porcelain v2: Git 2.11.0.
    /// - pathspec-from-file: 2.25에서 일부 명령, 2.26에서 rm·stash까지 확장 → 보수적으로 2.26.0.
    /// - `update-index --index-info`: Git 1.x부터 존재 → 보수적으로 2.0.0.
    /// - worktree: `git worktree`는 2.5, 기계 판독용 `list --porcelain`은 2.7 → 2.7.0.
    pub fn min_git_version(self) -> Option<(u32, u32, u32)> {
        match self {
            GitCapability::StatusPorcelainV2 => Some((2, 11, 0)),
            GitCapability::PathspecFromFile => Some((2, 26, 0)),
            GitCapability::UpdateIndexIndexInfo => Some((2, 0, 0)),
            GitCapability::Worktree => Some((2, 7, 0)),
            GitCapability::Lfs => None,
        }
    }
}

/// probe한 Git capability 기록.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCapabilities {
    version: GitVersion,
    supported: Vec<GitCapability>,
}

impl GitCapabilities {
    /// 버전과 LFS 사용 가능 여부로 capability를 판정합니다.
    pub fn from_version(version: GitVersion, lfs_available: bool) -> GitCapabilities {
        let current = (version.major, version.minor, version.patch);
        let supported = GitCapability::ALL
            .into_iter()
            .filter(|cap| match cap.min_git_version() {
                Some(min) => current >= min,
                None => lfs_available,
            })
            .collect();
        GitCapabilities { version, supported }
    }

    /// `git --version`과 `git lfs version`의 원시 출력에서 capability를 판정합니다.
    pub fn from_outputs(
        version_output: &GitOutput,
        lfs_output: &GitOutput,
    ) -> Result<GitCapabilities, CapabilityProbeError> {
        let result = GitCommandResult::from(version_output.clone())
            .require_success()
            .map_err(CapabilityProbeError::VersionFailed)?;
        let raw = result.stdout_lossy().trim().to_string();
        let (major, minor, patch) = parse_git_version_output(&raw)
            .ok_or_else(|| CapabilityProbeError::VersionUnparseable { raw: raw.clone() })?;
        let version = GitVersion {
            major,
            minor,
            patch,
            raw,
        };
        Ok(GitCapabilities::from_version(
            version,
            lfs_available_from_output(lfs_output),
        ))
    }

    /// probe한 Git 버전.
    pub fn version(&self) -> &GitVersion {
        &self.version
    }

    /// capability 지원 여부.
    pub fn supports(&self, capability: GitCapability) -> bool {
        self.supported.contains(&capability)
    }

    /// 지원하는 capability 목록([`GitCapability::ALL`] 순서).
    pub fn supported(&self) -> &[GitCapability] {
        &self.supported
    }
}

/// `git lfs version` 결과가 LFS 사용 가능을 뜻하는지(종료 코드 0 + `git-lfs/<version>` 출력).
///
/// 판정은 LFS 설치 감지(XIII.7.1, [`classify_lfs_output`])와 같은 기준을 씁니다.
pub fn lfs_available_from_output(output: &GitOutput) -> bool {
    classify_lfs_output(output).is_installed()
}

/// capability probe 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CapabilityProbeError {
    /// Git 실행 실패(spawn·timeout 등).
    Run(GitRunError),
    /// `git --version` 비영 종료.
    VersionFailed(GitCommandFailure),
    /// `git --version` 출력 파싱 불가(raw 보존).
    VersionUnparseable {
        /// raw stdout(trim).
        raw: String,
    },
}

impl std::fmt::Display for CapabilityProbeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CapabilityProbeError::Run(e) => write!(f, "Git 실행 실패: {e}"),
            CapabilityProbeError::VersionFailed(e) => write!(f, "{e}"),
            CapabilityProbeError::VersionUnparseable { raw } => {
                write!(f, "Git 버전 파싱 불가: {raw:?}")
            }
        }
    }
}

impl std::error::Error for CapabilityProbeError {}

/// 시스템 Git의 capability를 probe합니다(중립 디렉터리에서 `--version`, `lfs version` 실행).
pub fn probe_git_capabilities(runner: &GitRunner) -> Result<GitCapabilities, CapabilityProbeError> {
    probe_git_capabilities_in(runner, &std::env::temp_dir())
}

/// 지정한 중립 디렉터리에서 저장소 탐색을 끈 채 capability를 probe합니다.
fn probe_git_capabilities_in(
    runner: &GitRunner,
    neutral_cwd: &Path,
) -> Result<GitCapabilities, CapabilityProbeError> {
    let runner = runner.isolated_from_repositories(neutral_cwd);
    let version_output = runner
        .run(&argv(["--version"]), neutral_cwd)
        .map_err(CapabilityProbeError::Run)?;
    let lfs_output = runner
        .run(&argv(["lfs", "version"]), neutral_cwd)
        .map_err(CapabilityProbeError::Run)?;
    GitCapabilities::from_outputs(&version_output, &lfs_output)
}
