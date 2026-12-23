# Stellar 파일 포맷 보안 한도와 parser 요구사항

- 문서 종류: 규범(normative) 명세. 구현된 한도와 동작을 코드에서 모았습니다.
- WBS: XXVIII.1.4
- 기준 commit: `78a574a` 위의 구현(R5는 `24728e3`, §1·§3·§5.5·§5.6·§6과 R1·R2·R3은 `58976e0`에 맞춰 갱신). 형식 자체는
  [`stellar-format.md`](stellar-format.md)(XXVIII.1.2,
  이하 "형식 명세")가 정합니다. 이 문서의 절 번호 앞의 "형식 §"는 그 문서의 절입니다.
- 표기: 형식 명세 §0과 같습니다("해야 합니다", "하면 안 됩니다", "현재 구현", 근거 표기
  `storage::chunk::store` 등).

## 1. 위협 모델

기술 아키텍처 §37.1은 신뢰되지 않은 프로젝트를 전제합니다. clone한 저장소, 받은 압축 파일, 다른
사람이 수정한 working tree의 모든 파일은 공격자가 만들 수 있다고 봅니다. 신뢰 상태와 무관하게 아래
parser는 이런 입력을 처리합니다.

| 입력 | 공격자 제어 | 처리 코드 |
|---|---|---|
| `stellar.yaml`, `stellar.lock.yaml` | 예 | `project::yaml::loader`, `project::manifest`, `project::lock` |
| 텍스트 원본 `design/**/*.stellar.yaml`(Git 원본) 파일 내용·파일 이름·디렉터리 구조 | 예 | `project::document_io::source_v4`, `project::document_io::session`, `project::yaml::loader`(§4·§4.1) |
| `.stellar/cache/chunks/current` | 예(Git 밖이지만 받은 압축 파일·작업 트리에 있을 수 있음) | `storage::generation::current` |
| `.stellar/cache/chunks/generations/*` 파일 내용·파일 이름 | 예(같음) | `storage::generation::{manifest, loader, scanner}` |
| `.stellar/cache/chunks/objects/**` 파일 내용·파일 이름·디렉터리 구조 | 예(같음) | `storage::chunk::{envelope, store}`, `storage::gc::sweep` |
| `.stellar/cache/text-source.stamp`·`text-source.layout`, `.stellar/journal/**` | 예(같음) | `project::document_io::session`, `storage::journal` |
| chunk payload(DocumentManifest, ViewTree, subtree) | 예(hash가 맞게 다시 만들 수 있음) | `project::document_io::{manifest, load}`, `storage::chunk::view_tree`, `document::record_codec` |
| 프로젝트 안의 symlink | 예 | 모든 파일 접근(§6) |
| 복구 스냅샷, 신뢰 목록(앱 로컬 데이터 영역) | 아니오(같은 사용자 계정) | `project::recovery_payload`, `project::trust_store` |
| 제품 저장소의 `config/*.yaml` | 아니오(제품과 함께 배포) | `storage::chunk::budget`, `storage::gc::retention`, `document::open_limits`, `assets::policy` |

content hash는 무결성 검증용입니다. 공격자는 payload를 바꾸고 hash와 파일 이름을 맞게 다시 만들 수
있으므로, hash 일치는 "의도한 내용"이 아니라 "주소와 내용이 서로 맞음"만 보장합니다(ADR-0004
Security).

## 2. 공통 parser 요구

모든 프로젝트 파일 parser는 다음을 지켜야 합니다.

| ID | 요구 | 근거 |
|---|---|---|
| P1 | malformed 입력에서 panic하면 안 됩니다. release profile은 `panic = "abort"`(II.1.3)라 panic은 프로세스 종료, 곧 서비스 거부입니다. 오류는 구조화된 타입으로 반환합니다. | ADR-0009, ADR-0015, `docs/architecture/panic-policy.md` |
| P2 | 길이 프리픽스는 남은 입력과 비교한 뒤에만 slice합니다. 큰 길이는 할당 없이 `LengthOverflow`입니다. | `storage::canonical::decode::take_bytes` |
| P3 | 입력에 적힌 count로 메모리를 미리 크게 잡으면 안 됩니다. 선할당은 아래 §3.3의 상한까지만 하고, 나머지는 실제로 읽은 항목만큼 늘립니다. | §3.3 |
| P4 | 중첩 구조는 반복(iterative)으로 처리하거나 깊이 상한을 둡니다. 재귀 descent로 stack을 소모하면 안 됩니다. | `project::yaml::loader`, `project::yaml::writer::check_structure` |
| P5 | 컨테이너가 끝을 정하는 형식은 정확히 끝까지 소비합니다(`TrailingBytes`). | 형식 §3.7 |
| P6 | 손상 데이터를 자동으로 고치거나 지우면 안 됩니다. 열기는 디스크에 쓰지 않습니다. | 형식 §6.4, §12 |
| P7 | 파일 경로는 `ContentHash` 등 검증된 타입에서만 만듭니다. 파일 이름을 해석할 때도 같은 parser를 씁니다. | `storage::chunk::path`, `storage::generation::loader::manifest_path`, `assets::path` |
| P8 | 첫 오류에서 멈추고 그 오류를 보고합니다. 나머지 입력은 결과에 영향을 주지 않습니다. | `project::yaml::loader::load_restricted`, 각 decoder |

P1 보충: 제품 decoder의 `expect`는 앞에서 증명한 불변식에만 씁니다. 예를 들어 `take_array`는
길이를 확인한 slice를 배열로 바꾸고, `ContentHash::from_str`은 모든 문자가 ASCII 16진수임을 확인한 뒤
2 byte씩 slice합니다(ADR-0015가 고친 결함).

## 3. binary 형식 한도

### 3.1 고정 크기

| 항목 | 값 | 근거 |
|---|---|---|
| content hash 문자열 | 정확히 71 byte(`sha256:` + 64) | `storage::hash` |
| chunk envelope header | 99 byte(SHA-256) | `storage::chunk::envelope` |
| chunk pointer | 99 byte(SHA-256) | `storage::chunk::pointer` |
| generation manifest 최소 크기 | 49 byte(parent 없음, pointer·root 0개). parent가 있으면 57 byte | `storage::generation::manifest` |
| manifest의 pointer·root 항목 | 99 byte, 16 byte | 같음 |
| ViewTree payload | 20 byte + 항목당 32 byte | `storage::chunk::view_tree` |
| DocumentManifest View 항목 | 32 byte | `project::document_io::manifest` |
| `.stellar/cache/chunks/current` | 정확히 72 byte(SHA-256). 읽기 상한도 72 byte | `storage::generation::current` |

### 3.2 값 범위

| 항목 | 범위 | 위반 시 |
|---|---|---|
| 길이 프리픽스 | `u32`(최대 4,294,967,295), 그리고 남은 입력 이하 | `LengthOverflow` |
| count(map, field, pointer, root, subtree, View) | `u32`. 항목마다 입력을 소비하므로 실제 상한은 입력 길이입니다 | 입력이 모자라면 `UnexpectedEof`·`LengthOverflow` |
| `bool` | `00`·`01` | `InvalidBool` |
| float | 유한 값, `-0.0` 아님 | `InvalidFloat` |
| field flags | `00`·`01` | `InvalidFlags` |
| generation | 1 이상 | `ZeroGeneration` |
| parent generation | generation 미만 | `InvalidParent` |
| chunk·manifest format version | 1 | `UnsupportedVersion` |

### 3.3 선할당 상한

| decoder | count 필드 | 선할당 상한 | 근거 |
|---|---|---|---|
| canonical map·field 레코드 | entry·field 수 | 0(선할당 없음) | `storage::canonical::decode` |
| generation manifest | pointer 수, root 수 | 각각 1,024 | `storage::generation::manifest` |
| ViewTree payload | subtree 수 | 1,024 | `storage::chunk::view_tree` |
| DocumentManifest payload | View 수 | 1,024 | `project::document_io::manifest` |
| `DocumentDefinition` | View·page·document 수 | 각각 1,024 | `document::definitions` |
| `SubtreeRecords` | node 수, modifier stack 수 | 각각 4,096 | `document::record_codec` |
| 복구 스냅샷 | 미저장 chunk·탭 수 / 선택 수 | 1,024 / 4,096 | `project::recovery_payload` |

### 3.4 정하지 않은 한도(현재 구현)

- 파일 하나의 읽기 상한(보안 감사 STOR-1): chunk 파일 268,435,456 byte(256 MiB, `storage::chunk::store`), manifest 파일
  67,108,864 byte(64 MiB, `storage::generation::loader`), current pointer 72 byte, `stellar.yaml` 1 MiB(제한 loader 입력 상한,
  `project::probe`). 상한을 넘는 파일은 읽지 않고 거부하며, 정규 파일이 아니면(FIFO·장치·디렉터리) 읽지 않습니다
  (`storage::fs_guard`). 상한 안에서는 파일 전체를 메모리로 읽은 뒤 검증합니다. 쓰기도 다시 읽을 수 없는 크기의 chunk·manifest를
  기록하지 않습니다.
- envelope의 uncompressed length는 `u64`이며 상한이 없습니다. 실제 payload 길이와 같은지만 봅니다.
- chunk 분할 임계치 256 KiB(`config/performance-budgets.yaml`의 `storage.chunk_split_threshold_bytes`,
  ADR-0012)는 저장 최적화이지 입력 한도가 아닙니다. 임계치를 넘는 chunk(`oversized`)도 정상입니다.
- manifest의 pointer 수, 문서·View·node 수의 형식 상한은 없습니다(입력 길이가 상한). 문서 트리 깊이는
  문서 validator가 View root 기준 64(`document::validate::MAX_NODE_DEPTH`)로 제한합니다.
- fallback scanner가 검증하는 후보 manifest 수에 상한이 없습니다. 후보마다 manifest 전체를 읽고 모든
  pointer의 chunk 존재를 확인하므로, `.stellar/cache/chunks/generations/`의 파일 수와 크기에 비례해 시간이 듭니다.

## 4. 제한 YAML 한도

근거: `project::yaml::loader`, `project::yaml::writer`.

| 한도 | 값 | 판정 | 오류 코드 |
|---|---|---|---|
| 입력 크기 `MAX_INPUT_BYTES` | 1,048,576 byte(1 MiB) | UTF-8 byte 길이 > 상한이면 거부. 정확히 1 MiB는 허용 | `input-too-large` |
| 문자 집합 | YAML 1.2 `c-printable` | TAB, LF, CR, U+0020\~U+007E, U+0085, U+00A0\~U+D7FF, U+E000\~U+FFFD, U+10000\~U+10FFFF만 허용. 위반 문자의 줄·열 보고 | `non-printable` |
| 중첩 깊이 `MAX_NESTING_DEPTH` | 64 | 매핑·시퀀스 중첩 64단계까지 허용, 65단계째 거부 | `nesting-too-deep` |
| 이벤트 선읽기 `MAX_EVENT_LOOKAHEAD_CHARS` | 32,768 문자 | 이벤트 하나를 만들려고 scanner가 직전 이벤트 이후 상한을 넘는 문자를 읽어야 하면 거부(너무 긴 스칼라, 버퍼링되는 flow collection, 이어진 주석·공백) | `lookahead-too-large` |
| implicit key 길이(writer) | 1,024 문자 | 넘으면 explicit key(`? `)로 씀 | — |

- 크기와 문자 검사는 하위 parser를 부르기 전에 합니다. NUL은 `non-printable`로 거부합니다. 하위
  scanner는 NUL을 입력 끝으로 다루므로, 거부하지 않으면 Git이 보는 내용과 Stellar가 읽는 내용이
  달라집니다.
- 이벤트는 하나씩 당겨 처리합니다(재귀 `load` 사용 안 함). 깊은 block 중첩에서도 stack overflow가
  없습니다.
- 중복 키는 매핑마다 무작위 seed(`RandomState`) hash 집합으로 선형 시간에 판정하고, hash가 겹칠 때만
  실제 키를 비교합니다. 입력이 hash 충돌을 고를 수 없습니다.
- 파일로 쓰는 writer(`write_canonical_checked`)는 같은 한도를 기록 전에 강제합니다. 출력이 1 MiB를
  넘으면 `OutputTooLarge`, loader가 다시 읽지 못하면 `NotReloadable`, 다시 읽은 값이 다르면
  `RoundTripMismatch`이며, 이때 텍스트를 반환하지 않습니다.
- **현재 구현**: `probe_project`는 `stellar.yaml` 전체를 `read_to_string`으로 읽은 뒤 크기를
  검사합니다. 1 MiB 상한은 parser 비용의 상한이지 읽기 메모리의 상한이 아닙니다. UTF-8이 아닌 파일은
  `ManifestRead`(읽기 실패)입니다.

### 4.1 다중 파일 텍스트 원본 크기 한도

근거: `project::document_io::source_v4::project`(`read_dir`, `check_write`, `check_write_sizes`, `SourceSize`),
`project::document_io::session::commit_source_plan`·`commit_files`. 결정: ADR-0148(한도), ADR-0164(전체 크기 1 GiB, `$ref` 깊이).

| 한도 | 값 | 판정 | 오류 |
|---|---|---|---|
| 파일 하나 | 1,048,576 byte(1 MiB, `MAX_INPUT_BYTES`) | metadata 크기 > 상한이면 거부. 정확히 1 MiB는 허용 | `Invalid`(`file-too-large`), 그 파일 경로와 크기 |
| 파일 수 `MAX_PROJECT_FILES` | 32,768 | `design/` 아래 모든 `.stellar.yaml`(기본값 세트·추가 root 문서 포함) 수 > 상한이면 거부 | `Invalid`(`file-too-large`). 읽기는 상한을 넘은 첫 파일과 "상한+1개 이상"(목록이 그 자리에서 멈춤), 쓰기 검사는 실제 파일 수와 상한 |
| 전체 크기 `MAX_PROJECT_BYTES` | 1,073,741,824 byte(1 GiB) | 같은 범위 bytes 합 > 상한이면 거부. 정확히 1 GiB는 허용 | `Invalid`(`file-too-large`), 합계와 상한 |
| 컴포넌트 몫 파일 수 `MAX_COMPONENT_FILES` | 4,096 | 그 가운데 `components/` 바로 아래 `.stellar.yaml` 수 > 상한이면 거부 | `Invalid`(`file-too-large`), 파일 수와 상한 |
| 컴포넌트 몫 크기 `MAX_COMPONENT_BYTES` | 67,108,864 byte(64 MiB) | 같은 범위 bytes 합 > 상한이면 거부. 정확히 64 MiB는 허용 | `Invalid`(`file-too-large`), 합계와 상한 |
| `$ref` 깊이 | 문서 깊이 상한(64)의 두 배(128) | View 파일에서 `$ref`를 따라온 횟수가 넘으면 그 파일을 해석하기 전에 거부. 묶음이 참조한 Frame 하위 파일은 묶음 자식과 같은 node 깊이라 `$ref` 두 번에 node 깊이가 하나 이상 늘어, 문서 깊이 상한 안의 문서는 이 안에 듭니다 | `Invalid` |

- 컴포넌트 몫은 컴포넌트 정의만 읽는 경로(`component_source::read_project_library`·`project_source_index`·`read_library`, HEAD
  컴포넌트 라이브러리 `saved_project::head`)의 한도와 같은 상수입니다. 그 경로들은 `components/` 바로 아래 파일만 보므로, 아래
  폴더의 파일은 컴포넌트 몫에 넣지 않고 전체 몫에만 셉니다(ADR-0148 결정 4). 그 경로의 한도 오류도 같은 `Invalid`
  (`file-too-large`, `components/<파일>` 위치와 크기·합계·상한)입니다(ADR-0148 교차 검토 개정).
- 읽기(`read_dir`)는 파일 목록과 metadata 크기만 먼저 모아 위 다섯 크기 한도를 판정하고, 통과할 때만 내용을 읽습니다. 목록은
  파일 수 상한을 넘는 순간 멈춥니다. 읽기 오류는 그 파일(합계 한도면 목록 순서로 처음 넘긴 파일) 위치를 붙입니다(ADR-0149
  결정 5). 목록은 폴더마다 이름순이고 하위 폴더는 그 이름 자리에서 먼저 훑습니다. 그래서 경로 문자열 순서와 달리
  `x/` 안 파일이 `x.stellar.yaml`보다 앞입니다. 쓰기 검사(`check_write`)의 합계 한도 오류는 위치가 없습니다.
  목록 뒤에 파일이 커지면 남은 예산을 상한으로 다시 막습니다(`storage::source_file::read`).
  symlink(폴더·파일)는 따르지 않고 거부합니다.
- 쓰기도 같은 한도를 씁니다. 원본 저장(앱 창 자동 저장·CLI·MCP·엔진 session의 `commit_source_plan`, 옛 배치 변환·adopt·
  asset 정리의 `commit_files`)은 저장 journal을 쓰기 전에, export(`write_new`)는 폴더를 만들기 전에 `check_write`
  (`check_write_sizes`)로 쓰기 뒤 읽기가 볼 원본(새로 쓸 파일 + 디스크에 남는 다른 `.stellar.yaml`)을 컴포넌트 몫까지
  셉니다. 넘으면 아무것도 쓰지 않습니다. 그래서 이 경로들로 저장에 성공한 원본은 전체 원본 읽기와 컴포넌트만 읽는 경로
  모두에서 같은 한도로 다시 읽힙니다. 디스크 목록을 읽지 못하면(UTF-8이 아닌 파일 이름 포함) 저장은 쓰기 실패(journal
  I/O)입니다(ADR-0148 개정, ADR-0164 결정 1).
- 컴포넌트 원본을 직접 쓰는 경로(`component_source::create`·`add_frame`·`resize`·`edit_root`, CLI `component-source`)도 쓰기
  전에 같은 한도를 봅니다. 프로젝트의 `design/components`면 `check_write_sizes`로 전체와 컴포넌트 몫을, 프로젝트 밖 폴더면
  컴포넌트 몫만 셉니다. conflict 세션 적용(`merge-driver resolve --apply`)도 쓰기 전에 `check_write_sizes`를 부릅니다(ADR-0148
  교차 검토 개정).
- **현재 구현의 빈틈**: driver 없는 일반 Git 병합과 Git checkout·pull은 한도를 넘는 원본을 작업 트리에 쓸 수 있습니다. 그런
  원본은 쓰기가 아니라 열기(`read_dir`)가 거부합니다.
- 적합성 corpus의 `text-source-file-too-large`·`text-source-total-too-large`·`text-source-component-bytes-too-large` 항목이 파일
  하나·전체·컴포넌트 몫 크기 한도의 거부와 위치를 고정합니다(`generate` 지시로 sparse 파일을 만듦, ADR-0171). 두 파일 수 한도는
  실행마다 만들 파일이 수천\~수만 개라 corpus에 넣지 않았습니다.
- 1 MiB는 parser 비용의 상한이고 1 GiB는 원본 전체를 메모리에 읽는 양의 상한입니다. 1 GiB는 성능 계약의 프로젝트 규모
  (전체 1,000,000 node, 기술 아키텍처 §5.3)를 담도록 정했습니다. 그 규모의 기준 fixture(`project-1m`)가 716,096,461 bytes입니다
  (ADR-0164 결정 2, 처음 값 512 MiB는 활성 문서 규모 기준이었음, ADR-0148).

## 5. malformed 입력 동작

각 표의 "효과"는 열기 경로(형식 §12)에서 생기는 결과입니다.

### 5.1 canonical primitive

| 입력 | 오류 | 근거 |
|---|---|---|
| 필요한 byte보다 짧음 | `UnexpectedEof { needed, remaining }` | `storage::canonical::decode` |
| 길이 프리픽스 > 남은 입력 | `LengthOverflow { len, remaining }` | 같음 |
| bool `02`~`ff` | `InvalidBool` | 같음 |
| 비 UTF-8 문자열 | `InvalidUtf8` | 같음 |
| NaN·±Inf·`-0.0` bit | `InvalidFloat` | 같음 |
| map key 중복 / 역순 | `DuplicateKey` / `MisorderedKey` | 같음 |
| field tag 중복 / 역순 | `DuplicateTag` / `MisorderedTag` | 같음 |
| field flags bit1~7 | `InvalidFlags` | 같음 |
| 모르는 mandatory tag | `UnknownMandatoryTag` | 같음 |
| 끝의 남은 bytes | `TrailingBytes` | 같음 |

field 하나의 판정 순서는 tag 읽기 → flags 읽기 → flags 검사 → payload 읽기 → 순서·중복 검사 →
known/unknown 판정입니다.

### 5.2 content hash 문자열

| 입력 | 오류 |
|---|---|
| `:` 없음 | `MissingSeparator` |
| `sha256` 아닌 이름(대소문자 구분) | `UnknownAlgorithm` |
| hex 부분 byte 길이 ≠ 64 | `InvalidLength` |
| hex 부분에 `[0-9a-f]` 아닌 문자(대문자, 다중 byte UTF-8 포함) | `InvalidHexDigit { found }`(첫 위반 문자) |

ADR-0015 발견(XVI.6.2): byte 길이 64인 hex 자리에 2·3·4 byte UTF-8 문자가 있으면 이전에는 문자 경계
안쪽을 slice해 panic했습니다. 지금은 slice 전에 모든 문자를 검사합니다. 각 진입점의 결과:

| 진입점 | 결과 |
|---|---|
| chunk envelope payload hash | `EnvelopeError::InvalidHash` |
| chunk pointer content hash | `PointerCodecError::InvalidHash` → `ManifestError::Pointer` |
| `.stellar/cache/chunks/current` 내용 | `CurrentPointerError::InvalidFormat` |
| `.stellar/cache/chunks/generations/` 파일 이름 | 후보에서 제외(오류 아님) |
| `.stellar/cache/chunks/objects/` 파일 이름(GC) | sweep 대상에서 제외 |

### 5.3 chunk 파일 읽기

| 입력 | 오류(`ChunkStoreError`) | 효과 |
|---|---|---|
| 파일 없음 | `MissingChunk` | 열기 시점이면 `LoadError::MissingChunk`(존재만 확인), 읽기 시점이면 `LazyLoadError::Chunk` |
| 읽기 실패 | `Io` | 같음 |
| magic·version·hash 형식 위반, header 절단 | `Envelope(...)` | 읽기 실패 |
| header kind ≠ pointer kind | `KindMismatch` | 읽기 실패 |
| payload 길이 ≠ uncompressed length | `LengthMismatch` | 읽기 실패 |
| header hash ≠ 요청 주소 | `AddressMismatch` | 읽기 실패 |
| payload 재해시 불일치(bit 손상) | `PayloadHashMismatch` | 읽기 실패 |
| 쓰기 대상에 다른 내용의 파일이 이미 있음 | `CorruptExisting` | 저장 실패, 덮어쓰지 않음 |

### 5.4 generation manifest

| 입력 | 오류(`ManifestError`, `LoadError`) |
|---|---|
| 파일 없음 | `LoadError::MissingManifest` |
| 파일 bytes hash ≠ 파일 이름의 hash | `LoadError::ManifestHashMismatch` |
| magic 불일치 / version ≠ 1 | `BadMagic` / `UnsupportedVersion` |
| generation 0 / parent ≥ generation | `ZeroGeneration` / `InvalidParent` |
| pointer 역순, 완전 중복 | `MisorderedPointers` |
| 같은 ChunkId, 다른 hash(오름차순) | `PointerSet(ConflictingChunkId)` |
| 같은 ChunkId, 같은 hash, 다른 kind | `PointerSet(DuplicateChunkId)` |
| root document id 중복 | `DuplicateRootDocument` |
| pointer 안 hash 문자열 위반 | `Pointer(InvalidHash)` |
| 끝의 남은 bytes, 절단 | `Decode(TrailingBytes)`, `Decode(UnexpectedEof)` 등 |
| project id ≠ 기대값 | `LoadError::WrongProjectId` |

### 5.5 current pointer

| 입력 | 오류(`CurrentPointerError`) |
|---|---|
| 파일 없음 | `Missing`(저장 경로에서는 "첫 저장" 상태) |
| 72 byte를 넘음 | `InvalidFormat`(읽지 않음) |
| 마지막 LF 없음 | `InvalidFormat` |
| LF 두 개 이상 | `InvalidFormat` |
| CRLF | `InvalidFormat`(hex 길이 65) |
| hash 형식 위반 | `InvalidFormat` |
| 비 UTF-8 | `Io` |

### 5.6 열기 결과

| 상황 | 결과(`storage::generation::open`) |
|---|---|
| current 세대 검증 통과 | `OpenOutcome::Current` |
| current 실패, 검증을 통과한 다른 세대 있음 | `OpenOutcome::ReadOnlyRecovery { fallback, current_error }`. current pointer는 그대로 |
| current 실패, 통과한 세대 없음 | `OpenError::NoValidGeneration` |
| `.stellar/cache/chunks/generations/` 읽기 실패 | `OpenError::Scan` |

fallback scanner는 이름이 형식에 맞지 않는 파일과 검증에 실패한 후보를 조용히 건너뜁니다. 디스크를
바꾸지 않습니다.

### 5.7 문서 chunk payload

| 입력 | 오류(`LoadDocumentError`) |
|---|---|
| DocumentManifest payload 형식 위반, View 항목 불일치 | `Manifest(...)` |
| 요청 문서의 DocumentManifest 없음 | `UnknownDocument` |
| 참조 chunk 읽기 실패(§5.3) | `Read` |
| ViewTree payload 형식 위반, subtree root 중복 | `ViewTree` |
| ViewTree root ≠ View root frame | `ViewRootMismatch` |
| subtree payload 형식 위반, 알 수 없는 node kind | `Subtree` |
| subtree root ≠ ViewTree 항목 | `SubtreeRootMismatch` |
| 합친 레코드의 불변식 위반(ID 중복·NIL, root, 부모 cycle, OrderKey 중복, 참조 종류, modifier cycle, 깊이 > 64 등) | `Model(...)` |

대상이 없는 참조는 오류가 아니라 미해결 진단(`DocumentDiagnostics`)입니다(`document::validate`).

### 5.8 YAML과 매니페스트

| 입력 | 결과(`project::probe`) |
|---|---|
| root에 `stellar.yaml`·`.git`이 함께 없음 | `ProbeError::Root` |
| 파일 읽기 실패(비 UTF-8 포함) | `ProbeError::ManifestRead` |
| §4 한도 위반, 형식 §14.2 거부 구조, 문법 오류 | `ProbeError::ManifestSyntax(LoaderError)`(줄·열·코드) |
| 스키마 위반(누락·모르는 키·종류·버전 형식) | `ProbeError::ManifestSchema` |
| 신뢰되지 않은 프로젝트에서 `stellar.yaml`이 symlink | `SafeProbeError::UntrustedSymlinkRefused`(`safe_probe`) |

신뢰되지 않은 프로젝트의 safe probe는 Git과 필터를 실행하지 않습니다(`project::probe::safe_probe`).

## 6. 파일 시스템 경계

- 경로 생성(P7): chunk·manifest·에셋 경로는 hash 타입에서만 만들고 경로 문자는 `[a-z0-9]`, `-`, `.`,
  `/`뿐입니다. `..`나 구분자를 넣을 방법이 없습니다.
- 파일 이름 해석: scanner와 GC는 `<alg>-<hex64>.<확장자>` 이름만 content hash parser로 해석하고 나머지
  이름은 무시합니다. 임시 파일(`.<name>.tmp-<pid>-<n>`)은 GC 대상이 아닙니다. 강제 종료로 남은 임시
  파일은 현재 정리하지 않습니다.
- **symlink(cache 읽기·쓰기)**: chunk·manifest·current 읽기는 파일 symlink를 따르되(기술 아키텍처 §19.3) 연 handle이 정규
  파일이고 §3.4의 상한 이하일 때만 읽습니다(`storage::fs_guard`, 보안 감사 STOR-1·4). 쓰기는 cache 폴더 경로의 구성 요소가
  symlink면 따라가지 않고 거부하고, 같은 이름 파일의 dedup 검증은 기존 항목을 따라가지 않습니다.
- **GC와 symlink**: sweep(`storage::gc::sweep`)은 cache의 고정 구조(`objects/<shard>/<alg>-<hex>.starchunk`,
  `generations/<alg>-<hex>.starmanifest`)만 보고, 항목 종류를 따라가지 않고 판정해 symlink는 따라가지도 지우지도 않습니다.
  cache 폴더나 shard 항목이 symlink면 아무것도 지우지 않고 그 경로를 이월로 보고합니다. 삭제 직전에 파일과 위 디렉터리가 수집
  때와 같은 항목인지 다시 확인합니다(보안 감사 STOR-2·3). 이 문서를 처음 쓸 때는 sweep이 symlink 디렉터리를 따라가 프로젝트 밖
  파일을 지울 수 있었습니다(`docs/task-reports/XXVIII.1.4.md`, 알려진 위험 R1).
- 텍스트 원본 읽기(`read_dir`)는 폴더·파일 symlink를 따르지 않고 거부합니다(§4.1).

## 7. 앱 로컬 형식

프로젝트 밖 앱 데이터 영역의 형식도 같은 decoder 규칙을 씁니다.

- 복구 스냅샷(`project::recovery_payload`): 첫 필드 `RECOVERY_PAYLOAD_VERSION`(`u32`, 현재 1)이 다르면
  `UnsupportedVersion`. canonical primitive를 쓰고 비유한 viewport를 거부합니다. 선할당 상한은 §3.3과
  같습니다.
- 신뢰 목록(`project::trust_store`): 제한 YAML loader로 읽으며 `TRUST_STORE_SCHEMA_VERSION` = 1입니다.

## 8. 에셋 import 한도

에셋 import 입력은 사용자가 고른 파일이며 프로젝트 parser는 아니지만, 결과가 프로젝트에 들어가므로
적어 둡니다(`assets::{store, policy, path, media_type}`, `config/asset-import.yaml`).

| 한도 | 값 |
|---|---|
| 단일 파일 최대 크기 `max_file_size_bytes` | 536,870,912 byte(512 MiB, 잠정값). 같은 크기까지 허용 |
| 읽기 buffer `STREAM_BUFFER_SIZE` | 65,536 byte. 파일 전체를 메모리에 올리지 않음 |
| media type의 type·subtype 길이 `MAX_MEDIA_TYPE_PART_LEN` | 각 127자 |
| 저장 확장자 `MAX_EXTENSION_LEN` | 1~16자 `[a-z0-9]`, 위반이면 `bin` |
| 모르는 media type | `unknown_media_type: store_as_binary`(`application/octet-stream`, `bin`) |
| 두 번 읽은 hash·크기 불일치(import 중 원본 변경) | `ImportError::SourceChanged`, 임시 파일 삭제 |

## 9. fuzz corpus 연결

자동으로 실행하는 fuzz harness는 없습니다. 파일 형식에 해당하는 seed 입력은 [`conformance/`](conformance/)에 있고,
`cargo xtask conformance`가 입력마다 기대 결과를 검사합니다. 아래 표는 각 입력이 확인하는 명세를 정리합니다.

### 9.1 chunk·canonical decoder harness (XVI.6.2)

입력은 `docs/spec/conformance/binary/`에 있습니다.

| 파일 | target | 기대 | 명세 |
|---|---|---|---|
| `chunk_golden_test.hex` | chunk_file | ok | 형식 §6.1 golden header |
| `chunk_view_tree.hex` | chunk_file | ok | 형식 §6, §9.1 |
| `envelope_bad_version.hex` | envelope | err | 형식 §6.1, 이 문서 §3.2 |
| `envelope_hash_multibyte_3byte.hex` | envelope | err | 이 문서 §5.2(ADR-0015 회귀) |
| `envelope_uppercase_hash.hex` | envelope | err | 형식 §4 |
| `manifest_minimal.hex` | manifest | ok | 형식 §10.1 |
| `manifest_misordered_pointers.hex` | manifest | err | 형식 §10.2, 이 문서 §5.4 |
| `pointer_hash_multibyte_4byte.hex` | pointer | err | 이 문서 §5.2(ADR-0015 회귀) |
| `text_current_pointer.hex` | text | ok | 형식 §11 |
| `text_hash_multibyte_2byte.hex` | text | err | 이 문서 §5.2, §5.5(ADR-0015 회귀) |
| `view_tree_duplicate_root.hex` | view_tree | err | 형식 §9.1 |
| `view_tree_minimal.hex` | view_tree | ok | 형식 §9.1 |

### 9.2 제한 YAML harness (XVI.6.1)

입력은 `docs/spec/conformance/yaml/`에 있습니다. 깊은 중첩과 최상위 중복 키의 거부는 `crates/project/src/yaml/loader.rs`의
`deep_block_nesting_is_rejected_without_stack_overflow`와 `rejects_top_level_duplicate_key`도 검사합니다.

| 파일 | 내용 | 명세 |
|---|---|---|
| `bom_tabs.yaml` | 선행 BOM, TAB, 깊은 들여쓰기 | 형식 §14.1, 이 문서 §4 문자 집합 |
| `duplicate_keys.yaml` | block·중첩·flow·인용 키 중복 | 형식 §14.2 `duplicate-key` |
| `forbidden_anchor_alias.yaml` | anchor, alias, 없는 alias | 형식 §14.2 `anchor`·`alias` |
| `forbidden_merge_key.yaml` | block·flow `<<` 키, 값·항목 `<<` | 형식 §14.2 `merge-key` |
| `forbidden_tags.yaml` | core schema·verbatim·custom tag | 형식 §14.2 `custom-tag` |
| `lock_multi_version.yaml` | 같은 라이브러리 두 버전 lock(6필드 이전 형식. loader는 받고 스키마 단계는 `MissingField`) | 형식 §14.6 |
| `manifest_full.yaml` | 모든 선택 필드가 있는 매니페스트(`library_id` 없는 이전 의존성 형식. loader는 받고 스키마 단계는 `MissingField`) | 형식 §14.5 |
| `manifest_yaml11_confusables.yaml` | `yes`, `on`, `010`, 날짜 값 | 형식 §14.3 |
| `multiple_documents.yaml` | `---`, `...` 뒤 document | 형식 §14.2 `multiple-documents` |
| `non_scalar_keys.yaml` | 시퀀스·매핑 explicit key | 형식 §14.2 `non-scalar-key` |
| `scalar_styles_directives.yaml` | `%YAML`·`%TAG`, null 표기, 인용·literal·folded 스칼라, escape | 형식 §14.2, §14.3 |
| `yaml11_scalars.yaml` | YAML 1.1 불리언·진법·부호·`_`·`.inf`·`.nan`·timestamp | 형식 §14.3 |

### 9.3 fuzz 대상이 아닌 parser

지금은 어떤 parser에도 자동으로 실행하는 fuzz target이 없습니다. 문서 loader·validator(`document_io::load`,
`document::record_codec`, `document::validate`), 표현식, Semantic Diff와 Merge, 복구 스냅샷 decoder, AssetRecord decoder의
입력은 이 절의 표에도 없습니다. command 순서는 `crates/commands/src/sequence_fuzz.rs`의
`smoke_command_sequence_fuzz_is_crash_free`가 고정 seed로 짧게 실행합니다.

## 10. 알려진 위험과 차이

| ID | 내용 | 위치 | 상태 |
|---|---|---|---|
| R1 | GC sweep이 symlink 디렉터리를 따라가 프로젝트 밖의 content-addressed 이름 파일을 지울 수 있고, 자기 참조 symlink 둘이면 끝나지 않음 | `storage::gc::sweep` | 해결: sweep은 고정 구조만 보고 symlink를 따라가지도 지우지도 않으며, cache 폴더·shard가 symlink면 아무것도 지우지 않음(§6, 보안 감사 STOR-2·3) |
| R2 | chunk·manifest·current pointer·`stellar.yaml` 읽기에 파일 크기 상한이 없음(전체를 읽은 뒤 검증) | `storage::chunk::store`, `storage::generation::{loader, current}`, `project::probe` | 해결: 256 MiB·64 MiB·72 byte·1 MiB를 넘으면 읽지 않음(§3.4, 보안 감사 STOR-1) |
| R3 | 열기 경로가 모르는 required chunk kind와 manifest `schema_version`으로 거부하지 않음 | `storage::generation::{loader, lazy}`, `project::migration` | 일부 해결: manifest `schema_version`은 제품 열기 판정이 제품 schema보다 새 세대를 거부함(호환성 문서 §4.2). 모르는 required chunk kind는 여전히 거부하지 않음(호환성 문서 §4.3) |
| R4 | 선행 BOM이 첫 키에 붙어 `stellar.yaml`이 `UnknownKey`로 거부됨(조용한 오독은 아님) | `project::yaml::loader` | 해결: 맨 앞 BOM 하나를 인코딩 표시로 건너뜀(ADR-0149 결정 1, 형식 명세 §14.1) |
| R5 | `stellar.lock.yaml`의 `exact_commit`·`content_hash` 값 형식과 최상위 버전을 검사하지 않음 | `project::lock` | 해결: lock 검증이 `dependencies::lock` 모델로 통합되어 commit 길이·hex, `sha256:` hash 형식, `schema_version` = 1을 검사함(ADR-0021, 형식 명세 §14.6) |
| R6 | `StableId`의 version·variant bit를 검사하지 않음 | `core-types::ids` | 동작 기록(형식 §5.1) |
| R7 | fallback scanner 후보 수 상한 없음 | `storage::generation::scanner` | 미해결(§3.4) |
| R8 | 강제 종료로 남은 임시 파일을 정리하지 않음 | `storage::atomic_file`, `storage::gc::sweep` | 미해결 |

남은 R3(required kind)·R7·R8의 수정은 보호 경로(`crates/storage/`) 또는 해당 crate의 코드 변경이며, 이 문서
작업의 범위 밖입니다.
