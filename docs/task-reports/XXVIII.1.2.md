# 작업 보고서: XXVIII.1.2 파일 포맷 핵심 규칙 명세

- WBS: XXVIII.1.2
- 작업명: canonical encoding, chunk envelope, generation manifest, YAML, StableId, unknown field,
  migration 규칙 문서화
- 상태: 완료 (`[x]`)
- 선행: Phase V(phase 단위 선행 — 완화 규칙 적용. Phase V 행은 기준 commit에서 모두 `[x]`이고 필요한
  코드가 있습니다)

## 필수 실행 환경

- `DEV-MAC` (문서 작업, 로컬 검증).

## 변경 파일 목록

- `docs/spec/stellar-format.md`(신규) — 구현 기준선 규범 명세.
- `docs/task-reports/XXVIII.1.2.md`(신규), 계획서(XXVIII.1.2 `[ ]`→`[x]`).
- 코드 변경 없음. 문서만 변경했습니다.

## 구현 요약

- **근거**: 기준 commit `78a574a`의 코드(`stellar-storage`, `stellar-core-types`, `stellar-project`,
  `stellar-assets`, `stellar-dependencies`, `tools/xtask`)와 ADR-0004, ADR-0007~ADR-0012, ADR-0015를
  읽고 옮겨 적었습니다. 모든 절에 crate·module 근거를 달았습니다.
- **범위**: 프로젝트 폴더 배치, canonical primitive(R1~R6)와 tagged field, content hash, `StableId`·
  `ChunkId`·문서 ChunkId 유도(UUIDv8)·`AssetId`, chunk envelope·경로·쓰기·읽기 검증, chunk kind,
  chunk pointer·remap, ViewTree·DocumentManifest payload와 문서 chunk model, generation manifest,
  current pointer, 열기·저장 절차, 제한 YAML(loader·스칼라·writer)과 `stellar.yaml`·
  `stellar.lock.yaml` 스키마, unknown field 규칙, 버전·migration 규칙.
- **현재 구현 기록**: 규칙과 다른 관찰 동작은 "현재 구현"으로 분리했습니다(열기 경로가 kind registry·
  스키마 버전을 쓰지 않음, StableId version bit 미검사, YAML 버전 값 미비교, 선행 BOM 처리 등).
- **아키텍처 문서와의 차이**: §19 경로 이름, §20.3 `lock_version`, §36 버전 기록을 부록 B에 적었습니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `git merge --ff-only 78a574a` | 종료 코드 0, HEAD `78a574a` |
| `cargo test -p stellar-storage` | unit 227 passed, `chunk_canonical_fuzz` 5 passed, `migration_git_fixture` 1 passed, doctest 2 passed, 0 failed |
| `cargo test -p stellar-project` | unit 248 passed, 통합 테스트 17 passed(`document_residency` 3, `document_round_trip` 5, `document_serialize` 5, `restricted_yaml_fuzz` 4), 0 failed |
| `cargo test -p stellar-core-types` | unit 116 passed, doctest 8 passed, 0 failed |
| `cargo test -p stellar-assets` | 97 passed, 0 failed |
| `cargo xtask validate-storage-fixtures` | 종료 코드 0 |
| `cargo xtask test-migrations` | `migration golden fixture 통과: 2 fixtures`, 종료 코드 0 |
| 명세·코드 일치 검사 스크립트(scratchpad `check_spec.py`, `stellar-format.md` 대상) | 71개 검사 통과, 0 실패, backtick 식별자 242개 존재 확인, 종료 코드 0 |
| 일치 검사 스크립트 음성 테스트(kind code·오류 variant 이름을 일부러 틀린 사본) | 주입한 오류를 모두 실패로 보고 |
| 동작 확인용 scratch 실행 파일(scratchpad `probe`, 작업 트리 밖) | 아래 "검사" 표의 현재 구현 항목 재현 |
| `git diff --check` | 출력 없음 |
| `cargo xtask validate-task-report docs/task-reports/XXVIII.1.2.md` | 종료 코드 0 |

| 검사 | 결과 |
|---|---|
| magic `STARCHNK`·`STARMFST`, format version 1, 확장자, `design/current` 경로가 코드 상수와 같음 | 통과 |
| chunk kind 6종 code·이름·required 여부, required bit `0x80000000`가 `storage::chunk::kinds`와 같음 | 통과 |
| §6.1 golden header hex가 `golden_header_bytes_are_fixed` 기대값과 같음 | 통과 |
| §3 예시 bytes가 `canonical-primitives.yaml` golden bytes와 같음(7건) | 통과 |
| 문서 ChunkId domain 문자열·family 값·version 8 bit 조작이 `document_io::serialize`와 같음 | 통과 |
| `CURRENT_SCHEMA_VERSION`·`CURRENT_LOCK_SCHEMA_VERSION`·`LATEST_SCHEMA`·`DOCUMENT_CHUNK_SCHEMA_VERSION` 값 | 통과 |
| writer 인용 키워드 목록, implicit key 1024자 | 통과 |
| 명세에 적은 오류 variant·함수·상수 이름이 코드에 있음 | 통과 |
| 열기 경로가 manifest `schema_version` 99와 모르는 required kind `0x80000099`를 받음(§7, §16.2 "현재 구현") | 재현됨(`load_current_generation` Ok, `LazyGeneration::open` Ok) |
| 같은 pointer 반복 → `MisorderedPointers`, 같은 ChunkId 다른 hash 오름차순 → `PointerSet(ConflictingChunkId)`, 끝 잔여 → `TrailingBytes`(§10.2) | 재현됨 |
| current pointer CRLF·LF 없음·LF 두 개 → `InvalidFormat`, 정상 파일 72 byte(§11) | 재현됨 |
| 대문자 hex·`SHA256`·`blake3` prefix 거부(§4) | 재현됨 |
| UUIDv4 형태·대문자 문자열을 `StableId`로 받음(§5.1 "현재 구현") | 재현됨 |
| `take_fields`가 모르는 optional tag를 결과에서 뺌(§15) | 재현됨 |
| canonical writer 출력 `schema_version: "1"`(§14.5 예) | 재현됨 |
| `Manifest::from_yaml`이 `schema_version: 99`, `project.id: x`를 받음, `Lockfile::from_yaml`이 버전 7·임의 commit·hash를 받음(§14.5, §14.6 "현재 구현") | 재현됨 |
| 선행 BOM이 첫 키에 붙어 `UnknownKey`(§14.1) | 재현됨 |

## 차이(작업 지시와 다른 점)

- 검증 기준 "internal implementation과 spec fixture 일치"는 새 fixture를 만들지 않고 기존 golden
  fixture(`canonical-primitives.yaml`, envelope golden header, seed corpus, migration fixture)와 명세의
  일치로 확인했습니다. 공개용 conformance corpus는 XXVIII.2.1 범위입니다.
- 의미 모델 payload 내부(`DocumentDefinition`, `SubtreeRecords`, `ModifierStack`)는 XXVIII.1.3 범위로
  남겼습니다.

## 남은 위험 / 한계

- 명세는 기준 commit의 동작을 기록합니다. 코드가 바뀌면 같은 commit에서 명세를 고쳐야 합니다. 이를
  강제하는 CI 검사는 없습니다(일치 검사 스크립트는 scratchpad에 있고 저장소에 넣지 않았습니다).
- `stellar-dependencies`의 선언·lock 모델(XV.1.1, XV.4.1)과 열기 경로의 `stellar.yaml`·
  `stellar.lock.yaml` 스키마가 서로 맞지 않습니다. 명세는 열기 경로 스키마를 규범으로 적고 차이를
  기록만 했습니다. 통합 결정이 필요합니다.
- 기술 아키텍처 §19 경로 이름과 구현 경로의 차이는 결정되지 않았습니다(ADR-0010).
- 새 디렉터리 `docs/spec/`를 README 저장소 구성 tree에 반영하지 않았습니다. 허용 경로 밖
  (`resources/README.preset.md`)이므로 후속 작업이 필요합니다.

## 후속(2026-11-30, DocumentManifest pointer schema 2·3)

- 결함: §9.2·§9.3이 DocumentManifest pointer `schema_version`을 1로만 적었습니다. 구현(`project::document_io::manifest`)은
  정의에 Text style 표가 있으면 2, View 항목 뒤 context-set 절이 있으면 3을 쓰고, 제품 reader는 `decode_for_schema`로
  pointer schema가 payload에서 정한 값과 같은지 검사합니다. §9.2 byte 형식에 context-set 절이 없었고, §5.3·§7에
  context-set chunk의 family 4와 kind `0x80000007`이 없었으며, §16.4는 migration이 모든 chunk pointer schema를 도달한
  버전으로 바꾼다고 적었습니다(구현은 step이 바꾼 pointer만 바뀜).
- 판단: 코드는 바꾸지 않고 명세를 구현에 맞췄습니다. 두 schema는 894f2918(Text style 표)과 945af34e(context-set)가
  각각 encode·decode·serializer와 함께 넣은 의도한 형식이고, ADR-0067 §4와 ADR-0099 결정 2가 적고 있습니다.
- 변경 파일:
  - `docs/spec/stellar-format.md` — §9.2 byte 규칙(`context_set_chunk:raw16?`, 남은 bytes 0·16 판정과 그 밖의
    `Decode(TrailingBytes)`), schema 표(1·2·3의 조건), writer 규칙, reader 3단계 검사(`UnsupportedSchema`)와 그 검사를
    쓰는 제품 경로. §9.3 표에 pointer schema 열과 context-set chunk, reader의 context-set 읽기. §1 범위 밖에
    `ContextSet` 내부 형식. §5.3 family 4, §7 `context-set` kind, §16.4 3단계, 부록 A, 머리 기준 commit 줄.
  - `docs/spec/stellar-format-compatibility.md` — §2 chunk payload 스키마 버전 행(비교 규칙), kind 수, family 값,
    §4.2 chunk pointer 행, §5 "기존 kind payload의 스키마 변경" 행(§4.2와 같은 규칙), 머리 기준 commit 줄.
  - `docs/spec/stellar-semantic-model.md` — §2.5.1 끝의 schema 문장에 형식 명세 §9.2 참조.
  - `docs/spec/conformance/binary/document_manifest_{text_styles,context,context_truncated,context_trailing}.hex`(신규)와
    `manifest.yaml` — 받아들임 2(schema 2에 해당하는 payload, schema 3에 해당하는 payload), 거부 2(View 항목 뒤 15·17
    bytes, `error:Decode/TrailingBytes`). 기대 결과는 §9.2에서 정해 적었고, `baseline_commit`을 전 항목을 다시 확인한
    `ef0a622`로 고쳤습니다.
  - `docs/spec/conformance/README.md` — 머리 기준 commit 줄, §5.1에 `document-manifest` 대상은 payload만 판정하고
    pointer schema 대응은 보지 않는다는 설명.
- corpus 항목 판별 확인: decoder에서 context-set 절 읽기만 끄면(`if false && …`) `document-manifest-context`가
  `Decode/TrailingBytes`로 거부되어 실패하고, 끝 잔여 검사를 빼고 16 bytes 이상이면 절로 읽게 바꾸면 거부 두 항목이
  받아들여져 실패했습니다(되돌린 뒤 다시 실행해 통과).
- 별도 확인(저장소 밖 scratch 실행 파일, `stellar-project` path 의존): corpus 입력과 표+context-set 조합 payload에
  `decode_for_schema(0..=4)`를 실행해 schema 표·3단계 검사와 같은 결과를 얻었습니다. schema 0·4는 decode 전에
  `UnsupportedSchema`, 맞지 않는 schema는 decode 뒤 `UnsupportedSchema(<pointer schema>)`, 잘린·잔여 payload는
  schema 1~3에서 `Decode(TrailingBytes)`입니다.

### 검증(`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo xtask conformance` | `72 항목 중 72 통과, 0 실패(시간 제한 초과 0), corpus 오류 0`, 종료 0 |
| `cargo test -p xtask --locked` | lib 271 passed, 그 밖 target 모두 통과, 0 failed(`bless_of_current_corpus_is_identity`, `on_disk_corpus_drift_is_exactly_known` 포함) |
| `cargo test -p stellar-project --locked --test document_round_trip --test document_serialize` | 6 passed, 5 passed |
| `cargo test -p stellar-project --locked --lib project_source_and_chunk_cache_carry_context` | 1 passed |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | 경고 0, 종료 0 |
| `cargo fmt --all -- --check` | 종료 0 |
| `cargo xtask validate-adr --base 10a599db` | 종료 0 |
| `cargo xtask generate-ffi-header --check` | drift 없음 |
| `cargo xtask release-inventory` | 통과, 종료 0 |
| `cargo xtask release-checklist --check` | 미증빙 0, 종료 0 |
| `git diff --check` | 출력 없음 |

- 남은 한계: conformance 대상 `document-manifest`는 payload만 받으므로 pointer schema 검사는 corpus로 고정되지 않습니다.
  schema 2의 거부는 `document_round_trip.rs`가 보지만, context-set 절이 있는 payload를 다른 schema로 가리킨 경우의 거부를
  보는 저장소 시험은 없습니다(이번 작업은 코드를 바꾸지 않았습니다).
- 범위 밖으로 확인한 낡은 내용: 호환성 문서 §2(storage 문서 스키마 버전 행)·§4.2는 열기에서 generation manifest
  `schema_version`을 비교하지 않는다고 적지만, 제품 열기 경로(`project::saved_project`)는 migration 정책
  (`project::migration::decide`)으로 판정합니다. storage 열기 함수(형식 명세 §12) 자체는 여전히 비교하지 않으므로, 어느
  계층을 기준으로 적을지 정해 따로 고칩니다.
- 같은 갈래의 낡은 내용(이번에 고치지 않음): 형식 명세 §16.1과 호환성 문서 §2·§6은 `LATEST_SCHEMA` = 2와 제품
  registry의 noop v1→v2 step을 적지만, 구현은 `LATEST_SCHEMA` = `PRODUCT_SCHEMA_VERSION` = 1이고 제품 step 표
  (`PRODUCT_STEPS`)가 비어 있습니다. 형식 명세 §13.1의 "제품 코드에 현재 storage 스키마 버전 상수가 없다"도 같습니다.
  보안 문서 §5.7 표에는 context-set chunk decode 실패(`LoadDocumentError::Context`) 행이 없습니다.
