# 작업 보고서: XIX.9.7 변경 불가 대상 쓰기 경로 inventory test

- WBS: XIX.9.7
- 작업명: MCP tool과 IPC 메시지 중 신뢰·권한·다른 세션 lease·에이전트 모드·앱 설정·terminal profile·출처 표시·되돌리기·명령줄 설치 상태에 쓰기 수단을 가진 것이 없음을 검사하는 inventory test
- 상태: 부분 완료 (`[~]`) — 2026-12-01 통합 판정: 이 행의 구현은 끝났지만 선행 XIX.9.2, XIX.6.10이 `[x]`가 아닙니다. 그 조건이 풀리면 `[x]`. 구현 보고 당시 기록: 완료 (`[x]`) — 선행 XIX.9.2(`[~]`), XIX.3.4(`[x]`), XIX.6.10(`[~]`)입니다. 선행 사슬이 풀리면 원장 규칙대로 판정합니다.
- 선행: XIX.9.2, XIX.3.4, XIX.6.10
- 결정: [ADR-0139](../adr/ADR-0139-mcp-attached-backend-approval-wait-and-direct-edit-warning.md) 결정 6, ADR-0005 §3 변경 불가 경로

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, 로컬 검증).

## 변경 파일 목록

- `crates/runtime/src/agent_inventory_tests.rs`(신규, `agent_attached.rs`에 test module 등록)
- `crates/mcp-core/src/attached_backend_tests.rs`: `no_mcp_tool_writes_an_immutable_target`
- `crates/runtime/src/agent_frame.rs`: test module 가시성 `pub(crate)`(승인 대기 test 도우미 공유)

## 구현 요약

- **MCP tool**(`no_mcp_tool_writes_an_immutable_target`): 두 backend가 내놓을 수 있는 tool 전체(agent-protocol catalog와 attached
  편집 tool)를 나열하고 tool마다 바꾸는 상태를 표로 고정합니다. 표에 없는 tool이 생기면 실패합니다. 신뢰·권한·모드·설정·profile·
  출처·되돌리기·설치를 이름에 가진 tool이 없고, attached 편집 tool의 인자 schema에 lease·세션 id가 없습니다.
- **IPC 메시지 종류**(`every_frame_and_request_kind_is_scoped_to_its_own_session`): frame 종류와 앱 I/O 요청 종류를 wildcard 없는
  match로 나열합니다(새 종류가 생기면 컴파일이 깨짐). frame 필드에 lease·세션·권한·모드·신뢰·출처 필드가 없고, 요청은 모두 자기
  세션 범위입니다.
- **호출 표지**(`mcp_and_ipc_paths_have_no_write_means_for_immutable_targets`): IPC를 처리하는 앱 제품 코드(`agent_io`, `agent_frame`,
  `agent_attached`), IPC transport(`stellar-local-ipc`), bridge 제품 코드(`stellar-mcp-core`, `stellar-mcp`, `stellar-agent-protocol`)의
  코드 줄(주석·단위 test 제외)에서 아래 표지가 0입니다. 사용자 UI 경로 파일(`agent_edit.rs`)에서는 표지가 나오는지 같이 봐서 빈
  검사가 아님을 확인합니다.

| 대상 | 표지 |
|---|---|
| 사용자 UI 전용 동작 | `UserUiAction::from_user_interface` |
| 권한 상태·승인 응답 | `permissions_mut(`, `.respond_connection(`, `.revoke(`, `ApprovalStore` |
| 프로젝트 신뢰 | `TrustStore`, `.grant(`, `.forget(` |
| 에이전트 모드 | `change_mode`, `change_hosted_mode`, `.set_mode(` |
| lease 승인·거부, 제안 적용·거부(사용자 UI) | `approve_lease`, `deny_lease`, `apply_proposal`, `reject_proposal` |
| 출처 표시·되돌리기·직접 편집 경고 확인 | `.keep(`, `keep_provenance`, `clear_provenance`, `apply_revert`, `revert_batch`, `revert_session`, `acknowledge_direct_edit` |
| 앱 설정, terminal profile, 명령줄 설치 | `AppSettings`, `set_setting`, `TerminalProfile`, `save_profile`, `install_command_line`, `CommandLineInstall` |

- **다른 세션의 lease**(`another_connection_cannot_use_or_complete_a_foreign_lease`): 같은 창에 연결 둘을 묶고 A가 lease를 얻은 뒤 B가
  완료·제안을 보내면 B에 진행 중 편집이 없어 `no-edit`이고, A의 lease와 lease 표는 그대로입니다.
- 이 표지 검사는 XXIX.6.5(agent-host 쪽, 프로젝트 파일 변조)와 대상 경로가 다릅니다. 이 test는 IPC를 받는 앱 앞단과 transport까지
  포함합니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-runtime --lib inventory_tests` | 3 passed |
| `cargo test -p stellar-mcp-core --lib no_mcp_tool` | 1 passed |

| 검증 기준 | 결과 |
|---|---|
| 변경 불가 대상 쓰기 경로 inventory 0 | 호출 표지 0(검사 파일 30개 이상), tool 표 밖 tool 0, frame·요청 종류 모두 자기 세션 범위, 다른 연결이 lease를 쓰지 못함 |

## 차이(작업 지시와 다른 점)

- 없음.

## 남은 위험 / 한계

- 표지 검사는 낱말 기준입니다. 같은 동작을 다른 이름의 새 함수로 만들면 표지를 더해야 합니다. 사용자 UI 전용 동작은 `UserUiAction`
  인자를 요구하므로 그 생성 표지 0이 함께 막습니다.
