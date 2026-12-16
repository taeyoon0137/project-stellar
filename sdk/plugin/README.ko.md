# Stellar 플러그인 SDK

[English](README.md "Read this guide in English") · **한국어**

플러그인 WebView에서 빌드 없이 실행하는 ES 모듈과 TypeScript 선언을 제공합니다. 자세한 내용은 [플러그인 SDK 설계(ADR-0140)](../../docs/adr/ADR-0140-plugin-sdk-wasm-and-collaboration-api.md "플러그인 SDK 설계(ADR-0140) 살펴보기")와 [호스트 API 및 패키지 규칙(ADR-0097)](../../docs/adr/ADR-0097-plugin-host-core.md "호스트 API 및 패키지 규칙(ADR-0097) 살펴보기")을 참고하세요.

```plaintext
sdk/plugin/
├── stellar-host-api.js / .d.ts   Host RPC client(IDL에서 생성, 손으로 고치지 않음)
├── wasm.js / .d.ts               WASM loader
├── memory.js / .d.ts             WebAssembly.Memory view helper
├── batch.js / .d.ts              batch buffer
├── collab.js / .d.ts             협업 session(semantic 변경·원격 적용·session 상태 event)
└── examples/
    ├── compute.wasm              예제 계산 module(생성)
    └── batch-sum.js / .d.ts      batch buffer 예제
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

## batch buffer

값(객체·속성)마다 JS↔WASM을 오가지 않습니다. 값 전체를 WASM memory buffer 하나에 한 번 복사하고, 계산 export를 한 번
부르고, 결과를 한 번에 읽습니다. WASM module은 `reserve(bytes) -> ptr` export를 둡니다.

```js
import { F32Batch } from "./sdk/batch.js";

const batch = new F32Batch(wasm);
const slot = batch.write(values);                 // Float32Array.set 한 번
wasm.exports.scale_f32(slot.ptr, slot.len, 2);    // 계산 한 번
const total = wasm.exports.sum_f32(slot.ptr, slot.len);
const scaled = batch.read(slot);                  // 한 번에 읽기
```

- `write`는 i32 주소 범위를 넘는 묶음을 `too-large`로, module이 자리를 못 주면 `reserve-failed`로 거부합니다.
- `view(slot)`은 복사 없는 view이고 다음 WASM 호출 뒤에는 낡을 수 있습니다. 오래 쓸 값은 `read`로 복사합니다.
- 예제: `examples/batch-sum.js`의 `scaleAndSum`. 피해야 할 형태는 `for` 안에서 `exports.add_f32(acc, v)`를 값마다 부르는 것입니다.

## 협업 확장점

협업 provider는 문서 snapshot, semantic diff, 검증된 command 적용, 선택·커서·viewport session 상태를 씁니다. Stellar 공식 협업
service는 없습니다. 원격 전달은 provider가 자기 service(`network` 권한)로 합니다.

| Host API | 권한 | 뜻 |
|---|---|---|
| `document.read_snapshot` | `document.read` | 문서·페이지·View 개요와 revision |
| `document.watch` | `document.read` | 지금 프로젝트를 semantic 기준점으로 잡음 |
| `document.changes` | `document.read` | 기준점 뒤 semantic diff(`stellar diff`와 같은 투영, 최대 500개)를 주고 기준점을 옮김 |
| `command.apply` | `document.apply` | `stellar apply`와 같은 적용. 기준점 revision에서 시작한 이 session의 적용은 기준점에 반영(echo 없음) |
| `session.state` | `document.read` | 현재 문서, 선택(최대 1,000개와 전체 수), 커서, viewport |
| event `document.changed` | `document.read` | revision이 바뀜. 내용은 `document.changes`로 가져옴 |
| event `session.changed` | `document.read` | session 상태가 바뀜. 100ms에 한 번 이하, 최신 값 |

event 메시지는 `{"stellar_rpc":1,"event":"<이름>","data":{…}}`이고 id가 없습니다. `client.on(event, handler)`는 해제 함수를
돌려줍니다.

```js
import { createHostClient } from "./sdk/stellar-host-api.js";
import { createCollaborationSession } from "./sdk/collab.js";

const client = createHostClient(globalThis.stellarHostTransport);
const session = createCollaborationSession(client, {
  onLocalChanges: (changes) => relay.send(toCommands(changes)), // provider가 원격에 보냄
  onSessionState: (state) => relay.presence(state),
});
await session.start();
relay.onMessage((message) => session.applyRemote(message.document, message.commands));
```

- `applyRemote`는 먼저 local 변경을 가져와(`onLocalChanges`) 기준점을 지금 revision에 맞춘 뒤 그 revision으로 적용합니다.
  `stale`이면 한 번 다시 시도합니다. pull과 적용은 하나씩 순서대로 실행합니다.
- `truncated`가 `true`면 변경이 500개를 넘은 것입니다. snapshot부터 다시 맞춥니다.
- `globalThis.stellarHostTransport`는 WebView 연결이 주입할 transport 이름입니다([WebView 통신 연결 · ADR-0140 결정 6](../../docs/adr/ADR-0140-plugin-sdk-wasm-and-collaboration-api.md#decision "WebView 통신 연결 · ADR-0140 결정 6 살펴보기")).

## 책임 경계: DOM은 JS, 계산은 WASM

실행 중 강제는 하지 않습니다. package를 읽는 권고 lint가 경계를 어긴 흔한 형태를 짚습니다.

```sh
cargo run -p stellar-plugin-host --bin stellar-plugin-lint -- examples/plugins/wasm-batch.stellar-plugin
```

| rule | 지적 | 고치는 법 |
|---|---|---|
| `wasm-dom-import` | WASM module이 DOM 이름의 JS 함수를 import | DOM 조작을 JS로 옮기고 WASM은 값만 돌려줌 |
| `wasm-call-in-loop` | 반복 본문에서 `.exports.<이름>(` 호출, 또는 `x = ….exports.<이름>`·`{ … } = ….exports`로 꺼낸 이름의 호출 | batch buffer로 한 번에 넘김 |
| `host-rpc-in-frame-loop` | `requestAnimationFrame` callback에서 Host client 호출 | frame loop 밖에서 batch로 묶음 |

출력은 한 줄에 JSON 하나이고 지적이 있으면 종료 code 1, package가 유효하지 않으면 2입니다. 주석·문자열은 보지 않습니다.
휴리스틱이므로 놓치거나 잘못 짚을 수 있습니다. 예제 `examples/plugins/wasm-batch.stellar-plugin`은 화면(`ui/main.js`)과
계산 연결(`ui/compute.js`)을 나눈 형태입니다.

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

- `node sdk/plugin/tests/wasm-runtime.mjs sdk/plugin/examples/compute.wasm`: loader, growth fixture, benchmark. Rust test
  `crates/plugin-host/tests/sdk_wasm.rs`가 실행하고 예산(JS→WASM 호출 250 ns, 100,000값 batch 5 ms)과 비교합니다.
- `deno check sdk/plugin/tests/typecheck.ts`: 선언과 사용 예 형식 검사.
