//! 플러그인 command가 일반 편집 경로를 쓰는지 (XXI.4.6).
//!
//! 같은 내용의 프로젝트 둘에 같은 transaction을 하나는 `command.apply`(플러그인), 하나는 `stellar apply`가 부르는
//! `ops::apply::apply`로 적용합니다. 결과 revision과 semantic diff, 다시 연 프로젝트의 내용이 같아야 합니다.

use crate::support::{json, Fixture};
use stellar_ops::apply::{apply, ApplyMode, ApplyRequest, CommandInput};
use stellar_ops::lock::LockPolicy;
use stellar_ops::revision::ProjectRevision;
use stellar_plugin_host::json::JsonValue;
use stellar_plugin_host::permission::Permission;

#[test]
fn plugin_apply_matches_cli_apply_path() {
    let plugin_fx = Fixture::new("plugin-path-a", 3);
    let cli_fx = Fixture::new("plugin-path-b", 3);
    let dispatcher = plugin_fx.dispatcher(&Permission::ALL);
    let snapshot = dispatcher
        .call("document.read_snapshot", &json("{}"))
        .unwrap();
    let revision = snapshot
        .get("revision")
        .and_then(JsonValue::as_str)
        .unwrap()
        .to_owned();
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
    let node = page.get("nodes").and_then(JsonValue::as_array).unwrap()[2]
        .get("id")
        .and_then(JsonValue::as_str)
        .unwrap()
        .to_owned();

    // 플러그인 경로(쓰기).
    let applied = dispatcher
        .call(
            "command.apply",
            &json(&format!(
                r#"{{"base_revision":"{revision}","document":"{document}","commands":[{{"kind":"set-visible","node":"{node}","visible":false}},{{"kind":"rename","node":"{node}","name":"plugin"}}]}}"#
            )),
        )
        .unwrap();
    assert_eq!(
        applied.get("mode").and_then(JsonValue::as_str),
        Some("write")
    );

    // CLI 경로(`stellar apply`가 부르는 같은 함수).
    let request = ApplyRequest {
        base_revision: revision.parse::<ProjectRevision>().unwrap(),
        document: document.parse().unwrap(),
        commands: vec![
            CommandInput::SetVisible {
                node: node.parse().unwrap(),
                visible: false,
            },
            CommandInput::Rename {
                node: node.parse().unwrap(),
                name: "plugin".to_owned(),
            },
        ],
    };
    let outcome = apply(
        &cli_fx.project,
        &request,
        ApplyMode::Write,
        &LockPolicy::Required {
            dir: cli_fx.locks.clone(),
        },
    )
    .unwrap();

    assert_eq!(
        applied.get("revision").and_then(JsonValue::as_str),
        Some(outcome.revision.to_string().as_str())
    );
    assert_eq!(
        applied.get("change_count").and_then(JsonValue::as_i64),
        Some(outcome.diff.entries.len() as i64)
    );
    let plugin_kinds: Vec<&str> = applied
        .get("changes")
        .and_then(JsonValue::as_array)
        .unwrap()
        .iter()
        .filter_map(|c| c.get("kind").and_then(JsonValue::as_str))
        .collect();
    let cli_kinds: Vec<&str> = outcome.diff.entries.iter().map(|e| e.kind).collect();
    assert_eq!(plugin_kinds, cli_kinds);
    assert_eq!(cli_kinds.len(), 2, "{cli_kinds:?}");

    // 저장한 프로젝트를 다시 열어 읽은 node도 같고, 두 command가 반영되어 있습니다.
    let read = |fx: &Fixture| {
        fx.dispatcher(&[Permission::DocumentRead])
            .call(
                "query.node",
                &json(&format!(r#"{{"document":"{document}","node":"{node}"}}"#)),
            )
            .unwrap()
    };
    let saved = read(&plugin_fx);
    assert_eq!(saved, read(&cli_fx));
    assert_eq!(
        saved.get("visible"),
        Some(&JsonValue::Bool(false)),
        "{saved:?}"
    );
    assert_eq!(
        saved.get("display_name").and_then(JsonValue::as_str),
        Some("plugin")
    );
}
