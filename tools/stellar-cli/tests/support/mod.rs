//! 여러 시험이 함께 쓰는 CLI 호출과 Git 저장소 fixture.
//!
//! [`envelope`]는 실행 파일과 같은 진입점(`stellar_cli::cli::run`)을 프로세스 없이 부릅니다. 종료 코드·stderr 계약, Git
//! 환경 격리, merge driver는 실제 실행 파일로 시험합니다.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{PoisonError, RwLock};

use stellar_cli::cli;
use stellar_cli::json::{self, JsonLimits, JsonValue};
use stellar_ops::test_support::{
    self, project_id, scaffold_project, FileTrustStore, FixtureDocument, ProjectIdentity, TempDir,
};

/// 자식 프로세스를 만드는 동안(쓰기)과 이 프로세스에서 저장 잠금을 쓰는 동안(읽기)을 떼어 놓습니다. 자식은 exec 전까지
/// 다른 시험 thread의 잠금 파일을 함께 가져, 바로 다시 잡는 저장이 `Busy`가 될 수 있습니다(`stellar_ops::lock` 문서).
static SPAWNING: RwLock<()> = RwLock::new(());

/// 자식 프로세스를 만듭니다([`SPAWNING`]).
pub fn spawn(command: &mut Command) -> Child {
    let _guard = SPAWNING.write().unwrap_or_else(PoisonError::into_inner);
    command.spawn().unwrap()
}

/// 텍스트 원본과 cache를 저장합니다([`SPAWNING`]).
pub fn save_text_document(root: &Path, model: &FixtureDocument) {
    let _guard = SPAWNING.read().unwrap_or_else(PoisonError::into_inner);
    test_support::save_text_document(root, model);
}

/// 명령을 이 프로세스에서 실행하고 stdout의 JSON 한 줄을 읽습니다.
pub fn envelope(args: &[&str], code: i32) -> JsonValue {
    let owned: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let actual = {
        let _guard = SPAWNING.read().unwrap_or_else(PoisonError::into_inner);
        cli::run(&owned, &mut out, &mut err)
    };
    parsed(args, code, Some(actual), &out, &err)
}

fn parsed(args: &[&str], code: i32, actual: Option<i32>, out: &[u8], err: &[u8]) -> JsonValue {
    let text = std::str::from_utf8(out).unwrap();
    assert_eq!(
        actual,
        Some(code),
        "{args:?}\nstdout={text}\nstderr={}",
        String::from_utf8_lossy(err)
    );
    assert_eq!(text.matches('\n').count(), 1, "JSON 한 줄: {text}");
    json::parse(text.trim_end(), JsonLimits::default()).unwrap()
}

/// 지금 프로젝트 revision token.
pub fn revision_token(root: &Path) -> String {
    let project = envelope(&["query", root.to_str().unwrap(), "project"], 0);
    let revision = project.get("result").unwrap().get("revision").unwrap();
    string(revision, "token").to_owned()
}

/// node 하나의 조회 결과.
pub fn node(root: &Path, document: &str, node: &str) -> JsonValue {
    let found = envelope(
        &["query", root.to_str().unwrap(), "node", document, node],
        0,
    );
    found.get("result").unwrap().get("node").unwrap().clone()
}

/// 문자열 필드.
pub fn string<'a>(value: &'a JsonValue, key: &str) -> &'a str {
    value.get(key).unwrap().as_str().unwrap()
}

/// `tests/export_fixtures`의 golden과 비교합니다. `UPDATE_EXPORT_GOLDENS=1`이면 먼저 다시 씁니다.
pub fn golden(file: &str, actual: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/export_fixtures")
        .join(file);
    if std::env::var_os("UPDATE_EXPORT_GOLDENS").is_some() {
        std::fs::write(&path, actual).unwrap();
    }
    assert_eq!(actual, std::fs::read_to_string(&path).unwrap(), "{file}");
}

/// commit할 파일(저장소 기준 경로 → bytes).
pub type Files = BTreeMap<String, Vec<u8>>;

/// 신뢰한 프로젝트를 담은 로컬 Git 저장소. Git 설정은 파일로 직접 쓰고 commit은 `git fast-import` 한 번으로 만듭니다.
pub struct Repo {
    temp: TempDir,
    pub root: PathBuf,
}

impl Repo {
    /// commit 없는 저장소와 기본 scaffold를 만들고 신뢰를 등록합니다. `config`는 저장소 config 뒤에 붙습니다.
    pub fn new(label: &str, config: &str) -> Repo {
        let temp = TempDir::new(label);
        let root = temp.path.join("project");
        scaffold_project(&root);
        let git = root.join(".git");
        std::fs::create_dir_all(git.join("objects")).unwrap();
        std::fs::create_dir_all(git.join("refs/heads")).unwrap();
        std::fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(
            git.join("config"),
            format!(
                "[core]\n\trepositoryformatversion = 0\n\tbare = false\n\tautocrlf = false\n\
                 [user]\n\tname = Fixture\n\temail = fixture@example.invalid\n\
                 [commit]\n\tgpgsign = false\n[gc]\n\tauto = 0\n[maintenance]\n\tauto = false\n\
                 [fastimport]\n\tunpackLimit = 1\n{config}"
            ),
        )
        .unwrap();
        let repo = Repo { temp, root };
        let home = repo.home();
        let data = if cfg!(target_os = "macos") {
            home.join("Library/Application Support/xyz.taeyoon.stellar")
        } else {
            home.join(".local/share/xyz.taeyoon.stellar")
        };
        std::fs::create_dir(&home).unwrap();
        let identity = ProjectIdentity::new(project_id(), &repo.root).unwrap();
        FileTrustStore::open(&data)
            .unwrap()
            .grant(&identity)
            .unwrap();
        repo
    }

    fn home(&self) -> PathBuf {
        self.temp.path.join("home")
    }

    /// 프로젝트 경로 인자.
    pub fn path(&self) -> &str {
        self.root.to_str().unwrap()
    }

    /// 사용자·시스템 Git 설정을 읽지 않는 명령.
    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(&self.root)
            .env_clear()
            .env("HOME", self.home())
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::null());
        command
    }

    fn output(&self, program: &str, args: &[&str]) -> Output {
        let mut command = self.command(program);
        command.args(args);
        spawn(command.stdout(Stdio::piped()).stderr(Stdio::piped()))
            .wait_with_output()
            .unwrap()
    }

    /// 실제 실행 파일로 명령을 실행합니다.
    pub fn stellar(&self, args: &[&str], code: i32) -> JsonValue {
        let output = self.output(env!("CARGO_BIN_EXE_stellar"), args);
        parsed(
            args,
            code,
            output.status.code(),
            &output.stdout,
            &output.stderr,
        )
    }

    /// Git 명령의 출력 전체(실패 허용).
    pub fn git_output(&self, args: &[&str]) -> Output {
        self.output("git", args)
    }

    /// 성공해야 하는 Git 명령의 stdout.
    pub fn git(&self, args: &[&str]) -> String {
        let output = self.git_output(args);
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    /// 작업 트리에서 commit할 파일 전체(`.git`과 Git 밖 `.stellar` 제외).
    pub fn files(&self) -> Files {
        fn walk(root: &Path, dir: &Path, out: &mut Files) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let name = path.strip_prefix(root).unwrap().to_str().unwrap();
                if name == ".git" || name == ".stellar" {
                    continue;
                }
                if path.is_dir() {
                    walk(root, &path, out);
                } else {
                    out.insert(name.to_owned(), std::fs::read(&path).unwrap());
                }
            }
        }
        let mut out = Files::new();
        walk(&self.root, &self.root, &mut out);
        out
    }

    /// 첫 commit을 `main`에, 나머지를 그 자식인 각 branch에 만들고 `head`를 checkout한 상태로 둡니다. 작업 트리는
    /// 이미 `head`의 내용이어야 합니다.
    pub fn commit(&self, commits: &[(&str, &Files)], head: &str) {
        let mut stream = Vec::new();
        for (index, (branch, files)) in commits.iter().enumerate() {
            write!(
                stream,
                "commit refs/heads/{branch}\nmark :{}\n\
                 committer Fixture <fixture@example.invalid> 1700000000 +0000\ndata {}\n{branch}\n",
                index + 1,
                branch.len()
            )
            .unwrap();
            if index > 0 {
                stream.extend_from_slice(b"from :1\ndeleteall\n");
            }
            for (path, bytes) in *files {
                write!(stream, "M 100644 inline {path}\ndata {}\n", bytes.len()).unwrap();
                stream.extend_from_slice(bytes);
                stream.push(b'\n');
            }
        }
        let mut import = spawn(
            self.command("git")
                .args(["fast-import", "--quiet"])
                .stdin(Stdio::piped()),
        );
        import.stdin.take().unwrap().write_all(&stream).unwrap();
        assert!(import.wait().unwrap().success(), "git fast-import");
        std::fs::write(
            self.root.join(".git/HEAD"),
            format!("ref: refs/heads/{head}\n"),
        )
        .unwrap();
        self.git(&["reset", "-q"]);
    }
}
