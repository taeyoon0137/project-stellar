# 작업 보고서: XIX.8.2 직접 파일 편집이 lease 보호를 우회할 수 있음을 경고 상태로 표현

- WBS: XIX.8.2
- 작업명: agent가 terminal에서 직접 파일을 수정하면 일반 외부 파일 변경으로만 처리되고 MCP lease 보호를 우회할 수 있음을 UI 경고 상태로 표현
- 상태: 완료 (`[x]`, 엔진 상태 값) — 선행 XVIII.5.1, XIII.3.4는 `[x]`입니다. 표시(UI)는 UI 재설계 때 합니다.
- 선행: XVIII.5.1, XIII.3.4
- 결정: [ADR-0139](../adr/ADR-0139-mcp-attached-backend-approval-wait-and-direct-edit-warning.md) 결정 3, 아키텍처 §31.6

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, 로컬 검증). Swift UI는 범위가 아닙니다(2026-11-23 엔진 우선 방향).

## 변경 파일 목록

- `crates/runtime/src/agent_direct_edit.rs`(신규): `DirectEditWarning`, `DirectEditState`, `WindowAgentEdit::direct_edit_warning`·
  `acknowledge_direct_edit`, `AppRuntime::agent_direct_edit_warning`
- `crates/runtime/src/agent_direct_edit_tests.rs`(신규)
- `crates/runtime/src/agent_observe.rs`: `AgentWatch::sessions`·`external_writes`, `note_external`이 활성 세션 중 외부 반영을 셈,
  `drain`이 센 값과 lease 겹침으로 끝낸 세션 수를 창 상태로 옮김, `respond_library`가 의미 변경 여부도 돌려줌
- `crates/runtime/src/agent_edit.rs`: `WindowAgentEdit::direct_edit`
- `crates/runtime/src/lib.rs`: module 등록

## 구현 요약

- 경고 상태 값 세 가지: `Inactive`(활성 세션 없음), `Unprotected { sessions }`(활성 세션이 있는 동안의 상시 안내: terminal에서
  직접 고치면 lease·승인·출처 표시 밖), `ExternalWriteSeen { writes, ended_sessions }`(활성 세션 중 외부 변경이 일반 외부 경로로
  들어옴, 확인 전까지 남음).
- 외부 변경은 창 session의 반영 경로 하나(`sync_external`·reconciliation, 문서 밖 의미 받기)로 들어옵니다. 새 분류·출처를
  만들지 않고, 그 경로가 이미 부르는 관찰 대기열(`note_external`)과 문서 밖 의미 비교에서 셉니다. 쓴 프로세스가 agent인지는 알
  수 없으므로 외부 변경을 에이전트 출처 batch로 기록하지 않습니다.
- 확인(`acknowledge_direct_edit`)은 `UserUiAction`을 받는 앱 사용자 UI 전용 동작이고 문서·history를 바꾸지 않습니다. 상태는 창
  메모리에만 있고 직렬화 경로가 없습니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-runtime --lib agent_direct_edit` | 3 passed |
| `cargo test -p stellar-runtime --lib agent` | 52 passed |
| `cargo clippy -p stellar-runtime -p stellar-agent-edit --all-targets` | 경고 0 |

| 검증 기준 | 결과 |
|---|---|
| direct edit fixture external path 사용 | `direct_edit_during_a_session_takes_the_external_path_and_raises_the_warning`: headless `stellar apply` 쓰기가 `sync_external`로 반영되고 마지막 history 항목 출처가 `System`(외부 반영), 에이전트 출처 batch 0, 대기 제안 0, 경고 `ExternalWriteSeen { writes: 1, ended_sessions: 0 }` |
| lease 보호 우회 | `direct_edit_inside_a_lease_bypasses_protection_and_ends_the_session`: lease가 지키는 node가 lease 판정 없이 바뀌고, 반영 뒤 관찰이 세션을 `LeaseConflict`로 끝냄. 경고 `ended_sessions: 1`, 세션이 끝난 뒤에도 확인 전까지 남음 |
| 세션 없음 | `no_session_means_no_warning_even_with_external_writes`: `Inactive` |

## 차이(작업 지시와 다른 점)

- "UI 경고 상태"는 엔진 상태 값과 조회 함수까지입니다. 표시는 UI 재설계 때 합니다.

## 남은 위험 / 한계

- 문서 원본과 문서 밖 의미 파일이 함께 바뀐 외부 변경은 반영 수를 2로 셀 수 있습니다(경고 여부에는 영향 없음).
- lease가 없는 세션에서는 문서 밖 의미 파일만 바뀐 외부 변경을 세지 않습니다(의미 비교는 lease를 쥔 동안만 함).
