//! `stellar assets`(ADR-0159 결정 1·5)와 `stellar diagnose`의 에셋 진단을 실제 실행 파일로 확인합니다.
//!
//! 고치기 전에는 이 명령이 없었고, `diagnose`는 참조 없는 에셋 파일과 에셋 줄 끝 보호 누락을 알리지 않았습니다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use stellar_cli::json::{parse, JsonLimits, JsonValue};
use stellar_ops::test_support::{large_document, save_text_document, scaffold_project, TempDir};

fn stellar(home: &Path, args: &[&str]) -> (i32, JsonValue) {
    let output = Command::new(env!("CARGO_BIN_EXE_stellar"))
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("STELLAR_USER_DATA_DIR", home.join("user-data"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    (
        output.status.code().unwrap(),
        parse(text.trim_end(), JsonLimits::default()).unwrap(),
    )
}

fn result(value: &JsonValue) -> &JsonValue {
    value.get("result").expect("result")
}

/// envelope `diagnostics`의 code 목록.
fn diagnostic_codes(value: &JsonValue) -> Vec<String> {
    value
        .get("diagnostics")
        .and_then(JsonValue::as_array)
        .unwrap()
        .iter()
        .map(|d| {
            d.get("code")
                .and_then(JsonValue::as_str)
                .unwrap()
                .to_string()
        })
        .collect()
}

/// `diagnose --kind <kind>`의 진단 code 목록.
fn codes(home: &Path, root: &str, kind: &str) -> Vec<String> {
    let (code, envelope) = stellar(home, &["diagnose", root, "--kind", kind]);
    assert_eq!(code, 0, "{envelope:?}");
    result(&envelope)
        .get("items")
        .and_then(JsonValue::as_array)
        .unwrap()
        .iter()
        .map(|item| {
            item.get("code")
                .and_then(JsonValue::as_str)
                .unwrap()
                .to_string()
        })
        .collect()
}

#[test]
fn diagnose_and_assets_commands_find_and_fix_asset_problems() {
    let dir = TempDir::new("cli-assets");
    let home = dir.path.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let root_path = dir.path.join("project");
    scaffold_project(&root_path);
    save_text_document(&root_path, &large_document(3));
    let root = root_path.to_str().unwrap();

    // 기존 프로젝트: ADR-0159 전 기본 .gitattributes(에셋 줄 없음).
    std::fs::write(
        root_path.join(".gitattributes"),
        "* text=auto eol=lf\n*.png binary\n",
    )
    .unwrap();
    assert_eq!(
        codes(&home, root, "asset-line-endings"),
        ["asset-text-conversion"]
    );
    let (code, envelope) = stellar(&home, &["assets", "attributes", root]);
    assert_eq!(code, 0, "{envelope:?}");
    assert_eq!(
        result(&envelope).get("added").and_then(JsonValue::as_bool),
        Some(true)
    );
    // 줄을 더하면 이미 commit된 텍스트형 에셋을 다시 commit해야 한다고 알립니다(리뷰 지적).
    assert_eq!(diagnostic_codes(&envelope), ["asset-recommit"]);
    assert!(codes(&home, root, "asset-line-endings").is_empty());
    let (_, again) = stellar(&home, &["assets", "attributes", root]);
    assert_eq!(
        result(&again).get("added").and_then(JsonValue::as_bool),
        Some(false)
    );
    assert!(diagnostic_codes(&again).is_empty());

    // 어떤 record도 가리키지 않는 에셋 파일(유예 시간보다 오래됨).
    let orphan =
        "assets/ab/sha256-ab00000000000000000000000000000000000000000000000000000000000000.svg";
    std::fs::create_dir_all(root_path.join("assets/ab")).unwrap();
    std::fs::write(root_path.join(orphan), "<svg/>\r\n").unwrap();
    let old = SystemTime::now() - Duration::from_secs(3 * 24 * 3600);
    std::fs::File::options()
        .write(true)
        .open(root_path.join(orphan))
        .unwrap()
        .set_modified(old)
        .unwrap();
    assert_eq!(
        codes(&home, root, "unreferenced-asset"),
        ["unreferenced-asset-file"]
    );

    let (code, preview) = stellar(&home, &["assets", "gc", root, "--dry-run"]);
    assert_eq!(code, 0, "{preview:?}");
    let files = result(&preview).get("files").unwrap();
    assert_eq!(
        files.get("deleted").and_then(JsonValue::as_array).unwrap(),
        &[JsonValue::string(orphan)]
    );
    assert!(root_path.join(orphan).exists(), "미리 보기는 지우지 않음");

    let (code, done) = stellar(&home, &["assets", "gc", root]);
    assert_eq!(code, 0, "{done:?}");
    assert_eq!(
        result(&done).get("dry_run").and_then(JsonValue::as_bool),
        Some(false)
    );
    assert!(!root_path.join(orphan).exists());
    assert!(codes(&home, root, "unreferenced-asset").is_empty());
}

#[test]
fn assets_command_rejects_bad_arguments_and_projects_without_text_source() {
    let dir = TempDir::new("cli-assets-usage");
    let home = dir.path.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let root_path = dir.path.join("project");
    scaffold_project(&root_path);
    let root = root_path.to_str().unwrap();
    let usage = Command::new(env!("CARGO_BIN_EXE_stellar"))
        .args(["assets", "gc", root, "--force"])
        .env_clear()
        .output()
        .unwrap();
    assert_eq!(usage.status.code(), Some(64));
    let (code, envelope) = stellar(&home, &["assets", "gc", root, "--dry-run"]);
    assert_eq!(code, 65, "{envelope:?}");
    assert_eq!(
        envelope
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(JsonValue::as_str),
        Some("no-text-source")
    );
}
