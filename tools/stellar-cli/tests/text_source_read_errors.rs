//! 텍스트 원본 읽기 오류의 CLI 출력 위치(ADR-0149 결정 5·6).
//!
//! merge driver 없이 `git merge`가 남긴 충돌 표시는 표시 줄과 해결 안내로 알립니다. 고치기 전에는 표시 다음 줄을
//! 가리키는 `[parse] simple key expect ':'` 문법 오류였고 충돌이라는 말이 없었습니다.
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use stellar_cli::json::{parse, JsonLimits, JsonValue};
use stellar_ops::test_support::{large_document, save_documents, scaffold_project, TempDir};

const STELLAR: &str = env!("CARGO_BIN_EXE_stellar");

fn stellar(root: &Path, home: &Path, args: &[&str]) -> (i32, JsonValue) {
    let output = Command::new(STELLAR)
        .args(args)
        .current_dir(root)
        .env_clear()
        .env("HOME", home)
        .output()
        .unwrap();
    let json = parse(
        std::str::from_utf8(&output.stdout).unwrap().trim(),
        JsonLimits::default(),
    )
    .unwrap_or_else(|e| panic!("{e:?}: {}", String::from_utf8_lossy(&output.stdout)));
    (output.status.code().unwrap(), json)
}

fn git(root: &Path, home: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", home.join(".gitconfig"))
        .env("HOME", home)
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .current_dir(root)
        .output()
        .unwrap()
}

fn git_ok(root: &Path, home: &Path, args: &[&str]) {
    let out = git(root, home, args);
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// `design/pages` 아래 첫 View 파일.
fn view_file(root: &Path) -> PathBuf {
    let page = fs::read_dir(root.join("design/pages"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::read_dir(page)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.is_file())
        .unwrap()
}

/// 첫 `width` 줄을 `value`로 바꿉니다.
fn set_first_width(path: &Path, value: &str) {
    let text = fs::read_to_string(path).unwrap();
    let start = text.find("      width: ").unwrap();
    let end = start + text[start..].find('\n').unwrap();
    fs::write(
        path,
        format!("{}      width: \"{value}\"{}", &text[..start], &text[end..]),
    )
    .unwrap();
}

#[test]
fn leftover_conflict_markers_point_at_the_marker_line_with_resolution_hint() {
    if Command::new("git").arg("--version").output().is_err() {
        return;
    }
    let fixture = TempDir::new("text-conflict-markers");
    let root = fixture.path.join("project");
    let home = fixture.path.join("home");
    fs::create_dir(&home).unwrap();
    fs::write(home.join(".gitconfig"), "").unwrap();
    scaffold_project(&root);
    let model = large_document(4);
    save_documents(&root, &[&model]);
    assert_eq!(stellar(&root, &home, &["text-source", "adopt", "."]).0, 0);
    git_ok(&root, &home, &["init", "-q", "-b", "main"]);
    git_ok(&root, &home, &["add", "."]);
    git_ok(&root, &home, &["commit", "-qm", "base"]);

    // 두 branch가 같은 줄을 다르게 바꾸고, driver 없이 텍스트 merge합니다.
    let view = view_file(&root);
    for (branch, width) in [("a", "11px"), ("b", "12px")] {
        git_ok(&root, &home, &["switch", "-qc", branch, "main"]);
        set_first_width(&view, width);
        git_ok(&root, &home, &["commit", "-qam", branch]);
    }
    let merged = git(&root, &home, &["merge", "--no-edit", "a"]);
    assert_ne!(merged.status.code(), Some(0), "텍스트 merge는 충돌");
    let text = fs::read_to_string(&view).unwrap();
    let marker = text
        .lines()
        .position(|line| line.starts_with("<<<<<<<"))
        .expect("충돌 표시")
        + 1;
    let relative = view
        .strip_prefix(root.join("design"))
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let place = format!("{relative}:{marker}:1");

    let (exit, json) = stellar(&root, &home, &["text-source", "check-project", "design"]);
    assert_eq!(exit, 65, "{json:?}");
    let error = json.get("error").unwrap();
    let message = error.get("message").unwrap().as_str().unwrap();
    assert!(message.contains(&place), "{message}");
    assert!(message.contains("Git 병합 충돌 표시"), "{message}");
    assert!(
        message.contains("stellar merge-driver resolve"),
        "{message}"
    );

    let document = model.document_id().to_string();
    let (_, json) = stellar(&root, &home, &["query", ".", "tree", &document]);
    let diagnostics = format!("{:?}", json.get("diagnostics").unwrap());
    assert!(
        diagnostics.contains(&format!("{place}: [merge-conflict]")),
        "{diagnostics}"
    );
}

/// 의미 오류와 파일 크기 오류도 `check-project`가 파일·줄·열을 냅니다(ADR-0149 결정 5). 고치기 전에는
/// `알 수 없는 키: colour`(경로 없음), `텍스트 원본 I/O: FileTooLarge`(exit 74)였습니다.
#[test]
fn check_project_names_the_file_line_and_column_of_semantic_errors() {
    let fixture = TempDir::new("text-check-locations");
    let root = fixture.path.join("project");
    let home = fixture.path.join("home");
    fs::create_dir(&home).unwrap();
    scaffold_project(&root);
    save_documents(&root, &[&large_document(4)]);
    assert_eq!(stellar(&root, &home, &["text-source", "adopt", "."]).0, 0);
    let view = view_file(&root);
    let relative = view
        .strip_prefix(root.join("design"))
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let original = fs::read_to_string(&view).unwrap();

    // node 하나에 모르는 키.
    let at = original.find("    display_name: ").unwrap();
    let line_end = at + original[at..].find('\n').unwrap() + 1;
    fs::write(
        &view,
        format!(
            "{}    colour: red\n{}",
            &original[..line_end],
            &original[line_end..]
        ),
    )
    .unwrap();
    let line = original[..line_end].matches('\n').count() + 1;
    let (exit, json) = stellar(&root, &home, &["text-source", "check-project", "design"]);
    assert_eq!(exit, 69, "{json:?}");
    let message = json
        .get("error")
        .unwrap()
        .get("message")
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        message.contains(&format!("{relative}:{line}:5: node ")),
        "{message}"
    );
    assert!(message.contains("알 수 없는 키: colour"), "{message}");

    // 1 MiB를 넘는 파일: 경로와 dataerr.
    let big = original.replacen(
        "    display_name: ",
        &format!("    display_name: {}", "x".repeat(1_100_000)),
        1,
    );
    fs::write(&view, big).unwrap();
    let (exit, json) = stellar(&root, &home, &["text-source", "check-project", "design"]);
    assert_eq!(exit, 65, "{json:?}");
    let message = json
        .get("error")
        .unwrap()
        .get("message")
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned();
    // 문장은 크기 한도 결정(ADR-0148)의 것입니다: 경로, 파일 크기, 파일 하나의 상한.
    assert!(
        message.contains(&format!("{relative}: 파일 크기 "))
            && message.contains("파일 하나의 상한"),
        "{message}"
    );
}

/// 읽지 못한 원본 파일도 `check-project`가 경로를 냅니다(ADR-0149 결정 5). 고치기 전에는 원인이 I/O면 위치를
/// 버려 `텍스트 원본 I/O: PermissionDenied`만 나왔습니다.
#[cfg(unix)]
#[test]
fn check_project_names_the_file_it_could_not_read() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = TempDir::new("text-check-unreadable");
    let root = fixture.path.join("project");
    let home = fixture.path.join("home");
    fs::create_dir(&home).unwrap();
    scaffold_project(&root);
    save_documents(&root, &[&large_document(4)]);
    assert_eq!(stellar(&root, &home, &["text-source", "adopt", "."]).0, 0);
    let view = view_file(&root);
    let relative = view
        .strip_prefix(root.join("design"))
        .unwrap()
        .to_string_lossy()
        .into_owned();
    fs::set_permissions(&view, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&view).is_ok() {
        // 권한 검사를 받지 않는 사용자(root)는 재현할 수 없습니다.
        fs::set_permissions(&view, fs::Permissions::from_mode(0o644)).unwrap();
        return;
    }
    let (exit, json) = stellar(&root, &home, &["text-source", "check-project", "design"]);
    fs::set_permissions(&view, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(exit, 77, "{json:?}");
    let error = json.get("error").unwrap();
    assert_eq!(
        error.get("code"),
        Some(&JsonValue::string("text-source-io"))
    );
    let message = error.get("message").unwrap().as_str().unwrap();
    assert!(
        message.contains(&format!("{relative}: PermissionDenied")),
        "{message}"
    );
}
