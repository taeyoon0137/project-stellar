# 작업 보고서: IX.11.12 Text paragraph 속성의 CSS 의미

## WBS

- WBS: IX.11.12
- 작업명: text layout의 `line-height`를 inline box마다 half-leading으로 해석, root inline box strut, run `letter-spacing` 연결
- 상태: 부분 완료 (`[~]`) — 2026-11-24 partial-sweep: 앱 그리기 경로가 문단 strut·run letter-spacing·line-height를 엔진에 넘겨 이 행의 남은 범위는 끝났습니다. 선행 IX.11.11·IX.11.21이 `[~]`라 `[x]`로 올리지 않습니다(아래 "작업 (2026-11-24, partial-sweep)"). 이전 기록: 부분 완료 (`[~]`) — text 엔진(`stellar_text`)의 줄 상자·strut·letter-spacing과 fixture는 들어왔습니다. 앱 그리기 경로(runtime)가 문단 typography strut와 run letter-spacing을 엔진에 넘기는 연결은 남았습니다(아래 "차이").
- 결정: [ADR-0075](../adr/ADR-0075-css-property-registry.md) 개정 결정 12.

## 필수 실행 환경

- `DEV-MAC`.

## 변경 파일

- `crates/text/src/text_layout.rs`: inline box마다 자기 글꼴 metric과 자기 line-height로 half-leading을 적용하는 `line_box`, root inline box `Strut`, `lay_out_paragraph_with_strut`(기존 `lay_out_paragraph`는 기본 strut로 위임), fixture 4개.
- `crates/text/src/paragraph.rs`: `ShapedParagraph::with_letter_spacing`(run style별 CSS letter-spacing, grapheme 단위, glyph·segment advance 동시 갱신).
- `crates/text/tests/golden/logical_layout_v1.txt`: 글꼴이 섞인 줄의 X.10 golden 갱신(이유는 아래).
- `docs/adr/ADR-0075-css-property-registry.md`: 개정 결정 12와 개정 Consequences·호환성.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-text` | 113 passed(lib), 실패 0 |
| `cargo clippy -p stellar-text --all-targets` | 경고 0 |

## 완료 기준 대비

| 기준 | 상태 |
|---|---|
| 배율·고정 길이 혼합 크기 run line box fixture(`line-height: 20px`에 10px·40px run → 20px보다 큼) | `mixed_size_runs_use_their_own_half_leading_css_line_box`: 고정 20px → 1856 subpixel(29px), 배율 1.5 Latin·CJK → 1618 > 1536, 배율 2 10px·40px |
| 문단 글꼴보다 작은 run만 있는 줄의 strut 높이 fixture | `strut_from_paragraph_typography_sets_the_minimum_line_box`: 40px strut에 10px run만 있는 줄 = 2560 |
| run별 letter-spacing fixture | `run_letter_spacing_adds_after_each_character_unit`: run 0 px, run 1 em, ligature cluster는 grapheme 수만큼 |
| 단일 크기 문단 결과 불변 test | `single_size_paragraphs_keep_previous_line_boxes`(10·16·40px × 세 모드), 기존 `line_height_modes_fixture`의 단일 크기 기대값 그대로 |
| 바뀐 X.10 golden은 이유와 함께 갱신 | 아래 |

## golden 갱신 이유

- 바뀐 것은 글꼴이 섞인 줄뿐입니다(Latin 기본 face의 strut와 CJK·emoji fallback run). 이전 규칙은 줄의 최대 ascent·최소 descent·최대 line gap을 따로 모아 더했고, CSS는 inline box마다 자기 gap의 half-leading을 더한 뒤 baseline 위·아래 최댓값을 더합니다.
  - Latin 16px + CJK 16px `normal` 줄: 1208 → 1157(위 901 + 51, 아래 Latin 205).
  - CJK만 있는 줄: 1126 → 1157. root inline box strut(문단 첫 사용 가능 글꼴 = Latin)의 depth 205가 항상 들어갑니다.
  - emoji 혼합 한 줄: 1331 → 1229.
- 크기와 글꼴이 하나인 case의 digest는 바뀌지 않았습니다.

## 차이

- runtime(`crates/runtime/src/canvas/text/document.rs`)이 `ResolvedTextStyle::letter_spacing`을 `with_letter_spacing`에, 문단 typography의 strut를 `lay_out_paragraph_with_strut`에 넘기는 연결은 이 lane 소유 밖입니다. 그 전까지 앱 그리기는 첫 span 기본 strut를 쓰고 letter-spacing을 적용하지 않습니다.
- 작업 정의의 소유 경로 `crates/layout/src/text*`에 해당하는 파일이 없어, 행 정의가 가리키는 `crates/text/src/text_layout.rs`와 letter-spacing을 넣을 `crates/text/src/paragraph.rs`(메서드 하나)를 고쳤습니다. 이 crate를 소유한 다른 lane은 없습니다.
- 브라우저 실측 비교는 하지 않았습니다. 값은 CSS 2 §10.8 산술로 고정했습니다.

## 남은 위험

- strut를 항상 넣어 fallback 글꼴만 있는 줄도 기본 글꼴의 ascent·depth를 최소로 가집니다(CSS 의미). 앱 화면에서 해당 줄 높이가 커집니다.
- letter-spacing에서 ligature를 끄지 않아 ligature glyph 모양은 그대로이고 폭만 CSS와 같습니다.

## 작업 (2026-11-24, partial-sweep): 앱 그리기 경로의 strut·letter-spacing·line-height 연결

### 한 일

- 결정: [ADR-0146](../adr/ADR-0146-partial-rows-user-lease-judgement-and-text-engine-inputs.md) 결정 5·6.
- text 엔진 요청: `ParagraphInput`·`ParagraphSpec`에 문단 root inline box style(`strut_style`), `TextStyleSpec`에 CSS
  `letter_spacing`을 더했습니다(`crates/text/src/{paragraph,incremental,cache}.rs`). strut style이 shaping 결과의 기본
  metric(빈 줄 높이, 줄마다의 최소 inline box)을 정하고, letter-spacing은 `with_letter_spacing`으로 shaping 결과에 더합니다.
  두 값은 shaping cache key와 검증 값에 들어가 바뀐 paragraph만 다시 계산합니다. 둘 다 기본값이면 이전 결과와 같습니다.
- 앱 그리기 경로(`crates/runtime/src/canvas/text/document.rs`): 문단 typography를 run 없이 해석한 style을 strut style로
  넘기고, run마다 해석한 `letter-spacing`을 style 표에 넣습니다. 문단 줄 높이는 `ParagraphStyle.line_height`가 `Auto`가 아니면
  그 값, 아니면 문단 root typography의 CSS `line-height`입니다. run typography의 `line-height`가 문단 값과 다르면 엔진이
  표현하지 못하므로 이전처럼 그 Text를 이 경로로 그리지 않습니다. strut 전용 style은 글자 색 판정에 넣지 않습니다.

### 실행한 검증

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-text --lib` | 120 passed |
| `cargo test -p stellar-runtime --lib canvas::text` | 22 passed |
| `cargo clippy -p stellar-text -p stellar-runtime --all-targets --locked -- -D warnings` | 경고 0 |

| 검사 | 결과 |
|---|---|
| 증분 엔진: strut style을 첫 span style로 명시하면 결과 같음, 40px strut가 10px run 줄을 키움, 같은 요청 재계산 0, letter-spacing 2px이 글자 2개 줄 폭을 4px 늘림(`strut_style_and_letter_spacing_reach_the_layout_and_the_cache_keys`) | 통과 |
| 앱 그리기: run letter-spacing 3px이 폭 6px, `line-height: 50px`이 줄 높이 50px, 문단 40px strut가 10px run 줄을 10px 문단보다 2배 넘게 키움, run line-height가 다르면 그리지 않음(`letter_spacing_line_height_and_paragraph_strut_reach_the_drawn_text`) | 통과 |
| 단일 크기 문단 결과 불변(기존 X.10 golden·`initial_style_text_is_drawn_with_the_default_chain`) | 통과, golden 변경 없음 |

### 남은 조건

- 이 행의 남은 범위(앱 그리기 경로 연결)는 끝났습니다. 선행 IX.11.11·IX.11.21이 `[~]`라 계획 1.2 규칙 4에 따라 `[~]`이고,
  두 선행이 `[x]`가 되면 이 커밋을 근거로 `[x]`입니다.
- 브라우저 실측 비교는 하지 않았습니다(행 검증 열에 없음).
- 이 보고서를 담은 `Task(IX.11.12)` 커밋(브랜치 `lane/partial-sweep`)이 근거 커밋입니다.
