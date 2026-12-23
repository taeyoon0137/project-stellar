//! stellar-mcp stdio 통합 테스트 공용 fixture(XIX.9.3·XIX.9.6·XIX.9.9·XIX.9.10).
//!
//! 프로젝트·신뢰 저장소·HOME은 모두 임시 폴더입니다. 실제 `stellar-mcp` 실행 파일을 `--headless`로 띄우고
//! 한 줄 JSON-RPC로 대화합니다.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub use stellar_mcp::json::{self, JsonLimits, JsonValue as J};
use stellar_mcp::server::MAX_MESSAGE_BYTES;
pub use stellar_mcp::test_support::file_digest;
use stellar_mcp::test_support::{
    large_document, project_id, save_text_document, scaffold_project, FileTrustStore,
    ProjectIdentity, TempDir,
};

pub const STRUCTURE: &str = "stellar://project/structure";

/// 시험할 `stellar-mcp`. cargo는 macOS에서 `cargo test`마다 `target/debug`의 실행 파일을 새로 복사하고, 새 파일은 첫 실행 때
/// 시스템 검사로 0.5초 넘게 멈춥니다. 그래서 다시 빌드하기 전까지(크기·수정 시각이 같으면) 복사본 하나를 계속 씁니다.
pub fn bin() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let built = Path::new(env!("CARGO_BIN_EXE_stellar-mcp"));
        let kept = Path::new(env!("CARGO_TARGET_TMPDIR")).join("stellar-mcp");
        let stamp = |path: &Path| {
            let meta = std::fs::metadata(path).ok()?;
            Some((meta.len(), meta.modified().ok()?))
        };
        if stamp(&kept) != stamp(built) {
            let fresh = kept.with_extension(std::process::id().to_string());
            std::fs::copy(built, &fresh).unwrap();
            std::fs::rename(&fresh, &kept).unwrap();
        }
        kept
    })
}

/// child를 하나씩 띄웁니다. macOS에서는 pipe 생성과 close-on-exec 설정 사이에 다른 thread가 띄운 child가 그 fd를
/// 물려받아 EOF가 늦어질 수 있습니다.
pub fn spawn(command: &mut Command) -> Child {
    static SPAWN: Mutex<()> = Mutex::new(());
    let _one = SPAWN.lock().unwrap_or_else(|e| e.into_inner());
    command.spawn().unwrap()
}

pub struct Fixture {
    pub temp: TempDir,
    pub project: PathBuf,
    pub home: PathBuf,
    pub data: PathBuf,
}

impl Fixture {
    pub fn new(label: &str) -> Self {
        let temp = TempDir::new(label);
        let project = temp.path.join("project");
        let home = temp.path.join("home");
        let base = if cfg!(target_os = "macos") {
            home.join("Library/Application Support")
        } else {
            home.join(".local/share")
        };
        let data = base.join("xyz.taeyoon.stellar");
        scaffold_project(&project);
        std::fs::create_dir_all(&home).unwrap();
        Self {
            temp,
            project,
            home,
            data,
        }
    }

    pub fn identity(&self) -> ProjectIdentity {
        ProjectIdentity::new(project_id(), &self.project).unwrap()
    }

    pub fn grant(&self) {
        FileTrustStore::open(&self.data)
            .unwrap()
            .grant(&self.identity())
            .unwrap();
    }

    pub fn revoke(&self) {
        FileTrustStore::open(&self.data)
            .unwrap()
            .revoke(&self.identity())
            .unwrap();
    }

    pub fn command(&self, binary: impl AsRef<std::ffi::OsStr>, args: &[&str]) -> Command {
        let mut command = Command::new(binary);
        command
            .args(args)
            .env_clear()
            .env("HOME", &self.home)
            .current_dir(&self.home);
        command
    }

    /// 고정 identity·hook 없는 Git을 프로젝트에서 실행합니다.
    fn git(&self, args: &[&str]) {
        let mut command = self.command("git", &[]);
        command
            .current_dir(&self.project)
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "maintenance.auto=false",
            ])
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let output = spawn(&mut command).wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    pub fn launch(&self) -> Client {
        Client::new(self.command(
            bin(),
            &["--headless", "--project", self.project.to_str().unwrap()],
        ))
    }
}

pub struct Client {
    child: Child,
    input: Option<ChildStdin>,
    replies: Receiver<String>,
    id: i64,
}

impl Client {
    pub fn new(mut command: Command) -> Self {
        let mut child = spawn(
            command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null()),
        );
        let input = child.stdin.take();
        let output = child.stdout.take().unwrap();
        let (send, replies) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                if send.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            input,
            replies,
            id: 0,
        }
    }

    fn send(&mut self, value: J) {
        writeln!(self.input.as_mut().unwrap(), "{}", json::write(&value)).unwrap();
    }

    /// 응답 원문 한 줄.
    fn raw_call(&mut self, method: &str, params: J) -> String {
        self.id += 1;
        self.send(J::object(vec![
            ("jsonrpc", J::string("2.0")),
            ("id", J::int(self.id)),
            ("method", J::string(method)),
            ("params", params),
        ]));
        let line = self
            .replies
            .recv_timeout(Duration::from_secs(30))
            .expect("stdio 응답 timeout");
        assert!(line.len() <= MAX_MESSAGE_BYTES, "stdout frame bound");
        line
    }

    pub fn call(&mut self, method: &str, params: J) -> J {
        let line = self.raw_call(method, params);
        let reply = json::parse(
            &line,
            JsonLimits {
                max_bytes: MAX_MESSAGE_BYTES,
                max_depth: 64,
                max_nodes: 1 << 20,
            },
        )
        .unwrap();
        assert_eq!(reply.get("id"), Some(&J::int(self.id)));
        reply
    }

    pub fn initialize(&mut self) -> J {
        let reply = self.call(
            "initialize",
            J::object(vec![
                ("protocolVersion", J::string("2025-11-25")),
                ("capabilities", empty()),
                (
                    "clientInfo",
                    J::object(vec![
                        ("name", J::string("fixture")),
                        ("version", J::string("1")),
                    ]),
                ),
            ]),
        );
        self.send(J::object(vec![
            ("jsonrpc", J::string("2.0")),
            ("method", J::string("notifications/initialized")),
        ]));
        reply
    }

    pub fn tool(&mut self, name: &str, arguments: J) -> J {
        self.call(
            "tools/call",
            J::object(vec![("name", J::string(name)), ("arguments", arguments)]),
        )
    }

    pub fn read(&mut self, uri: &str) -> J {
        self.call("resources/read", J::object(vec![("uri", J::string(uri))]))
    }

    /// stdin을 닫고 정상 종료(0)를 기다립니다.
    pub fn finish(&mut self) {
        self.input.take();
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert_eq!(status.code(), Some(0));
                break;
            }
            assert!(Instant::now() < end, "EOF 종료 timeout");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn empty() -> J {
    J::object(vec![])
}

pub fn text(value: &J) -> &str {
    value.as_str().unwrap()
}

pub fn array(value: &J) -> &[J] {
    value.as_array().unwrap()
}

/// 성공한 tool 결과의 내용 JSON.
pub fn tool_body(reply: &J) -> J {
    let result = reply
        .get("result")
        .unwrap_or_else(|| panic!("tool 실패: {reply:?}"));
    let content = array(result.get("content").unwrap());
    assert_eq!(content.len(), 1);
    let structured = result.get("structuredContent").unwrap();
    let serialized =
        json::parse(text(content[0].get("text").unwrap()), JsonLimits::default()).unwrap();
    assert_eq!(&serialized, structured, "text block = structuredContent");
    assert_eq!(structured.get("kind").map(text), Some("ok"));
    structured.get("data").unwrap().clone()
}

/// 실패 응답의 종류(`kind`). tool 실행 실패는 `isError` 결과의 `structuredContent`, protocol·resource 실패는
/// JSON-RPC `error.data`에서 읽습니다. 둘 다 XXIV.1.2 종료 코드(`exit`)가 결과 종류와 맞는지 확인합니다.
pub fn failure_kind(reply: &J) -> String {
    let (kind, exit) = match reply.get("result") {
        Some(result) => {
            assert_eq!(result.get("isError"), Some(&J::Bool(true)), "{reply:?}");
            let structured = result.get("structuredContent").unwrap();
            let content = array(result.get("content").unwrap());
            let serialized =
                json::parse(text(content[0].get("text").unwrap()), JsonLimits::default()).unwrap();
            assert_eq!(&serialized, structured);
            (structured.get("kind"), structured.get("exit"))
        }
        None => {
            let data = reply
                .get("error")
                .and_then(|e| e.get("data"))
                .unwrap_or_else(|| panic!("실패 종류 없음: {reply:?}"));
            (data.get("kind"), data.get("exit"))
        }
    };
    let kind = kind.and_then(J::as_str).unwrap().to_string();
    let expected = stellar_mcp::agent_protocol::outcome::ResultKind::from_name(&kind)
        .unwrap()
        .exit();
    let exit = exit.unwrap();
    assert_eq!(exit.get("code"), Some(&J::int(i64::from(expected.code))));
    assert_eq!(exit.get("name").map(text), Some(expected.name));
    kind
}

/// resource 내용 JSON.
pub fn resource_body(reply: &J) -> J {
    let result = reply
        .get("result")
        .unwrap_or_else(|| panic!("resource 실패: {reply:?}"));
    let contents = array(result.get("contents").unwrap());
    json::parse(
        text(contents[0].get("text").unwrap()),
        JsonLimits::default(),
    )
    .unwrap()
}

/// 문서 하나(Frame root + 그룹 Frame + Fragment)를 텍스트 원본(Git 원본)과 Git 밖 chunk cache로 저장합니다(ADR-0122).
pub fn saved_project(fx: &Fixture, nodes: usize) {
    save_text_document(&fx.project, &large_document(nodes));
}

/// [`saved_project`]를 Git 저장소로 만든 뒤 첫 commit을 합니다. `git init`이 만들 최소 파일은 직접 씁니다.
pub fn committed_project(fx: &Fixture, nodes: usize) {
    saved_project(fx, nodes);
    let git = fx.project.join(".git");
    for dir in ["objects", "refs/heads"] {
        std::fs::create_dir_all(git.join(dir)).unwrap();
    }
    std::fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(
        git.join("config"),
        "[core]\n\trepositoryformatversion = 0\n\tbare = false\n",
    )
    .unwrap();
    fx.git(&["add", "-A"]);
    fx.git(&["commit", "-qm", "base"]);
}
