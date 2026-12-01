//! 저장 View → SVG 내보내기 테스트 (XXIV.1.4, ADR-0142 결정 1).

use super::*;
use crate::export_png::fixture::{document, document_id, view_id, Variant};
use crate::snapshot::open_snapshot;
use crate::test_support::{file_digest, save_documents, scaffold_project, TempDir};

/// fixture View(Variant::Plain, 배율 2)의 SVG golden.
const GOLDEN: &str = include_str!("golden-plain-x2.svg");

fn project(label: &str, variant: Variant) -> TempDir {
    let dir = TempDir::new(label);
    scaffold_project(&dir.path);
    save_documents(&dir.path, &[&document(variant)]);
    dir
}

fn request(dir: &TempDir, scale: f32) -> ViewExportRequest {
    ViewExportRequest {
        document: document_id(),
        view: view_id(),
        scale,
        background: None,
        output: dir.path.join("out.svg"),
        accept_issues: false,
        omit_skipped: false,
    }
}

#[test]
fn saved_view_exports_to_the_golden_svg() {
    let dir = project("svg-view", Variant::Plain);
    let before = file_digest(&dir.path);
    let snapshot = open_snapshot(&dir.path).unwrap();
    let rendered = render_view_svg(&snapshot, &request(&dir, 2.0)).unwrap();
    if std::env::var_os("STELLAR_UPDATE_GOLDEN").is_some() {
        std::fs::write(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/src/export_svg/golden-plain-x2.svg"
            ),
            rendered.document.as_str(),
        )
        .unwrap();
    }
    assert_eq!(rendered.document.as_str(), GOLDEN, "golden 출력");
    assert!(
        !rendered.document.as_str().contains("<text"),
        "Text 요소 없음"
    );
    assert!(
        !dir.path.join("out.svg").exists(),
        "render는 파일을 쓰지 않음"
    );
    assert_eq!(file_digest(&dir.path), before, "프로젝트 파일 불변");
    let outcome = export_view_svg(&snapshot, &request(&dir, 2.0)).unwrap();
    let bytes = std::fs::read(dir.path.join("out.svg")).unwrap();
    assert_eq!(bytes, GOLDEN.as_bytes(), "저장 파일 = golden");
    assert_eq!(outcome.bytes, bytes.len() as u64);
    assert_eq!(outcome.groups, 2, "Frame 둘");
    assert_eq!(outcome.vector_nodes, 2);
    assert!(outcome.skipped.is_empty() && outcome.accepted.is_empty());
}

#[test]
fn background_scale_and_extension_follow_the_request() {
    let dir = project("svg-view-bg", Variant::Plain);
    let snapshot = open_snapshot(&dir.path).unwrap();
    let mut req = request(&dir, 1.0);
    req.background = Some("#00ff00".into());
    let text = render_view_svg(&snapshot, &req)
        .unwrap()
        .document
        .into_string();
    assert!(text.contains("width=\"40\" height=\"20\""), "{text}");
    assert_ne!(text, GOLDEN);
    req.output = dir.path.join("out.png");
    assert!(matches!(
        render_view_svg(&snapshot, &req),
        Err(ViewSvgError::Prepare(ViewExportError::InvalidRequest(_)))
    ));
}

#[test]
fn skipped_text_needs_confirmation_and_raster_effects_are_blocked() {
    let dir = project("svg-view-text", Variant::WithText);
    let snapshot = open_snapshot(&dir.path).unwrap();
    let mut req = request(&dir, 1.0);
    assert!(matches!(
        export_view_svg(&snapshot, &req),
        Err(ViewSvgError::Prepare(ViewExportError::SkippedNodes(nodes))) if nodes.len() == 1
    ));
    assert!(!dir.path.join("out.svg").exists());
    req.omit_skipped = true;
    assert_eq!(export_view_svg(&snapshot, &req).unwrap().skipped.len(), 1);

    let dir = project("svg-view-shadow", Variant::WithShadow);
    let snapshot = open_snapshot(&dir.path).unwrap();
    let error = export_view_svg(&snapshot, &request(&dir, 1.0)).unwrap_err();
    let ViewSvgError::Prepare(ViewExportError::Rejected(message)) = &error else {
        panic!("{error:?}");
    };
    assert!(message.contains("형식 차단"), "{message}");
    // 사용자가 고칠 수 있게 거부 문장에 node와 기능 이름이 들어갑니다(ADR-0142 결정 1).
    assert!(
        message.contains("node 00000000-000b-7000-8000-00000000000b의 DropShadow 기능"),
        "{message}"
    );
    assert!(
        !dir.path.join("out.svg").exists(),
        "실패는 파일을 쓰지 않음"
    );
}

#[test]
fn write_failure_creates_nothing() {
    let dir = project("svg-view-write", Variant::Plain);
    let snapshot = open_snapshot(&dir.path).unwrap();
    let mut req = request(&dir, 1.0);
    req.output = dir.path.join("missing-dir").join("out.svg");
    assert!(matches!(
        export_view_svg(&snapshot, &req),
        Err(ViewSvgError::Save { .. })
    ));
    assert!(
        !dir.path.join("missing-dir").exists(),
        "디렉터리를 만들지 않음"
    );
}

/// 같은 스냅샷에서 Web 내보내기와 조회가 본 활성 세트 판정: 풀었으면 세트 이름, 못 풀었으면 (내보내기 진단 문장,
/// 조회 code).
fn export_and_query_set(snapshot: &ProjectSnapshot) -> Result<String, (String, &'static str)> {
    use crate::export_png::fixture::id;
    use crate::query::{node_layout, LayoutUnavailable};
    let web = crate::web_frame::export_web_frame(snapshot, document_id(), view_id()).unwrap();
    let invalid = web
        .diagnostics
        .iter()
        .find(|d| d.code == "invalid-style-defaults")
        .map(|d| d.message.clone());
    let layout = node_layout(snapshot, document_id(), id(11)).unwrap();
    match (invalid, layout) {
        (None, Ok(layout)) => {
            assert_eq!(web.style_defaults, layout.style_defaults, "같은 세트");
            Ok(layout.style_defaults)
        }
        (Some(message), Err(LayoutUnavailable::StyleDefaults { code })) => Err((message, code)),
        (invalid, layout) => panic!("내보내기와 조회의 판정이 다름: {invalid:?} / {layout:?}"),
    }
}

#[test]
fn unrelated_broken_user_set_file_blocks_only_projects_that_pick_a_user_set() {
    // ADR-0154 결정 2: render·내보내기·조회는 모두 scene이 쓰는 모델 거울로 판정합니다. 내장 세트를 고른 프로젝트는
    // 관계없는 사용자 세트 파일이 깨져도 캔버스 엔진처럼 그리고 내보내고 풉니다. 사용자 세트를 고른 프로젝트는 깨진
    // 파일을 원인으로 담아 모든 경로가 거부합니다.
    use stellar_project::manifest_style_defaults::set_active;
    let dir = project("svg-view-broken-set", Variant::Plain);
    let sets = dir.path.join("design/style-defaults");
    std::fs::create_dir_all(&sets).unwrap();
    std::fs::write(sets.join("mine.stellar.yaml"), "extends: react-native\n").unwrap();
    set_active(&dir.path, "react-native").unwrap();
    let clean = render_view_svg(&open_snapshot(&dir.path).unwrap(), &request(&dir, 1.0))
        .unwrap()
        .document
        .into_string();
    std::fs::write(
        sets.join("wip.stellar.yaml"),
        "extends: css\nnot-a-longhand: 1px\n",
    )
    .unwrap();
    let snapshot = open_snapshot(&dir.path).unwrap();
    assert!(
        snapshot.style_defaults().is_err(),
        "스냅샷은 파일 오류를 압니다"
    );
    let rendered = render_view_svg(&snapshot, &request(&dir, 1.0)).unwrap();
    assert_eq!(rendered.document.as_str(), clean, "내장 세트는 그대로 그림");
    assert_eq!(
        export_and_query_set(&snapshot),
        Ok("react-native".to_string()),
        "내장 세트는 그대로 내보내고 풂"
    );

    std::fs::remove_file(sets.join("wip.stellar.yaml")).unwrap();
    set_active(&dir.path, "mine").unwrap();
    let mine = render_view_svg(&open_snapshot(&dir.path).unwrap(), &request(&dir, 1.0))
        .unwrap()
        .document
        .into_string();
    assert_eq!(mine, clean, "mine은 react-native와 같은 배치");
    std::fs::write(
        sets.join("wip.stellar.yaml"),
        "extends: css\nnot-a-longhand: 1px\n",
    )
    .unwrap();
    let snapshot = open_snapshot(&dir.path).unwrap();
    let Err((message, code)) = export_and_query_set(&snapshot) else {
        panic!("사용자 세트는 내보내기·조회도 거부");
    };
    assert_eq!(code, "style-defaults-user-sets-unreadable");
    assert!(
        message.contains("mine") && message.contains("wip.stellar.yaml"),
        "원인 파일: {message}"
    );
    let error = render_view_svg(&snapshot, &request(&dir, 1.0)).unwrap_err();
    let ViewSvgError::Prepare(ViewExportError::Rejected(message)) = &error else {
        panic!("{error:?}");
    };
    assert!(
        message.contains("style-defaults-user-sets-unreadable") && message.contains("mine"),
        "{message}"
    );
    assert!(message.contains("wip.stellar.yaml"), "원인 파일: {message}");
}
