# 작업 보고서: XXII.5.3 생성 코드를 다시 가져오지 않는다는 문서·경고

- WBS: XXII.5.3
- 작업명: generated code 수정분을 Stellar로 다시 가져오지 않는 문서·UI 경고를 제공합니다
- 상태: 부분 완료 (`[~]`) — 2026-12-01 통합 판정: 이 행의 구현은 끝났지만 선행 XXII.5.2이 `[x]`가 아닙니다. 그 조건이 풀리면 `[x]`. 구현 보고 당시 기록: 구현 완료 (`[x]` 후보, marker는 통합 때 정합니다) — 생성 파일 머리 경고가 제품 명령(`stellar export … --out-dir`)의
  모든 생성 파일에 붙고, 결과 JSON `notice`와 안내 문서가 같은 문장을 쓰며, 생성 코드를 되돌리는 명령이 없음을 명령
  inventory 시험으로 고정했습니다. 선행 XXII.5.2는 `[~]`라 계획서 §1.2 규칙 4에 따른 최종 marker는 통합 때 판정합니다.
- 선행: XXII.5.2 (`[~]`).
- 결정: [ADR-0142](../adr/ADR-0142-render-export-commands-writer-reconciliation-and-export-background-policy.md) 결정 3·4.

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, CLI in-process 실행 시험).

## 변경 파일 목록

- `docs/guides/generated-code.md`(신규) — 단방향 원칙, 머리 경고 형식, 출력 디렉터리의 사용자 파일 보존, 다시 가져오지
  않는 이유, 확인 시험 위치.
- `docs/guides/README.md` — 문서 목록에 한 줄.
- `tools/stellar-cli/src/export/tests.rs` — `COMMAND_INVENTORY`와 `no_command_imports_generated_code_back`.
- `docs/adr/ADR-0142-…md` — 결정 4.
- `docs/task-reports/XXII.5.3.md`(신규).
- 머리 경고를 실제로 붙이는 코드(`crates/ops/src/export_files.rs`, `tools/stellar-cli/src/export.rs` `--out-dir`)와 그 시험
  (`export_files::tests::every_generated_file_starts_with_the_one_way_notice`,
  `export::tests::out_dir_writes_generated_files_with_the_one_way_notice`)은 XXIV.1.4 커밋에 함께 들어갔습니다(같은 명령
  체계 코드).

## 구현 요약

- 경고 문장은 codegen `GENERATED_NOTICE` 한 곳입니다. 생성 파일 집합(`GeneratedFiles::insert`)이 형식별 주석으로 첫 줄(HTML은
  doctype 다음 줄)에 넣고, `--out-dir` 결과 JSON의 `result.notice`와 안내 문서가 같은 문장을 씁니다.
- 생성 코드를 문서로 되돌리는 명령은 없습니다. CLI 명령 목록 전체를 inventory로 고정해, 명령을 더하는 변경이 이 규칙을 다시
  검토하게 했습니다. 파일 입력 명령(`apply`, `css paste`, `text-source check`)에 생성 파일(`index.html`, `styles.js`,
  `StellarView.swift`)을 주면 문서 파일이 바뀌지 않습니다.
- UI가 없는 지금(2026-11-23 사용자 방향) "UI 경고"는 CLI `notice`와 파일 머리 경고로 대신합니다(ADR-0142 결정 4).

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-cli --lib export::tests` | 4 passed |
| `cargo test -p stellar-ops --lib export_files` | 4 passed |

| 검사(완료 기준 "round-trip command 없음") | 결과 |
|---|---|
| CLI 명령 목록 = inventory 27개, `export` 설명에 "생성 코드를 다시 가져오는 명령 없음" | 통과 |
| 생성 파일 3종 × 파일 입력 명령 3개: 사용법 오류가 아닌 입력 해석까지 가고 문서 파일 hash 불변 | 통과 |
| 여섯 대상 생성 파일 머리 경고(HTML은 둘째 줄), JSON `notice` = `GENERATED_NOTICE` | 통과 |

## 차이(작업 지시와 다른 점)

- 앱 UI 경고는 만들지 않았습니다. 셸 UI는 ADR-0098로 지워졌고 지금은 엔진만 만듭니다. UI를 다시 만들 때 같은 문장을 씁니다.
- MCP에는 생성 파일 쓰기 도구가 없어 MCP 쪽 경고는 해당이 없습니다.

## 남은 위험 / 한계

- JSON으로만 받는 생성 결과(`--out-dir` 없음)의 `html`·`source`에는 머리 경고가 없습니다. 사용자가 그 문자열을 직접 파일로
  저장하면 경고 없는 파일이 됩니다. 기존 golden·MCP 출력 호환 때문에 바꾸지 않았습니다(ADR-0142 Alternatives).
