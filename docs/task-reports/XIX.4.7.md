# 작업 보고서: XIX.4.7 user interaction preview 중인 node는 gesture 종료 후에만 agent lease 획득

- WBS: XIX.4.7
- 작업명: user interaction preview 중인 node는 gesture 종료 후에만 agent lease 획득
- 상태: 부분 완료 (`[~]`) — 2026-11-24 partial-sweep: 창 gesture 표시와 대기 lease 재시도를 연결해 이 행의 남은 범위는 끝났습니다. 선행 XII.3.7이 `[~]`라 `[x]`로 올리지 않습니다(아래 "작업 (2026-11-24, partial-sweep)"). 이전 기록: 부분 완료 (`[~]`)
- 선행: XII.3.7, XIX.4.2
- 결정: [ADR-0093](../adr/ADR-0093-agent-permission-and-edit-lease.md)

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, 로컬 검증).

## 변경 파일 목록

- `crates/commands/src/lock/coordinator.rs` — `Gesture`, `begin_gesture`, `HeldGesture::end`, `Conflict::Gesture`.
- `crates/mcp-core/src/lease.rs` — `LeaseState::WaitingForGesture`, `AgentEditLeases::retry_waiting`.

## 구현 요약

- 사용자 조작 미리보기는 조정자에 gesture 항목으로 표시합니다. gesture 대상과 겹치는 lease 요청은 `Conflict::Gesture`이고, 요청 관리자는 승인된 요청을 대기로 두었다가 gesture가 끝난 뒤 `retry_waiting`에서 획득합니다.
- lease 안 node에서 gesture를 시작하는 것은 거부합니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-commands --locked` | 185 passed, 5 ignored(자식 프로세스 전용 1건 포함) |
| `cargo test -p stellar-mcp-core --locked` | 모든 test target 통과(lib 78 passed) |
| `cargo clippy -p stellar-commands -p stellar-mcp-core --all-targets --locked -- -D warnings` | 경고 0 |
| `cargo xtask validate-adr --base edfea9db` | 0 |
| `cargo xtask generate-ffi-header --check` | 0, drift 없음 |

| 검사 | 결과 |
|---|---|
| drag 중 lock 대기 fixture: drag 중 승인한 요청이 `WaitingForGesture`이고 잠그지 않으며, 종료 전 재시도는 계속 대기, 종료 뒤 재시도는 `Granted`(`approved_request_waits_for_gesture_end`) | 통과 |
| gesture와 같은 node·조상·root 요청은 대기, 겹치지 않는 subtree는 gesture 중에도 획득, lease 안 gesture 시작 거부(`lease_waits_for_gesture_end`) | 통과 |

## 차이(작업 지시와 다른 점)

- 선행 XII.3.7이 `[!]`이고, 앱 canvas gesture 경로(runtime)가 `begin_gesture`를 부르는 연결은 하지 않았습니다(소유 밖). 그래서 `[~]`입니다.

## 남은 위험 / 한계

- runtime canvas gesture 시작·종료에 `begin_gesture`·`end`와 `retry_waiting` 호출을 연결해야 합니다.

## 근거 커밋

- `286d8c4c`
- `52aa2c2a`

## 작업 (2026-11-24, partial-sweep): 창 gesture 표시와 대기 요청 재시도 연결

### 한 일

- 결정: [ADR-0146](../adr/ADR-0146-partial-rows-user-lease-judgement-and-text-engine-inputs.md) 결정 4.
- `crates/runtime/src/window_session.rs`: `begin_gesture(id, nodes)`가 조작 대상 subtree를 조정자에 gesture로 표시하고, lease 안
  node(또는 lease root의 조상)이면 `WindowSessionEditError::GestureBlocked`로 시작을 거부합니다. `end_gesture`가 표시를 풉니다.
  창 세션이 같은 조정자(XIX.4.5)를 쓰므로 다른 창·프로세스의 lease 요청도 이 표시를 봅니다.
- `crates/runtime/src/agent_edit.rs`: `AgentWindow::begin_gesture`, `AgentWindow::end_gesture`(표시를 푼 뒤 그 조작 때문에
  기다리던 lease 요청을 지금 문서로 `retry_waiting`). 셸 pointer down·up은 UI 재설계 때 이 두 함수를 부릅니다.

### 실행한 검증

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-runtime --lib lease_tests` | 3 passed |
| `cargo test -p stellar-commands --lib lock::coordinator` | 통과(`lease_waits_for_gesture_end` 포함) |

| 검사 | 결과 |
|---|---|
| drag 중인 node의 lease 승인은 `WaitingForGesture`이고 잠그지 않음, gesture 끝 뒤 재시도로 `Granted`, lease 안 node에서는 gesture 시작 거부(`a_lease_request_waits_for_the_users_gesture_and_is_granted_after_it_ends`) | 통과 |

### 남은 조건

- 이 행의 남은 범위(runtime gesture 시작·종료 연결과 재시도)는 끝났습니다. 선행 XII.3.7(interaction preview 앱 경로)이
  `[~]`라 계획 1.2 규칙 4에 따라 `[~]`이고, XII.3.7이 `[x]`가 되면 이 커밋을 근거로 `[x]`입니다.
- 이 보고서를 담은 `Task(XIX.4.7)` 커밋(브랜치 `lane/partial-sweep`)이 근거 커밋입니다.

## 수정 (2026-11-30, 에이전트 lease 교차 검토)

- 결정: [ADR-0146](../adr/ADR-0146-partial-rows-user-lease-judgement-and-text-engine-inputs.md) 개정 4·5.
- gesture는 프로젝트 조정자에 걸리므로 다른 창·다른 프로세스의 lease 요청도 기다리게 합니다. 그런데 `AgentWindow::end_gesture`는
  이 창의 요청만 다시 시도했고, `ProjectWindowSession::begin_gesture`가 진행 중 표시를 조용히 끝낼 때는 다시 시도하지 않아
  기다리던 요청이 25 s 상한에서 `approval-expired`로 닫힐 수 있었습니다. 이제 승인 대기 상태 조회(`AgentWindow::poll_pending`)와
  상한 닫기(`expire_pending`)가 gesture 대기 요청을 먼저 다시 시도합니다. 앞단이 1 s 안에 다시 조회하므로 조작이 어디서
  끝났든 상한 전에 획득합니다.
- 속성 패널 scrub이 사용자 조작을 표시합니다. preview를 여는 첫 단계에서 선택 node로 `begin_gesture`를 부르고, preview가 닫히면
  `AgentWindow::end_gesture`로 표시를 풀고 기다리던 요청을 다시 시도합니다. 캔버스 pointer 연결은 UI 재설계 때입니다.
- 선택이 활성 lease와 겹쳐 표시를 쓸 수 없으면(lease 안 node 또는 lease root의 조상, `GestureBlocked`) 표시 없이 진행하고
  확정 입력과 같은 history 판정이 정합니다(ADR-0146 개정 5). 처음 수정은 이때 scrub 시작을 거부해, 확정 입력으로는 바꿀 수
  있는 lease root 조상의 크기를 scrub으로는 바꿀 수 없었고 lease 안 node의 실패 코드도 확정 입력(`HistoryUnavailable`)과
  달랐습니다(`UnknownView`).

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-runtime --lib agent_wait` | 8 passed |
| `cargo test -p stellar-runtime --lib inspector` | 8 passed |

| 검사 | 결과 |
|---|---|
| 다른 창에서 끝난 gesture 때문에 기다리던 요청이 상한(4 s) 전에 `lease-granted`(`a_gesture_ending_in_another_window_grants_the_waiting_request_before_the_limit`) | 통과. 조회 다시 시도를 빼면 `approval-expired`로 실패 |
| 다음 `begin_gesture`가 앞 표시를 끝낸 뒤 상한 닫기가 거부 대신 승인(`a_gesture_replaced_by_the_next_one_does_not_expire_the_waiting_request`) | 통과. 다시 시도를 빼면 실패 |
| scrub 중 선택 node lease 승인은 `WaitingForGesture`, scrub 끝에서 표시가 풀리고 `lease-granted`(`a_scrub_marks_the_selection_as_a_user_gesture_until_it_ends`) | 통과. scrub 표시를 빼면 실패 |
| lease root 조상의 크기 scrub은 확정 입력처럼 반영되고, lease 안 node의 scrub은 확정 입력과 같은 `HistoryUnavailable`(`a_scrub_over_a_leased_subtree_is_judged_like_a_commit`) | 통과. 겹침에서 scrub 시작을 거부하던 처음 수정에서는 실패 |
