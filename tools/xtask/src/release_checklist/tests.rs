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
}

/// `#[ignore]` 시험은 기본 시험 실행에서 돌지 않으므로 증빙 링크가 아닙니다. 속성은 함수 바로 위에 이어진 줄만 봅니다.
#[test]
fn ignored_tests_and_detached_attributes_are_not_evidence() {
    let dir = std::env::temp_dir().join(format!("stellar-checklist-link-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("t.rs"),
        "#[test]\n#[ignore = \"측정\"]\nfn slow() {}\n\n#[test]\n// 설명\nfn fast() {}\n\n#[test]\n\nfn detached() {}\n\n// #[test]\nfn commented() {}\n",
    )
    .unwrap();
    let slow = check_test_link(&dir, "t.rs::slow").unwrap_err();
    assert!(slow.contains("#[ignore]"), "{slow}");
    assert!(check_test_link(&dir, "t.rs::fast").is_ok());
    assert!(check_test_link(&dir, "t.rs::detached").is_err());
    assert!(check_test_link(&dir, "t.rs::commented").is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn evidence_format_is_closed() {
    assert!(parse_evidence("schema_version: \"1\"\nitems:\n  -\n    group: G\n    item: a\n    environment: DEV-MAC\n    note: x\n").is_err());
    assert!(parse_evidence("schema_version: \"2\"\nitems: []\n").is_err());
    let manual_without_owner = "schema_version: \"1\"\nitems:\n  -\n    group: G\n    item: a\n    environment: DEV-MAC\n    manual:\n      evidence: e\n      procedure: p\n";
    assert!(parse_evidence(manual_without_owner).is_err());
}
