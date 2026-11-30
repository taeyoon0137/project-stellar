# 작업 보고서: XXI.6.3 검증용 예제 협업 플러그인(공식 service 없음)

- WBS: XXI.6.3
- 작업명: sample collaboration plugin은 검증용으로만 작성하고 Stellar 공식 service는 제공하지 않음
- 상태: 부분 완료 (`[~]`) — 2026-12-01 통합 판정: 이 행의 구현은 끝났지만 선행 XXI.6.1이 `[x]`가 아닙니다. 그 조건이 풀리면 `[x]`. 구현 보고 당시 기록: 완료 (`[x]`)
- 선행: XXI.6.1, XXI.6.2
- 결정: [ADR-0140](../adr/ADR-0140-plugin-sdk-wasm-and-collaboration-api.md) 결정 7

## 필수 실행 환경

- `DEV-MAC` (Rust, node 26, deno 2.9).

## 변경 파일 목록

- `examples/plugins/collab-sample.stellar-plugin/`(신규) — `plugin.yaml`(권한 `document.read`·`document.apply`·`file`),
  `ui/index.html`, `ui/main.js`(WebView 시작점, BroadcastChannel relay), `ui/view.js`(DOM), `ui/provider.js`(DOM 없는 provider,
  `// @ts-check`), `ui/types.d.ts`, `ui/sdk/*`(생성 사본).
- `examples/plugins/README.md`(신규).
- `crates/plugin-host/src/generated_files.rs` — 예제 package SDK 사본 생성.
- `crates/plugin-host/tests/collab_two_instance.rs`, `tests/js/collab_instance.mjs`(신규).

## 구현 요약

- provider는 SDK `createCollaborationSession`으로 local 변경을 받아 semantic-diff 공통 key(`VISIBLE`·`LOCKED`·
  `DISPLAY_NAME`)의 `set-property`를 command로 바꿔 relay로 보내고, 받은 command를 `applyRemote`로 적용합니다. 나머지 변경은
  `unsupported`로 셉니다(예제 범위, 엔진 API 아님). session 상태는 presence 메시지로 보냅니다.
- 협업 metadata(peer, revision, 보냄·적용·바꾸지 못함 수)는 `file.write`로 `plugins/com.example.collab-sample/session.json`에만
  씁니다. Stellar 공식 service는 없고 relay는 interface입니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-plugin-host --test collab_two_instance` | 통과. two-instance smoke: A 편집 → B 적용(visible·이름), 두 사본 semantic diff 0, B 알림 뒤 재전송 0(echo 없음), B 편집 → A 적용, A 선택 → B presence, `plugins/` 밖 파일의 플러그인 흔적 0, namespace 파일 `session.json` 하나, `plugins/` 삭제 뒤 프로젝트 열림·semantic diff 0. `deno check ui/provider.js` 통과 |
| `cargo test -p stellar-plugin-host --test boundary_lint` | 통과(두 예제 package 검증·lint 지적 0) |

## 차이(작업 지시와 다른 점)

- WebView가 없어 두 instance는 node에서 package의 provider·SDK 사본을 실행하고 test가 relay를 이어 줍니다. `ui/main.js`·
  `ui/view.js`(DOM)는 실행하지 않았습니다.

## 남은 위험 / 한계

- diff→command 표는 공통 key 셋뿐이라 CSS 속성·구조 변경은 동기화하지 않습니다(`unsupported`로 셈).
- 동시 편집 충돌 해결(같은 속성을 양쪽이 동시에 바꿈)은 예제 범위가 아닙니다. `stale`이면 한 번 다시 시도할 뿐입니다.
