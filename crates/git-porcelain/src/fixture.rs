//! Git 통합 fixture harness (XIV.14.1).
//!
//! 임시 디렉터리에 **local bare 저장소**(`remote.git`)와 그것을 `origin`으로 둔 **working 저장소**
//! (`work`)를 만듭니다. Git 통합 corpus(XIV.14.*)와 상위 crate 테스트가 공유합니다. 빈 저장소의 파일은 직접
//! 쓰므로 만드는 데 Git process를 띄우지 않고, commit 등 그 뒤 동작만 시스템 Git으로 실행합니다.
//!
//! - **네트워크 없음**: `GIT_ALLOW_PROTOCOL=file`로 Git이 local file 전송 외 프로토콜(https·ssh·git)을
//!   거부합니다. 원격은 항상 fixture 안의 bare 저장소 경로입니다.
//! - **hermetic**: `GIT_CONFIG_GLOBAL`·`GIT_CONFIG_SYSTEM`을 null device로, `GIT_CONFIG_NOSYSTEM=1`,
//!   `GIT_ATTR_NOSYSTEM=1`, `GIT_TERMINAL_PROMPT=0`, `HOME`을 fixture root로 둡니다. 머신 전역 설정
//!   (alias·hook·filter·`init.defaultBranch`)이 결과를 바꾸지 않습니다. 환경 allowlist는 `PATH`뿐입니다.
//! - **결정론**: object format `sha1`, branch `main`, `core.autocrlf=false`, 고정 author/committer와
//!   commit마다 1분씩 증가하는 고정 시각을 씁니다. 같은 내용은 어느 장비에서 만들어도 같은 commit ID가
//!   나옵니다.
//!
//! 기본값이 꺼진 `test-support` feature(또는 이 crate의 unit test)에서만 빌드됩니다. 다른 crate는
//! `[dev-dependencies]`에서만 켭니다.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::discovery::{discover_git, GitDiscoveryConfig};
use crate::object::ObjectId;
use crate::runner::{argv, GitOutput, GitRunError, GitRunner, NULL_DEVICE};
use crate::trust::{GatedGitRunner, GitTrust};

/// 첫 commit 시각(2026-01-01T00:00:00Z, Unix seconds).
const BASE_EPOCH: u64 = 1_767_225_600;

/// 고정 author·committer 이름.
const FIXTURE_NAME: &str = "Stellar Fixture";

/// 고정 author·committer email.
const FIXTURE_EMAIL: &str = "fixture@stellar.invalid";

/// fixture 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FixtureError {
    /// 파일 시스템 작업 실패.
    Io {
        /// 작업 이름.
        op: &'static str,
        /// io 오류 종류.
        kind: std::io::ErrorKind,
    },
    /// Git 실행 실패(spawn·timeout).
    Run(GitRunError),
    /// Git 비영 종료.
    Git {
        /// 실행한 argv(lossy).
        command: String,
        /// 종료 코드.
        exit_code: Option<i32>,
        /// stderr(lossy).
        stderr: String,
    },
    /// Git 출력 형식 오류.
    Parse(&'static str),
    /// 잘못된 fixture 입력(빈 경로·절대 경로·`..`).
    InvalidInput(&'static str),
}

impl std::fmt::Display for FixtureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FixtureError::Io { op, kind } => write!(f, "fixture {op} 실패: {kind:?}"),
            FixtureError::Run(e) => write!(f, "{e}"),
            FixtureError::Git {
                command,
                exit_code,
                stderr,
            } => write!(f, "fixture git {command} 실패({exit_code:?}): {stderr}"),
            FixtureError::Parse(what) => write!(f, "fixture 출력 해석 실패: {what}"),
            FixtureError::InvalidInput(what) => write!(f, "잘못된 fixture 입력: {what}"),
        }
    }
}

impl std::error::Error for FixtureError {}

fn io(op: &'static str) -> impl Fn(std::io::Error) -> FixtureError {
    move |e| FixtureError::Io { op, kind: e.kind() }
}

/// 임시 local bare 저장소 + working 저장소 fixture(drop 시 삭제).
#[derive(Debug)]
pub struct GitFixture {
    root: PathBuf,
    bare: PathBuf,
    work: PathBuf,
    runner: GitRunner,
    clock: AtomicU64,
}

/// fixture가 쓸 Git. macOS의 `/usr/bin/git`은 실행마다 선택된 개발자 도구를 찾아 다시 실행하는 연결 프로그램이라
/// 느리므로, 그것이 실행할 Git을 바로 씁니다. 없으면 제품과 같은 탐색을 합니다.
pub(crate) fn fixture_git() -> Option<PathBuf> {
    let selected = PathBuf::from("/var/db/xcode_select_link/usr/bin/git");
    if cfg!(target_os = "macos") && selected.is_file() {
        return Some(selected);
    }
    discover_git(&GitDiscoveryConfig::default())
}

/// fixture 실행기(hermetic 환경, 네트워크 프로토콜 차단).
fn fixture_runner(git: PathBuf, home: &Path) -> GitRunner {
    let pairs = [
        ("GIT_CONFIG_GLOBAL", OsStr::new(NULL_DEVICE)),
        ("GIT_CONFIG_SYSTEM", OsStr::new(NULL_DEVICE)),
        ("GIT_CONFIG_NOSYSTEM", OsStr::new("1")),
        ("GIT_ATTR_NOSYSTEM", OsStr::new("1")),
        ("GIT_TERMINAL_PROMPT", OsStr::new("0")),
        ("GIT_ALLOW_PROTOCOL", OsStr::new("file")),
        ("HOME", home.as_os_str()),
        ("GIT_AUTHOR_NAME", OsStr::new(FIXTURE_NAME)),
        ("GIT_AUTHOR_EMAIL", OsStr::new(FIXTURE_EMAIL)),
        ("GIT_COMMITTER_NAME", OsStr::new(FIXTURE_NAME)),
        ("GIT_COMMITTER_EMAIL", OsStr::new(FIXTURE_EMAIL)),
    ];
    GitRunner::new(git, vec![OsString::from("PATH")], Duration::from_secs(60)).with_env_overrides(
        pairs
            .iter()
            .map(|(k, v)| (OsString::from(k), v.to_os_string()))
            .collect(),
    )
}

/// `parent` 아래 새 고유 디렉터리를 만듭니다.
fn unique_dir(parent: &Path, tag: &str) -> Result<PathBuf, FixtureError> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    for _ in 0..64 {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = parent.join(format!("stellar-fixture-{tag}-{}-{n}", std::process::id()));
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io("임시 디렉터리 생성")(e)),
        }
    }
    Err(FixtureError::Io {
        op: "임시 디렉터리 생성",
        kind: std::io::ErrorKind::AlreadyExists,
    })
}

/// fixture 안 상대 경로 검증(빈 경로·절대 경로·`.`·`..`·`.git` 거부).
fn relative(path: &str) -> Result<&Path, FixtureError> {
    if crate::snapshot::materialize::validate_snapshot_path(path.as_bytes()).is_err() {
        return Err(FixtureError::InvalidInput("fixture 상대 경로"));
    }
    Ok(Path::new(path))
}

/// `git init`과 같은 빈 저장소(branch `main`, object format `sha1`)를 `git_dir`에 직접 씁니다.
fn write_repository(git_dir: &Path, config: &str) -> Result<(), FixtureError> {
    for dir in ["objects/info", "objects/pack", "refs/heads", "refs/tags"] {
        std::fs::create_dir_all(git_dir.join(dir)).map_err(io("저장소 디렉터리 생성"))?;
    }
    std::fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").map_err(io("HEAD 쓰기"))?;
    std::fs::write(git_dir.join("config"), config).map_err(io("config 쓰기"))
}

/// 저장소 로컬 config. `origin`이 있으면 그 경로를 원격으로 둡니다.
fn config_text(bare: bool, origin: Option<&Path>) -> Result<String, FixtureError> {
    let mac = cfg!(target_os = "macos");
    let mut text = format!(
        "[core]\n\trepositoryformatversion = 0\n\tfilemode = {}\n\tbare = {bare}\n\tignorecase = {mac}\n\t\
         precomposeunicode = {mac}\n",
        cfg!(unix)
    );
    if let Some(origin) = origin {
        let url = origin
            .to_str()
            .ok_or(FixtureError::InvalidInput("UTF-8 임시 경로"))?
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        text.push_str(&format!(
            "\tlogallrefupdates = true\n\tautocrlf = false\n\tsafecrlf = false\n\
             [commit]\n\tgpgsign = false\n[tag]\n\tgpgsign = false\n\
             [remote \"origin\"]\n\turl = \"{url}\"\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n"
        ));
    }
    Ok(text)
}

fn oid_of(output: &GitOutput) -> Result<ObjectId, FixtureError> {
    let raw = output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout);
    ObjectId::from_hex_bytes(raw).ok_or(FixtureError::Parse("object ID"))
}

impl GitFixture {
    /// 시스템 Git을 찾아 fixture를 만듭니다. Git이 없으면 `Ok(None)`(호출 테스트는 건너뜀).
    pub fn with_system_git(tag: &str) -> Result<Option<GitFixture>, FixtureError> {
        match fixture_git() {
            Some(git) => GitFixture::new(git, tag).map(Some),
            None => Ok(None),
        }
    }

    /// `git` executable로 시스템 임시 디렉터리 아래 fixture를 만듭니다.
    ///
    /// `remote.git`(bare, `main`)과 `work`(`origin` = `remote.git`, 로컬 config 고정)를 만들며 commit은
    /// 아직 없습니다.
    pub fn new(git: PathBuf, tag: &str) -> Result<GitFixture, FixtureError> {
        let root = unique_dir(&std::env::temp_dir(), tag)?;
        let bare = root.join("remote.git");
        let work = root.join("work");
        let home = root.join("home");
        let fixture = GitFixture {
            runner: fixture_runner(git, &home),
            root,
            bare,
            work,
            clock: AtomicU64::new(0),
        };
        std::fs::create_dir_all(&home).map_err(io("디렉터리 생성"))?;
        write_repository(&fixture.bare, &config_text(true, None)?)?;
        write_repository(
            &fixture.work.join(".git"),
            &config_text(false, Some(&fixture.bare))?,
        )?;
        Ok(fixture)
    }

    /// fixture root(drop 시 삭제).
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// local bare 저장소 경로(`origin`).
    pub fn bare(&self) -> &Path {
        &self.bare
    }

    /// working 저장소 경로.
    pub fn work(&self) -> &Path {
        &self.work
    }

    /// fixture 실행기(hermetic 환경).
    pub fn runner(&self) -> &GitRunner {
        &self.runner
    }

    /// trusted gate(Stellar API 호출용).
    pub fn gated(&self) -> GatedGitRunner {
        GatedGitRunner::new(self.runner.clone(), GitTrust::Trusted)
    }

    /// 다음 commit 시각을 고정한 실행기(1분씩 증가).
    fn dated_runner(&self) -> GitRunner {
        let tick = self.clock.fetch_add(1, Ordering::SeqCst);
        let date = OsString::from(format!("@{} +0000", BASE_EPOCH + tick * 60));
        self.runner.clone().with_added_env(vec![
            (OsString::from("GIT_AUTHOR_DATE"), date.clone()),
            (OsString::from("GIT_COMMITTER_DATE"), date),
        ])
    }

    fn check(args: &[OsString], output: GitOutput) -> Result<GitOutput, FixtureError> {
        if output.success() {
            return Ok(output);
        }
        Err(FixtureError::Git {
            command: args
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(" "),
            exit_code: output.exit_code,
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    fn git_os(&self, cwd: &Path, args: Vec<OsString>) -> Result<GitOutput, FixtureError> {
        let output = self.runner.run(&args, cwd).map_err(FixtureError::Run)?;
        GitFixture::check(&args, output)
    }

    /// working 저장소에서 Git을 실행하고 성공을 요구합니다.
    pub fn git<I, S>(&self, args: I) -> Result<GitOutput, FixtureError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.git_os(&self.work, argv(args))
    }

    /// working 저장소에 파일을 씁니다(상위 디렉터리 생성).
    pub fn write(&self, path: &str, bytes: &[u8]) -> Result<(), FixtureError> {
        let target = self.work.join(relative(path)?);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(io("디렉터리 생성"))?;
        }
        std::fs::write(&target, bytes).map_err(io("파일 쓰기"))
    }

    /// working 저장소의 모든 변경을 stage하고 고정 시각으로 commit한 뒤 HEAD commit ID를 돌려줍니다.
    pub fn commit_all(&self, message: &str) -> Result<ObjectId, FixtureError> {
        self.git(["add", "-A"])?;
        let args = argv(["commit", "-q", "--allow-empty", "-m", message]);
        let output = self
            .dated_runner()
            .run(&args, &self.work)
            .map_err(FixtureError::Run)?;
        GitFixture::check(&args, output)?;
        self.rev_parse("HEAD")
    }

    /// working 저장소에서 `rev-parse --verify <rev>`.
    pub fn rev_parse(&self, rev: &str) -> Result<ObjectId, FixtureError> {
        oid_of(&self.git(["rev-parse", "--verify", rev])?)
    }

    /// working 저장소의 ref를 `origin`(local bare)에 push합니다.
    pub fn push(&self, refspec: &str) -> Result<(), FixtureError> {
        self.git(["push", "-q", "origin", refspec]).map(|_| ())
    }

    /// bare 저장소를 fixture 안 `name` 디렉터리로 clone합니다(두 번째 working 저장소).
    pub fn clone_bare(&self, name: &str) -> Result<PathBuf, FixtureError> {
        let target = self.root.join(relative(name)?);
        let mut args = argv(["clone", "-q", "-c", "core.autocrlf=false", "--"]);
        args.push(self.bare.as_os_str().to_os_string());
        args.push(target.as_os_str().to_os_string());
        self.git_os(&self.root, args)?;
        Ok(target)
    }
}

impl Drop for GitFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
