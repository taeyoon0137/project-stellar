# 작업 보고서: XXIV.4.6 앱 창이 아닌 writer generation은 semantic reconciliation으로

- WBS: XXIV.4.6
- 작업명: 앱이 writer 종류가 앱 창이 아닌 generation을 감지하면 XII.7.5 두 선택지 대신 XIII.3.4 semantic reconciliation으로
  처리합니다. 변경이 에이전트 lease와 겹치면 XIX.7.2 절차를 따릅니다
- 상태: 부분 완료 (`[~]`) — 2026-12-01 통합 판정: 이 행의 구현은 끝났지만 선행 XXIV.4.5이 `[x]`가 아닙니다. 그 조건이 풀리면 `[x]`. 구현 보고 당시 기록: 구현 완료 (`[x]` 후보, marker는 통합 때 정합니다) — 외부 writer + dirty 창의 reconciliation 연결(XIII.3.4)은 이미
  있었고, 이 작업은 판정의 빈틈(창 base와 current 사이에 숨은 CLI generation)을 닫고 CLI writer generation fixture로 완료 기준을
  확인했습니다. 선행 XXIV.4.5는 `[~]`(XXIV.4.4의 writer 종류 field 때문)라 계획서 §1.2 규칙 4에 따른 최종 marker는 통합 때
  판정합니다.
- 선행: XXIV.4.5 (`[~]`), XIII.3.4 (`[x]`), XII.7.5 (`[x]`).
- 결정: [ADR-0142](../adr/ADR-0142-render-export-commands-writer-reconciliation-and-export-background-policy.md) 결정 5.
  기존 결정 ADR-0083 결정 2(writer 출처), ADR-0110 결정 1·2(reconciliation), ADR-0124 결정 4·5(lease 관찰).

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, 로컬 파일 fixture. 셸 UI·FFI 없음).

## 변경 파일 목록

- `crates/runtime/src/external_change.rs`(신규) — `generation_writer`: base 이후 generation 사슬 전체의 writer 판정.
- `crates/runtime/src/external_change/tests.rs`(신규) — 시험 3개.
- `crates/runtime/src/lib.rs` — module 등록.
- `crates/runtime/src/window_session.rs`(이 lane 소유 밖, 판정 한 곳) — `stale_judgement`가 current 하나의
  `writer_provenance` 대신 `generation_writer`를 씁니다. 다른 동작은 바꾸지 않았습니다.
- `docs/adr/ADR-0142-…md` — 결정 5. `docs/task-reports/XXIV.4.6.md`(신규).

## 구현 요약

- 이미 있던 경로: 창 session은 디스크 current가 base와 다르면 writer 출처로 다음 할 일을 정합니다. 외부 writer + dirty 창은
  `sync_external`이 `merge_document` 3-way 병합으로 `ApplyExternalSnapshot` 하나를 기록하고(XIII.3.4), 겹침이면 그 관찰값에 한해
  두 선택지입니다. 앱 runtime은 그 결과로 두 선택지 alert를 내지 않고 자동 저장을 재개합니다.
- 빈틈: writer 출처는 current 하나만 봤습니다. 창 B(base g1, dirty)가 제스처·저장 진행 중이라 CLI g2 반영을 미룬 사이 g2를 받은
  창 A가 g3를 저장하면, current g3가 앱 창 저장이라 B는 두 선택지를 받았고 "이 창의 버전으로 저장"이 CLI 변경을 덮을 수
  있었습니다. 수정 전 코드에서 새 시험이 `Some((AppWindow, Choose))`로 실패하는 것을 확인했습니다.
- 수정: `generation_writer`가 current에서 부모 번호를 따라 base까지 가며 사슬 전체가 앱 창 기록일 때만 앱 창으로 판정합니다.
  중간 번호를 확신할 수 없으면(지워짐·고아 manifest·읽기 실패) 외부입니다(fail closed → reconciliation).
- lease와 겹치는 외부 변경(XIX.7.2): 창 session의 외부 반영이 관찰 대기열에 외부 원본을 넣고, 겹친 에이전트 세션을
  `LeaseConflict`로 끝냅니다(자동 rollback 없음). 이 연결은 바꾸지 않았고 CLI writer(`stellar_ops::apply`) fixture 시험이 이미
  있습니다(아래 표).

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-runtime` | lib 479 passed·9 ignored, 통합 시험·doctest 통과 |
| `cargo clippy -p stellar-runtime --all-targets -- -D warnings` | 경고 0 |

| 검사(완료 기준) | 결과 |
|---|---|
| CLI writer generation(`stellar_ops::apply`) + dirty 창, 앱 runtime: 두 선택지 alert 0, 병합 결과를 자동 저장(`app::autosave::pipeline_tests::external_change_over_a_dirty_window_is_reconciled_and_autosave_resumes`, `autosave_writer_meeting_an_external_change_first_reconciles_and_saves_both`) | 통과 |
| 앱 창 저장 뒤에 숨은 CLI generation: 판정 `External`·`ReconciliationPending`, 두 선택지 실행 거부, reconciliation 결과에 세 변경, 저장 뒤 새로 연 창과 semantic snapshot 일치(`external_change::tests::cli_generation_hidden_behind_an_app_save_is_reconciled_not_two_choices`) | 통과(수정 전 실패 확인) |
| 사슬이 모두 앱 창 저장이면 두 선택지 유지(`chain_of_app_window_saves_keeps_the_two_choices`) | 통과 |
| 같은 번호 고아 manifest, GC로 지워진 중간 manifest, base 없는 창: 외부(`unknown_or_ambiguous_intermediate_generations_are_external`) | 통과 |
| lease와 겹치는 외부 변경(처음에는 다른 잠금 디렉터리의 CLI, 2026-11-30부터 텍스트 원본 직접 쓰기, XIX.7.2 수정 절): 세션 `LeaseConflict`, lease 0, 에이전트 변경 자동 삭제 0, 자동 rollback 없음(`agent_observe::tests::overlapping_external_change_ends_the_session_and_keeps_agent_work`), 겹치지 않으면 세션 유지(`non_overlapping_external_change_keeps_the_session`) | 통과 |
| 기존 stale·외부 변경 시험(`window_session::stale_tests`, `source_tests`, `reconcile::tests`) | 통과 |

## 차이(작업 지시와 다른 점)

- writer 종류를 generation manifest에 기록하지 않았습니다(XXIV.4.4 남은 일, storage 보호 경로, 이 lane 소유 밖). 이 행의
  판정은 "앱 창인가 아닌가"만 필요하고 프로세스 안 기록과 사슬로 정해집니다(ADR-0142 결정 5).
- `crates/runtime/src/window_session.rs`는 이 lane 소유 밖이지만, 판정을 실제 경로에 잇는 데 필요한 한 곳만 바꿨습니다.

## 남은 위험 / 한계

- 앱을 다시 시작하면 프로세스 안 기록이 비어 그 전에 쓴 generation은 외부로 판정됩니다. 결과는 reconciliation(안전한 쪽)이고,
  다시 연 창의 base는 재시작 뒤 current라 보통 판정 대상이 아닙니다.
- 사슬 중간을 볼 때 generation 디렉터리의 manifest를 모두 읽습니다. 보존 generation이 아주 많고 manifest가 크면 stale 판정이
  느려질 수 있습니다(인터랙션 경로 밖). 대형 프로젝트에서 재지 않았습니다.
- 반영을 미룬 창의 앱 runtime 수준 시험(제스처 중 CLI 쓰기 → 다른 창 저장 → 제스처 끝)은 만들지 않았습니다. 판정은 창
  session 시험으로 확인했고 앱 runtime은 같은 `sync_external`·`stale_state` 결과를 씁니다.
