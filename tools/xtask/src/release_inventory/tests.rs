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
    let manifests = package_manifests(&repo_root()).unwrap();
    // 저장소: 기능 crate의 실행 파일(stellar-mcp, stellar-agent-host-test-cli, stellar-plugin-bindgen, stellar-plugin-lint)이
    // 모두 적혀 있음.
    let real = |name: &str| {
        manifests
            .get(name)
            .ok_or_else(|| name.to_owned())
            .and_then(|m| package_binaries(m))
    };
    assert_eq!(real("stellar-mcp"), Ok(vec!["stellar-mcp".to_owned()]));
    assert_eq!(
        real("stellar-agent-host"),
        Ok(vec!["stellar-agent-host-test-cli".to_owned()])
    );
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
    let v = check_feature_executables(&inventory(), |_| Err("없음".to_owned()));
    assert!(v.iter().all(|v| v.code == "feature-executables") && !v.is_empty());
}

/// package 이름 → manifest는 crate graph 검사와 같은 해석기로 찾습니다(release package와 기능 crate 전부).
#[test]
fn package_manifests_use_the_crate_graph_parser() {
    let root = repo_root();
    let manifests = package_manifests(&root).unwrap();
    assert_eq!(
        manifests["stellar-ffi"],
        root.join("crates/ffi/Cargo.toml"),
        "{manifests:?}"
    );
    for feature in inventory().features {
        for name in feature.crates {
            assert!(manifests.contains_key(&name), "{name}");
        }
    }
}

const PHASE: &str = "\t\tAA0000000000000000000010 /* Build Rust core (cargo) */ = {\n\
\t\t\tisa = PBXShellScriptBuildPhase;\n\
\t\t\tname = \"Build Rust core (cargo)\";\n\
\t\t\tshellScript = \"set -e\\ncd \\\"$SRCROOT/../..\\\"\\n# cargo build --features x 는 주석\\nif [ \\\"$CONFIGURATION\\\" = \\\"Release\\\" ]; then\\n  X=none cargo build -p stellar-ffi --release --locked --target aarch64-apple-darwin\\nelse\\n  cargo build -p stellar-ffi\\nfi\\n\";\n\
\t\t};\n";

/// 실제 빌드 설정: Xcode Rust 코어 build phase 스크립트를 읽어 inventory release_build와 대조합니다.
#[test]
fn build_phase_is_read_from_the_xcode_project_and_matches_release_build() {
    let pbxproj = format!(
        "\t\t\t\tAA0000000000000000000010 /* Build Rust core (cargo) */,\n{PHASE}\t\tBB /* Other */ = {{\n\t\t\tshellScript = \"cargo build -p stellar-mcp\";\n\t\t}};\n"
    );
    let script = build_phase_script(&pbxproj, RUST_CORE_PHASE).unwrap();
    assert!(script.contains("cd \"$SRCROOT/../..\"\n"), "{script}");
    assert!(
        !script.contains("stellar-mcp"),
        "다른 object의 스크립트를 읽지 않음"
    );
    let inv = inventory();
    assert!(check_build_phase(&inv, Some(&script)).is_empty());

    // 저장소 Xcode project의 phase가 release_build와 맞습니다.
    let real = std::fs::read_to_string(repo_root().join(XCODE_PROJECT)).unwrap();
    let real = build_phase_script(&real, RUST_CORE_PHASE).expect("Rust 코어 phase");
    assert!(check_build_phase(&inv, Some(&real)).is_empty(), "{real}");

    let codes = |script: &str| -> Vec<&'static str> {
        check_build_phase(&inv, Some(script))
            .into_iter()
            .map(|v| v.code)
            .collect()
    };
    let release = "cargo build -p stellar-ffi --release --target aarch64-apple-darwin";
    // feature를 켜거나 다른 package를 빌드하면 위반입니다.
    for bad in [
        format!("{release} --features mcp"),
        format!("{release} -F agent"),
        format!("{release} --all-features"),
        format!("{release}\ncargo build -p stellar-mcp --release"),
        format!("{release}\ncargo build --release"),
        // 붙여 쓴 짧은 옵션과 묶음.
        format!("{release} -Fagent"),
        format!("{release} -rFagent"),
        format!("{release}\ncargo build -pstellar-mcp"),
        // 한 줄에 이어 쓴 두 번째 명령, `\`로 다음 줄에 넘긴 인자.
        format!("{release} && cargo build -p stellar-mcp --release"),
        format!("{release};cargo build -p stellar-mcp"),
        format!("{release} \\\n  --features agent"),
        // 별칭·toolchain·전역 옵션을 쓴 cargo build.
        format!("{release}\ncargo b -p stellar-mcp"),
        format!("{release}\ncargo +nightly build -p stellar-ffi --features agent"),
        format!("{release}\ncargo --locked build -p stellar-ffi -F agent"),
        format!("{release}\n\"$HOME/.cargo/bin/cargo\" build -p stellar-mcp"),
    ] {
        assert_eq!(codes(&bad), ["build-setting"], "{bad}");
    }
    // 같은 명령을 `\`로 나눠 쓰거나 짧은 옵션을 써도 release_build 명령입니다. cargo를 부르지 않는 낱말
    // (`command -v cargo`, 문자열 속 cargo)은 build 명령이 아닙니다.
    for good in [
        "cargo build -p stellar-ffi \\\n  --release --target aarch64-apple-darwin",
        "cargo build -pstellar-ffi -r --target aarch64-apple-darwin -j 8 -Zunstable-options",
        "if ! command -v cargo >/dev/null 2>&1; then echo \"cargo not found\" >&2; fi\ncargo build -p stellar-ffi --release --target aarch64-apple-darwin",
    ] {
        assert!(codes(good).is_empty(), "{good}: {:?}", codes(good));
    }
    // inventory와 다른 release 명령(target·profile·package)은 release_build 불일치입니다.
    for other in [
        "cargo build -p stellar-ffi --release",
        "cargo build -p stellar-ffi --target aarch64-apple-darwin",
        "cargo build -p stellar-ffi --target=x86_64-apple-darwin --release",
    ] {
        assert_eq!(codes(other), ["build-setting"], "{other}");
    }
    assert!(codes(
        "cargo build --package=stellar-ffi --profile release --target=aarch64-apple-darwin"
    )
    .is_empty());
    assert_eq!(codes("echo 없음"), ["build-setting"]);
    assert_eq!(
        check_build_phase(&inv, None)[0].code,
        "build-setting",
        "phase를 찾지 못하면 위반"
    );
    assert_eq!(build_phase_script("", RUST_CORE_PHASE), None);
}
