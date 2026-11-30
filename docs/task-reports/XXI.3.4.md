# 작업 보고서: XXI.3.4 DOM은 JS, 계산은 WASM이라는 책임 경계 lint와 예제

- WBS: XXI.3.4
- 작업명: DOM 조작은 JS, 계산은 WASM이라는 책임 경계 lint/example test 제공(강제 runtime restriction 없음)
- 상태: 부분 완료 (`[~]`) — 2026-12-01 통합 판정: 이 행의 구현은 끝났지만 선행 XXI.3.1이 `[x]`가 아닙니다. 그 조건이 풀리면 `[x]`. 구현 보고 당시 기록: 완료 (`[x]`)
- 선행: XXI.3.1
- 결정: [ADR-0140](../adr/ADR-0140-plugin-sdk-wasm-and-collaboration-api.md) 결정 1·5

## 필수 실행 환경

- `DEV-MAC` (Rust, node 26).

## 변경 파일 목록

- `crates/plugin-host/src/boundary_lint.rs`(신규) — `lint_package`, `lint_js`, rule `wasm-dom-import`·`wasm-malformed`·
  `wasm-call-in-loop`·`host-rpc-in-frame-loop`.
- `crates/plugin-host/src/lint_cli.rs`(신규), `crates/plugin-host/Cargo.toml` — `stellar-plugin-lint` 실행 파일.
- `crates/plugin-host/src/wasm.rs` — import section decoder(적대적 입력 상한).
- `crates/plugin-host/src/generated_files.rs` — 예제 package의 SDK 사본·WASM module 생성.
- `examples/plugins/wasm-batch.stellar-plugin/`(신규) — `plugin.yaml`, `ui/index.html`, `ui/main.js`(DOM), `ui/compute.js`(계산
  연결), `ui/sdk/*`·`wasm/compute.wasm`(생성).
- `crates/plugin-host/tests/boundary_lint.rs`, `tests/js/wasm_sample.mjs`(신규), `sdk/plugin/README.md`.

## 구현 요약

- WASM은 import section만 읽어 함수 import 이름(module·field를 단어로 나눈 것)에 DOM 단어가 있으면 지적합니다.
- JS는 주석·문자열·template·정규식 literal을 같은 길이 공백으로 지운 뒤 반복 본문(`for`·`while`·`do`, 배열 method
  callback)의 `.exports.<이름>(` 호출(`x = ….exports.<이름>`·`{ … } = ….exports`로 꺼낸 이름의 호출 포함)과 `requestAnimationFrame` callback 안 Host client method 호출(IDL method 표의 이름)을
  찾습니다. 실행 중 차단은 하지 않습니다.
- 예제 package는 SDK 사본을 품고(symlink 금지) package 검증과 lint를 지적 0으로 통과하며, 계산 경로가 node에서 돕니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-plugin-host --test boundary_lint` | 통과(예제 지적 0·exit 0, 위반 fixture 지적 3개 정확한 줄·exit 1, 유효하지 않은 package exit 2, 예제 계산 node 실행) |
| `cargo test -p stellar-plugin-host --lib boundary_lint wasm` | 통과(단어 분리, mask, 반복·frame 탐지, import decoder 잘린 입력) |
| `cargo run -p stellar-plugin-host --bin stellar-plugin-lint -- examples/plugins/wasm-batch.stellar-plugin` | 출력 없음, exit 0 |

## 차이(작업 지시와 다른 점)

- 없음. lint는 권고이며 강제하지 않습니다.

## 남은 위험 / 한계

- 휴리스틱 lint입니다. export를 대입 한 번(`x = ….exports.<이름>`, `{ … } = ….exports`)으로 꺼낸 이름은 잡지만, 함수 인자나
  다른 module을 거쳐 넘긴 export와 다른 이름의 Host client 래퍼는 놓칩니다. 같은 이름을 다른 값으로 가린(shadowing) 경우는
  잘못 짚을 수 있습니다.
- 예제 UI(`ui/main.js`)의 DOM 경로는 WebView가 없어 실행하지 않았습니다. 계산 경로만 node로 실행했습니다.
