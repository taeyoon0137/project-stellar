//! Git executable 탐색 (IV.3.1).
//!
//! 탐색 우선순위는 (1) 사용자 지정 **절대** 경로, (2) 알려진 시스템 경로, (3) `PATH` 디렉터리
//! 순서입니다. **shell을 거치지 않고** 경로를 직접 만들어 존재를 확인합니다(shell 해석·`which`
//! 호출 없음).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Git 실행 파일 이름(플랫폼별).
#[cfg(windows)]
pub const GIT_BINARY: &str = "git.exe";
/// Git 실행 파일 이름(플랫폼별).
#[cfg(not(windows))]
pub const GIT_BINARY: &str = "git";

/// 알려진 시스템 Git 경로(우선순위 순서, macOS).
#[cfg(target_os = "macos")]
const KNOWN_SYSTEM_PATHS: &[&str] = &[
    "/usr/bin/git",
    "/usr/local/bin/git",
    "/opt/homebrew/bin/git",
    "/Library/Developer/CommandLineTools/usr/bin/git",
    "/Applications/Xcode.app/Contents/Developer/usr/bin/git",
];

/// 알려진 시스템 Git 경로(우선순위 순서, Windows).
#[cfg(windows)]
const KNOWN_SYSTEM_PATHS: &[&str] = &[
    r"C:\Program Files\Git\cmd\git.exe",
    r"C:\Program Files\Git\bin\git.exe",
    r"C:\Program Files (x86)\Git\cmd\git.exe",
];

/// 알려진 시스템 Git 경로(기타 unix).
#[cfg(all(unix, not(target_os = "macos")))]
const KNOWN_SYSTEM_PATHS: &[&str] = &["/usr/bin/git", "/usr/local/bin/git"];

/// Git 탐색 설정.
#[derive(Debug, Clone, Default)]
pub struct GitDiscoveryConfig {
    /// 사용자 지정 절대 경로(있으면 최우선). 절대 경로가 아니면 무시합니다.
    pub user_path: Option<PathBuf>,
}

/// 우선순위 순서의 후보 경로 목록을 만듭니다(존재 검사 전).
///
/// 순서: 사용자 지정 절대 경로 → 알려진 시스템 경로 → `PATH` 각 디렉터리에 Git 이름을 붙인 경로.
pub fn git_candidates(config: &GitDiscoveryConfig, path_env: Option<&OsStr>) -> Vec<PathBuf> {
    let mut out = Vec::new();

    // 1. 사용자 지정 절대 경로(절대 경로일 때만).
    if let Some(user) = &config.user_path {
        if user.is_absolute() {
            out.push(user.clone());
        }
    }

    // 2. 알려진 시스템 경로.
    for known in KNOWN_SYSTEM_PATHS {
        out.push(PathBuf::from(known));
    }

    // 3. PATH 디렉터리 + Git 이름.
    if let Some(path_env) = path_env {
        for dir in std::env::split_paths(path_env) {
            out.push(dir.join(GIT_BINARY));
        }
    }

    out
}

/// 후보 중 처음으로 존재하는 경로를 고릅니다(존재 검사는 주입).
pub fn select_existing(candidates: &[PathBuf], exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    candidates.iter().find(|p| exists(p)).cloned()
}

/// 실제 파일시스템으로 Git executable을 탐색합니다(없으면 `None`).
pub fn discover_git(config: &GitDiscoveryConfig) -> Option<PathBuf> {
    let path_env = std::env::var_os("PATH");
    let candidates = git_candidates(config, path_env.as_deref());
    select_existing(&candidates, |p| p.is_file())
}
