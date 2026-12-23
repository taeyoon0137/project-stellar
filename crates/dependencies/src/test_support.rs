//! 테스트 공용 도구(테스트 빌드 전용).
//!
//! drop 시 삭제되는 임시 디렉터리와, 머신 전역 Git 설정과 무관하게 실제 `git`을 실행하는
//! [`SystemGit`]을 제공합니다. 시스템 Git이 없으면 관련 테스트는 실패합니다.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::declaration::RepositoryUrl;
use crate::git::{GitCommandOutput, GitCommandRunner, GitInvocationError};
use crate::mirror::{RepositoryKey, RepositoryKeyer};

/// 테스트용 keyed identifier: key와 repository 비교 키에 대한 FNV-1a 64(암호학적 아님).
pub(crate) struct FnvKeyer {
    key: u64,
}

impl FnvKeyer {
    pub(crate) fn new(key: u64) -> FnvKeyer {
        FnvKeyer { key }
    }
}

impl RepositoryKeyer for FnvKeyer {
    fn repository_key(&self, repository: &RepositoryUrl) -> RepositoryKey {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let comparison = repository.comparison_key();
        for b in self.key.to_le_bytes().iter().chain(comparison.as_bytes()) {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        RepositoryKey::from_hex(&format!("{h:016x}")).expect("16자리 hex")
    }
}

/// drop 시 삭제되는 임시 디렉터리.
pub(crate) struct TempDir {
    path: PathBuf,
}

impl TempDir {
    /// `tag`를 이름에 넣은 고유 임시 디렉터리를 만듭니다.
    pub(crate) fn new(tag: &str) -> TempDir {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("stellar-deps-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("임시 디렉터리 생성");
        // macOS `/var` → `/private/var` 차이를 없애 경로 비교를 안정화합니다.
        let path = std::fs::canonicalize(&path).expect("canonicalize");
        TempDir { path }
    }

    /// 디렉터리 경로.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// PATH에서 `git` 실행 파일을 찾습니다. macOS의 `/usr/bin/git`은 실행할 때마다 개발자 도구를 다시 찾는 중계
/// 프로그램이라, 고른 개발자 도구의 git이 있으면 그것을 바로 씁니다.
fn find_git() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let git = std::env::split_paths(&path)
        .map(|dir| dir.join("git"))
        .find(|candidate| candidate.is_file())?;
    let selected = Path::new("/var/db/xcode_select_link/usr/bin/git");
    if git == Path::new("/usr/bin/git") && selected.is_file() {
        return Some(selected.to_path_buf());
    }
    Some(git)
}

/// hermetic 시스템 Git 실행기.
pub(crate) struct SystemGit {
    git: PathBuf,
    home: PathBuf,
}

impl SystemGit {
    /// 시스템 Git 실행기를 만듭니다. `home`은 HOME으로 쓸 디렉터리입니다. Git이 없으면 테스트를 실패시킵니다.
    pub(crate) fn new(home: &Path) -> SystemGit {
        SystemGit {
            git: find_git()
                .expect("실제 Git fixture 테스트에는 시스템 git이 필요합니다(PATH에 없음)"),
            home: home.to_path_buf(),
        }
    }

    fn spawn(
        &self,
        args: &[OsString],
        cwd: &Path,
        input: Option<&[u8]>,
    ) -> Result<GitCommandOutput, GitInvocationError> {
        use std::io::Write;
        use std::process::Stdio;

        let mut command = Command::new(&self.git);
        command
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.home)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "C")
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|_| GitInvocationError::Spawn)?;
        // 자식이 출력하며 읽는 경우의 교착을 피하려고 stdin은 별도 thread로 쓰고 닫습니다.
        let writer = match (input, child.stdin.take()) {
            (Some(bytes), Some(mut pipe)) => {
                let bytes = bytes.to_vec();
                Some(std::thread::spawn(move || {
                    let _ = pipe.write_all(&bytes);
                }))
            }
            _ => None,
        };
        let output = child
            .wait_with_output()
            .map_err(|_| GitInvocationError::Spawn)?;
        if let Some(writer) = writer {
            let _ = writer.join();
        }
        Ok(GitCommandOutput {
            exit_code: output.status.code(),
            stdout: output.stdout,
            stderr: output.stderr,
        })
    }
}

impl GitCommandRunner for SystemGit {
    fn run_git(
        &mut self,
        args: &[OsString],
        cwd: &Path,
    ) -> Result<GitCommandOutput, GitInvocationError> {
        self.spawn(args, cwd, None)
    }

    fn run_git_with_input(
        &mut self,
        args: &[OsString],
        cwd: &Path,
        input: &[u8],
    ) -> Result<GitCommandOutput, GitInvocationError> {
        self.spawn(args, cwd, Some(input))
    }
}

/// 테스트용 결정적 32바이트 digest(FNV-1a 64 네 줄기, **암호학적 아님** — 운영은 storage SHA-256).
pub(crate) struct FakeSha256;

impl crate::cache_entry::Sha256Digest for FakeSha256 {
    fn sha256(&self, bytes: &[u8]) -> [u8; 32] {
        let mut out = [0u8; 32];
        for (lane, chunk) in out.chunks_mut(8).enumerate() {
            let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ (lane as u64).wrapping_mul(0x9e37_79b9);
            for b in bytes {
                h ^= u64::from(*b);
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
            h ^= bytes.len() as u64;
            chunk.copy_from_slice(&h.to_le_bytes());
        }
        out
    }
}
