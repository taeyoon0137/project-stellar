# ADR-0161: 표현식 식 문장 문법과 읽을 수 있는 의미 데이터, library Context

## Status

Accepted (2026-12-01). ADR-0131 결정 1의 "새 표현식 텍스트 문법을 따로 만들지 않습니다(그때 schema를 올림)"와 결정 2의
계산 token `ast` 표기, ADR-0099(Context 원본)의 `ast` 표기, ADR-0126 결정 4.2의 Variant `overrides`·`bytes` hex 표기,
ADR-0077 결정 2의 쓰기 버전(모두 `"4"`)을 바꿉니다. 옛 표기는 계속 읽습니다. ADR-0077은 개정 절에서 이 ADR을 가리킵니다.

## Context

- 텍스트 원본(Git 원본)에 사람이 읽고 고칠 수 없는 16진 한 줄이 남아 있었습니다. 리터럴이 아닌 식(계산 token, Context key
  default·provision, 컴포넌트 interface의 Property default·상태 변수·transition)은 canonical AST bytes hex(`ast`)였고, View
  Variant override 전체는 `VariantOverrideSet` canonical bytes hex(`overrides`) 한 줄, 값 문장으로 쓸 수 없던 변수·Variant는
  항목 전체가 `bytes` hex였습니다. override 하나만 바꿔도 긴 한 줄 전체가 바뀌어 같은 Variant를 동시에 고치면 줄 병합이 늘
  충돌했습니다.
- ADR-0131은 expressions crate가 표현식 텍스트 문법을 정하면 그 문법으로 바꾸겠다고 적었습니다.
- 표현식 AST의 node는 영속 StableId(`ExprNodeId`)를 가지고 semantic snapshot은 AST node마다 객체를 둡니다
  (`ExpressionNodeEntry`). canonical AST bytes에도 node id가 들어가므로 텍스트 문법이 node id를 잃으면 다시 읽은 식이 다른
  값이 됩니다.
- expressions crate는 core-types에만 의존합니다. 수·길이·색 같은 값의 정규 표기는 문서 CSS 값 formatter
  (`stellar_document::css::value`, ADR-0075 결정 5)가 정하고, 텍스트 원본의 모든 값 줄이 그 표기를 씁니다.
- 컴포넌트가 owner인 Context 선언(requirement, component provision, Slot 공개 목록)은 컴포넌트 파일이 아니라 root 문서의
  `design/context.stellar.yaml`에 저장되는데, library reader(`library_entry::read_library_root`)는 원본에서 컴포넌트와 token
  set만 돌려줬습니다. 시험(`library_reader_keeps_component_owned_context`)으로 원본 파일에는 `owner: "component …"` 항목이
  있으나 reader 결과에는 Context가 없는 것을 확인했습니다(reader 반환 형에 Context 자리가 없었음).

## Decision

### 1. 식 문장 문법(`stellar_expressions::text`)

```text
formula  := or
or       := and ("or" and)*
and      := cmp ("and" cmp)*
cmp      := add (("==" | "!=" | "<" | "<=" | ">" | ">=") add)?      비교는 이어 쓰지 않음(괄호 필요)
add      := mul (("+" | "-") mul)*                                    왼쪽 결합
mul      := unary (("*" | "/" | "%") unary)*                          왼쪽 결합
unary    := "-" unary | "not" unary | postfix                         "-" 바로 뒤가 숫자면 음수 리터럴
postfix  := primary ("@" uuid)?
primary  := literal | reference | call | "if(" f ", " f ", " f ")"
          | "match(" f (", " literal " => " f)+ ", else => " f ")" | "(" formula ")" | "^" uuid
reference:= "{token " uuid "}" | "{property " path "}" | "{component-property " uuid "}"
          | "{env " 이름 "}" | "{context " uuid "}"
path     := uuid (" 0x" hex4)* (" [" u32 "]" | " [" string "]")?
literal  := "true" | "false" | string | "enum(" u32 ") " u32 | "null(" 타입 이름 ")" | 낱말 리터럴 | 생성자 리터럴
```

- 연산자 기호는 기존 진단 기호(`+ - * / %`, `== != < <= > >=`, `and or`, `not`)이고 함수 이름은 함수 registry 이름
  (VIII.1.4)입니다. 환경 입력은 registry 이름(`{env viewport_width}`)이고, 등록되지 않은 번호만 숫자로 씁니다.
- 정규형: 이항 연산자 양옆 공백 하나, 인자 구분 `", "`, 결합 수준에 필요한 괄호만. `-`의 피연산자가 숫자로 시작하면
  `-(4px)`(부호 반전)로 써서 음수 리터럴 `-4px`와 구분합니다. 같은 AST는 언제나 같은 문장이고(`format`), 텍스트 원본은 다시 쓴
  문장이 입력과 같을 때만 받습니다(`parse_canonical`, 값 하나 = 정규형 하나).
- 식의 AST 깊이(root에서 잎까지 node 수, 공유 node 참조 `^`는 세지 않음)는 64단계까지입니다(`MAX_DEPTH`). writer와
  parser가 같은 기준으로 셉니다. 64단계 안의 AST는 모양과 관계없이 쓰고 다시 읽으며, 넘는 AST는 쓰기(`Unsupported`)와
  읽기가 모두 오류입니다. 왼쪽 결합 연산 줄(`1 + 1 + …`)은 parser가 반복으로 읽지만 AST는 항 수만큼 깊어지므로, 감쌀
  때마다 깊이를 확인해 65항째에서 멈춥니다.
- parser는 AST node가 아닌 괄호도 재귀로 읽으므로 문법 중첩(괄호·단항 접두·호출 인자·`if`·`match` 자리)을 따로
  128단계(`MAX_NESTING` = 2 × `MAX_DEPTH`)로 묶습니다. 정규 문장은 AST 한 단계에 문법 중첩을 두 단계까지 쓰므로(부호 반전
  `-(…)`, id 표기가 붙은 `(…)@<id>`) 64단계 AST를 쓴 문장은 이 상한 안에 듭니다. 또 단항 피연산자·이항 오른쪽·호출
  인자·`if`·`match` 자리로 내려갈 때, 위에 생길 것이 확정된 node 수로 깊이 초과를 미리 거부해 재귀가 더 깊어지지 않게
  합니다. 이 두 상한이 parser·writer·id 배정·읽은 tree 해제의 재귀를 모두 묶습니다(Security).
- 타입 이름은 Context 원본과 같은 이름이며 expressions crate가 정합니다(`ExpressionType::source_name`,
  `TypeSpec::source_name`). Context 원본의 `type_name`·`parse_type`은 이 함수를 부릅니다.

### 2. node id: root는 문장 밖, child는 유도 id, 다를 때만 표기

- root node id는 파일의 `expression` 키(리터럴 식과 같은 키)에 씁니다.
- child node의 기본 id는 부모 id와 slot에서 유도한 UUIDv8입니다(`derived_child_id`): 입력
  `"stellar/expr-node/v1\0" ‖ 부모 16 bytes ‖ slot tag u8 ‖ slot index u16 LE`를 FNV-1a 64(offset basis
  `0xcbf29ce484222325`, `0x84222325cbf29ce4` 두 가지, prime `0x100000001b3`)로 각각 접고 SplitMix64 finalizer를 거친 두 값을
  big-endian으로 이은 16 bytes에 version 8·variant `0b10` 비트를 넣습니다. golden(`41c4aaf3-7142-8eb9-b5f0-07f2c8b0459e`)을
  시험이 고정합니다. 형식 계약이라 바꾸지 않습니다.
- child의 실제 id가 유도 id와 다르면 그 node 뒤에 `@<uuid>`를 붙입니다(연산 node는 `(a + b)@<uuid>`). 다른 부모가 이미 쓴
  공유(DAG) node는 `^<uuid>`로 가리킵니다. 그래서 사람이 새로 쓴 식은 id 표기가 없고, 앱이 임의 id로 만든 식도 손실 없이
  왕복합니다. id 표기가 있으면 유도 id와 다른 경우뿐이므로 충돌 판정에 hash 품질이 필요하지 않습니다.

### 3. 리터럴: 경계는 문법, 값 표기는 원본 값 문법

- 불리언·문자열(`"…"`, escape `\\ \" \n \r \t \u{…}`)·enum·null은 expressions 문법이 씁니다.
- 그 밖의 값은 호출자가 주는 `LiteralSyntax`가 씁니다. 문법은 경계만 정합니다: 낱말 리터럴(숫자·`.`·`#`로 시작, 또는
  피연산자 자리의 `-`+숫자)과 생성자 리터럴(함수·예약어가 아닌 이름 바로 뒤의 괄호 묶음).
- 텍스트 원본의 표기(`source_v4::formula::SourceLiterals`): 수·길이·백분율·각도·시간·색은 다른 원본 줄과 같은 CSS 정규
  표기(`0.5`, `16px`, `50%`, `45deg`, `200ms`, `#ff0000`, `color(display-p3 …)`), 그라디언트 `gradient(<색> <위치> <stop
  id>, …)`(저장 순서), 그림자 `shadow(<x> <y> <blur> <색>)`, resource 참조 `resource(<id>)`, typography
  `typography(<longhand>: <값>; …)`(Text style 표의 일곱 longhand).
- 해석할 수 없는 typography bytes(앱이 모르는 이전 형식을 보존하는 값, 고정 글꼴 face를 가리켜 표 문법으로 쓸 수 없는 값)만
  `typography_bytes(<hex>)`입니다. 해석할 수 있는 값을 이 표기로 쓰면 거부합니다.

### 4. 파일별 적용과 schema version

| 파일 | 리터럴이 아닌 식(옛 표기 → 새 표기) | 새 표기를 쓰면 |
|---|---|---|
| token set | 계산 token `value_type`·`ast` → `value_type`·`expression`·`formula` | `schema_version: "5"` |
| Context | key `default_ast` → `default_expression`·`default_formula`, provision `ast` → `expression`·`formula` | `"5"` |
| 컴포넌트 interface | `<접두>_ast` → `<접두>_expression`·`<접두>_formula` | `"5"` |
| View 파일(다중 파일·단일 View) | Variant `overrides`·변수/Variant `bytes` → 결정 6의 목록과 값 리터럴 | `"5"` |

- 리터럴 하나인 식은 지금처럼 리터럴 형식(`expression`·`type`·`value`)이고 식 문장으로 쓰면 거부합니다.
- schema version은 파일 내용이 정합니다(DocumentManifest의 내용 결정 schema와 같은 방식): 새 표기가 하나라도 있으면
  `"5"`, 없으면 `"4"`. 그래서 새 표기가 없는 파일의 bytes는 그대로입니다. 읽기는 `"4"` 파일의 옛 hex 표기를 계속 받고, 쓰기는
  새 표기만 씁니다. `"4"` 파일의 새 표기, `"5"` 파일의 hex 표기, 새 표기 없는 `"5"` 파일은 거부합니다(버전마다 의미 하나 =
  표기 하나). 이 형식을 모르는 이전 Stellar는 `"5"` 파일을 모르는 버전으로 거부합니다(조용히 버리지 않음).
- `design/` 아래 문서·Frame·catalog·컴포넌트 정의·추가 문서 목록 파일은 바뀌지 않습니다(`"4"`).

### 5. 검증

- `stellar_expressions::text` 무작위 시험: 모든 node 종류·값 타입·공유 node·유도 id와 임의 id를 섞은 AST 2,000개가
  format → parse로 같은 AST(canonical bytes 포함)가 되고 같은 문장이 됩니다. 손으로 쓴 식은 id 표기 없이 읽힙니다.
- 원본 golden: `interface-v5.stellar.yaml`·`tokens-v5.stellar.yaml`이 새 golden이고, `*-v4` golden은 옛 hex 표기의 읽기
  fixture로 남습니다. 옛 fixture를 읽은 의미가 같고 다시 쓰면 v5 golden과 같은 bytes인지, 전체 프로젝트 파일에 40자 이상 hex
  줄이 없는지 시험합니다(`schema_four_hex_files_still_read_and_rewrite_as_formulas`).

### 6. Variant override 목록

View 파일 Variant 항목의 `overrides` hex 대신 비어 있지 않은 목록만 씁니다.

```yaml
variants:
  -
    id: "<Variant id>"
    when:
      - "<변수 id> = enum(3329) 1"
    properties:                                   # 경로 순
      - "<node id> 0x0104 = #ff0000"
    structure:                                    # node id 순
      - "<node id> delete"
      - "<node id> move <부모 id> <순서 키>"
      -
        add: "<새 node id>"                       # 또는 replace: "<base node id>" + id: "<새 node id>"
        parent: "<부모 id>"
        order_key: "80"
        kind: frame
        visible: "true"
        locked: "false"
        display_name: "…"
        payload: …                                # node 항목과 같은 payload 문법
    slots:                                        # (인스턴스, slot) 순
      - "<인스턴스 id> <slot id> = <content id 목록|none>"
      - "<인스턴스 id> <slot id> reset"
```

- 속성 patch·구조 patch·slot 변경 하나가 한 줄(또는 한 항목)이라 서로 다른 patch의 동시 편집은 줄 병합으로 합쳐집니다.
- 변수 기본값·조건 값은 값 문장이고, schema 4 값 문장으로 쓸 수 없던 값(그라디언트·그림자·typography·resource)은 결정 3의
  값 리터럴입니다. 그래서 `bytes` 항목은 더 쓰지 않습니다.
- 추가·교체 node의 payload bytes가 node payload 문법으로 정확히 왕복하지 않으면(해석할 수 없는 bytes)만
  `payload_bytes`(hex)로 보존합니다. 읽은 목록은 `VariantOverrideSet` canonical bytes로 다시 확인합니다.
- 속성 patch 줄은 앞의 속성 경로를 경로 문법으로 먼저 읽고(`text::parse_path_prefix`) 그 뒤에 ` = `를 기대합니다. 경로 끝
  문자열 key(`["…"]`) 안에 ` = `가 있어도 줄을 잘못 나누지 않습니다.

### 7. library 컴포넌트의 Context 선언은 root 문서 Context에 두고, library reader가 함께 돌려준다

- 컴포넌트 owner Context 항목의 저장 위치는 지금처럼 root(첫) 문서의 Context(`design/context.stellar.yaml`, generation
  `context-set` chunk)입니다. 컴포넌트·token처럼 프로젝트 단위 의미이고 Context 검증이 문서 Context 하나에서 이뤄지기
  때문입니다.
- `library_entry::read_library_root`는 `LibraryRoot { components, token_sets, context }`를 돌려줍니다. `context`는
  `library_context`가 고른 부분입니다: library 컴포넌트의 requirement, owner가 그 컴포넌트인 provision, 그 컴포넌트 Slot의
  공개 목록, 이 항목들이 가리키는 key와 provision 값 식이 읽는 key, `library` scope key의 선언. View provision과 그 밖의
  문서 key는 빠집니다. generation library는 `context-set` chunk에서 같은 함수로 고릅니다. export index 공급자
  (`library_exports::read_library_resources`)와 저장 검증은 같은 reader를 씁니다.

## Alternatives

- **식을 함수 호출만으로 씀(`add(token(…), 4px)`)**: 결합 수준이 없어 parser가 단순하지만 디자이너가 읽기 어렵습니다. 결합
  수준과 최소 괄호를 정규형으로 정했습니다.
- **모든 node에 id 표기**: 손실은 없지만 식마다 UUID가 node 수만큼 붙어 읽기 어렵고 손으로 쓸 수 없습니다. 유도 id를 기본으로
  두고 다를 때만 씁니다.
- **child id를 문장 위치에서 다시 매김(기존 id 버림)**: 읽기 쉽지만 앱이 만든 식의 node id가 바뀌어 다시 읽은 의미가 달라집니다
  (손실 저장). 탈락.
- **expressions crate가 수·색 표기를 직접 구현**: 문서 CSS 값 formatter와 두 경로가 되어 같은 값의 원본 표기가 어긋날 수
  있습니다. 경계만 문법이 정하고 값 표기는 호출자가 줍니다.
- **모든 원본 파일의 schema를 5로 올림**: 새 표기가 없는 파일까지 모든 bytes가 바뀌어 Git diff·다른 작업과 충돌이 커집니다.
  새 표기를 쓰는 파일만 올립니다.
- **schema를 올리지 않고 새 키만 더함(ADR-0126 방식)**: 같은 의미에 옛 표기와 새 표기가 한 버전 안에 공존합니다. 표기가 바뀌는
  파일은 버전으로 구분합니다(binding처럼 새 의미의 새 키는 ADR-0162가 버전을 바꾸지 않음).
- **컴포넌트 owner Context를 그 컴포넌트의 interface 파일로 옮김**: 한 컴포넌트의 의미가 두 파일로 모이지만, interface merge
  driver(ADR-0145 결정 4)의 section 단위 3-way가 새 section을 알아야 하고(모르면 다른 쪽 변경을 버림), 추가 root 문서의 같은
  항목은 어느 interface에 둘지 정할 수 없으며, 옮기는 동안 두 위치를 함께 읽어야 합니다. 저장 위치는 두고 reader가 돌려주는
  쪽이 손실을 없애는 데 충분해 이쪽을 골랐습니다.

## Consequences

- token·Context·interface·View 파일에 canonical bytes hex 줄이 남지 않습니다(예외: 해석할 수 없는 typography·node payload
  bytes). 식과 Variant override를 원본에서 읽고 고칠 수 있고, 서로 다른 override의 동시 편집은 줄 병합으로 합쳐집니다.
- 같은 Variant 안 override가 여러 줄이 되어 파일이 길어집니다.
- AST 깊이가 64단계를 넘는 식은 원본에 쓸 수 없습니다(hex 표기 때는 깊이 제한이 없었음). 그런 식을 받는 입력은 CLI·MCP
  Context 편집 식 필드의 `ast <hex>`입니다. 이 입력은 식 문장으로 쓸 수 있는지 먼저 확인해 넘는 식을 거부합니다(받으면 다음
  저장 전체가 실패하기 때문). command canonical bytes를 그대로 넣는 입력(`canonical` 필드)과, 이미 그런 식을 담은 schema 4
  hex 원본은 확인하지 않습니다. 그 경우 원본은 그대로 열리지만 그 식을 고치거나 지우기 전까지 저장이 `Unsupported`(식이
  64단계보다 깊음) 오류로 실패합니다(조용한 손실은 없음).
- interface merge driver(ADR-0145 결정 4)는 item을 표기 그대로 비교합니다. 한쪽은 옛 hex 표기(schema 4), 다른 쪽은 식
  문장(schema 5)인 세 버전을 합치면 결과 item에 두 표기가 섞여 원본 reader가 거부하고, driver는 병합하지 않고 Git 충돌로
  남깁니다(조용한 손실은 없음). 두 브랜치가 한 번씩 새 표기로 저장한 뒤에는 생기지 않습니다.
- CLI·MCP Context 편집 입력과 조회 출력(`expression_text`, ADR-0114 결정 3)은 그대로 `ast <hex>`를 받고 씁니다(입력은 위의 깊이
  확인을 거침). 식 문장 입력은 후속입니다.
- library reader(`read_library_root`)는 library 컴포넌트의 Context 선언을 잃지 않고 돌려줍니다. 그러나 library를 쓰는 프로젝트는
  아직 이 선언을 받지 않습니다. 제품 경로의 유일한 호출처인 export index 공급자(`library_exports::read_library_resources`)는
  컴포넌트와 token set만 넘기고, export index(`ExportedComponent`)에 Context 자리가 없습니다. 사용 프로젝트의 export index와
  Context 해석에 싣고 최종 값 계산에 쓰는 일은 후속이며, library 컴포넌트가 Context를 잃는 문제는 그때 닫힙니다.

## Compatibility

- 텍스트 원본: 결정 4의 파일은 새 표기를 쓰면 schema `"5"`입니다. `"4"` 파일(옛 hex 표기 포함)은 그대로 읽고, 다시 쓰면 새
  표기입니다(읽기 전용 경로는 파일을 바꾸지 않음). 새 표기가 없는 파일의 bytes는 같습니다. 이 규칙은
  `stellar-format-compatibility.md` §5의 "스키마 변경으로 취급"(버전 상승, 옛 형식 읽기, golden fixture 갱신)을 따릅니다.
- chunk·canonical bytes·command·FFI·`schemas/`는 바뀌지 않습니다(메모리 의미는 같고 원본 표기만 바뀜).
- 공개 Rust API: `stellar_expressions::text`(`LiteralSyntax`, `format`, `parse`, `parse_canonical`, `derived_child_id`,
  `value_literal`, `parse_value_literal`, `path_text`, `parse_path_text`, `quote`, `reference_text`, `TextError`),
  `ExpressionType::{source_name, from_source_name}`, `TypeSpec::{source_name, from_source_name}`,
  `MAX_DEPTH`, `MAX_NESTING`, `parse_path_prefix`, `source_v4::formula`, `source_v4::FORMULA_VERSION`,
  `library_entry::{LibraryRoot, library_context}`. 바뀐 시그니처:
  `read_library_root`가 `LibraryRoot`를 돌려줍니다(`read_library_resources`는 그대로). `view_data::value_text`는 모든 값을
  씁니다.

## Performance

- 식 문장 쓰기는 AST node 수에 선형이고, 쓴 문장을 한 번 다시 읽어 확인합니다(손실 저장 방지). 원본 읽기는 정규형 확인으로
  문장을 한 번 다시 씁니다. 식은 작아(대부분 수십 node 미만) 원본 열기·저장 비용에서 차지하는 몫이 작습니다. 성능 예산 값은
  바꾸지 않았고 기준 장비 실측은 하지 않았습니다.
- 작업 기계 실측(release, macOS aarch64, 2026-12-01): 9-node 식(`({token …} + 4px) * 2 - {token …} / 3`)을 가진 계산 token
  1,000개 set(275,005 bytes)을 20번 읽고 써서 가장 짧은 시간을 3번 잽니다. 깊이 확인(결정 1 개정)을 더하기 전 읽기
  12.25–12.40 ms, 쓰기 23.18–23.49 ms이고, 더한 뒤 읽기 12.46–12.49 ms, 쓰기 23.37–23.68 ms입니다(차이 약 1%). 결과 bytes는
  같습니다(시험이 왕복 bytes를 확인).

## Security

- parser·writer는 재귀이고 AST 깊이 64단계와 parser 문법 중첩 128단계로 묶어, stack이 넘치기 전에 오류를 돌려줍니다(결정
  1). 왼쪽 결합 연산 줄도 항마다 깊이를 확인합니다. 시험: 10만 항 `+`·`-`·`*`·`and`·`or` 줄은 512 KiB·2 MiB stack thread에서
  오류이고, 괄호·부호 반전·`not`·`-`·호출 10만 겹도 오류입니다(`deep_formulas_are_bounded_on_small_stacks`). token 원본의
  10만 항 식 문장도 512 KiB thread에서 오류입니다(`long_formula_lines_are_errors_not_stack_overflows`).
- 잰 문장 가운데 가장 많은 stack을 쓴 것은 두 상한을 함께 채운 문장입니다: `match`·`if`·호출·연산 자리를 63겹 둔 안(AST
  깊이 64)에 괄호를 64겹 더 둔 문장(문법 중첩 128). 괄호를 한 겹 더 두면 문법 중첩 상한에서 거부되지만, 거부되기 전까지 거의
  같은 stack을 씁니다. 텍스트 원본 읽기(`parse_canonical`)도 정규형을 확인하기 전에 이 문장을 끝까지 읽습니다. 작업
  기계(macOS aarch64, 2026-12-01)에서 16 KiB 단위로 잰 최대 필요량은 release 224 KiB, debug 1,056 KiB입니다. 식 문장만 읽고
  쓰면 release 224 KiB, debug 1,040 KiB이고, 텍스트 원본 값 표기(`parse_formula`)와 token 원본 읽기를 거치면 release 224 KiB,
  debug 1,056 KiB입니다. 잰 정규 문장(텍스트 원본이 받는 문장) 가운데서는 `match` 63겹이 가장 많이 써서 release 144 KiB,
  debug 688 KiB이고, id 표기가 붙은 64단계 부호 반전은 release 128 KiB, debug 528 KiB입니다. 시험은 측정 최대값의 약 1.3배
  stack(release 288 KiB, debug 1,344 KiB)에서 상한 안 문장과 괄호를 한 겹 더 둔 거부 문장을 읽습니다
  (`deep_formulas_are_bounded_on_small_stacks`).
- 두 상한의 셈은 바꾸지 않았습니다. 정규 문장 `-(-(…-(1)…))`(부호 반전 63겹)은 안쪽 끝에서 AST 조상 63개와 문법 중첩
  127단계를 함께 쓰므로, 두 값의 합을 묶는 상한을 두어도 정규 문장을 받으려면 합 상한이 190 이상이어야 합니다. 그 상한에서
  최악 문장은 괄호 한 겹만 줄어 필요량이 거의 같습니다.
- 원본 파일 상한(1 MiB)이 문장 길이를 묶습니다. 모든 실패는 위치와 함께 오류로 돌려주며 panic하지 않습니다. 시험: 문법
  조각을 무작위로 이어 붙인 문장(닫히지 않은 괄호·문자열·escape, 여러 byte 글자 포함)을 시험 표기로 20만 개, 텍스트 원본 값
  표기로 10만 개 읽어도 panic이 없습니다(`malformed_text_returns_errors_without_panicking`,
  `malformed_source_text_returns_errors_without_panicking`). 결과 AST는 기존 구조 검증(`ExpressionAst::new`: id 중복·도달·
  cycle)을 그대로 통과해야 합니다.
- (2026-12-01 보완) 위 stack 수치는 잰 모양 가운데 최대값일 뿐 모든 입력에 대한 증명이 아닙니다. 잰 모양 밖의 조합을 시험이 보도록
  두 상한을 함께 채우는 무작위 중첩 문장 생성기를 더했습니다(`random_formulas_at_both_limits_fit_the_measured_stack`). 자리마다
  AST 한 단계와 문법 중첩 한 단계를 쓰는 머리 63겹을 무작위로 고르고(인자가 여럿인 호출의 아무 인자 — `min`·`max`·`concat`·
  `clamp`·`lerp`·`replace`·`remap` — 안의 깊은 괄호, arm이 1\~4개인 `match`의 판별 값·arm 값·`else` 값, `if`의 세 자리, 이항 연산의
  왼쪽·오른쪽, `not`), 다른 인자·arm과 맨 안쪽 잎은 무작위 리터럴(수·문자열·색·gradient·shadow·typography 등)입니다. 맨 안쪽
  괄호는 64겹(받음)과 65겹(거부)입니다. 상한 안 문장 160개와 거부 문장 40개를 release 288 KiB·debug 1,344 KiB thread에서 읽어
  모두 기대대로 끝났습니다(stack이 넘치면 process가 멈추므로 끝난 것이 확인). 이 생성기의 문장들도 그 stack 안이라는 확인이고,
  필요량을 따로 재지는 않았습니다.
- (2026-12-01 보완) 원본을 여는 앱 document thread는 stack 크기를 명시합니다(2 MiB, ADR-0172 결정 4). 이전에는 기본값(std 문서상
  지금 2 MiB, `RUST_MIN_STACK`이 바꿈)에 기댔습니다. 시험 `the_worst_formula_token_source_reads_on_the_document_thread`가 그
  thread의 job에서 위 최악 문장이 든 token 원본을 읽습니다(정규형이 아니라 오류이지만 문장을 끝까지 읽고 다시 씀).

## Migration

- 옛 schema 4 원본은 그대로 열립니다. 저장하면 식·Variant를 쓰는 파일만 schema 5로 다시 써집니다. 별도 명령은 없습니다.

## 개정(2026-12-01, 반박 검토 반영)

- **깊이 셈(결정 1)**: 처음 구현의 parser는 괄호·단항만 세고 왼쪽 결합 연산 줄의 AST 깊이를 세지 않았습니다. 그래서
  `1 + 1 + …` 한 줄이 항 수만큼 깊은 tree가 되어 id 배정·tree 해제 재귀에서 stack이 넘쳤습니다(release 2 MiB thread에서
  3,000항 줄이 process를 멈춤, 재현 확인). 또 writer는 AST 깊이를, parser는 문법 중첩을 64로 세어 부호 반전 32겹 식을 쓸 수
  없었습니다. 이제 writer와 parser가 같은 AST 깊이(64)를 세고, parser 문법 중첩은 따로 128로 묶습니다.
- **입력 확인(Consequences)**: CLI·MCP의 `ast <hex>` 식 입력은 식 문장으로 쓸 수 있는 식만 받습니다.
- **Variant 속성 patch 줄(결정 6)**: 첫 ` = `에서 줄을 나눠 경로 끝 문자열 key에 ` = `가 있으면 다시 열 수 없던 것을, 경로
  문법으로 경로 끝을 찾도록 고쳤습니다.
- **library Context(결정 7, Consequences)**: reader가 Context를 돌려주는 것까지가 이 결정의 범위이고, 사용 프로젝트에 싣는
  일은 후속임을 명시했습니다.
- **Security·Performance**: 실제 보장 범위와 작업 기계 실측값으로 고쳤습니다.

## 개정(2026-12-01, 반박 검토 2차 반영)

- **panic 없음(Security)**: `null(<타입>)` 리터럴의 타입 이름 끝을 찾을 때 `null(enum(`처럼 `enum(` 뒤에 `)`가 없으면 범위
  밖을 잘라 panic했습니다. release는 panic이 process 중단이라 손으로 고친 원본 한 줄이 앱·CLI·MCP를 멈출 수 있었습니다(재현
  확인). 이제 찾은 `)` 위치에서만 다시 찾고, 없으면 "`null(…)`의 괄호가 닫히지 않았습니다" 오류를 위치와 함께 돌려줍니다.
  읽기 함수들이 잘못된 입력에서 panic하지 않는지 보는 무작위 시험을 더했습니다(Security).
- **stack 필요량(Security)**: 처음 적은 최대 필요량(release 192 KiB, debug 768 KiB)은 두 상한을 따로 채운 문장만 잰
  값이었습니다. 두 상한을 함께 채운 문장으로 다시 재어 고쳤고(release 224 KiB, debug 1,056 KiB), 그 문장들과 괄호를 한 겹 더
  둔 거부 문장을 시험에 넣고 시험 stack을 맞췄습니다. 상한 셈은 바꾸지 않았습니다(이유는 Security).

## 개정(2026-12-01, 통합 확인: 표기가 섞인 interface 병합)

- Consequences의 "driver는 병합하지 않고 Git 충돌로 남깁니다"가 지켜지지 않는 경우가 있었습니다. interface member 병합이 실패하면
  driver는 줄 병합 결과(구조 확인만 거침)로 물러서는데(ADR-0153 결정 1), 줄 병합은 표기를 모릅니다. base·ours가 옛 writer의
  schema 4(hex)이고 ours가 hex 기본값의 Property를 더했으며 theirs가 같은 interface를 schema 5(식 문장)로 다시 썼으면, 줄 병합은
  충돌 없이 머리 `"5"`에 hex 항목이 든 원본을 내고 driver가 그것을 받았습니다(시험으로 재현, 원본 reader가 거부함).
- 이제 interface의 줄 병합 결과도 작업 트리 문맥과 함께 원본 reader를 통과해야 받습니다. 세 쪽 중 하나라도 문맥과 함께 읽히지
  않으면 driver가 판정할 수 없으므로 지금처럼 일반 Git과 같은 bytes를 받습니다(텍스트 원본 병합 `merge_text_file`과 같은 규칙).
  위 경우는 member 병합 오류로 끝나 Git 충돌로 남습니다. 시험:
  `git_merge_sources::tests::mixed_v4_and_v5_interfaces_do_not_merge_into_an_unreadable_file`.
- 같은 속성에 서로 다른 binding을 bindings 목록 앞(작은 id)과 뒤(큰 id)에 더한 View 파일은 줄 병합이 충돌 없지만 결과를 원본
  reader가 거부하고(ADR-0162 결정 5), driver는 그 결과를 받지 않고 의미 병합의 `invalid-result` conflict를 냅니다. 시험:
  `merge_text::tests::bindings_added_to_one_property_before_and_after_the_list_are_not_merged`.

## 개정(2026-12-01, 교차 검토 보완: View 파일 schema 5 조건)

- 결정 4 표의 View 파일 행과 "새 표기가 하나라도 있으면 `"5"`"는 글자 그대로 읽으면 node `bindings`의 식 문장·값 리터럴(ADR-0162)
  도 새 표기라 그 View 파일이 `"5"`여야 하는 것처럼 읽혔습니다. 코드(`view_data::view_version`, `VariantFields::check_version`)는
  View 변수·Variant만 셉니다. 그래서 binding에 값 리터럴(`shadow(…)` 등)을 쓴 View 파일을 명세대로 `"5"`로 쓰면 "schema 5 표기가
  없는 파일은 `"4"`"로 거부되었습니다(교차 검토 재현). 결정을 코드대로 좁힙니다: View 파일의 버전을 정하는 새 표기는 View 변수
  기본값·Variant 조건·override 목록(결정 6의 목록과 그 안의 값 리터럴)뿐입니다. node `bindings`의 식 문장·값 리터럴은
  View·Frame·묶음 파일과 단일 View 원본의 버전을 바꾸지 않습니다(ADR-0162 결정 4, ADR-0126 선례: 새 선택 키는 버전을 올리지 않음).
  명세 첫 절, 식 문장 절, View 변수·Variant 절을 같은 문장으로 고쳤습니다.

## 개정(2026-12-01, 통합: library 컴포넌트 Context export)

Consequences의 "library를 쓰는 프로젝트는 아직 이 선언을 받지 않습니다" 문장을 좁힙니다. export index 공급자
(`library_exports::read_library_resources`)가 이제 Context를 버리지 않고, export index가 컴포넌트마다 그 컴포넌트가 owner인
Context 선언을 `ExportedComponent::context`(`ContextSet` canonical bytes)로 싣습니다([ADR-0165](ADR-0165-component-definition-bindings-library-context-and-override-literals.md)
결정 2). 사용 프로젝트가 그 선언을 Context 해석과 최종 값 계산에 쓰는 일은 여전히 후속입니다. 아무 컴포넌트 선언도 가리키지
않는 `library` scope key는 export에 없습니다.
