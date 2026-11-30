//! SDK JS↔WASM 직접 경로 (XXI.3.1~XXI.3.3, ADR-0140 결정 2~4).
//!
//! `sdk/plugin/tests/wasm-runtime.mjs`를 node(V8)로 실행해 loader·memory view·batch buffer 동작과 측정값을 받고 예산과
//! 비교합니다. WKWebView(JavaScriptCore) 측정은 WebView 연결(XXI.2) 뒤에 같은 script로 합니다.

mod support;

use stellar_plugin_host::json::JsonValue;
use support::js::{deno_check, repo_root, run_node};
use support::json;

/// JS→WASM `add` 직접 호출 한 번의 중앙값 예산(ns). V8에서 보통 10ns 안쪽이고, 다른 작업이 함께 돌 때도 넘지 않을 값입니다.
pub const ADD_CALL_BUDGET_NS: f64 = 250.0;

/// 100,000개 f32의 batch(쓰기 + `scale_f32` + `sum_f32` + 읽기) 중앙값 예산(ms, XXI.3.3).
pub const BATCH_100K_BUDGET_MS: f64 = 5.0;

fn number(result: &JsonValue, key: &str) -> f64 {
    match result.get(key) {
        Some(JsonValue::Number(n)) => n.as_str().parse().unwrap(),
        other => panic!("{key}: 숫자가 아님 {other:?}"),
    }
}

fn runtime() -> Option<JsonValue> {
    let root = repo_root();
    let out = run_node(
        &root.join("sdk/plugin/tests/wasm-runtime.mjs"),
        &[&root.join("sdk/plugin/examples/compute.wasm")],
    )?;
    Some(json(&out))
}

#[test]
fn loader_instantiates_package_module_directly_and_add_call_is_within_budget() {
    let Some(result) = runtime() else { return };
    let fetched = result
        .get("loader_fetches")
        .and_then(JsonValue::as_array)
        .unwrap();
    assert_eq!(fetched.len(), 1, "loader는 package URL 하나만 읽습니다");
    let add = number(&result, "add_ns_per_call");
    eprintln!("JS→WASM add: {add:.2} ns/call (예산 {ADD_CALL_BUDGET_NS} ns)");
    assert!(add <= ADD_CALL_BUDGET_NS, "add {add} ns/call");
}

/// loader module은 아무것도 import하지 않습니다. 그래서 Host client·Host RPC를 거칠 수 없습니다(구조로 보장).
#[test]
fn loader_module_has_no_imports_and_no_host_client() {
    let source = std::fs::read_to_string(repo_root().join("sdk/plugin/wasm.js")).unwrap();
    assert!(!source
        .lines()
        .any(|l| l.trim_start().starts_with("import ")));
    assert!(!source.contains("import("));
    assert!(!source.contains("stellar-host-api"));
    assert!(!source.contains("createHostClient"));
}

/// SDK JS module의 `.d.ts`가 사용 예와 맞는지 deno로 검사합니다(deno가 없으면 건너뜀).
#[test]
fn sdk_type_declarations_check() {
    let root = repo_root();
    let Some((ok, output)) = deno_check(&[root.join("sdk/plugin/tests/typecheck.ts")]) else {
        eprintln!("deno가 없어 건너뜁니다");
        return;
    };
    assert!(ok, "deno check 실패:\n{output}");
}

/// growth fixture: WASM 안 `memory.grow` 뒤 이전 view는 길이 0(낡음)이고 `MemoryViews`는 새 buffer view를 줍니다
/// (XXI.3.2). 세부 검사는 script의 `check`가 하고, 여기서는 결과 요약을 봅니다.
#[test]
fn memory_views_refresh_after_growth() {
    let Some(result) = runtime() else { return };
    let growth = result.get("growth").expect("growth 결과");
    assert_eq!(
        growth.get("stale_length").and_then(JsonValue::as_i64),
        Some(0)
    );
    assert_eq!(
        growth.get("generations").and_then(JsonValue::as_i64),
        Some(3)
    );
    assert!(growth.get("pages").and_then(JsonValue::as_i64).unwrap() > 1);
}

/// 100,000값 batch benchmark(XXI.3.3): 값 전체를 WASM memory에 한 번 쓰고 계산 export를 한 번씩 부른 뒤 한 번에 읽는
/// 경로가 예산 안입니다. 값마다 부르는 경로는 비교용으로 출력만 합니다.
#[test]
fn batch_buffer_of_100k_values_is_within_budget() {
    let Some(result) = runtime() else { return };
    let batch = result.get("batch").expect("batch 결과");
    assert_eq!(
        batch.get("values").and_then(JsonValue::as_i64),
        Some(100_000)
    );
    let batch_ms = number(batch, "batch_ms");
    let per_value_ms = number(batch, "per_value_ms");
    eprintln!(
        "100,000값 batch: {batch_ms:.3} ms (예산 {BATCH_100K_BUDGET_MS} ms), 값마다 호출: {per_value_ms:.3} ms"
    );
    assert!(batch_ms <= BATCH_100K_BUDGET_MS, "batch {batch_ms} ms");
}
