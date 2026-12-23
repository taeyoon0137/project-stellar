//! 프로젝트 root 검증기 (IV.2.2).
//!
//! 유효한 Stellar 프로젝트 root는 **같은 경로**에 `stellar.yaml`과 Git 링크(`.git` 디렉터리
//! 또는 gitfile)가 모두 있어야 합니다. `.git`이 상위 경로에만 있는 하위 폴더는 root가 아닙니다
//! (이 검증기는 상위로 거슬러 올라가지 않습니다).
//!
//! 본 검증기는 **존재 여부와 동일 경로**만 확인합니다. `stellar.yaml` 내용 파싱은 IV.5가
//! 담당합니다. 일반 Git repo지만 매니페스트가 없는 경우의 사용자 안내 거부는
//! [`classify_project_open`](IV.2.4)이 담당합니다.

use std::path::Path;

/// root에 있는 Git 링크 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitLink {
    /// `.git` 디렉터리(일반 repo).
    Directory,
    /// `.git` gitfile(linked worktree·submodule 등).
    GitFile,
}

/// root 검증 실패 사유.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootError {
    /// 같은 경로에 `stellar.yaml`이 없음.
    MissingManifest,
    /// 같은 경로에 `.git`(디렉터리·gitfile)이 없음.
    MissingGit,
}

impl std::fmt::Display for RootError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RootError::MissingManifest => f.write_str("같은 경로에 stellar.yaml이 없습니다"),
            RootError::MissingGit => {
                f.write_str("같은 경로에 .git(디렉터리 또는 gitfile)이 없습니다")
            }
        }
    }
}

impl std::error::Error for RootError {}

/// 매니페스트 파일 이름.
pub const MANIFEST_FILE: &str = "stellar.yaml";
/// Git 링크 이름.
pub const GIT_LINK: &str = ".git";

/// 주어진 경로가 유효한 Stellar 프로젝트 root인지 검증합니다.
///
/// `stellar.yaml`이 없으면 `MissingManifest`, 같은 경로에 `.git`이 없으면 `MissingGit`을
/// 반환합니다. 둘 다 있으면 Git 링크 종류를 반환합니다.
pub fn validate_project_root(path: &Path) -> Result<GitLink, RootError> {
    if !path.join(MANIFEST_FILE).is_file() {
        return Err(RootError::MissingManifest);
    }
    let git = path.join(GIT_LINK);
    if git.is_dir() {
        Ok(GitLink::Directory)
    } else if git.is_file() {
        Ok(GitLink::GitFile)
    } else {
        Err(RootError::MissingGit)
    }
}

/// 프로젝트 열기 분류 거부 사유 (IV.2.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenError {
    /// `.git`은 있지만 `stellar.yaml`이 없음 → Stellar 프로젝트가 아님(자동 변환 안 함).
    NotAStellarProject,
    /// `.git`이 없어 Git 저장소가 아님.
    NotARepository,
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenError::NotAStellarProject => f.write_str(
                "Git 저장소이지만 stellar.yaml이 없어 Stellar 프로젝트가 아닙니다. \
                 자동 변환은 지원하지 않습니다.",
            ),
            OpenError::NotARepository => f.write_str(".git이 없어 Git 저장소가 아닙니다."),
        }
    }
}

impl std::error::Error for OpenError {}

/// 경로를 Stellar 프로젝트로 열 수 있는지 분류합니다(IV.2.4).
///
/// 유효하면 [`GitLink`]를, 일반 Git repo지만 매니페스트가 없으면 [`OpenError::NotAStellarProject`],
/// Git repo가 아니면 [`OpenError::NotARepository`]를 반환합니다. **자동 변환을 하지 않습니다**
/// (파일을 만들거나 고치지 않음).
pub fn classify_project_open(path: &Path) -> Result<GitLink, OpenError> {
    let manifest = path.join(MANIFEST_FILE).is_file();
    let git = path.join(GIT_LINK);
    let git_kind = if git.is_dir() {
        Some(GitLink::Directory)
    } else if git.is_file() {
        Some(GitLink::GitFile)
    } else {
        None
    };
    match (manifest, git_kind) {
        (true, Some(kind)) => Ok(kind),
        (false, Some(_)) => Err(OpenError::NotAStellarProject),
        (_, None) => Err(OpenError::NotARepository),
    }
}
