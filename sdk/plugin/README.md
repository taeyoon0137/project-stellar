# Stellar 플러그인 SDK

플러그인 WebView에서 빌드 없이 실행하는 ES module과 TypeScript 선언입니다. 결정은
[ADR-0140](../../docs/adr/ADR-0140-plugin-sdk-wasm-and-collaboration-api.md), Host API와 package 규칙은
[ADR-0097](../../docs/adr/ADR-0097-plugin-host-core.md)입니다.

```plaintext
sdk/plugin/
├── stellar-host-api.js / .d.ts   Host RPC client(IDL에서 생성, 손으로 고치지 않음)
├── wasm.js / .d.ts               WASM loader
└── examples/
    └── compute.wasm              예제 계산 module(생성)
```

플러그인 package는 symlink를 둘 수 없으므로 SDK 파일을 package 안(예: `ui/sdk/`)에 복사해 씁니다.

## WASM loader

```js
import { instantiateWasm } from "./sdk/wasm.js";

const wasm = await instantiateWasm("../wasm/compute.wasm");
wasm.exports.add(2, 3); // 보통 JS 함수 호출. Host RPC를 거치지 않습니다.
```

- 문자열은 package 상대 경로이고 문서 URL(또는 `options.base`) 기준으로 풉니다. scheme·host가 다른 URL은
  `outside-package`로 거부합니다.
- `Response`, `ArrayBuffer`·TypedArray, `WebAssembly.Module`도 받습니다. `application/wasm` 응답은 streaming으로 만듭니다.
- loader는 Host client를 import하지 않습니다. 만든 뒤의 JS→WASM 호출에 Stellar Host가 끼지 않습니다.

## 예제 module `examples/compute.wasm`

| export | 형식 | 뜻 |
|---|---|---|
| `memory` | memory(1\~1024 page) | 선형 memory |
| `add` | `(i32, i32) -> i32` | 정수 덧셈 |
| `add_f32` | `(f32, f32) -> f32` | 값 하나 덧셈(비교용) |
| `reserve` | `(bytes) -> ptr` | batch buffer 자리 확보. 모자라면 memory를 키움. 실패 -1 |
| `sum_f32` | `(ptr, len) -> f32` | f32 `len`개 합 |
| `scale_f32` | `(ptr, len, k)` | f32 `len`개에 `k` 곱(제자리) |

## 검증

- `node sdk/plugin/tests/wasm-runtime.mjs sdk/plugin/examples/compute.wasm`: loader 동작과 benchmark(Rust test
  `crates/plugin-host/tests/sdk_wasm.rs`가 실행하고 예산과 비교).
- `deno check sdk/plugin/tests/typecheck.ts`: 선언과 사용 예 형식 검사.
