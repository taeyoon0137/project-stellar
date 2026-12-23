# ADR-0165: 컴포넌트 정의 node Binding, library 컴포넌트 Context export, 인스턴스 override 값 리터럴

## Status

Accepted (2026-12-01). ADR-0162 결정 7이 후속으로 둔 정의 tree node Binding의 저장 연결을 정합니다(ADR-0162에 개정 절).
ADR-0161 Consequences가 후속으로 둔 "library 컴포넌트 Context 선언을 사용 프로젝트 export index에 싣기"를 정합니다. 텍스트
원본 명세의 "인스턴스 property override는 여덟 값 타입만 쓴다"는 제한을 바꿉니다. 옛 형식은 그대로 읽고, 새 표기가 없는
파일·library bytes는 이전과 같습니다.

## Context

- **정의 tree node Binding.** ADR-0162는 Binding record(owner `Node`·`Component`)를 문서 node에 연결했고, 컴포넌트 정의 tree
  node의 Binding(owner `Component`)은 저장 위치(정의 파일 node 항목의 `bindings`, library chunk)만 정했습니다. `ComponentEntry`,
  component library bytes, 컴포넌트 원본 codec에는 자리가 없었습니다. 시작점 58976e04에서 정의 파일 root node에 `bindings`
  항목을 넣고 읽으면 `Unsupported("알 수 없는 키: bindings")`입니다(시험
  `definition_node_bindings_survive_a_component_source_round_trip`).
- **library 컴포넌트 Context.** library reader(`read_library_root`)는 ADR-0161 결정 7로 library 컴포넌트가 owner인 Context
  선언(requirement, component provision, Slot 공개 목록)을 돌려주지만, export 공급자(`library_exports::read_library_resources`)가
  `.map(|resources| (resources.components, resources.token_sets))`로 버렸고 export index(`ExportedComponent`)에 자리가
  없었습니다. 시작점에서 Context가 있는 library와 없는 같은 library의 export가 같습니다(시험
  `component_context_declarations_reach_the_export_index`).
- **인스턴스 property override.** 원본 writer(`source_v4::node::instance`)는 override 값마다 `typed_value`를 불러
  enum·그라디언트·그림자·typography·resource 참조 값이면 `Unsupported`를 돌려줬습니다. 그런 override가 하나라도 있으면 원본
  저장 전체가 거부됩니다. 시작점에서 그런 값 다섯 개를 가진 인스턴스를 쓰면 `Unsupported("텍스트 리터럴로 쓰지 않는 값 타입:
  enum")`입니다(시험 `every_override_value_type_round_trips_through_the_source`). ADR-0161 결정 3은 이 값들의 식 문장 값
  리터럴(`gradient(…)`, `shadow(…)`, `resource(…)`, `typography(…)`, `enum(…) …`)을 이미 정했습니다.
- **컴포넌트 파일 오류 위치.** 컴포넌트 파일을 읽다 난 모르는 키 오류는 허용 키 목록 없이(`None`) 위치를 찾았습니다. 최상위의
  모르는 키와 같은 이름이 안쪽(`component.name`, node 항목의 `id`)에 있으면 줄 없이 파일만 냅니다. 시작점에서 정의 파일 끝에
  `name: x`를 더하면 위치가 `(None, None)`입니다(시험 `unknown_top_level_keys_with_nested_namesakes_are_located`).
- **이미 고친 것.** 컴포넌트 원본 직접 쓰기의 읽기 한도 검사와 컴포넌트 reader의 남은 예산 문장은 81e177fd(ADR-0148 개정
  "교차 검토 보완")가 고쳤습니다. 이 묶음에서 CLI로 다시 확인했습니다(결정 5).

## Decision

### 1. 정의 tree node Binding은 `ComponentEntry`에 두고 library bytes·원본·의미 snapshot에 싣는다

- 메모리: `ComponentEntry::bindings()`(binding StableId 순)·`binding`·`node_bindings`, `ComponentLibrary::set_binding`(같은 id는
  바꿈)·`remove_binding`, 정의 tree 하나 기준 검사 `check_definition_binding`. 규칙은 다음과 같습니다.
  - owner는 그 컴포넌트(`BindingOwner::Component(<컴포넌트 id>)`)만 받습니다. 정의 tree 안에서는 컴포넌트가 Property Drilling
    경계이기 때문입니다(ADR-0026). 다르면 `ComponentDefinitionError::BindingOwner`.
  - target root는 그 컴포넌트의 정의 tree node이고, target 경로에 key가 있으며, 같은 target 속성에는 Binding 하나입니다.
  - id는 NIL이 아니고 library의 컴포넌트·정의 node·다른 컴포넌트 Binding id와 다릅니다. 컴포넌트를 지우면 그 Binding id도
    풀립니다.
  - 원본에서는 Binding이 target root node 항목 안에 있으므로 node 항목을 지우면 그 Binding도 함께 없어집니다.
    `ComponentLibrary`에는 등록된 정의 tree에 node를 더하거나 지우는 API가 없습니다(가변 접근은 시험 전용 payload 교체뿐).
    entry를 지우고 다시 등록하는 경로는 Binding을 받아 두었다가 다시 등록한 뒤 `set_binding`으로 되돌리고, 그때 같은 검사를
    다시 합니다. 지금 그런 경로는 interface 파일 적용(`source_v4::interface::apply`) 하나입니다. Property를 선언한 컴포넌트에는
    interface 파일이 따로 있으므로 PropertyLink 기본 사례(source가 그 컴포넌트 Property)가 이 경로를 지납니다(시험
    `definition_node_bindings_survive_the_interface_file_of_the_component`).
  - source 식의 타입과 참조 대상(orphan)은 보지 않습니다(bindings 계층 몫, ADR-0026 결정 1).
- component library bytes(`ComponentLibrary::encode`, chunk kind·schema 1 그대로): Binding이 하나라도 있으면 entry 목록 뒤에
  확장 절 하나를 둡니다.

  ```text
  section := tag:u8 (= 0x01) ++ count:u32 LE ++ item*
  item    := component id[16] ++ len:u32 LE ++ binding bytes (BindingRecord::encode, ADR-0026 배치)
  ```

  item은 (컴포넌트, binding) StableId 순입니다. Binding이 없으면 절을 쓰지 않아 이전과 같은 bytes입니다. 빈 절·모르는 tag·
  잘린 절·비정규 순서는 거부합니다(다시 부호화한 bytes가 입력과 같아야 함). 이 절을 모르는 이전 reader는 남는 bytes로
  거부합니다(조용히 버리지 않음).
- 텍스트 원본: 컴포넌트 정의 파일(`components/<이름>-<hash12>.stellar.yaml`, schema `"4"`)의 node 항목에 선택 키 `bindings`를
  둡니다. 표기는 문서 node와 같은 `source_v4::binding`입니다(ADR-0162 결정 4, 식은 ADR-0161 식 문장). 정의 node 항목의 키는
  `DEFINITION_NODE_KEYS`(공통 일곱 키, `payload`, 선택 `bindings`)입니다. 새 의미의 새 선택 키라 schema version은 그대로입니다
  (ADR-0162 결정 4와 같은 규칙). 다중 파일 원본 쓰기(`ComponentSource::from_library_entry`, 증분 encoder)와 파일 하나 편집
  (`create`·`add_frame`·`resize`·`edit_root`)이 같은 codec을 씁니다.
- 의미 diff·merge: 정의 node 객체의 `[0xED20] + binding id` 속성 하나(ADR-0162 결정 5와 같은 key·값)입니다. 컴포넌트
  역투영(`component_records`)이 같은 속성에서 record를 되살리고(`ComponentProjection::bindings`), 컴포넌트 원본 merge
  driver(`candidate::component_file`)가 다시 씁니다. 그래서 컴포넌트 원본 병합이 Binding을 버리지 않습니다. snapshot
  validator의 "속성 하나에 Binding 하나" 검사(ADR-0162 결정 5 개정)도 정의 node 객체에 그대로 적용됩니다.

### 2. library 컴포넌트의 Context 선언을 export index에 컴포넌트마다 싣는다

- `ExportedComponent::context`(`ExportFingerprint`)는 그 컴포넌트가 owner인 Context 선언의 `ContextSet` canonical bytes이고,
  선언이 없으면 빈 bytes입니다. 고르는 함수는 `library_entry::component_context`(여러 컴포넌트는 `component_contexts`,
  provision 목록을 한 번 훑음)입니다: 그 컴포넌트의 requirement, owner가 그 컴포넌트인 provision, 그 컴포넌트 Slot의 공개
  목록, 이 항목들이 가리키는 key와 provision 값 식이 읽는 key의 선언. `library_context`(ADR-0161 결정 7)와 달리 아무 항목도
  가리키지 않는 `library` scope key는 넣지 않습니다.
- `library_exports::read_library_resources`는 `LibraryRoot`(컴포넌트·token set·Context)를 돌려줍니다. `exports_of`는 Context를
  받습니다. 사용 프로젝트는 `library_exports::exported_context`로 `ContextSet`을 다시 읽습니다.
- dependencies crate는 bytes를 해석하지 않습니다. snapshot 검증은 fingerprint 하나의 상한(`max_fingerprint_bytes`, 기본 1 MiB)과
  byte 합계(`max_total_bytes`)에 이 bytes를 셉니다. library 갱신 diff는 bytes가 다르면 그 컴포넌트를
  `ChangedField::Context`로 보고합니다.
- 이 선언을 사용 프로젝트의 Context 해석과 최종 값 계산에 쓰는 일은 Context 해석 계층의 몫이고 이 결정 밖입니다.

### 3. 인스턴스 property override의 나머지 값 타입은 값 리터럴 한 줄로 쓴다

- `type`·`value`로 쓸 수 있는 값(불리언·수·문자열·길이·백분율·각도·시간·색)은 그대로입니다(이전 bytes). 그 밖의 값
  (enum·그라디언트·그림자·typography·resource 참조)은 `type`·`value` 대신 `literal` 한 줄이고, 값은 ADR-0161 결정 3의 식 문장
  값 리터럴(`source_v4::formula::literal`)입니다.

  ```yaml
  property-overrides:
    -
      path: none
      property: "<StableId>"
      literal: "gradient(#ff0000 0 <stop id>, color(display-p3 0.25 0.5 1 / 0.75) 1 <stop id>)"
    -
      path: none
      property: "<StableId>"
      literal: "enum(3329) 2"
  ```

- 값 하나에 표기는 하나입니다. `type`·`value`로 쓸 수 있는 값을 `literal`로 쓴 항목과 두 형식의 키를 섞은 항목은 거부합니다.
- schema version은 바꾸지 않습니다. 이 값들은 이전에 원본에 쓸 수 없었으므로(저장 전체 거부) 표기가 바뀌는 기존 파일이
  없습니다. `literal` 키를 모르는 이전 Stellar는 모르는 키로 거부합니다.

### 4. 컴포넌트 파일 오류는 난 자리의 허용 키로 위치를 찾는다

- 최상위 키(`COMPONENT_FILE_KEYS`), `component` mapping 키(`COMPONENT_KEYS`), 정의 node 항목 키(`DEFINITION_NODE_KEYS`)를
  `pub(crate)` 상수로 두고 읽기의 키 검사와 오류 위치 찾기가 같은 목록을 씁니다. 읽기 전용 v1부터 v3까지의 파일은 그 버전의 키 목록을
  씁니다.
- 오류가 나면 읽기와 같은 순서(최상위, `component`, `nodes` 항목)로 같은 검사를 다시 해 같은 오류가 나는 첫 자리를 찾고, 그
  자리의 허용 키로 위치를 정합니다(`source_v4::project::locate_file_error`의 자리 인자). 모르는 키가 그 자리의 직접 키이고 허용
  키가 아니면 그 줄·열입니다. 다중 파일 reader의 `components/` 분기와 컴포넌트 원본만 읽는 경로(`component-source check`,
  `query components`)가 같은 함수(`component_source::locate_error`)를 씁니다. 다시 하는 검사는 오류 경로에서만 합니다.

### 5. 쓰기 한도와 남은 예산 문장은 81e177fd의 결정을 그대로 둔다

- 81e177fd 이후 `create`·`add_frame`·`resize`·`edit_root`는 쓰기 전에 `check_write_limit`(프로젝트의 `design/components`면
  `check_write_sizes`)로 한도를 보고, 컴포넌트 reader의 합계 예산 초과는 "컴포넌트 원본(components/) 크기 … 컴포넌트 상한
  67108864 bytes(64 MiB)를 넘습니다"입니다(ADR-0148 개정 "교차 검토 보완").
- 확인(2026-12-01, debug `stellar`, 이 묶음 빌드): 유효한 컴포넌트 원본 64개, 합계 67,108,264 bytes(상한보다 600 bytes 작음)인
  프로젝트에서 `validate`는 통과하고, `component-source create`는 exit 65 `text-source-invalid` "컴포넌트 원본(components/) 크기
  67109343 bytes가 컴포넌트 상한 67108864 bytes(64 MiB)를 넘습니다"로 거부되며 파일을 만들지 않고, 그 뒤 `validate`도
  통과합니다. 같은 프로젝트에 다른 폴더에서 만든 작은 원본을 복사해 합계를 넘기면 `query components`가 같은 형식의 합계
  문장(67109341 bytes)을 냅니다.

## Alternatives

- **정의 node Binding을 interface 파일에 둠**: 컴포넌트 interface에 모이지만 interface merge driver(ADR-0145 결정 4)가 새
  section을 알아야 하고, node를 지울 때 다른 파일을 함께 고쳐야 합니다. 문서 node처럼 target root node 항목에 둡니다.
- **library bytes의 entry마다 Binding 목록을 둠**: Binding이 없는 library의 bytes까지 바뀌고 chunk schema version을 올려야
  합니다. entry 뒤 확장 절은 Binding이 없는 bytes를 그대로 둡니다. 제품 경로는 component library chunk를 쓰지 않고(옛
  generation 읽기만) 비교에 bytes를 쓰므로, 이전 reader가 남는 bytes로 거부하는 것으로 충분합니다.
- **정의 node Binding의 owner로 node도 받음**: 정의 tree 안 node는 Property Drilling 경계가 아니므로 node owner는 의미가
  없습니다. 문서 node의 node owner를 target root로 묶은 ADR-0162 결정 1 개정과 같은 이유로 컴포넌트 owner만 받습니다.
- **export에 구조형 Context(key id·provision id·식 fingerprint 목록)**: dependencies crate는 core-types에만 의존하므로 key
  선언의 타입·기본 식은 어차피 producer 형식 bytes이고, 소비자는 producer 형식으로 다시 읽어야 합니다. 컴포넌트마다
  `ContextSet` bytes 하나가 diff·상한 검사·소비가 단순합니다.
- **`LibraryExports`에 library 전체 Context 하나**: 아무 컴포넌트도 가리키지 않는 `library` scope key까지 실을 수 있지만,
  컴포넌트 단위 diff 보고가 어렵고 `LibraryExports` struct literal을 쓰는 다른 crate가 모두 바뀝니다. 이번 문제(library로 받은
  컴포넌트가 선언을 잃음)는 컴포넌트 단위로 닫힙니다.
- **override를 `type: gradient`·`value: gradient(…)`로 씀**: 타입 이름이 값 리터럴과 겹쳐 같은 정보를 두 번 씁니다. enum은
  타입 이름에 enum 타입 번호까지 넣어야 합니다.
- **schema version을 올림**: 호환성 명세의 규칙은 이전에 표기가 없던 의미의 새 선택 키에 파일 `schema_version`을 그대로 두고,
  기존 표기를 바꾸는 변경에만 버전을 올립니다(새 표기가 있는 파일만 `"5"`). `literal`은 이전에 원본에 쓸 수 없던 값(저장 전체
  거부)의 새 선택 키라 앞의 경우입니다. 또 컴포넌트 정의 파일은 `COMPONENT_VERSION` `"4"`만 쓰고 v4 문법으로는 `"4"`만
  받으므로, 버전으로 표시하면 정의 파일에 든 인스턴스 override에 따로 버전 규칙이 필요합니다.

## Consequences

- 정의 tree node Binding이 컴포넌트 원본·다중 파일 원본·library bytes·의미 diff·merge를 지나 저장하고 다시 열어도 같습니다.
  interface 파일이 있는 컴포넌트도 같습니다. Binding이 없는 컴포넌트·library의 원본과 bytes는 이전과 같습니다.
- library로 받은 컴포넌트가 Context 선언(requirement·component provision·Slot 공개 목록과 그 key)을 export index에 담고, library
  갱신 diff가 그 변경을 봅니다.
- 모든 값 타입의 인스턴스 property override를 원본에 쓰므로, 그런 override 하나 때문에 저장 전체가 거부되는 일이 없습니다.
- 컴포넌트 파일의 모르는 키 오류가 같은 이름이 안쪽에 있어도 줄·열을 냅니다. node 항목 안 오류도 그 항목 자리를 냅니다.
- 남은 것: 아무 컴포넌트 선언도 가리키지 않는 `library` scope key는 export에 없습니다. export된 Context를 사용 프로젝트의
  Context 해석·최종 값에 쓰는 일, 정의 node Binding에서 `PropertyLink`(ADR-0133)를 만드는 일, 정의 node Binding 편집
  command·CLI·MCP 입력, 정의 node Binding의 orphan 판정은 후속입니다.

## Compatibility

- 텍스트 원본: 컴포넌트 정의 파일 node 항목의 선택 키 `bindings`, 인스턴스 property override 항목의 `literal` 키(View·Frame·
  묶음 파일, 단일 View 원본, 컴포넌트 정의 파일 공통). schema version은 그대로이고, 새 키가 없는 파일의 bytes는 같습니다. 이전
  Stellar는 새 키를 모르는 키로 거부합니다(손실 저장 없음).
- component library bytes: 확장 절 tag `0x01`. 절이 없으면 bytes가 같고 chunk kind·schema version은 그대로입니다.
- 텍스트 원본 encoder 판(`ENCODER_REVISION`): 올리지 않아도 됩니다. 이전에 쓸 수 있던 입력의 출력 bytes는 같고, 출력이
  새로 생기는 입력(정의 node Binding, 다섯 값 타입 override)은 이전 encoder가 거부했으므로 이전 저장 기록에 그 출력이 없습니다.
- 의미 snapshot: 정의 node 객체에 문서 node와 같은 Binding 속성이 생깁니다. Binding이 없으면 snapshot은 같습니다.
- command·FFI·`schemas/`·CLI·MCP 출력 형식은 바뀌지 않습니다.
- 공개 Rust API: `ComponentEntry::{bindings, binding, node_bindings}`, `ComponentLibrary::{set_binding, remove_binding}`,
  `check_definition_binding`, `ComponentDefinitionError::{Binding, BindingOwner}`, `ComponentSource::{bindings, with_bindings,
  from_library_entry}`, `ComponentProjection::bindings`, `ExportedComponent::context`(struct literal에 필드가 늘었음),
  `ChangedField::Context`, `library_entry::{component_context, component_contexts}`, `library_exports::exported_context`. 바뀐
  시그니처: `read_library_resources`가 `LibraryRoot`를 돌려주고, `exports_of`가 `&ContextSet`을 받습니다.

## Performance

- Binding이 없으면 더한 일은 library 부호화의 확인 하나, 정의 파일 쓰기에서 node별 Binding 묶기(빈 map), 읽기에서 `bindings`
  키 확인입니다. Binding 검사는 target 속성 색인(BTreeMap)으로 하므로 Binding 수 n에 O(n log n)입니다. override 쓰기는 값마다 표기 하나를 고르는 일이 전부입니다.
  export의 컴포넌트 Context 고르기는 provision 목록을 한 번 훑고 컴포넌트마다 requirement·Slot을 조회합니다. 오류 위치 찾기의
  다시 검사는 오류 경로에서만 합니다.
- 통합 때 고친 서술(교차 검토 2차 지적, 코드는 그대로): 다중 파일 encoder와 컴포넌트 merge encoder가 쓰는
  `ComponentSource::from_library_entry`는 정의 tree 검사를 Binding이 없어도 컴포넌트마다 두 번 합니다(`from_records`와
  `with_bindings`). `component_contexts`는 컴포넌트마다 Context key 전체를 한 번 훑으므로(`select_context`) 컴포넌트 수 × key
  수입니다. 창 저장은 원본이 처음 생길 때만 library를 쓰므로 영향은 작다고 보고 재지 않았습니다.
- 이 묶음의 항목은 성능 항목이 아니며 release 측정은 하지 않았습니다. 성능 예산 값은 바꾸지 않았습니다.

## Security

- library bytes 확장 절은 길이를 확인한 뒤 읽고(`Reader`), 모르는 tag·빈 절·잘린 절·비정규 순서를 거부하며 panic하지 않습니다.
  binding bytes는 ADR-0026 decoder(잘림·잉여·모르는 tag 거부, 다시 부호화 일치)를 씁니다.
- 원본 식·리터럴은 ADR-0161 parser 상한(식 깊이 64, 문법 중첩 128)과 파일 하나 1 MiB 상한을 따릅니다.
- export Context bytes는 snapshot 검증의 fingerprint 하나 상한과 합계 상한에 들어갑니다.

## Migration

없습니다. 새 데이터는 선택이고, 없으면 이전과 같습니다.
