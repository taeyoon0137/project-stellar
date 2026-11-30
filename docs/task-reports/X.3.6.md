# 작업 보고서: X.3.6 baseline 정렬과 bottom edge fallback

- WBS: X.3.6
- 작업명: baseline alignment hook을 추가하고 Text baseline이 없는 node는 bottom edge fallback을 사용
- 상태: 완료 (`[x]`) — 2026-11-24 partial-sweep: 선행 X.10.4가 끝났고 실제 text 엔진 fixture로 mixed text/image를 확인했습니다(아래 "확인 (2026-11-24, partial-sweep)"). 이전 기록: 부분 완료 (`[~]`) — 2026-11-23 plan-revision 계획서 판정: 선행 X.10.4(`[~]`)가 `[x]`가 아님(계획 1.2 규칙 4). 보고 당시 기록: 완료 (`[x]`)
- 결정: ADR-0076 결정 6(X.10.4·X.3.6 항목)
- 선행: X.3.2(`[x]`), X.10.4(이 lane 커밋 `55a2edb1`, layout 쪽 hook·전파 완료. `stellar-text` 구현체 연결은 X.10.4
  보고서의 남은 항목)

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, 로컬 검증). 기대값 생성만 로컬 Google Chrome 157.0.8103.79(headless)를 썼습니다.

## 변경 파일 목록

- `crates/layout/src/flex.rs` — `align-items`·`align-self: baseline`(row container), line 공유 baseline·line cross 크기,
  container 첫 baseline, column container에서는 시작 쪽.
- `crates/layout/src/input.rs` — flex의 baseline 정렬 수락(grid item baseline은 계속 `Unsupported`).
- `crates/layout/tests/css/{definitions.py,expected.json}` — baseline fixture 10개(`flex/baseline-*`).
- `docs/task-reports/X.3.6.md`(신규).

## 구현 요약

- row container의 line마다 baseline 정렬 item의 첫 baseline(없으면 border box 아래 변 = bottom edge fallback)을 공유
  baseline에 맞춥니다. line cross 크기는 다른 item의 바깥 cross 크기와 최대 ascent + 최대 descent 중 큰 값입니다
  (CSS Flexbox §9.4 8, §9.6).
- container 첫 baseline은 첫 줄에 baseline 정렬 item이 있으면 공유 baseline, 없으면 첫 item의 baseline(없으면 아래 변)입니다.
  중첩 container(block·flex·grid item)의 baseline이 바깥 정렬로 이어집니다.
- column container의 cross 축(가로)에는 가로 baseline이 없어 `baseline`은 시작 쪽입니다(Chromium 157 fixture로 확인).
- Text baseline은 측정 hook(X.10.4)에서, 고정 intrinsic 콘텐츠 baseline은 입력에서 옵니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `python3 crates/layout/tests/css/generate.py` | fixture 197개(flex 100, grid 56, positioning 33, block 8) 생성 |
| `cargo test -p stellar-layout` | 전부 passed, 0 failed |
| `cargo clippy -p stellar-layout --all-targets -- -D warnings` | 경고 0 |

| 검사 | 결과 |
|---|---|
| mixed text/image fixture(`flex/baseline-mixed-text-image`: baseline 없는 이미지·box는 아래 변) | Chromium과 일치 |
| Stack baseline fixture(`flex/baseline-text-items`, X.10.4와 공유) | 일치 |
| 일부 item만 baseline(`flex/baseline-align-self-subset`), item padding, 중첩 flex·block·grid item, wrap 두 줄, container baseline의 바깥 전파, column 시작 쪽 | 10개 모두 일치 |
| 기존 fixture 187개 | 계속 일치 |

## 차이(작업 지시와 다른 점)

- 없음.

## 남은 위험 / 한계

- `last baseline`, `wrap-reverse` container의 baseline 정렬(마지막 baseline 의미), grid item baseline은 받지 않거나
  첫 baseline으로만 다룹니다(grid는 `Unsupported`).

## 확인 (2026-11-24, partial-sweep): 실제 text 엔진으로 mixed text/image

### 한 일

- 이 행을 막던 선행 X.10.4의 남은 항목(`stellar-text` 구현체 연결)이 runtime `canvas::layout_text` hook(ADR-0134 결정 1)으로
  해소되었고, 같은 날 X.10.4 커밋이 실제 text 엔진 결과로 baseline 정렬을 확인하는 fixture를 더했습니다
  (`crates/runtime/src/canvas/layout_text/tests.rs` `baseline_flex_row_aligns_text_baselines_and_an_image_bottom`). 그
  fixture가 이 행의 검증 열(mixed text/image)도 확인합니다. 이 커밋은 코드를 바꾸지 않습니다.

### 실행한 검증

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-runtime --lib baseline_flex_row`(샌드박스 해제, macOS 시스템 글꼴) | 1 passed |

| 검사 | 결과 |
|---|---|
| 16px·32px Text의 첫 baseline이 한 줄, baseline 없는 Image의 아래 변이 같은 줄(bottom edge fallback) | 통과 |
| layout 엔진의 baseline hook·fallback 단위 시험(앞 절) | 통과(기존) |

### 남은 조건

- 행 지시와 검증 열을 채웠고 선행 X.3.2·X.10.4가 `[x]`입니다(X.10.4는 같은 브랜치 `Task(X.10.4)` 커밋).
- 이 보고서를 담은 `Task(X.3.6)` 커밋(브랜치 `lane/partial-sweep`)이 근거 커밋입니다.
