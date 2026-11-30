//! 협업 확장점 Host API (XXI.6.1, ADR-0140 결정 6).
//!
//! - `document.watch`·`document.changes`: 기준점 뒤 local 변경을 `stellar apply`와 같은 semantic diff로 돌려주고, 이
//!   session이 적용한 command는 다시 돌려주지 않습니다(echo 없음).
//! - `session.state`·`session.changed`: 앱이 쓴 선택·커서·viewport를 같은 record로 읽고, event는 권한이 있을 때만
//!   event마다 100ms에 한 번(그 사이는 최신 값 하나)으로 갑니다.
//! - SDK `collab.js`의 `createCollaborationSession`을 node로 실행해 event → pull → 원격 적용 흐름을 봅니다.

mod support;

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use stellar_ops::apply::{apply, ApplyMode, ApplyRequest, CommandInput};
use stellar_ops::core_types::ids::StableId;
use stellar_ops::lock::LockPolicy;
use stellar_ops::revision::ProjectRevision;
use stellar_plugin_host::host::Dispatcher;
use stellar_plugin_host::idl::{conforms, Idl, TypeRef};
use stellar_plugin_host::json::JsonValue;
use stellar_plugin_host::permission::Permission;
use stellar_plugin_host::session::HostSession;
use stellar_plugin_host::session_state::{
    CursorPosition, EditSessionState, SharedSessionState, Viewport, MAX_SELECTION_IN_STATE,
};
use support::{json, Fixture, ManualClock};

const WAIT: Duration = Duration::from_secs(20);

fn text(value: &JsonValue, key: &str) -> String {
    value
        .get(key)
        .and_then(JsonValue::as_str)
        .unwrap_or_else(|| panic!("{key} 없음"))
        .to_owned()
}

/// (revision, document, node 몇 개).
fn outline(dispatcher: &Dispatcher) -> (String, String, Vec<String>) {
    let snapshot = dispatcher
        .call("document.read_snapshot", &json("{}"))
        .unwrap();
    let document = snapshot
        .get("documents")
        .and_then(JsonValue::as_array)
        .and_then(|d| d[0].get("id"))
        .and_then(JsonValue::as_str)
        .unwrap()
        .to_owned();
    let page = dispatcher
        .call(
            "query.tree_page",
            &json(&format!(r#"{{"document":"{document}"}}"#)),
        )
        .unwrap();
    let nodes = page
        .get("nodes")
        .and_then(JsonValue::as_array)
        .unwrap()
        .iter()
        .map(|n| text(n, "id"))
        .collect();
    (text(&snapshot, "revision"), document, nodes)
}

/// 사람·CLI 편집(`stellar apply`가 부르는 같은 함수).
fn user_edit(fx: &Fixture, revision: &str, document: &str, commands: Vec<CommandInput>) -> String {
    let outcome = apply(
        &fx.project,
        &ApplyRequest {
            base_revision: revision.parse::<ProjectRevision>().unwrap(),
            document: document.parse().unwrap(),
            commands,
        },
        ApplyMode::Write,
        &LockPolicy::Required {
            dir: fx.locks.clone(),
        },
    )
    .unwrap();
    outcome.revision.to_string()
}

fn kinds(changes: &JsonValue) -> Vec<(String, String, String)> {
    changes
        .get("changes")
        .and_then(JsonValue::as_array)
        .unwrap()
        .iter()
        .map(|c| (text(c, "kind"), text(c, "object"), text(c, "path")))
        .collect()
}

#[test]
fn changes_follow_cli_diff_and_own_apply_does_not_echo() {
    let fx = Fixture::new("plugin-collab-changes", 4);
    let dispatcher = fx.dispatcher(&Permission::ALL);
    assert_eq!(
        dispatcher
            .call("document.changes", &json("{}"))
            .unwrap_err()
            .code,
        "not-watching"
    );
    let (r0, document, nodes) = outline(&dispatcher);
    let node: StableId = nodes[2].parse().unwrap();
    let watched = dispatcher.call("document.watch", &json("{}")).unwrap();
    assert_eq!(text(&watched, "revision"), r0);
    let empty = dispatcher.call("document.changes", &json("{}")).unwrap();
    assert_eq!(
        empty.get("change_count").and_then(JsonValue::as_i64),
        Some(0)
    );
    assert_eq!(text(&empty, "base_revision"), r0);

    // 사람(CLI) 편집 → 같은 semantic diff.
    let commands = vec![
        CommandInput::SetVisible {
            node,
            visible: false,
        },
        CommandInput::Rename {
            node,
            name: "협업".to_owned(),
        },
    ];
    let dry = apply(
        &fx.project,
        &ApplyRequest {
            base_revision: r0.parse().unwrap(),
            document: document.parse().unwrap(),
            commands: commands.clone(),
        },
        ApplyMode::DryRun,
        &LockPolicy::Required {
            dir: fx.locks.clone(),
        },
    )
    .unwrap();
    let r1 = user_edit(&fx, &r0, &document, commands);
    let changes = dispatcher.call("document.changes", &json("{}")).unwrap();
    conforms(
        &Idl::source(),
        &changes,
        &TypeRef::Record("DocumentChanges".to_owned()),
        "changes",
    )
    .unwrap();
    assert_eq!(text(&changes, "base_revision"), r0);
    assert_eq!(text(&changes, "revision"), r1);
    let expected: Vec<(String, String, String)> = dry
        .diff
        .entries
        .iter()
        .map(|e| {
            (
                e.kind.to_owned(),
                e.object.to_string(),
                e.path.clone().unwrap(),
            )
        })
        .collect();
    assert_eq!(kinds(&changes), expected);
    assert_eq!(expected.len(), 2);
    // 기준점이 옮겨졌습니다.
    let again = dispatcher.call("document.changes", &json("{}")).unwrap();
    assert_eq!(
        again.get("change_count").and_then(JsonValue::as_i64),
        Some(0)
    );

    // 이 session의 command.apply는 다시 돌아오지 않습니다.
    let applied = dispatcher
        .call(
            "command.apply",
            &json(&format!(
                r#"{{"base_revision":"{r1}","document":"{document}","commands":[{{"kind":"set-locked","node":"{node}","locked":true}}]}}"#
            )),
        )
        .unwrap();
    let r2 = text(&applied, "revision");
    assert_ne!(r2, r1);
    let echo = dispatcher.call("document.changes", &json("{}")).unwrap();
    assert_eq!(
        echo.get("change_count").and_then(JsonValue::as_i64),
        Some(0)
    );
    assert_eq!(text(&echo, "revision"), r2);

    // 다른 writer가 낀 뒤의 적용은 stale이고, 그 writer의 변경만 local 변경입니다.
    let r3 = user_edit(
        &fx,
        &r2,
        &document,
        vec![CommandInput::SetLocked {
            node,
            locked: false,
        }],
    );
    let stale = dispatcher
        .call(
            "command.apply",
            &json(&format!(
                r#"{{"base_revision":"{r2}","document":"{document}","commands":[{{"kind":"set-visible","node":"{node}","visible":true}}]}}"#
            )),
        )
        .unwrap_err();
    assert_eq!(stale.code, "stale");
    let external = dispatcher.call("document.changes", &json("{}")).unwrap();
    assert_eq!(text(&external, "revision"), r3);
    assert_eq!(kinds(&external).len(), 1);

    // 권한 없이는 기준점을 잡을 수 없습니다.
    let none = fx.dispatcher(&[]);
    assert_eq!(
        none.call("document.watch", &json("{}")).unwrap_err().code,
        "permission-denied"
    );
    assert_eq!(
        none.call("session.state", &json("{}")).unwrap_err().code,
        "permission-denied"
    );
}

fn sid(n: u64) -> StableId {
    StableId::new_v7(1_900_000_000_000 + n, 0x0123, n)
}

fn state(selection: usize, x: f32) -> EditSessionState {
    EditSessionState {
        document: Some(sid(1)),
        selection: (0..selection as u64).map(|n| sid(100 + n)).collect(),
        cursor: Some(CursorPosition {
            view: sid(2),
            x,
            y: 4.5,
        }),
        viewport: Some(Viewport {
            view: sid(2),
            x: 0.0,
            y: 0.0,
            width: 1280.0,
            height: 720.0,
            zoom: 1.5,
        }),
    }
}

fn spawn(fx: &Fixture, clock: Arc<ManualClock>, granted: &[Permission]) -> HostSession {
    HostSession::spawn(fx.dispatcher(granted), clock)
}

fn event(session: &HostSession) -> Option<JsonValue> {
    session.try_recv().map(|m| json(&m))
}

#[test]
fn session_events_are_permission_gated_and_coalesced() {
    let fx = Fixture::new("plugin-collab-events", 2);
    let clock = Arc::new(ManualClock::default());
    let mut session = spawn(&fx, Arc::clone(&clock), &Permission::ALL);
    // fixture config는 session마다 새 상태를 만듭니다. 앱처럼 session의 상태 handle에 씁니다.
    let shared = session_state(&session);
    let idl = Idl::source();

    shared.set(state(2, 10.0)).unwrap();
    session.notify_session_changed();
    let first = event(&session).expect("첫 알림은 바로 갑니다");
    assert_eq!(
        first.get("event").and_then(JsonValue::as_str),
        Some("session.changed")
    );
    assert!(first.get("id").is_none());
    let data = first.get("data").unwrap();
    conforms(
        &idl,
        data,
        &TypeRef::Record("SessionState".to_owned()),
        "data",
    )
    .unwrap();
    assert_eq!(data.get("sequence").and_then(JsonValue::as_i64), Some(1));

    // 100ms 안 알림은 합쳐서 최신 값 하나로 갑니다.
    for x in [11.0, 12.0, 13.0] {
        shared.set(state(2, x)).unwrap();
        session.notify_session_changed();
    }
    assert!(event(&session).is_none());
    assert_eq!(session.next_event_due(), Some(Duration::from_millis(100)));
    clock.advance(Duration::from_millis(60));
    assert_eq!(session.flush_events(), 0);
    clock.advance(Duration::from_millis(40));
    assert_eq!(session.flush_events(), 1);
    let merged = event(&session).unwrap();
    let data = merged.get("data").unwrap();
    assert_eq!(data.get("sequence").and_then(JsonValue::as_i64), Some(4));
    assert_eq!(
        data.get("cursor").and_then(|c| c.get("x")).cloned(),
        Some(json("13"))
    );
    assert!(event(&session).is_none());
    assert_eq!(session.next_event_due(), None);

    // document.changed는 따로 셉니다.
    let revision: ProjectRevision = outline(&fx.dispatcher(&Permission::ALL)).0.parse().unwrap();
    session.notify_document_changed(revision);
    let changed = event(&session).unwrap();
    assert_eq!(
        changed.get("event").and_then(JsonValue::as_str),
        Some("document.changed")
    );
    conforms(
        &idl,
        changed.get("data").unwrap(),
        &TypeRef::Record("DocumentChangedEvent".to_owned()),
        "data",
    )
    .unwrap();

    // event는 plugin 호출량 상한에 세지 않습니다. method 응답은 그대로 옵니다.
    session.submit(r#"{"stellar_rpc":1,"id":1,"method":"session.state"}"#);
    let reply = json(&session.recv_timeout(WAIT).unwrap());
    conforms(
        &idl,
        reply.get("result").unwrap(),
        &TypeRef::Record("SessionState".to_owned()),
        "result",
    )
    .unwrap();

    // 권한을 철회하면 보류 event를 버리고 새 알림도 보내지 않습니다.
    clock.advance(Duration::from_millis(10));
    shared.set(state(2, 14.0)).unwrap();
    session.notify_session_changed();
    assert_eq!(session.next_event_due(), Some(Duration::from_millis(90)));
    session.set_permissions(BTreeSet::new());
    assert_eq!(session.next_event_due(), None);
    clock.advance(Duration::from_secs(1));
    session.notify_session_changed();
    session.notify_document_changed(revision);
    assert_eq!(session.flush_events(), 0);
    assert!(event(&session).is_none());

    // 닫은 session은 event를 보내지 않습니다.
    session.set_permissions(Permission::ALL.into_iter().collect());
    session.close();
    session.notify_session_changed();
    assert!(event(&session).is_none());
}

fn session_state(session: &HostSession) -> SharedSessionState {
    session.session_state().clone()
}

#[test]
fn session_state_caps_selection_and_rejects_non_finite_values() {
    let shared = SharedSessionState::new();
    assert_eq!(shared.set(state(1500, 1.0)), Ok(1));
    let value = shared.to_json();
    assert_eq!(
        value
            .get("selection")
            .and_then(JsonValue::as_array)
            .map(<[JsonValue]>::len),
        Some(MAX_SELECTION_IN_STATE)
    );
    assert_eq!(
        value.get("selection_total").and_then(JsonValue::as_i64),
        Some(1500)
    );
    assert!(shared.set(state(1, f32::NAN)).is_err());
    let mut zero_zoom = state(1, 1.0);
    zero_zoom.viewport.as_mut().unwrap().zoom = 0.0;
    assert!(shared.set(zero_zoom).is_err());
    assert_eq!(shared.get().0, 1, "틀린 값은 상태를 바꾸지 않습니다");
    let empty = SharedSessionState::new().to_json();
    conforms(
        &Idl::source(),
        &empty,
        &TypeRef::Record("SessionState".to_owned()),
        "empty",
    )
    .unwrap();
}

/// SDK `createCollaborationSession`을 node로 실행합니다. 사람 편집 → `document.changed` → `onLocalChanges`, 원격 command
/// 적용 → echo 없음, `session.changed` → `onSessionState`를 봅니다.
#[test]
fn sdk_collaboration_session_flow_runs_in_node() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/js/collab_session.mjs");
    let Ok(mut child) = Command::new("node")
        .arg(&script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
    else {
        eprintln!("node가 없어 건너뜁니다");
        return;
    };
    let fx = Fixture::new("plugin-collab-sdk", 4);
    let (r0, document, nodes) = outline(&fx.dispatcher(&Permission::ALL));
    let clock = Arc::new(ManualClock::default());
    let session = spawn(&fx, Arc::clone(&clock), &Permission::ALL);
    let shared = session_state(&session);
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    writeln!(stdin, "START {document} {}", nodes[1]).unwrap();

    let mut result = None;
    let forward = |stdin: &mut std::process::ChildStdin| {
        while let Some(message) = session.try_recv() {
            writeln!(stdin, "{message}").unwrap();
        }
    };
    while let Some(Ok(line)) = lines.next() {
        if let Some(rest) = line.strip_prefix("RESULT ") {
            result = Some(json(rest));
            break;
        }
        match line.as_str() {
            "STARTED" => {
                // 사람 편집 뒤 앱이 알립니다.
                let r1 = user_edit(
                    &fx,
                    &r0,
                    &document,
                    vec![CommandInput::SetVisible {
                        node: nodes[2].parse().unwrap(),
                        visible: false,
                    }],
                );
                session.notify_document_changed(r1.parse().unwrap());
            }
            "APPLIED" => {
                // 원격 적용 뒤에도 앱은 revision 변경을 알립니다. 플러그인에는 local 변경이 없어야 합니다(echo 없음).
                clock.advance(Duration::from_secs(1));
                let revision = outline(&fx.dispatcher(&Permission::ALL)).0;
                session.notify_document_changed(revision.parse().unwrap());
                shared.set(state(3, 7.0)).unwrap();
                session.notify_session_changed();
            }
            request => {
                session.submit(request);
                let reply = session.recv_timeout(WAIT).expect("응답");
                writeln!(stdin, "{reply}").unwrap();
            }
        }
        forward(&mut stdin);
    }
    let status = child.wait().unwrap();
    let result = result.unwrap_or_else(|| panic!("node 실패: {status}"));
    let local = result.get("local").and_then(JsonValue::as_array).unwrap();
    assert_eq!(
        local.len(),
        1,
        "사람 편집 한 번만 local 변경입니다(echo 없음)"
    );
    assert_eq!(
        local[0].get("kinds").map(stellar_plugin_host::json::write),
        Some(r#"["set-property"]"#.to_owned())
    );
    assert_eq!(
        result.get("applied_changes").and_then(JsonValue::as_i64),
        Some(1)
    );
    assert_eq!(
        result.get("presence_selection").and_then(JsonValue::as_i64),
        Some(3)
    );
    assert_eq!(
        result.get("final_changes").and_then(JsonValue::as_i64),
        Some(0)
    );
}
