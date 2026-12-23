//! `export` 명령 체계·`--out-dir` 생성 파일·단방향 경고 시험 (XXIV.1.4, XXII.5.3, ADR-0142 결정 2·3).

use stellar_ops::export_css::fixture::{self, id};
use stellar_ops::export_files::GENERATED_NOTICE;
use stellar_ops::test_support::{file_digest, save_documents, scaffold_project, TempDir};

use super::SUBCOMMANDS;
use crate::cli::{run, COMMANDS, EXIT_OK, EXIT_USAGE};
use crate::json::{self, JsonValue};

fn stellar(args: &[&str]) -> (i32, Option<JsonValue>, String) {
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run(&args, &mut out, &mut err);
    let text = String::from_utf8(out).unwrap();
    let value = (!text.is_empty())
        .then(|| json::parse(text.trim_end(), json::JsonLimits::default()).unwrap());
    (code, value, String::from_utf8(err).unwrap())
}

fn project(label: &str) -> TempDir {
    let dir = TempDir::new(label);
    scaffold_project(&dir.path);
    save_documents(&dir.path, &[&fixture::document()]);
    dir
}

fn result(value: &JsonValue) -> &JsonValue {
    value.get("result").unwrap()
}

#[test]
fn old_names_and_export_subcommands_are_one_execution_path() {
    let dir = project("export-alias");
    let path = dir.path.to_str().unwrap();
    let (document, view) = (id(1).to_string(), id(3).to_string());
    for (old, new) in [
        (
            vec!["export-web", path, &document, &view],
            vec!["export", "web", path, &document, &view],
        ),
        (
            vec![
                "export-styles",
                path,
                &document,
                &view,
                "--target",
                "react-native",
            ],
            vec![
                "export",
                "styles",
                path,
                &document,
                &view,
                "--target",
                "react-native",
            ],
        ),
    ] {
        let (a, old_value, _) = stellar(&old);
        let (b, new_value, _) = stellar(&new);
        assert_eq!((a, b), (EXIT_OK, EXIT_OK), "{new:?}");
        assert_eq!(
            result(&old_value.unwrap()),
            result(&new_value.unwrap()),
            "{new:?}: 같은 결과"
        );
    }
    // 도움말의 export 설명은 하위 명령을 모두 이름으로 말합니다.
    let summary = COMMANDS
        .iter()
        .find(|(name, _)| *name == "export")
        .unwrap()
        .1;
    for (name, _) in SUBCOMMANDS {
        assert!(summary.contains(name), "{name}");
    }
}

#[test]
fn out_dir_writes_generated_files_with_the_one_way_notice() {
    let dir = project("export-out-dir");
    let before = file_digest(&dir.path);
    let path = dir.path.to_str().unwrap();
    let (document, view) = (id(1).to_string(), id(3).to_string());
    let out = TempDir::new("export-out-dir-out");
    for (args, file, comment) in [
        (vec!["web"], "index.html", "<!--"),
        (
            vec!["styles", "--target", "react-native"],
            "styles.js",
            "//",
        ),
        (vec!["swiftui"], "StellarView.swift", "//"),
        (
            vec!["swiftui", "--platform", "macos"],
            "StellarView.swift",
            "//",
        ),
        (vec!["appkit"], "StellarView.swift", "//"),
        (vec!["compose"], "stellar/generated/StellarView.kt", "//"),
    ] {
        let target_dir = out.path.join(args.join("-"));
        let mut full = vec!["export", args[0], path, &document, &view];
        full.extend_from_slice(&args[1..]);
        let target = target_dir.to_str().unwrap().to_string();
        full.extend_from_slice(&["--out-dir", &target]);
        let (code, value, err) = stellar(&full);
        assert_eq!(code, EXIT_OK, "{full:?}: {err}");
        let value = value.unwrap();
        assert_eq!(
            result(&value).get("notice").unwrap().as_str(),
            Some(GENERATED_NOTICE)
        );
        let written = result(&value).get("written").unwrap().as_array().unwrap();
        assert_eq!(written, &[JsonValue::string(file)], "{full:?}");
        let content = std::fs::read_to_string(target_dir.join(file)).unwrap();
        let notice_line = content
            .lines()
            .find(|line| line.contains(GENERATED_NOTICE))
            .expect("머리 경고");
        assert!(notice_line.starts_with(comment), "{notice_line}");
        let position = content.lines().position(|l| l == notice_line).unwrap();
        assert!(position <= 1, "머리(HTML은 doctype 다음)");
        // 같은 명령을 다시 실행하면 같은 bytes로 교체합니다.
        let (code, _, _) = stellar(&full);
        assert_eq!(code, EXIT_OK);
        assert_eq!(
            std::fs::read_to_string(target_dir.join(file)).unwrap(),
            content
        );
    }
    assert_eq!(file_digest(&dir.path), before, "프로젝트 파일 불변");
}

#[test]
fn out_dir_refuses_user_files_and_bad_options() {
    let dir = project("export-out-dir-user");
    let path = dir.path.to_str().unwrap();
    let (document, view) = (id(1).to_string(), id(3).to_string());
    let out = TempDir::new("export-out-dir-user-out");
    std::fs::write(out.path.join("main.swift"), "// 사용자 코드\n").unwrap();
    let target = out.path.to_str().unwrap();
    let (code, value, stderr) = stellar(&[
        "export",
        "swiftui",
        path,
        &document,
        &view,
        "--out-dir",
        target,
    ]);
    assert_eq!(code, 1);
    let value = value.unwrap();
    assert!(!json::write(&value).contains("main.swift"));
    assert!(stderr.contains("main.swift"));
    assert_eq!(
        value.get("error").unwrap().get("code").unwrap().as_str(),
        Some("export-user-files")
    );
    assert_eq!(
        std::fs::read_to_string(out.path.join("main.swift")).unwrap(),
        "// 사용자 코드\n",
        "사용자 파일 보존"
    );
    assert!(!out.path.join("StellarView.swift").exists());
    for args in [
        vec![
            "export",
            "styles",
            path,
            &document,
            &view,
            "--out-dir",
            target,
        ],
        vec![
            "export",
            "styles",
            path,
            &document,
            &view,
            "--target",
            "web",
            "--out-dir",
            target,
        ],
        vec![
            "export",
            "compose",
            path,
            &document,
            &view,
            "--platform",
            "ios",
            "--out-dir",
            target,
        ],
        vec!["export", "web", path, &document, &view, "--out-dir"],
        vec!["export", "web", path, &document, &view, "--platform", "ios"],
    ] {
        let (code, value, err) = stellar(&args);
        assert_eq!(code, EXIT_USAGE, "{args:?}: {err}");
        assert!(value.is_none());
    }
}

/// 명령 목록 inventory. 명령을 더하면 이 목록을 고치면서 그 명령이 생성 코드를 문서로 되돌리지 않는지 확인합니다
/// (XXII.5.3 "round-trip command 없음").
const COMMAND_INVENTORY: &[&str] = &[
    "help",
    "version",
    "inspect",
    "query",
    "validate",
    "diagnose",
    "semantic-diff",
    "semantic-merge",
    "migrate",
    "diff-summary",
    "ci",
    "render",
    "export",
    "export-web",
    "export-styles",
    "css",
    "style-defaults",
    "apply",
    "context",
    "guides",
    "flow-source",
    "component-source",
    "git",
    "library",
    "text-source",
    "cache",
    "assets",
    "diagnostics",
    "merge-driver",
];

#[test]
fn no_command_imports_generated_code_back() {
    // XXII.5.3 완료 기준 "round-trip command 없음". 명령 목록은 inventory와 같아야 하고, 그 가운데 생성 코드를 읽어 문서로
    // 되돌리는 명령은 없습니다. 파일을 입력으로 받는 명령(apply, css paste, text-source check, flow-source put)은 Stellar 형식만 받으므로
    // 생성 파일을 주면 거부하고 문서를 바꾸지 않습니다.
    let names: Vec<&str> = COMMANDS.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        names, COMMAND_INVENTORY,
        "명령을 더하면 inventory와 이 시험을 함께 검토"
    );
    let export = COMMANDS
        .iter()
        .find(|(name, _)| *name == "export")
        .unwrap()
        .1;
    assert!(export.contains("생성 코드를 다시 가져오는 명령 없음"));

    let dir = project("export-no-round-trip");
    let path = dir.path.to_str().unwrap();
    let (document, view) = (id(1).to_string(), id(3).to_string());
    let out = TempDir::new("export-no-round-trip-out");
    let mut generated = Vec::new();
    for (kind, extra, file) in [
        ("web", None, "index.html"),
        ("styles", Some(["--target", "react-native"]), "styles.js"),
        ("swiftui", None, "StellarView.swift"),
    ] {
        let target = out.path.join(kind);
        let target_text = target.to_str().unwrap().to_string();
        let mut args = vec![
            "export",
            kind,
            path,
            &document,
            &view,
            "--out-dir",
            &target_text,
        ];
        if let Some(extra) = &extra {
            args.extend_from_slice(extra);
        }
        let (code, _, err) = stellar(&args);
        assert_eq!(code, EXIT_OK, "{err}");
        generated.push(target.join(file));
    }
    let before = file_digest(&dir.path);
    let node = id(10).to_string();
    for file in &generated {
        let file = file.to_str().unwrap();
        for args in [
            vec!["apply", path, file],
            vec!["css", "paste", path, &document, &node, file],
            vec!["text-source", "check", file],
            vec!["flow-source", "put", path, file],
        ] {
            let (code, _, _) = stellar(&args);
            // 인자는 맞아 입력 해석까지 갑니다(사용법 오류가 아님). 받지 못한 선언을 건너뛰는 css paste는 성공(0)일 수
            // 있으므로 판정 기준은 문서 파일 불변입니다.
            assert_ne!(code, EXIT_USAGE, "{args:?}");
            assert_eq!(
                file_digest(&dir.path),
                before,
                "{args:?}: 생성 파일을 문서로 받음"
            );
        }
    }
    assert_eq!(file_digest(&dir.path), before, "문서 불변");
}

#[test]
fn failed_restore_reports_the_backup_only_on_stderr() {
    use stellar_ops::export_web_write::WriteError;
    let error = super::write_error(WriteError::RestoreFailed {
        cause: Box::new(WriteError::UserFiles(vec!["private.txt".into()])),
        restore: std::io::ErrorKind::PermissionDenied.into(),
        backup: "/work/.web.stellar-old".into(),
    });
    assert!(!error.message.contains("private.txt") && !error.message.contains("/work"));
    assert!(error.context.unwrap().contains("/work/.web.stellar-old"));
}
