# 작업 보고서: XXI.3.3 per-node JS↔WASM 호출 대신 batch buffer API 예제

- WBS: XXI.3.3
- 작업명: per-node JS↔WASM 호출 대신 batch buffer API 예제를 SDK에 포함
- 상태: 부분 완료 (`[~]`) — 2026-12-01 통합 판정: 이 행의 구현은 끝났지만 선행 XXI.3.2이 `[x]`가 아닙니다. 그 조건이 풀리면 `[x]`. 구현 보고 당시 기록: 완료 (`[x]`)
- 선행: XXI.3.2
- 결정: [ADR-0140](../adr/ADR-0140-plugin-sdk-wasm-and-collaboration-api.md) 결정 4

## 필수 실행 환경

- `DEV-MAC` (Rust, node 26, deno 2.9).

## 변경 파일 목록

- `sdk/plugin/batch.js`, `sdk/plugin/batch.d.ts`(신규) — `F32Batch`(`write`·`view`·`read`), `BatchError`, `MAX_F32_VALUES`.
- `sdk/plugin/examples/batch-sum.js`, `sdk/plugin/examples/batch-sum.d.ts`(신규) — `scaleAndSum` 예제.
- `sdk/plugin/README.md` — batch buffer 사용법과 피해야 할 형태.
- `sdk/plugin/tests/wasm-runtime.mjs`, `sdk/plugin/tests/typecheck.ts`, `crates/plugin-host/tests/sdk_wasm.rs` — 100,000값 benchmark.

## 구현 요약

- WASM export `reserve(bytes)`로 자리를 얻고(모자라면 module이 memory를 키움) `Float32Array.set` 한 번으로 쓰고, 계산 export를
  한 번씩 부르고, 결과를 한 번에 읽습니다. reserve 뒤에 view를 받아 growth 뒤 낡은 view를 쓰지 않습니다.
- i32 주소 범위를 넘는 묶음은 `too-large`, module이 자리를 못 주면 `reserve-failed`입니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-plugin-host --test sdk_wasm` | 통과. 100,000값 batch 중앙값 약 0.13\~0.14 ms(예산 5 ms), 비교용 값마다 호출 약 0.25 ms |
| `deno check sdk/plugin/tests/typecheck.ts` | 통과 |

## 차이(작업 지시와 다른 점)

- 계획서는 "기준"을 정하지 않아 ADR-0140 결정 4에 예산(100,000값 5 ms, 21회 중앙값)을 정했습니다.

## 남은 위험 / 한계

- 측정은 node(V8)입니다. WKWebView(JavaScriptCore)는 WebView 연결 뒤 같은 script로 잽니다.
- 예제 module은 buffer 하나를 고정 주소에 둡니다. 여러 slot을 동시에 쓰는 allocator는 플러그인 module의 몫입니다.
