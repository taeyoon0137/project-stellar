//! 생성 파일 목록 (ADR-0097 결정 1·6, ADR-0140 결정 1).
//!
//! 각 항목은 (저장소 루트 기준 경로, 내용 bytes)입니다. `stellar-plugin-bindgen`이 쓰고 `tests/schema_drift.rs`가
//! 저장소의 파일과 byte 단위로 비교합니다(drift 0).
//!
//! - Host API IDL에서 만드는 Rust 표, SDK JavaScript client와 TypeScript 선언.
//! - SDK 예제 WASM module([`crate::sdk_sample::compute_module`]).

/// 생성 파일 표.
pub fn generated_files() -> Vec<(String, Vec<u8>)> {
    let idl = crate::idl::Idl::source();
    let mut files: Vec<(String, Vec<u8>)> = vec![
        (
            "schemas/plugin-manifest.schema.json".to_owned(),
            crate::manifest::manifest_json_schema().into_bytes(),
        ),
        (
            crate::bindgen::RUST_PATH.to_owned(),
            crate::bindgen::render_rust(&idl).into_bytes(),
        ),
        (
            crate::bindgen::JS_PATH.to_owned(),
            crate::bindgen::render_js(&idl).into_bytes(),
        ),
        (
            crate::bindgen::DTS_PATH.to_owned(),
            crate::bindgen::render_dts(&idl).into_bytes(),
        ),
        (
            SDK_COMPUTE_WASM.to_owned(),
            crate::sdk_sample::compute_module(),
        ),
    ];
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}

/// SDK 예제 WASM module 경로.
pub const SDK_COMPUTE_WASM: &str = "sdk/plugin/examples/compute.wasm";
