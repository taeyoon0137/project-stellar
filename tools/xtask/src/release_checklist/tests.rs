//! 초기 릴리스 수용 기준 체크리스트 시험 (XVI.11.9).

use std::path::{Path, PathBuf};

use super::*;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .to_path_buf()
}

/// 검증 기준: 저장소 체크리스트의 미증빙 항목 0, 링크·행 위반 0, 생성 결과물이 최신.
#[test]
fn repository_checklist_has_no_unproven_item_and_is_current() {
    let root = repo_root();
    let (checklist, markdown) = generate(&root).unwrap();
    assert!(
        checklist.violations.is_empty(),
        "{:#?}",
        checklist.violations
    );
    assert_eq!(checklist.unproven(), 0);
    assert_eq!(checklist.lines.len(), 30);
    let on_disk = std::fs::read_to_string(root.join(CHECKLIST_PATH)).unwrap();
    assert_eq!(
        on_disk, markdown,
        "cargo xtask release-checklist로 다시 만듭니다"
    );
}

/// 수동 확인만 있는 항목은 owner·증거·절차를 적고, 보류 항목은 ADR을 가리킵니다.
#[test]
fn manual_and_deferred_items_name_owner_evidence_and_decision() {
    let (checklist, markdown) = generate(&repo_root()).unwrap();
    for line in &checklist.lines {
        if let Some(manual) = &line.evidence.manual {
            assert!(!manual.owner.is_empty() && !manual.procedure.is_empty());
            assert!(markdown.contains(&format!("owner `{}`", manual.owner)));
        }
        if line.proof == Proof::Deferred {
            let decision = &line.evidence.deferred.as_ref().unwrap().decision;
            assert!(decision.starts_with("docs/adr/ADR-"), "{decision}");
        }
    }
    assert!(checklist.lines.iter().any(|l| l.proof == Proof::Deferred));
}

#[test]
fn criteria_are_read_from_section_41_in_order() {
    let architecture = "## 40. 배포\n\n- 아님\n\n## 41. 초기 릴리스 수용 기준\n\n소개\n\n### 플랫폼\n\n- macOS 26 arm64\n- Windows\n\n### 저장\n\n- 복구 스냅샷\n\n---\n\n## 42. 다음\n\n- 아님\n";
    let criteria = parse_criteria(architecture);
    let pairs: Vec<(&str, &str)> = criteria
        .iter()
        .map(|c| (c.group.as_str(), c.item.as_str()))
        .collect();
    assert_eq!(
        pairs,
        [
            ("플랫폼", "macOS 26 arm64"),
            ("플랫폼", "Windows"),
            ("저장", "복구 스냅샷")
        ]
    );
}

fn evidence(item: &str, tests: &[&str]) -> Evidence {
    Evidence {
        criterion: Criterion {
            group: "G".into(),
            item: item.into(),
        },
        rows: vec!["I.1.1".into()],
        environment: "DEV-MAC".into(),
        tests: tests.iter().map(|s| (*s).to_owned()).collect(),
        manual: None,
        deferred: None,
    }
}

/// 연결 없음·없는 테스트·없는 파일·없는 행·§41에 없는 항목·중복은 모두 위반이고 미증빙으로 셉니다.
#[test]
fn missing_and_broken_evidence_is_unproven() {
    let root = repo_root();
    let criteria = vec![
        Criterion {
            group: "G".into(),
            item: "a".into(),
        },
        Criterion {
            group: "G".into(),
            item: "b".into(),
        },
        Criterion {
            group: "G".into(),
            item: "c".into(),
        },
        Criterion {
            group: "G".into(),
            item: "d".into(),
        },
    ];
    let mut ledger = BTreeMap::new();
    ledger.insert("I.1.1".to_owned(), "verified".to_owned());
    let mut bad_row = evidence("d", &["tools/xtask/src/release_checklist/tests.rs::criteria_are_read_from_section_41_in_order"]);
    bad_row.rows = vec!["Z.9.9".into()];
    let items = vec![
        evidence(
            "a",
            &["tools/xtask/src/release_checklist/tests.rs::no_such_test"],
        ),
        evidence("b", &["no/such/file.rs"]),
        evidence("zzz", &["scripts/macos/release_build.sh"]),
        bad_row,
        evidence("d", &["scripts/macos/release_build.sh"]),
    ];
    let checklist = build_checklist(&root, &criteria, items, &ledger);
    let codes: Vec<&str> = checklist.violations.iter().map(|v| v.code).collect();
    for code in [
        "broken-link",
        "unknown-criterion",
        "duplicate-criterion",
        "unknown-row",
        "unproven",
    ] {
        assert!(codes.contains(&code), "{code}: {:?}", checklist.violations);
    }
    // a(없는 함수), b(없는 파일), c(연결 없음)는 미증빙, d는 자동(행 위반은 따로 보고).
    assert_eq!(checklist.unproven(), 3);
    assert_eq!(checklist.lines[3].proof, Proof::Automated);
}

#[test]
fn manual_only_item_needs_existing_evidence() {
    let root = repo_root();
    let criteria = vec![Criterion {
        group: "G".into(),
        item: "m".into(),
    }];
    let mut ledger = BTreeMap::new();
    ledger.insert("I.1.1".to_owned(), "verified".to_owned());
    let mut item = evidence("m", &[]);
    item.manual = Some(Manual {
        owner: "product-owner".into(),
        evidence: "docs/task-reports/XVI.9.4.md".into(),
        procedure: "절차".into(),
    });
    let ok = build_checklist(&root, &criteria, vec![item.clone()], &ledger);
    assert_eq!(ok.lines[0].proof, Proof::Manual);
    assert!(ok.violations.is_empty(), "{:?}", ok.violations);
    item.manual.as_mut().unwrap().evidence = "docs/none.md".into();
    let bad = build_checklist(&root, &criteria, vec![item.clone()], &ledger);
    assert_eq!(bad.unproven(), 1);
    // 저장소 밖 파일(절대 경로, `..`)은 있어도 증거가 아닙니다.
    let outside = root.join("Cargo.toml").display().to_string();
    for path in [outside.as_str(), "docs/../Cargo.toml"] {
        item.manual.as_mut().unwrap().evidence = path.into();
        let bad = build_checklist(&root, &criteria, vec![item.clone()], &ledger);
        assert_eq!(bad.unproven(), 1, "{path}");
    }
}

/// 보류 결정은 저장소의 ADR 파일이어야 합니다(다른 문서·저장소 밖 경로는 미증빙).
#[test]
fn deferred_item_needs_an_adr_in_the_repository() {
    let root = repo_root();
    let criteria = vec![Criterion {
        group: "G".into(),
        item: "w".into(),
    }];
    let mut ledger = BTreeMap::new();
    ledger.insert("I.1.1".to_owned(), "verified".to_owned());
    let mut item = evidence("w", &[]);
    item.deferred = Some(Deferred {
        decision: "docs/adr/ADR-0006-windows-support-deferred.md".into(),
        reason: "사용자 결정".into(),
    });
    let ok = build_checklist(&root, &criteria, vec![item.clone()], &ledger);
    assert_eq!(ok.lines[0].proof, Proof::Deferred);
    assert!(ok.violations.is_empty(), "{:?}", ok.violations);
    let outside = root
        .join("docs/adr/ADR-0006-windows-support-deferred.md")
        .display()
        .to_string();
    for decision in [
        "docs/task-reports/XVI.9.4.md",
        outside.as_str(),
        "docs/adr/ADR-0006-windows-support-deferred.md/../../../Cargo.toml",
    ] {
        item.deferred.as_mut().unwrap().decision = decision.into();
        let bad = build_checklist(&root, &criteria, vec![item.clone()], &ledger);
        assert_eq!(bad.unproven(), 1, "{decision}");
    }
}

#[test]
fn test_links_require_a_test_function() {
    let root = repo_root();
    assert!(check_test_link(
        &root,
        "tools/xtask/src/release_checklist/tests.rs::test_links_require_a_test_function"
    )
    .is_ok());
    // 시험이 아닌 함수는 링크가 아닙니다.
    assert!(check_test_link(
        &root,
        "tools/xtask/src/release_checklist/tests.rs::repo_root"
    )
    .is_err());
    assert!(check_test_link(&root, "../outside.rs").is_err());
    assert!(check_test_link(&root, "scripts/macos/release_build.sh").is_ok());
    // 자격 증명이 필요한 release 절차 script는 자동 증빙이 아닙니다(수동 절차에 적음).
    for script in ["scripts/macos/sign_release.sh", "scripts/macos/notarize.sh"] {
        let err = check_test_link(&root, script).unwrap_err();
        assert!(err.contains("자격 증명이 필요한"), "{script}: {err}");
    }
    // 저장소의 required-features 시험 target(git-porcelain `fixture_harness`)은 cargo feature 없는 기본 실행에서
    // 빌드되지 않습니다.
    let err = check_test_link(
        &root,
        "crates/git-porcelain/tests/fixture_harness.rs::standard_scenario_tree_has_only_platform_neutral_entries",
    )
    .unwrap_err();
    assert!(err.contains("required-features(test-support)"), "{err}");
}

/// 시험이 끝나면 지우는 임시 Cargo package(저장소 root 역할).
struct TempPackage(PathBuf);

impl TempPackage {
    fn new(tag: &str, manifest_tail: &str, files: &[(&str, &str)]) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let dir = std::env::temp_dir().join(format!(
            "stellar-checklist-link-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            format!("[package]\nname = \"probe\"\nversion = \"0.0.0\"\nedition = \"2021\"\n{manifest_tail}"),
        )
        .unwrap();
        for (path, text) in files {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        TempPackage(dir)
    }
}

impl Drop for TempPackage {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 함수 속성 판정 fixture(`src/unit.rs`).
const UNIT: &str = r#"#[test]
#[ignore = "측정"]
fn slow() {}

#[test]
// 설명
fn fast() {}

#[test]

fn blank_line() {}

// #[test]
fn commented() {}

#[test]
fn other() {}
fn plain() {}

#[cfg(feature = "x")]
#[test]
fn feature_gated() {}

#[test]
#[cfg_attr(not(feature = "x"), ignore)]
fn ignored_without_feature() {}

#[test]
#[cfg_attr(feature = "x", ignore)]
fn ignored_only_with_feature() {}

#[cfg_attr(
    not(feature = "x"),
    ignore = "느림"
)]
#[test]
fn multi_line_ignore() {}

#[cfg(unix)]
#[test]
fn unix_only() {}

#[cfg(target_os = "macos")]
#[test]
fn macos_only() {}

#[cfg(all(test, not(windows)))]
#[test]
fn not_windows() {}

#[cfg(windows)]
#[test]
fn windows_only() {}

#[cfg_attr(unix, test)]
fn test_on_unix() {}

#[cfg(feature = "x")]
mod gated {
    #[test]
    fn in_gated_inline() {}
}

mod inline_ok {
    #![cfg(unix)]
    #[test]
    fn in_inline() {}
}

struct S;
impl S {
    #[test]
    fn in_impl() {}
}

macro_rules! skip {
    ($($t:tt)*) => {};
}
skip!(
    #[test]
    fn in_macro_call() {}
);

#[cfg(feature = )]
#[test]
fn bad_cfg() {}
"#;

/// 기본 시험 실행(macOS arm64, cargo feature 없는 `cargo test`)에서 돌지 않는 시험은 증빙이 아닙니다. 이전 검사는
/// 함수 바로 위 줄의 `#[ignore]`만 걸러, 아래 거부 항목(`#[cfg(feature)]`·`#[cfg(windows)]`, `cfg_attr(.., ignore)`, 여러
/// 줄 속성, feature로 끈 module·파일·`mod` 선언, `#[path]`·선언 없는 파일, `impl`·macro 호출 인자 안 함수,
/// required-features·`harness = false` 시험 target)을 모두 증빙으로 받았습니다. macOS에서 도는 cfg(`unix`,
/// `target_os = "macos"`)는 받습니다.
#[test]
fn tests_outside_the_default_run_are_not_evidence() {
    let package = TempPackage::new(
        "default-run",
        "[features]\nx = []\n\n[[test]]\nname = \"needs\"\nrequired-features = [\"x\"]\n\n[[test]]\nname = \"noharness\"\nharness = false\n",
        &[
            (
                "src/lib.rs",
                "#[cfg(test)]\nmod unit;\n#[cfg(feature = \"x\")]\nmod gated_mod;\n#[cfg(all(test, unix))]\nmod nested;\n#[cfg_attr(windows, path = \"win.rs\")]\nmod imp;\n#[path = \"elsewhere.rs\"]\nmod moved;\n",
            ),
            ("src/unit.rs", UNIT),
            ("src/gated_mod.rs", "#[test]\nfn in_gated_module() {}\n"),
            ("src/nested.rs", "#[cfg(test)]\nmod deep;\n"),
            ("src/nested/deep.rs", "#[test]\nfn deep_ok() {}\n"),
            ("src/imp.rs", "#[test]\nfn imp_ok() {}\n"),
            ("src/moved.rs", "#[test]\nfn moved() {}\n"),
            ("src/orphan.rs", "#[test]\nfn orphan() {}\n"),
            ("tests/it.rs", "#[test]\nfn integration_ok() {}\n"),
            (
                "tests/gated_file.rs",
                "#![cfg(feature = \"x\")]\n#[test]\nfn gated_file() {}\n",
            ),
            ("tests/needs.rs", "#[test]\nfn needs_feature() {}\n"),
            ("tests/noharness.rs", "#[test]\nfn no_harness() {}\nfn main() {}\n"),
        ],
    );
    let check = |link: &str| check_test_link(&package.0, link);
    for (bad, reason) in [
        ("src/unit.rs::slow", "#[ignore]"),
        ("src/unit.rs::commented", "#[test] 함수"),
        ("src/unit.rs::plain", "#[test] 함수"),
        ("src/unit.rs::feature_gated", "#[cfg(feature = \"x\")]"),
        ("src/unit.rs::ignored_without_feature", "#[ignore]"),
        ("src/unit.rs::multi_line_ignore", "#[ignore]"),
        ("src/unit.rs::windows_only", "#[cfg(windows)]"),
        ("src/unit.rs::in_gated_inline", "#[cfg(feature = \"x\")]"),
        ("src/unit.rs::in_impl", "#[test] 함수"),
        ("src/unit.rs::in_macro_call", "#[test] 함수"),
        ("src/unit.rs::bad_cfg", "cfg 조건"),
        ("src/gated_mod.rs::in_gated_module", "`mod gated_mod;` 속성"),
        ("src/moved.rs::moved", "#[path]"),
        ("src/orphan.rs::orphan", "빌드되지 않습니다"),
        ("tests/gated_file.rs::gated_file", "파일 속성"),
        ("tests/needs.rs::needs_feature", "required-features(x)"),
        ("tests/noharness.rs::no_harness", "harness = false"),
    ] {
        let err = check(bad).unwrap_err();
        assert!(err.contains(reason), "{bad}: {err}");
    }
    // macOS에서 도는 cfg와 Rust가 같은 항목으로 읽는 형태(속성과 함수 사이 빈 줄 등)는 받습니다.
    for ok in [
        "src/unit.rs::fast",
        "src/unit.rs::blank_line",
        "src/unit.rs::ignored_only_with_feature",
        "src/unit.rs::unix_only",
        "src/unit.rs::macos_only",
        "src/unit.rs::not_windows",
        "src/unit.rs::test_on_unix",
        "src/unit.rs::in_inline",
        "src/nested/deep.rs::deep_ok",
        "src/imp.rs::imp_ok",
        "tests/it.rs::integration_ok",
    ] {
        assert_eq!(check(ok), Ok(()), "{ok}");
    }
}

/// package에 default feature가 있으면 `cargo test`가 그 feature를 켜므로 `feature = ..`를 거짓으로 보는 판정이 맞지
/// 않습니다(`cfg(not(feature))` 시험은 컴파일되지 않고 `cfg_attr(feature, ignore)` 시험은 무시됨). 그런 package의 시험은
/// 증빙으로 세지 않고, default feature가 없는 package의 같은 시험은 받습니다.
#[test]
fn tests_in_packages_with_default_features_are_not_evidence() {
    let files = [
        ("src/lib.rs", "#[cfg(test)]\nmod unit;\n"),
        (
            "src/unit.rs",
            "#[cfg(not(feature = \"x\"))]\n#[test]\nfn without_x() {}\n\n\
             #[test]\n#[cfg_attr(feature = \"x\", ignore)]\nfn ignored_with_x() {}\n",
        ),
    ];
    let links = ["src/unit.rs::without_x", "src/unit.rs::ignored_with_x"];
    let with_default = TempPackage::new(
        "default-feature",
        "[features]\ndefault = [\"x\"]\nx = []\n",
        &files,
    );
    for link in links {
        let err = check_test_link(&with_default.0, link).unwrap_err();
        assert!(err.contains("default feature(x)"), "{link}: {err}");
    }
    let without_default = TempPackage::new("no-default-feature", "[features]\nx = []\n", &files);
    for link in links {
        assert_eq!(check_test_link(&without_default.0, link), Ok(()), "{link}");
    }
}

/// 파일 링크는 머리 주석에 `# 자격 증명: 없음`을 선언한 실행 script이고, 그 script가 부르는 `scripts/` 아래 script도
/// 모두 `없음`이어야 자동 증빙입니다. 이전 검사는 파일이 있기만 하면 받아, Developer ID 인증서가 있어야 도는
/// `sign_release.sh`가 "네이티브 설치·서명·업데이트"의 자동 증빙으로 세어졌습니다.
#[test]
fn script_links_must_run_without_credentials() {
    let script = |marker: &str, body: &str| {
        format!("#!/usr/bin/env bash\n# 설명\n{marker}#\nset -euo pipefail\n{body}")
    };
    let none = "# 자격 증명: 없음 — 검사만 합니다.\n";
    let package = TempPackage::new(
        "scripts",
        "",
        &[
            (
                "scripts/a/auto.sh",
                &script(none, "\"$ROOT/scripts/a/helper.sh\" --check\n"),
            ),
            ("scripts/a/helper.sh", &script(none, "true\n")),
            (
                "scripts/a/sign.sh",
                &script("# 자격 증명: 필요 — 서명 인증서.\n", "codesign\n"),
            ),
            ("scripts/b/wrapper.sh", &script(none, "scripts/a/sign.sh\n")),
            (
                "scripts/b/deep.sh",
                &script(none, "./scripts/b/wrapper.sh\n"),
            ),
            (
                "scripts/b/commented.sh",
                &script(none, "# 다음 단계: scripts/a/sign.sh\ntrue\n"),
            ),
            ("scripts/b/resign.sh", &script(none, "true\n")),
            (
                "scripts/b/boundary.sh",
                &script(none, "scripts/b/resign.sh\n"),
            ),
            ("scripts/b/unmarked.sh", &script("", "true\n")),
            (
                "scripts/b/unknown.sh",
                &script("# 자격 증명: 아마도\n", "true\n"),
            ),
            (
                "scripts/b/twice.sh",
                &script("# 자격 증명: 없음\n# 자격 증명: 없음\n", "true\n"),
            ),
            (
                "scripts/b/calls_unmarked.sh",
                &script(none, "unmarked.sh\n"),
            ),
            ("docs/note.md", "# 자격 증명: 없음\n"),
        ],
    );
    let check = |link: &str| check_test_link(&package.0, link);
    for ok in [
        "scripts/a/auto.sh",
        "scripts/a/helper.sh",
        "scripts/b/commented.sh",
        "scripts/b/boundary.sh",
    ] {
        assert_eq!(check(ok), Ok(()), "{ok}");
    }
    for (bad, reason) in [
        ("scripts/a/sign.sh", "자격 증명이 필요한"),
        ("scripts/b/wrapper.sh", "부르는 script `scripts/a/sign.sh`"),
        ("scripts/b/deep.sh", "부르는 script `scripts/a/sign.sh`"),
        ("scripts/b/unmarked.sh", "선언이 없어"),
        ("scripts/b/unknown.sh", "`없음`이나 `필요`"),
        ("scripts/b/twice.sh", "두 번"),
        (
            "scripts/b/calls_unmarked.sh",
            "부르는 script `scripts/b/unmarked.sh`",
        ),
        ("docs/note.md", "실행 script"),
    ] {
        let err = check(bad).unwrap_err();
        assert!(err.contains(reason), "{bad}: {err}");
    }
    // 자격 증명이 필요한 script를 tests에 적은 항목은 링크 위반이고 미증빙입니다(수동 절차가 있어도).
    let root = repo_root();
    let criteria = vec![Criterion {
        group: "G".into(),
        item: "s".into(),
    }];
    let mut ledger = BTreeMap::new();
    ledger.insert("I.1.1".to_owned(), "verified".to_owned());
    let mut item = evidence(
        "s",
        &[
            "scripts/macos/release_build.sh",
            "scripts/macos/sign_release.sh",
        ],
    );
    item.manual = Some(Manual {
        owner: "product-owner".into(),
        evidence: "docs/task-reports/XVI.9.4.md".into(),
        procedure: "절차".into(),
    });
    let checklist = build_checklist(&root, &criteria, vec![item], &ledger);
    assert_eq!(checklist.unproven(), 1);
    assert!(checklist
        .violations
        .iter()
        .any(|v| v.code == "broken-link" && v.message.contains("sign_release.sh")));
}

#[test]
fn evidence_format_is_closed() {
    assert!(parse_evidence("schema_version: \"1\"\nitems:\n  -\n    group: G\n    item: a\n    environment: DEV-MAC\n    note: x\n").is_err());
    assert!(parse_evidence("schema_version: \"2\"\nitems: []\n").is_err());
    let manual_without_owner = "schema_version: \"1\"\nitems:\n  -\n    group: G\n    item: a\n    environment: DEV-MAC\n    manual:\n      evidence: e\n      procedure: p\n";
    assert!(parse_evidence(manual_without_owner).is_err());
}
