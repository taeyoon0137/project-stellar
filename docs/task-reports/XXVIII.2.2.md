# 작업 보고서: XXVIII.2.2 parser·writer conformance runner와 기대 결과 schema

- WBS: XXVIII.2.2
- 작업명: parser/writer conformance runner와 expected result schema 제공
- 상태: 처음 기록은 부분 완료 (`[~]`)였습니다. 저장소 corpus의 기대 결과 한 항목이 기준 구현 변경 뒤 낡아 `cargo xtask conformance`가 1개 실패로 끝났기 때문입니다(아래 "차이"). 2026-11-30 후속(아래 "후속")에서 의미 명세 §2.5와 corpus를 고쳐 그 어긋남을 닫았고, 검증 기준 "official implementation 통과"를 저장소 corpus에서 충족합니다(`cargo xtask conformance` 68개 항목 통과, 종료 0). 선행 XXVIII.2.1은 아직 `[~]`(corpus 라이선스, 제품 소유자 결정)입니다. 원장 marker는 이 보고서 작업에서 고치지 않았습니다.
- 결정: [ADR-0144](../adr/ADR-0144-release-inventory-checklist-conformance-streaming-gate.md) 결정 1\~4와 개정(2026-11-30)
- 선행: XXVIII.2.1

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, 로컬 검증).

## 변경 파일 목록

- `tools/xtask/src/conformance.rs`(신규) — `cargo xtask conformance` CLI, 판정(`judge`), corpus 파일 무결성 검사, 실행(`run_corpus`·`run_manifest`), 기대 결과 갱신(`bless_manifest`).
- `tools/xtask/src/conformance/corpus.rs`(신규) — manifest 읽기와 기대 결과 schema 검사, 대상 13종 closed enum, `.hex` 입력 해석, JSON Schema 출력.
- `tools/xtask/src/conformance/official.rs`(신규) — 구현 경계 `Implementation`과 공식 구현 `Official`(저장소 제품 reader·writer).
- `tools/xtask/src/conformance/external.rs`(신규) — 외부 구현 실행 파일 규약.
- `tools/xtask/src/conformance/error_name.rs`(신규) — 오류 값 `Debug` 표현 → corpus 오류 이름.
- `tools/xtask/src/conformance/tests.rs`(신규).
- `tools/xtask/src/lib.rs`(module 등록 한 줄), `tools/xtask/src/commands.rs`(명령 등록: 목록 한 줄과 dispatch 한 갈래).
- `docs/task-reports/XXVIII.2.2.md`(신규).

## 구현 요약

- **runner**: `cargo xtask conformance [--manifest <path>] [--implementation <exe>]`. manifest를 기준 제한 YAML loader로 읽고 기대 결과 schema로 검사한 뒤, corpus 무결성(항목 sha256 = 파일 bytes, `copied` 항목 = 원본 bytes, 입력 디렉터리의 모든 파일이 항목에 있음, seed 디렉터리 파일이 모두 복사 또는 `excluded`, 복사한 storage seed의 `# expect:` 주석이 manifest와 맞음)을 확인하고 모든 항목을 구현으로 실행합니다. 하나라도 어긋나면 종료 65입니다.
- **구현 경계**: `Implementation::run(target, input) -> Outcome(Accepted{canonical}·Rejected(이름)·Failed)`. 공식 구현은 README §5.1 판정 절차 그대로 제품 함수를 부릅니다. chunk 파일은 임시 root에 header hash 경로로 써서 `ChunkStore::read_chunk`, current pointer는 `design/current`에 써서 `read_current_pointer`, subtree는 `decode_with_sections`·`encode_with`, YAML은 `load_restricted` → `Manifest::from_yaml`·`write` / `Lockfile::from_yaml`·`write_checked`입니다. 별도 parser를 두지 않습니다.
- **판정**: 공식 구현은 오류 이름까지 같아야 합니다(strict). 외부 구현은 받아들임·거부와 canonical만 봅니다(README §5.2: 이름은 형식 계약이 아님).
- **외부 구현 규약**: `<exe> <target> <입력 파일>` → 표준 출력 `ok`(+ writer 대상이면 `canonical:true|false`) 또는 `error:<이름>`. 아키텍처 §35의 독립 구현 상호 검증을 같은 runner로 합니다.
- **기대 결과 schema**: Rust 검사 하나(`corpus::parse_manifest`)가 기준이고, `cargo xtask conformance --schema`가 같은 상수(대상 목록·키 목록)로 JSON Schema(draft 2020-12, `$id` `stellar.conformance-expected-result.v1`)를 냅니다. 규칙: 닫힌 키 집합, `valid` ⇔ `expect: ok`, `canonical`은 받아들임 항목이고 writer가 있는 대상에만 필수, `copied` ⇔ `source`, 상대 경로에 `..`·절대 경로 금지, `sha256:` + 소문자 hex 64자, id 유일.
- **오류 이름**: 오류 값의 `Debug` 표현을 읽어 하나의 규칙으로 이름을 만듭니다(variant를 `/`로 잇고, `reason`·`path` 문자열과 tuple 문자열은 `[...]`, 값 wrapper `StableId(…)`는 버림). 오류 enum마다 대응표를 두지 않으므로 오류 이름이 바뀌면 runner가 바로 어긋남으로 잡습니다.
- **기대 결과 갱신**: `cargo xtask conformance --bless`가 공식 구현 결과로 `validity`·`expect`·`canonical`만 다시 씁니다(기준 canonical writer, 다른 줄 불변). corpus 재생성 도구가 저장소 밖에 있던 XXVIII.2.1의 위험을 이 절차로 대신합니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p xtask --lib conformance` | 12 passed, 0 failed |
| `cargo test -p xtask` | 전체 통과(lib 221 passed 등) |
| `cargo clippy -p xtask --all-targets -- -D warnings` | 경고 0 |
| `cargo xtask conformance` | `62 항목 중 61 통과, 1 실패, corpus 오류 0`, 종료 65(실패 항목 `document-definition-trailing`, 아래 "차이") |
| `cargo xtask conformance --schema` | JSON Schema 출력, 종료 0 |
| 최종 검증(`check-core` 등) | lane 결과 보고에 기록 |

## 테스트

- `on_disk_corpus_drift_is_exactly_known`: 저장소 corpus에서 공식 구현과 어긋난 항목이 정확히 `document-definition-trailing` 하나이고 나머지 61개는 통과, corpus 무결성 오류 0. 어긋남이 늘거나 corpus가 갱신되면 실패하는 ratchet입니다. 저장소 corpus에 대한 공식 구현 판정은 이 시험과 `cargo xtask conformance`입니다.
- `bless_result_passes_schema_and_is_judged_consistently`: 공식 구현으로 기대 결과를 갱신한 manifest가 schema를 통과하고, 그 manifest로 다시 판정하면 62개 항목 모두 통과(갱신 절차가 닫혀 있음). 갱신 결과를 같은 구현으로 판정하므로 검증 기준 "official implementation 통과"의 근거가 아닙니다. 비판적 검토에서 이 시험이 `official_implementation_passes_blessed_corpus`라는 이름으로 검증 기준 근거로 적혀 있던 것을 바로잡았습니다.
- `bless_changes_only_drifted_lines`: manifest를 기준 writer로 다시 쓰면 bytes 동일, 갱신은 그 항목의 `expect` 한 줄만 바꿈.
- `broken_implementations_fail`: 모두 받아들이는 구현(거부 항목 + canonical false 항목 실패), 오류 이름을 바꾼 strict 구현(거부 항목 전부 실패), canonical을 깨는 writer(canonical true 항목 전부 실패).
- `lenient_names_pass_when_acceptance_matches`, `external_output_protocol`, `external_program_is_judged_by_protocol`(셸 스크립트 구현을 규약으로 판정), `schema_rejects_inconsistent_entries`, `json_schema_lists_every_target`, `corpus_covers_every_target`, `error_name` 시험 2개.

## 성능

- 해당 없음(corpus 62개 항목 실행 0.3 s 이하, debug).

## 차이(작업 지시와 다른 점)

- **corpus 기대 결과 한 항목이 낡았습니다.** `document-definition-trailing`(문서 정의 뒤 1 byte)은 corpus 기준 commit `24728e3`에서 `Malformed[trailing bytes]`였지만, 지금은 문서 정의 뒤 bytes를 Text style 표로 읽으므로 `Malformed[Text style 표 형식]`으로 거부합니다. 거부 판정은 같고 오류 이유만 바뀌었습니다. 이 어긋남은 runner가 처음 잡은 것입니다(XXVIII.2.1 보고서 "오류 enum을 바꾸면 manifest를 다시 만들어야 하며, 이를 강제하는 저장소 검사는 없습니다"). corpus는 이 작업의 소유 경로가 아니어서 고치지 않았습니다. corpus 소유 작업이 `cargo xtask conformance --bless`를 실행하면 그 한 줄만 바뀌고 runner가 통과합니다(시험으로 확인). 다만 이 어긋남은 이름만의 문제가 아닙니다. 의미 명세 §2.5(`docs/spec/stellar-semantic-model.md`)는 decoder가 "끝 잔여 bytes"를 거부해야 한다고만 적고 있고, 기준 구현은 지금 문서 정의 뒤 유효한 Text style 표를 받아들입니다. 명세를 따른 독립 구현은 그 입력을 거부하므로, `--bless`만 하면 명세와 기준 구현의 차이가 가려집니다. §2.5 갱신과 Text style 표가 붙은 정의(받아들임·잘린 표 거부) corpus 항목 추가를 함께 해야 합니다(두 번째 검토에서 확인). 2026-11-30 후속에서 닫았습니다(아래 "후속").
- manifest 형식 문서(`docs/spec/conformance/README.md` §4·§5·§7)에 runner·schema·갱신 절차를 적는 일은 같은 이유로 하지 않았습니다. 규칙의 기준은 이 보고서, ADR-0144, `--schema` 출력입니다. 2026-11-30 후속에서 README §1·§4·§5.1·§7을 runner 기준으로 고쳤습니다.

## 남은 위험 / 한계

- (2026-11-30 후속에서 닫음) corpus 갱신(`--bless` 실행)과 README §7 문구 갱신, 의미 명세 §2.5의 Text style 표 반영과 그 corpus 항목 추가.
- 오류 이름은 `Debug` 표현에서 만듭니다. 오류 타입이 `Debug`를 손으로 구현해 variant 모양과 다르게 쓰면 이름이 달라지고 runner가 어긋남으로 보고합니다(조용히 통과하지는 않음).
- 외부 구현 규약은 입력마다 프로세스를 하나 띄웁니다. corpus가 수천 항목으로 커지면 batch 규약이 필요합니다.

## 후속(2026-11-30, spec-corpus)

결정: ADR-0144 개정(2026-11-30).

### 문서 정의 뒤 Text style 표(명세·corpus)

- **판단: 의도한 형식이라 명세를 고쳤습니다. decoder는 바꾸지 않았습니다.** 894f2918(`Feat: 문서 기본 타이포그래피와 스타일 표의 저장 및 속성별 병합 연결`)이 encode(비어 있지 않은 표를 정의 뒤에 붙임), decode(남은 bytes를 표로 읽음), DocumentManifest pointer schema 2를 한 commit에서 함께 넣었고, ADR-0067 §4가 그 저장 상태를 현행 구현 기록으로 적습니다. 새 프로젝트 문서는 처음부터 표를 가지므로(`create::initial_document`), 명세 문구대로 decoder를 고치면 저장된 새 문서를 모두 읽지 못합니다. 의미 명세는 코드와 다르면 문서가 틀린 것이라고 정하고, 명세 기준 commit `24728e3`은 894f2918보다 앞입니다.
- 변경 파일:
  - `docs/spec/stellar-semantic-model.md` — §2.5에 `definition = document ‖ text_styles?`, 남은 bytes 전체가 표 하나여야 한다는 규칙과 두 오류(`Text style 표 형식`, `빈 Text style 표 중복 표현`), §2.5.1 `STTS` v1 byte 규칙(필드 표, 값 규칙, canonical 규칙, decode가 보지 않는 것)을 적었습니다. 머리의 기준 commit 줄에 §2.5 갱신 기준 `d966736`을 적었습니다.
  - `docs/spec/conformance/binary/document_definition_text_styles*.hex`(신규 6개)와 `manifest.yaml` — 받아들임 1(`document-definition-text-styles`: 기본값 둘, typography 1, 글꼴 1, 문단 style 1, 문자 style 1), 거부 5(`-truncated` 마지막 1 byte 없음, `-trailing` 표 뒤 1 byte, `-bad-version` version 2, `-empty` 빈 표, `-unsorted` 문단 index 역순). 입력은 기준 encoder 출력과 bytes가 같고, 절마다 주석을 붙였습니다. 기대 결과는 명세 절에서 정해 적었습니다. `document-definition-trailing`은 `cargo xtask conformance --bless`로 `error:Malformed[Text style 표 형식]`이 되었습니다(바뀐 줄은 그 하나). `baseline_commit`을 `d966736`으로 고쳤습니다.
  - `docs/spec/conformance/README.md` — §1(runner는 `cargo xtask conformance`), §4(schema 기준, `baseline_commit` 갱신 책임), §5.1(`document-definition` 판정 절에 §2.5.1), §7(runner가 하는 검사와 기대 결과 갱신 절차).
  - `tools/xtask/src/conformance/tests.rs` — `KNOWN_DRIFT`를 비웠습니다. `bless_of_current_corpus_is_identity`(최신 corpus 갱신은 변화 없음)를 더하고, `bless_changes_only_drifted_lines`는 저장소 manifest에서 그 항목의 기대 결과만 옛 값으로 되돌린 사본을 갱신해 그 한 줄만 바뀌는지 봅니다.
- 고치기 전 실패 확인: 기존 manifest로 되돌려 실행하면 `on_disk_corpus_drift_is_exactly_known`, `bless_result_passes_schema_and_is_judged_consistently`, `bless_of_current_corpus_is_identity`, `bless_changes_only_drifted_lines`, `lenient_names_pass_when_acceptance_matches`가 실패합니다(5 failed).
- 별도 확인: §2.5·§2.5.1 규칙을 옮긴 저장소 밖 Python 판정기(scratch)로 `document-definition` 항목 9개를 판정해 기대 결과와 모두 같았습니다.

### 외부 구현 시간 제한

- 결함: 외부 구현 실행이 `Command::output()`으로 프로세스 종료와 표준 출력 닫힘을 끝없이 기다려, 멈춘 구현 하나(끝나지 않는 프로세스, 끝났지만 자손이 표준 출력을 잡고 있는 경우)가 runner 전체를 멈췄습니다.
- 변경 파일:
  - `tools/xtask/src/conformance/external.rs` — 입력마다 시간 제한(기본 `DEFAULT_TIMEOUT` 10초, `External::with_timeout`). 표준 출력은 읽기 스레드가 읽고, 실행 스레드는 시간 제한까지만 기다린 뒤 직접 자식을 강제 종료·회수하고 `Outcome::TimedOut { limit }`을 돌려줍니다. 표준 출력은 `MAX_OUTPUT_BYTES`(64 KiB)까지 읽고 넘으면 강제 종료하고 `Failed`입니다.
  - `tools/xtask/src/conformance/official.rs` — 결과 종류 `Outcome::TimedOut { limit }`과 판정하지 못한 결과의 이유 문구 `Outcome::undecided_reason`(판정과 `--bless`가 함께 씀).
  - `tools/xtask/src/conformance.rs` — `--timeout <초>`(1 이상, `--implementation`과만, 그 밖은 종료 64), `Report::timed_out`, 요약 줄 `실패(시간 제한 초과 N)`.
  - `docs/spec/conformance/README.md` §7 — 다른 구현 판정과 시간 제한.
  - `tools/xtask/src/conformance/tests.rs` — `external_program_past_time_limit_times_out`(`exec sleep 30`이 300 ms 제한에서 `TimedOut`), `descendant_holding_stdout_times_out`(출력하고 끝났지만 `sleep 5 &`가 표준 출력을 잡음), `external_output_over_limit_fails`(`exec yes`), `timed_out_entries_fail_and_are_counted`, `timeout_flag_needs_external_implementation_and_positive_seconds`, `timeout_flag_limits_each_external_run`(`--timeout 1`이 실행에 적용됨, 8초 안).
- 고치기 전 실패 확인: `run_program`만 이전 `Command::output()` 구현으로 되돌리면 앞의 두 시험이 실패합니다. 각각 30초·5초를 기다린 뒤 `Failed("출력이 없습니다")`, `Rejected("Nope")`를 돌려줘 `TimedOut`이 아닙니다.
- 한계: 강제 종료는 직접 자식만 합니다. 남은 자손은 스스로 끝날 때까지 남고, runner는 기다리지 않습니다(ADR-0144 개정).
- 검토 뒤 수정: 마감 시각을 `Instant::now() + limit`로 계산해, `--timeout 18446744073709551615`처럼 시계로 나타낼 수 없는 제한이면 runner가 `overflow when adding duration to instant`로 panic했습니다(종료 101). 마감 시각을 `checked_add`로 계산하고, 나타낼 수 없으면 제한 없음으로 다룹니다. 시험 `time_limit_beyond_clock_range_means_no_limit`(`External::with_timeout(Duration::MAX)`와 CLI `--timeout <u64 최댓값>`이 판정을 끝냄)은 고치기 전 코드에서 같은 panic으로 실패합니다.

### 검증(`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p xtask --lib conformance` | 19 passed, 0 failed(검토 뒤 수정 후 20 passed) |
| `cargo test -p xtask` | conformance 밖 2개 실패: `release_inventory::tests::repository_release_build_exposes_no_roadmap_feature`, `feature_crate_binaries_must_be_listed_as_executables`. 원인은 XXI.3.4가 `stellar-plugin-host`에 더한 실행 파일 `stellar-plugin-lint`가 inventory `executables`에 없는 것이며(`inventory-stale`), 이 작업의 변경과 관계없습니다 |
| `cargo clippy -p xtask --all-targets --locked -- -D warnings` | 경고 0 |
| `cargo fmt --all -- --check` | 통과 |
| `cargo xtask conformance` | `68 항목 중 68 통과, 0 실패(시간 제한 초과 0), corpus 오류 0`, 종료 0 |
| `cargo xtask validate-adr --base 10a599db` | 통과 |
| `cargo xtask generate-ffi-header --check` | drift 없음 |
