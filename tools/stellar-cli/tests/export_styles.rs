//! 저장 generation → 실제 `stellar export-web`·`export-styles` → 기본값 세트 두 개 × 대상 두 개 golden (IX.11.30).
//!
//! - golden: `tests/export_fixtures/<세트>-web.html`(export-web HTML), `<세트>-react-native.js`(RN StyleSheet).
//!   `UPDATE_EXPORT_GOLDENS=1`이면 다시 씁니다.
//! - export-web CSS의 요소 규칙이 `style-defaults resolve`의 명시 값(layout record·payload 크기)과 같은지 확인합니다.

use stellar_cli::json::JsonValue;
use stellar_ops::export_css::fixture::{self, id};
use stellar_ops::style_defaults::set_active;
use stellar_ops::test_support::{file_digest, save_documents, scaffold_project, TempDir};

use crate::support::{envelope, golden};

fn result<'a>(value: &'a JsonValue, key: &str) -> &'a JsonValue {
    value.get("result").unwrap().get(key).unwrap()
}

#[test]
fn two_sets_by_two_targets_match_goldens_and_leave_project_bytes_unchanged() {
    let dir = TempDir::new("export-styles");
    scaffold_project(&dir.path);
    save_documents(&dir.path, &[&fixture::document()]);
    let path = dir.path.to_str().unwrap();
    // 새 프로젝트의 기본값 세트는 css입니다. 두 번째는 같은 프로젝트의 세트만 바꿉니다.
    for set in ["css", "react-native"] {
        if set != "css" {
            set_active(&dir.path, set).unwrap();
        }
        let (document, view) = (id(1).to_string(), id(3).to_string());
        let before = file_digest(&dir.path);
        let web = envelope(&["export-web", path, &document, &view], 0);
        assert_eq!(result(&web, "format").as_str(), Some("css-layout-html"));
        golden(
            &format!("{set}-web.html"),
            result(&web, "html").as_str().unwrap(),
        );
        let rn = envelope(
            &[
                "export-styles",
                path,
                &document,
                &view,
                "--target",
                "react-native",
            ],
            0,
        );
        assert_eq!(
            result(&rn, "style_defaults")
                .get("active")
                .unwrap()
                .as_str(),
            Some(set)
        );
        assert_eq!(
            result(&rn, "style_defaults")
                .get("target")
                .unwrap()
                .as_str(),
            Some("react-native")
        );
        golden(
            &format!("{set}-react-native.js"),
            result(&rn, "source").as_str().unwrap(),
        );
        let styles = envelope(&["export-styles", path, &document, &view], 0);
        let base = result(&styles, "base_rules").as_str().unwrap();
        // 세트와 대상 기본값이 같으면(css → web) 기반 규칙이 없습니다.
        assert_eq!(base.is_empty(), set == "css");
        if !base.is_empty() {
            assert!(result(&web, "html").as_str().unwrap().contains(base));
        }
        assert_eq!(file_digest(&dir.path), before);
    }
}
