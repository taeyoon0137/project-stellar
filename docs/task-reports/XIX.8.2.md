# 작업 보고서: XIX.8.2 직접 파일 편집이 lease 보호를 우회할 수 있음을 경고 상태로 표현

- WBS: XIX.8.2
- 작업명: agent가 terminal에서 직접 파일을 수정하면 일반 외부 파일 변경으로만 처리되고 MCP lease 보호를 우회할 수 있음을 UI 경고 상태로 표현
- 상태: 완료 (`[x]`, 엔진 상태 값) — 선행 XVIII.5.1, XIII.3.4는 `[x]`입니다. 표시(UI)는 UI 재설계 때 합니다.
- 선행: XVIII.5.1, XIII.3.4
- 결정: [ADR-0139](../adr/ADR-0139-mcp-attached-backend-approval-wait-and-direct-edit-warning.md) 결정 3·개정(2026-11-30), 아키텍처 §31.6

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, 로컬 검증). Swift UI는 범위가 아닙니다(2026-11-23 엔진 우선 방향).

## 변경 파일 목록

- `crates/runtime/src/agent_direct_edit.rs`(신규): `DirectEditWarning`, `DirectEditState`, `WindowAgentEdit::direct_edit_warning`·
  `acknowledge_direct_edit`, `AppRuntime::agent_direct_edit_warning`
- `crates/runtime/src/agent_direct_edit_tests.rs`(신규)
- `crates/runtime/src/agent_observe.rs`: `AgentWatch::sessions`·`external_writes`, 외부 반영 수 세기, `drain`이 센 값과 lease
  겹침으로 끝낸 세션 수를 창 상태로 옮김
- `crates/runtime/src/agent_edit.rs`: `WindowAgentEdit::direct_edit`
- `crates/runtime/src/lib.rs`: module 등록

## 구현 요약

- 경고 상태 값 세 가지: `Inactive`(활성 세션 없음), `Unprotected { sessions }`(활성 세션이 있는 동안의 상시 안내: terminal에서
  직접 고치면 lease·승인·출처 표시 밖), `ExternalWriteSeen { writes, ended_sessions }`(활성 세션 중 외부 writer의 변경이 일반
  외부 경로로 들어옴, 확인 전까지 남음).
- 외부 변경은 창 session의 반영 경로 하나(`sync_external`·reconciliation, 문서 밖 의미 받기)로 들어옵니다. 새 분류·출처를
  만들지 않고, 반영하는 그 자리에서 관찰 대기열(`AgentWatch::note_write`)이 셉니다. writer가 외부(이 프로세스의 앱 창이 아님,
  창 session의 stale 판정과 같은 writer 결과)일 때만 셉니다. 쓴 프로세스가 agent인지는 알 수 없으므로 외부 변경을 에이전트
  출처 batch로 기록하지 않습니다.
- 확인(`acknowledge_direct_edit`)은 `UserUiAction`을 받는 앱 사용자 UI 전용 동작이고 문서·history를 바꾸지 않습니다. 상태는 창
  메모리에만 있고 직렬화 경로가 없습니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

처음 작업 때의 검증입니다. 아래 "수정 (2026-11-30)" 절이 시험을 바꾼 뒤의 결과입니다.

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-runtime --lib agent_direct_edit` | 3 passed |
| `cargo test -p stellar-runtime --lib agent` | 52 passed |
| `cargo clippy -p stellar-runtime -p stellar-agent-edit --all-targets` | 경고 0 |

| 검증 기준 | 결과 (2026-11-30 수정 뒤 시험 기준) |
|---|---|
| direct edit fixture external path 사용 | `direct_edit_during_a_session_takes_the_external_path_and_raises_the_warning`: 텍스트 원본 파일 직접 쓰기가 `sync_external`로 반영되고 마지막 history 항목 출처가 `System`(외부 반영), 에이전트 출처 batch 0, 대기 제안 0, 경고 `ExternalWriteSeen { writes: 1, ended_sessions: 0 }` |
| lease 보호 우회 | `direct_file_edit_inside_a_lease_bypasses_protection_but_stellar_apply_is_rejected`: 같은 잠금 디렉터리의 `stellar apply`는 lease로 거부되고 파일을 쓰지 않음. 원본 파일을 직접 고치면 lease 판정 없이 반영되고, 반영 뒤 관찰이 세션을 `LeaseConflict`로 끝냄. 경고 `ended_sessions: 1`, 세션이 끝난 뒤에도 확인 전까지 남음 |
| 세션 없음 | `no_session_means_no_warning_even_with_external_writes`: `Inactive` |

## 차이(작업 지시와 다른 점)

- "UI 경고 상태"는 엔진 상태 값과 조회 함수까지입니다. 표시는 UI 재설계 때 합니다.

## 남은 위험 / 한계

- writer 판정은 이 프로세스의 앱 창 저장 기록에 기댑니다. 다른 앱 instance(다른 프로세스)가 저장한 변경은 외부 writer로 보아
  셉니다(ADR-0142 결정 5와 같은 fail closed 방향).

## 수정 (2026-11-30, 에이전트 lease 교차 검토)

### 고친 점

- 시험 전제: 처음 시험은 terminal agent의 직접 편집을 `stellar apply`(다른 잠금 디렉터리)로 흉내 내며 "lease 판정 없이 반영"을
  확인했습니다. `stellar apply`는 ADR-0146 결정 3으로 같은 조정자에서 lease를 읽어 거부하므로 사실과 달랐습니다. 시험은 이제
  텍스트 원본 파일을 직접 고쳐 쓰는 writer로 흉내 내고, 창·에이전트·CLI가 같은 잠금 디렉터리를 씁니다. 같은 시험 파일이
  `stellar apply`의 lease 거부를 확인합니다. 같은 잠금 디렉터리에서 예전처럼 `stellar apply`로 흉내 내면 거부(`Rejected`)로
  시험이 실패하는 것을 확인했습니다.
- 셈 기준(ADR-0139 개정 1·2): `sync_external` clean 경로가 writer를 보지 않아 같은 프로세스 다른 앱 창의 저장도 셌고, 문서 밖
  의미 비교(`respond_library`)가 이 창·다른 앱 창의 저장으로 바뀐 asset 기록도 셌습니다. 이제 반영하는 자리가 writer로 한 번
  셉니다. 처음 보고서의 두 한계(문서 원본과 문서 밖 의미가 함께 바뀌면 2로 셈, lease 없는 세션은 문서 밖 의미만 바뀐 변경을
  세지 않음)는 없어졌습니다.

### 실행한 검증

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-runtime --lib agent_direct_edit` | 6 passed |

| 검사 | 결과 |
|---|---|
| 다른 앱 창 저장 반영은 세지 않음(`another_app_windows_save_is_not_counted_as_a_direct_edit`) | 통과. 고치기 전 셈 규칙으로 되돌리면 실패 |
| 이 창 자신의 저장으로 바뀐 문서 밖 의미(asset 기록)는 세지 않음(`the_windows_own_save_that_changes_the_library_is_not_a_direct_edit`) | 통과. 고치기 전 규칙으로 되돌리면 실패 |
| lease 없는 세션에서 문서 밖 의미 파일(token)만 바뀐 외부 변경을 셈(`a_direct_edit_of_a_library_file_is_counted_without_a_lease`) | 통과. 고치기 전 규칙으로 되돌리면 실패 |
