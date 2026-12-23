//! `render`·`export png|svg` golden output 시험 (XXIV.1.4, ADR-0142 결정 2).
//!
//! - SVG golden은 ops 시험과 같은 파일(`crates/ops/src/export_svg/golden-plain-x2.svg`)입니다. 명령 출력과 library 출력이
//!   같은 bytes여야 합니다.
//! - PNG golden은 `tests/export_fixtures/render-plain-x2.png`입니다(`STELLAR_UPDATE_GOLDEN=1`로 다시 씀).
//! - `render`와 `export png|svg`는 같은 bytes를 씁니다. 프로젝트 파일은 바뀌지 않습니다.

use stellar_cli::json::JsonValue;
use stellar_ops::export_png::fixture::{document, document_id, view_id, Variant};
use stellar_ops::test_support::{file_digest, save_documents, scaffold_project, TempDir};

use crate::support::envelope;

const SVG_GOLDEN: &str = include_str!("../../../crates/ops/src/export_svg/golden-plain-x2.svg");
const PNG_GOLDEN: &[u8] = include_bytes!("export_fixtures/render-plain-x2.png");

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
    let value = envelope(
        &[
            "render",
            path,
            &document,
            &view,
            "--output",
            svg.to_str().unwrap(),
            "--scale",
            "2",
        ],
        0,
    );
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
    let value = envelope(
        &[
            "render",
            path,
            &document,
            &view,
            "--output",
            png.to_str().unwrap(),
            "--scale",
            "2",
        ],
        0,
    );
    assert_eq!(result_str(&value, "format"), Some("png"));
    let bytes = std::fs::read(&png).unwrap();
    if std::env::var_os("STELLAR_UPDATE_GOLDEN").is_some() {
        std::fs::write(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/export_fixtures/render-plain-x2.png"
            ),
            &bytes,
        )
        .unwrap();
    }
    assert_eq!(bytes, PNG_GOLDEN, "PNG golden");

    // export png|svg는 형식을 고정한 같은 명령입니다.
    for (format, golden) in [("svg", SVG_GOLDEN.as_bytes()), ("png", PNG_GOLDEN)] {
        let file = out.path.join(format!("export.{format}"));
        let value = envelope(
            &[
                "export",
                format,
                path,
                &document,
                &view,
                "--output",
                file.to_str().unwrap(),
                "--scale",
                "2",
            ],
            0,
        );
        assert_eq!(value.get("command").unwrap().as_str(), Some("export"));
        assert_eq!(std::fs::read(&file).unwrap(), golden, "{format}");
    }
    assert_eq!(file_digest(&dir.path), before, "프로젝트 파일 불변");
}
