//! release feature inventory 시험 (XVI.11.8).

use std::path::{Path, PathBuf};

use super::*;
use crate::crate_graph::manifest::{DepKind, DepTable};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .to_path_buf()
}

fn inventory() -> Inventory {
    let text = std::fs::read_to_string(repo_root().join(INVENTORY_PATH)).unwrap();
    parse_inventory(&text).unwrap()
}

fn edge(from: &str, to: &str, kind: DepKind) -> ManifestEdge {
    ManifestEdge {
        from: from.into(),
        to: to.into(),
        table: DepTable { kind, target: None },
    }
}

/// 검증 기준: 저장소 빌드 설정에서 로드맵 기능 7개의 명령·메뉴·API가 모두 꺼져 있습니다.
#[test]
fn repository_release_build_exposes_no_roadmap_feature() {
    let report = run_inventory(&repo_root(), None).unwrap();
    assert!(report.violations.is_empty(), "{:#?}", report.violations);
    let linked: std::collections::BTreeMap<_, _> = report.linked.into_iter().collect();
    // 코드가 앱에 없는 기능과 진입점 없이 링크되는 기능.
    for absent in ["terminal", "mcp", "plugin"] {
        assert!(linked[absent].is_empty(), "{absent}: {:?}", linked[absent]);
    }
    for inert in ["agent", "export", "codegen", "advanced-git-ui"] {
        assert!(!linked[inert].is_empty(), "{inert}");
    }
    assert!(report.surface_names > 100);
}

#[test]
fn inventory_lists_every_required_feature_off() {
    let inventory = inventory();
    let ids: Vec<&str> = inventory.features.iter().map(|f| f.id.as_str()).collect();
    assert_eq!(ids, REQUIRED_FEATURES);
    assert!(inventory.features.iter().all(|f| f.exposure == "off"));
    assert_eq!(inventory.build.package, "stellar-ffi");
    assert!(inventory.build.features.is_empty());
}

#[test]
fn exposed_or_missing_feature_is_rejected() {
    let graph = scan_workspace(&repo_root()).unwrap();
    let mut on = inventory();
    on.features[0].exposure = "on".into();
    let v = check_inventory_rules(&on, &graph);
    assert!(v.iter().any(|v| v.code == "feature-exposed"), "{v:?}");
    let mut missing = inventory();
    missing.features.retain(|f| f.id != "codegen");
    let v = check_inventory_rules(&missing, &graph);
    assert!(v.iter().any(|v| v.code == "feature-missing"), "{v:?}");
    let mut no_reason = inventory();
    no_reason.features[2].reason = None;
    assert!(!check_inventory_rules(&no_reason, &graph).is_empty());
    let mut unknown = inventory();
    unknown.features[0].crates.push("stellar-nowhere".into());
    let v = check_inventory_rules(&unknown, &graph);
    assert!(v.iter().any(|v| v.code == "unknown-crate"), "{v:?}");
}

#[test]
fn build_settings_reject_features_and_bundled_feature_executables() {
    let graph = scan_workspace(&repo_root()).unwrap();
    let mut inv = inventory();
    inv.build.features.push("mcp".into());
    inv.build.bundled_executables.push("stellar-mcp".into());
    let v = check_build_settings(&inv, &graph, "");
    let codes: Vec<&str> = v.iter().map(|v| v.code).collect();
    assert_eq!(codes, ["build-setting", "bundled-feature-executable"]);
    let manifest =
        "[package]\nname = \"x\"\n\n[features]\ndefault = [\n  \"agent\",\n]\nother = []\n";
    assert_eq!(default_features(manifest), Some(vec!["agent".to_owned()]));
    let v = check_build_settings(&inventory(), &graph, manifest);
    assert_eq!(v.len(), 1, "{v:?}");
    assert_eq!(default_features("[features]\ndefault = []\n"), Some(vec![]));
    assert_eq!(default_features("[package]\nname = \"x\"\n"), None);
}

#[test]
fn link_policy_catches_absent_crate_reach_and_stale_inert() {
    let mut inv = inventory();
    inv.build.package = "app".into();
    let edges = vec![
        edge("app", "stellar-runtime", DepKind::Normal),
        edge("stellar-runtime", "stellar-terminal", DepKind::Normal),
        // dev 의존은 release 빌드에 들어가지 않습니다.
        edge("app", "stellar-mcp-core", DepKind::Dev),
    ];
    let graph = WorkspaceGraph {
        packages: vec![],
        edges,
    };
    let v = check_link_policy(&inv, &graph);
    let linked: Vec<&Violation> = v.iter().filter(|v| v.code == "feature-linked").collect();
    assert_eq!(linked.len(), 1, "{v:?}");
    assert!(linked[0]
        .message
        .contains("app -> stellar-runtime -> stellar-terminal"));
    // inert 기능 crate가 하나도 링크되지 않으면 inventory가 낡았다고 보고합니다.
    assert_eq!(
        v.iter().filter(|v| v.code == "inventory-stale").count(),
        4,
        "{v:?}"
    );
}

#[test]
fn identifier_parts_and_words() {
    assert_eq!(
        identifier_parts("stellar_window_canvas_png"),
        ["stellar", "window", "canvas", "png"]
    );
    assert_eq!(
        identifier_parts("StellarMacEvent"),
        ["stellar", "mac", "event"]
    );
    assert_eq!(identifier_parts("view.zoom_in"), ["view", "zoom", "in"]);
    assert!(contains_word("stellar_agent_start", "agent"));
    assert!(contains_word("StellarAgentInfo", "agent"));
    assert!(contains_word("git_sparse_checkout_set", "sparse_checkout"));
    assert!(!contains_word("stellar_runtime_release", "lease"));
    assert!(!contains_word("stellar_poll_event", "pull"));
    assert!(!contains_word("sparse_matrix", "sparse_checkout"));
}

#[test]
fn code_identifiers_skip_comments_and_strings() {
    let source = "/* pull 방식 agent */\n// export here\nfn real_name() { let s = \"terminal\"; let r = r#\"mcp\"#; let c = 'x'; }\n";
    let ids = code_identifiers(source);
    for hidden in ["pull", "agent", "export", "terminal", "mcp", "x"] {
        assert!(!ids.contains(hidden), "{hidden}");
    }
    assert!(ids.contains("real_name"));
    assert!(ids.contains("fn"));
}

/// 셸 경계에 기능 진입점이 생기면(헤더 함수, FFI 소스 경로, 메뉴 명령) 위반입니다.
#[test]
fn entry_points_on_shell_surface_are_rejected() {
    let inv = inventory();
    let surface = [
        SurfaceName {
            source: FFI_HEADER.into(),
            name: "stellar_window_export_png".into(),
        },
        SurfaceName {
            source: "crates/ffi/src/lib.rs".into(),
            name: "agent_session".into(),
        },
        SurfaceName {
            source: "AppCommand".into(),
            name: "git.stash".into(),
        },
        SurfaceName {
            source: FFI_HEADER.into(),
            name: "stellar_window_canvas_png".into(),
        },
    ];
    let v = check_surface(&inv, &surface);
    let features: Vec<&str> = v
        .iter()
        .filter(|v| v.code == "feature-entry-point")
        .map(|v| v.message.split(':').next().unwrap())
        .collect();
    assert_eq!(features, ["agent", "export", "advanced-git-ui"], "{v:?}");
    // 이 surface에는 예외 식별자 `fetch_add`가 없으므로 예외 항목이 낡았다고 보고합니다.
    assert!(v.iter().any(|v| v.code == "inventory-stale"), "{v:?}");
}

/// 예외 목록에 있는 식별자는 위반이 아니고, 목록에 없는 같은 낱말 식별자는 위반입니다.
#[test]
fn surface_allow_is_exact_name() {
    let inv = inventory();
    let surface = [
        SurfaceName {
            source: "crates/ffi/src/lib.rs".into(),
            name: "fetch_add".into(),
        },
        SurfaceName {
            source: "crates/ffi/src/lib.rs".into(),
            name: "fetch_remote".into(),
        },
    ];
    let v = check_surface(&inv, &surface);
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(v[0].message.contains("fetch_remote"));
}

#[test]
fn advanced_git_write_flags_are_off() {
    assert!(check_advanced_git_flags().is_empty());
}

#[test]
fn app_bundle_scan_finds_feature_executables() {
    let dir = std::env::temp_dir().join(format!("stellar-release-inv-{}", std::process::id()));
    let helpers = dir.join("Stellar.app/Contents/Helpers");
    std::fs::create_dir_all(&helpers).unwrap();
    std::fs::create_dir_all(dir.join("Stellar.app/Contents/MacOS")).unwrap();
    std::fs::write(dir.join("Stellar.app/Contents/MacOS/Stellar"), b"").unwrap();
    let inv = inventory();
    assert!(check_app_bundle(&inv, &dir.join("Stellar.app")).is_empty());
    std::fs::write(helpers.join("stellar-mcp"), b"").unwrap();
    let v = check_app_bundle(&inv, &dir.join("Stellar.app"));
    assert_eq!(v.len(), 1);
    assert!(v[0].message.contains("Contents/Helpers/stellar-mcp"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 기능 crate가 만드는 실행 파일이 executables에 빠지면 낡은 inventory입니다(번들 검사가 그 파일을 못 잡음).
#[test]
fn feature_crate_binaries_must_be_listed_as_executables() {
    let manifest = "[package]\nname = \"stellar-plugin-host\"\n\n[[bin]]\n# 주석\nname = \"stellar-plugin-bindgen\"\npath = \"src/bindgen_cli.rs\"\n\n[lints]\nworkspace = true\n";
    assert_eq!(binaries_in_manifest(manifest), ["stellar-plugin-bindgen"]);
    let root = repo_root();
    // 저장소: 기능 crate의 실행 파일(stellar-mcp, stellar-agent-host-test-cli, stellar-plugin-bindgen)이 모두 적혀 있음.
    let real = |name: &str| graph_package_manifest(&root, name).map(|m| package_binaries(&m));
    assert_eq!(real("stellar-mcp"), Some(vec!["stellar-mcp".to_owned()]));
    assert!(check_feature_executables(&inventory(), real).is_empty());
    let mut missing = inventory();
    for feature in &mut missing.features {
        feature
            .executables
            .retain(|e| e != "stellar-plugin-bindgen");
    }
    let v = check_feature_executables(&missing, real);
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(v[0].message.contains("stellar-plugin-bindgen"));
    let v = check_feature_executables(&inventory(), |_| None);
    assert!(v.iter().all(|v| v.code == "unknown-crate") && !v.is_empty());
}
