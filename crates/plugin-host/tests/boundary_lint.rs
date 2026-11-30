//! DOM·계산 책임 경계 권고 lint와 예제 플러그인 (XXI.3.4, ADR-0140 결정 5).
//!
//! - 저장소의 예제 package(`examples/plugins/*.stellar-plugin`)는 package 검증을 통과하고 지적이 0입니다.
//! - 경계를 어긴 fixture(DOM 함수를 import하는 WASM, 반복 안 WASM 호출, frame callback 안 Host RPC)는 정확히 그 지적을 받고,
//!   주석·문자열 안의 같은 글자는 지적하지 않습니다.
//! - 예제 WASM batch 플러그인의 계산 경로를 node로 실행합니다.

mod support;

use std::path::{Path, PathBuf};
use std::process::Command;

use stellar_ops::test_support::TempDir;
use stellar_plugin_host::boundary_lint::lint_package;
use stellar_plugin_host::json::JsonValue;
use stellar_plugin_host::package::PluginPackage;
use stellar_plugin_host::wasm::{valtype, ModuleBuilder};
use stellar_plugin_host::HOST_API_VERSION;
use support::js::{repo_root, run_node};
use support::json;

fn example_packages() -> Vec<PathBuf> {
    let dir = repo_root().join("examples/plugins");
    let mut out: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "stellar-plugin"))
        .collect();
    out.sort();
    out
}

fn lint_bin(packages: &[&Path]) -> (i32, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_stellar-plugin-lint"))
        .args(packages)
        .output()
        .unwrap();
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    )
}

#[test]
fn example_packages_pass_package_validation_and_lint() {
    let packages = example_packages();
    assert!(!packages.is_empty());
    for path in &packages {
        let package = PluginPackage::open(path, HOST_API_VERSION)
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let findings = lint_package(&package);
        assert!(findings.is_empty(), "{}: {findings:?}", path.display());
    }
    let refs: Vec<&Path> = packages.iter().map(PathBuf::as_path).collect();
    let (code, out) = lint_bin(&refs);
    assert_eq!((code, out.as_str()), (0, ""));
}

fn write(root: &Path, rel: &str, bytes: &[u8]) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn boundary_violations_are_reported_and_masked_text_is_not() {
    let temp = TempDir::new("plugin-boundary-lint");
    let root = temp.path.join("bad.stellar-plugin");
    write(
        &root,
        "plugin.yaml",
        b"manifest_version: 1\nid: com.example.bad\nversion: 0.1.0\nname: Bad\nentry: ui/index.html\nhost_api: 1\npermissions:\n  - document.read\nwasm:\n  - path: wasm/dom.wasm\n  - path: wasm/pure.wasm\n",
    );
    write(&root, "ui/index.html", b"<!doctype html>");
    let mut dom = ModuleBuilder::new();
    let t = dom.func_type(&[valtype::I32], &[]);
    dom.import_func("env", "document_query_selector", t);
    dom.func(t, &[], vec![0x0b]);
    write(&root, "wasm/dom.wasm", &dom.finish());
    write(
        &root,
        "wasm/pure.wasm",
        &stellar_plugin_host::sdk_sample::compute_module(),
    );
    write(
        &root,
        "ui/main.js",
        r#"// 반복 안 export 호출은 주석이면 지적하지 않습니다: for (;;) wasm.exports.add(1, 2);
const note = "values.forEach(() => wasm.exports.add(1, 2))";
let acc = 0;
for (const v of values) {
  acc = wasm.exports.add_f32(acc, v);
}
const total = wasm.exports.sum_f32(slot.ptr, slot.len);
requestAnimationFrame(() => {
  client.query.treePage({ document });
});
"#
        .as_bytes(),
    );
    let package = PluginPackage::open(&root, HOST_API_VERSION).unwrap();
    let found: Vec<(&str, String, usize)> = lint_package(&package)
        .into_iter()
        .map(|f| (f.rule, f.path, f.line))
        .collect();
    assert_eq!(
        found,
        [
            ("wasm-call-in-loop", "ui/main.js".to_owned(), 5),
            ("host-rpc-in-frame-loop", "ui/main.js".to_owned(), 9),
            ("wasm-dom-import", "wasm/dom.wasm".to_owned(), 0),
        ]
    );
    let (code, out) = lint_bin(&[&root]);
    assert_eq!(code, 1);
    let rules: Vec<String> = out
        .lines()
        .map(|l| {
            json(l)
                .get("rule")
                .and_then(JsonValue::as_str)
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(rules.len(), 3);
}

#[test]
fn lint_reports_invalid_package_as_usage_error() {
    let temp = TempDir::new("plugin-boundary-invalid");
    let root = temp.path.join("broken.stellar-plugin");
    std::fs::create_dir_all(&root).unwrap();
    let (code, out) = lint_bin(&[&root]);
    assert_eq!(code, 2);
    let line = json(out.trim());
    assert_eq!(
        line.get("rule").and_then(JsonValue::as_str),
        Some("package-invalid")
    );
    assert_eq!(line.get("path").and_then(JsonValue::as_str), root.to_str());
}

/// 예제 WASM batch 플러그인의 계산 경로(compute.js → SDK 사본 → package WASM)를 node로 실행합니다.
#[test]
fn wasm_batch_example_runs_with_vendored_sdk() {
    let root = repo_root();
    let package = root.join("examples/plugins/wasm-batch.stellar-plugin");
    let Some(out) = run_node(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/js/wasm_sample.mjs"),
        &[&package],
    ) else {
        return;
    };
    let result = json(&out);
    assert_eq!(
        result.get("count").and_then(JsonValue::as_i64),
        Some(100_000)
    );
    let fetched = result.get("fetched").and_then(JsonValue::as_array).unwrap();
    assert_eq!(fetched.len(), 1);
    assert_eq!(fetched[0].as_str(), Some("wasm/compute.wasm"));
    // WASM 합은 같은 순서의 f32 누적과 정확히 같고 0이 아닙니다. 첫 값은 0 * 2입니다.
    let number = |key: &str| match result.get(key) {
        Some(JsonValue::Number(n)) => n.as_str().to_owned(),
        other => panic!("{key}: 숫자가 아님 {other:?}"),
    };
    assert_eq!(number("sum"), number("expected"));
    assert_ne!(number("sum"), "0");
    assert_eq!(number("first"), "0");
}
