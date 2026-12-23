//! 저장 generation → `stellar export swiftui|appkit|compose` golden (XXII.3·XXII.4, ADR-0107 결정 8).
//!
//! - golden: `tests/export_fixtures/native-*`. `UPDATE_EXPORT_GOLDENS=1`이면 다시 씁니다.
//! - Swift golden을 다시 쓰면 commit 전에 `xcrun --sdk <sdk> swiftc -typecheck -target <target> <golden>`으로 검사합니다:
//!   ios는 `iphonesimulator`·`arm64-apple-ios26.0-simulator`, macos·appkit은 `macosx`·`arm64-apple-macos26.0`.
//! - 프로젝트 파일을 바꾸지 않습니다.

use stellar_ops::export_css::fixture::{self, id};
use stellar_ops::test_support::{file_digest, save_documents, scaffold_project, TempDir};

use crate::support::{envelope, golden};

#[test]
fn saved_view_exports_to_swiftui_appkit_and_compose() {
    let dir = TempDir::new("export-native-cli");
    scaffold_project(&dir.path);
    save_documents(&dir.path, &[&fixture::document()]);
    let path = dir.path.to_str().unwrap();
    let (document, view) = (id(1).to_string(), id(3).to_string());
    let before = file_digest(&dir.path);
    for (target, flags, profile, file) in [
        ("swiftui", &[][..], "ios", "native-swiftui-ios.swift"),
        (
            "swiftui",
            &["--platform", "macos"][..],
            "macos",
            "native-swiftui-macos.swift",
        ),
        ("appkit", &[][..], "macos", "native-appkit.swift"),
        ("compose", &[][..], "android", "native-compose.kt"),
    ] {
        let mut args = vec!["export", target, path, &document, &view];
        args.extend_from_slice(flags);
        let value = envelope(&args, 0);
        let result = value.get("result").unwrap();
        assert_eq!(result.get("profile").unwrap().as_str(), Some(profile));
        golden(file, result.get("source").unwrap().as_str().unwrap());
    }
    assert_eq!(
        before,
        file_digest(&dir.path),
        "프로젝트 파일을 바꾸지 않습니다"
    );
}
