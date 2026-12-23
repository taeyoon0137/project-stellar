//! cache 없이 깨진 원본·손상된 cache·원본 검사 범위를 CLI가 정직하게 보고하는지(ADR-0152).

use std::path::Path;

use stellar_cli::json::JsonValue;
use stellar_ops::test_support::{scaffold_project, text_document, TempDir};

use crate::support::{envelope, save_text_document};

fn issue_codes(value: &JsonValue) -> Vec<String> {
    match value.get("issues") {
        Some(JsonValue::Array(items)) => items
            .iter()
            .map(|item| item.get("code").unwrap().as_str().unwrap().to_owned())
            .collect(),
        _ => panic!("issues 목록이 없습니다: {value:?}"),
    }
}

fn text_project(tag: &str) -> TempDir {
    let tmp = TempDir::new(tag);
    scaffold_project(&tmp.path);
    save_text_document(&tmp.path, &text_document());
    tmp
}

fn view_file(root: &Path) -> std::path::PathBuf {
    let pages = root.join("design/pages");
    let page = std::fs::read_dir(&pages)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    std::fs::read_dir(page)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
}

#[test]
fn validate_and_ci_fail_on_a_broken_source_without_cache() {
    // clone 직후·CI(cache 없음)에서 깨진 원본이 "문서 0개, 검증 통과"가 아닙니다.
    let project = text_project("cli-broken-no-cache");
    let root = project.path.to_str().unwrap();
    std::fs::remove_dir_all(project.path.join(".stellar")).unwrap();
    let view = view_file(&project.path);
    let text = std::fs::read_to_string(&view).unwrap();
    std::fs::write(&view, format!("{text}garbage: [\n")).unwrap();

    let validated = envelope(&["validate", root], 1);
    let result = validated.get("result").unwrap();
    assert_eq!(result.get("valid"), Some(&JsonValue::Bool(false)));
    assert_eq!(issue_codes(result), ["source-unreadable"]);
    let ci = envelope(&["ci", root], 1);
    assert_eq!(
        ci.get("result").unwrap().get("passed"),
        Some(&JsonValue::Bool(false))
    );
    let structure = envelope(&["query", root, "project"], 0);
    assert_eq!(
        issue_codes(structure.get("result").unwrap()),
        ["source-unreadable"]
    );
    let diagnosed = envelope(&["diagnose", root], 0);
    let result = diagnosed.get("result").unwrap();
    assert_eq!(issue_codes(result), ["source-unreadable"]);
    // 요약 수치와 필터 개수도 원본 오류를 셉니다(ADR-0152 개정). 고치기 전에는 오류 0이었습니다.
    let summary = result.get("summary").unwrap();
    let count = |value: &JsonValue, key: &str| value.get(key).unwrap().as_i64().unwrap();
    assert_eq!(count(summary.get("by_severity").unwrap(), "error"), 1);
    assert_eq!(count(summary, "issues"), 1);
    let errors = envelope(&["diagnose", root, "--severity", "error"], 0);
    let filter = errors.get("result").unwrap().get("filter").unwrap();
    assert_eq!(count(filter, "matching"), 1);
    assert_eq!(count(filter, "matching_issues"), 1);
}
