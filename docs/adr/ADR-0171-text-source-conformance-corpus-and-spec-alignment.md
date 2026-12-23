# ADR-0171: 적합성 corpus의 텍스트 원본 대상과 저장 형식 명세 정합

## Status

Accepted (2026-12-01). ADR-0144 결정 1·2·3(conformance runner 경계, 기대 결과 schema, 오류 이름)을 넓히고 ADR-0144에 개정
절을 더합니다. ADR-0077 결정 2의 "registry 이름이 바뀌면 파일 키도 바뀜(V.10.7 전)"이 전환 뒤 어떻게 되는지 정하고 ADR-0077에
개정 절을 더합니다. 제품 코드(`crates/`)는 바꾸지 않습니다.

## Context

- 기본 저장 전환(V.10.7, ADR-0088)과 cache 이동(ADR-0122) 뒤 프로젝트의 Git 원본은 텍스트 원본(`design/**/*.stellar.yaml`,
  ADR-0077 v4)이고 chunk generation은 `.stellar/cache/chunks/`의 로컬 cache입니다. 그런데 공개 적합성 corpus(XXVIII.2.1·2.2,
  ADR-0144)의 대상 13종은 모두 chunk binary와 `stellar.yaml`·lock YAML이었습니다(`tools/xtask/src/conformance/corpus.rs`의
  `Target::ALL`, `docs/spec/conformance/yaml/`에 `.stellar.yaml` 입력 없음). 외부 구현이나 이후 codec 변경이 원본을 같게 읽고
  거부하는지 확인할 장치가 단위 시험(`source_v4` tests·freeze_tests) 밖에는 없었습니다.
- 텍스트 원본은 파일 하나가 아니라 폴더입니다. 참조하지 않은 파일, 두 번 참조, 모르는 경로, symlink, AppleDouble 파일,
  `style-defaults/` 제외, 파일 수·크기 한도(ADR-0148)는 모두 폴더 단위 규칙이라 파일 하나를 넘기는 기존 runner 경계
  (`Implementation::run(target, bytes)`)로는 표현할 수 없었습니다.
- 크기 한도 입력(파일 하나 1 MiB 초과, 전체 512 MiB, 컴포넌트 몫 64 MiB)과 symlink는 저장소에 그대로 둘 수 없습니다. 파일 수 한도
  (32,768개, 컴포넌트 몫 4,096개)는 실행마다 32,769개 또는 4,097개 파일을 만들어야 합니다(이 기계에서 32,769개 생성·삭제에 약
  7초, load average 60. 4,097개는 결정 3).
- 저장 형식 명세 다섯 개가 구현과 달랐습니다(앞 점검 S14·I10): 형식 명세 §2·§6.2·§10.3·§11과 보안 표가 cache를
  `design/current`·`generations`·`objects`로 적고, §16.1·호환성 §2가 `LATEST_SCHEMA = 2`를 말했으나 코드는
  `PRODUCT_SCHEMA_VERSION = 1`에 빈 제품 step 표였고, 텍스트 원본 명세는 `interfaces/`·Context·추가 root 문서·`style-defaults/`
  제외를 적지 않고 modifier 예를 `order`, "빠진 키는 거부"로 적었고(ADR-0086 결정 6과 다름), 의미 명세 §2.8은 컴포넌트·token·
  asset·Variant override를 "저장되지 않음"으로 적었습니다.
- 텍스트 원본의 파일 키는 registry 이름이라(ADR-0077 결정 2) registry가 이름을 바꾸면 명세와 파일이 조용히 어긋납니다. ADR-0077
  결정 2는 그 연동을 "공개 포맷 동결(V.10.7 전환) 전"으로 한정했지만, 전환 뒤 규칙은 적지 않았습니다.

## Decision

### 1. corpus에 Git 원본인 `text-source` 대상을 더한다

- 입력은 `design` 폴더 하나를 담은 디렉터리(`docs/spec/conformance/text-source/<이름>/`)입니다. 기대 결과는 `ok` 또는
  `error:<이름>`이고, 받아들임 항목은 `canonical`이 필수입니다.
- 공식 판정은 `stellar text-source check-project`와 같은 함수입니다: `session::read_source_dir`(목록·크기 한도,
  `style-defaults/`·AppleDouble 제외) → `session::decode_source_with_extras`(첫 문서·프로젝트 의미와 추가 root 문서). 받아들였으면
  읽은 의미를 `source_v4::project::encode` ∪ `source_v4::documents::encode`로 다시 써서 읽은 원본 파일 집합과 경로·bytes가 모두
  같으면 canonical입니다. 별도 parser를 두지 않습니다(ADR-0144 결정 1).
- 프로젝트 열기(`session::read_source`)는 같은 두 함수를 쓰되, 그 앞에 `document.stellar.yaml`이 없을 때의 판정(ADR-0152
  결정 4)을 하나 더 합니다. 문서 파일 없이 다른 문서 원본 파일이 있으면 위치 없는 `invalid-source`이고(메시지에 남은 파일 이름),
  컴포넌트·token 원본만 있으면 원본 없는 프로젝트입니다. corpus는 넘겨받은 폴더를 원본으로 읽는 `check-project` 경로를 고정하므로
  두 경우 모두 `invalid-source@document.stellar.yaml`입니다. 텍스트 원본 명세의 읽기 오류 표가 두 경로를 따로 적습니다. 열기
  진단의 위치를 `check-project`와 맞추는 것은 제품 코드 변경이라 이 결정 밖입니다.
- 항목은 바탕 원본 셋(모든 node 종류의 View 하나, 컴포넌트·interface·token을 가진 작은 문서, 모든 파일 종류를 담은 `full`)을 공식
  encoder로 쓰고 그 변형으로 만듭니다. 처음 48개: 받아들임 10(canonical 4: 바탕 둘, `style-defaults/` 제외, AppleDouble 건너뜀. 비canonical 6:
  손으로 나눈 묶음, Frame 초기값 생략, 키 순서, 주석·따옴표, BOM, schema 4 hex 표기)과 거부 38(모르는 키·값·버전, 비정규 수·색, 테두리, 빠진 키, modifier 순서, 중복 키,
  병합 충돌 표시, UTF-8, 모르는 경로, 이름만 `._`인 보통 파일, 문서 파일 없음, symlink, 크기 한도 셋, `$ref` 규칙 넷, 빈 묶음, interface 넷, token schema
  둘, 추가 문서 폴더 없음)입니다. `full`의 interface·token·추가 문서 목록 파일은 단위 시험 golden과 같은 bytes이고 xtask 시험이
  대조합니다(golden을 다시 쓰면 corpus도 갱신해야 함).
- 기대 결과는 명세의 "읽기 오류와 위치" 표에서 정해 적은 뒤 공식 구현으로 확인했습니다(README §7). 확인 중 명세 표가 덜 적었던
  자리(`$ref` 항목 오류는 그 항목의 `-`, 묶음·하위 파일 규칙은 그 파일의 키, View 파일의 모르는 최상위 키는 그 키)는 구현 동작을
  명세에 적었습니다.

### 2. 디렉터리 입력 규약

- runner 경계는 `Implementation::run(target, Input)`이고 `Input`은 `Bytes(&[u8])` 또는 `Directory(&Path)`입니다. 파일 대상은
  지금과 같습니다.
- runner는 디렉터리 입력을 임시 폴더(`<임시>/design`)로 복사하고 `generate` 지시(결정 3)를 적용한 뒤 그 경로를 넘기고, 판정이
  끝나면 지웁니다. 구현이 입력을 바꿔도 corpus는 그대로입니다.
- 외부 실행 파일 규약은 `<실행 파일> <target> <입력 경로>` 그대로이고, `text-source`의 입력 경로는 그 임시 `design` 폴더입니다.
  출력 규약(`ok`·`canonical:`·`error:`)은 같습니다.
- 디렉터리 항목의 `sha256`은 디렉터리 digest입니다: 아래 모든 일반 파일을 상대 경로(`/` 구분) byte 순으로 놓고
  `<파일 SHA-256 hex>  <경로>\n` 줄을 이은 텍스트의 content hash(`sha256sum` 출력과 같은 줄 모양). 일반 파일·폴더가 아닌 항목은
  corpus 오류입니다. `text-source/` 바로 아래 항목은 모두 어떤 항목의 디렉터리여야 합니다.
- 디렉터리 입력은 `origin: generated`만 받습니다(복사 원본 비교는 파일 하나 단위라 의미가 없음).

### 3. 저장소에 둘 수 없는 입력은 `generate` 지시로 만든다

- 항목 키 `generate`(디렉터리 대상만, 비어 있지 않은 목록, 적힌 순서로 적용). 지시가 만드는 경로는 사본에 아직 없어야 하고 이미
  있는 상위 경로가 symlink이면 안 됩니다(Security):
  - `zeros <폴더> <개수> <bytes>`: `<폴더>/z00000.stellar.yaml`부터 번호 다섯 자리 파일 `<개수>`개(1\~4,096), 내용은 0x00
    `<bytes>`개(16 MiB 이하). runner는 sparse 파일(`set_len`)로 만듭니다.
  - `symlink <경로> <대상>`: 대상 문자 그대로의 symlink. symlink를 만들 수 없는 플랫폼에서는 그 항목이 판정 실패입니다.
  - `bytes <경로> <hex>`: 소문자 16진수로 적은 bytes(1\~4,096 bytes) 파일 하나. 이름이 `._`로 시작하는 입력(AppleDouble 머리
    파일, 이름만 `._`인 보통 파일)에 씁니다. macOS의 `tar`(bsdtar)는 그 이름을 옆 파일의 메타데이터로 다뤄, 저장소에 그대로 두면
    `git archive`를 풀 때 그 파일을 옆 `view.stellar.yaml`의 메타데이터로 복원하려다 오류를 냅니다(이 작업에서
    `git archive HEAD | tar -x`로 재현). 그렇게 풀린 입력은 corpus와 같다고 기대할 수 없습니다. corpus
    디렉터리에는 `._` 이름 파일을 두지 않고 xtask 시험이 확인합니다.
- 크기 한도 셋(파일 하나 `zeros style-defaults 1 1048577`, 전체 `zeros style-defaults 512 1048576`, 컴포넌트 몫 `zeros components 65
  1048576`)과 symlink는 corpus 항목입니다. 크기 한도 filler를 `style-defaults/`에 두는 이유: 원본 집합에서 빠지는 폴더라 한도를
  검사하지 않는 구현은 그 입력을 받아들이고, 그래서 항목이 한도 검사 유무를 가려냅니다.
- 파일 수 한도 둘은 corpus에 넣지 않고 manifest `related_fixtures`의 `crates/project/tests/text_project_layout.rs`가 공식 구현을
  고정합니다. 외부 구현은 이 두 한도를 corpus로 판정받지 못합니다.
  - 전체 한도(32,768개)는 실행마다 32,769개 파일을 만들어야 합니다(Context의 약 7초).
  - 컴포넌트 몫 한도(4,096개)는 `zeros components 4097 0` 항목 하나로 만들 수 있습니다. 반박 검토 뒤 `zeros` 개수 상한을 잠시
    8,192로 올려 그 항목을 더해 보았고, 공식 구현은 명세 표대로 `file-too-large@components/z04096.stellar.yaml`로 거부했습니다.
    그러나 그 항목 하나만 담은 corpus가 0.49\~0.59 s(대부분 파일 생성·삭제의 sys 시간, load average 28)였고, corpus 전체 한 번이
    0.36\~0.97 s에서 1.43\~2.52 s로 늘었습니다(dev profile 같은 바이너리로 항목 없는 corpus와 번갈아 6번, load average 23\~28).
    xtask 시험은 corpus 전체를 13번 돌므로(공식 판정·bless·고장 난 구현 셋·관대한 이름·외부 실행 파일·시간 초과) 그 몫이 시험마다
    더해집니다. 그래서 항목과 상한 변경을 되돌렸습니다. 실행 비용이 작은 방법(예: 느린 항목만 따로 도는 선택 묶음)이 생기면 다시
    봅니다.

### 4. `text-source` 오류 이름은 진단 code와 위치다

- 이름은 `<진단 code>@<경로>[:<줄>[:<열>]]`이고, 위치가 없으면 code만입니다. code와 위치는 열기·외부 변경의 진단
  (`external_change::source::diagnose`, `SourceDiagnostic`)과 같아 명세의 읽기 오류 표가 정한 값입니다.
- ADR-0144 결정 3의 `Debug` 규칙을 쓰지 않는 이유: 텍스트 원본 오류의 `Debug`는 한국어 메시지 문자열을 담아 문장을 고칠 때마다
  이름이 바뀝니다. code·위치는 명세가 정한 공개 진단(ADR-0149 결정 5)이라 corpus가 고정할 가치가 있습니다.
- 외부 구현은 지금처럼 이름을 보지 않고 받아들임·거부와 canonical만 판정합니다.

### 5. 텍스트 원본 명세의 키 표를 registry·writer와 대조한다

- `text-source-v4.md`에 "키 표"(payload 종류별·modifier 종류별 registry 키와 codec 키, 줄 순서)를 둡니다. 시험
  `crates/project/tests/text_source_spec_keys.rs`가 그 표를 (1) 공개 registry(`frame_metadata`·`payload_metadata`·`modifier_metadata`,
  테두리 longhand 표)에서 뽑은 이름·순서, (2) 모든 node 종류와 modifier 종류를 담은 문서를 writer로 쓴 View 파일의 키와 비교합니다.
- 기본 저장 전환(V.10.7, ADR-0088) 뒤에는 ADR-0077 결정 2의 "같은 번호를 재정의하지 않음"이 그대로 적용됩니다. registry 이름을
  바꾸어 파일 키가 바뀌는 변경은 텍스트 원본 schema 변경입니다: 새 schema 번호로 쓰고, 옛 번호 파일의 키도 계속 읽습니다(옛
  형식은 읽고 새 형식으로 씀). 위 시험이 registry 이름 변경을 잡아 이 결정을 요구합니다.

### 6. manifest 형식 2

- `text-source` 대상, `generate` 키, 디렉터리 digest가 생겨 manifest `schema_version`을 `"2"`로 씁니다. runner는 `"1"`도 읽고,
  `"1"`은 디렉터리 대상과 `generate`를 담을 수 없습니다. `--schema`의 JSON Schema id는 `stellar.conformance-expected-result.v2`입니다.
  `--bless`는 `schema_version`을 바꾸지 않습니다.
- `baseline_commit`은 제품 reader·writer 기준 `58976e0`입니다(이 작업은 제품 코드를 바꾸지 않음).

### 7. 명세는 지금 구현에 맞춘다(코드 변경 없음)

- 형식 명세: §2를 Git 원본(`stellar.yaml`·lock·`design/**/*.stellar.yaml`·`assets/`)과 로컬 상태(`.stellar/cache/chunks/…`, stamp,
  저장 기록, `.stellar/journal/`)로 나누고 옛 배치와 새 프로젝트 첫 저장을 적습니다. §6.2·§10.3·§11·§12의 경로를 cache 경로로,
  §13.1·§16을 `PRODUCT_SCHEMA_VERSION = 1`·빈 제품 step 표·제품 열기 판정으로 고칩니다. 부록 B에 `target_profiles` 형식 차이
  행을 더합니다(기술 기준 문서는 고치지 않음).
- 호환성 명세: storage schema 축을 제품 schema로 고치고 텍스트 원본 schema·형식 이름·corpus manifest 축을 더합니다. §4.2·§9를 열기
  판정(`decide`)과 `stellar migrate`에 맞춥니다.
- 보안 명세: 위협 표·고정 크기를 cache 경로와 텍스트 원본으로, §3.4·R2를 읽기 상한(chunk 256 MiB, manifest 64 MiB, current 72 byte,
  `stellar.yaml` 1 MiB)으로, R1·§6을 지금 GC·symlink 규칙으로, R3를 일부 해결로 고칩니다.
- 텍스트 원본 명세: 배치에 `interfaces/`·`context.stellar.yaml`·`documents.stellar.yaml`·`documents/`·`style-defaults/` 제외를
  더하고, 생략 규칙(ADR-0086 결정 6), `modifier-order`, root 문서(ADR-0131 결정 3), `export-project` 문장, registry 이름 규칙
  (결정 5), block scalar 안 `#` 줄 규칙을 고칩니다. block scalar 규칙은 제한 loader 동작(내용 들여쓰기보다 덜 들여쓴 `#` 줄은
  주석)으로 적고, `source_v4::span`이 아직 그 줄을 끝 줄에 넣는 차이는 "현재 구현"으로 적습니다(고치는 것은 span 코드 쪽).
- 의미 명세 §2.8: 문서 레코드 밖 의미 객체마다 Git 원본 자리와 cache 자리를 적습니다.
- 다른 작업이 병렬로 바꿀 수 있는 형식(컴포넌트 정의 binding·override 리터럴·library Context, 원본 묶음 분할 규칙, web 내보내기
  범위)은 지금 구현으로 적고, 그 변경의 반영은 통합 때 확인합니다.

## Alternatives

| 대안 | 판단 |
|---|---|
| 텍스트 원본 입력을 파일 묶음(경로 → bytes 목록 파일 하나)으로 둠 | runner 경계를 그대로 쓸 수 있지만 symlink·AppleDouble·파일 metadata 크기·목록 순서 같은 폴더 규칙을 표현할 수 없고, 외부 구현이 실제 폴더 읽기와 다른 경로를 시험하게 됩니다. 미선택 |
| symlink를 Git에 symlink로 commit | checkout 설정·압축 내보내기에서 일반 파일로 바뀌면 항목 뜻이 조용히 달라집니다. 지시로 임시 사본에 만들고 실패하면 판정 실패로 드러냅니다. 미선택 |
| 파일 수 한도까지 `generate`로 만듦 | 32,769개 생성·삭제가 실행마다 수 초(부하에 따라 더)이고 xtask 시험이 corpus를 13번 돕니다. 단위 시험이 이미 같은 한도를 고정합니다. 미선택 |
| 컴포넌트 몫 파일 수 한도(4,097개)만 `generate`로 만듦 | 만들 수 있고 공식 구현 결과도 명세와 같았지만, 항목 하나가 corpus 한 번을 1초 넘게 늘렸습니다(결정 3의 측정). 미선택 |
| 크기 한도 filler를 실제 내용(주석 줄)으로 씀 | 512 MiB를 실행마다 실제로 씁니다. 한도는 내용을 읽기 전에 판정하므로 sparse 0x00으로 충분합니다. 미선택 |
| `text-source` 오류 이름도 `Debug` 규칙(ADR-0144 결정 3) | 한국어 메시지가 이름에 들어가 문장 수정이 corpus 갱신이 됩니다. 미선택 |
| manifest `schema_version`을 1로 두고 대상만 더함 | `file`·`sha256`의 뜻이 대상에 따라 달라지는데 형식 번호가 같으면 형식 1만 아는 runner가 구분할 길이 없습니다. 미선택 |
| 명세 키 표 대신 registry를 명세에 자동 생성 | 명세는 수동 관리 원본입니다(AGENTS.md). 표를 손으로 두고 시험이 대조합니다. 미선택 |

## Consequences

- 장점: 외부 구현과 이후 codec 변경이 Git 원본을 같게 읽고 거부하는지, 다시 쓴 bytes가 같은지를 공개 corpus로 확인합니다. 읽기
  오류의 code·위치(ADR-0149 결정 5)도 공식 구현 기준으로 고정됩니다. 명세 키 표가 registry와 어긋나면 시험이 실패합니다.
- 단점: corpus가 디렉터리 48개(파일 186개, 245,276 bytes)만큼 커지고, 텍스트 원본 오류 위치를 바꾸는 codec 변경은 corpus 갱신(`--bless` 뒤 리뷰)을
  요구합니다. 파일 수 한도는 corpus 밖(단위 시험)에 남습니다. 명세 다섯 개는 다른 작업의 병렬 형식 변경을 아직 담지 않습니다.

## Compatibility

- 파일 포맷: 제품 파일 형식은 바뀌지 않습니다. corpus manifest 형식이 2가 되고 runner는 1·2를 읽습니다.
- 공개 API: xtask 내부 경계 `Implementation::run`의 입력 타입이 `Input`으로 바뀝니다(저장소 안 구현만 있음). 외부 실행 파일
  규약은 파일 대상에서 같고, `text-source` 대상의 입력 경로가 폴더입니다. FFI·보호 경로 변경 없음.

## Performance

- 제품 경로 변경이 없어 성능 계약(기술 아키텍처 §6) 영향은 없습니다.
- runner 자체는 같은 xtask 바이너리로 시작점 `58976e0`의 corpus(72 항목, manifest 형식 1)와 이 작업의 corpus(120 항목)를
  번갈아 돌려 쟀습니다. 시간은 이 기계의 부하에 따라 크게 흔들려 범위와 load average를 함께 적습니다.

  | 측정 | load average | 72 항목 | 120 항목 |
  |---|---|---|---|
  | dev profile(`cargo xtask`가 쓰는 profile), 번갈아 5번(처음 구현) | 34\~37 | 0.03\~0.04 s(첫 실행 0.55 s) | 0.29\~0.33 s(첫 실행 0.96 s) |
  | dev profile, 번갈아 6번(보완) | 17\~28 | 0.04\~0.22 s | 0.36\~0.97 s |
  | dev profile, 번갈아 6번(보완) | 30\~32 | 0.03\~0.61 s(첫 실행이 0.61 s, 나머지 0.03\~0.07 s) | 0.32\~0.73 s |
  | release profile, 번갈아 6번(보완) | 30\~32 | 0.02\~0.03 s | 0.21\~0.66 s |
  | dev profile, 반박 검토의 측정 | 37에서 12로 내려가는 중 | 0.02\~0.07 s | 0.27\~1.30 s(큰 생성 두 항목을 빼면 0.21\~0.22 s) |

  그래서 corpus 한 번은 대개 1초 미만이지만 부하가 크면 1초를 넘습니다. 반박 검토 측정에서 큰 생성 두 항목(전체 512개·컴포넌트
  65개 sparse 파일)을 빼면 0.21\~0.22 s여서, 부하가 클 때 늘어나는 몫은 주로 그 파일의 생성·삭제입니다. sparse filler 덕에 크기
  한도 항목이 큰 디스크 쓰기를 하지는 않습니다. `cargo test -p xtask --lib conformance`(dev, 번갈아 3번, load average 33)는 20 시험
  1.02\~1.06 s에서 29 시험 1.66\~1.89 s였습니다(처음 구현. 보완 뒤 conformance 시험은 31개).

## Security

- `generate`의 경로는 입력 기준 상대 경로만 받고(`..`·절대 경로 거부, manifest 검사), runner가 만든 임시 폴더 안에만 만듭니다.
  symlink 대상은 문자 그대로 기록할 뿐 runner가 따라가지 않습니다. 지시가 만드는 경로는 아직 없어야 하고, 이미 있는 상위 경로
  구성 요소가 symlink이면 그 지시는 입력 준비 오류입니다. 그래서 앞 지시가 만든 symlink(대상은 임의 경로일 수 있음)를 따라 임시
  폴더 밖에 쓰거나, 복사한 입력·앞 지시의 결과를 덮지 않습니다. 새 파일은 없는 경로에만 만들어(`create_new`) 그 사이 생긴
  symlink도 따르지 않습니다. 반박 검토가 `symlink out <밖 폴더>` 뒤 `bytes out/x 41`로 임시 폴더 밖에 파일이 생기는 것을
  재현했고, 이 규칙과 시험(`generate_directives_never_write_through_symlinks`)으로 막았습니다. `--manifest`로 저장소 밖 corpus를
  돌릴 때도 같습니다.
- 개수·크기에 상한(4,096개, 16 MiB)이 있어 manifest가 임시 폴더를 무제한으로 채우지 못합니다.
- 공식 구현은 제품 reader를 그대로 부르므로 그 reader의 한도(ADR-0148)와 symlink 거부가 그대로 적용됩니다.

## Migration

- corpus 형식 1 manifest를 쓰는 다른 도구는 그대로 동작합니다(runner가 형식 1을 읽음). 새 항목을 더할 때는 형식 2 규칙을
  따릅니다.
- 이후 registry 이름 변경은 결정 5에 따라 텍스트 원본 schema 변경으로 다룹니다.

## 개정(2026-12-01, 통합: 컴포넌트 정의 Binding·override 리터럴·library Context 반영)

결정의 마지막 항목("다른 작업이 병렬로 바꿀 수 있는 형식은 통합 때 확인")에 따라
[ADR-0165](ADR-0165-component-definition-bindings-library-context-and-override-literals.md)의 형식 변경을 명세와 corpus에 반영합니다.

1. **명세.** 텍스트 원본 명세의 node 키 표에서 `bindings`를 "문서 node와 컴포넌트 정의 node"로 고칩니다(`layout`·`guides`·
   `modifiers`는 문서 node만 그대로). 컴포넌트 인스턴스 절의 "목록 밖 값 타입은 쓰지 않습니다"를 `literal` 규칙으로 바꾸고,
   컴포넌트 원본 절에 정의 node 키(`DEFINITION_NODE_KEYS`)와 owner 규칙을, Binding 절에 정의 node를, 읽기 오류 표에 컴포넌트
   정의 파일 행(난 자리의 허용 키로 위치 찾기)을 더합니다. 호환성 명세에 두 선택 키와 component library bytes 확장 절 tag
   `0x01` 행을, 의미 명세 §2.8에 정의 node Binding의 원본·cache 자리와 library Context export를 적습니다.
2. **corpus.** `text-source` 항목 다섯 개를 더합니다(120 → 125). 받아들임 둘(canonical): `text-source-definition-binding`
   (interface 파일이 있는 컴포넌트의 정의 node Binding), `text-source-override-literal`(그림자 값 override의 `literal`). 거부
   셋: `text-source-definition-binding-node-owner`(owner가 node, 파일만), `text-source-component-unknown-top-key`(최상위
   `name`이 `component.name`과 같은 이름이어도 그 줄·열), `text-source-override-literal-representable`(불리언 값의 `literal`,
   그 node 항목의 `-`). 기대 결과는 명세 절에서 정해 적은 뒤 `cargo xtask conformance`로 확인했습니다(125/125, corpus 오류 0).
   `baseline_commit`은 그대로 `58976e0`입니다. 기존 120 항목의 기대 결과가 바뀌지 않았기 때문입니다.
3. **library Context는 corpus 대상이 아닙니다.** export index는 저장 형식이 아니라 library 원본에서 다시 만드는 메모리 값이고,
   `text-source` 대상은 `design` 폴더의 받아들임·거부와 canonical 쓰기만 판정합니다. library Context 파일 형식은 바뀌지 않았고,
   export 내용은 단위 시험 `component_context_declarations_reach_the_export_index`가 고정합니다.

- 호환성: manifest 형식·runner·오류 이름 규칙은 그대로입니다. 외부 구현은 새 다섯 항목을 판정받습니다.
