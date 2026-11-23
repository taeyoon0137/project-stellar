//! attached backend와 backend 선택 test (XIX.9.4, ADR-0139 결정 4).

use std::os::unix::net::UnixStream;
use std::thread::JoinHandle;
use std::time::Duration;

use stellar_local_ipc::frame::{read_frame, write_frame, Frame};

use super::*;
use crate::json::{parse, write, JsonLimits};
use crate::log::Logger;
use crate::server::{Phase, Server};

/// 받은 frame마다 정해 둔 응답을 쓰는 가짜 앱.
fn fake_app(replies: Vec<(&'static str, &'static str)>) -> (UnixStream, JoinHandle<Vec<Frame>>) {
    let (bridge, mut app) = UnixStream::pair().unwrap();
    let handle = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for (result, message) in replies {
            let Ok(frame) = read_frame(&mut app) else {
                break;
            };
            let request = frame.request();
            seen.push(frame);
            write_frame(
                &mut app,
                &Frame::Reply {
                    request,
                    result: result.into(),
                    message: message.into(),
                },
            )
            .unwrap();
        }
        seen
    });
    (bridge, handle)
}

const DOC: &str = "01890000-0000-7000-8000-000000000001";
const NODE: &str = "01890000-0000-7000-8000-000000000011";
const INIT: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#;

fn handle(server: &mut Server, text: &str) -> Option<JsonValue> {
    let mut log = Logger::new(Vec::new());
    server.handle_frame(text.as_bytes(), &mut log)
}

fn ready(server: &mut Server) -> JsonValue {
    let init = handle(server, INIT).unwrap();
    handle(
        server,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
    );
    assert_eq!(server.phase(), Phase::Ready);
    init
}

#[test]
fn attached_server_lists_edit_tools_and_forwards_calls_to_the_app() {
    // attached backend: tools/list는 link가 처리하는 편집 tool 셋, tools/call은 앱 판정을 그대로 결과로.
    let (stream, app) = fake_app(vec![
        ("ok", "lease-granted"),
        ("out-of-scope", "out-of-lease"),
        ("ok", "completed"),
    ]);
    let mut server = Server::attached(AttachedBackend::new(crate::attached::AttachedLink::new(
        stream,
    )));
    let init = ready(&mut server);
    let result = init.get("result").unwrap();
    assert_eq!(
        write(result.get("capabilities").unwrap()),
        r#"{"tools":{}}"#,
        "resource 없음"
    );
    assert!(result
        .get("instructions")
        .and_then(JsonValue::as_str)
        .unwrap()
        .contains("attached 세션"));
    let list = handle(
        &mut server,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
    )
    .unwrap();
    let names: Vec<&str> = list
        .get("result")
        .and_then(|r| r.get("tools"))
        .and_then(JsonValue::as_array)
        .unwrap()
        .iter()
        .map(|t| t.get("name").and_then(JsonValue::as_str).unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "document.begin_agent_edit",
            "document.propose_commands",
            "document.complete_agent_edit"
        ]
    );
    let begin = format!(
        r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"document.begin_agent_edit","arguments":{{"document":"{DOC}","targets":["{NODE}"],"description":"작업"}}}}}}"#
    );
    let reply = write(&handle(&mut server, &begin).unwrap());
    assert!(reply.contains(r#""message":"lease-granted""#), "{reply}");
    assert!(reply.contains(r#""isError":false"#) || !reply.contains("isError\":true"));
    let propose = format!(
        r#"{{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{{"name":"document.propose_commands","arguments":{{"base_revision":"g0","document":"{DOC}","commands":[{{"kind":"rename","node":"{NODE}","name":"A"}}]}}}}}}"#
    );
    let reply = write(&handle(&mut server, &propose).unwrap());
    assert!(
        reply.contains(r#""isError":true"#),
        "앱 거부는 tool 실패: {reply}"
    );
    assert!(
        reply.contains("out-of-scope") && reply.contains("out-of-lease"),
        "{reply}"
    );
    let complete = r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"document.complete_agent_edit","arguments":{}}}"#;
    let reply = write(&handle(&mut server, complete).unwrap());
    assert!(reply.contains(r#""message":"completed""#), "{reply}");
    // 읽기 tool은 attached backend에 없습니다(protocol 오류).
    let read = r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"document.semantic_diff","arguments":{}}}"#;
    let reply = write(&handle(&mut server, read).unwrap());
    assert!(reply.contains("unknown-tool"), "{reply}");
    let resources = r#"{"jsonrpc":"2.0","id":7,"method":"resources/list"}"#;
    assert!(write(&handle(&mut server, resources).unwrap()).contains("-32601"));
    drop(server);
    let frames = app.join().unwrap();
    assert_eq!(frames.len(), 3, "앱에 간 frame은 편집 tool 셋");
    assert_eq!(frames[2], Frame::Complete { request: 3 });
}

#[test]
fn complete_takes_no_arguments() {
    let (stream, app) = fake_app(Vec::new());
    let mut backend = AttachedBackend::new(crate::attached::AttachedLink::new(stream));
    let params = parse(
        r#"{"name":"document.complete_agent_edit","arguments":{"lease":"x"}}"#,
        JsonLimits::default(),
    )
    .unwrap();
    let error = backend.call(Some(&params)).unwrap_err();
    assert_eq!(
        crate::failure::kind_of(&error),
        Some(ResultKind::InvalidArguments)
    );
    drop(backend);
    assert!(app.join().unwrap().is_empty(), "보내지 않음");
}

#[test]
fn watched_link_ends_the_session_when_the_app_closes_and_times_out_fail_closed() {
    use crate::attached::{AttachedLink, LinkEnd, LinkError};
    // 앱이 닫으면 연결 감시가 한 번 알립니다(XIX.1.4, 69 unavailable).
    let (bridge, app) = UnixStream::pair().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let _link = AttachedLink::watched(bridge, Duration::from_secs(5), move |end| {
        tx.send(end).unwrap();
    })
    .unwrap();
    drop(app);
    let end = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(end, LinkEnd::Closed);
    assert_eq!(end.exit(), crate::exit::UNAVAILABLE);

    // 응답 대기 상한을 넘으면 timeout이고 link를 더 쓰지 않습니다(늦은 응답이 다음 요청과 섞이지 않음).
    let (bridge, _app) = UnixStream::pair().unwrap();
    let mut link = AttachedLink::watched(bridge, Duration::from_millis(50), |_end| {}).unwrap();
    assert_eq!(link.complete(), Err(LinkError::TimedOut));
    assert!(link.is_broken());
    let error = link
        .call_tool(
            crate::attached::COMPLETE_AGENT_EDIT.name,
            &JsonValue::Object(Vec::new()),
        )
        .unwrap()
        .unwrap_err();
    assert_eq!(
        crate::failure::kind_of(&error),
        Some(ResultKind::Unavailable)
    );
}
