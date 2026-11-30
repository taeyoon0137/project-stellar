# 작업 보고서: XXI.6.1 snapshot·semantic diff·command apply·session 상태 event를 플러그인 SDK에 노출

- WBS: XXI.6.1
- 작업명: document snapshot, semantic diff, command apply, session selection/cursor/viewport event API를 plugin SDK에 노출
- 상태: 부분 완료 (`[~]`) — 2026-12-01 통합 판정: 이 행의 구현은 끝났지만 선행 XXI.4.6이 `[x]`가 아닙니다. 그 조건이 풀리면 `[x]`. 구현 보고 당시 기록: 완료 (`[x]`)
- 선행: XXI.4.6(`[~]`: 플러그인 command는 `stellar apply`와 같은 경로. 앱 Undo 연결은 앱 attached 경로 때)
- 결정: [ADR-0140](../adr/ADR-0140-plugin-sdk-wasm-and-collaboration-api.md) 결정 6

## 필수 실행 환경

- `DEV-MAC` (Rust, node 26, deno 2.9).

## 변경 파일 목록

- `schemas/plugin-host-api.idl.json`(보호 경로, ADR-0140) — `number` 형식, record 6개(`DocumentWatch`, `DocumentChanges`,
  `CursorState`, `ViewportState`, `SessionState`, `DocumentChangedEvent`), method `document.watch`·`document.changes`·
  `session.state`, `events` 절(`document.changed`, `session.changed`).
- `crates/plugin-host/src/idl.rs` — `events` 해석·검사(고빈도 namespace 금지, payload record, 간격), `TypeRef::Number`.
- `crates/plugin-host/src/bindgen.rs`, `src/generated/host_api.rs`(생성) — Rust `Event` 표, JS `EVENTS`·`client.on`,
  `.d.ts` `EventMap`.
- `crates/plugin-host/src/host.rs` — semantic 기준점(`watch`·`changes`, 자기 적용 뒤 기준점 이동), `session.state`,
  `HostConfig.session`.
- `crates/plugin-host/src/session_state.rs`(신규) — `SharedSessionState`, `EditSessionState`, 선택 1,000개 상한, 유한성 검사.
- `crates/plugin-host/src/session.rs` — event 송신(권한 확인, event별 100ms 간격, 합치기, 철회 시 보류 버림),
  `notify_document_changed`·`notify_session_changed`·`flush_events`·`next_event_due`.
- `sdk/plugin/collab.js`, `sdk/plugin/collab.d.ts`(신규) — `createCollaborationSession`.
- `sdk/plugin/stellar-host-api.js`·`.d.ts`(생성), `sdk/plugin/README.md`, `sdk/plugin/tests/typecheck.ts`.
- `crates/plugin-host/tests/collab_api.rs`, `tests/js/collab_session.mjs`(신규), `tests/host_api.rs`, `tests/rpc_session.rs`,
  `tests/support/mod.rs`.

## 구현 요약

- semantic diff는 `stellar diff`와 같은 프로젝트 범위 조립(`document_model` → `DocumentSource::of_model`,
  `component_source::project_library`, `diff::project_snapshot_of`, `diff::diff_snapshots`)이고, 결과 항목 표기는
  `command.apply`의 `DiffEntry`와 같은 함수입니다. revision이 같으면 투영하지 않습니다.
- 같은 session의 `command.apply` 쓰기가 기준점 revision에서 시작해 성공하면 기준점을 적용 뒤로 옮겨 echo가 없습니다.
- session 상태는 앱이 쓰고(`SharedSessionState`) method와 event가 같은 `to_json`으로 읽습니다. 좌표 숫자 표기는 속성 값
  floats와 같은 함수입니다.
- event는 권한이 있을 때만, event마다 100ms에 한 번 보내고 그 사이는 최신 값 하나로 합칩니다. pointer 이벤트 자체는 Host
  RPC를 지나지 않습니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-plugin-host --test collab_api` | 통과(사람 편집 diff = `stellar apply` dry-run diff, 자기 적용 echo 0, stale, 권한 거부, event 합치기·간격·철회·닫힘, 선택 상한·유한성, node SDK 흐름) |
| `cargo test -p stellar-plugin-host --test host_api --test permission_matrix --test schema_drift` | 통과(새 method 결과가 IDL과 같음, namespace별 권한 하나, drift 0) |
| `deno check sdk/plugin/tests/typecheck.ts` | 통과(최소 협업 provider 형식 검사: "sample provider compile") |

## 차이(작업 지시와 다른 점)

- session 상태 값의 공급자는 앱입니다. 앱 UI가 없어 지금은 test가 `SharedSessionState`에 씁니다.
- 새 권한을 만들지 않고 session 상태를 `document.read`에 묶었습니다(ADR-0140 Alternatives).

## 남은 위험 / 한계

- `document.changes`는 기준점과 지금 프로젝트를 투영하므로 큰 프로젝트에서 비용이 `stellar diff`와 같습니다.
- 변경이 500개를 넘으면 `truncated`이고 플러그인은 snapshot부터 다시 맞춰야 합니다.
- 적용과 기준점 이동 사이에 다른 writer가 끼면 기준점을 옮기지 않아 그 적용이 local 변경으로 다시 보일 수 있습니다.
