# 작업 보고서: XXIX.6.7 스트리밍 부하 성능 게이트

- WBS: XXIX.6.7
- 작업명: 테스트 대역이 최대 속도로 출력하는 동안 캔버스 인터랙션 지연이 §6.2\~6.4 계약을 지키고, UI 스레드 단일 점유가 2 ms 이하이며, 원문 버퍼 상한으로 메모리가 제한되는지 측정하는 게이트 추가
- 상태: 부분 완료 (`[~]`) — 게이트(headless, 테스트 대역 + 제품 실행기 + core replay)와 판정 규칙은 끝났습니다. 검증 열은 `[REF-MAC]` 기준 장비 실행이고 이 작업은 DEV-MAC에서만 실행했습니다. DEV-MAC release 관찰은 측정 20개 모두 위반이었습니다(아래 "성능"). 선행 XXIX.6.2(앱 E2E)·XVI.4.6(기준 장비 runner)도 `[ ]`입니다.
- 결정: [ADR-0144](../adr/ADR-0144-release-inventory-checklist-conformance-streaming-gate.md) 결정 9·10
- 선행: XXIX.6.2, XVI.4.6

## 필수 실행 환경

- `REF-MAC` (검증 기준). 이 작업은 `DEV-MAC`(Apple M3 Max, 36 GiB, macOS 26B131)에서 구현·관찰만 했습니다.

## 변경 파일 목록

- `benchmarks/fixtures/src/agent_stream.rs`(신규) — 스트리밍 부하 harness: 테스트 대역을 제품 실행기(`preflight`·`launch`)로 실행, 제품 수신처 `SessionOutput`, UI poll handle, 원문 보기 worker handle, 시험용 in-process 출처.
- `benchmarks/fixtures/src/lib.rs`(module 등록), `benchmarks/fixtures/Cargo.toml`·`Cargo.lock`(`stellar-agent-host`·`stellar-local-ipc` 의존 등록).
- `tools/xtask/src/release_streaming.rs`(신규), `tools/xtask/src/release_streaming/tests.rs`(신규) — `cargo xtask release-streaming-gate`.
- `tools/xtask/src/lib.rs`(module 등록 한 줄), `tools/xtask/src/commands.rs`(명령 등록).
- `docs/task-reports/XXIX.6.7.md`(신규).

## 구현 요약

- **부하**: 시나리오·보기 모드마다 테스트 대역(`stellar-agent-host-test-cli`)을 새로 띄웁니다. 대역은 agent-host 디코더 fixture(`codex-exec-jsonl/normal.jsonl`)를 1 MiB 단위로 이어 붙인 파일을 64 KiB 조각으로 최대 속도로 씁니다(기본 65,536 단위). 출력은 제품 수신처 `SessionOutput`(원문 버퍼 8 MiB + 디코더 + 채팅 목록)이 reader 스레드에서 받습니다. 대역 서명 확인은 정해 둔 결과(`TestDoubleVerifier`)로 대신합니다.
- **인터랙션**: 부하가 시작된 뒤 core replay(XVI.2.2: 문서 command → layout → scene → render graph, 가시 node 2만 fixture, 시나리오당 sample 1,000, warm cache)를 메인 스레드에서 실행합니다. core replay가 실행하는 10개 시나리오(pan, zoom, drag, resize, rotate, hover, select, variant-change, undo, redo)가 기본입니다.
- **UI 스레드**: 120 Hz로 frame마다 UI 일(새 채팅 item `chat_since`, 신호 `take_signals`, 원문 통계 `raw_stats`)을 하고 한 번의 시간을 잽니다. 재생 전부터 끝까지 poll합니다.
- **보기 모드**: `chat`(원문 보기 닫힘), `raw`(worker가 100 ms마다 원문 보기 표시 텍스트 준비, ADR-0005 §6).
- **판정**(`judge`): 재생 결과 release gate(p50 5 ms·p95 7 ms·p99 9 ms·통제 가능 상한 10 ms·sample 1,000)와 Hover·Select §6.4 상한 8 ms, UI 한 번 ≤ `thread_occupancy_max_us`(2 ms), 모든 poll에서 원문 길이 ≤ 상한, 출력이 끝나지 않았는데 받은 byte가 100 ms 넘게 늘지 않은 구간 0, 측정 끝까지 출력 지속, 디코더 실패 0. 기준값은 `config/performance-budgets.yaml`에서 읽고 기존 `release_gate`를 씁니다.
- **결과**: 표준 출력 요약과 `--out` JSON(`stellar.streaming-gate-result.v1`, 개수·시간만, 출력 내용·경로 없음). `--gate`면 위반 시 종료 65입니다. `--double`이 없으면 xtask와 같은 profile로 대역을 빌드합니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p xtask --lib release_streaming` | 5 passed, 0 failed |
| `cargo test -p stellar-bench-fixtures --lib agent_stream` | 2 passed, 0 failed |
| `cargo clippy -p xtask -p stellar-bench-fixtures --all-targets -- -D warnings` | 경고 0 |
| `cargo xtask release-streaming-gate --scenario pan --scenario hover --samples 200 --size 2000`(debug, 실제 대역) | 측정 4개, 위반 18건, 종료 0(debug: 판정 근거 아님) |
| `cargo run --release --locked -p xtask -- release-streaming-gate --out <scratch>/stream-release.json`(release, 실제 대역, 기본 설정) | 측정 20개, 위반 81건, 종료 0(`--gate` 없음) |
| 최종 검증(`check-core` 등) | lane 결과 보고에 기록 |

## 테스트

- `gate_measures_interaction_ui_memory_and_reception_under_load`: in-process 출처로 pan·hover × chat·raw 4개 측정. 측정마다 sample ≥ 요청 수, UI poll > 0, 채팅 item > 0(디코드 경로가 부하에 있음), 원문 상한 초과 0, 수신 > 0, 측정 끝까지 출력 지속, 디코더 실패 0, raw 모드에서만 원문 보기 준비. sample 20개는 release gate 최소 sample 수보다 적어 위반으로 나옴(판정이 sample 수를 봄). JSON schema 이름·측정 수.
- `judge_rules`: 통과 측정은 위반 0, UI 점유·원문 상한·수신 정지·부하 밖 측정·통제 가능 상한이 각각 위반, Hover는 8 ms 상한을 따로 보고 Pan은 같은 값이 통과.
- `stall_tracker_counts_episodes_but_not_after_close`, `short_stream_is_reported_as_measurement_outside_load`, `supported_scenarios_follow_core_replay`.
- bench: `body_unit_repeats_the_decoder_fixture_and_decodes_without_failure`, `stopping_a_running_load_reports_it_was_alive`.

## 성능

DEV-MAC release build 관찰입니다. 같은 장비에서 다른 작업 7개가 빌드·시험 중이라 load average가 약 83이었습니다. 시스템 부하와 코드 원인을 분리하지 않았으므로 판정 근거가 아닙니다.

| 측정 | 인터랙션 p50 / p99 / max | UI poll 최대 | 원문 최대 / 상한 | 수신 정지 | 원문 보기 준비 최대 |
|---|---|---|---|---|---|
| pan/chat | 1.3 / 24.6 / 86.6 ms | 45.7 ms | 8 MiB / 8 MiB | 0 | — |
| pan/raw | 1.4 / 29.3 / 83.4 ms | 93.3 ms | 8 MiB / 8 MiB | 0 | 101.8 ms |
| hover/chat | 0.28 / 26.2 / 140.6 ms | 160.1 ms | 8 MiB / 8 MiB | 0 | — |
| hover/raw | 0.27 / 3.0 / 22.8 ms | 76.3 ms | 8 MiB / 8 MiB | 0 | 91.2 ms |
| variant-change/chat | 40.3 / 249.4 / 388.2 ms | 142.3 ms | 8 MiB / 8 MiB | 0 | — |
| variant-change/raw | 38.3 / 270.1 / 517.6 ms | 219.3 ms | 8 MiB / 8 MiB | 5(최장 159 ms) | 210.7 ms |
| undo/raw | 0.92 / 29.3 / 93.2 ms | 241.7 ms | 8 MiB / 8 MiB | 5(최장 133 ms) | 232.5 ms |

- 20개 측정 모두 원문 버퍼 상한(8 MiB)을 지켰고 디코더 실패 0, 측정 끝까지 출력이 이어졌습니다.
- UI poll 최대는 45\~242 ms로 모두 2 ms를 넘었고, 인터랙션은 모든 측정에서 통제 가능 상한(10 ms)을 넘었습니다. `raw` 모드 4개 측정에서 수신 정지(최장 159 ms)가 있었습니다.
- 코드에서 확인한 사실: 원문 보기 표시 텍스트 준비(`SessionOutput::raw_display_text`)와 수신 처리(원문 push + 디코드)가 같은 lock을 잡습니다. 준비 시간(관찰 91\~233 ms) 동안 UI poll과 수신이 기다리므로 `raw` 모드의 수신 정지·UI 점유는 이 구조로 설명됩니다. `chat` 모드의 UI 점유 원인(시스템 부하, 디코드 중 lock 대기, 한 poll에 가져오는 item 수)은 분리하지 않았습니다.

## 차이(작업 지시와 다른 점)

- 검증 열의 "스트리밍 중 인터랙션 trace"는 앱(AppKit 입력 → runtime) trace가 아니라 core replay trace입니다. 셸 UI가 지워졌고(ADR-0098) 사용자 방향상 셸을 만들지 않으므로, UI 스레드는 UI가 frame마다 할 일(증분 가져오기)을 하는 스레드로 대신했습니다. 앱 E2E 측정은 선행 XXIX.6.2 뒤입니다.
- 원문 보기 열림 상태를 별도 보기 모드로 넣었습니다(계획 문구에 없지만 원문 보기 준비가 같은 수신처를 씀).
- 게이트 harness는 디코더 종류를 고르므로 `benchmarks/fixtures`에 두었습니다. `tools/` 아래에 두면 XXIX.6.6 출력 격리 검사(디코더 이름이 agent-host 밖에 없음)에 걸립니다(ADR-0144 결정 9).

## 남은 위험 / 한계

- 기준 장비(`REF-MAC`) release build 실행과 그 결과의 판정이 남았습니다. 지금 DEV-MAC 관찰로는 게이트가 통과하지 않습니다.
- `SessionOutput`이 원문 보기 준비를 lock 안에서 해 수신과 UI poll을 막습니다. lock 밖 준비(복사 후 변환) 같은 수정은 agent-host 작업 몫입니다(이 작업의 소유 경로 밖).
- UI poll이 한 번에 가져오는 채팅 item 수에 상한이 없습니다(`chat_since`). 부하가 크면 한 poll의 복사량이 커집니다. frame당 상한을 둘지는 UI 재설계와 agent-host 작업에서 정합니다.
- 부하 없는 같은 재생과의 비교(기준선)는 이 게이트가 내지 않습니다. 같은 장비에서 `cargo xtask replay run`으로 따로 잽니다.
