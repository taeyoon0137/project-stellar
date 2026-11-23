//! 예제 협업 플러그인 two-instance smoke (XXI.6.3, ADR-0140 결정 7).
//!
//! 같은 프로젝트의 두 사본(A, B)에 각각 Host session과 예제 플러그인(`examples/plugins/collab-sample.stellar-plugin`,
//! node로 실행)을 붙이고, test가 두 플러그인의 relay를 이어 줍니다(Stellar 공식 service 없음).
//!
//! - A의 사람 편집이 B에 command로 적용되고 두 사본의 semantic diff가 비어 있습니다. 반대 방향도 같습니다.
//! - 원격 적용은 다시 보내지 않습니다(echo 없음).
//! - A의 session 상태(선택)가 B에 presence로 갑니다.
//! - 협업 metadata는 `plugins/<plugin-id>/`에만 있고 그 밖 파일에는 플러그인 흔적이 0입니다. `plugins/`를 지워도 프로젝트가
//!   열리고 semantic 내용은 그대로입니다.

mod support;

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Duration;

use stellar_ops::apply::{apply, ApplyMode, ApplyRequest, CommandInput};
use stellar_ops::compare::semantic_diff_projects;
use stellar_ops::core_types::ids::StableId;
use stellar_ops::lock::LockPolicy;
use stellar_ops::snapshot::open_snapshot;
use stellar_ops::test_support::{
    project_id, select_trusted_project, FileTrustStore, ProjectIdentity,
};
use stellar_plugin_host::admission::{admit, LoadPolicy, NoSignatureRegistry};
use stellar_plugin_host::host::{Dispatcher, HostConfig};
use stellar_plugin_host::json::JsonValue;
use stellar_plugin_host::package::PluginPackage;
use stellar_plugin_host::permission::Permission;
use stellar_plugin_host::session::HostSession;
use stellar_plugin_host::session_state::{EditSessionState, SharedSessionState};
use stellar_plugin_host::HOST_API_VERSION;
use support::js::repo_root;
use support::{json, Fixture, ManualClock};

const WAIT: Duration = Duration::from_secs(30);
const PLUGIN_ID: &str = "com.example.collab-sample";
const PEERS: [&str; 2] = ["peer-a", "peer-b"];

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

struct Instance {
    child: Child,
    stdin: Option<ChildStdin>,
    session: HostSession,
    shared: SharedSessionState,
    statuses: Vec<JsonValue>,
}

impl Instance {
    fn send(&mut self, line: &str) {
        writeln!(self.stdin.as_mut().unwrap(), "{line}").unwrap();
    }

    /// session channel에 쌓인 메시지(event)를 플러그인에 넘깁니다.
    fn forward(&mut self) {
        while let Some(message) = self.session.try_recv() {
            self.send(&format!("H {message}"));
        }
    }

    fn has(&self, kind: &str) -> usize {
        self.statuses
            .iter()
            .filter(|s| s.get("type").and_then(JsonValue::as_str) == Some(kind))
            .count()
    }

    fn last(&self, kind: &str) -> JsonValue {
        self.statuses
            .iter()
            .rev()
            .find(|s| s.get("type").and_then(JsonValue::as_str) == Some(kind))
            .cloned()
            .unwrap_or_else(|| panic!("{kind} 상태 없음"))
    }
}

struct Smoke {
    instances: [Instance; 2],
    lines: Receiver<(usize, Option<String>)>,
    clock: Arc<ManualClock>,
    relayed: usize,
}

impl Smoke {
    /// `done`이 참이 될 때까지 두 플러그인의 출력을 처리합니다.
    fn pump(&mut self, what: &str, done: impl Fn(&[Instance; 2]) -> bool) {
        while !done(&self.instances) {
            let (i, line) = self
                .lines
                .recv_timeout(WAIT)
                .unwrap_or_else(|_| panic!("{what}: 시간 안에 끝나지 않음"));
            let line = line.unwrap_or_else(|| panic!("{what}: 플러그인 {i}가 끝남"));
            if let Some(request) = line.strip_prefix("H ") {
                // 메시지마다 100ms가 흐른 것으로 둡니다(호출량 상한 1초 20개 안).
                self.clock.advance(Duration::from_millis(100));
                let instance = &mut self.instances[i];
                instance.session.submit(request);
                let reply = instance.session.recv_timeout(WAIT).expect("Host 응답");
                instance.send(&format!("H {reply}"));
                instance.forward();
            } else if let Some(message) = line.strip_prefix("R ") {
                self.relayed += 1;
                self.instances[1 - i].send(&format!("R {message}"));
            } else if let Some(status) = line.strip_prefix("S ") {
                let status = json(status);
                assert_ne!(
                    status.get("type").and_then(JsonValue::as_str),
                    Some("error"),
                    "플러그인 {i} 오류: {}",
                    stellar_plugin_host::json::write(&status)
                );
                self.instances[i].statuses.push(status);
            } else {
                panic!("모르는 줄: {line}");
            }
        }
    }
}

fn user_edit(
    project: &Path,
    locks: &Path,
    document: StableId,
    commands: Vec<CommandInput>,
) -> String {
    let revision = open_snapshot(project).unwrap().revision();
    let outcome = apply(
        project,
        &ApplyRequest {
            base_revision: revision,
            document,
            commands,
        },
        ApplyMode::Write,
        &LockPolicy::Required {
            dir: locks.to_path_buf(),
        },
    )
    .unwrap();
    outcome.revision.to_string()
}

fn node_state(project: &Path, document: StableId, node: StableId) -> (bool, bool, String) {
    let snapshot = open_snapshot(project).unwrap();
    let detail = stellar_ops::query::node_detail(&snapshot, document, node).unwrap();
    (detail.visible, detail.locked, detail.display_name.clone())
}

fn assert_same_semantics(a: &Path, b: &Path) {
    let diff = semantic_diff_projects(a, b).unwrap();
    assert!(
        diff.report.is_empty(),
        "두 사본의 semantic diff가 비어야 합니다: {:?}",
        diff.report.counts()
    );
}

/// `plugins/` 밖 파일(`.git` 제외)에 플러그인 흔적(id·peer 이름)이 없는지.
fn assert_no_plugin_trace_outside_namespace(project: &Path) {
    let needles: Vec<&[u8]> = [PLUGIN_ID, PEERS[0], PEERS[1]]
        .iter()
        .map(|s| s.as_bytes())
        .collect();
    let mut stack = vec![project.to_path_buf()];
    let mut scanned = 0;
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let name = entry.file_name();
            if dir == project && (name == "plugins" || name == ".git") {
                continue;
            }
            if entry.file_type().unwrap().is_dir() {
                stack.push(path);
                continue;
            }
            let bytes = std::fs::read(&path).unwrap();
            scanned += 1;
            for needle in &needles {
                assert!(
                    !bytes.windows(needle.len()).any(|w| w == *needle),
                    "core 파일에 플러그인 흔적: {}",
                    path.display()
                );
            }
        }
    }
    assert!(scanned > 0);
}

#[test]
fn two_instances_sync_through_sample_plugin_without_core_metadata() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/js/collab_instance.mjs");
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("node가 없어 건너뜁니다");
        return;
    }
    let fx = Fixture::new("plugin-collab-two", 4);
    let project_a = fx.project.clone();
    let project_b: PathBuf = fx.temp.path.join("project-b");
    copy_dir(&project_a, &project_b);
    FileTrustStore::open(&fx.data)
        .unwrap()
        .grant(&ProjectIdentity::new(project_id(), &project_b).unwrap())
        .unwrap();
    let package_dir = repo_root().join("examples/plugins/collab-sample.stellar-plugin");
    let snapshot = open_snapshot(&project_a).unwrap();
    let document = snapshot.documents()[0].id;
    let page = stellar_ops::query::document_tree_page(&snapshot, document, None, 10).unwrap();
    let node = page.nodes[2].id;
    let other = page.nodes[3].id;
    drop(snapshot);

    let clock = Arc::new(ManualClock::default());
    let (tx, lines) = channel();
    let granted: BTreeSet<Permission> = [
        Permission::DocumentRead,
        Permission::DocumentApply,
        Permission::File,
    ]
    .into();
    let spawn = |i: usize, project: &Path| -> Instance {
        let package = PluginPackage::open(&package_dir, HOST_API_VERSION).unwrap();
        let plugin = admit(package, LoadPolicy::development(), &NoSignatureRegistry).unwrap();
        let shared = SharedSessionState::new();
        let dispatcher = Dispatcher::new(
            select_trusted_project(project, fx.data.clone()).unwrap(),
            plugin,
            &granted,
            HostConfig {
                lock: LockPolicy::Required {
                    dir: fx.locks.clone(),
                },
                network: None,
                session: shared.clone(),
            },
        );
        let session = HostSession::spawn(dispatcher, Arc::clone(&clock) as _);
        let mut child = Command::new("node")
            .arg(&script)
            .arg(&package_dir)
            .arg(PEERS[i])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send((i, Some(line))).is_err() {
                    return;
                }
            }
            let _ = tx.send((i, None));
        });
        Instance {
            stdin: child.stdin.take(),
            child,
            session,
            shared,
            statuses: Vec::new(),
        }
    };
    let a = spawn(0, &project_a);
    let b = spawn(1, &project_b);
    let mut smoke = Smoke {
        instances: [a, b],
        lines,
        clock: Arc::clone(&clock),
        relayed: 0,
    };
    smoke.pump("시작", |s| {
        s[0].has("ready") == 1 && s[1].has("ready") == 1
    });

    // A의 사람 편집 → B에 적용.
    let revision = user_edit(
        &project_a,
        &fx.locks,
        document,
        vec![
            CommandInput::SetVisible {
                node,
                visible: false,
            },
            CommandInput::Rename {
                node,
                name: "공유".to_owned(),
            },
        ],
    );
    smoke.instances[0]
        .session
        .notify_document_changed(revision.parse().unwrap());
    smoke.instances[0].forward();
    smoke.pump("A → B", |s| s[1].has("applied") == 1);
    assert_eq!(
        node_state(&project_b, document, node),
        (false, false, "공유".to_owned())
    );
    assert_same_semantics(&project_a, &project_b);
    let applied = smoke.instances[1].last("applied");
    assert_eq!(applied.get("applied").and_then(JsonValue::as_i64), Some(2));
    assert_eq!(
        applied.get("from").and_then(JsonValue::as_str),
        Some(PEERS[0])
    );

    // echo 없음: B의 앱이 revision 변경을 알려도 B는 보내지 않습니다.
    let relayed = smoke.relayed;
    let revision_b = open_snapshot(&project_b).unwrap().revision();
    clock.advance(Duration::from_secs(1));
    smoke.instances[1]
        .session
        .notify_document_changed(revision_b);
    smoke.instances[1].forward();
    smoke.instances[1].send("SYNC");
    smoke.pump("B 동기화", |s| s[1].has("synced") == 1);
    assert_eq!(smoke.relayed, relayed, "원격 적용을 다시 보내면 안 됩니다");
    assert_eq!(
        smoke.instances[1]
            .last("synced")
            .get("sent")
            .and_then(JsonValue::as_i64),
        Some(0)
    );

    // 반대 방향: B의 사람 편집 → A.
    clock.advance(Duration::from_secs(1));
    let revision = user_edit(
        &project_b,
        &fx.locks,
        document,
        vec![CommandInput::SetLocked {
            node: other,
            locked: true,
        }],
    );
    smoke.instances[1]
        .session
        .notify_document_changed(revision.parse().unwrap());
    smoke.instances[1].forward();
    smoke.pump("B → A", |s| s[0].has("applied") == 1);
    assert!(node_state(&project_a, document, other).1);
    assert_same_semantics(&project_a, &project_b);

    // presence: A의 선택이 B에 갑니다.
    clock.advance(Duration::from_secs(1));
    smoke.instances[0]
        .shared
        .set(EditSessionState {
            document: Some(document),
            selection: vec![node, other],
            cursor: None,
            viewport: None,
        })
        .unwrap();
    smoke.instances[0].session.notify_session_changed();
    smoke.instances[0].forward();
    smoke.pump("presence", |s| s[1].has("presence") >= 1);
    let presence = smoke.instances[1].last("presence");
    assert_eq!(
        presence.get("from").and_then(JsonValue::as_str),
        Some(PEERS[0])
    );
    assert_eq!(
        presence
            .get("selection")
            .map(stellar_plugin_host::json::write),
        Some(format!(r#"["{node}","{other}"]"#))
    );

    // 끝: 플러그인을 닫습니다.
    for instance in &mut smoke.instances {
        instance.stdin = None;
        let _ = instance.child.wait();
    }

    // core metadata 0: 협업 metadata는 plugin namespace에만 있습니다.
    for (project, peer) in [(&project_a, PEERS[0]), (&project_b, PEERS[1])] {
        let namespace = project.join("plugins").join(PLUGIN_ID);
        let files: Vec<String> = std::fs::read_dir(&namespace)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(files, ["session.json"]);
        let metadata = json(&std::fs::read_to_string(namespace.join("session.json")).unwrap());
        assert_eq!(metadata.get("peer").and_then(JsonValue::as_str), Some(peer));
        assert_no_plugin_trace_outside_namespace(project);
    }
    // 플러그인 data를 지워도 프로젝트는 열리고 내용은 그대로입니다.
    std::fs::remove_dir_all(project_a.join("plugins")).unwrap();
    open_snapshot(&project_a).unwrap();
    assert_same_semantics(&project_a, &project_b);
}

/// 예제 provider 구현(`ui/provider.js`, `// @ts-check`)이 SDK 선언과 맞는지 deno로 검사합니다(deno가 없으면 건너뜀).
#[test]
fn sample_provider_type_checks() {
    let provider = repo_root().join("examples/plugins/collab-sample.stellar-plugin/ui/provider.js");
    let Some((ok, output)) = support::js::deno_check(&[provider]) else {
        eprintln!("deno가 없어 건너뜁니다");
        return;
    };
    assert!(ok, "deno check 실패:\n{output}");
}
