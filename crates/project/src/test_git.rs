//! 실제 Git을 쓰는 시험의 공용 실행기.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use stellar_git_porcelain::discovery::{discover_git, GitDiscoveryConfig};
use stellar_git_porcelain::runner::GitRunner;

/// 시스템 Git. 없으면 시험을 실패시킵니다. macOS의 `/usr/bin/git`은 실행할 때마다 개발자 도구를 다시 찾는 중계
/// 프로그램이라, 고른 개발자 도구의 git이 있으면 그것을 바로 씁니다.
pub(crate) fn system_git() -> PathBuf {
    let git =
        discover_git(&GitDiscoveryConfig::default()).expect("이 시험에는 시스템 Git이 필요함");
    let selected = Path::new("/var/db/xcode_select_link/usr/bin/git");
    if git == Path::new("/usr/bin/git") && selected.is_file() {
        return selected.to_path_buf();
    }
    git
}

/// 사용자·시스템 Git 설정(identity 포함)을 읽지 않는 실행기.
pub(crate) fn hermetic_runner(git: PathBuf) -> GitRunner {
    GitRunner::new(git, vec![OsString::from("PATH")], Duration::from_secs(60)).with_env_overrides(
        [
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_SYSTEM", "/dev/null"),
            ("GIT_TERMINAL_PROMPT", "0"),
        ]
        .map(|(key, value)| (OsString::from(key), OsString::from(value)))
        .to_vec(),
    )
}

/// `git init`을 실행하지 않고 빈 저장소(branch `main`)를 씁니다.
pub(crate) fn write_empty_repository(root: &Path) {
    let git = root.join(".git");
    for dir in ["objects", "refs"] {
        std::fs::create_dir_all(git.join(dir)).unwrap();
    }
    std::fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
}
