# 작업 보고서: XX.5.3 export background workload benchmark

- WBS: XX.5.3
- 작업명: export가 interaction T0\~T5 경로를 차단하지 않는 background workload benchmark를 추가합니다
- 상태: 부분 완료 (`[~]`) — 2026-12-01 통합 판정: 이 행의 구현은 끝났지만 선행 XVI.4.4이 `[x]`가 아닙니다. 그 조건이 풀리면 `[x]`. 구현 보고 당시 기록: 구현 완료 (`[x]` 후보, marker는 통합 때 정합니다) — background thread가 저장 View PNG export를 반복하는 동안 core
  replay의 interaction sample에 release gate를 적용하는 benchmark와 resource policy 확인을 더했고, 개발 장비 release 측정에서
  gate 위반 0이었습니다. 선행 XVI.4.4가 `[~]`라 계획서 §1.2 규칙 4에 따른 최종 marker는 통합 때 판정합니다.
- 선행: XVI.4.4 (`[~]`).
- 결정: [ADR-0142](../adr/ADR-0142-render-export-commands-writer-reconciliation-and-export-background-policy.md) 결정 6.

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, CPU export와 core replay. GPU 제출 없음).

## 변경 파일 목록

- `benchmarks/fixtures/tests/export_background_benchmark.rs`(신규) — 구성·policy 시험 1개(기본 실행), release 측정 1개(`--ignored`).
- `benchmarks/fixtures/Cargo.toml` — dev 의존 xtask(core replay runner)·stellar-ops(test-support)·stellar-diagnostics. `Cargo.lock`.
- `docs/adr/ADR-0142-…md` — 결정 6. `docs/task-reports/XX.5.3.md`(신규).

## 구현 요약

- interaction: `cargo xtask replay`와 같은 `run_replay`(T0 입력 → T1 hit test → T2 command → T3 layout → T4 scene·render graph,
  core에는 GPU 제출이 없어 T5 = T4). 가시 node 20,000 fixture, drag 시나리오, warm, sample 1,000.
- export: 같은 문서를 저장한 임시 프로젝트에서 `stellar render`·MCP와 같은 `render_view_png`(scene 변환 → 사전 진단 → CPU 렌더 →
  PNG encode)를 background thread가 끝없이 반복합니다. export가 한 번 끝난 뒤 측정을 시작하고 측정이 끝난 뒤 멈추므로 측정
  구간 전체와 겹칩니다.
- 판정: export 중 sample에 diagnostics `release_gate`(p50 ≤ 5, p95 ≤ 7, p99 ≤ 9, max ≤ 10 ms, sample ≥ 1,000)를 그대로 적용하고,
  export 없는 같은 재생도 재서 JSON에 함께 냅니다. 예산은 `config/performance-budgets.yaml`에서 읽고 바꾸지 않았습니다.
- policy 확인: export thread ≠ interaction thread, export 실패 0, warm cache 관측 일치, export 유무와 관계없이 재생 결과(scene
  hash·sample 수)가 같음.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-bench-fixtures --test export_background_benchmark` | 1 passed, 1 ignored(구성·policy, 가시 node 500) |
| `cargo test --release -p stellar-bench-fixtures --test export_background_benchmark -- --ignored --nocapture` | 통과, gate 위반 0 |
| `cargo clippy -p stellar-bench-fixtures --tests -- -D warnings` | 경고 0 |
| `cargo xtask validate-crate-graph`, `cargo xtask validate-dependencies` | 종료 코드 0 |

release 측정 결과(개발 장비, 다른 작업 빌드·시험이 함께 도는 부하 상태, 2026-11-24):

| | p50 | p95 | p99 | max | 통제 가능 상한 초과 |
|---|---:|---:|---:|---:|---:|
| export 없음 | 730 µs | 781 µs | 890 µs | 1,772 µs | 0 |
| export 중 | 677 µs | 743 µs | 982 µs | 2,603 µs | 0 |

- export: 1920×1080 PNG(1,036,174 bytes) 2회 완료, 측정 구간 안에서 끝난 export 0회(export 한 번이 재생 전체보다 길어 구간
  내내 진행 중이었습니다).

## 차이(작업 지시와 다른 점)

- GPU 제출(T5)과 GPU queue 경합은 재지 않았습니다. core replay에는 GPU 제출이 없고, 앱 runtime의 render thread 연결은 UI
  재설계 때입니다(ADR-0142 결정 6).

## 남은 위험 / 한계

- 기준 장비(M1 16GB)가 아니라 개발 장비 부하 상태 측정입니다. 기준 장비에서 같은 명령으로 다시 재야 합니다.
- export thread 수는 1개입니다. 동시에 여러 export를 돌리는 경우의 정책(동시 수 제한·QoS)은 정하지 않았습니다. 넘으면 그때
  더합니다(ADR-0142 Alternatives).
- 기본 `cargo test` 구성 시험은 debug build에서 export 한 번을 기다리므로 수십 초 걸릴 수 있습니다.
