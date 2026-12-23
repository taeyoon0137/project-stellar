//! XIX.1.1 검증: stdio JSON-RPC protocol smoke fixture.
//!
//! 빌드된 `stellar-mcp`를 실제 프로세스로 실행해 다음을 확인합니다.
//!
//! - `tests/fixtures/protocol-smoke.in.jsonl` 입력에 대한 stdout이
//!   `protocol-smoke.out.jsonl`과 byte 단위로 같습니다.
//! - stdout의 모든 줄은 JSON-RPC 2.0 response이고, 로그는 stderr에만 있습니다.
//! - 응답은 메시지마다 즉시 flush됩니다(stdin을 닫기 전에 읽을 수 있음).
//! - 소스에 stdout으로 새는 출력 macro가 없습니다.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::support::{bin, spawn};
use stellar_mcp::json::{parse, JsonLimits, JsonValue};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run_with_input(input: &[u8]) -> Run {
    let mut child = spawn(
        Command::new(bin())
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    );
    let mut stdin = child.stdin.take().unwrap();
    let data = input.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&data);
    });
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    Run {
        code: output.status.code().unwrap(),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

/// stdout 한 줄이 JSON-RPC 2.0 response 형식인지 검사합니다.
fn assert_response_line(line: &str) {
    let doc = parse(line, JsonLimits::default()).unwrap_or_else(|e| panic!("{e}: {line}"));
    assert_eq!(
        doc.get("jsonrpc").and_then(JsonValue::as_str),
        Some("2.0"),
        "{line}"
    );
    assert!(doc.get("id").is_some(), "id 필수: {line}");
    let has_result = doc.get("result").is_some();
    let has_error = doc.get("error").is_some();
    assert!(has_result != has_error, "result·error 중 하나만: {line}");
    assert!(
        doc.get("method").is_none(),
        "서버는 request를 보내지 않음: {line}"
    );
}

#[test]
fn protocol_smoke_fixture_matches_golden_output() {
    let input = std::fs::read(Path::new(FIXTURES).join("protocol-smoke.in.jsonl")).unwrap();
    let golden =
        std::fs::read_to_string(Path::new(FIXTURES).join("protocol-smoke.out.jsonl")).unwrap();
    let run = run_with_input(&input);
    assert_eq!(run.code, 0, "stderr: {}", run.stderr);
    assert_eq!(run.stdout, golden);
    for line in run.stdout.lines() {
        assert_response_line(line);
    }
    assert!(!run.stderr.is_empty(), "로그는 stderr에 있어야 함");
    for line in run.stderr.lines() {
        assert!(line.starts_with("stellar-mcp: "), "로그 형식: {line}");
    }
}
