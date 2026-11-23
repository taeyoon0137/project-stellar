# Stellar 플러그인 SDK

플러그인 WebView에서 빌드 없이 실행하는 ES module과 TypeScript 선언입니다. 결정은
[ADR-0140](../../docs/adr/ADR-0140-plugin-sdk-wasm-and-collaboration-api.md), Host API와 package 규칙은
[ADR-0097](../../docs/adr/ADR-0097-plugin-host-core.md)입니다.

```plaintext
sdk/plugin/
├── stellar-host-api.js / .d.ts   Host RPC client(IDL에서 생성, 손으로 고치지 않음)
├── wasm.js / .d.ts               WASM loader
├── memory.js / .d.ts             WebAssembly.Memory view helper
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

## memory view와 growth

`memory.grow`(JS에서든 WASM 안에서든)는 이전 `ArrayBuffer`를 detach합니다. 그 위에 만든 TypedArray는 길이 0이 되고, 읽으면
`undefined`, 쓰면 조용히 무시됩니다. `MemoryViews`는 접근할 때마다 `memory.buffer`가 바뀌었는지 보고 바뀌면 view를 모두 새로
만듭니다.

```js
import { MemoryViews } from "./sdk/memory.js";

const views = new MemoryViews(wasm.memory);
const ptr = wasm.exports.reserve(bytes); // 안에서 memory가 커질 수 있습니다.
views.f32().set(values, ptr >>> 2);      // WASM 호출 뒤에는 view를 다시 받습니다.
```

| API | 뜻 |
|---|---|
| `u8()` `i32()` `u32()` `f32()` `f64()` `dataView()` | 현재 memory 전체 view. 바뀌었으면 새로 만든 뒤 돌려줍니다 |
| `refresh()` | buffer가 바뀌었으면 view를 새로 만들고 `true` |
| `isCurrent(view)` | view가 지금 buffer 위에 있는지. `false`면 낡은 view |
| `grow(pages)` | JS 쪽에서 memory를 키우고 바로 갱신. 이전 page 수 |
| `generation` | view를 새로 만든 횟수(처음 1) |

규칙:

- WASM export를 부른 뒤에는 view를 다시 받습니다. view를 변수·객체 field에 오래 들고 있지 않습니다.
- 들고 있어야 하면 쓰기 전에 `isCurrent(view)`를 확인합니다.
- view 위치는 byte 주소를 원소 크기로 나눠 씁니다(f32는 `ptr >>> 2`).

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
