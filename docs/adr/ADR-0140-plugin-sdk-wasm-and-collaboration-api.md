# ADR-0140: 플러그인 SDK를 빌드 없는 JS module로 두고 JS↔WASM 직접 경로와 협업 Host API를 더함

## Status

Accepted (2026-11-24). 엔진 우선 방향(2026-11-23, UI는 나중에 다시 설계)에 따라 `plugin-sdk` lane이 정했습니다.

- 기술 아키텍처 §33.2(JS와 WASM은 같은 WebView에서 직접 호출, 배치·TypedArray·DOM은 JS)와 §33.4(협업 확장점)를 구현
  수준에서 구체화합니다. 계획서 XXI.3.1\~XXI.3.4, XXI.6.1, XXI.6.3을 다룹니다.
- ADR-0097 결정 1의 생성 TypeScript client(`crates/plugin-host/bindings/stellar-host-api.ts`)를 SDK의 JavaScript client와
  TypeScript 선언으로 바꿉니다(결정 1). ADR-0097의 나머지 결정은 그대로입니다.
- 보호 경로 `schemas/plugin-host-api.idl.json`(원본 IDL)에 `number` 형식, `events` 절, method 셋을 더합니다(결정 6).
- WKWebView·WebView2 생성, scheme handler, bridge 주입, 셸 FFI, Swift UI는 이 ADR 범위가 아닙니다(XXI.2).

## Context

- 플러그인 UI는 WebView의 HTML·JS이고 무거운 계산은 Rust→WASM입니다. 일반 JS→WASM 호출에 Host IPC가 끼면 안 되고,
  객체마다 JS↔WASM을 오가는 호출과 memory growth 뒤 낡은 TypedArray가 흔한 병목·버그입니다(§33.2).
- 지금은 WebView가 없습니다. SDK는 WebView에서 그대로 돌 코드여야 하지만 검증은 Rust test가 띄우는 JS 실행 환경(node,
  형식은 deno)으로 합니다. 저장소에는 npm 의존성·WASM toolchain이 없습니다.
- 플러그인 package 안 symlink는 전면 금지입니다(ADR-0097 결정 3). 그래서 package는 SDK 파일을 사본으로 품어야 합니다.
- 협업 플러그인은 문서 snapshot, semantic diff, 검증된 command 적용, 선택·커서·viewport session 상태를 써야 합니다(§33.4).
  같은 값을 다른 경로로 계산하면 결과가 갈라지므로 diff는 `stellar diff`와 같은 ops 함수로, 적용은 `command.apply`
  (= `stellar apply`)로 합니다.
- 고빈도 pointer 이벤트는 Host RPC를 지나지 않습니다(§33.3, ADR-0097 결정 7).

## Decision

1. **SDK 배치와 형식.** SDK는 `sdk/plugin/`의 ES module JavaScript 파일과 같은 이름의 TypeScript 선언(`.d.ts`)입니다.
   WebView가 빌드 없이 실행하고, TypeScript 사용자는 선언으로 형식을 얻습니다. 각 JS 파일 첫 줄의
   `/* @ts-self-types="./<이름>.d.ts" */`가 선언을 가리킵니다.
   - Host client(`stellar-host-api.js`·`.d.ts`)는 `stellar-plugin-bindgen`이 IDL에서 생성합니다. 손으로 쓰는 SDK 파일은
     `wasm.js`(loader), `memory.js`(memory view), `batch.js`(batch buffer), `collab.js`(협업 session)입니다.
   - 예제 WASM module(`sdk/plugin/examples/compute.wasm`)은 `crates/plugin-host/src/sdk_sample.rs`가 작은 encoder
     (`wasm.rs`)로 만든 bytes입니다. 외부 toolchain 없이 결정적입니다.
   - 예제 플러그인 package(`examples/plugins/*.stellar-plugin`)는 SDK 파일 사본을 `ui/sdk/`에 둡니다. 사본도 bindgen이
     쓰고 drift test가 byte 단위로 비교합니다(원본 하나, 사본은 생성물).
   - 검증: `deno check`가 선언과 사용 예·예제 provider를 형식 검사하고, node가 실행 test를 돌립니다. 둘 다 없으면 해당 test는
     건너뜁니다(기존 TypeScript client smoke와 같은 정책).
2. **WASM loader(XXI.3.1).** `instantiateWasm(source, options)`는 package 상대 경로 문자열·URL·`Response`·bytes·
   `WebAssembly.Module`을 받아 같은 JS 실행 환경에서 바로 instantiate합니다. `application/wasm`이면 streaming
   instantiate를 씁니다.
   - 상대 경로는 문서 URL(또는 `options.base`) 기준으로 풀고, 결과 URL의 scheme·host가 base와 다르면 `outside-package`로
     거부합니다. 경로 문법·파일 존재는 WebView scheme handler가 Host 쪽 `PackagePath`·package 파일 목록으로 다시 봅니다
     (JS에 경로 규칙 사본을 두지 않음).
   - loader module은 아무것도 import하지 않습니다. 그래서 Host client·Host RPC를 거칠 수 없습니다(test가 source를 검사).
   - 예산: JS→WASM `add` 직접 호출 1회 중앙값 250ns 이하(1,000,000회 × 5). node(V8) 측정은 수 ns입니다. JavaScriptCore
     측정은 WebView 연결 때 같은 script로 합니다.
3. **memory view(XXI.3.2).** `MemoryViews`는 `WebAssembly.Memory` 하나의 `Uint8Array`·`Int32Array`·`Uint32Array`·
   `Float32Array`·`Float64Array`·`DataView`를 lazy하게 만들고, 접근할 때마다 `memory.buffer`가 바뀌었는지(identity) 보고 바뀌면
   모두 새로 만듭니다(`generation` 증가). memory growth는 이전 `ArrayBuffer`를 detach하므로 이전 view는 길이 0이 됩니다.
   - 규칙: WASM 호출(내부에서 grow할 수 있음) 뒤에는 view를 다시 받습니다(`views.f32()`). view를 오래 들고 있지 않습니다.
     `views.isCurrent(view)`로 낡았는지 확인할 수 있습니다. JS 쪽 grow는 `views.grow(pages)`로 해 바로 갱신합니다.
4. **batch buffer(XXI.3.3).** `F32Batch`는 WASM export `reserve(bytes) -> ptr`(모자라면 module이 memory를 키움, 실패 -1)로
   자리를 얻고 값 전체를 `Float32Array.set` 한 번으로 복사한 뒤, 계산 export를 한 번 부르고 결과를 한 번에 읽습니다.
   값마다 export를 부르지 않습니다. 예제는 `sdk/plugin/examples/batch-sum.js`입니다.
   - 예산: 100,000개 f32 쓰기 + `scale_f32` + `sum_f32` + 읽기의 중앙값 5ms 이하(21회). 값마다 부르는 경로는 비교용으로만
     측정해 기록합니다.
5. **책임 경계 lint(XXI.3.4).** DOM 조작은 JS, 계산은 WASM입니다. 실행 중 강제(runtime restriction)는 하지 않고, package를
   읽는 권고 lint `stellar-plugin-lint <package>`(`crates/plugin-host/src/boundary_lint.rs`)를 둡니다. 결과는 JSON 줄이고 지적이
   있으면 종료 code 1입니다.
   - `wasm-dom-import`: manifest의 WASM module이 이름(module·field를 단어로 나눈 것)에 DOM 단어(`document`, `window`, `dom`,
     `element`, `html`, `queryselector` 등)가 든 함수를 import합니다. WASM이 DOM을 부르는 경로입니다.
   - `wasm-call-in-loop`: package JS의 반복(`for`·`while`·`do`, `.forEach`·`.map`·`.reduce` 등의 callback) 본문에서
     `.exports.<이름>(` 호출이 있습니다. `x = ….exports.<이름>`이나 `{ a, b: c } = ….exports`로 지역 이름에 꺼낸 export를
     반복에서 부르는 것도 같습니다. 값마다 JS↔WASM을 오가는 호출이며 batch buffer로 바꿉니다.
   - `host-rpc-in-frame-loop`: `requestAnimationFrame` callback 안에서 Host client method 호출(`.<namespace>.<method>(`,
     이름은 생성 IDL method 표)이 있습니다. frame마다 Host RPC를 부르는 경로입니다.
   - `wasm-malformed`: manifest WASM module의 import section을 읽을 수 없습니다.
   - 실행 파일 종료 code는 지적 없음 0, 지적 있음 1, package 검증 실패·사용법 오류 2입니다.
   - 주석·문자열·template·정규식 literal은 지우고 봅니다. 휴리스틱이므로 놓치거나 잘못 짚을 수 있고, 그래서 권고입니다.
6. **협업 Host API(XXI.6.1).** IDL에 다음을 더합니다. 모두 기존 권한 `document.read`·`document.apply`에 묶습니다(새 권한 없음).
   - IDL 형식 `number`(유한 JSON 숫자)와 `events` 절(이름, 권한, payload record, `min_interval_ms`, 설명). event 이름도
     고빈도 namespace(`pointer` 등)를 쓸 수 없습니다.
   - `document.watch`: 지금 프로젝트를 semantic 기준점으로 잡습니다. `document.changes`: 기준점에서 지금까지의 semantic diff
     (`DiffEntry`, 최대 500개, 넘으면 `truncated`)를 돌려주고 기준점을 지금으로 옮깁니다. 기준점이 없으면 `not-watching`.
     투영은 `stellar diff`(`ops::compare`)와 같은 프로젝트 범위 조립(`ProjectSnapshot::document_model` →
     `DocumentSource::of_model`, `component_source::project_library`, `diff::project_snapshot_of`, `diff::diff_snapshots`)입니다.
   - 같은 session의 `command.apply` 쓰기가 기준점 revision에서 시작해 성공하면 기준점을 적용 뒤로 옮깁니다. 그래서 플러그인이
     적용한 원격 변경이 다시 local 변경으로 돌아오지 않습니다(echo 없음). 그 사이 다른 writer가 끼면 옮기지 않습니다.
     `truncated`이면 플러그인은 snapshot부터 다시 맞춥니다.
   - `session.state`: 앱 편집 session의 현재 문서, 선택(최대 1,000개와 전체 수), 커서(View 좌표), viewport(View, 사각형, zoom),
     `sequence`. 값은 앱이 `SharedSessionState`에 씁니다(지금은 test가 씀).
   - event `document.changed {revision}`과 `session.changed <SessionState>`. 메시지는
     `{"stellar_rpc":1,"event":"<이름>","data":{…}}`(id 없음)입니다. 앱이 `HostSession::notify_document_changed`·
     `notify_session_changed`를 부르면, 권한이 있을 때만, event마다 `min_interval_ms`(100ms)에 한 번 보냅니다. 그 사이 알림은
     합치고(최신 값 하나) `flush_events`가 기한이 된 것을 보냅니다. 그래서 커서 이동이 아무리 잦아도 플러그인에는 초당 10번
     이하로 갑니다. pointer 이벤트 자체는 Host RPC를 지나지 않습니다.
   - JS client는 `client.on(event, handler)`(해제 함수를 돌려줌)를 냅니다. SDK `collab.js`의
     `createCollaborationSession`은 watch·event 구독·변경 pull 직렬화·원격 command 적용(먼저 local 변경을 pull해 기준점을
     맞춘 뒤 그 revision으로 `command.apply`, `stale`이면 한 번 다시 시도)을 묶습니다.
   - WebView 연결(XXI.2)은 `globalThis.stellarHostTransport`에 `HostTransport`를 주입합니다. 예제 UI가 이 이름을 씁니다.
7. **예제 협업 플러그인(XXI.6.3).** `examples/plugins/collab-sample.stellar-plugin`은 검증용입니다. Stellar 공식 협업 service는
   없습니다. 원격 전달은 `relay`(send·onMessage) interface로 받으며, 실제 provider는 자기 service를 `network` 권한으로 씁니다.
     예제 WebView 시작점은 같은 origin `BroadcastChannel` relay를 씁니다. 협업 logic(`ui/provider.js`)은 DOM 없이 두고
     `// @ts-check`로 SDK 선언에 맞춰 `deno check`합니다.
   - 원격 변경은 command로 보냅니다. 예제의 diff→command 표는 semantic-diff 공통 key(`VISIBLE` 0xe001 → `set-visible`,
     `LOCKED` 0xe002 → `set-locked`, `DISPLAY_NAME` 0xe003 → `rename`)만 다루고 나머지는 `unsupported`로 셉니다. 이 표는
     예제 범위이며 엔진 API가 아닙니다.
   - 협업 metadata(peer, 마지막 동기 revision, 적용 수)는 `file.*`로 `plugins/<plugin-id>/`에만 둡니다(ADR-0097 결정 10).
   - two-instance smoke: 같은 프로젝트의 두 사본에서 각각 예제를 node로 실행하고 test가 relay를 이어 줍니다. 한쪽 편집이 다른
     쪽에 적용되고, 두 사본의 semantic diff(`ops::compare::semantic_diff_projects`)가 비고, echo가 없고, presence가 전달되고,
     `plugins/` 밖에 플러그인 data가 0이고, `plugins/`를 지워도 프로젝트가 열리는지 봅니다.

## Alternatives

- **SDK를 TypeScript 원본으로 두고 빌드.** 저장소에 TypeScript 컴파일러·bundler 의존이 생기고 WebView 실행 파일이 생성물이
  됩니다. 빌드 없는 JS와 선언 파일을 택했습니다.
- **예제 package가 SDK를 symlink로 참조.** package symlink 전면 금지(ADR-0097 결정 3)와 충돌해 기각했습니다.
- **WASM을 wat2wasm·Rust wasm target으로 빌드.** 저장소 toolchain에 없고 결과가 도구 버전에 따라 달라집니다. 예제 module은
  작아서 encoder로 충분합니다.
- **JS→WASM 경계 강제(실행 중 차단).** 계획서가 강제하지 않기로 했고(XXI.3.4), WebView JS를 Host가 가로챌 수단도 없습니다.
- **session 상태를 method 폴링만으로 제공.** 커서·선택은 바뀔 때 알아야 하므로 event를 두되 합치기로 빈도를 묶었습니다.
- **semantic diff를 Host가 command로 바꿔 줌.** 모든 변경 종류의 역변환은 새 엔진 기능이라 이 범위가 아닙니다. 예제는 공통
  key 셋만 바꿉니다.
- **새 권한 `session.read`.** manifest 권한 enum(보호 schema)을 바꿔야 하고, session 상태는 문서 읽기와 같은 민감도라
  `document.read`에 묶었습니다.

## Consequences

- 플러그인 작성자는 SDK 폴더를 package에 복사해 빌드 없이 씁니다. TypeScript 사용자는 같은 파일의 선언을 씁니다.
- Host client 생성 위치가 바뀌어 ADR-0097의 TypeScript 파일 경로는 더 쓰지 않습니다.
- 협업 플러그인이 diff·적용·session 상태를 CLI·MCP와 같은 ops 경로로 얻습니다.
- 예제 diff→command 표는 공통 key 셋뿐이라 범용 동기화 provider는 아닙니다.

## Compatibility

- IDL은 형식·event·method를 더하기만 합니다. `host_api_version`은 1 그대로이고 기존 method는 바뀌지 않습니다.
- RPC envelope에 event 메시지(`event`, `data`, id 없음)가 생깁니다. 기존 client는 id가 없는 메시지를 무시합니다.
- 파일 포맷·FFI·manifest schema는 바뀌지 않습니다.

## Performance

- JS→WASM 호출 250ns 이하, 100,000값 batch 5ms 이하가 예산입니다(결정 2·4).
- session event는 event마다 100ms에 한 번 이하입니다. `document.changes`는 기준점과 지금 프로젝트를 투영하므로 비용이
  `stellar diff`와 같고, revision이 같으면 투영하지 않습니다.

## Security

- loader는 package origin 밖 URL을 거부합니다. 경로 규칙 집행은 Host scheme handler(ADR-0097)입니다.
- 새 method·event는 기존 권한 검사(dispatcher 한 곳)와 event 송신 직전 검사를 지납니다. 철회한 권한의 event는 보내지 않습니다.
- lint는 권고이며 보안 경계가 아닙니다. 보안 경계는 WebView 격리와 Host 권한입니다.

## Migration

- 생성 TypeScript client를 쓰던 test는 SDK JavaScript client로 바꿉니다. 외부 사용자는 아직 없습니다.
