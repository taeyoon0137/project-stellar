# 작업 보고서: XXVIII.2.2 parser·writer conformance runner와 기대 결과 schema

- WBS: XXVIII.2.2
- 작업명: parser/writer conformance runner와 expected result schema 제공
- 상태: 부분 완료 (`[~]`) — runner·schema·갱신 절차는 끝났습니다. 저장소 corpus의 기대 결과 한 항목이 기준 구현 변경 뒤 낡아 `cargo xtask conformance`가 지금은 1개 실패로 끝납니다(아래 "차이"). 따라서 검증 기준 "official implementation 통과"는 저장소 corpus에서 아직 충족하지 않았습니다. corpus(`docs/spec/conformance/`)는 이 작업의 소유 경로가 아니라 고치지 않았습니다. 선행 XXVIII.2.1도 `[~]`입니다.
- 결정: [ADR-0144](../adr/ADR-0144-release-inventory-checklist-conformance-streaming-gate.md) 결정 1\~4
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

- **corpus 기대 결과 한 항목이 낡았습니다.** `document-definition-trailing`(문서 정의 뒤 1 byte)은 corpus 기준 commit `24728e3`에서 `Malformed[trailing bytes]`였지만, 지금은 문서 정의 뒤 bytes를 Text style 표로 읽으므로 `Malformed[Text style 표 형식]`으로 거부합니다. 거부 판정은 같고 오류 이유만 바뀌었습니다. 이 어긋남은 runner가 처음 잡은 것입니다(XXVIII.2.1 보고서 "오류 enum을 바꾸면 manifest를 다시 만들어야 하며, 이를 강제하는 저장소 검사는 없습니다"). corpus는 이 작업의 소유 경로가 아니어서 고치지 않았습니다. corpus 소유 작업이 `cargo xtask conformance --bless`를 실행하면 그 한 줄만 바뀌고 runner가 통과합니다(시험으로 확인). 다만 이 어긋남은 이름만의 문제가 아닙니다. 의미 명세 §2.5(`docs/spec/stellar-semantic-model.md`)는 decoder가 "끝 잔여 bytes"를 거부해야 한다고만 적고 있고, 기준 구현은 지금 문서 정의 뒤 유효한 Text style 표를 받아들입니다. 명세를 따른 독립 구현은 그 입력을 거부하므로, `--bless`만 하면 명세와 기준 구현의 차이가 가려집니다. §2.5 갱신과 Text style 표가 붙은 정의(받아들임·잘린 표 거부) corpus 항목 추가를 함께 해야 합니다(두 번째 검토에서 확인).
- manifest 형식 문서(`docs/spec/conformance/README.md` §4·§5·§7)에 runner·schema·갱신 절차를 적는 일은 같은 이유로 하지 않았습니다. 규칙의 기준은 이 보고서, ADR-0144, `--schema` 출력입니다.

## 남은 위험 / 한계

- corpus 갱신(`--bless` 실행)과 README §7 문구 갱신, 의미 명세 §2.5의 Text style 표 반영과 그 corpus 항목 추가는 corpus·명세 소유 작업 몫입니다. 그 전까지 `cargo xtask conformance`는 종료 65입니다.
- 오류 이름은 `Debug` 표현에서 만듭니다. 오류 타입이 `Debug`를 손으로 구현해 variant 모양과 다르게 쓰면 이름이 달라지고 runner가 어긋남으로 보고합니다(조용히 통과하지는 않음).
- 외부 구현 규약은 입력마다 프로세스를 하나 띄웁니다. corpus가 수천 항목으로 커지면 batch 규약이 필요합니다.
