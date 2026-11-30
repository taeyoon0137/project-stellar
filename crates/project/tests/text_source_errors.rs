//! 손으로 고친 다중 파일 텍스트 원본의 읽기 오류 위치(ADR-0149 결정 5·6).
//!
//! 고치기 전에는 문법 오류만 파일·줄·열이 있었고, 모르는 키·빠진 키·validator 위반·파일 크기·UTF-8 오류는 경로도 줄도
//! 없었습니다. Git 병합 충돌 표시는 표시 다음 줄의 `simple key expect ':'` 문법 오류로 보였습니다.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::TempDir;
use stellar_project::document_io::source_v4::project::{decode, read_dir};
use stellar_project::document_io::text_source::TextSourceError;
use stellar_project::external_change::source::diagnose;

const A: &str = "pages/page/a.stellar.yaml";
const B: &str = "pages/page/b.stellar.yaml";

fn id(n: u32) -> String {
    format!("00000000-{n:04x}-7000-8000-{n:012x}")
}

fn frame(n: u32, parent: Option<u32>, order: &str) -> String {
    let parent = parent.map_or("none".to_owned(), |p| format!("\"{}\"", id(p)));
    format!(
        "  -\n    id: \"{}\"\n    parent: {parent}\n    order_key: \"{order}\"\n    visible: \"true\"\n    locked: \"false\"\n    display_name: n{n}\n    kind: frame\n    payload:\n      width: \"0px\"\n      height: \"0px\"\n    modifiers: []\n",
        id(n)
    )
}

fn view(view: u32, root: u32, items: &[String]) -> String {
    format!(
        "format: stellar-view\nschema_version: \"4\"\nview:\n  id: \"{}\"\n  display_name: \"화면\"\n  root_frame: \"{}\"\nnodes:\n{}",
        id(view),
        id(root),
        items.concat()
    )
}

/// 문서 하나, 페이지 하나, View 둘(a: node 10·11·12, b: node 20).
fn files() -> BTreeMap<String, String> {
    let document = format!(
        "format: stellar-document\nschema_version: \"4\"\ndocument:\n  id: \"{}\"\n  display_name: \"문서\"\npages:\n  -\n    id: \"{}\"\n    display_name: \"페이지\"\n    views:\n      - \"{A}\"\n      - \"{B}\"\n",
        id(1),
        id(2)
    );
    BTreeMap::from([
        ("document.stellar.yaml".to_owned(), document),
        (
            "assets/catalog.stellar.yaml".to_owned(),
            "format: stellar-asset-catalog\nschema_version: \"4\"\nimages: []\nfonts: []\ntext-styles: []\n"
                .to_owned(),
        ),
        (
            A.to_owned(),
            view(
                3,
                0x10,
                &[
                    frame(0x10, None, "10"),
                    frame(0x11, Some(0x10), "10"),
                    frame(0x12, Some(0x10), "20"),
                ],
            ),
        ),
        (B.to_owned(), view(4, 0x20, &[frame(0x20, None, "20")])),
    ])
}

/// `text`에서 `needle`이 처음 나오는 (줄, 열), 1부터.
fn position(text: &str, needle: &str) -> (usize, usize) {
    let offset = text.find(needle).unwrap_or_else(|| panic!("{needle:?}"));
    let before = &text[..offset];
    let line = before.matches('\n').count() + 1;
    let col = before.rsplit('\n').next().unwrap().chars().count() + 1;
    (line, col)
}

fn edit(path: &str, change: impl Fn(&str) -> String) -> BTreeMap<String, String> {
    let mut files = files();
    let changed = change(&files[path]);
    assert_ne!(changed, files[path], "편집이 적용되어야 함");
    files.insert(path.to_owned(), changed);
    files
}

/// (경로, 줄, 열, 원인 메시지).
fn located(error: &TextSourceError) -> (String, Option<usize>, Option<usize>, String) {
    let at = error
        .location()
        .unwrap_or_else(|| panic!("위치가 있어야 함: {error}"));
    (at.path.clone(), at.line, at.column, at.message())
}

#[test]
fn base_project_reads() {
    decode(&files()).unwrap();
}

#[test]
fn semantic_errors_name_the_file_line_and_node() {
    let item_b = |text: &str| position(text, &format!("  -\n    id: \"{}\"", id(0x11)));

    // 모르는 키: 그 키 줄·열. 종류는 그대로 Unsupported입니다.
    let broken = edit(A, |t| {
        t.replacen(
            "    display_name: n17\n",
            "    display_name: n17\n    colour: red\n",
            1,
        )
    });
    let error = decode(&broken).unwrap_err();
    assert!(
        matches!(error.cause(), TextSourceError::Unsupported(_)),
        "{error}"
    );
    let (path, line, col, message) = located(&error);
    let at = position(&broken[A], "    colour: red");
    assert_eq!((path.as_str(), line, col), (A, Some(at.0), Some(5)));
    assert!(
        message.contains(&id(0x11)) && message.contains("colour"),
        "{message}"
    );
    assert!(
        error.to_string().contains(&format!("{A}:{}:5", at.0)),
        "{error}"
    );

    // payload 안의 모르는 키도 그 줄입니다.
    let broken = edit(A, |t| {
        t.replacen("      height: \"0px\"\n    modifiers: []\n  -\n    id: \"00000000-0012", "      height: \"0px\"\n      colour: red\n    modifiers: []\n  -\n    id: \"00000000-0012", 1)
    });
    let (_, line, col, _) = located(&decode(&broken).unwrap_err());
    assert_eq!(
        (line, col),
        (Some(position(&broken[A], "      colour").0), Some(7))
    );

    // 빠진 키: 그 node 항목의 `-`.
    let broken = edit(A, |t| {
        let start = t.find(&format!("id: \"{}\"", id(0x11))).unwrap();
        let locked = start + t[start..].find("    locked: \"false\"\n").unwrap();
        format!(
            "{}{}",
            &t[..locked],
            &t[locked + "    locked: \"false\"\n".len()..]
        )
    });
    let error = decode(&broken).unwrap_err();
    assert!(matches!(error.cause(), TextSourceError::Invalid(_)));
    let (path, line, col, message) = located(&error);
    let at = item_b(&broken[A]);
    assert_eq!((path.as_str(), line, col), (A, Some(at.0), Some(3)));
    assert!(
        message.contains("필수 키 누락: locked") && message.contains(&id(0x11)),
        "{message}"
    );

    // 값 정규형 위반·node 종류 오타도 그 항목입니다.
    for broken in [
        edit(A, |t| {
            t.replacen(
                "    display_name: n17\n    kind: frame",
                "    display_name: n17\n    kind: frme",
                1,
            )
        }),
        edit(A, |t| {
            t.replacen("      width: \"0px\"\n      height: \"0px\"\n    modifiers: []\n  -\n    id: \"00000000-0012", "      width: \"0.0px\"\n      height: \"0px\"\n    modifiers: []\n  -\n    id: \"00000000-0012", 1)
        }),
    ] {
        let (path, line, _, message) = located(&decode(&broken).unwrap_err());
        assert_eq!(
            (path.as_str(), line),
            (A, Some(item_b(&broken[A]).0)),
            "{message}"
        );
    }

    // View mapping의 모르는 키와 문서 파일 최상위의 모르는 키.
    let broken = edit(B, |t| {
        t.replacen(
            "  display_name: \"화면\"\n",
            "  display_name: \"화면\"\n  colour: red\n",
            1,
        )
    });
    let (path, line, col, _) = located(&decode(&broken).unwrap_err());
    assert_eq!(
        (path.as_str(), line, col),
        (B, Some(position(&broken[B], "  colour").0), Some(3))
    );
    let broken = edit("document.stellar.yaml", |t| format!("{t}colour: red\n"));
    let (path, line, col, _) = located(&decode(&broken).unwrap_err());
    assert_eq!(
        (path.as_str(), line, col),
        (
            "document.stellar.yaml",
            Some(position(&broken["document.stellar.yaml"], "colour").0),
            Some(1)
        )
    );

    // 순서 위반은 뒤 항목입니다.
    let broken = edit(A, |t| t.replacen(&id(0x12), &id(0x0f), 2));
    let (_, line, _, message) = located(&decode(&broken).unwrap_err());
    assert_eq!(
        line,
        Some(position(&broken[A], &format!("  -\n    id: \"{}\"", id(0x0f))).0)
    );
    assert!(message.contains("오름차순"), "{message}");
}

/// 모르는 키가 같은 이름의 정상 키를 가리키지 않습니다(ADR-0149 결정 5). 고치기 전에는 payload 안의 잘못된
/// `display_name`·`id`·`kind`가 node의 정상 `display_name`·`id`·`kind` 줄을 오류 위치로 냈습니다.
#[test]
fn unknown_keys_point_at_the_wrong_line_not_a_valid_key_of_the_same_name() {
    for key in ["display_name", "id", "kind"] {
        let broken = edit(A, |t| {
            t.replacen(
                "    display_name: n17\n    kind: frame\n    payload:\n",
                &format!("    display_name: n17\n    kind: frame\n    payload:\n      {key}: x\n"),
                1,
            )
        });
        let error = decode(&broken).unwrap_err();
        assert!(
            matches!(error.cause(), TextSourceError::Unsupported(_)),
            "{error}"
        );
        let (path, line, col, message) = located(&error);
        let at = position(&broken[A], &format!("      {key}: x"));
        assert_eq!(
            (path.as_str(), line, col),
            (A, Some(at.0), Some(7)),
            "{key}: {message}"
        );
        assert!(
            message.ends_with(&format!("알 수 없는 키: {key}")),
            "{message}"
        );
    }

    // 반대로 node 자리의 모르는 키는 payload 안 같은 이름의 정상 키가 아니라 그 node 줄입니다.
    let broken = edit(A, |t| {
        t.replacen(
            "    display_name: n17\n",
            "    display_name: n17\n    width: \"1px\"\n",
            1,
        )
    });
    let (path, line, col, message) = located(&decode(&broken).unwrap_err());
    let at = position(&broken[A], "    width: \"1px\"");
    assert_eq!(
        (path.as_str(), line, col),
        (A, Some(at.0), Some(5)),
        "{message}"
    );

    // View 파일 최상위의 모르는 `id`는 view·node의 정상 `id`가 아니라 그 줄입니다.
    let broken = edit(B, |t| format!("{t}id: x\n"));
    let (path, line, col, _) = located(&decode(&broken).unwrap_err());
    assert_eq!(
        (path.as_str(), line, col),
        (B, Some(position(&broken[B], "\nid: x").0 + 1), Some(1))
    );
}

/// 키 위치를 모르는 파일 단위 오류는 줄 없이 파일만 붙입니다. 고치기 전에는 늘 `경로:1:1`이었습니다.
#[test]
fn file_level_errors_without_a_key_name_only_the_file() {
    const CATALOG: &str = "assets/catalog.stellar.yaml";
    let broken = edit(CATALOG, |t| t.replace("images: []", "images: x"));
    let error = decode(&broken).unwrap_err();
    let (path, line, col, message) = located(&error);
    assert_eq!(
        (path.as_str(), line, col),
        (CATALOG, None, None),
        "{message}"
    );
    assert!(
        error.to_string().contains(&format!("{CATALOG}: ")),
        "{error}"
    );
}

#[test]
fn validator_violations_point_at_the_node_item_and_the_earlier_copy() {
    // 첫 View의 node 12 id를 둘째 View root id로 바꿉니다(파일 안 순서는 그대로).
    let broken = edit(A, |t| t.replace(&id(0x12), &id(0x20)));
    let error = decode(&broken).unwrap_err();
    let (path, line, col, message) = located(&error);
    // 나중에 읽은 B의 항목이 보고 위치이고, 먼저 나온 A의 항목도 적습니다.
    assert_eq!((path.as_str(), line, col), (B, Some(8), Some(3)));
    let earlier = position(&broken[A], &format!("  -\n    id: \"{}\"", id(0x20)));
    assert!(
        message.contains(&format!("먼저 나온 곳 {A}:{}:3", earlier.0)),
        "{message}"
    );

    // 부모 순환 등 다른 위반도 node 항목 위치입니다: B root의 부모를 자기 자신으로.
    let broken = edit(B, |t| {
        t.replacen(
            "    parent: none\n",
            &format!("    parent: \"{}\"\n", id(0x20)),
            1,
        )
    });
    let (path, line, _, _) = located(&decode(&broken).unwrap_err());
    assert_eq!((path.as_str(), line), (B, Some(8)));
}

#[test]
fn yaml_syntax_errors_keep_file_line_and_one_based_column() {
    // 첫 View node에 `kind` 줄을 한 번 더(키 시작은 열 5).
    let broken = edit(A, |t| {
        t.replacen("    kind: frame\n", "    kind: frame\n    kind: frame\n", 1)
    });
    let error = decode(&broken).unwrap_err();
    let at = error.location().unwrap();
    assert_eq!(at.code, Some("yaml-syntax"));
    assert_eq!(
        (at.path.as_str(), at.line, at.column),
        (A, Some(16), Some(5))
    );
}

#[test]
fn leftover_merge_conflict_markers_are_reported_at_the_marker_line() {
    let broken = edit(A, |t| {
        t.replacen(
            "      width: \"0px\"\n",
            "<<<<<<< HEAD\n      width: \"10px\"\n=======\n      width: \"20px\"\n>>>>>>> topic\n",
            1,
        )
    });
    let marker = position(&broken[A], "<<<<<<< HEAD").0;
    let error = decode(&broken).unwrap_err();
    let at = error.location().unwrap();
    assert_eq!(at.code, Some("merge-conflict"));
    assert_eq!(
        (at.path.as_str(), at.line, at.column),
        (A, Some(marker), Some(1))
    );
    assert!(at.message().contains("stellar merge-driver resolve"));
    let diagnostic = diagnose(&broken, &BTreeSet::new(), &error);
    assert_eq!(diagnostic.code, "merge-conflict");
    assert_eq!(diagnostic.line, Some(marker));
    // 위치가 없는 오류로 불러도(다른 읽기 경로) 진단이 표시 줄을 찾습니다.
    let unlocated = TextSourceError::Invalid("x".into());
    let diagnostic = diagnose(&broken, &BTreeSet::new(), &unlocated);
    assert_eq!(
        (diagnostic.code, diagnostic.line),
        ("merge-conflict", Some(marker))
    );
}

#[test]
fn diagnostics_carry_the_location_and_code() {
    let broken = edit(A, |t| {
        t.replacen(
            "    display_name: n17\n",
            "    display_name: n17\n    colour: red\n",
            1,
        )
    });
    let error = decode(&broken).unwrap_err();
    // 고치기 전에는 바뀐 파일이 하나일 때만 경로가 있었고 줄이 없었습니다. 모든 파일을 바뀐 파일로 넘겨도 정확합니다.
    let all: BTreeSet<String> = broken.keys().cloned().collect();
    let diagnostic = diagnose(&broken, &all, &error);
    assert_eq!(diagnostic.path.as_deref(), Some(A));
    assert_eq!(diagnostic.code, "unsupported-source");
    assert_eq!(diagnostic.line, Some(position(&broken[A], "    colour").0));
    assert_eq!(diagnostic.column, Some(5));
    assert!(
        diagnostic.to_string().starts_with(&format!("{A}:")),
        "{diagnostic}"
    );
}

#[test]
fn read_errors_name_the_file() {
    let dir = TempDir::new("text-source-read-errors");
    let design = dir.path.join("design");
    let write = |files: &BTreeMap<String, Vec<u8>>| {
        let _ = std::fs::remove_dir_all(&design);
        for (path, bytes) in files {
            let target = design.join(path);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(target, bytes).unwrap();
        }
    };
    let bytes = |files: BTreeMap<String, String>| -> BTreeMap<String, Vec<u8>> {
        files
            .into_iter()
            .map(|(p, t)| (p, t.into_bytes()))
            .collect()
    };

    // 1 MiB 초과: 경로와 file-too-large code(dataerr 계열 Invalid). 고치기 전에는 경로 없는 Io(FileTooLarge)였습니다.
    let mut big = bytes(files());
    big.insert(
        A.into(),
        files()[A]
            .replacen("n17", &"x".repeat(1_100_000), 1)
            .into_bytes(),
    );
    write(&big);
    let error = read_dir(&design).unwrap_err();
    assert!(
        matches!(error.cause(), TextSourceError::Invalid(_)),
        "{error}"
    );
    let at = error.location().unwrap();
    assert_eq!((at.path.as_str(), at.code), (A, Some("file-too-large")));
    let diagnostic = diagnose(&BTreeMap::new(), &BTreeSet::new(), &error);
    assert_eq!(
        (diagnostic.path.as_deref(), diagnostic.code),
        (Some(A), "file-too-large")
    );

    // UTF-8 아님: 경로와 첫 잘못된 byte의 줄·열.
    let mut latin = bytes(files());
    let mut text = files()[B].clone().into_bytes();
    let offset = text.windows(3).position(|w| w == b"n32").unwrap();
    text[offset] = 0xff;
    latin.insert(B.into(), text);
    write(&latin);
    let error = read_dir(&design).unwrap_err();
    let at = error.location().unwrap();
    let line = files()[B][..offset].matches('\n').count() + 1;
    assert_eq!(
        (at.path.as_str(), at.line, at.column),
        (B, Some(line), Some(19))
    );
}

/// exFAT 같은 볼륨에서 macOS가 만든 AppleDouble 파일(`._<이름>`)은 원본이 아닙니다(ADR-0149 결정 7). 고치기
/// 전에는 그 파일을 원본으로 읽어 `허용되지 않는 문자 U+0000`·`UTF-8이 아닌 텍스트 원본`으로 문서 읽기 전체가
/// 실패했습니다.
#[test]
fn apple_double_files_are_not_sources() {
    use stellar_project::document_io::component_source;

    // exFAT 볼륨에서 macOS가 만든 파일의 머리.
    let apple_double = b"\x00\x05\x16\x07\x00\x02\x00\x00Mac OS X        \x00\x02\xff\xfe".to_vec();
    let dir = TempDir::new("text-source-apple-double");
    let design = dir.path.join("design");
    for (path, text) in files() {
        let target = design.join(&path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, text).unwrap();
        let name = target.file_name().unwrap().to_string_lossy().into_owned();
        std::fs::write(target.with_file_name(format!("._{name}")), &apple_double).unwrap();
    }
    let read = read_dir(&design).unwrap();
    assert_eq!(read, files(), "AppleDouble 파일은 원본 집합에 없습니다");
    decode(&read).unwrap();

    // 이름만 `._`인 보통 텍스트 파일은 원본으로 읽습니다(참조하지 않은 파일로 거부).
    std::fs::write(
        design.join("pages/page/._extra.stellar.yaml"),
        "format: x\n",
    )
    .unwrap();
    let read = read_dir(&design).unwrap();
    assert!(read.contains_key("pages/page/._extra.stellar.yaml"));
    let error = decode(&read).unwrap_err();
    assert_eq!(
        error.location().map(|at| at.path.as_str()),
        Some("pages/page/._extra.stellar.yaml")
    );

    // 컴포넌트 원본 폴더도 같습니다.
    let components = dir.path.join("components");
    std::fs::create_dir(&components).unwrap();
    let source = component_source::ComponentSource::new(
        "00000000-0101-7000-8000-000000000101".parse().unwrap(),
        "Card".into(),
        "00000000-0102-7000-8000-000000000102".parse().unwrap(),
    )
    .unwrap();
    let (path, _) = component_source::create(&components, &source).unwrap();
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    std::fs::write(components.join(format!("._{name}")), &apple_double).unwrap();
    let (library, files) = component_source::read_library(&components).unwrap();
    assert_eq!((library.iter().count(), files.len()), (1, 1));
}
