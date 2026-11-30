# 작업 보고서: XIX.5.5 한 lease의 승인 batch를 임시 작업 그룹으로 모아 Undo 항목 하나로 확정

- WBS: XIX.5.5
- 작업명: 한 agent edit lease 동안 여러 승인 batch를 임시 작업 그룹에 모으고 정상 CompleteAgentEdit에서 Undo entry 하나로 확정
- 상태: 부분 완료 (`[~]`) — 2026-12-01 통합 판정: 이 행의 구현은 끝났지만 선행 XIX.5.4이 `[x]`가 아닙니다. 그 조건이 풀리면 `[x]`. 구현 보고 당시 기록: 완료 (`[x]`) — 선행 VII.4.1은 `[x]`, XIX.5.4는 이 lane에서 구현했습니다.
- 선행: VII.4.1, XIX.5.4
- 결정: [ADR-0139](../adr/ADR-0139-mcp-attached-backend-approval-wait-and-direct-edit-warning.md) 결정 2, ADR-0100

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, 로컬 검증).

## 변경 파일 목록

- `crates/agent-edit/src/agent_history/tests.rs`: `ten_approved_batches_become_one_history_entry`
- `crates/runtime/src/agent_path_tests.rs`: `ten_approved_batches_are_one_window_history_entry`

## 구현 요약

- 임시 작업 그룹은 출처 색인(`AgentChangeProvenance`)에서 그 세션·lease의 `InProgress` batch 묶음입니다. 승인 batch는 적용될 때
  창 history에 기록하지 않고 출처 기록만 남깁니다(`AgentEditSessions::apply_proposal_chunk`).
- 정상 완료(`AgentEditSessions::complete` → `AgentHistorySink::confirm_group`)가 그 batch 전체를 "에이전트 편집" history 항목
  하나로 확정합니다. 항목은 batch의 forward·inverse를 이어 붙인 것이라 다시 실행하지 않습니다(ADR-0100).
- 코드는 XIX.6.2·XXIX.3.4에서 이미 들어와 있어 이 행은 검증 기준(10 batch → 1 entry)을 맞추는 test를 더했습니다. 코드와 행 지시가
  맞는지는 아래를 확인했습니다: 완료 전 history 기록 0, 완료 뒤 항목 1, 모든 batch의 `history_sequence`가 같은 항목, Undo 한 번에
  전부 되돌아감.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-agent-edit ten_approved` | 1 passed |
| `cargo test -p stellar-runtime --lib agent_edit::path_tests` | 4 passed |

| 검증 기준 | 결과 |
|---|---|
| 10 batch → history 1 entry | agent-edit 단위(test history 대역)와 runtime 창 history(`WindowHistory`) 모두 항목 1, Undo 메뉴 이름 "에이전트 편집", 창 Undo 한 번에 원래 이름 |

## 차이(작업 지시와 다른 점)

- 없음.

## 남은 위험 / 한계

- 완료 전 그 창에서 사용자가 다른 편집을 하고 Undo하면 사용자 항목만 되돌아갑니다(에이전트 batch는 아직 history 항목이 아님).
  lease 범위 안 사용자 편집은 lease 판정이 거부하므로(XIX.4) 같은 node가 섞이지는 않습니다.
