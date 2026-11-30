# 작업 보고서: XIX.9.5 tool 결과 종류를 Stellar 승인·lease 판정으로 정의

- WBS: XIX.9.5
- 작업명: tool 결과 종류를 Stellar 승인·lease 모델(XIX.3, XIX.4, 아키텍처 31.3\~31.5)의 판정으로 정의, 대기 요청은 응답이 없거나 세션이 끝나면 거부로 닫음
- 상태: 부분 완료 (`[~]`) — 2026-12-01 통합 판정: 이 행의 구현은 끝났지만 선행 XIX.9.4이 `[x]`가 아닙니다. 그 조건이 풀리면 `[x]`. 구현 보고 당시 기록: 완료 (`[x]`) — 선행 XIX.9.4는 이 lane에서 끝냈고 XIX.4.1은 `[x]`입니다.
- 선행: XIX.9.4, XIX.4.1
- 결정: [ADR-0139](../adr/ADR-0139-mcp-attached-backend-approval-wait-and-direct-edit-warning.md) 결정 5, ADR-0005 §3, ADR-0085

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, 로컬 검증).

## 변경 파일 목록

- `crates/agent-edit/src/verdict.rs`(신규): 판정 표 `Verdict`(결과 종류·code), 권한·연결·lease·적용 판정 대응 함수, golden test
- `crates/agent-edit/src/agent_history/mod.rs`: 제안 상태(`ProposalStatus`, 닫힌 제안의 판정), `close_proposal`, `expire_proposal`,
  `withdraw_edit`, batch 거부·적용 끝의 판정 기록
- `crates/agent-edit/src/lib.rs`: module 등록
- `crates/runtime/src/agent_wait.rs`(신규)·`agent_wait_tests.rs`(신규): 판정 신호, `APPROVAL_WAIT`, 대기 대상 상태·닫기, 사용자 lease 거부
- `crates/runtime/src/agent_frame.rs`: `BeginEdit`·`Propose`가 판정을 기다림(`wait_decision`), 대기 상한 설정, 응답 code
- `crates/runtime/src/agent_io.rs`: `Status`·`Expire` 요청, `Pending`·`Applied` 응답, 조회는 신호를 깨우지 않음
- `crates/runtime/src/agent_attached.rs`: 거부 사유를 판정 표 code로(`verdict_refusal`)
- `crates/runtime/src/agent_edit.rs`: 에이전트 job 끝 판정 신호, 겹침으로 버린 lease 요청을 세션에서 떼고 판정 기록, lease 판정 기록
- `crates/runtime/src/agent_observe.rs`: 외부 변경으로 세션을 끝내면 신호
- `crates/runtime/src/agent_frame_tests.rs`, `agent_bind_tests.rs`: 승인 대기 흐름에 맞춤(사용자 동작을 다른 스레드에서)
- `crates/runtime/src/lib.rs`: module 등록

## 결과 범주(판정 표)

결과는 `Verdict` 하나이고, 성공은 MCP 성공 결과의 `message`, 거부는 같은 결과 종류의 tool 실패(`isError`)입니다. 거부 사유 code는 이
표에서만 나옵니다. 입력 형식 오류·연결 실패·busy·내부 오류는 판정이 아니므로 기존 결과 종류(ADR-0085)를 그대로 씁니다.

| 판정 | 출처 | 결과 종류 | code |
|---|---|---|---|
| 첫 연결 승인 대기 | XIX.3.3 | not-trusted | `connection-pending` |
| 첫 연결 거부 | XIX.3.3 | not-trusted | `connection-denied` |
| 프로젝트 미신뢰 | XIX.3.2 | not-trusted | `project-not-trusted` |
| backend가 제공하지 않는 권한 | XIX.3.2 | out-of-scope | `permission-not-offered` |
| 권한 확인 필요 | XIX.3.4 | out-of-scope | `confirmation-required` |
| 권한 확인 거부 | XIX.3.4 | out-of-scope | `confirmation-denied` |
| lease 획득 | XIX.4.2 | ok | `lease-granted` |
| 사용자가 lease 거부 | XIX.4.2 | rejected | `lease-denied` |
| 다른 lease와 겹침 | XIX.4.6 | rejected | `lease-conflict` |
| lease 범위 밖 변경 | XIX.5.2 | out-of-scope | `out-of-lease` |
| 이미 진행 중인 편집 | XIX.4.5 | rejected | `edit-in-progress` |
| 진행 중인 편집 없음 | XIX.4.5 | not-found | `no-edit` |
| 제안 적용 | XIX.5.2 | ok | `applied` |
| 사용자가 제안 거부 | XIX.5.2 | rejected | `proposal-rejected` |
| command validator 거부 | XIX.5.2 | rejected | `command-rejected` |
| 외부 library 읽기 전용 | XIX.5.4 | rejected | `library-read-only` |
| 기준 revision이 창과 다름 | XIX.5.1 | stale | `stale-base` |
| 정상 완료 | XIX.6.2 | ok | `completed` |
| 대기 상한까지 사용자 응답 없음 | XIX.9.5 | rejected | `approval-expired` |
| 대기 중 세션 종료 | XIX.6.4 | rejected | `session-ended` |

종료 코드 대응은 결과 종류의 기존 표(XIX.9.9, `ResultKind::exit`)를 그대로 따릅니다.

## 대기와 상한

- **오래 걸리는 호출**(MCP 명세 2025-11-25 Basic "Timeouts"·"Cancellation"): `document.begin_agent_edit`은 lease 승인·거부까지,
  `document.propose_commands`는 제안의 적용·거부까지 기다립니다. 기다림은 상태 조회 요청(`Status`)과 프로세스 안 판정 신호로 합니다.
  에이전트 상태를 바꾼 job만 신호를 깨우고 조회 job은 깨우지 않으므로, 신호가 바뀔 때만 조회합니다(놓친 깨움 대비 재확인 1 s).
- **대기 상한 `APPROVAL_WAIT` = 25 s**: bridge의 호출 대기 상한 `CALL_DEADLINE`(30 s, ADR-0085)보다 짧아야 응답이 bridge에서
  버려지지 않습니다(서버는 상한을 넘긴 결과를 `timeout`으로 바꿈). 여유 5 s는 아래 실측 왕복보다 여섯 자리 이상 큽니다. MCP 명세는
  요청을 보낸 쪽이 시간 상한을 두라고 하므로 bridge가 최종 상한이고 앱 대기는 그보다 먼저 끝납니다.
- **실측**: 상태 조회 왕복(앞단 → I/O 접수 → document thread job → 응답) 평균 15.5 µs(debug), 5.4 µs(release), 200회
  (`status_round_trip_is_far_below_the_wait_margin`, `--nocapture`).
- **상한 초과**: 아직 대기 중인 요청만 거부로 닫습니다(lease 요청 해제·세션에서 뗌, 제안 삭제) → `approval-expired`. 상한 직전 승인은
  승인 판정입니다. 상한은 앞단이 frame을 받은 때부터 잽니다(첫 접수 job이 늦어도 bridge 호출 상한 안에 답하게).
- **상한에서 적용 중인 제안**: 사용자가 이미 승인해 batch를 나눠 적용하는 중인 제안은 닫지 않으므로, 거부로 답하지 않고 적용이 끝날
  때까지 최대 2 s(`APPLY_GRACE`, 여유 5 s 안) 더 기다려 `applied`(또는 batch 거부 판정)로 답합니다. 최대 제안 10 000 command도
  batch 20개, 수십 ms입니다.
- **gesture 뒤 다시 시도의 겹침**: gesture 때문에 기다리던 lease 요청을 다시 시도해 다른 lease와 겹치면, 사용자 승인 때 겹친
  경우와 같이 세션에서 떼고 `lease-conflict` 판정을 남깁니다.
- **세션 종료**: 기다리는 동안 세션이 끝나면 `session-ended`. 종료 절차(ADR-0100)가 lease 요청·제안·확인 요청을 모두 닫습니다.
- **클라이언트 취소**: bridge는 연결 하나에서 요청 하나만 처리하고 기다리는 동안 stdin을 읽지 않으므로 `notifications/cancelled`는
  응답 뒤에 읽히고 명세(끝난 요청의 취소는 무시 가능)대로 무시합니다. 응답은 대기 상한 안에 반드시 옵니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-agent-edit` | 50 passed, 1 ignored(release 측정) |
| `cargo test -p stellar-runtime --lib agent` | 57 passed |
| `cargo clippy -p stellar-runtime -p stellar-agent-edit -p stellar-mcp-core --all-targets` | 경고 0 |

| 검증 기준 | 결과 |
|---|---|
| 결과 종류 golden | `verdict_table_golden`: 20개 판정의 code·결과 종류 고정, code 왕복, protocol 오류 아님. `permission_decisions_map_one_to_one`: XIX.3 판정 7개가 판정 하나씩 |
| 대기 상한 초과 fixture에서 거부 | `unanswered_requests_are_closed_as_rejected_at_the_wait_limit`: 상한 200 ms에서 lease 요청·제안 모두 `rejected`/`approval-expired`, 상한 뒤 곧 응답, 닫은 뒤 lease 0·제안 0·세션의 진행 중 편집 0, 닫은 제안은 문서에 적용되지 않음 |
| 세션 종료 후 대기 요청 0 | `session_end_while_waiting_closes_everything_as_rejected`: 기다리는 동안 사용자 중지 → `session-ended`, 대기 제안 0·lease 0·확인 요청 0, 세션 비활성 |
| 사용자 판정 그대로 | `begin_and_propose_wait_for_the_user_decision`: 승인 → `lease-granted`·`applied`, 거부 → `proposal-rejected`·`lease-denied` |
| 상한에서 적용 중인 제안(검토 보완) | `approved_proposal_still_applying_at_the_limit_answers_applied`: 상한 300 ms 전에 첫 batch만 적용하고 상한 뒤 나머지를 적용하면 `applied`이고 문서는 마지막 batch 값 |
| gesture 뒤 겹침(검토 보완) | `gesture_retry_conflict_closes_the_request_as_lease_conflict`: 다시 시도가 겹침이면 상태 `lease-conflict`, 세션의 진행 중 편집 없음 |

## 차이(작업 지시와 다른 점)

- 권한 확인 요청(XIX.3.4, Apply·Git·Terminal)을 기다리는 attached tool은 아직 없습니다(link가 처리하는 tool이 편집 셋뿐). 그 요청이
  세션 종료 때 거부로 닫히는 것은 기존 종료 절차가 지킵니다.

## 남은 위험 / 한계

- 기다리는 동안 앱 앞단은 그 연결의 다음 frame을 읽지 않습니다. bridge가 그 사이 죽으면 대기 상한 뒤 응답 쓰기가 실패해 그때 연결
  종료 절차가 돌므로 대기 요청이 최대 25 s 더 남습니다.
- 승인 뒤 진행 중 사용자 조작 때문에 기다리는 lease(`WaitingForGesture`)도 상한에서 닫힙니다. 사용자는 다시 승인해야 합니다.
