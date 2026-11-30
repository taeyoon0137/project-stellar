# 작업 보고서: XIX.4.3 잠긴 subtree의 편집을 user command validator가 거부(조회·선택 허용)

- WBS: XIX.4.3
- 작업명: 잠긴 subtree의 편집을 user command validator가 거부(조회·선택 허용)
- 상태: 완료 (`[x]`) — 2026-11-24 partial-sweep: 앱 창 history와 `stellar apply`가 같은 판정으로 lease 안 사용자 편집을 거부합니다(아래 "작업 (2026-11-24, partial-sweep)"). 이전 기록: 부분 완료 (`[~]`)
- 선행: XIX.4.2, Phase VII
- 결정: [ADR-0093](../adr/ADR-0093-agent-permission-and-edit-lease.md)

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, 로컬 검증).

## 변경 파일 목록

- `crates/commands/src/lock/lease.rs` — `LeaseTable::judge`, `execute_leased`, `Actor::of`.
- `crates/commands/src/lock/lease_tests.rs` — operation matrix.

## 구현 요약

- 판정 함수는 `LeaseTable::judge` 하나이고 transaction 결과 `ChangeSet`(바뀐·추가·삭제 node, 속성 경로)을 봅니다. command 종류별 대상 계산은 없습니다.
- 사용자 출처 transaction은 바뀐 node가 적용 전 또는 후에 lease 안이면 거부합니다. 부모·순서가 바뀐 node가 lease root의 진조상이면(상위 이동) 거부하고, 상위 삭제는 lease root 자체가 삭제 집합에 있어 거부됩니다.
- `execute_leased`는 같은 실행 경로(`execute_transaction`)로 적용한 뒤 판정하고, 거부하면 역 transaction으로 되돌리고 revision을 실행 전 값으로 돌립니다. lease가 없는 문서의 사용자 편집은 판정 없이 실행합니다.
- 조회·선택은 command가 아니라 lease와 무관합니다. 기존 D8 잠금(`locked` 필드)과 lease는 별개입니다.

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
| operation matrix: root·자손 속성, 표시, 잠금 토글, 자식 추가(root·자손), 자손·root 삭제, 안팎 이동, root 이동, 상위 삭제·이동·순서 변경은 거부, 상위 이름·상위의 다른 자식 추가·밖 node 편집은 허용(`user_operation_matrix_on_leased_subtree`, 18 case) | 통과 |
| 거부 뒤 문서 레코드와 revision이 실행 전과 같음(같은 test의 공통 확인) | 통과 |
| 조회·선택 허용, D8과 분리(`reading_and_selection_are_not_blocked`) | 통과 |
| 시스템 출처는 거부하지 않고 겹친 lease를 알림(`system_origin_is_not_judged_but_reports_touched_leases`) | 통과 |

## 차이(작업 지시와 다른 점)

- 앱 runtime의 사용자 편집 경로와 `stellar apply`(ops)는 아직 `execute_leased`를 부르지 않습니다. 둘 다 이 lane 소유 밖입니다. 그래서 상태는 `[~]`입니다.

## 남은 위험 / 한계

- runtime의 사용자 command 경로와 ops::apply 쓰기 경로를 `execute_leased` + 조정자 lease 목록으로 바꿔야 실제 편집이 막힙니다(ADR-0093 Consequences).

## 근거 커밋

- `537dbbd7`

## 작업 (2026-11-24, partial-sweep): 앱 창 사용자 편집 경로의 lease 판정

### 한 일

- 결정: [ADR-0146](../adr/ADR-0146-partial-rows-user-lease-judgement-and-text-engine-inputs.md) 결정 1·2.
- `crates/commands/src/lock/lease.rs`: 판정 주체를 호출자가 정하는 `execute_leased_as`. `execute_leased`는 이 함수를 출처
  주체로 부릅니다(판정 경로 하나).
- `crates/history/src/{history,entry,window}.rs`: `History`가 lease 목록(`set_leases`)을 갖고, 기록(`record_document`,
  `record_grouped`)·preview(`update_preview`)·Undo·Redo가 `execute_leased_as`로 실행합니다. 사용자 출처와 Undo·Redo
  재생은 사용자로 판정하고, 에이전트 출처는 자기 lease로 판정하는 `stellar_history::agent` 경로가 맡습니다. 거부는
  `HistoryError::Lease`이고 문서·revision·history가 그대로입니다. 거부된 Undo 항목은 stack에 남습니다.
- `crates/runtime/src/window_session.rs`: `refresh_leases`가 기록·Undo·Redo 앞에서 조정자의 lease를 읽어 history에
  넣습니다. 조정자를 읽지 못하면 `WindowSessionEditError::Leases`로 거부합니다(fail closed). OS 사용자 데이터 위치를 모르면
  조정자가 없으므로 빈 목록입니다. `crates/runtime/src/app/inspector.rs`: 속성 연속 조작(scrub) 시작도 같은 판정을 거칩니다.
- `stellar apply` 경로는 XIX.4.5 보고서의 같은 날 절입니다.

### 실행한 검증

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-history` | lib 57 passed |
| `cargo test -p stellar-commands --lib` | 268 passed, 6 ignored |
| `cargo test -p stellar-runtime --lib`(샌드박스 해제, 기본 잠금 디렉터리 사용) | 478 passed 뒤 실패 1건(`HOME` 없는 자식 프로세스 fixture)을 고친 뒤 `window_session` 51 passed |
| `cargo clippy -p stellar-commands -p stellar-history -p stellar-ops -p stellar-agent-edit -p stellar-runtime --all-targets --locked -- -D warnings` | 경고 0 |

| 검사 | 결과 |
|---|---|
| history의 기록·grouping·preview·Undo가 lease 안이면 거부되고 문서·revision·항목 수가 그대로, lease 밖은 허용, 풀린 뒤 같은 Undo 성공(`record_preview_and_undo_inside_a_lease_are_rejected_without_effect`) | 통과 |
| 에이전트 출처 항목의 Undo도 사용자로 판정해 lease 안이면 거부(`agent_origin_entries_are_undone_as_the_user`) | 통과 |
| 같은 프로젝트의 두 앱 창에서 lease 안 사용자 편집·Undo 거부, lease 밖 허용, 푼 뒤 허용(`every_window_of_the_project_rejects_user_edits_inside_another_processs_lease`) | 통과 |
| 같은 창의 에이전트가 승인받은 lease 안 사용자 편집 거부(`stellar_apply_and_the_app_window_see_the_same_lease`) | 통과 |
| operation matrix(`user_operation_matrix_on_leased_subtree`, 기존 18 case) | 통과 |

### 남은 조건

- 행 범위(사용자 command validator 거부, 조회·선택 허용)와 검증 열(operation matrix)을 앱 창·CLI 경로까지 채웠습니다. 셸 UI가
  거부를 어떻게 보이는지는 UI 재설계 때 정합니다.
- 이 보고서를 담은 `Task(XIX.4.3)` 커밋(브랜치 `lane/partial-sweep`)이 근거 커밋입니다.

## 수정 (2026-11-30, 에이전트 lease 교차 검토)

- 결정: [ADR-0146](../adr/ADR-0146-partial-rows-user-lease-judgement-and-text-engine-inputs.md) 개정 2·3.
- 판정용 읽기(`refresh_leases`)는 조정 디렉터리가 없으면 만들지 않고 빈 목록으로 판정합니다(`stellar apply`와 같은 규칙).
  이전에는 모든 사용자 편집이 처음 한 번 디렉터리를 만들고, 만들거나 읽지 못하면 편집을 거부했습니다. 디렉터리가 있는데
  읽지 못하면 이전처럼 거부합니다.
- stale 두 선택지의 "이 창 버전으로 저장"이 판정 없이 최신 디스크 문서 전체를 덮던 경로를 막았습니다. 쓰기 전에 최신 디스크
  문서에서 이 창 문서로 가는 차이를 같은 `execute_leased_as`로 사용자 편집으로 판정하고, lease 안이면
  `StaleResolveError::Leased`로 거부합니다.

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-runtime --lib lease_tests` | 5 passed |

| 검사 | 결과 |
|---|---|
| 사용자 편집·Undo·Redo는 조정 디렉터리를 만들지 않고, 조작 표시는 만들며, 디렉터리의 손상 항목은 편집 거부(`user_edits_read_leases_without_creating_the_coordination_directory`) | 통과. 읽기가 디렉터리를 만들게 되돌리면 실패 |
| 다른 창 자동 저장의 lease 안 에이전트 변경을 이 창 버전으로 덮지 않고, lease가 끝나면 같은 선택이 씀(`use_current_window_does_not_write_over_a_leased_agent_change_saved_by_another_window`) | 통과. 판정을 빼면 실패 |
