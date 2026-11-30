# 작업 보고서: XXX.6.2 그래프 편집·활성 motion 프리뷰 중 캔버스 인터랙션 측정

- WBS: XXX.6.2
- 작업명: node 1,000개 그래프 편집과 활성 motion 프리뷰 중 캔버스 인터랙션의 아키텍처 6.2\~6.4 계약 측정.
- 상태: 부분 완료 (`[~]`) — headless 측정과 활성 motion 기준(256)은 정했고 개발 장비 release 측정은 예산 안입니다. 검증 열의
  `[REF-MAC]`(기준 장비 trace 판정, XVI.4.6)은 하지 않았습니다.
- 결정: ADR-0141 결정 5
- 선행: XXX.6.1, XVI.4.6(미완)

## 필수 실행 환경

- `REF-MAC`(판정), `DEV-MAC`(이번 측정).

## 변경 파일 목록

- `tests/integration/tests/prototype_interaction_budget.rs`(신규).
- `tests/integration/Cargo.toml`, `Cargo.lock`: 예산 reader용 `stellar-diagnostics` dev-dependency 한 줄.

## 구현 요약

- fixture: 정의 tree Frame 256개, 배경 binding 256개, MotionSpec 4개(대상 64개씩) → projection node 1,289개. scene은 Frame
  2,000개 격자 + 큰 컴포넌트 인스턴스 하나.
- 측정 네 가지: 그래프 편집 하나(속성 입력에 식 연결 plan → 원자 적용 → projection), 활성 motion 256개 프리뷰 tick, 프리뷰
  tick + 캔버스 hover hit test, 프리뷰 tick + 클릭 선택 해석. 30 tick마다 토글해 motion이 현재 값에서 재지정되며 계속 진행
  중입니다.
- 판정 값은 `config/performance-budgets.yaml`을 `stellar_diagnostics::budget`으로 읽습니다(예산 값을 시험에 따로 적지 않음).
  성능 예산 파일은 바꾸지 않았습니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-integration-tests --test prototype_interaction_budget` | 통과(fixture smoke 1개, 측정 1개 ignored). |
| `cargo test --release -p stellar-integration-tests --test prototype_interaction_budget -- --ignored --nocapture` | 통과. 아래 표. |

개발 장비 release, 시나리오마다 1,000 sample(다른 작업과 함께 실행 중):

| 시나리오 | p50 | p95 | p99 | max | 판정 상한 |
|---|---:|---:|---:|---:|---:|
| graph_edit | 336 µs | 601 µs | 631 µs | 708 µs | 10,000 µs(§6.4 단일 속성 변경) |
| preview_tick_active_motions | 208 µs | 218 µs | 233 µs | 333 µs | 1,000 µs(§6.2 Binding) |
| canvas_hover_during_preview | 208 µs | 220 µs | 227 µs | 248 µs | 8,000 µs(§6.4 hover) |
| canvas_click_select_during_preview | 208 µs | 214 µs | 225 µs | 282 µs | 8,000 µs(§6.4 hover) |

활성 motion 기준을 정한 측정(같은 fixture, Frame 수 = 활성 motion 수 이상): 64개 p99 117 µs, 512개 p99 458 µs, 1,024개 p99
1,184 µs(Binding 상한 초과). 기준 장비 여유를 두어 256으로 정했습니다(ADR-0141 결정 5.2).

## 차이(작업 지시와 다른 점)

- 캔버스 인터랙션은 hover·클릭 선택만 쟀습니다. 이동 drag·resize는 runtime 창 session fixture가 crate 안에만 있어 이 통합
  시험에서 만들지 않았습니다(같은 경로는 XII.10.43 캔버스 편집 replay가 잼).
- 기준 장비 판정은 하지 않았습니다.

## 남은 위험 / 한계

- 개발 장비 값입니다. 기준 장비(M1 16GB)에서 다시 재고 활성 motion 기준을 확인해야 합니다(XVI.4.6).
- 그래프 편집 비용은 transaction의 문서 snapshot 복제 때문에 문서 크기에 따라 늘어납니다(Frame 1,024개 fixture에서 p99
  3.7ms).
