# 작업 보고서: XIX.9.4 attached backend

- WBS: XIX.9.4
- 작업명: attached backend(endpoint 실시간 검증으로 backend 선택, WindowSessionId 결합, 모든 쓰기를 앱의 lease·승인·DocumentThread 경로로)
- 상태: 부분 완료 (`[~]`) — 2026-12-01 통합 판정: 이 행의 구현은 끝났지만 선행 XIX.9.3, XIX.5.4이 `[x]`가 아닙니다. 그 조건이 풀리면 `[x]`. 구현 보고 당시 기록: 완료 (`[x]`, 엔진 범위) — lane `mcp-attached`(ADR-0139 결정 4)가 backend 선택 matrix, MCP 서버 루프 연결, 다중 창 fixture를 끝냈습니다(아래 "추가 작업"). 선행 XIX.9.3은 `[~]`(선행 사슬 대기)입니다. 이전 기록: 부분 완료 (`[~]`) — 앱 연결의 frame 왕복(bridge 쪽 frame 쓰기, 앱 쪽 연결 감시가 앞단으로 넘김)만 했습니다.
- 선행: XIX.9.3, XIX.1.7, XIX.1.8, XIX.5.4, XII.2.1
- 결정: [ADR-0139](../adr/ADR-0139-mcp-attached-backend-approval-wait-and-direct-edit-warning.md) 결정 4, [ADR-0132](../adr/ADR-0132-agent-lease-judgement-cost-bridge-link-and-fail-closed-observation.md) 결정 2·3, [ADR-0124](../adr/ADR-0124-agent-runtime-host-link-frames-and-observation.md) 결정 3

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, 로컬 검증). 셸 UI와 FFI는 범위가 아닙니다(2026-11-23 엔진 우선 방향).

## 변경 파일 목록

- `crates/mcp-core/src/attached.rs`·`attached_tests.rs`(신규), `crates/mcp-core/src/lib.rs`(등록)
- `crates/local-ipc/src/session.rs`: `FrameService`, `ConnectionMonitor::serve`, `CloseCause::of_frame_error`
- `crates/runtime/src/agent_frame.rs`·`agent_frame_tests.rs`: `FrameConnection`, `ConnectionBinding`

## 구현 요약

- "모든 쓰기를 앱의 lease·승인·DocumentThread 경로로": bridge의 편집 tool(`document.begin_agent_edit`, `document.propose_commands`)과 완료는 `AttachedLink`가 frame으로만 앱에 보냅니다. bridge는 lease·transaction id를 만들지 않고, 앱 앞단이 host trait 상한 판정 뒤 I/O 스레드(`AgentIo::submit`)로 document thread에 넣습니다. 첫 연결 승인 전 요청은 앱이 거부합니다.
- "결합 단위는 WindowSessionId": 앱 쪽 연결 하나는 `ConnectionBinding`의 창 하나에 묶입니다(외부 클라이언트: 고른 창, 앱 시작 세션: 시작한 창).
- 자세한 결정과 검증은 `docs/task-reports/XXIX.3.4.md` "추가 작업 2"에 있습니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-mcp-core --lib attached` | 통과 |
| `cargo test -p stellar-local-ipc --lib session` | 통과 |
| `cargo test -p stellar-runtime --lib agent_frame` | 통과 |

| 검증 기준 | 결과 |
|---|---|
| backend 선택 matrix(앱 없음, 검증 실패, 검증 성공) fixture | 하지 않음(서버 루프·진입점 연결 전) |
| 다중 창에서 결합 창 외 history 변화 0 | 하지 않음 |

## 차이(작업 지시와 다른 점)

- 행 전체(backend 선택, MCP 서버 루프 연결, 다중 창 fixture)가 아니라 attached 쓰기 경로의 앱 연결 frame 왕복만 했습니다. 서버 루프·진입점은 이 작업 소유 밖입니다.

## 남은 위험 / 한계

- MCP 서버 루프(`server`)·진입점(`entry`)이 attached 모드에서 `AttachedLink::call_tool`을 쓰고, bridge 앱 연결 감시(`attach::watch_app_connection`)를 link의 응답 읽기로 바꾸는 일이 남았습니다.
- endpoint 실시간 검증으로 backend를 고르는 일(앱 없으면 headless 등)은 하지 않았습니다.
- 앱 listener 연결 event를 `ConnectionMonitor::serve`에 잇는 앱 수명 코드와 창 선택 화면은 UI 재설계 뒤입니다.

## 추가 작업: backend 선택, 서버 루프 연결, 다중 창 결합 (lane `mcp-attached`, ADR-0139 결정 4)

위 "남은 위험" 가운데 서버 루프·진입점 연결, 연결 감시 교체, backend 선택을 이 작업이 했습니다.

### 변경 파일

- `crates/mcp-core/src/attached_backend.rs`(신규)·`attached_backend_tests.rs`(신규): `AttachedBackend`(tools/list·tools/call),
  `ATTACHED_INSTRUCTIONS`, 선택 표 `select_with`·`route`, 선택 matrix test
- `crates/mcp-core/src/attached.rs`: `COMPLETE_AGENT_EDIT` tool 정의와 처리, `attached_tools`, `LinkTransport`(stream·연결 감시
  transport), `AttachedLink::watched`(앱 연결을 읽는 스레드, 앱이 닫으면 세션 종료), `LinkError::TimedOut`
- `crates/mcp-core/src/server.rs`(소유 밖, 최소 연결): `Server::attached`, attached일 때 `tools/list`·`tools/call` 분기,
  capabilities·instructions
- `crates/mcp-core/src/entry.rs`(소유 밖, 최소 연결): `--project <절대 경로> [--instance <id>]` 선택 실행, `--attach`가 attached
  서버를 시작(전에는 handshake 뒤 ping만)
- `crates/mcp-core/src/lib.rs`: module 등록
- `crates/runtime/src/agent_bind_tests.rs`(신규, `agent_frame.rs`에 test module 등록)

### 구현 요약

- **backend 선택**: registry 목록을 그대로 믿지 않고 고른 endpoint에 지금 연결해 앱 측과 같은 기준으로 인증·handshake합니다
  (`attach`). 성공하면 attached, 앱 없음·검증 실패는 앱에 byte를 보내지 않고 headless 읽기, 앱이 여러 개인데 instance가 없으면
  64, 앱이 시작한 bridge(결합 token)는 fallback 없이 실패 종료입니다. 세션 시작 때 한 번 고르고 서버를 그 backend로 만듭니다.
- **서버 루프**: attached 서버의 `tools/list`는 편집 tool 셋(`document.begin_agent_edit`, `document.propose_commands`,
  `document.complete_agent_edit`)이고 resource는 없습니다(앱이 내용을 내보내지 않으므로 XIX.2.5 판정 유지). `tools/call`은
  `AttachedLink::call_tool`로 앱에 보내 앱 판정을 그대로 결과로 냅니다. 호출량 상한·응답 상한·호출 대기 상한은 headless와 같은
  서버 공용 경로를 탑니다.
- **연결 감시**: 전에는 `attach::watch_app_connection`이 handshake 뒤 data를 받으면 세션을 끝냈습니다. 이제 `AttachedLink::watched`의
  스레드가 응답 frame을 link에 넘기고, 앱이 닫으면 69, 응답이 아닌 frame은 76, 읽기 오류는 74로 끝냅니다(같은 표).
- **결합 단위**: 연결 하나는 `ConnectionBinding`의 창 하나와 편집 세션 하나에 묶입니다(기존). 다른 창의 history·문서에 닿는
  경로가 없습니다.

### 검증

| 명령 / test | 결과 |
|---|---|
| `cargo test -p stellar-mcp-core --lib attached` | 11 passed |
| `backend_selection_matrix_follows_live_endpoint_validation` | 앱 없음 → headless(`NoApp`), 검증 실패(bridge 기준을 만족하지 않는 앱) → headless(`ValidationFailed`)이고 앱이 받은 handshake 0, 검증 성공 → attached. 결합 token이 있으면 fallback 없이 77 |
| `ambiguous_apps_are_not_chosen_arbitrarily` | 앱 둘, instance 없음 → 64. instance 지정 → attached |
| `attached_server_lists_edit_tools_and_forwards_calls_to_the_app` | attached 서버 initialize capabilities `tools`만, tools/list 편집 tool 셋, 앱 거부는 같은 결과 종류의 `isError` 결과, 읽기 tool은 unknown-tool, resources/list는 -32601 |
| `watched_link_ends_the_session_when_the_app_closes_and_times_out_fail_closed` | 앱이 닫으면 `LinkEnd::Closed`(69) 한 번, 응답 대기 상한을 넘으면 `timeout` 뒤 link 사용 안 함 |
| `cargo test -p stellar-runtime --lib agent_frame::bind_tests` | 다중 창: 창 A에 묶은 연결로 대상 선언→승인→제안→승인→완료 뒤 A history +1, 창 B의 history 항목 수·문서 revision·node 이름 변화 0, B에 세션 0 |
| `cargo test -p stellar-mcp` | 모든 test target 통과(소스 파일 변경 API 금지 inventory 포함) |
| `stellar-mcp --project rel`, `stellar-mcp --project /nonexistent/x` 수동 실행 | 64, 77. stdout 0 |

### 남은 위험 / 한계(추가 작업 뒤)

- 앱 listener 연결 event를 `ConnectionMonitor::serve`에 잇는 앱 수명 코드와 첫 연결 승인 화면의 창 선택은 UI 재설계 뒤입니다.
  그래서 실제 앱 프로세스와 bridge 프로세스를 함께 띄운 왕복은 test하지 못했고, 양쪽 끝(bridge 서버와 가짜 앱, 앞단과 실제
  document thread)을 따로 검증했습니다.
- `--project` 실행은 앱 연결을 먼저 시도하므로 프로젝트 경로 형식 오류도 연결 시도 뒤에 보고합니다.
- `attach::watch_app_connection`(소유 밖)은 제품 경로에서 더 쓰지 않습니다. 지우는 일은 그 파일 소유 작업에 남깁니다.
