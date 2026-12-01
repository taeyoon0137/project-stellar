//! cache 없이 깨진 원본·손상된 cache·원본 검사 범위를 CLI가 정직하게 보고하는지(ADR-0152).

use std::path::Path;
use std::process::{Command, Output, Stdio};

use stellar_cli::json::{parse, JsonLimits, JsonValue};
use stellar_ops::test_support::{save_text_document, scaffold_project, text_document, TempDir};

fn stellar(args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_stellar"));
    command.args(args).env_clear();
    // 저장 잠금이 쓰는 사용자 데이터 위치는 cargo가 넣은 시험 전용 폴더입니다(사용자 실제 데이터 폴더에 쓰지 않음,
    // ADR-0028 개정 2026-11-30).
    if let Some(dir) = std::env::var_os("STELLAR_USER_DATA_DIR") {
        command.env("STELLAR_USER_DATA_DIR", dir);
    }
    command.stdin(Stdio::null()).output().unwrap()
}

fn envelope(args: &[&str], code: i32) -> JsonValue {
    let output = stellar(args);
    assert_eq!(output.status.code(), Some(code), "{args:?}: {output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    parse(stdout.trim_end(), JsonLimits::default()).unwrap()
}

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

#[test]
fn a_damaged_cache_is_read_from_the_source_with_a_warning() {
    let project = text_project("cli-damaged-cache");
    let root = project.path.to_str().unwrap();
    std::fs::write(
        project.path.join(".stellar/cache/chunks/current"),
        b"garbage\n",
    )
    .unwrap();
    let validated = envelope(&["validate", root], 0);
    let result = validated.get("result").unwrap();
    assert_eq!(result.get("valid"), Some(&JsonValue::Bool(true)));
    assert_eq!(issue_codes(result), ["cache-damaged"]);
    // 문서를 읽는 조회도 cache 손상을 원본으로 대신 읽었다고 알립니다(ADR-0152 결정 1).
    let structure = envelope(&["query", root, "project"], 0);
    let document = structure
        .get("result")
        .unwrap()
        .get("documents")
        .unwrap()
        .as_array()
        .unwrap()[0]
        .get("id")
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned();
    let tree = envelope(&["query", root, "tree", &document], 0);
    let codes: Vec<&str> = tree
        .get("diagnostics")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item.get("code").unwrap().as_str().unwrap())
        .collect();
    assert!(codes.contains(&"cache-damaged"), "{tree:?}");
    let status = envelope(&["cache", "status", root], 0);
    let status = status.get("result").unwrap();
    assert_eq!(status.get("plan").unwrap().as_str(), Some("from-text"));
    assert!(status.get("cache_damage").unwrap().as_str().is_some());
    assert_eq!(
        status.get("journal_quarantine"),
        Some(&JsonValue::Array(Vec::new()))
    );
    let listed = envelope(&["cache", "clean-journal", root], 0);
    assert_eq!(
        listed.get("result").unwrap().get("quarantined"),
        Some(&JsonValue::Array(Vec::new()))
    );
}

#[test]
fn check_project_and_source_span_read_the_same_source_set_as_opening() {
    // 기본값 세트 파일(ADR-0082 결정 4)은 원본 집합 밖이고, 추가 root 문서 목록은 열기와 같이 검사합니다.
    let project = text_project("cli-source-set");
    let design = project.path.join("design");
    let sets = design.join("style-defaults");
    std::fs::create_dir_all(&sets).unwrap();
    std::fs::write(
        sets.join("dense.stellar.yaml"),
        "extends: css\nrow-gap: \"4px\"\n",
    )
    .unwrap();
    let design_arg = design.to_str().unwrap();
    let checked = envelope(&["text-source", "check-project", design_arg], 0);
    assert_eq!(
        checked
            .get("result")
            .unwrap()
            .get("operation")
            .unwrap()
            .as_str(),
        Some("check-project")
    );
    let root_frame = text_document().definition().pages[0].views[0]
        .root_frame
        .to_string();
    let span = envelope(&["query", design_arg, "--source-span", &root_frame], 0);
    assert!(span
        .get("result")
        .unwrap()
        .get("file")
        .unwrap()
        .as_str()
        .unwrap()
        .starts_with("pages/"));

    // 추가 root 문서 목록이 깨졌으면 열기처럼 검사가 실패합니다.
    std::fs::write(design.join("documents.stellar.yaml"), "garbage: [\n").unwrap();
    envelope(&["text-source", "check-project", design_arg], 65);
}

#[test]
fn cache_status_and_warnings_point_only_at_real_repairs() {
    // manifest 손상: 열기는 원본에서 하고, `cache status`도 손상을 보고하며, 경고는 실제로 고치는 길만 말합니다.
    let project = text_project("cli-manifest-damage");
    let root = project.path.to_str().unwrap();
    let generations = project.path.join(".stellar/cache/chunks/generations");
    for entry in std::fs::read_dir(&generations).unwrap() {
        let path = entry.unwrap().path();
        let mut bytes = std::fs::read(&path).unwrap();
        bytes.push(b'x');
        std::fs::write(&path, bytes).unwrap();
    }
    let validated = envelope(&["validate", root], 0);
    let result = validated.get("result").unwrap();
    assert_eq!(issue_codes(result), ["cache-damaged"]);
    let Some(JsonValue::Array(issues)) = result.get("issues") else {
        panic!("issues");
    };
    let message = issues[0].get("message").unwrap().as_str().unwrap();
    assert!(
        message.contains("stellar cache rebuild") && !message.contains("다음 저장"),
        "{message}"
    );
    let status = envelope(&["cache", "status", root], 0);
    assert!(status
        .get("result")
        .unwrap()
        .get("cache_damage")
        .unwrap()
        .as_str()
        .is_some());

    // `--discard-cache-edits`는 rebuild에만 받습니다. 원본과 짝인 cache를 고치는 데는 버릴 편집이 없습니다.
    let rebuilt = envelope(&["cache", "rebuild", "--discard-cache-edits", root], 0);
    assert!(rebuilt
        .get("result")
        .unwrap()
        .get("rebuild")
        .unwrap()
        .get("generation")
        .is_some());
    assert_eq!(
        stellar(&["cache", "gc", "--discard-cache-edits", root])
            .status
            .code(),
        Some(64),
        "다른 명령은 이 선택을 받지 않음"
    );
    let after = envelope(&["cache", "status", root], 0);
    assert_eq!(
        after.get("result").unwrap().get("cache_damage"),
        Some(&JsonValue::Null)
    );
}

/// 사용자 기본값 세트(`brand`, react-native를 잇고 row-gap만 바꿈)를 고르고 export_css fixture 문서를 원본·cache로
/// 저장한 프로젝트.
fn user_set_export_project(tag: &str) -> TempDir {
    let tmp = TempDir::new(tag);
    scaffold_project(&tmp.path);
    let sets = tmp.path.join("design/style-defaults");
    std::fs::create_dir_all(&sets).unwrap();
    std::fs::write(
        sets.join("brand.stellar.yaml"),
        "extends: react-native\nrow-gap: 4px\n",
    )
    .unwrap();
    stellar_ops::style_defaults::set_active(&tmp.path, "brand").unwrap();
    save_text_document(&tmp.path, &stellar_ops::export_css::fixture::document());
    tmp
}

/// 세 View의 export-web·export-styles(react-native)·render(SVG) 결과. revision은 cache 유무에 따라 다른 값이라
/// 빼고(cache revision 또는 원본 revision), 나머지 결과와 SVG bytes를 모읍니다.
fn view_exports(root: &str, out: &Path, label: &str) -> Vec<(String, String)> {
    use stellar_ops::export_css::fixture::id;
    let without_revision = |value: &JsonValue| -> String {
        let fields = value.get("result").unwrap().as_object().unwrap();
        let kept: Vec<(String, JsonValue)> = fields
            .iter()
            .filter(|(key, _)| key != "revision")
            .cloned()
            .collect();
        stellar_cli::json::write(&JsonValue::Object(kept))
    };
    let document = id(1).to_string();
    let mut outputs = Vec::new();
    for view in [3, 4, 5] {
        let view = id(view).to_string();
        let web = envelope(&["export-web", root, &document, &view], 0);
        outputs.push((format!("web {view}"), without_revision(&web)));
        let styles = envelope(
            &[
                "export-styles",
                root,
                &document,
                &view,
                "--target",
                "react-native",
            ],
            0,
        );
        assert_eq!(
            styles
                .get("result")
                .unwrap()
                .get("style_defaults")
                .and_then(|defaults| defaults.get("active"))
                .and_then(JsonValue::as_str),
            Some("brand"),
            "{label}: {styles:?}"
        );
        outputs.push((format!("styles {view}"), without_revision(&styles)));
        let svg = out.join(format!("{label}-{view}.svg"));
        let rendered = envelope(
            &[
                "render",
                root,
                &document,
                &view,
                "--format",
                "svg",
                "--output",
                svg.to_str().unwrap(),
            ],
            0,
        );
        let mut fields = without_revision(&rendered);
        fields = fields.replace(svg.to_str().unwrap(), "<output>");
        outputs.push((format!("render {view}"), fields));
        outputs.push((
            format!("svg {view}"),
            std::fs::read_to_string(&svg).unwrap(),
        ));
    }
    outputs
}

#[test]
fn exports_without_a_cache_match_the_cached_exports_and_keep_the_user_style_set() {
    // 겹침 검증 재현: cache 없이(clone 직후·CI) 또는 손상된 cache 대신 원본에서 연 프로젝트에서 export-web·export-styles·
    // render가 "저장된 generation이 없습니다"(exit 66)로 실패했습니다. 원본이 있는 프로젝트는 원본의 문서를 내보내고,
    // 같은 원본이면 cache가 있을 때와 결과가 같습니다(ADR-0152 개정).
    let tmp = user_set_export_project("export-without-cache");
    let out = TempDir::new("export-without-cache-out");
    let root = tmp.path.to_str().unwrap();
    assert_eq!(
        envelope(&["cache", "status", root], 0)
            .get("result")
            .unwrap()
            .get("plan")
            .and_then(JsonValue::as_str),
        Some("cache")
    );
    let cached = view_exports(root, &out.path, "cache");

    std::fs::remove_dir_all(tmp.path.join(".stellar")).unwrap();
    assert_eq!(view_exports(root, &out.path, "no-cache"), cached);

    envelope(&["cache", "rebuild", root], 0);
    std::fs::write(tmp.path.join(".stellar/cache/chunks/current"), b"garbage\n").unwrap();
    assert_eq!(view_exports(root, &out.path, "damaged-pointer"), cached);
}
