# 작업 보고서: XXI.3.1 플러그인 package WASM module을 JS 실행 환경에서 직접 만드는 SDK loader

- WBS: XXI.3.1
- 작업명: plugin package WASM module을 WebView JS runtime에서 직접 instantiate하는 SDK loader 제공(Host IPC 없음)
- 상태: 부분 완료 (`[~]`) — SDK loader와 benchmark는 끝났고, WKWebView(JavaScriptCore) 안 실행은 WebView 연결(XXI.2) 뒤입니다.
- 선행: XXI.2.3(미완료. loader는 package origin 규칙만 가정합니다)
- 결정: [ADR-0140](../adr/ADR-0140-plugin-sdk-wasm-and-collaboration-api.md) 결정 1·2

## 필수 실행 환경

- `DEV-MAC` (Rust, node 26, deno 2.9).

## 변경 파일 목록

- `sdk/plugin/wasm.js`, `sdk/plugin/wasm.d.ts`(신규) — `instantiateWasm`, `packageUrl`, `WasmLoadError`.
- `sdk/plugin/stellar-host-api.js`, `sdk/plugin/stellar-host-api.d.ts`(생성) — Host client를 빌드 없는 JS와 선언으로 생성.
  `crates/plugin-host/bindings/stellar-host-api.ts`는 지웠습니다(ADR-0140 결정 1).
- `sdk/plugin/examples/compute.wasm`(생성), `crates/plugin-host/src/sdk_sample.rs`, `crates/plugin-host/src/wasm.rs`(신규) — 예제
  계산 module과 encoder·import decoder.
- `crates/plugin-host/src/bindgen.rs`, `src/generated_files.rs`, `src/bindgen_cli.rs`, `src/lib.rs` — JS·`.d.ts` 생성, 생성 표를
  bytes로 바꿈(WASM 포함).
- `sdk/plugin/package.json`, `sdk/plugin/README.md`, `sdk/plugin/tests/wasm-runtime.mjs`, `sdk/plugin/tests/typecheck.ts`(신규).
- `crates/plugin-host/tests/sdk_wasm.rs`, `tests/support/js.rs`(신규), `tests/schema_drift.rs`, `tests/ts_client/smoke.mts`.
- `docs/adr/ADR-0140-plugin-sdk-wasm-and-collaboration-api.md`(신규).

## 구현 요약

- loader는 package 상대 경로를 문서 URL 기준으로 풀고 scheme·host가 다르면 거부한 뒤 fetch → streaming instantiate합니다.
  bytes·`Response`·`WebAssembly.Module`도 받습니다. loader module은 import가 하나도 없어 Host RPC를 거칠 수 없습니다.
- 예제 module은 외부 toolchain 없이 Rust encoder가 결정적으로 만들고 drift test가 byte 비교합니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-plugin-host --test sdk_wasm` | 통과. JS→WASM `add` 중앙값 약 2\~3 ns/call(예산 250 ns), loader fetch 1건(package URL) |
| `cargo test -p stellar-plugin-host --test schema_drift` | drift 0(JS·`.d.ts`·WASM 포함) |
| `cargo test -p stellar-plugin-host --test chunked_reply` | 통과(생성 JS client로 바꾼 node smoke 포함) |
| `deno check sdk/plugin/tests/typecheck.ts` | 통과 |

## 차이(작업 지시와 다른 점)

- WebView가 아직 없어 benchmark는 node(V8)에서 쟀습니다. WKWebView(JavaScriptCore) 측정은 같은 script로 WebView 연결 뒤에 합니다.

## 남은 위험 / 한계

- node·deno가 없는 환경에서는 실행·형식 test가 건너뜁니다.
- package origin의 실제 scheme 이름과 scheme handler는 XXI.2에서 정합니다. loader는 scheme·host 비교만 합니다.
