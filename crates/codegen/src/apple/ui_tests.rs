//! XXII.3.1 검증: view tree golden(static fixture), Control contract 매핑과 노트, `swiftc -typecheck` compile fixture.

use stellar_target_profile::spec::TargetProfile;

use super::*;
use crate::fixture::{self as fx, Fixture};

pub(crate) fn ui(fixture: &Fixture, profile: &TargetProfile, dialect: AppleDialect) -> AppleExport {
    export_apple_ui(&fixture.ir(profile), &AppleOptions::new(dialect)).expect("export")
}

/// `src/apple/golden/<name>` golden과 비교합니다. `STELLAR_UPDATE_SNAPSHOT_FIXTURES`가 있으면 먼저 갱신합니다.
pub(crate) fn check_golden(dir: &str, name: &str, actual: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(dir)
        .join(name);
    if std::env::var_os("STELLAR_UPDATE_SNAPSHOT_FIXTURES").is_some() {
        std::fs::create_dir_all(path.parent().expect("부모")).expect("golden 디렉터리");
        std::fs::write(&path, actual).expect("golden 갱신");
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        actual == expected,
        "{name}이 golden과 다릅니다. 의도한 변경이면 STELLAR_UPDATE_SNAPSHOT_FIXTURES=1로 갱신하세요.\n{actual}"
    );
}

pub(crate) const GOLDEN: &str = "src/apple/golden";

#[test]
fn view_sources_match_golden_static_fixtures() {
    // 검증 기준(XXII.3.1) golden source: 같은 IR·옵션의 view tree가 golden과 byte 단위로 같습니다.
    let fixture = Fixture::new();
    for (name, input, profile, dialect) in [
        (
            "ios_swiftui_view.swift",
            &fixture,
            fx::ios_profile(),
            AppleDialect::SwiftUi,
        ),
        (
            "mac_swiftui_view.swift",
            &fixture,
            fx::mac_profile(),
            AppleDialect::SwiftUi,
        ),
        (
            "mac_appkit_view.swift",
            &fixture,
            fx::mac_profile(),
            AppleDialect::AppKit,
        ),
    ] {
        let first = ui(input, &profile, dialect);
        assert_eq!(first, ui(input, &profile, dialect), "{name} 결정론");
        check_golden(GOLDEN, name, &first.source);
    }
}
