//! XXIV.1.2 검증: 종료 코드·JSON 출력 스키마 success/error fixture.
//!
//! 빌드된 실행 파일을 headless(환경 변수 없음)로 실행하고 다음을 확인합니다.
//!
//! - 종료 코드가 fixture 기대값과 같고 JSON `exit_code`와도 같습니다.
//! - stdout은 golden fixture(`tests/fixtures/results/*.json`)와 byte 단위로 같고, JSON 한 줄뿐입니다.
//! - stdout JSON은 엄격한 reader로 파싱되고 `schema/cli-result.v1.schema.json`을 만족합니다.
//! - 성공은 stderr가 비어 있고, 오류는 stderr에 사람용 진단(오류 코드 포함)이 있습니다.
//! - stdout에는 입력 경로가 들어가지 않습니다(경로는 stderr에만).

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use stellar_cli::exit::ExitStatus;
use stellar_cli::json::{parse, JsonLimits, JsonValue};
use stellar_cli::output::ENVELOPE_KEYS;
use stellar_ops::test_support::{
    file_digest, random_valid_document, save_documents, scaffold_project, FixtureDocument, TempDir,
};

use crate::support;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

#[derive(Debug)]
struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

/// 빌드된 실행 파일을 환경 변수 없이 실행합니다. `home`이 있으면 그 경로만 `HOME`으로 둡니다(저장 잠금 위치).
fn run(args: &[&str], input: &str, home: Option<&Path>) -> Run {
    let mut command = Command::new(env!("CARGO_BIN_EXE_stellar"));
    command.args(args).env_clear();
    if let Some(home) = home {
        command.env("HOME", home);
    }
    let mut child = support::spawn(
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    );
    // 입력을 읽지 않는 명령은 먼저 끝날 수 있어, 줄 입력이 있을 때만 씁니다.
    let mut stdin = child.stdin.take().unwrap();
    if !input.is_empty() {
        stdin.write_all(input.as_bytes()).unwrap();
    }
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    Run {
        code: output.status.code().unwrap(),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

fn schema() -> JsonValue {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/schema/cli-result.v1.schema.json"
    ))
    .unwrap();
    parse(&text, JsonLimits::default()).unwrap()
}

/// 이 스키마가 쓰는 JSON Schema 부분집합(type·const·enum·required·properties·
/// additionalProperties·items·oneOf)으로 값을 검사합니다.
fn validate(value: &JsonValue, schema: &JsonValue, at: &str) -> Result<(), String> {
    if let Some(expected) = schema.get("const") {
        if value != expected {
            return Err(format!("{at}: const 불일치"));
        }
    }
    if let Some(options) = schema.get("enum").and_then(JsonValue::as_array) {
        if !options.contains(value) {
            return Err(format!("{at}: enum 밖의 값 {value:?}"));
        }
    }
    if let Some(types) = schema.get("type") {
        let names: Vec<&str> = match types {
            JsonValue::String(s) => vec![s.as_str()],
            JsonValue::Array(items) => items.iter().filter_map(JsonValue::as_str).collect(),
            _ => return Err(format!("{at}: 잘못된 type 선언")),
        };
        let actual = match value {
            JsonValue::Null => "null",
            JsonValue::Bool(_) => "boolean",
            JsonValue::Number(_) => "number",
            JsonValue::String(_) => "string",
            JsonValue::Array(_) => "array",
            JsonValue::Object(_) => "object",
        };
        if !names.contains(&actual) {
            return Err(format!("{at}: type {actual}은 {names:?}가 아님"));
        }
    }
    if let Some(options) = schema.get("oneOf").and_then(JsonValue::as_array) {
        let matches = options
            .iter()
            .filter(|o| validate(value, o, at).is_ok())
            .count();
        if matches != 1 {
            return Err(format!("{at}: oneOf {matches}개 일치"));
        }
    }
    if let Some(pairs) = value.as_object() {
        let properties = schema.get("properties");
        if let Some(required) = schema.get("required").and_then(JsonValue::as_array) {
            for key in required.iter().filter_map(JsonValue::as_str) {
                if value.get(key).is_none() {
                    return Err(format!("{at}: 필수 key {key} 없음"));
                }
            }
        }
        for (key, item) in pairs {
            match properties.and_then(|p| p.get(key)) {
                Some(sub) => validate(item, sub, &format!("{at}.{key}"))?,
                None if schema.get("additionalProperties") == Some(&JsonValue::Bool(false)) => {
                    return Err(format!("{at}: 허용되지 않은 key {key}"))
                }
                None => {}
            }
        }
    }
    if let (Some(items), Some(sub)) = (value.as_array(), schema.get("items")) {
        for (i, item) in items.iter().enumerate() {
            validate(item, sub, &format!("{at}[{i}]"))?;
        }
    }
    Ok(())
}

/// 실행 결과가 fixture·스키마·stdout/stderr 계약을 만족하는지 검사합니다.
fn check(run: &Run, fixture: &str, expected: ExitStatus, private: &[&Path]) {
    assert_eq!(
        run.code,
        i32::from(expected.code()),
        "{fixture}: 종료 코드, stderr: {}",
        run.stderr
    );
    let golden_path = Path::new(FIXTURES).join("results").join(fixture);
    // 새 golden을 만들 때만 STELLAR_CLI_BLESS=1로 실행합니다(검토 후 commit).
    if std::env::var_os("STELLAR_CLI_BLESS").is_some() {
        std::fs::write(&golden_path, &run.stdout).unwrap();
    }
    let golden = std::fs::read_to_string(&golden_path).unwrap();
    assert_eq!(run.stdout, golden, "{fixture}: stdout golden 불일치");
    assert!(run.stdout.ends_with('\n'), "{fixture}: 개행으로 끝남");
    assert_eq!(run.stdout.matches('\n').count(), 1, "{fixture}: JSON 한 줄");

    let doc = parse(run.stdout.trim_end(), JsonLimits::default()).unwrap();
    validate(&doc, &schema(), "$").unwrap_or_else(|e| panic!("{fixture}: {e}"));
    let keys: Vec<&str> = doc
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, _)| k.as_str())
        .collect();
    assert_eq!(keys, ENVELOPE_KEYS, "{fixture}: key 순서");
    assert_eq!(
        doc.get("exit_code").and_then(JsonValue::as_i64),
        Some(i64::from(expected.code()))
    );
    assert_eq!(
        doc.get("ok").and_then(JsonValue::as_bool),
        Some(expected == ExitStatus::Ok)
    );

    if expected == ExitStatus::Ok {
        // 성공의 stderr는 JSON diagnostics(경고·정보)의 사람용 줄뿐입니다. 진단이 없으면 비어 있습니다.
        let diagnostics = doc
            .get("diagnostics")
            .and_then(JsonValue::as_array)
            .map_or(0, <[_]>::len);
        assert_eq!(
            run.stderr.lines().count(),
            diagnostics,
            "{fixture}: 성공 stderr는 진단 줄만: {}",
            run.stderr
        );
        for line in run.stderr.lines() {
            assert!(line.starts_with("stellar "), "{fixture}: {line}");
        }
    } else {
        let code = doc
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(JsonValue::as_str)
            .unwrap();
        assert!(
            run.stderr.contains(code),
            "{fixture}: stderr에 오류 코드 {code}: {}",
            run.stderr
        );
        // XXIV.4.1: stderr 진단 접두어는 실행 이름 `stellar`입니다.
        for line in run.stderr.lines() {
            assert!(
                line.starts_with("stellar ") && !line.starts_with("stellar-cli"),
                "{fixture}: stderr 접두어: {line}"
            );
        }
    }
    for path in private {
        let text = path.display().to_string();
        assert!(!run.stdout.contains(&text), "{fixture}: stdout에 경로 금지");
    }
}

/// fixture 문서 seed(node가 여러 개인 View를 가진 seed).
const QUERY_SEED: u64 = 7;

/// 저장된 generation을 가진 fixture 프로젝트(문서 하나).
fn saved_project(dir: &TempDir) -> (PathBuf, FixtureDocument) {
    let root = dir.path.join("project");
    scaffold_project(&root);
    let model = random_valid_document(QUERY_SEED);
    assert!(
        model.node_count() >= 8,
        "fixture node 수 {}",
        model.node_count()
    );
    save_documents(&root, &[&model]);
    (root, model)
}

fn result_of(run: &Run) -> JsonValue {
    let doc = parse(run.stdout.trim_end(), JsonLimits::default()).unwrap();
    doc.get("result").cloned().unwrap()
}

fn first_root_frame(model: &FixtureDocument) -> String {
    model
        .definition()
        .pages
        .iter()
        .flat_map(|p| p.views.iter())
        .find(|v| model.contains(v.root_frame))
        .map(|v| v.root_frame.to_string())
        .unwrap()
}

/// 부모가 있는(View root가 아닌) 첫 node.
fn first_child(model: &FixtureDocument) -> String {
    let root = first_root_frame(model);
    let root: stellar_ops::core_types::ids::StableId = root.parse().unwrap();
    model.children_in_order(root)[0].to_string()
}

fn transaction(base: &str, document: &str, commands: &str) -> String {
    format!(
        r#"{{"format":"stellar-apply","format_version":1,"base_revision":"{base}","document":"{document}","commands":[{commands}]}}"#
    )
}

#[test]
fn apply_dry_run_and_write_fixtures() {
    let dir = TempDir::new("apply");
    let (root, model) = saved_project(&dir);
    let path = root.to_str().unwrap();
    let document = model.document_id().to_string();
    let node = first_child(&model);
    let base = support::revision_token(&root);
    let input = transaction(
        &base,
        &document,
        &format!(
            r#"{{"kind":"set-visible","node":"{node}","visible":false}},{{"kind":"rename","node":"{node}","name":"headless"}}"#
        ),
    );
    let file = dir.path.join("transaction.json");
    std::fs::write(&file, &input).unwrap();

    // dry-run: semantic diff만 출력하고 revision·파일은 그대로입니다.
    let before = file_digest(&root);
    let dry = run(
        &["apply", path, file.to_str().unwrap(), "--dry-run"],
        "",
        None,
    );
    check(&dry, "apply-dry-run.json", ExitStatus::Ok, &[&root, &file]);
    assert_eq!(file_digest(&root), before, "dry-run은 파일을 쓰지 않음");
    assert_eq!(
        support::revision_token(&root),
        base,
        "dry-run 전후 revision 동일"
    );

    // 표준 입력으로 받은 같은 transaction을 세대 전환 저장으로 기록합니다.
    let home = dir.path.join("home");
    let write = run(&["apply", path, "-"], &input, Some(&home));
    check(&write, "apply-write.json", ExitStatus::Ok, &[&root]);
    let after = support::revision_token(&root);
    assert!(after.starts_with("g2:"), "{after}");
    assert_eq!(
        result_of(&write)
            .get("revision")
            .and_then(|r| r.get("token"))
            .and_then(JsonValue::as_str),
        Some(after.as_str())
    );
    // 적용 후 reopen한 node가 바뀐 값을 가집니다.
    let node_json = support::node(&root, &document, &node);
    assert_eq!(node_json.get("visible"), Some(&JsonValue::Bool(false)));
    assert_eq!(
        node_json.get("name").and_then(JsonValue::as_str),
        Some("headless")
    );
    // dry-run과 write의 변경 목록이 같습니다.
    assert_eq!(
        result_of(&dry).get("changes"),
        result_of(&write).get("changes")
    );
}
