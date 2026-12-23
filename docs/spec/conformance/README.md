# Stellar 파일 형식 golden corpus

- 문서 종류: conformance corpus 설명서. corpus 자체는 [`manifest.yaml`](manifest.yaml)과 `binary/`·`yaml/`
  아래 파일, `text-source/` 아래 디렉터리입니다.
- WBS: XXVIII.2.1
- 초기 기준 commit은 `24728e3`입니다. tag 7 ComponentInstance의 유효·오류 fixture는 현재 문서 codec으로 왕복·거부를 검사합니다.
  문서 정의 뒤 Text style 표 항목을 더한 기준은 `d966736`, DocumentManifest schema 2·3 payload 항목을 더하고 모든 항목의
  기대 결과를 다시 확인한 기준은 `ef0a622`, 제한 loader 오류 열을 1부터 세고 맨 앞 BOM을 건너뛰게 바꾼(ADR-0149 결정
  1·2) 기준은 `7b98892`, Git 원본인 텍스트 원본 대상(`text-source`)과 manifest 형식 2를 더하고 모든 항목의 기대 결과를 다시
  확인한 기준(제품 reader·writer)은 `58976e0`입니다(manifest `baseline_commit`, ADR-0171).
- 공개 상태: **공개 전**. 라이선스가 정해지지 않았습니다(§6).
- 관련 명세: [`../stellar-format.md`](../stellar-format.md)(형식 명세),
  [`../text-source-v4.md`](../text-source-v4.md)(텍스트 원본),
  [`../stellar-semantic-model.md`](../stellar-semantic-model.md)(의미 레코드 §2),
  [`../stellar-format-security.md`](../stellar-format-security.md)(malformed 입력 동작).

## 1. 목적과 범위

reader·writer 구현이 Stellar 프로젝트 파일 형식을 같은 방식으로 읽고 거부하는지 확인하기 위한 입력 모음입니다.
입력마다 대상 형식, 유효 여부, 기대 결과, canonical 여부, 근거 명세 절을 manifest에 적습니다.

포함하는 형식:

| 계층 | 대상(`target`) | Git 원본 여부 |
|---|---|---|
| 텍스트 원본(`design` 폴더 하나) | `text-source` | Git 원본(ADR-0088) |
| YAML | `restricted-yaml`, `stellar-yaml`, `stellar-lock-yaml` | Git 원본(프로젝트 매니페스트) |
| 저장 형식 binary | `chunk-file`, `envelope`, `pointer`, `manifest`, `view-tree`, `current-pointer` | 로컬 cache 형식(`.stellar/cache/chunks/`, ADR-0122) |
| 문서 의미 레코드 binary | `document-definition`, `document-manifest`, `subtree`, `modifier-stack` | 로컬 cache 형식(chunk payload) |

프로젝트의 Git 원본은 텍스트 원본이고 chunk generation은 원본에서 다시 만들 수 있는 로컬 cache입니다(형식 명세 §2). binary
대상은 cache 형식을 고정하고, 외부 구현이 프로젝트를 같게 읽는지는 `text-source` 대상이 고정합니다.

포함하지 않는 것:

- Semantic Snapshot·diff·merge 교환 bytes(`SSNP`·`SDIF`·`SMIN`·`SMRS`). semantic conformance corpus
  (XXVIII.2.3) 범위입니다.
- conformance runner와 기대 결과 schema(XXVIII.2.2). 저장소 도구 `cargo xtask conformance`가 맡습니다(§7).
- node payload 종류별 내부 bytes만 다루는 입력(Frame·Shape·Path·Text·Image). subtree 입력 안에 Frame과
  Fragment payload가 들어 있습니다.
- 텍스트 원본의 파일 수 한도(전체 32,768개, 컴포넌트 몫 4,096개)를 넘는 입력. 실행마다 임시 폴더에 4,097\~32,769개 파일을
  만들어야 해서 넣지 않았고(컴포넌트 몫 항목 하나만으로 corpus 한 번이 1초 넘게 늘어남, ADR-0171 결정 3),
  `related_fixtures`의 `crates/project/tests/text_project_layout.rs`가 공식 구현을 고정합니다. 외부 구현은 이 두 한도를 corpus로
  판정받지 못합니다. 크기 한도(파일 하나 1 MiB,
  전체 512 MiB, 컴포넌트 몫 64 MiB)는 `generate` 지시(§3.3)로 corpus에 있습니다.
- 단일 View 원본(`stellar text-source export|check`)과 컴포넌트 원본만 읽는 경로(`stellar component-source`). 프로젝트 원본
  읽기(`text-source`)가 같은 파일 형식을 읽습니다.

## 2. 내용 정책

- 모든 입력은 **synthetic**입니다(`content: synthetic`). 실제 사용자 프로젝트·디자인 내용은 없습니다.
  식별자는 고정 seed로 만든 UUIDv7 형태 값, 이름은 `Doc`·`Page`·`Home`·`root`·`group`·`Demo`·
  `Fixture Project` 같은 예시 값, URL은 `example.com` 또는 `example` 경로입니다.
- 입력은 두 출처입니다.
  - `origin: copied`: 저장소의 기존 seed corpus·fixture를 **byte 그대로** 복사했습니다. `source`에 원본 경로가
    있고, 원본과 bytes가 같아야 합니다.
  - `origin: generated`: 이 작업에서 기준 commit의 공식 encoder로 만든 bytes이거나, 공식 encoder 출력의
    지정 위치를 바꾼 bytes입니다. 바꾼 내용은 `description`에 있습니다. 디렉터리 입력(`text-source`)은 모두 generated입니다.
    바탕은 공식 encoder로 쓴 세 원본(모든 node 종류의 View 하나, 컴포넌트·interface·token을 가진 작은 문서, 모든 파일 종류를
    담은 `full`)이고, `full`의 interface·token·추가 문서 목록 파일은 단위 시험 golden
    (`crates/project/src/document_io/source_v4/golden`)과 bytes가 같습니다(xtask 시험이 대조).
- 기존 seed 중 corpus에 넣지 않은 파일은 manifest `excluded`에 이유와 함께 있습니다. 저장소 storage seed의
  `stream_*.hex`는 fuzz harness 전용 op stream 입력이며 파일 형식이 아니므로 제외했습니다.

## 3. 파일 형식

### 3.1 binary 입력 (`binary/*.hex`)

- UTF-8 텍스트입니다. `#`로 시작하는 줄(앞 공백 허용)은 주석입니다.
- 나머지 줄의 공백을 모두 지운 문자를 16진수 두 자리씩 byte로 읽습니다. 대소문자는 소문자로 씁니다.
  자리 수는 짝수여야 합니다.
- 복사한 storage seed에는 저장소 fuzz harness용 주석 `# target:`·`# expect:`가 남아 있습니다. 이 corpus에서
  대상과 기대 결과의 기준은 manifest입니다(두 값은 서로 맞습니다. §7).

### 3.2 YAML 입력 (`yaml/*.yaml`)

- 파일 bytes 그대로가 입력입니다. 선행 BOM과 tab이 있는 입력도 의도한 것입니다.

### 3.3 디렉터리 입력 (`text-source/<이름>/`)

- 디렉터리 하나가 `design` 폴더 하나입니다. 아래 파일 bytes 그대로가 입력이고, 일반 파일과 폴더만 둡니다(symlink 없음).
  빈 폴더는 입력에 들어가지 않습니다.
- runner는 디렉터리를 임시 폴더(`<임시>/design`)로 복사하고, 항목의 `generate` 지시를 적용한 뒤 구현에 그 경로를 넘깁니다.
  판정이 끝나면 임시 폴더를 지웁니다. corpus 디렉터리는 바뀌지 않습니다.
- `generate` 지시(저장소에 그대로 둘 수 없는 입력). 적힌 순서로 적용합니다. 지시가 만드는 경로(`zeros`는 각 파일)는 사본에
  아직 없어야 하고, 이미 있는 상위 경로 구성 요소가 symlink이면 안 됩니다. 어기면 그 항목의 입력 준비 오류(판정 실패)이고, runner는
  임시 폴더 밖이나 symlink 너머에 쓰지 않습니다:
  - `zeros <폴더> <개수> <bytes>`: `<폴더>/z00000.stellar.yaml`부터 번호 다섯 자리 파일 `<개수>`개(1\~4,096). 내용은 0x00
    `<bytes>`개(16 MiB 이하)이고 runner는 sparse 파일로 만듭니다. 크기 한도 항목이 씁니다.
  - `symlink <경로> <대상>`: `<경로>`에 `<대상>`(문자 그대로)을 가리키는 symlink. symlink를 만들 수 없는 플랫폼에서는 그 항목이
    판정 실패입니다.
  - `bytes <경로> <hex>`: `<경로>`에 소문자 16진수로 적은 bytes(1\~4,096 bytes) 파일 하나. 이름이 `._`로 시작하는 입력은 macOS의
    압축·복사 도구가 옆 파일의 메타데이터(AppleDouble)로 다뤄 바뀌므로 corpus 디렉터리에 두지 않고 이 지시로 만듭니다.
- `text-source/merge-conflict/`의 입력은 Git 병합 충돌 표시를 일부러 담습니다. corpus 폴더(`docs/spec/conformance/`)의 `.gitattributes`가 그 경로의
  `conflict-marker-size`를 늘려 `git diff --check`가 남은 충돌로 보지 않게 합니다(입력 bytes는 그대로).
- `sha256`은 디렉터리 digest입니다: 아래 모든 일반 파일을 디렉터리 기준 상대 경로(`/` 구분)의 byte 순으로 놓고
  `<파일 SHA-256 소문자 hex 64자>  <경로>` 줄(공백 둘, LF로 끝남)을 이은 텍스트의 content hash. `generate`가 만드는 파일은
  들어가지 않습니다.

## 4. manifest 형식

`manifest.yaml`은 제한 YAML(형식 명세 §14)이며 Stellar canonical writer로 기록했습니다. 아래 규칙의 기준은
runner의 schema 검사이고, `cargo xtask conformance --schema`가 같은 규칙을 JSON Schema로 냅니다.

| 키 | 뜻 |
|---|---|
| `schema_version` | manifest 형식 버전. 쓰는 값은 `"2"`이고 runner는 `"1"`도 읽음. `"1"`은 `text-source` 항목과 `generate`를 담을 수 없음(ADR-0171) |
| `name` | corpus 이름 |
| `license.status`, `license.note` | 라이선스 상태(§6) |
| `content` | 입력 내용 종류. `synthetic` |
| `baseline_commit` | 기대 결과를 얻은 commit. 기대 결과를 갱신(§7)한 작업이 그 기준 구현의 commit으로 함께 고칩니다 |
| `entries[]` | 입력 항목(아래 표) |
| `excluded[]` | 넣지 않은 seed(`source`, `reason`) |
| `related_fixtures[]` | corpus 밖에서 같은 형식을 고정하는 fixture(`path`, `check`, `spec`) |

`entries[]` 항목:

| 키 | 필수 | 뜻 |
|---|---|---|
| `id` | 예 | 유일한 항목 이름 |
| `file` | 예 | `manifest.yaml` 기준 입력 경로(`text-source`는 디렉터리) |
| `target` | 예 | 대상 형식(§5) |
| `validity` | 예 | `valid` 또는 `invalid`. `expect`가 `ok`이면 `valid` |
| `expect` | 예 | `ok` 또는 `error:<오류>`(§5.2) |
| `canonical` | 대상에 따라 | `"true"`: 입력을 읽어 다시 쓰면 bytes가 같음, `"false"`: 읽을 수는 있지만 canonical 기록과 다름. `expect: ok`이고 대상에 writer가 있을 때만 있음 |
| `spec` | 예 | 근거 명세 절 |
| `description` | 예 | 입력 설명 |
| `origin` | 예 | `copied` 또는 `generated` |
| `source` | `copied`일 때 | 원본 경로(저장소 root 기준) |
| `sha256` | 예 | 입력 **파일** bytes의 content hash(`sha256:` + 소문자 hex 64자). 디렉터리 입력은 §3.3의 디렉터리 digest |
| `generate` | 아니오 | 디렉터리 입력의 임시 사본에 만들 항목(§3.3). 디렉터리 대상에만 쓰고, 쓰면 비어 있지 않은 목록 |

같은 파일이 다른 대상으로 두 번 나올 수 있습니다(예: 제한 loader 단계와 `stellar.yaml` 스키마 단계).

## 5. 대상과 판정

### 5.1 대상

| target | 입력 | 판정 절차 | canonical 판정 | 근거 |
|---|---|---|---|---|
| `chunk-file` | `.starchunk` 파일 전체 | header를 읽고, 요청 hash·기대 kind를 header 값으로 두어 형식 명세 §6.4 읽기 검증 | header 재인코딩 ‖ payload = 입력 | 형식 §6.1, §6.4 |
| `envelope` | header 하나(입력 전체) | 형식 §6.1 header decode. 끝에 bytes가 남으면 거부 | 재인코딩 = 입력 | 형식 §6.1 |
| `pointer` | chunk pointer 하나(입력 전체) | 형식 §8.1 decode. 끝에 bytes가 남으면 거부 | 재인코딩 = 입력 | 형식 §8.1 |
| `manifest` | `.starmanifest` 파일 전체 | 형식 §10.1·§10.2 decode와 구조 검증 | 재인코딩 = 입력 | 형식 §10 |
| `view-tree` | ViewTree payload | 형식 §9.1 | 재인코딩 = 입력 | 형식 §9.1 |
| `current-pointer` | `design/current` 파일 내용 | 형식 §11 reader 규칙 | hash 문자열 ‖ LF = 입력 | 형식 §11 |
| `document-definition` | `DocumentDefinition` bytes(문서 정의 ‖ 선택 Text style 표) | 의미 명세 §2.5, Text style 표 §2.5.1 | 재인코딩 = 입력 | 의미 §2.5 |
| `document-manifest` | DocumentManifest payload | 형식 §9.2 | 재인코딩 = 입력 | 형식 §9.2 |
| `subtree` | subtree payload | 의미 §2.4(node 레코드 §2.2, payload 분기 §2.3, stack §2.6) | 재인코딩 = 입력 | 의미 §2.4 |
| `modifier-stack` | `ModifierStack` bytes | 의미 §2.6 | 재인코딩 = 입력 | 의미 §2.6 |
| `restricted-yaml` | YAML 텍스트 | 제한 loader만(형식 §14.1\~§14.3) | 없음 | 형식 §14.1\~§14.3 |
| `stellar-yaml` | YAML 텍스트 | 제한 loader → `stellar.yaml` 스키마 | canonical writer 출력 = 입력 | 형식 §14.5 |
| `stellar-lock-yaml` | YAML 텍스트 | 제한 loader → `stellar.lock.yaml` 스키마 | canonical writer 출력 = 입력 | 형식 §14.6 |
| `text-source` | `design` 폴더 하나(§3.3) | `stellar text-source check-project`와 같은 원본 집합(`style-defaults/`·AppleDouble 파일 제외)과 검증: 원본 목록·크기 한도 → 파일마다 제한 loader → 첫 문서·프로젝트 의미(`source_v4::project::decode`)와 추가 root 문서(`source_v4::documents::decode`). 프로젝트 열기는 이 앞에 문서 파일이 없을 때의 판정(ADR-0152 결정 4)을 더 합니다(아래) | 읽은 의미를 다시 쓴 파일 집합(`source_v4::project::encode` ∪ `source_v4::documents::encode`)이 읽은 원본 파일 집합(`style-defaults/`·AppleDouble 파일 제외)과 경로·bytes까지 같음 | 텍스트 원본 명세 |

`text-source`는 넘겨받은 폴더를 원본으로 읽으므로 `document.stellar.yaml`이 없으면 컴포넌트·token 원본만 있는 폴더도
`invalid-source@document.stellar.yaml`로 거부합니다. 프로젝트 열기(앱 창·CLI·MCP)는 그런 폴더를 원본 없는 프로젝트로 보고,
문서 파일 없이 다른 문서 원본 파일이 있으면 위치 없는 `invalid-source`를 냅니다(텍스트 원본 명세 "읽기 오류와 위치" 표의
마지막 두 행, ADR-0171 결정 1).

문서 의미 레코드 대상(`document-definition`, `subtree` 등)은 decoder 단계만 봅니다. 문서 validator(의미
§2.7)는 실행하지 않습니다.

`document-manifest`는 payload만 판정합니다. 입력에 chunk pointer가 없으므로 pointer `schema_version`과 payload의
대응(형식 §9.2 schema 표와 읽기 검사)은 이 대상이 보지 않습니다. 항목 설명의 "pointer schema N에 해당하는 payload"는
그 payload를 쓰는 writer가 기록하는 schema입니다.

### 5.2 오류 표기

- binary 대상과 YAML 스키마 단계: 기준 구현의 오류 값에서 variant 이름을 바깥부터 `/`로 이은 문자열입니다.
  `reason`·`path` 문자열이 있으면 그 variant 뒤에 `[...]`로 붙입니다. 예:
  `Decode/TrailingBytes`, `Malformed[trailing bytes]`,
  `Manifest/MissingField[dependencies.design-system.library_id]`. 스키마 단계 접두어는 `stellar-yaml`이
  `Manifest`, `stellar-lock-yaml`이 `Lock`입니다. `chunk-file`에서 header를 읽지 못하면 `Envelope/...`입니다.
- `restricted-yaml`: `<loader 오류 코드>@<line>:<col>`. `stellar-yaml`·`stellar-lock-yaml`에서 loader 단계가
  실패하면 `loader:<코드>@<line>:<col>`입니다. line·col은 기준 구현 `LoaderError`의 값 그대로입니다
  (§8 관찰 참고).
- `text-source`: `<진단 code>@<경로>[:<줄>[:<열>]]`. code와 위치는 열기·외부 변경의 진단(`SourceDiagnostic`,
  `external_change::source::diagnose`)과 같고 텍스트 원본 명세 "읽기 오류와 위치" 표를 따릅니다. 경로는 `design/` 기준, 줄·열은
  1부터 셉니다. 위치가 없으면 code만입니다. 예: `unsupported-source@pages/page/view.stellar.yaml:18:7`(`text-source-unknown-node-key`),
  `file-too-large@style-defaults/z00000.stellar.yaml`.
- 다른 구현은 이 이름을 자기 오류 체계로 대응시켜야 합니다. 이름 자체는 형식 계약이 아닙니다. 형식 계약은
  "거부한다"와 근거 절의 거부 조건입니다.

## 6. 라이선스

**정하지 않았습니다.** 저장소에 라이선스 파일이 없고, corpus에 붙일 라이선스(예: 코드와 같은 라이선스,
public-domain 계열 등)를 고르는 것은 product owner 결정입니다. 결정 전에는 이 corpus를 외부에 공개하면 안
됩니다. 결정되면 manifest `license`를 갱신하고 같은 디렉터리에 라이선스 본문을 둡니다.

## 7. 검증

`cargo xtask conformance`(XXVIII.2.2, ADR-0144)가 다음을 검사합니다. 하나라도 어긋나면 종료 65입니다. 초기
corpus는 기준 commit `24728e3`에서 저장소 밖 검증 도구(path 의존 scratch crate)로 같은 항목을 확인했습니다.

1. manifest를 Stellar 제한 YAML loader로 읽을 수 있고 기대 결과 schema(§4)를 지킴.
2. 모든 항목을 기준 구현(저장소 제품 reader·writer)으로 실행해 `expect`·`canonical`이 같음. 기준 구현은 오류
   이름까지 같아야 합니다.
3. 모든 항목의 `sha256`이 파일 bytes(디렉터리 입력은 디렉터리 digest)와 같고, `copied` 항목은 `source` 원본과 bytes가 같음.
4. `binary/`·`yaml/`의 모든 파일과 `text-source/` 바로 아래 모든 디렉터리가 어떤 항목에 있고, 모든 항목의 입력이 있음.
   `text-source/` 바로 아래에 디렉터리가 아닌 항목이 있거나 디렉터리 입력에 일반 파일·폴더가 아닌 항목이 있으면 오류.
5. 원본 seed 디렉터리의 모든 파일이 복사되었거나 `excluded`에 있음.
6. 복사한 storage seed의 `# expect:` 주석(`ok`·`err`)이 manifest `expect`와 맞음.

기대 결과 갱신: 기준 구현의 동작이 바뀌어 2가 어긋나면, 먼저 바뀐 동작을 근거 명세 절이 적고 있는지 봅니다. 적고
있지 않으면 명세와 그 동작을 보여 주는 corpus 항목을 함께 고칩니다. 그 뒤 `cargo xtask conformance --bless`가
기준 구현 결과로 `validity`·`expect`·`canonical`만 다시 쓰고 바뀐 항목을 출력합니다. 바뀐 줄을 리뷰하고
`baseline_commit`을 고칩니다. 새 항목의 기대 결과는 `--bless`로 만들지 않고 근거 명세 절에서 정해 적은 뒤 2로
확인합니다.

다른 구현: `cargo xtask conformance --implementation <실행 파일> [--timeout <초>]`가 같은 corpus를 실행 파일
규약(`tools/xtask/src/conformance/external.rs`, `<실행 파일> <target> <입력 경로>`)으로 판정합니다. `text-source`의 입력 경로는
`design` 폴더 임시 사본입니다. 오류 이름은 보지 않고 받아들임·거부와 canonical만
봅니다. 입력 하나마다 시간 제한(기본 10초)이 있고, 넘긴 항목은 그 프로세스를 강제 종료하고 실패로 셉니다.

## 8. 관찰한 현재 구현 동작

corpus를 만들며 확인한 동작입니다. 명세와 다른 점은 해당 명세에서 다룹니다.

- `stellar.yaml` 의존성 entry는 `library_id`가 필수입니다(ADR-0021). `library_id` 없는 이전 형식 seed는
  `stellar-yaml-full`, 6필드 lock seed는 `stellar-lock-multi-version`으로 거부 항목입니다.
- 제한 loader 오류의 `line`과 `col`은 모두 1부터 셉니다(`duplicate-key@2:1`은 2번째 줄 첫 열). 예전에는
  parser 단계 오류(`parse`, `anchor`, `custom-tag`, `duplicate-key`, `multiple-documents` 등)의 `col`만 하위 parser
  marker 값 그대로 0부터 셌고, ADR-0149 결정 2에서 맞췄습니다. anchor·tag 오류는 그 값의 첫 문자를 가리킵니다.
- 맨 앞 BOM 하나는 인코딩 표시로 건너뜁니다(형식 §14.1, ADR-0149 결정 1). 그래서 선행 BOM이 있는 기본
  `stellar.yaml`은 받아들이고, 쓴 결과에 BOM이 없어 canonical은 아닙니다(`stellar-yaml-bom`). 예전에는 첫 키가
  `\u{feff}schema_version`이 되어 `UnknownKey`로 거부했습니다.
- `chunk-file-payload-hash-mismatch`의 오류 이름에 붙은 `ChunkObjectPath`는 오류 값에 들어 있는 경로 타입
  이름입니다.
