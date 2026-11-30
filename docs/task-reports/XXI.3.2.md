# 작업 보고서: XXI.3.2 TypedArray·WebAssembly.Memory view helper와 memory growth 뒤 view 갱신

- WBS: XXI.3.2
- 작업명: TypedArray와 WebAssembly.Memory view helper를 제공하고 memory growth 후 view 갱신 API 문서화
- 상태: 부분 완료 (`[~]`) — 2026-12-01 통합 판정: 이 행의 구현은 끝났지만 선행 XXI.3.1이 `[x]`가 아닙니다. 그 조건이 풀리면 `[x]`. 구현 보고 당시 기록: 완료 (`[x]`)
- 선행: XXI.3.1
- 결정: [ADR-0140](../adr/ADR-0140-plugin-sdk-wasm-and-collaboration-api.md) 결정 3

## 필수 실행 환경

- `DEV-MAC` (Rust, node 26, deno 2.9).

## 변경 파일 목록

- `sdk/plugin/memory.js`, `sdk/plugin/memory.d.ts`(신규) — `MemoryViews`(`u8`·`i32`·`u32`·`f32`·`f64`·`dataView`·`refresh`·
  `isCurrent`·`grow`·`generation`).
- `sdk/plugin/README.md` — memory growth와 view 갱신 규칙 문서.
- `sdk/plugin/tests/wasm-runtime.mjs`, `sdk/plugin/tests/typecheck.ts`, `crates/plugin-host/tests/sdk_wasm.rs` — growth fixture.

## 구현 요약

- view는 lazy하게 만들고 접근할 때마다 `memory.buffer` identity를 비교해 바뀌었으면 모두 새로 만듭니다.
- growth fixture: 예제 module의 `reserve(8 MiB)`가 WASM 안에서 memory를 키운 뒤 이전 `Float32Array`는 길이 0(낡음)이고,
  `views.f32()`는 새 buffer 전체 길이 view를 주며, 새 view로 쓴 값을 WASM `sum_f32`가 읽습니다. JS 쪽 `grow`는 바로
  갱신하고, 바뀌지 않으면 다시 만들지 않습니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-plugin-host --test sdk_wasm` | 통과(growth: 낡은 view 길이 0, generation 3, 130 page) |
| `deno check sdk/plugin/tests/typecheck.ts` | 통과 |

## 차이(작업 지시와 다른 점)

- 없음.

## 남은 위험 / 한계

- 측정은 node(V8)입니다. JavaScriptCore도 같은 ECMAScript detach 규칙을 따르지만 WebView 연결 뒤 같은 script로 다시 확인합니다.
- view를 오래 들고 있는 코드는 helper로도 막을 수 없습니다. README 규칙과 `isCurrent`로 안내합니다.
