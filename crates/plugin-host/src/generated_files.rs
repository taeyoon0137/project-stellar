//! 생성 파일 목록 (ADR-0097 결정 1·6, ADR-0140 결정 1).
//!
//! 각 항목은 (저장소 루트 기준 경로, 내용 bytes)입니다. `stellar-plugin-bindgen`이 쓰고 `tests/schema_drift.rs`가
//! 저장소의 파일과 byte 단위로 비교합니다(drift 0).
//!
//! - Host API IDL에서 만드는 Rust 표, SDK JavaScript client와 TypeScript 선언.
//! - SDK 예제 WASM module([`crate::sdk_sample::compute_module`]).
//! - 예제 플러그인 package의 SDK 사본(`ui/sdk/`)과 WASM module. package는 symlink를 둘 수 없어 사본을 품습니다(원본은
//!   `sdk/plugin/` 하나, 사본은 생성물).

/// SDK 예제 WASM module 경로.
pub const SDK_COMPUTE_WASM: &str = "sdk/plugin/examples/compute.wasm";

/// 손으로 쓰는 SDK 파일(이름, 내용). 빌드에 포함해 사본과 비교합니다.
pub const SDK_SOURCES: [(&str, &[u8]); 8] = [
    ("wasm.js", include_bytes!("../../../sdk/plugin/wasm.js")),
    ("wasm.d.ts", include_bytes!("../../../sdk/plugin/wasm.d.ts")),
    ("memory.js", include_bytes!("../../../sdk/plugin/memory.js")),
    (
        "memory.d.ts",
        include_bytes!("../../../sdk/plugin/memory.d.ts"),
    ),
    ("batch.js", include_bytes!("../../../sdk/plugin/batch.js")),
    (
        "batch.d.ts",
        include_bytes!("../../../sdk/plugin/batch.d.ts"),
    ),
    ("collab.js", include_bytes!("../../../sdk/plugin/collab.js")),
    (
        "collab.d.ts",
        include_bytes!("../../../sdk/plugin/collab.d.ts"),
    ),
];

/// 예제 package(저장소 경로, SDK 사본 이름, 예제 WASM module을 품는지).
pub const EXAMPLE_PACKAGES: [(&str, &[&str], bool); 2] = [
    (
        "examples/plugins/collab-sample.stellar-plugin",
        &[
            "stellar-host-api.js",
            "stellar-host-api.d.ts",
            "collab.js",
            "collab.d.ts",
        ],
        false,
    ),
    (
        "examples/plugins/wasm-batch.stellar-plugin",
        &[
            "wasm.js",
            "wasm.d.ts",
            "memory.js",
            "memory.d.ts",
            "batch.js",
            "batch.d.ts",
        ],
        true,
    ),
];

/// SDK 파일 이름의 내용(생성 client 포함).
fn sdk_file(name: &str, idl: &crate::idl::Idl) -> Vec<u8> {
    match name {
        "stellar-host-api.js" => crate::bindgen::render_js(idl).into_bytes(),
        "stellar-host-api.d.ts" => crate::bindgen::render_dts(idl).into_bytes(),
        other => SDK_SOURCES
            .iter()
            .find(|(n, _)| *n == other)
            .map(|(_, bytes)| bytes.to_vec())
            .expect("SDK_SOURCES에 있는 이름"),
    }
}

/// 생성 파일 표(경로 순).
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
    for (package, names, wasm) in EXAMPLE_PACKAGES {
        for name in names {
            files.push((format!("{package}/ui/sdk/{name}"), sdk_file(name, &idl)));
        }
        if wasm {
            files.push((
                format!("{package}/wasm/compute.wasm"),
                crate::sdk_sample::compute_module(),
            ));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}
