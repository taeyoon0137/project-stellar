# 작업 보고서: XIX.4.5 같은 project의 모든 창·프로세스가 ProjectLockCoordinator로 lease 공유, 다른 worktree는 별도 identity

- WBS: XIX.4.5
- 작업명: 같은 project의 모든 창·프로세스가 ProjectLockCoordinator로 lease 공유, 다른 worktree는 별도 identity
- 상태: 완료 (`[x]`) — 2026-11-24 partial-sweep: 앱 창과 `stellar apply`가 같은 조정자를 열어 lease를 공유합니다(아래 "작업 (2026-11-24, partial-sweep)"). 이전 기록: 부분 완료 (`[~]`)
- 선행: IV.2.3, XII.2.4
- 결정: [ADR-0093](../adr/ADR-0093-agent-permission-and-edit-lease.md)

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, 로컬 검증).

## 변경 파일 목록

- `crates/commands/src/lock/coordinator.rs`(신규) — `ProjectLockCoordinator`, `HeldLease`, `LEASE_DIR`, 항목 파일 형식.
- `crates/commands/src/lock/coordinator_tests.rs`(신규) — 창·프로세스·stale·key test.
- `crates/mcp-core/src/lease.rs` — `open_project_coordinator`(저장 잠금과 같은 identity key).
- `crates/ops/src/lib.rs` — `stellar_commands` 재수출을 상시 공개(ADR-0093 결정 12).

## 구현 요약

- 위치는 `<저장 잠금 디렉터리>/agent-leases/<identity key>/`이고 key는 `stellar_ops::lock::lock_key`(project id ‖ canonical target)입니다. symlink로 연 같은 프로젝트는 같은 공간, 다른 worktree는 다른 공간입니다.
- lease 하나 = 파일 하나이고 쥔 쪽이 `flock(2)` 배타 잠금을 유지합니다. 조회는 잠기지 않은 항목(쥔 프로세스 종료, 비정상 종료 포함)을 지웁니다. 조회·획득·해제는 `coordinator.lock` 안에서만 합니다.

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
| multi-window fixture: 같은 프로세스의 두 조정자가 lease를 공유하고 겹침·중복 id 거부, 해제 뒤 획득(`windows_of_one_process_share_leases`) | 통과 |
| multi-process fixture: 자식 프로세스(같은 test binary)가 쥔 lease를 부모가 보고 겹침 거부, 정상 해제와 비정상 종료(`exit(3)`, 소멸자 없음) 뒤 모두 lease가 사라짐(`other_process_lease_is_shared_and_freed_when_it_exits`) | 통과 |
| 다른 worktree는 별도 identity, symlink 경로는 같은 identity(`worktrees_are_separate_project_identities`, `different_project_keys_do_not_share`) | 통과 |
| 잠금 없이 남은 항목은 조회 때 지움(`stale_entry_from_ended_owner_is_removed`) | 통과 |

## 차이(작업 지시와 다른 점)

- 선행 XII.2.4가 `[x]`가 아니어서 계획 1.2 규칙 4에 따라 `[~]`입니다. 앱 창(runtime)이 이 조정자를 여는 연결은 하지 않았습니다(소유 밖, UI 재설계 대상).
- `crates/ops/src/lib.rs`의 재수출 한 줄은 소유 밖 파일이지만, mcp-core 제품 빌드가 commands 타입을 쓰려면 필요해 바꿨습니다(ADR-0093 결정 12).

## 남은 위험 / 한계

- runtime 창과 `stellar apply`가 이 조정자를 열어 lease 목록을 읽도록 연결해야 합니다.

## 근거 커밋

- `286d8c4c`
- `52aa2c2a`
- `94ba5be7`

## 작업 (2026-11-24, partial-sweep): 앱 창·`stellar apply`가 조정자를 엽니다

### 한 일

- 결정: [ADR-0146](../adr/ADR-0146-partial-rows-user-lease-judgement-and-text-engine-inputs.md) 결정 2·3.
- `crates/ops/src/lock.rs`: 조정자 위치 `lease_location`(`<저장 잠금 디렉터리>/agent-leases`, 저장 잠금과 같은 identity
  key)과 `lease_coordinator`, 조정자 오류를 저장 잠금 오류로 옮기는 `coordinator_error`. 앱 창·에이전트 편집
  (`crates/agent-edit/src/lease.rs` `open_project_coordinator`)·`ops::apply`가 모두 이 위치를 씁니다.
- `crates/commands/src/lock/coordinator.rs`: `LeaseWatch`. 마지막 목록이 비어 있고 조정 디렉터리 수정 시각이 같으면 다시
  읽지 않습니다. 항목 생성·삭제가 모두 coordinator 잠금 안이라 같은 잠금 안에서 읽은 수정 시각으로 판정합니다.
- `crates/ops/src/apply.rs`: dry-run·쓰기 모두 조정자의 lease 목록으로 `execute_leased` 판정을 합니다. 거부는
  `ApplyError::Rejected`(처음 lease 안을 바꾼 입력 위치)이고 파일을 쓰지 않습니다. 조정 디렉터리가 없으면 만들지 않고 빈
  목록입니다.
- 앱 창(runtime)의 연결은 XIX.4.3 보고서의 같은 날 절입니다(창 세션이 같은 위치의 조정자를 `LeaseWatch`로 읽음).

### 실행한 검증

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-commands --lib lock::` | 22 passed, 1 ignored(자식 프로세스 전용) |
| `cargo test -p stellar-ops --lib apply::` | 43 passed |
| `cargo test -p stellar-runtime --lib lease_tests` | 3 passed |

| 검사 | 결과 |
|---|---|
| 관찰기가 다른 창이 잡고 푼 lease를 다음 조회에서 봄(`lease_watch_sees_new_and_released_leases_from_another_handle`) | 통과 |
| 다른 프로세스와 같은 경로로 잡은 lease 안의 `stellar apply` 편집이 dry-run·쓰기 모두 거부, 파일 그대로, 푼 뒤 같은 편집 성공(`an_agent_lease_held_by_another_process_rejects_the_edit_inside_it`) | 통과 |
| 같은 프로젝트의 두 앱 창이 같은 lease로 사용자 편집을 거부(`every_window_of_the_project_rejects_user_edits_inside_another_processs_lease`) | 통과 |
| 앱 창이 승인한 에이전트 lease를 `stellar apply`가 같은 조정자에서 읽어 거부(`stellar_apply_and_the_app_window_see_the_same_lease`) | 통과 |
| 다른 worktree는 다른 key(`different_project_keys_do_not_share`, 기존) | 통과 |

### 남은 조건

- 행 범위의 구현과 검증 열(multi-window/process fixture)은 이 절로 끝났습니다. 선행 XII.2.4는 `[x]`입니다.
- 이 보고서를 담은 `Task(XIX.4.5)` 커밋(브랜치 `lane/partial-sweep`)이 근거 커밋입니다.

## 수정 (2026-11-30, 에이전트 lease 교차 검토)

- 결정: [ADR-0146](../adr/ADR-0146-partial-rows-user-lease-judgement-and-text-engine-inputs.md) 개정 1.
- 조정자 위치 설정이 창 session(`ProjectWindowSession::lock_dir`)과 에이전트 편집 상태(`WindowAgentEdit::with_lock_dir`) 두
  곳이었습니다. 창 session만 다른 디렉터리로 열면 에이전트가 OS 기본 위치에 lease를 잡아 같은 창의 사용자 편집이 그 lease를
  보지 못했습니다. `WindowAgentEdit`의 설정을 없애고 에이전트 lease 요청이 창 session의 잠금 디렉터리에서 조정자를 엽니다.
  시험은 창을 `load_with_lock_dir`(앱 runtime이 연 창은 시험 전용 `set_lock_dir`)로 열어 한 위치를 씁니다.

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-runtime --lib` | 517 passed, 9 ignored |

| 검사 | 결과 |
|---|---|
| 같은 창의 에이전트 lease를 창 사용자 편집과 `stellar apply`가 같은 조정자에서 봄(`stellar_apply_and_the_app_window_see_the_same_lease`, 창만 잠금 디렉터리를 정함) | 통과. 에이전트가 OS 기본 위치를 쓰게 되돌리면 실패 |
