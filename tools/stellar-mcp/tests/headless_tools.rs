//! XIX.9.3 검증: headless 읽기 backend의 CLI 동등성 tool.
//!
//! - untrusted fixture 전 tool 거부, 다른 경로 요청 거부, headless tools/list의 쓰기 tool 0,
//! - 실행 전후 프로젝트 파일(작업 트리·`.git`·신뢰 저장소·HOME) hash 동일.

use crate::support::*;

/// headless가 광고하는 tool 이름.
fn listed(client: &mut Client) -> Vec<String> {
    let reply = client.call("tools/list", empty());
    array(reply.get("result").unwrap().get("tools").unwrap())
        .iter()
        .map(|t| text(t.get("name").unwrap()).to_string())
        .collect()
}

/// 각 tool의 정상 인자(문서·node·View는 fixture에서 읽음).
fn valid_arguments(name: &str, ids: &Ids) -> J {
    let s = |v: &str| J::string(v);
    match name {
        "document.semantic_diff" | "git.status" => J::object(vec![("limit", J::int(5))]),
        "document.validate" => J::object(vec![("document", s(&ids.document))]),
        "document.diagnostics" => J::object(vec![
            ("document", s(&ids.document)),
            ("kinds", J::Array(vec![s("missing-node")])),
            ("min_severity", s("warning")),
        ]),
        "document.propose_commands" => J::object(vec![
            ("base_revision", s(&ids.revision)),
            ("document", s(&ids.document)),
            (
                "commands",
                J::Array(vec![J::object(vec![
                    ("kind", s("rename")),
                    ("node", s(&ids.root)),
                    ("name", s("Renamed")),
                ])]),
            ),
        ]),
        "document.source_span" => J::object(vec![("node", s(&ids.root))]),
        "document.flow_handoff" => J::object(vec![("limit", J::int(1))]),
        "document.export_web_frame" => {
            J::object(vec![("document", s(&ids.document)), ("view", s(&ids.view))])
        }
        "document.export_png" => J::object(vec![
            ("document", s(&ids.document)),
            ("view", s(&ids.view)),
            ("accept_issues", J::Bool(true)),
            ("omit_skipped", J::Bool(true)),
        ]),
        "document.copy_css" => {
            J::object(vec![("document", s(&ids.document)), ("node", s(&ids.root))])
        }
        "document.propose_css_paste" => J::object(vec![
            ("base_revision", s(&ids.revision)),
            ("document", s(&ids.document)),
            ("nodes", J::Array(vec![s(&ids.root)])),
            ("declarations", s("width: 320px; height: 200px;")),
        ]),
        "document.context" => {
            J::object(vec![("document", s(&ids.document)), ("node", s(&ids.root))])
        }
        "document.guides" => J::object(vec![("document", s(&ids.document))]),
        "document.propose_target_platforms" => J::object(vec![
            ("action", s("add")),
            ("id", s("web-modern")),
            ("platform", s("web")),
            ("fields", J::object(vec![("baseline", s("2025"))])),
            ("default", J::Bool(true)),
        ]),
        "git.semantic_conflicts" => empty(),
        other => panic!("인자를 모르는 tool: {other}"),
    }
}

struct Ids {
    revision: String,
    document: String,
    view: String,
    root: String,
}

fn ids(client: &mut Client) -> Ids {
    let structure = resource_body(&client.read(STRUCTURE));
    let document = &array(structure.get("documents").unwrap())[0];
    let view = &array(
        array(document.get("pages").unwrap())[0]
            .get("views")
            .unwrap(),
    )[0];
    Ids {
        revision: text(structure.get("revision").unwrap().get("token").unwrap()).to_string(),
        document: text(document.get("id").unwrap()).to_string(),
        view: text(view.get("id").unwrap()).to_string(),
        root: text(view.get("root_frame").unwrap()).to_string(),
    }
}

/// tool 하나를 정상 인자로 부르고 결과를 확인합니다.
fn check_tool(client: &mut Client, name: &str, ids: &Ids) {
    let reply = client.tool(name, valid_arguments(name, ids));
    if name == "document.export_png" {
        // 이 fixture의 Frame은 크기 0이라 보이는 내용이 없습니다.
        assert_eq!(failure_kind(&reply), "unavailable", "{reply:?}");
        return;
    }
    if name == "document.source_span" {
        // fixture는 텍스트 원본(Git 원본)이 있는 프로젝트라 root node의 파일·줄 범위를 돌려줍니다(ADR-0122).
        let body = tool_body(&reply);
        assert!(
            text(body.get("file").unwrap()).ends_with(".stellar.yaml"),
            "{body:?}"
        );
        return;
    }
    let body = tool_body(&reply);
    match name {
        "document.propose_commands" => {
            assert_eq!(body.get("mode").map(text), Some("dry-run"));
            assert_eq!(body.get("command_count"), Some(&J::int(1)));
            let changes = body.get("changes").unwrap();
            assert_eq!(changes.get("count"), Some(&J::int(1)));
            let entry = &array(changes.get("entries").unwrap())[0];
            assert_eq!(entry.get("object").map(text), Some(ids.root.as_str()));
            assert_eq!(
                entry.get("new").unwrap().get("value").map(text),
                Some("Renamed")
            );
        }
        "document.copy_css" => {
            assert_eq!(body.get("node").map(text), Some(ids.root.as_str()));
            assert!(body.get("text").is_some());
        }
        "document.propose_css_paste" => {
            assert_eq!(body.get("mode").map(text), Some("dry-run"));
            let applied: Vec<&str> = array(body.get("applied").unwrap())
                .iter()
                .map(|a| text(a.get("name").unwrap()))
                .collect();
            assert_eq!(applied, ["width", "height"]);
        }
        "document.export_web_frame" => {
            assert_eq!(body.get("view").map(text), Some(ids.view.as_str()));
            assert!(body.get("exported").is_some());
        }
        "git.status" => {
            assert_eq!(
                body.get("head").unwrap().get("branch").map(text),
                Some("main")
            );
            assert_eq!(body.get("counts").unwrap().get("staged"), Some(&J::int(0)));
            // 깨끗한 작업 트리: raw 항목 0, 잘림 없음, semantic 상태를 읽었으므로 진단 없음.
            assert_eq!(body.get("raw_total"), Some(&J::int(0)));
            assert_eq!(body.get("raw_truncated"), Some(&J::Bool(false)));
            assert!(body.get("semantic").is_some_and(|s| *s != J::Null));
            assert_eq!(body.get("diagnostics"), Some(&J::Array(Vec::new())));
        }
        "document.flow_handoff" => {
            assert_eq!(body.get("flows"), Some(&J::Array(Vec::new())));
            assert_eq!(body.get("total"), Some(&J::int(0)));
        }
        "document.guides" => {
            // 이 fixture에는 가이드·View 변수가 없습니다(ADR-0126).
            assert_eq!(body.get("document").map(text), Some(ids.document.as_str()));
            assert_eq!(body.get("frames"), Some(&J::Array(Vec::new())));
            assert_eq!(body.get("views"), Some(&J::Array(Vec::new())));
        }
        "document.propose_target_platforms" => {
            // Dry run (ADR-0166): the file digest comparison at the end shows that nothing is written.
            assert_eq!(body.get("changed"), Some(&J::Bool(true)));
            assert_eq!(body.get("default").map(text), Some("web-modern"));
        }
        "git.semantic_conflicts" => {
            assert_eq!(body.get("operation").map(text), Some("none"));
            assert_eq!(body.get("units"), Some(&J::Array(Vec::new())));
        }
        _ => {}
    }
}

#[test]
fn every_listed_tool_runs_read_only_through_ops() {
    let fx = Fixture::new("mcp-tools");
    committed_project(&fx, 2);
    fx.grant();
    let before = file_digest(&fx.temp.path);
    let mut client = fx.launch();
    client.initialize();
    let ids = ids(&mut client);
    let names = listed(&mut client);
    assert_eq!(names.len(), 15);
    // Git tool은 호출 하나가 git을 열 번 넘게 띄우므로 연결을 따로 열어 동시에 부릅니다.
    let git_tools = [
        "document.semantic_diff",
        "git.status",
        "git.semantic_conflicts",
    ];
    std::thread::scope(|scope| {
        for name in git_tools {
            assert!(names.iter().any(|n| n == name), "{name}");
            let (fx, ids) = (&fx, &ids);
            scope.spawn(move || {
                let mut client = fx.launch();
                client.initialize();
                check_tool(&mut client, name, ids);
                client.finish();
            });
        }
        for name in names.iter().filter(|n| !git_tools.contains(&n.as_str())) {
            check_tool(&mut client, name, &ids);
        }
    });
    // ADR-0089 결정 8: 기존 export tool의 대상 확장(`stellar export-styles --target react-native`와 같은 ops 함수).
    let mut arguments = match valid_arguments("document.export_web_frame", &ids) {
        J::Object(fields) => fields,
        _ => unreachable!(),
    };
    arguments.push(("target".to_string(), J::string("react-native")));
    let body = tool_body(&client.tool("document.export_web_frame", J::Object(arguments)));
    assert!(body.get("format").is_some());
    assert_eq!(body.get("style_defaults").map(text), Some("css"));
    assert!(body.get("styles").is_some_and(|s| !array(s).is_empty()));
    assert!(body.get("react_native").is_some());
    let mut arguments = match valid_arguments("document.export_web_frame", &ids) {
        J::Object(fields) => fields,
        _ => unreachable!(),
    };
    arguments.push(("target".to_string(), J::string("android")));
    let reply = client.tool("document.export_web_frame", J::Object(arguments));
    assert_eq!(failure_kind(&reply), "invalid-arguments");
    for uri in ["stellar://tokens", "stellar://target-profiles"] {
        let body = resource_body(&client.read(uri));
        assert!(body.get("revision").is_some(), "{uri}");
    }
    client.finish();
    // 검증 기준: 실행 전후 프로젝트 파일 hash 동일(dry-run·Git 읽기 포함).
    assert_eq!(file_digest(&fx.temp.path), before);
}

#[test]
fn write_tools_are_unknown_and_path_arguments_are_rejected() {
    let fx = Fixture::new("mcp-tools-scope");
    saved_project(&fx, 2);
    fx.grant();
    let before = file_digest(&fx.temp.path);
    let mut client = fx.launch();
    client.initialize();
    let ids = ids(&mut client);
    // 쓰기 tool은 headless 목록에 없고, 이름으로 불러도 모르는 tool입니다.
    for write in [
        "document.apply_commands",
        "document.paste_css",
        "document.render_preview",
        "git.stage",
        "git.unstage",
        "git.commit",
        "git.push",
        "terminal.run",
    ] {
        let reply = client.tool(write, empty());
        assert_eq!(failure_kind(&reply), "unknown-tool", "{write}");
    }
    // 검증 기준: 다른 경로 요청 거부. 어느 tool에도 경로·프로젝트를 고르는 인자가 없습니다.
    let other = fx.temp.path.join("other");
    let other = other.to_str().unwrap();
    // 이름 검사는 tool마다 하나, 다른 이름은 첫 tool에서 봅니다.
    for (index, name) in listed(&mut client).into_iter().enumerate() {
        let keys: &[&str] = match index {
            0 => &["path", "project", "root", "design", "base_path"],
            _ => &["path"],
        };
        for key in keys {
            let mut arguments = match valid_arguments(&name, &ids) {
                J::Object(fields) => fields,
                _ => unreachable!(),
            };
            arguments.push((key.to_string(), J::string(other)));
            let reply = client.tool(&name, J::Object(arguments));
            assert_eq!(failure_kind(&reply), "invalid-arguments", "{name} {key}");
        }
    }
    // 다른 프로젝트 문서 ID는 승인 범위 밖입니다.
    let reply = client.tool(
        "document.copy_css",
        J::object(vec![
            (
                "document",
                J::string("0195c530-3acd-7bc1-8414-c213f61cb999"),
            ),
            ("node", J::string(&ids.root)),
        ]),
    );
    assert_eq!(failure_kind(&reply), "out-of-scope");
    client.finish();
    assert_eq!(file_digest(&fx.temp.path), before);
}

#[test]
fn untrusted_project_rejects_every_tool_and_never_starts() {
    let fx = Fixture::new("mcp-tools-untrusted");
    saved_project(&fx, 2);
    // 신뢰 등록이 없으면 세션을 시작하지 않습니다(77).
    let mut command = fx.command(
        bin(),
        &["--headless", "--project", fx.project.to_str().unwrap()],
    );
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let status = spawn(&mut command).wait().unwrap();
    assert_eq!(status.code(), Some(77));
    // 세션 중 신뢰를 철회하면 모든 tool과 resource를 거부합니다.
    fx.grant();
    let mut client = fx.launch();
    client.initialize();
    let ids = ids(&mut client);
    let names = listed(&mut client);
    fx.revoke();
    let before = file_digest(&fx.temp.path);
    for name in &names {
        let reply = client.tool(name, valid_arguments(name, &ids));
        assert_eq!(failure_kind(&reply), "not-trusted", "{name}: {reply:?}");
    }
    for uri in [STRUCTURE, "stellar://tokens", "stellar://git/status"] {
        let reply = client.read(uri);
        assert!(reply.get("error").is_some(), "{uri}");
    }
    assert!(client.call("tools/list", empty()).get("error").is_some());
    client.finish();
    assert_eq!(file_digest(&fx.temp.path), before);
}
