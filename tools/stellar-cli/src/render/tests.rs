//! `render`·`export png|svg` golden output 시험 (XXIV.1.4, ADR-0142 결정 2).
//!
//! - SVG golden은 ops 시험과 같은 파일(`crates/ops/src/export_svg/golden-plain-x2.svg`)입니다. 명령 출력과 library 출력이
//!   같은 bytes여야 합니다.
//! - PNG golden은 `golden-plain-x2.png`입니다(`STELLAR_UPDATE_GOLDEN=1`로 다시 씀).
//! - `render`와 `export png|svg`는 같은 bytes를 씁니다. 프로젝트 파일은 바뀌지 않습니다.

use stellar_ops::export_png::fixture::{document, document_id, view_id, Variant};
use stellar_ops::test_support::{file_digest, save_documents, scaffold_project, TempDir};

use crate::cli::{run, EXIT_OK, EXIT_USAGE};
use crate::json::{self, JsonValue};

const SVG_GOLDEN: &str = include_str!("../../../../crates/ops/src/export_svg/golden-plain-x2.svg");
const PNG_GOLDEN: &[u8] = include_bytes!("golden-plain-x2.png");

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

fn project(label: &str, variant: Variant) -> TempDir {
    let dir = TempDir::new(label);
    scaffold_project(&dir.path);
    save_documents(&dir.path, &[&document(variant)]);
    dir
}

fn ids() -> (String, String) {
    (document_id().to_string(), view_id().to_string())
}

fn result_str<'a>(value: &'a JsonValue, key: &str) -> Option<&'a str> {
    value.get("result")?.get(key)?.as_str()
}

#[test]
fn render_writes_the_golden_svg_and_png() {
    let dir = project("render-golden", Variant::Plain);
    let before = file_digest(&dir.path);
    let out = TempDir::new("render-golden-out");
    let (document, view) = ids();
    let path = dir.path.to_str().unwrap();
    let svg = out.path.join("view.svg");
    let (code, value, err) = stellar(&[
        "render",
        path,
        &document,
        &view,
        "--output",
        svg.to_str().unwrap(),
        "--scale",
        "2",
    ]);
    assert_eq!(code, EXIT_OK, "{err}");
    let value = value.unwrap();
    assert_eq!(result_str(&value, "format"), Some("svg"), "확장자로 형식");
    assert_eq!(
        std::fs::read_to_string(&svg).unwrap(),
        SVG_GOLDEN,
        "SVG golden"
    );
    assert_eq!(
        value.get("result").unwrap().get("groups").unwrap().as_i64(),
        Some(2)
    );

    let png = out.path.join("view.png");
    let (code, value, err) = stellar(&[
        "render",
        path,
        &document,
        &view,
        "--output",
        png.to_str().unwrap(),
        "--scale",
        "2",
    ]);
    assert_eq!(code, EXIT_OK, "{err}");
    assert_eq!(result_str(&value.unwrap(), "format"), Some("png"));
    let bytes = std::fs::read(&png).unwrap();
    if std::env::var_os("STELLAR_UPDATE_GOLDEN").is_some() {
        std::fs::write(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/src/render/golden-plain-x2.png"
            ),
            &bytes,
        )
        .unwrap();
    }
    assert_eq!(bytes, PNG_GOLDEN, "PNG golden");

    // export png|svg는 형식을 고정한 같은 명령입니다.
    for (format, golden) in [("svg", SVG_GOLDEN.as_bytes()), ("png", PNG_GOLDEN)] {
        let file = out.path.join(format!("export.{format}"));
        let (code, value, err) = stellar(&[
            "export",
            format,
            path,
            &document,
            &view,
            "--output",
            file.to_str().unwrap(),
            "--scale",
            "2",
        ]);
        assert_eq!(code, EXIT_OK, "{format}: {err}");
        assert_eq!(
            value.unwrap().get("command").unwrap().as_str(),
            Some("export")
        );
        assert_eq!(std::fs::read(&file).unwrap(), golden, "{format}");
    }
    assert_eq!(file_digest(&dir.path), before, "프로젝트 파일 불변");
}

#[test]
fn format_option_and_extension_rules() {
    let dir = project("render-format", Variant::Plain);
    let out = TempDir::new("render-format-out");
    let (document, view) = ids();
    let path = dir.path.to_str().unwrap();
    let file = |name: &str| out.path.join(name).to_str().unwrap().to_string();
    let repeated = |flag| {
        let file = file("repeated.svg");
        [
            "render", path, &document, &view, "--output", &file, flag, flag,
        ]
        .map(str::to_string)
    };
    let repeated = [repeated("--accept-issues"), repeated("--omit-skipped")];
    for args in [
        // 확인 옵션을 두 번 씀.
        repeated[0].iter().map(String::as_str).collect(),
        repeated[1].iter().map(String::as_str).collect(),
        // 형식을 정할 수 없음.
        vec![
            "render",
            path,
            &document,
            &view,
            "--output",
            &file("view.out"),
        ],
        // --format과 확장자가 다르면 요청 검사가 거부합니다.
        vec![
            "render",
            path,
            &document,
            &view,
            "--output",
            &file("view.png"),
            "--format",
            "svg",
        ],
        vec![
            "render",
            path,
            &document,
            &view,
            "--output",
            &file("v.svg"),
            "--format",
            "gif",
        ],
        // SVG는 PNG 색 profile을 받지 않습니다.
        vec![
            "render",
            path,
            &document,
            &view,
            "--output",
            &file("v.svg"),
            "--profile",
            "srgb",
        ],
        // export png|svg는 --format을 받지 않습니다.
        vec![
            "export",
            "svg",
            path,
            &document,
            &view,
            "--output",
            &file("v.svg"),
            "--format",
            "svg",
        ],
        vec!["render", path, &document, &view],
        vec!["export", "gif", path, &document, &view],
    ] {
        let (code, value, err) = stellar(&args);
        assert_eq!(code, EXIT_USAGE, "{args:?}: {err}");
        assert!(value.is_none(), "{args:?}: 사용법 오류는 stdout 없음");
    }
    assert_eq!(
        std::fs::read_dir(&out.path).unwrap().count(),
        0,
        "쓰지 않음"
    );
}

#[test]
fn failures_share_the_png_classification_and_write_nothing() {
    let out = TempDir::new("render-fail-out");
    let (document, view) = ids();
    // headless Text는 빠진 node입니다. 두 형식 모두 같은 분류이고 code 접두어만 다릅니다.
    let dir = project("render-fail-text", Variant::WithText);
    let path = dir.path.to_str().unwrap();
    for format in ["png", "svg"] {
        let file = out.path.join(format!("text.{format}"));
        let (code, value, _) = stellar(&[
            "render",
            path,
            &document,
            &view,
            "--output",
            file.to_str().unwrap(),
        ]);
        assert_eq!(code, 1, "{format}");
        let value = value.unwrap();
        let error = value.get("error").unwrap();
        assert_eq!(
            error.get("code").unwrap().as_str(),
            Some(format!("{format}-skipped-nodes").as_str())
        );
        assert!(!file.exists(), "{format}: 실패는 파일을 쓰지 않음");
    }
    let dir = project("render-fail-write", Variant::Plain);
    let target = out.path.join("missing/private.png");
    let target = target.to_str().unwrap();
    let (code, value, stderr) = stellar(&[
        "render",
        dir.path.to_str().unwrap(),
        &document,
        &view,
        "--output",
        target,
    ]);
    assert_eq!(code, 73);
    let value = json::write(&value.unwrap());
    assert!(value.contains("png-write-failed"));
    assert!(!value.contains("private.png"));
    assert!(stderr.contains(target));

    // shadow: PNG는 CPU target 미지원(렌더 실패), SVG는 래스터 경계 형식 차단입니다.
    let dir = project("render-fail-shadow", Variant::WithShadow);
    let path = dir.path.to_str().unwrap();
    for (format, expected) in [("png", "png-unsupported"), ("svg", "svg-rejected")] {
        let file = out.path.join(format!("shadow.{format}"));
        let (code, value, _) = stellar(&[
            "render",
            path,
            &document,
            &view,
            "--output",
            file.to_str().unwrap(),
        ]);
        assert_eq!(code, 1, "{format}");
        let value = value.unwrap();
        assert_eq!(
            value.get("error").unwrap().get("code").unwrap().as_str(),
            Some(expected)
        );
        assert!(!file.exists());
    }
}
