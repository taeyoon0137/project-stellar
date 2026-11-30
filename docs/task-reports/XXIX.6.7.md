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
- **판정**(`judge`): 재생 결과 release gate(p50 5 ms·p95 7 ms·p99 9 ms·통제 가능 상한 10 ms·sample 1,000)와 Hover·Select §6.4 상한 8 ms, UI 한 번 ≤ `thread_occupancy_max_us`(2 ms), 모든 poll에서 원문 길이 ≤ 상한, 재생하는 동안 무수신 구간 > 100 ms 0, 측정 끝까지 출력 지속, 디코더 실패 0. 기준값은 `config/performance-budgets.yaml`에서 읽고 기존 `release_gate`를 씁니다.
- **수신 정지 측정**: 수신처 앞 sink(`ReceptionClock`)가 조각 하나를 수신처가 처리한 뒤마다 시각을 적고, 연속한 두 조각 처리 끝 사이를 무수신 구간으로 잽니다. reader가 수신처 lock을 기다리는 동안 pipe를 읽지 않으므로 그 시간이 그대로 나타납니다. 측정 구간은 재생 시작부터 끝까지이고, 끝날 때 진행 중인 구간도 셉니다.
- **결과**: 표준 출력 요약과 `--out` JSON(`stellar.streaming-gate-result.v1`, 개수·시간만, 출력 내용·경로 없음). JSON은 보기 모드마다 부하 중 인터랙션 결과를 core replay와 같은 표준 성능 결과(`stellar.performance-result.v2`: 환경·fixture hash·profile·시나리오 통계·release gate, 같은 writer)로 담고, 측정마다 UI poll·원문 버퍼·수신·디코더·원문 보기 준비 값과 게이트 위반을 따로 담습니다. 환경을 읽지 못하면 오류로 끝납니다. `--gate`면 위반 시 종료 65입니다. `--double`이 없으면 xtask와 같은 profile로 대역을 빌드합니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p xtask --lib release_streaming` | 4 passed, 0 failed |
| `cargo test -p stellar-bench-fixtures --lib agent_stream` | 4 passed, 0 failed |
| `cargo clippy -p xtask -p stellar-bench-fixtures --all-targets -- -D warnings` | 경고 0 |
| `cargo xtask release-streaming-gate --scenario pan --scenario hover --samples 200 --size 2000`(debug, 실제 대역) | 측정 4개, 위반 10건(`raw` 모드 수신 정지 2회씩 포함), 종료 0(debug: 판정 근거 아님, 비판적 검토 뒤 다시 실행) |
| `cargo run --release --locked -p xtask -- release-streaming-gate --out <scratch>/stream-release.json`(release, 실제 대역, 기본 설정, 비판적 검토 뒤 다시 실행) | 측정 20개, 위반 28건, 종료 0(`--gate` 없음) |
| `target/release/xtask replay record variant-change` → `replay run`(부하 없는 기준선) | variant-change p50 25.9 ms, p99 32.3 ms |
| 최종 검증(`check-core` 등) | lane 결과 보고에 기록 |

## 테스트

- `gate_measures_interaction_ui_memory_and_reception_under_load`: in-process 출처로 pan·hover × chat·raw 4개 측정. 측정마다 sample ≥ 요청 수, UI poll > 0, 채팅 item > 0(디코드 경로가 부하에 있음), 원문 상한 초과 0, 수신 > 0, 측정 끝까지 출력 지속, 디코더 실패 0, raw 모드에서만 원문 보기 준비. sample 20개는 release gate 최소 sample 수보다 적어 위반으로 나옴(판정이 sample 수를 봄). JSON schema 이름·측정 수.
- `judge_rules`: 통과 측정은 위반 0, UI 점유·원문 상한·수신 정지·부하 밖 측정·통제 가능 상한이 각각 위반, Hover는 8 ms 상한을 따로 보고 Pan은 같은 값이 통과.
- `gate_measures_interaction_ui_memory_and_reception_under_load`의 결과 JSON 확인: 보기 모드마다 표준 성능 결과 하나(환경 field, `Debug` 표현 없음), 측정마다 스트리밍 값.
- `short_stream_is_reported_as_measurement_outside_load`, `supported_scenarios_follow_core_replay`.
- bench: `body_unit_repeats_the_decoder_fixture_and_decodes_without_failure`, `stopping_a_running_load_reports_it_was_alive`, `reception_clock_counts_gaps_between_processed_chunks`(구간 시작·진행 중 구간·끝난 출력 제외), `lock_held_by_raw_view_preparation_shows_as_a_reception_gap`(원문 보기 준비가 lock을 잡는 동안이 reader 쪽 무수신 구간에 나타남).

## 성능

DEV-MAC(Apple M3 Max, 36 GiB) release build 관찰입니다. 비판적 검토 뒤 수신 정지를 reader 쪽에서 재도록 고친 뒤 다시 잰 값입니다. 같은 장비에서 다른 작업이 돌아 load average가 약 33\~49였습니다. 시스템 부하와 코드 원인을 분리하지 않았으므로 판정 근거가 아닙니다.

| 측정 | 인터랙션 p50 / p99 / max | UI poll 최대 | 무수신 최대 | 원문 보기 준비 최대 | 원문 최대 / 상한 |
|---|---|---|---|---|---|
| pan/chat | 1.7 / 4.0 / 9.7 ms | 11.1 ms | 10 ms | — | 8 MiB / 8 MiB |
| pan/raw | 1.6 / 4.8 / 7.7 ms | 45.5 ms | 28 ms | 49.5 ms | 8 MiB / 8 MiB |
| hover/chat | 0.27 / 0.77 / 1.8 ms | 214.6 ms | 1 ms | — | 8 MiB / 8 MiB |
| hover/raw | 0.26 / 0.85 / 1.5 ms | 48.8 ms | 21 ms | 43.2 ms | 8 MiB / 8 MiB |
| variant-change/chat | 32.0 / 38.2 / 55.0 ms | 302.4 ms | 11 ms | — | 8 MiB / 8 MiB |
| variant-change/raw | 30.0 / 38.9 / 79.4 ms | 520.3 ms | 80 ms | 439.9 ms | 8 MiB / 8 MiB |
| undo/raw | 0.77 / 1.0 / 1.8 ms | 1,168.5 ms | 24 ms | 1,063.8 ms | 8 MiB / 8 MiB |
| redo/raw | 0.76 / 0.79 / 1.1 ms | 1,139.6 ms | 27 ms | 1,034.8 ms | 8 MiB / 8 MiB |

- 20개 측정 모두 원문 버퍼 상한(8 MiB)을 지켰고, 무수신 구간이 100 ms를 넘은 적이 없으며(최대 80 ms), 디코더 실패 0, 측정 끝까지 출력이 이어졌습니다.
- 인터랙션은 variant-change 두 측정만 release gate를 넘었습니다. 같은 장비의 부하 없는 core replay 기준선도 variant-change p50 25.9 ms, p99 32.3 ms라, 이 위반은 스트리밍 부하가 아니라 그 엔진 경로 비용입니다.
- UI poll 최대는 20개 측정 모두 2 ms를 넘었습니다(6.9 ms\~1,168 ms). 원문 보기를 열지 않은 `chat` 모드에서도 넘었고(최대 563 ms), 그동안 reader 쪽 무수신은 11 ms 이하였습니다. 즉 UI poll이 오래 걸린 시간 대부분은 수신처 lock을 잡고 있던 시간이 아니라 lock을 얻기까지 기다린 시간 또는 부하로 인한 스케줄링 지연입니다. 둘을 분리하지 않았습니다.
- 코드에서 확인한 사실: 원문 보기 표시 텍스트 준비(`SessionOutput::raw_display_text`)는 수신 처리(원문 push + 디코드)와 같은 lock 안에서 합니다. `raw` 모드의 무수신 최대(21\~80 ms)가 `chat` 모드(0\~11 ms)보다 큰 것이 그 lock을 잡는 시간입니다. 원문 보기 준비 호출 시간(22\~1,064 ms)은 그보다 훨씬 길어 대부분 lock 획득 대기입니다.
- 처음 구현은 수신 정지를 UI poll 쪽(받은 byte 증가)에서 쟀습니다. UI poll도 같은 lock을 기다리므로 lock 때문에 막힌 수신 정지를 볼 수 없었습니다. debug build에서 원문 보기 준비가 3.3 s 걸린 측정이 정지 0으로 나왔습니다. 이전 보고서의 수신 정지 값(`raw` 모드 최장 159 ms)은 그 방식으로 잰 것이라 이 표로 바꿨습니다.

## 차이(작업 지시와 다른 점)

- 검증 열의 "스트리밍 중 인터랙션 trace"는 앱(AppKit 입력 → runtime) trace가 아니라 core replay trace입니다. 셸 UI가 지워졌고(ADR-0098) 사용자 방향상 셸을 만들지 않으므로, UI 스레드는 UI가 frame마다 할 일(증분 가져오기)을 하는 스레드로 대신했습니다. 앱 E2E 측정은 선행 XXIX.6.2 뒤입니다.
- 원문 보기 열림 상태를 별도 보기 모드로 넣었습니다(계획 문구에 없지만 원문 보기 준비가 같은 수신처를 씀).
- 게이트 harness는 디코더 종류를 고르므로 `benchmarks/fixtures`에 두었습니다. `tools/` 아래에 두면 XXIX.6.6 출력 격리 검사(디코더 이름이 agent-host 밖에 없음)에 걸립니다(ADR-0144 결정 9).

## 남은 위험 / 한계

- 기준 장비(`REF-MAC`) release build 실행과 그 결과의 판정이 남았습니다. 지금 DEV-MAC 관찰로는 게이트가 통과하지 않습니다.
- `SessionOutput`이 원문 보기 준비를 lock 안에서 해 그동안 수신과 UI poll을 막습니다(release 관찰 21\~80 ms). UI poll은 lock 획득을 오래 기다릴 수 있습니다(관찰 최대 1.17 s, 부하와 분리 안 함). lock 밖 준비(복사 후 변환), UI가 lock을 기다리지 않는 증분 전달 같은 수정은 agent-host 작업 몫입니다(이 작업의 소유 경로 밖).
- UI poll이 한 번에 가져오는 채팅 item 수에 상한이 없습니다(`chat_since`). 부하가 크면 한 poll의 복사량이 커집니다. frame당 상한을 둘지는 UI 재설계와 agent-host 작업에서 정합니다.
- 부하 없는 같은 재생과의 비교(기준선)는 이 게이트가 내지 않습니다. 같은 장비에서 `cargo xtask replay run`으로 따로 잽니다.
- 메모리 판정은 원문 버퍼가 스스로 보고하는 길이(`raw_stats().len`)가 상한 이하인지만 봅니다. `RawBuffer::push`가 같은 lock 안에서 매번 상한으로 자르므로 이 값은 구조상 상한을 넘을 수 없어, "원문 상한 초과 0"은 측정 결과라기보다 그 구조의 확인입니다. 프로세스 메모리(채팅 목록, 디코더 줄 버퍼, 100 ms마다 만드는 원문 보기 표시 텍스트 복사, `Vec` 용량)는 재지 않습니다. 검증 기준 "메모리 상한 유지"를 실제로 재려면 측정 방법(예: 할당 계수기, phys_footprint)과 예산 key(`config/performance-budgets.yaml`, 보호 경로)가 필요합니다(두 번째 검토에서 확인).
