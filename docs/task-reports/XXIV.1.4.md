# 작업 보고서: XXIV.1.4 `render`·`export` 명령

- WBS: XXIV.1.4
- 작업명: Phase XX 이후 `render/export` 명령을 추가합니다
- 상태: 구현 완료 (`[x]` 후보, marker는 통합 때 정합니다) — `stellar render`(저장 View → PNG·SVG 파일)와 `export` 명령 체계
  (`png|svg|web|styles|swiftui|appkit|compose`, `--out-dir` 생성 파일 쓰기)를 같은 ops 함수로 묶고 golden output 시험을
  더했습니다. 선행 Phase XX에는 `[~]` 행(XX.3.4, XX.4.2\~XX.4.4)과 UI 행(XX.5.1)이 남아 있어 계획서 §1.2 규칙 4에 따른
  최종 marker는 통합 때 판정합니다.
- 선행: Phase XX (PNG XX.2 `[x]`, SVG XX.3.1\~XX.3.3 `[x]`, XX.3.4·XX.4.x `[~]`).
- 결정: [ADR-0142](../adr/ADR-0142-render-export-commands-writer-reconciliation-and-export-background-policy.md) 결정 1·2·3.

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, CLI in-process 실행 시험).

## 변경 파일 목록

- `crates/ops/src/export_view.rs`(신규) — PNG·SVG 공용 준비 `prepare_view`, `ViewExportRequest`, `ViewExportError`,
  `SkippedNode`, generation asset source. 형식 차단 거부 문장에 node·기능 이름을 담습니다.
- `crates/ops/src/export_png/view.rs` — 준비를 `prepare_view`로 옮기고 PNG 옵션·렌더·저장만 남김. `ViewPngError::into_prepare`.
  `export_png/view/tests.rs`는 import 한 줄.
- `crates/ops/src/export_svg.rs`, `export_svg/tests.rs`, `export_svg/golden-plain-x2.svg`(신규) — `render_view_svg`,
  `export_view_svg`, `ViewSvgError`.
- `crates/ops/src/export_files.rs`, `export_files/tests.rs`(신규) — `CodeTarget`, `code_files`, `write_code_files`.
- `crates/ops/src/export_native.rs` — 생성 옵션을 `apple_options`로 모으고 `NativeTarget::file_path` 추가.
- `crates/ops/src/lib.rs` — module 등록 세 줄.
- `tools/stellar-cli/src/render.rs`, `render/tests.rs`, `render/golden-plain-x2.png`(신규) — 인자 해석 하나, 준비 실패 분류
  `prepare_error`, `render`·`export png|svg`.
- `tools/stellar-cli/src/export_svg.rs`(신규) — SVG 실행과 결과 JSON.
- `tools/stellar-cli/src/export_png.rs` — 인자 해석을 `render`로 옮기고 PNG 실행만 남김.
- `tools/stellar-cli/src/export.rs`, `export/tests.rs`(신규) — `export` 하위 명령 dispatch, 공용 `parse_view_args`·
  `native_target`, `--out-dir` 생성 파일 쓰기, 옛 이름 별칭 `run_alias`.
- `tools/stellar-cli/src/export_native.rs`, `export_styles.rs` — 공용 인자 해석 사용, `png` 분기를 `export.rs`로 옮김.
- `tools/stellar-cli/src/cli.rs`, `lib.rs`, `tests/fixtures/help.txt` — `render`·`export` 등록과 도움말.
- `docs/guides/stellar-cli.md` — 명령 표, "이미지 렌더와 내보내기 명령" 절, 로드맵 행.
- `docs/adr/ADR-0142-…md`(신규), `docs/task-reports/XXIV.1.4.md`(신규).

## 구현 요약

- `stellar render <경로> <문서> <View> --output <파일> [--format png|svg] [--scale] [--profile] [--background]
  [--accept-issues] [--omit-skipped]`. 형식은 `--format` 또는 확장자. `export png|svg`는 형식을 고정한 같은 해석·실행입니다.
- 준비(scene 변환·입력 고정·사전 진단·진행 허가)는 `export_view::prepare_view` 하나이고 PNG·SVG가 함께 씁니다. PNG는 CPU
  target, SVG는 export crate SVG writer, 저장은 둘 다 atomic 쓰기입니다.
- 래스터 경계 rasterizer가 headless에 없어 shadow·blur·blend View는 SVG `svg-rejected`, PNG `png-unsupported`로 실패하고
  파일을 쓰지 않습니다. headless Text는 빠진 node(`*-skipped-nodes`, `--omit-skipped`로 확인)입니다.
- `export web|styles|swiftui|appkit|compose`는 `--out-dir`이 없으면 기존 JSON 출력, 있으면 같은 ops 결과를 생성 파일
  집합으로 사용자 파일 보존 규칙(XXII.5.2)에 따라 씁니다. 옛 `export-web`·`export-styles`는 같은 실행 경로의 별칭입니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-ops --lib export_` | 통과(export_svg 4, export_files 4, export_png·view 기존 시험 포함) |
| `cargo test -p stellar-cli` | 통과(unit 41: render 3·export 3 포함, 통합 시험 전체, help snapshot 갱신) |
| `cargo clippy -p stellar-ops -p stellar-cli -p stellar-mcp-core --all-targets -- -D warnings` | 경고 0 |

| 검사(완료 기준 golden output) | 결과 |
|---|---|
| fixture View(배율 2) SVG = `crates/ops/src/export_svg/golden-plain-x2.svg`(ops 출력, `render` 저장 파일, `export svg` 저장 파일 모두 같은 bytes) | 통과 |
| fixture View(배율 2) PNG = `tools/stellar-cli/src/render/golden-plain-x2.png`(`render`, `export png` 같은 bytes). 픽셀 값은 ops `saved_view_exports_to_png_with_scene_conversion`이 확인 | 통과 |
| SVG에 `<text` 없음, render는 파일 안 씀, 프로젝트 파일 hash 불변 | 통과 |
| Text·shadow 실패 분류(두 형식 같은 분류, 파일 없음), 형식·확장자·옵션 사용법 오류(64, stdout 없음) | 통과 |
| `export-web` = `export web`, `export-styles` = `export styles` 결과 동일 | 통과 |
| `--out-dir` 여섯 대상 생성 파일, 재실행 같은 bytes, 사용자 파일 있는 디렉터리 거부·보존 | 통과 |

## 차이(작업 지시와 다른 점)

- MCP에 SVG 도구는 더하지 않았습니다(mcp-core는 이 lane 소유 밖). 같은 `render_view_svg`를 쓰면 됩니다.
- 래스터 경계 rasterizer와 headless Text layout은 없습니다. 해당 View는 명시적 실패로 끝납니다(ADR-0142 결정 1).

## 남은 위험 / 한계

- SVG golden은 fixture 하나(Frame 두 개, clip·opacity)입니다. gradient·image·path는 export crate의 writer 시험이 다룹니다.
- PNG golden은 CPU target bytes입니다. encoder가 바뀌면 `STELLAR_UPDATE_GOLDEN=1`로 다시 쓰고 픽셀 시험으로 확인해야 합니다.
