# 작업 보고서: XIX.5.4 승인된 command의 일반 경로 적용

- WBS: XIX.5.4
- 작업명: 승인된 command는 일반 DocumentThread queue, Binding/Layout/Scene invalidation, autosave 경로로 적용
- 상태: 부분 완료 (`[~]`) — 2026-12-01 통합 판정: 이 행의 구현은 끝났지만 선행 XIX.5.3이 `[x]`가 아닙니다. 그 조건이 풀리면 `[x]`. 구현 보고 당시 기록: 완료 (`[x]`) — 선행 XII.1.2는 `[x]`, XIX.5.3은 `[~]`(구현 완료, 선행 사슬 대기)입니다. 통합 판정은 원장 규칙을 따릅니다.
- 선행: XII.1.2, XIX.5.3
- 결정: [ADR-0139](../adr/ADR-0139-mcp-attached-backend-approval-wait-and-direct-edit-warning.md) 결정 1

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, 로컬 검증). 셸 UI·FFI는 범위가 아닙니다(2026-11-23 엔진 우선 방향).

## 변경 파일 목록

- `crates/runtime/src/agent_edit.rs`: `AgentWindow::check_chunk`(batch 적용 전 사전 검사), `AgentEditError::Window`
- `crates/runtime/src/agent_attached.rs`: `AgentEditError::Window` → `rejected`/`library-read-only`
- `crates/runtime/src/window_session.rs`: `check_libraries` 가시성만 `pub(crate)`(소유 밖 한 단어, 이중 경로를 피하려고)
- `crates/agent-edit/src/agent_history/mod.rs`: `AgentEditSessions::proposal`(대기 제안의 남은 transaction 읽기)
- `crates/runtime/src/agent_path_tests.rs`(신규)

## 구현 요약

- **queue**: 승인한 제안의 batch는 지금처럼 document thread `Command` lane job 하나씩입니다(`AppRuntime::apply_agent_proposal`,
  ADR-0124 결정 6). 사용자 command 요청(`AppRuntime::submit`)과 같은 lane입니다.
- **사전 검사**: batch마다 적용 전에 사용자 command와 같은 `ProjectWindowSession::check_libraries`(외부 library 읽기 전용,
  ADR-0127 결정 3)를 부릅니다. 전에는 이 검사를 거치지 않아 사용자 경로에서 거부되는 instance 편집이 에이전트 경로에서
  적용될 수 있었습니다. 거부되면 그 batch와 남은 부분을 적용하지 않고 제안을 버립니다.
- **Binding·Layout·Scene 무효화**: 따로 부르는 무효화 함수가 없습니다. 창 scene cache(`CanvasCache::current`)는 작업 문서
  revision·View를 key로 쓰고 layout은 문서에서 다시 변환하므로, batch가 revision을 올리면 사용자 command와 같은 방식으로 새로
  만듭니다. Binding 해석도 같은 문서 변환 안에서 합니다.
- **autosave**: job이 끝나면 상태 게시가 revision·dirty를 관찰해 자동 저장을 예약합니다(`autosave::observe`). 승인 batch도 같은
  경로로 자동 저장 trace 하나와 저장 generation 하나를 남깁니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-runtime --lib agent_edit::path_tests` | 3 passed |
| `cargo test -p stellar-runtime --lib agent` | 48 passed |
| `cargo test -p stellar-agent-edit` | 47 passed, 1 ignored(release 측정) |

| 검증 기준 | 결과 |
|---|---|
| user command와 trace 경로 동일 | `approved_batch_reaches_autosave_like_a_user_command`: 두 편집 모두 상태 게시(dirty) → 자동 저장 trace `saved` 하나 → generation +1. 흔적 값이 같고 디스크에 두 변경이 모두 저장됨 |
| scene 무효화 동일 | `approved_batch_and_user_command_invalidate_the_scene_the_same_way`: 두 경로 모두 revision이 올라 창 cache가 새 scene을 만들고, 바뀌지 않으면 같은 scene을 다시 씀 |
| 사전 검사 동일 | `library_guard_is_the_same_pre_check_for_both_paths`: 같은 `check_libraries`가 사용자 transaction과 대기 제안 transaction을 판정 |
| 사전 검사 거부 동일 | `library_read_only_refusal_is_the_same_for_user_command_and_approved_batch`: 실제 Git library를 lock·cache에 받은 프로젝트에서 library에 없는 property override를 거는 `SwapInstance`가 사용자 경로(`ProjectWindowSession::apply`)와 승인 batch 경로 모두 같은 `WindowSessionEditError::Library` 값으로 거부됨. 승인 batch는 문서 revision 그대로, 적용 batch 0, 제안은 `library-read-only` 판정으로 닫힘, 결과 code `library-read-only` |

## 차이(작업 지시와 다른 점)

- 검토 보완: 처음 구현에는 외부 library 읽기 전용 거부를 실제로 일으키는 fixture가 없었습니다. 검토에서 실제 Git library
  fixture(`stellar_ops::library_fixture`)로 거부 경로 test를 더했습니다.

## 남은 위험 / 한계

- 승인 batch는 batch마다 창 history에 기록하지 않고 완료 때 항목 하나로 확정합니다(XIX.5.5). 그래서 history 기록 함수
  (`ProjectWindowSession::apply`)는 공유하지 않고 사전 검사만 공유합니다.
