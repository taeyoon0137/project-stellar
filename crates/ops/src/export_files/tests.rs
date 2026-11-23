//! 생성 코드 파일 집합·출력 디렉터리 쓰기 테스트 (XXII.5.3, ADR-0142 결정 3).

use super::*;
use crate::export_css::fixture::{self, id};
use crate::export_web_write::MANIFEST;
use crate::snapshot::open_snapshot;
use crate::test_support::{file_digest, save_documents, scaffold_project, TempDir};
use stellar_codegen::output::FileKind;

const TARGETS: [CodeTarget; 6] = [
    CodeTarget::Web,
    CodeTarget::ReactNative,
    CodeTarget::Native(NativeTarget::SwiftUiIos),
    CodeTarget::Native(NativeTarget::SwiftUiMacOs),
    CodeTarget::Native(NativeTarget::AppKit),
    CodeTarget::Native(NativeTarget::Compose),
];

fn project(label: &str) -> TempDir {
    let dir = TempDir::new(label);
    scaffold_project(&dir.path);
    save_documents(&dir.path, &[&fixture::document()]);
    dir
}

#[test]
fn every_generated_file_starts_with_the_one_way_notice() {
    let dir = project("export-files-notice");
    let snapshot = open_snapshot(&dir.path).unwrap();
    for target in TARGETS {
        let out = code_files(&snapshot, id(1), id(3), None, target).unwrap();
        assert!(out.exported(), "{target:?}: {:?}", out.diagnostics);
        assert_eq!(out.files.len(), 1, "{target:?}");
        let path = target.file_path();
        let content = out.files.get(&path).expect("대상 파일");
        let marker = FileKind::of(&path).unwrap().marker();
        let head: Vec<&str> = content.lines().take(2).collect();
        // HTML은 doctype이 첫 줄이어야 하므로 경고는 둘째 줄입니다.
        let notice_line = if target == CodeTarget::Web {
            assert_eq!(head[0], "<!doctype html>");
            head[1]
        } else {
            head[0]
        };
        assert_eq!(notice_line, marker, "{target:?}");
        assert!(marker.contains(GENERATED_NOTICE));
        assert!(GENERATED_NOTICE.contains("Stellar로 가져오지 않습니다"));
        // 같은 입력은 같은 bytes입니다.
        assert_eq!(
            out,
            code_files(&snapshot, id(1), id(3), None, target).unwrap()
        );
    }
}

#[test]
fn json_and_file_outputs_share_one_source() {
    // 파일 내용 = 같은 ops 함수 결과 + 머리 경고(두 번째 생성 경로 없음).
    let dir = project("export-files-same");
    let snapshot = open_snapshot(&dir.path).unwrap();
    let html = export_web_frame_node(&snapshot, id(1), id(3), None)
        .unwrap()
        .html
        .unwrap();
    let files = code_files(&snapshot, id(1), id(3), None, CodeTarget::Web).unwrap();
    let marker = FileKind::Html.marker();
    assert_eq!(
        files.files.get(WEB_FILE).unwrap(),
        html.replacen(
            "<!doctype html>\n",
            &format!("<!doctype html>\n{marker}\n"),
            1
        )
    );
    let native = export_native(&snapshot, id(1), id(3), None, NativeTarget::Compose)
        .unwrap()
        .source
        .unwrap();
    let files = code_files(
        &snapshot,
        id(1),
        id(3),
        None,
        CodeTarget::Native(NativeTarget::Compose),
    )
    .unwrap();
    assert_eq!(
        files.files.get("stellar/generated/StellarView.kt").unwrap(),
        format!("{}\n{native}", FileKind::Kotlin.marker())
    );
}

#[test]
fn out_dir_is_replaced_only_when_it_holds_generated_files() {
    let dir = project("export-files-write");
    let before = file_digest(&dir.path);
    let snapshot = open_snapshot(&dir.path).unwrap();
    let out_root = TempDir::new("export-files-write-out");
    let out = out_root.path.join("web");
    let files = code_files(&snapshot, id(1), id(3), None, CodeTarget::Web).unwrap();
    let report = write_code_files(&out, &files.files).unwrap();
    assert_eq!(report.written, vec![WEB_FILE.to_string()]);
    assert!(out.join(MANIFEST).is_file(), "생성 manifest");
    // 다시 생성하면 교체합니다(같은 bytes).
    let first = std::fs::read(out.join(WEB_FILE)).unwrap();
    write_code_files(&out, &files.files).unwrap();
    assert_eq!(std::fs::read(out.join(WEB_FILE)).unwrap(), first);
    // 사용자 파일이 생기면 아무것도 바꾸지 않습니다.
    std::fs::write(out.join("mine.css"), "a{}").unwrap();
    let other = code_files(&snapshot, id(1), id(4), None, CodeTarget::Web).unwrap();
    assert!(matches!(
        write_code_files(&out, &other.files),
        Err(WriteError::UserFiles(files)) if files == vec!["mine.css".to_string()]
    ));
    assert_eq!(std::fs::read(out.join(WEB_FILE)).unwrap(), first);
    assert_eq!(file_digest(&dir.path), before, "프로젝트 파일 불변");
}

#[test]
fn input_errors_are_reported_and_nothing_is_built() {
    let dir = project("export-files-errors");
    let snapshot = open_snapshot(&dir.path).unwrap();
    assert!(matches!(
        code_files(&snapshot, id(1), id(99), None, CodeTarget::Web),
        Err(CodeFilesError::Input(HtmlError::UnknownView(_)))
    ));
}
