# 작업 보고서: XXIX.6.7 스트리밍 부하 성능 게이트

- WBS: XXIX.6.7
- 작업명: 테스트 대역이 최대 속도로 출력하는 동안 캔버스 인터랙션 지연이 §6.2\~6.4 계약을 지키고, UI 스레드 단일 점유가 2 ms 이하이며, 원문 버퍼 상한으로 메모리가 제한되는지 측정하는 게이트 추가
- 상태: 부분 완료 (`[~]`) — 게이트(headless, 테스트 대역 + 제품 실행기 + core replay)와 판정 규칙은 끝났습니다. 검증 열은 `[REF-MAC]` 기준 장비 실행이고 이 작업은 DEV-MAC에서만 실행했습니다. DEV-MAC release 관찰은 측정 20개 모두 위반이었습니다(아래 "성능"). 선행 XXIX.6.2(앱 E2E)·XVI.4.6(기준 장비 runner)도 `[ ]`입니다.
- 결정: [ADR-0144](../adr/ADR-0144-release-inventory-checklist-conformance-streaming-gate.md) 결정 9·10, [ADR-0092](../adr/ADR-0092-agent-host-subscription-cli-core.md) 개정(2026-11-30, 원문 보기 준비를 수신처 lock 밖에서)
- 선행: XXIX.6.2, XVI.4.6

## 필수 실행 환경

- `REF-MAC` (검증 기준). 이 작업은 `DEV-MAC`(Apple M3 Max, 36 GiB, macOS 26B131)에서 구현·관찰만 했습니다.

## 변경 파일 목록

- `benchmarks/fixtures/src/agent_stream.rs`(신규) — 스트리밍 부하 harness: 테스트 대역을 제품 실행기(`preflight`·`launch`)로 실행, 제품 수신처 `SessionOutput`, UI poll handle, 원문 보기 worker handle, 시험용 in-process 출처.
- `benchmarks/fixtures/src/lib.rs`(module 등록), `benchmarks/fixtures/Cargo.toml`·`Cargo.lock`(`stellar-agent-host`·`stellar-local-ipc` 의존 등록).
- `tools/xtask/src/release_streaming.rs`(신규), `tools/xtask/src/release_streaming/tests.rs`(신규) — `cargo xtask release-streaming-gate`.
- `tools/xtask/src/lib.rs`(module 등록 한 줄), `tools/xtask/src/commands.rs`(명령 등록).
- `docs/task-reports/XXIX.6.7.md`(신규).
- 후속 수정(2026-11-30, ADR-0092 개정): `crates/agent-host/src/raw.rs`·`output.rs`·`tests/raw_buffer.rs`(원문 보기 표시 텍스트를 lock 밖에서 준비, 수신처 lock 점유 계측), `benchmarks/fixtures/src/agent_stream.rs`·`tools/xtask/src/release_streaming.rs`·`tools/xtask/src/release_streaming/tests.rs`(lock 점유 관찰값), ADR-0092·ADR-0144, 이 보고서, XXIX.2.12 보고서.

## 구현 요약

- **부하**: 시나리오·보기 모드마다 테스트 대역(`stellar-agent-host-test-cli`)을 새로 띄웁니다. 대역은 agent-host 디코더 fixture(`codex-exec-jsonl/normal.jsonl`)를 1 MiB 단위로 이어 붙인 파일을 64 KiB 조각으로 최대 속도로 씁니다(기본 65,536 단위). 출력은 제품 수신처 `SessionOutput`(원문 버퍼 8 MiB + 디코더 + 채팅 목록)이 reader 스레드에서 받습니다. 대역 서명 확인은 정해 둔 결과(`TestDoubleVerifier`)로 대신합니다.
- **인터랙션**: 부하가 시작된 뒤 core replay(XVI.2.2: 문서 command → layout → scene → render graph, 가시 node 2만 fixture, 시나리오당 sample 1,000, warm cache)를 메인 스레드에서 실행합니다. core replay가 실행하는 10개 시나리오(pan, zoom, drag, resize, rotate, hover, select, variant-change, undo, redo)가 기본입니다.
- **UI 스레드**: 120 Hz로 frame마다 UI 일(새 채팅 item `chat_since`, 신호 `take_signals`, 원문 통계 `raw_stats`)을 하고 한 번의 시간을 잽니다. 재생 전부터 끝까지 poll합니다.
- **보기 모드**: `chat`(원문 보기 닫힘), `raw`(worker가 100 ms마다 원문 보기 표시 텍스트 준비, ADR-0005 §6).
- **판정**(`judge`): 재생 결과 release gate(p50 5 ms·p95 7 ms·p99 9 ms·통제 가능 상한 10 ms·sample 1,000)와 Hover·Select §6.4 상한 8 ms, UI 한 번 ≤ `thread_occupancy_max_us`(2 ms), 모든 poll에서 원문 길이 ≤ 상한, 재생하는 동안 무수신 구간 > 100 ms 0, 측정 끝까지 출력 지속, 디코더 실패 0. 기준값은 `config/performance-budgets.yaml`에서 읽고 기존 `release_gate`를 씁니다.
- **수신 정지 측정**: 수신처 앞 sink(`ReceptionClock`)가 조각 하나를 수신처가 처리한 뒤마다 시각을 적고, 연속한 두 조각 처리 끝 사이를 무수신 구간으로 잽니다. reader가 수신처 lock을 기다리는 동안 pipe를 읽지 않으므로 그 시간이 그대로 나타납니다. 측정 구간은 재생 시작부터 끝까지이고, 끝날 때 진행 중인 구간도 셉니다.
- **결과**: 표준 출력 요약과 `--out` JSON(`stellar.streaming-gate-result.v1`, 개수·시간만, 출력 내용·경로 없음). JSON은 보기 모드마다 부하 중 인터랙션 결과를 core replay와 같은 표준 성능 결과(`stellar.performance-result.v2`: 환경·fixture hash·profile·시나리오 통계·release gate, 같은 writer)로 담고, 측정마다 UI poll·원문 버퍼·수신·디코더·원문 보기 준비 값, 재생하는 동안 수신처 lock 한 번 점유 최대(`lock_hold_max_ns`, 기다린 시간 제외, 관찰값이고 판정하지 않음)와 게이트 위반을 따로 담습니다. 환경을 읽지 못하면 오류로 끝납니다. `--gate`면 위반 시 종료 65입니다. `--double`이 없으면 xtask와 같은 profile로 대역을 빌드합니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p xtask --lib release_streaming` | 4 passed, 0 failed |
| `cargo test -p stellar-bench-fixtures --lib agent_stream` | 4 passed, 0 failed |
| `cargo clippy -p xtask -p stellar-bench-fixtures --all-targets -- -D warnings` | 경고 0 |
| `cargo xtask release-streaming-gate --scenario pan --scenario hover --samples 200 --size 2000`(debug, 실제 대역) | 측정 4개, 위반 10건(`raw` 모드 수신 정지 2회씩 포함), 종료 0(debug: 판정 근거 아님, 비판적 검토 뒤 다시 실행) |
| `cargo run --release --locked -p xtask -- release-streaming-gate --out <scratch>/stream-release.json`(release, 실제 대역, 기본 설정, 원문 보기 준비를 lock 밖으로 옮긴 뒤 2026-11-30 다시 실행) | 측정 20개, 위반 28건, 종료 0(`--gate` 없음) |
| `cargo test -p stellar-agent-host --test raw_buffer -- --nocapture`(debug·`--release`) | 4 passed. 원문 보기 준비 중 lock 한 번 점유 최대 debug 10\~61 µs, release 56 µs(기준 2 ms) |
| `target/release/xtask replay record variant-change` → `replay run`(부하 없는 기준선) | variant-change p50 25.9 ms, p99 32.3 ms |
| 최종 검증(`check-core` 등) | lane 결과 보고에 기록 |

## 테스트

- `gate_measures_interaction_ui_memory_and_reception_under_load`: in-process 출처로 pan·hover × chat·raw 4개 측정. 측정마다 sample ≥ 요청 수, UI poll > 0, 채팅 item > 0(디코드 경로가 부하에 있음), 원문 상한 초과 0, 수신 > 0, 측정 끝까지 출력 지속, 디코더 실패 0, raw 모드에서만 원문 보기 준비, lock 점유 관찰값 > 0. sample 20개는 release gate 최소 sample 수보다 적어 위반으로 나옴(판정이 sample 수를 봄). JSON schema 이름·측정 수.
- `judge_rules`: 통과 측정은 위반 0, UI 점유·원문 상한·수신 정지·부하 밖 측정·통제 가능 상한이 각각 위반, Hover는 8 ms 상한을 따로 보고 Pan은 같은 값이 통과, lock 점유 관찰값은 판정하지 않음.
- `gate_measures_interaction_ui_memory_and_reception_under_load`의 결과 JSON 확인: 보기 모드마다 표준 성능 결과 하나(환경 field, `Debug` 표현 없음), 측정마다 스트리밍 값(`lock_hold_max_ns` 포함).
- `short_stream_is_reported_as_measurement_outside_load`, `supported_scenarios_follow_core_replay`.
- bench: `body_unit_repeats_the_decoder_fixture_and_decodes_without_failure`, `stopping_a_running_load_reports_it_was_alive`, `reception_clock_counts_gaps_between_processed_chunks`(구간 시작·진행 중 구간·끝난 출력 제외), `raw_view_preparation_does_not_hold_the_receiver_lock`(상한이 찬 부하에서 원문 보기를 한 번 준비하는 동안의 lock 점유 최대와 reader 쪽 무수신 구간이, reader를 멈춘 뒤 따로 잰 같은 내용의 표시 텍스트 변환 한 번 시간의 절반 미만). 고치기 전 코드(lock 안 변환)에서는 lock 점유 최대가 변환 시간과 같아(debug 146\~148 ms, 변환 145 ms) 5회 모두 실패합니다. 기준을 준비 호출 전체 시간으로 두면 안 됩니다. in-process reader는 조각 사이에 쉬지 않아 준비 호출이 lock을 얻기까지 수 초를 기다릴 수 있고(관찰 2.5\~39 s), 그 대기가 기준에 들어가 고치기 전 코드에서도 4회 모두 통과했습니다(반박 검토에서 확인하고 기준을 바꿈). 이 시험은 고치기 전 동작을 고정하던 `lock_held_by_raw_view_preparation_shows_as_a_reception_gap`을 대신합니다.
- agent-host: `raw_view_preparation_keeps_receiver_lock_short_while_output_overflows`(`crates/agent-host/tests/raw_buffer.rs`, 상한을 넘는 stderr 출력이 흐르는 동안 표시 텍스트를 4회 이상 준비해도 lock 한 번 점유 최대 ≤ 2 ms). 고치기 전 코드에서는 146.8 ms로 실패합니다.

## 성능

DEV-MAC(Apple M3 Max, 36 GiB) release build 관찰입니다. 원문 보기 표시 텍스트 준비를 수신처 lock 밖으로 옮긴 뒤(ADR-0092 개정) 2026-11-30에 다시 잰 값입니다. 측정 때 load average는 약 4\~5였습니다. 부하 상태는 관찰일 뿐 판정 근거가 아닙니다(release 근거는 `REF-MAC` 결과).

| 측정 | 인터랙션 p50 / p99 / max | UI poll 최대 | 무수신 최대 | lock 점유 최대 | 원문 보기 준비 최대 | 원문 최대 / 상한 |
|---|---|---|---|---|---|---|
| pan/chat | 1.41 / 1.58 / 2.4 ms | 1,039.9 ms | 2.2 ms | 2.2 ms | — | 8 MiB / 8 MiB |
| pan/raw | 1.41 / 1.62 / 2.2 ms | 669.8 ms | 4.1 ms | 4.1 ms | 533.3 ms | 8 MiB / 8 MiB |
| hover/chat | 0.25 / 0.27 / 1.7 ms | 640.2 ms | 0.8 ms | 0.65 ms | — | 8 MiB / 8 MiB |
| hover/raw | 0.25 / 0.26 / 1.7 ms | 842.6 ms | 0.8 ms | 0.65 ms | 1,418.9 ms | 8 MiB / 8 MiB |
| variant-change/chat | 24.1 / 29.1 / 32.5 ms | 852.9 ms | 2.8 ms | 2.8 ms | — | 8 MiB / 8 MiB |
| variant-change/raw | 24.1 / 28.6 / 31.4 ms | 1,120.4 ms | 2.4 ms | 2.4 ms | 1,138.5 ms | 8 MiB / 8 MiB |
| undo/raw | 0.78 / 0.97 / 1.7 ms | 1,366.7 ms | 1.0 ms | 0.89 ms | 942.2 ms | 8 MiB / 8 MiB |
| redo/raw | 0.78 / 0.82 / 1.1 ms | 850.3 ms | 1.2 ms | 1.2 ms | 819.0 ms | 8 MiB / 8 MiB |

- 20개 측정 모두 원문 버퍼 상한(8 MiB)을 지켰고, 무수신 구간이 100 ms를 넘은 적이 없으며, 디코더 실패 0, 측정 끝까지 출력이 이어졌습니다. 위반 28건은 UI poll 단일 점유 20건과 variant-change 인터랙션 계약 8건입니다.
- 무수신 최대는 `raw` 모드 0.82\~4.1 ms, `chat` 모드 0.72\~2.8 ms로 두 모드가 같은 범위입니다. 고치기 전 관찰(같은 날 앞 실행, load average 약 33\~49)에서는 `raw` 모드가 21\~80 ms로, 원문 보기 준비가 lock을 잡고 변환하는 동안 reader가 멈췄습니다. 이제 원문 보기 준비는 reader를 멈추지 않습니다.
- 수신처 lock 한 번 점유 최대는 20개 측정 모두 0.65\~4.1 ms입니다(reader 조각 처리, UI poll, 원문 보기 snapshot 모두, 기다린 시간 제외). 무수신 최대가 lock 점유 최대와 거의 같아, 가장 긴 lock 점유는 reader 자신의 조각 처리(디코드 포함)입니다.
- 인터랙션은 variant-change 두 측정만 release gate를 넘었습니다. 같은 장비의 부하 없는 core replay 기준선도 variant-change p50 25.9 ms, p99 32.3 ms라, 이 위반은 스트리밍 부하가 아니라 그 엔진 경로 비용입니다.
- UI poll 최대는 20개 측정 모두 2 ms를 넘었습니다(292 ms\~1.35 s, 두 모드 모두). lock 점유 최대가 4.1 ms 이하이므로 UI poll 시간 대부분은 lock을 얻기까지 기다린 시간입니다. 측정 하나의 poll 수도 4\~673회로 120 Hz보다 훨씬 적습니다. 원문 보기 준비 호출 시간(235 ms\~1.42 s)도 lock 밖 변환(약 20\~25 ms)보다 훨씬 길어, 대부분 snapshot을 만들려고 lock을 기다린 시간입니다.
- 원인은 경합으로 추정합니다. reader는 pipe가 늘 차 있어 조각 처리(디코드 포함 약 0.5\~0.7 ms) 사이에 lock을 곧바로 다시 잡고, std `Mutex`는 기다린 순서를 보장하지 않습니다. 저장소에 남기지 않은 임시 측정(release, in-process, load average 약 3)에서 reader가 조각 사이에 쉬지 않으면 UI 대기 최대 2.7 s·lock 점유 최대 1.9 ms였고, 조각 사이에 20 µs를 두면 UI 대기 최대 29 ms였습니다. 위 표의 실행과 고치기 전 관찰은 부하 조건이 달라 서로 비교하지 않습니다. 대신 같은 조건에서 고치기 전 코드와 고친 코드를 번갈아 잰 비교(반박 검토, DEV-MAC release, hover·pan × chat·raw, 각 2회, load average 약 2\~6)에서 `chat` 모드 UI poll 최대는 고치기 전 181\~910 ms, 고친 뒤 288 ms\~1.0 s로 둘 다 2 ms를 크게 넘었고, `raw` 모드 무수신 최대는 고치기 전 20.6\~21.3 ms에서 고친 뒤 1.0\~3.2 ms로 줄었습니다. UI poll이 lock을 오래 기다리는 경합은 이번 수정 전부터 있었습니다.
- 처음 구현은 수신 정지를 UI poll 쪽(받은 byte 증가)에서 쟀습니다. UI poll도 같은 lock을 기다리므로 lock 때문에 막힌 수신 정지를 볼 수 없었습니다. debug build에서 원문 보기 준비가 3.3 s 걸린 측정이 정지 0으로 나왔습니다. 이전 보고서의 수신 정지 값(`raw` 모드 최장 159 ms)은 그 방식으로 잰 것이라 이 표로 바꿨습니다.

## 차이(작업 지시와 다른 점)

- 검증 열의 "스트리밍 중 인터랙션 trace"는 앱(AppKit 입력 → runtime) trace가 아니라 core replay trace입니다. 셸 UI가 지워졌고(ADR-0098) 사용자 방향상 셸을 만들지 않으므로, UI 스레드는 UI가 frame마다 할 일(증분 가져오기)을 하는 스레드로 대신했습니다. 앱 E2E 측정은 선행 XXIX.6.2 뒤입니다.
- 원문 보기 열림 상태를 별도 보기 모드로 넣었습니다(계획 문구에 없지만 원문 보기 준비가 같은 수신처를 씀).
- 게이트 harness는 디코더 종류를 고르므로 `benchmarks/fixtures`에 두었습니다. `tools/` 아래에 두면 XXIX.6.6 출력 격리 검사(디코더 이름이 agent-host 밖에 없음)에 걸립니다(ADR-0144 결정 9).

## 남은 위험 / 한계

- 기준 장비(`REF-MAC`) release build 실행과 그 결과의 판정이 남았습니다. 지금 DEV-MAC 관찰로는 게이트가 통과하지 않습니다.
- 원문 보기 표시 텍스트 준비는 수신처 lock 밖으로 옮겼습니다(2026-11-30, ADR-0092 개정). UI poll은 여전히 수신처 lock을 기다리고, lock 점유 최대(4.1 ms)보다 훨씬 오래(관찰 최대 1.35 s) 기다립니다. reader가 조각 처리 사이에 lock을 곧바로 다시 잡는 경합으로 추정합니다("성능"). UI가 수신처 lock을 기다리지 않는 증분 전달이나 stdout 디코드를 수신처 lock 밖으로 옮기는 수정이 남았고 agent-host 후속 작업 몫입니다. 이 수정 전에는 판정 (b) UI 스레드 단일 점유가 DEV-MAC에서도 통과하지 않습니다.
- UI poll이 한 번에 가져오는 채팅 item 수에 상한이 없습니다(`chat_since`). 부하가 크면 한 poll의 복사량이 커집니다. frame당 상한을 둘지는 UI 재설계와 agent-host 작업에서 정합니다.
- 부하 없는 같은 재생과의 비교(기준선)는 이 게이트가 내지 않습니다. 같은 장비에서 `cargo xtask replay run`으로 따로 잽니다.
- 메모리 판정은 원문 버퍼가 스스로 보고하는 길이(`raw_stats().len`)가 상한 이하인지만 봅니다. `RawBuffer::push`가 같은 lock 안에서 매번 상한으로 자르므로 이 값은 구조상 상한을 넘을 수 없어, "원문 상한 초과 0"은 측정 결과라기보다 그 구조의 확인입니다. 프로세스 메모리(채팅 목록, 디코더 줄 버퍼, 100 ms마다 만드는 원문 보기 표시 텍스트 복사와 그동안 snapshot이 잡은 block, `Vec` 용량)는 재지 않습니다. 검증 기준 "메모리 상한 유지"를 실제로 재려면 측정 방법(예: 할당 계수기, phys_footprint)과 예산 key(`config/performance-budgets.yaml`, 보호 경로)가 필요합니다(두 번째 검토에서 확인).
