# Stellar 파일 포맷 버전 호환성 matrix와 deprecation 정책

- 문서 종류: 규범(normative) 명세와 현재 구현 기록.
- WBS: XXVIII.2.4
- 기준 commit: `78a574a` 위의 구현(§2·§4.6·§8의 YAML 항목은 `24728e3`, §2·§4.2·§5의 chunk pointer 스키마·kind·문서
  ChunkId family 항목은 `ef0a622`, §2의 storage 스키마·텍스트 원본·corpus 행과 §4.2·§6·§8·§9는 `58976e0`에 맞춰 갱신). 형식은 [`stellar-format.md`](stellar-format.md)(이하 "형식 명세"),
  보안 한도는 [`stellar-format-security.md`](stellar-format-security.md)(이하 "보안 문서")에 있습니다.
- 표기: 형식 명세 §0과 같습니다.
- 이 문서의 정책은 이미 Accepted된 ADR(ADR-0004, ADR-0007, ADR-0008, ADR-0010, ADR-0011, ADR-0012)의
  결정을 모은 것입니다. ADR에 없는 결정은 만들지 않았고 §8 "정하지 않은 사항"에 남겼습니다.

## 1. 범위

- 프로젝트 폴더 안 파일의 버전 축과, 서로 다른 버전의 reader·data 조합에서 일어나는 일.
- 형식을 바꿀 때 지켜야 하는 절차(deprecation 정책).
- 제품 버전(앱 release 번호)과 형식 버전의 대응, 공개 형식 버전 동결은 다루지 않습니다(XXVIII.3.1,
  XXVIII.3.3).

## 2. 버전 축 목록

| 축 | 기록 위치 | 현재 값 | 코드 상수 | 비교 규칙(현재 구현) |
|---|---|---|---|---|
| chunk envelope format version | `.starchunk` header | 1 | `storage::chunk::envelope::CHUNK_FORMAT_VERSION` | 정확히 일치. 아니면 `UnsupportedVersion` |
| generation manifest format version | `.starmanifest` header | 1 | `storage::generation::manifest::MANIFEST_FORMAT_VERSION` | 정확히 일치. 아니면 `UnsupportedVersion` |
| storage 문서 스키마 버전(제품 schema) | manifest `schema_version` | 1 | `project::migration::PRODUCT_SCHEMA_VERSION`(= `xtask::migration_fixtures::LATEST_SCHEMA`). 제품 step 표 `PRODUCT_STEPS`는 비어 있음 | 열기 판정 `project::migration::decide`: 같으면 편집 가능, 낮고 경로가 있으면 메모리 migration 읽기 전용, 경로가 없거나 높으면 거부(§4.2) |
| chunk payload 스키마 버전 | chunk pointer `schema_version` | DocumentManifest 1·2·3(payload 내용으로 정함, 형식 명세 §9.2), 그 밖의 문서 chunk 1 | `project::document_io::manifest::DocumentManifestChunk::schema_version`, `project::document_io::DOCUMENT_CHUNK_SCHEMA_VERSION` | DocumentManifest는 payload로 정한 값과 같아야 함. 아니면 `UnsupportedSchema`. 그 밖은 비교하지 않음(§4.2) |
| content hash 알고리즘 | hash 문자열 prefix | `sha256` | `storage::hash::HashAlgorithm` | 모르는 이름은 `UnknownAlgorithm` |
| chunk kind code | envelope·pointer `kind` | 7종(초기 6종과 `context-set`) | `storage::chunk::kinds::INITIAL_KINDS` | 읽기에서 pointer kind와 envelope kind가 같아야 함. registry 해석은 열기에서 쓰지 않음(§4.3) |
| 문서 ChunkId 유도 domain | 유도 입력 | `stellar/document-chunk-id/v1\0` | `project::document_io::serialize` | reader는 유도를 가정하지 않음 |
| `stellar.yaml` 스키마 버전 | `schema_version` | 1 | `project::manifest::CURRENT_SCHEMA_VERSION` | 형식(`parse_u32`)만 검사, 값 비교 없음 |
| `stellar.lock.yaml` 스키마 버전 | `schema_version` | 1 | `project::lock::CURRENT_LOCK_SCHEMA_VERSION`(= `dependencies::lock::LOCK_SCHEMA_VERSION`) | 정확히 1. 엄격 정수가 아니면 `InvalidValue`(`InvalidInteger`), 다른 값이면 `InvalidValue`(`UnsupportedVersion`)(ADR-0021) |
| 복구 스냅샷 버전(앱 로컬) | 첫 `u32` | 1 | `project::recovery_payload::RECOVERY_PAYLOAD_VERSION` | 정확히 일치 |
| 신뢰 목록 스키마 버전(앱 로컬) | YAML `schema_version` | 1 | `project::trust_store::TRUST_STORE_SCHEMA_VERSION` | 정확히 일치. 아니면 `Schema` 오류 |
| 텍스트 원본 파일 schema 버전(Git 원본) | 각 `design/**/*.stellar.yaml` 머리 `schema_version` | 쓰기 `"4"`. 식 문장·View 변수·Variant 목록과 새 값 리터럴이 있는 token set·Context·interface·View 파일만 `"5"` | `project::document_io::source_v4::{VERSION, FORMULA_VERSION}`, catalog `CATALOG_VERSION` | 형식마다 받는 값: 문서·Frame·묶음·catalog·추가 문서 목록은 `"4"`, View·token set·Context·interface는 `"4"`·`"5"`(그 파일의 표기와 맞아야 함), 컴포넌트 정의(`stellar-component`)는 `"4"`(쓰기)와 읽기 전용 `"1"`\~`"3"`(`project::document_io::component_source`의 `COMPONENT_VERSION`과 `decode`). 그 밖의 값은 모르는 버전으로 거부. 단일 View v1·v2도 읽기 전용(텍스트 원본 명세) |
| 텍스트 원본 파일 형식 이름(Git 원본) | 각 파일 머리 `format` | `stellar-document`, `stellar-view`, `stellar-frame`, `stellar-part`, `stellar-component`, `stellar-component-interface`, `stellar-tokens`, `stellar-asset-catalog`, `stellar-context`, `stellar-documents` | `project::document_io::source_v4`의 각 모듈 상수 | 그 자리의 형식과 정확히 같아야 함. 아니면 거부(오독 없음) |
| 적합성 corpus manifest 형식 | `docs/spec/conformance/manifest.yaml` `schema_version` | 2 | `xtask::conformance::corpus::MANIFEST_SCHEMA_VERSION` | runner는 1·2를 읽음. 1은 텍스트 원본 항목과 `generate`를 담을 수 없음(ADR-0171) |
| 텍스트 원본 저장 기록 버전(프로젝트 로컬 cache) | `.stellar/cache/text-source.layout` 첫 줄과 인코더 지문 | 4(인코더 판 `ENCODER_REVISION` 2) | `project::document_io::session::SourceLayout`, 지문 `project::document_io::source_v4::incremental::encoder_fingerprint` | View마다 나뉜 Frame과 묶음 첫 자식, 원본 전체 digest 뒤 문서 파일만의 digest(버전 4)를 담음. 첫 줄·인코더 지문·끝 hash가 맞지 않으면(버전 1\~3, 판 1 포함) 기록 없음으로 봄(오류 아님). 인코더 출력이 바뀌면 `ENCODER_REVISION`을 올림(ADR-0150 개정) |

형식 계약인 numeric registry(버전 번호는 아니지만 바꾸면 호환성이 깨짐):

| registry | 값 | 근거 |
|---|---|---|
| chunk kind code | 형식 명세 §7 표 | ADR-0010, `storage::chunk::kinds` golden test |
| tagged field tag(AssetRecord, SourceMetadata) | 형식 명세 §15 표 | `assets::record` |
| 문서 ChunkId family | 1, 2, 3, 4 | `project::document_io::serialize` |
| 의미 모델 payload 안의 registry(NodeKind `u16`, `ColorSpace` tag, OrderKey 등) | [`stellar-semantic-model.md`](stellar-semantic-model.md) §2 | `document::node_kind`, ADR-0003, ADR-0008 |

`ErrorCode`, FFI `StellarStatus` 등 ABI 값은 파일 형식이 아니므로 이 문서의 범위 밖입니다(ADR-0007,
ADR-0009).

## 3. 호환성 판정 규칙

근거: `storage::migration::compat::assess_compatibility`, 기술 아키텍처 §36, ADR-0011.

문서(세대)는 `format_version`, `schema_version`, `minimum_reader_version`, `minimum_writer_version`을
선언합니다. reader는 지원 format version `F`와 자기 스키마 버전 `A`를 가집니다. 판정은 다음 순서를
따라야 합니다.

| 순서 | 조건 | 결과 |
|---|---|---|
| 1 | `minimum_reader_version > minimum_writer_version` | 거부(`InvalidDeclaration::ReaderAboveWriter`) |
| 1 | `minimum_writer_version > schema_version` | 거부(`InvalidDeclaration::WriterAboveSchema`) |
| 2 | `format_version ≠ F` | 거부(`FormatMismatch`) |
| 3 | `A < minimum_reader_version` | 거부(`ReaderTooOld`) |
| 4 | `minimum_reader_version ≤ A < minimum_writer_version` | 읽기 전용(`ReadOnly`) |
| 5 | `A ≥ minimum_writer_version` | 편집 가능(`Editable`) |

예(테스트 `compatibility_matrix`, 문서 format 1·schema 5·읽기 최소 3·쓰기 최소 4):

| reader 지원 format | reader 스키마 | 결과 |
|---|---|---|
| 1 | 5 | 편집 가능 |
| 1 | 4 | 편집 가능 |
| 1 | 3 | 읽기 전용 |
| 1 | 2 | 거부(`ReaderTooOld { reader: 2, required: 3 }`) |
| 2 | 5 | 거부(`FormatMismatch { document: 1, supported: 2 }`) |
| 0 | 5 | 거부(`FormatMismatch { document: 1, supported: 0 }`) |

다른 테스트: 모든 값이 1이면 편집 가능(`same_version_everywhere_is_editable`), 신버전 reader(스키마 7)가
구버전 문서(schema 2, 쓰기 최소 2)를 열면 편집 가능(`newer_reader_than_schema_is_editable`).

**현재 구현**: manifest에는 `schema_version`만 있고 `minimum_reader_version`·`minimum_writer_version`이
없습니다. 열기 경로는 이 판정을 호출하지 않습니다. 이 표는 판정 함수의 계약이며, 디스크에 두 최소
버전을 기록하는 방법은 정하지 않았습니다(§8).

## 4. 축별 reader 동작 (현재 구현)

### 4.1 컨테이너 format version

| data | 기준 commit reader의 동작 |
|---|---|
| chunk format version 1 | 정상 |
| chunk format version ≠ 1 | 그 chunk 읽기가 `Envelope(UnsupportedVersion)`로 실패. `open_project_storage`는 chunk 내용을 읽지 않으므로 열기 자체는 통과하고, 읽는 시점(지연 로딩의 DocumentManifest 포함)에 실패 |
| current manifest format version ≠ 1 | current 세대 검증이 `Manifest(UnsupportedVersion)`로 실패. `open_project_storage`는 fallback으로 넘어가 format 1인 정상 세대 중 generation이 가장 큰 것을 `ReadOnlyRecovery`로 엶. 그런 세대가 없으면 `NoValidGeneration` |

즉 format version을 올린 writer가 만든 세대를 구버전 reader가 만나면, 보존된 이전 세대가 있으면 그
세대를 읽기 전용으로 엽니다. `LazyGeneration::open`은 fallback 없이 current만 엽니다.

### 4.2 스키마 버전

| data | 동작 |
|---|---|
| manifest `schema_version` = 제품 schema(1) | 편집 가능(`SchemaDecision::Current`) |
| manifest `schema_version` < 제품 schema, 제품 registry에 경로 있음 | `project::saved_project`·`ops::snapshot`(cache에서 읽는 열기)은 메모리에서만 migration한 읽기 전용(`MigrateInMemory`), 앱 창 cache 열기(`runtime::window_session`)는 편집 가능이 아니면 열지 않음. 디스크는 바꾸지 않음. 지금은 제품 step이 없어 도달하지 않음 |
| manifest `schema_version` < 제품 schema, 경로 없음, 또는 > 제품 schema | 열기 거부(`SchemaRejection::NoPath`·`Newer`). 위 세 경로가 같은 판정 함수를 씀 |
| 저장 | base 세대가 있으면 그 `schema_version`을 그대로 씀. 없으면 1(형식 명세 §13.1) |
| migration 목표 < 현재 | `NoPath`(다운그레이드 경로 없음) |
| migration 목표 > 현재, step 경로 있음 | 새 세대로 변환. 원본 불변 |
| migration 경로 끊김 | `NoPath { stuck_at, target }`, 아무것도 쓰지 않음 |
| chunk pointer `schema_version` | DocumentManifest pointer는 payload로 정한 값(1·2·3)과 같아야 하고, 다르거나 1·2·3이 아니면 `UnsupportedSchema`로 읽기 실패(형식 명세 §9.2). 그 밖의 pointer는 읽기에서 비교하지 않습니다. migration step이 바꾸지 않은 pointer의 payload 스키마 버전은 그대로 보존합니다 |

따라서 제품 schema보다 새 세대는 구버전 앱이 열지 않습니다. 읽기 전용으로 여는 길은 없습니다(manifest에 최소 reader 버전 선언이
없어 안전한지 알 수 없음, ADR-0077 결정 4). §3의 판정 함수는 여전히 열기 경로가 부르지 않습니다(§9 G2).

### 4.3 chunk kind

| data | registry 규칙(`ChunkKindRegistry::resolve`) | 기준 commit의 열기 경로 |
|---|---|---|
| 등록된 kind | `Known` | 존재만 확인. DocumentManifest kind만 열 때 읽음 |
| 모르는 optional kind(bit 31 = 0) | `SkipUnknownOptional` | 존재만 확인. 내용은 요청이 없으면 읽지 않음 |
| 모르는 required kind(bit 31 = 1) | `UnknownRequiredKind` 오류 | 거부하지 않음. 존재만 확인하고 열기 성공(기준 commit에서 `0x80000099`로 재현) |

- 저장 규칙: 새 세대에는 저장 호출자가 넘긴 logical chunk만 남습니다. base에만 있는 pointer는 새
  세대에서 빠집니다(`storage::chunk::planner`). 모르는 kind의 chunk를 다음 세대로 넘기려면 호출자가
  `Clean` 상태로 다시 넘겨야 합니다.
- registry 규칙(ADR-0010)에 따르면 optional kind 추가는 구버전 reader와 호환되고, required kind 추가는
  구버전 reader가 거부해야 합니다. 현재 열기 경로는 이 거부를 하지 않습니다(§9).

### 4.4 tagged field

| data | storage decoder(`take_fields`) | AssetRecord decoder |
|---|---|---|
| 아는 tag | 반환 | 반환(mandatory flag가 정의와 다르면 거부) |
| 모르는 optional tag | 건너뜀(다시 쓰면 사라짐) | 보존(다시 쓸 때 그대로) |
| 모르는 mandatory tag | `UnknownMandatoryTag` | `UnknownMandatoryTag` |
| 정의되지 않은 flags bit | `InvalidFlags` | `InvalidFlags` |

새 optional field 추가는 구버전 reader와 호환됩니다. 새 mandatory field 추가는 구버전 reader가
거부합니다. 현재 tagged record를 쓰는 디스크 형식은 AssetRecord뿐이며, AssetRecord는 아직 chunk로
저장되지 않습니다(형식 명세 §15).

### 4.5 content hash 알고리즘

| data | 동작 |
|---|---|
| `sha256:<hex64>` | 정상 |
| 다른 prefix(`blake3:` 등), 대문자 `SHA256:` | `UnknownAlgorithm`. envelope·pointer는 `InvalidHash`, current pointer는 `InvalidFormat`, scanner·GC는 그 파일을 후보에서 제외 |

### 4.6 YAML 매니페스트와 잠금 파일

| data | 동작 |
|---|---|
| 정의되지 않은 키(어느 매핑이든) | `UnknownKey`. 프로젝트를 열지 못함(`ProbeError::ManifestSchema`) |
| `stellar.yaml` `schema_version`이 엄격 `u32` 아님(`01`, `+1`, `1.0`, `yes` 등) | `InvalidSchemaVersion` |
| `stellar.yaml` `schema_version` = 2 이상 | 받음(값 비교 없음) |
| `stellar.lock.yaml` `schema_version`이 1이 아님 | `InvalidValue`(`UnsupportedVersion`, 엄격 정수가 아니면 `InvalidInteger`) |
| `library_id` 없는 이전 의존성 entry, 6필드 이전 lock entry | `MissingField`(형식 명세 §14.5, §14.6, ADR-0021) |
| ADR-0159 전 `target_profiles` 항목(`id`·`platform`·`minimum_os`·`baseline` 자유 문자열) | 옛 형식 항목으로 읽고 값을 바꾸지 않고 다시 씀. profile로 해석하지 않음(형식 명세 §14.5, ADR-0159 결정 4) |
| 현재 형식 `target_profiles` 항목·`default_target_profile`(ADR-0159)을 ADR-0159 전 reader가 읽음 | `UnknownKey`로 열기 실패(값을 잘못 해석하지 않고 거부) |

따라서 YAML에 키를 하나라도 추가하면 기준 commit의 reader는 그 프로젝트를 열지 못합니다. `stellar.yaml`의
스키마 버전 번호는 현재 호환성 판단에 쓰이지 않고, `stellar.lock.yaml`은 1이 아니면 거부합니다.

### 4.7 앱 로컬 형식

복구 스냅샷은 버전이 정확히 같아야 하며 다르면 `UnsupportedVersion`입니다. 신뢰 목록도 `schema_version`이
정확히 1이어야 합니다. 앱 로컬 데이터는 프로젝트와 함께 이동하지 않습니다.

프로젝트 안 `.stellar/cache/`의 텍스트 원본 저장 기록(ADR-0150)은 Git 밖 cache입니다. 다른 버전이거나, 다른 인코더
(분할 규칙·writer 판)가 만들었거나, 깨졌으면 읽기 쪽이 기록 없음으로 보고 다음 저장이 지금 버전으로 다시 씁니다.
원본·cache 의미에는 영향이 없습니다.

## 5. 변경 종류별 호환성

| 변경 | 구버전 reader(기준 commit) | 필요한 절차 |
|---|---|---|
| envelope·manifest·current pointer 구조 변경 | chunk 읽기 실패 또는 이전 세대로 읽기 전용 fallback(§4.1) | format version 상승 + 새 ADR(ADR-0010) |
| 압축 도입 | 위와 같음 | format version 상승(ADR-0010) |
| 새 hash 알고리즘 | `UnknownAlgorithm` | 새 prefix + 새 ADR + migration(ADR-0004) |
| 새 optional chunk kind | 영향 없음(존재만 확인) | kind 등록 + golden test 갱신 |
| 새 required chunk kind | 규칙상 거부해야 하나 현재는 열림(§4.3) | kind 등록 + golden test 갱신. 구버전 거부가 필요하면 §9 G2 해결이 선행 |
| 기존 kind payload의 스키마 변경 | DocumentManifest는 pointer `schema_version`이 1·2·3이 아니거나 payload로 정한 값과 다르면 `UnsupportedSchema`로 읽기 실패. 그 밖의 kind는 감지하지 않음(§4.2) | migration step 등록 + golden fixture 기대값 갱신 + ADR(ADR-0011) |
| 새 optional tagged field | 건너뛰거나(storage) 보존(AssetRecord) | 없음 |
| 새 mandatory tagged field | `UnknownMandatoryTag` | 스키마 변경으로 취급 |
| `stellar.yaml`·`stellar.lock` YAML 키 추가 | `UnknownKey`로 열기 실패 | 스키마 변경으로 취급. `schema_version` 비교가 없으므로(§4.6) 버전 번호만으로는 구분 불가 |
| 텍스트 원본(`design/`) 파일의 새 선택 키(`guides` ADR-0126, `bindings` ADR-0162 등) | 모르는 키로 거부(열기 실패, 오독 없음) | ADR + 텍스트 원본 명세 갱신. 그 키가 필요한 항목에만 쓰고 파일 `schema_version`은 올리지 않음(ADR-0126 선례). 표기 자체를 바꾸는 변경은 아래 schema `"5"` 행처럼 버전을 올림 |
| numeric registry 값 변경·재사용 | 오독 | 금지(§7 D1) |
| chunk 분할 임계치 변경 | 영향 없음(포맷 필드 아님) | ADR-0012 supersede |
| 텍스트 원본 분할 배치·파일 이름 규칙 변경(ADR-0147) | 영향 없음. reader는 배치 규칙과 파일 이름을 검사하지 않고 `$ref`로 따라감 | ADR + 텍스트 원본 명세 갱신. 옛 배치는 계속 읽고 다음 저장이 새 규칙으로 다시 씀 |
| 텍스트 원본 새 파일 종류(`stellar-part`, ADR-0147) | `$ref` 대상 형식 검사에서 거부(열기 실패, 오독 없음) | ADR + 텍스트 원본 명세 갱신. 그 파일 종류가 필요한 원본에만 씀 |
| 텍스트 원본 읽기 한도 상향(전체 512 MiB·파일 32,768개, ADR-0148) | 64 MiB·4,096개를 넘는 원본은 한도 오류로 거부(열기 실패, 오독 없음) | ADR + 보안·텍스트 원본 명세 갱신. 쓰기도 같은 한도를 검사 |
| 텍스트 원본 전체 크기 1 GiB·`$ref` 깊이 128(ADR-0164) | 512 MiB를 넘는 원본과 `$ref`를 65번 넘게 따라가는 원본은 한도 오류로 거부(열기 실패, 오독 없음) | ADR + 보안·텍스트 원본 명세 갱신. 그런 원본은 이 변경 전에는 저장이 거부되던 문서이고, 쓰기 배치·bytes는 그대로 |
| 텍스트 원본 schema `"5"`(식 문장·View 변수·Variant 목록과 그 값 리터럴, ADR-0161. node `bindings`의 식은 세지 않음) | `"5"` 파일을 모르는 텍스트 원본 버전으로 거부(열기 실패, 오독 없음) | 스키마 변경으로 취급. 새 표기가 있는 파일만 `"5"`로 쓰고 `"4"` 파일의 옛 표기도 계속 읽음 |
| node 항목 선택 키 `bindings`(ADR-0162) | 모르는 키(`알 수 없는 키: bindings`, Unsupported)로 거부(열기 실패, 오독 없음) | ADR + 텍스트 원본 명세 갱신. binding이 있는 node에만 쓰고 파일 버전은 그대로 |
| 컴포넌트 정의 파일 node의 선택 키 `bindings`와 인스턴스 property override의 선택 키 `literal`(ADR-0165) | 모르는 키로 거부(열기 실패, 오독 없음) | ADR + 텍스트 원본 명세 갱신. 정의 node Binding이 있는 node, `type`·`value`로 쓸 수 없는 override 값에만 쓰고 파일 `schema_version`은 그대로. 이전에는 원본에 쓸 수 없던(저장 거부) 의미라 표기가 바뀌는 기존 파일이 없음 |
| component library bytes(`component-library` chunk payload, schema 1)의 확장 절 tag `0x01`(정의 node Binding, ADR-0165 결정 1) | 남는 bytes로 거부(읽기 실패, 조용히 버리지 않음) | ADR. Binding이 있을 때만 entry 목록 뒤에 씀. 없으면 bytes가 이전과 같고 chunk kind·schema version은 그대로. 제품 경로는 이 chunk를 옛 generation 읽기에만 씀 |

## 6. 과거 fixture 검증

기준 commit에서 실행해 확인한 항목입니다(실행 기록: `docs/task-reports/XXVIII.2.4.md`).

| 검증 | 대상 | 고정하는 호환성 |
|---|---|---|
| `cargo xtask test-migrations` | `v1-minimal`, `v1-two-views` | storage 스키마 1인 과거 fixture가 제품 registry로 `LATEST_SCHEMA`(= 제품 schema 1)에 도달하고(지금은 step 없음) payload snapshot이 기대값과 같으며 결과가 제품 열기 판정에서 편집 가능 |
| `migration_git_fixture.rs` | v1 세대 | storage 시험용 noop v1→v2 migration 뒤 Git working tree가 바뀌지 않음(cache는 Git 밖, `git status`가 빔) |
| conformance corpus `text-source` 항목(`cargo xtask conformance`) | 텍스트 원본 `design` 폴더 | schema `"4"` hex 표기 파일 읽기(`text-source-schema-4-hex`), 모르는 버전 거부, 다시 쓴 bytes(ADR-0171) |
| `storage::chunk::envelope` `golden_header_bytes_are_fixed` | format 1 header | format version 1 envelope bytes가 바뀌지 않음 |
| `storage::generation::manifest` `golden_header_layout_is_fixed`, `golden_round_trip` | format 1 manifest | encoder 출력이 형식 명세 §10.1 순서로 직접 조립한 bytes와 같고, decode 뒤 재인코딩이 byte-identical |
| `storage::chunk::path` `golden_path_for_known_hash` | object 경로 | chunk 경로 형식이 바뀌지 않음 |
| `storage::chunk::kinds` golden test | kind code | 초기 kind code 값 고정 |
| `docs/fixtures/storage/canonical-primitives.yaml` | primitive bytes | canonical primitive 인코딩 고정 |
| `storage::migration::compat` 테스트 | §3 표 | 판정 matrix |
| `storage::migration::registry` 테스트 | step registry | gap·역방향·중복·초과 거부 |
| seed corpus `manifest_minimal.hex`, `chunk_golden_test.hex` 등 | format 1 파일 | 보안 문서 §9.1 |

과거 fixture 규칙: 새 스키마 버전을 추가할 때 과거 fixture는 그대로 두고 기대 snapshot만 최신 버전으로
갱신해야 합니다(`xtask::migration_fixtures` module 문서, ADR-0011 Migration).

## 7. deprecation 정책

현재 ADR로 확정된 규칙입니다.

| ID | 규칙 | 근거 |
|---|---|---|
| D1 | numeric 값(chunk kind code, `TypedValue`·`ColorSpace` tag, `ErrorCode`, `PropertyKey`, field tag 등)은 재사용하거나 바꾸면 안 됩니다. 새 값은 끝에 추가합니다. 바꾸려면 해당 ADR을 supersede하고 migration을 정의합니다. | ADR-0007, ADR-0008, ADR-0010 |
| D2 | envelope·manifest·경로·current pointer·ViewTree payload 형식을 바꾸려면 format version을 올리고 새 ADR을 둡니다. 지원하지 않는 format version은 거부합니다. | ADR-0010 |
| D3 | hash 알고리즘 교체는 새 prefix 등록(새 ADR)으로만 합니다. 기존 `sha256:` 값은 다시 해석하지 않고, 재해싱은 migration으로만 합니다. | ADR-0004 |
| D4 | 스키마 변경은 migration step 등록과 golden fixture 기대값 갱신으로 도입하고, 보호 경로 정책에 따라 같은 diff에 ADR을 둡니다. | ADR-0011 |
| D5 | migration은 전진만 합니다(`to > from`). 자동 다운그레이드는 없습니다. 실패하면 원본 세대를 바꾸지 않습니다. 결과는 Git commit 없이 working tree 변경으로 남깁니다. | ADR-0011, 기술 아키텍처 §36 |
| D6 | 기존 세대와 chunk 파일은 불변입니다. 형식·정책 변경은 이후 저장이 만드는 새 세대에만 반영되며 기존 세대를 다시 쓰지 않습니다. | ADR-0010, ADR-0012 Migration |
| D7 | optional chunk kind 추가는 호환 변경, required chunk kind 추가는 구버전 reader가 거부하는 비호환 변경입니다. | ADR-0010 Compatibility |
| D8 | `Typography` placeholder를 정식 구조로 바꿀 때 tag `0x0C`를 유지합니다. | ADR-0008 Migration |

## 8. 정하지 않은 사항

아래는 어떤 ADR도 정하지 않았습니다. 정하려면 새 ADR이 필요합니다.

1. `minimum_reader_version`·`minimum_writer_version`을 디스크 어디에 기록할지(ADR-0011).
2. 열기 경로가 §3 판정과 chunk kind registry를 언제 적용할지. manifest `schema_version`은 제품 판정(§4.2)으로 적용합니다(ADR-0077 결정 4).
3. 과거 스키마 버전 지원 기간과, 오래된 migration step을 제거할 수 있는 조건.
4. 형식 요소를 deprecated로 표시하는 방법(경고, 진단, 문서 표기).
5. 앱 release 번호와 형식·스키마 버전의 대응, 공개 형식 버전 동결(XXVIII.3.1, XXVIII.3.3).
6. `stellar.yaml`의 `schema_version` 비교 규칙. 의존성 선언·lock 모델 통합은 ADR-0021이 정했습니다.
7. 기술 아키텍처 §19 경로 이름과 구현 경로 중 어느 쪽으로 맞출지(ADR-0010).

## 9. 기술 아키텍처 §36과 현재 구현의 차이

| ID | §36 요구 | 현재 구현 |
|---|---|---|
| G1 | 프로젝트에 네 버전 기록 | manifest에 `schema_version`만 기록 |
| G2 | 새 스키마를 구버전에서 편집 금지, 안전한 경우 읽기 전용 | 새 제품 schema 세대는 열기 판정이 거부함(편집도 읽기도 안 됨, §4.2). 읽기 전용으로 열 근거(최소 reader 버전 선언)가 없음. 모르는 required chunk kind는 열기가 거부하지 않음(§4.3) |
| G3 | 최신 앱은 이전 프로젝트를 결정론적으로 migration | 열기는 낮은 schema를 메모리에서만 migration한 읽기 전용으로 열고, 디스크 migration은 명시 명령 `stellar migrate`(`ops::migrate`, `run_migration`)만 함. 제품 step이 아직 없음 |
| G4 | migration 원자적, 실패 시 원본 불변, 자동 다운그레이드·자동 commit 금지 | 충족(§4.2, §6) |
