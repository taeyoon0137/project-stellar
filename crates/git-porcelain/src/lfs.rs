//! Git LFS 설치 감지 (XIII.7.1).
//!
//! 시스템 Git 환경에서 `git lfs version`을 실행해 Git LFS 설치 상태와 버전을 읽습니다. Git이
//! 실제로 찾는 `git-lfs`(exec-path·PATH의 dashed external command)를 그대로 쓰므로, Stellar가 LFS
//! executable 경로를 직접 추측하지 않습니다.
//!
//! - 종료 코드 0 + `git-lfs/<major>.<minor>[.<patch>] ...` → [`LfsInstallation::Installed`].
//! - 종료 코드 0이지만 형식이 다름 → [`LfsInstallation::Unrecognized`](raw 보존).
//! - 비영 종료(예: `git: 'lfs' is not a git command`) → [`LfsInstallation::NotInstalled`]
//!   (종료 코드·stderr 보존). stderr 문구는 locale에 따라 달라지므로 해석하지 않습니다.
//!
//! 저장소 안에서 실행하면 LFS 미설치 시 저장소 config의 `alias.lfs`가 실행될 수 있으므로, probe는
//! 저장소가 아닌 중립 디렉터리(시스템 임시 디렉터리)에서 실행합니다.

use std::path::Path;

/// `git check-attr`로 경로 속성 읽기(XIII.7.2~).
pub mod attr;

/// import 후 LFS 권고 경고(XIII.7.2).
pub mod advice;

/// 사용자 승인 후 `git lfs track` 적용(XIII.7.3).
pub mod track;

/// 기존 이력 LFS 변환 미지원(XIII.7.4).
pub mod migrate;

/// LFS pointer만 있는 asset 진단(XIII.7.5).
pub mod pointer;

use crate::runner::{argv, GitOutput, GitRunError, GitRunner};

/// Git LFS 버전과 raw output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LfsVersion {
    /// major.
    pub major: u32,
    /// minor.
    pub minor: u32,
    /// patch(없으면 0).
    pub patch: u32,
    /// `git lfs version`의 raw stdout(trim).
    pub raw: String,
}

/// Git LFS 설치 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LfsInstallation {
    /// 설치되어 있고 버전을 읽음.
    Installed {
        /// 확인된 버전.
        version: LfsVersion,
    },
    /// 설치되어 있지 않거나 실행할 수 없음(`git lfs version` 비영 종료).
    NotInstalled {
        /// 종료 코드(시그널 종료면 `None`).
        exit_code: Option<i32>,
        /// stderr 원시 바이트(진단용 보존).
        stderr: Vec<u8>,
    },
    /// 종료 코드 0이지만 `git-lfs/<version>` 형식이 아님.
    Unrecognized {
        /// raw stdout(trim, lossy).
        raw: String,
    },
}

impl LfsInstallation {
    /// 설치되어 버전을 읽었는지.
    pub fn is_installed(&self) -> bool {
        matches!(self, LfsInstallation::Installed { .. })
    }
}

/// `git lfs version` 출력에서 major.minor.patch를 파싱합니다(형식 불일치는 `None`).
///
/// 예: `git-lfs/3.8.1 (GitHub; darwin arm64; go 1.27.3)` → `(3, 8, 1)`,
/// `git-lfs/3.5` → `(3, 5, 0)`.
pub fn parse_lfs_version_output(raw: &str) -> Option<(u32, u32, u32)> {
    let rest = raw.trim().strip_prefix("git-lfs/")?;
    let token = rest.split_whitespace().next()?;
    let mut parts = token.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = match parts.next() {
        Some(p) => p.parse().ok()?,
        None => 0,
    };
    Some((major, minor, patch))
}

/// `git lfs version` 실행 결과를 설치 상태로 분류합니다.
pub fn classify_lfs_output(output: &GitOutput) -> LfsInstallation {
    if !output.success() {
        return LfsInstallation::NotInstalled {
            exit_code: output.exit_code,
            stderr: output.stderr.clone(),
        };
    }
    let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
    match parse_lfs_version_output(&raw) {
        Some((major, minor, patch)) => LfsInstallation::Installed {
            version: LfsVersion {
                major,
                minor,
                patch,
                raw,
            },
        },
        None => LfsInstallation::Unrecognized { raw },
    }
}

/// 시스템 Git 환경에서 `git lfs version`을 실행해 LFS 설치 상태를 읽습니다(중립 cwd).
pub fn probe_lfs(runner: &GitRunner) -> Result<LfsInstallation, GitRunError> {
    probe_lfs_in(runner, &std::env::temp_dir())
}

/// 지정한 중립 디렉터리에서 저장소 탐색을 끈 채 `git lfs version`을 실행합니다.
fn probe_lfs_in(runner: &GitRunner, neutral_cwd: &Path) -> Result<LfsInstallation, GitRunError> {
    let output = runner
        .isolated_from_repositories(neutral_cwd)
        .run(&argv(["lfs", "version"]), neutral_cwd)?;
    Ok(classify_lfs_output(&output))
}
