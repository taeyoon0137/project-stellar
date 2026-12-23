# ADR-0162: node 속성 Binding의 저장 형식과 의미 diff·merge·외부 반영 연결

## Status

Accepted (2026-12-01). ADR-0026 결정 1이 "형식에 넣지 않은 것"으로 남긴 binding의 저장 배치를 정합니다. ADR-0026의
`ValueBinding` canonical bytes(버전 1)는 그대로 씁니다. 보호 경로 `crates/core-types`(`reserved::guides`에 확장 절 tag와
snapshot key)를 바꿉니다.

## Context

- 속성 하나의 값을 token·식으로 정하는 `ValueBinding`(아키텍처 §14.2)은 bindings crate의 메모리 모델에만 있었습니다. 텍스트
  원본·chunk·문서 레코드 어디에도 자리가 없어 binding을 만들어도 저장하고 다시 열 수 없었습니다(`DocumentRecords`에 binding
  필드가 없음, `source_v4`·`records.rs`에 binding 항목 없음).
- crate graph상 document·project·semantic-diff는 bindings crate에 의존할 수 없습니다(document → expressions만).
- 가이드·View 변수(ADR-0126)가 node·View에 붙는 국소 데이터를 subtree 확장 절·node 항목 키·snapshot 속성으로 연결한 선례가
  있습니다.
- 외부 원본 변경(편집기·Git checkout)은 열린 창에 `apply-external-snapshot` 하나로 들어옵니다(ADR-0079). 이 command가 모르는
  레코드는 창 모델에 들어가지 않아 다음 저장이 외부 변경을 덮어씁니다.

## Decision

### 1. 문서 레코드: binding은 target root node에 붙는다

- `stellar_document::binding_record::BindingRecord { id, target, value_type, owner, source }`(owner는 `Node`·`Component`).
  `DocumentRecords::bindings`(binding StableId 순)와 `DocumentModel`의 binding 표(binding id → record)를 둡니다.
- binding은 target 경로의 root인 scene node에 붙습니다. 가이드·layout record처럼 node를 지워도 모델에 남았다가 같은 id의
  node가 돌아오면 다시 보이고, 조회(`binding`, `all_bindings`, `node_bindings`)와 영속 레코드에는 target root가 살아 있는
  binding만 나옵니다. `set_binding`은 target root가 없는 node이거나 key 없는 경로이거나 node owner가 target root가 아니거나
  다른 살아 있는 binding과 target이 같으면 거부합니다.
- owner가 node(`Node`)이면 target root 자신입니다. 일반 node는 Property Drilling 경계가 아니므로(아키텍처 §14.3) 다른 node가
  binding을 소유할 의미가 없고, 다른 node가 소유하면 그 node만 지웠을 때 target은 살아 있어 binding이 레코드에 남고 소유
  node가 없는 문서가 됩니다. owner가 target 자신이면 owner를 지우는 것이 곧 target을 지우는 것이라 binding이 함께 가려집니다.
  컴포넌트 owner(`Component`)는 이 결정이 확인하지 않습니다(결정 7).
- validator(`binding_record::check_records`): id가 NIL이 아니고 문서의 다른 영속 id(node·문서·페이지·View·modifier·path
  element·View 변수·Variant)와 겹치지 않음, target root가 문서 node, node owner가 target root(`ForeignOwner`), target 경로에
  key가 있음, 같은 target에 binding 하나. source type 검사와 참조 대상 존재(orphan 판정)는 bindings 계층 몫이라 보지
  않습니다(ADR-0026 결정 1).

### 2. canonical bytes는 ADR-0026 `ValueBinding` 버전 1과 같다

- `BindingRecord::encode`·`decode`는 ADR-0026 결정 1 배치를 document crate에 다시 구현한 것입니다. 통합 시험
  (`binding_record_format`)이 `stellar_bindings::binding::ValueBinding::to_bytes`와 byte 단위로 같은지, 서로의 bytes를 읽는지
  확인합니다. 그래서 bindings 계층은 문서의 binding을 `ValueBinding::from_bytes(&record.encode())`로 그대로 읽어
  `BindingStore`를 만듭니다(두 crate가 서로 의존하지 않는 연결점).

### 3. chunk: subtree 확장 절 tag `0x03`

- `reserved::guides::SUBTREE_SECTION_NODE_BINDINGS = 0x03`. target root node가 있는 View subtree chunk의 확장 절에 binding
  record bytes를 binding id 순으로 둡니다(절 형식은 ADR-0126 결정 2). binding이 없는 subtree의 bytes는 그대로입니다. 이 tag를
  모르는 옛 reader는 모르는 tag로 거부합니다(조용히 버리지 않음). subtree 밖 node의 binding·역순은 거부합니다.

### 4. 텍스트 원본: node 항목의 선택 키 `bindings`

```yaml
bindings:                                   # binding StableId 순
  -
    id: "<binding StableId>"
    property: "0x0108"                      # 이 node 기준 속성 경로(key 16진, 끝 [index] 또는 ["key"])
    value_type: length                      # Context 원본과 같은 타입 이름
    owner: "node <StableId>"                # 또는 "component <StableId>"
    expression: "<식 root node StableId>"
    formula: "{token <StableId>} * 2"       # 리터럴 하나면 type·value(리터럴 형식, ADR-0161)
```

- 식은 ADR-0161 식 문장입니다(hex 없음). 다중 파일 원본(View·Frame 하위 파일)과 단일 View 원본이 같은 함수
  (`source_v4::binding`)를 씁니다.
- 새 의미의 새 선택 키라 파일 schema version을 바꾸지 않습니다(ADR-0126과 같은 규칙: 이 키를 모르는 이전 Stellar는 모르는
  키로 거부). binding이 없는 node 항목은 키가 없어 bytes가 그대로입니다.

### 5. 의미 diff·merge

- binding 하나 = target root node 객체의 `[0xED20] + binding id` 속성 하나(`reserved::guides::SNAPSHOT_NODE_BINDING`), 값은
  binding canonical bytes(Bytes)입니다. 범주는 `bindings`입니다(`semantic_diff::bindings::category`).
- merge는 기존 속성 단위 3-way 규칙 그대로입니다: 서로 다른 binding의 동시 편집은 다른 경로라 충돌 없음, 같은 binding을
  양쪽이 다르게 바꾸거나 한쪽이 바꾸고 한쪽이 지우면 그 경로 충돌.
- 다만 두 쪽이 같은 target 속성에 서로 다른 binding을 두면 경로는 달라도 결과가 "속성 하나에 binding 하나"를 어깁니다.
  snapshot validator가 이것을 `SnapshotViolation::DuplicateBindingTarget`으로 알리고, merge 결과 검증(XIV.10.8)이 그 속성의
  binding 변경을 되돌려 binding 경로마다 invalid-result conflict로 남깁니다. 그래서 병합 결과 문서는 언제나 문서 validator를
  통과하고, 사용자는 병합 오류가 아니라 해결할 수 있는 conflict를 받습니다. 선택 staging도 같은 validator로 이런 결과를
  거부합니다.
- 역투영(`document_records`)은 같은 속성에서 record를 다시 만들고, 경로 tail·target root가 값과 다르면 고쳐 넣지 않고
  거부합니다.

### 6. 외부 변경 반영

- `apply-external-snapshot`에 변경 tag 11(`RecordChange::Binding { id, before, after }`)을 더합니다. binding 하나가 한
  단위이고, 새로 넣은 node에 이 session에서 지운 같은 id의 binding이 모델에 남아 있으면 외부 원본에 없는 값이라 지웁니다
  (가이드와 같은 규칙). command codec version은 10입니다(그 tag가 없는 command의 bytes는 version 9와 같음).
- 모델은 같은 target 속성에 살아 있는 binding을 둘 두지 않으므로, 적용은 바뀌는 binding의 현재 record를 모두 먼저 지운 뒤 새
  값을 넣습니다. 그래서 같은 속성의 binding을 다른 id의 binding으로 바꾼 외부 원본(예: 두 브랜치가 같은 속성에 서로 다른
  binding을 만든 뒤의 checkout)과 그 undo가 id 순서와 관계없이 반영됩니다. 결과의 target 유일성은 적용 전 검사(문서
  validator)가 확인합니다.
  `RecordTarget::Binding`이 창·에이전트 분할(`partition_external`)에서 binding 단위 충돌을 셉니다.

### 7. 범위 밖

- 컴포넌트 정의 tree node의 binding(owner `Component`, target이 정의 node, source가 Component Property 하나인 연결 =
  `PropertyLink`)은 같은 record 형식이지만 이 ADR은 저장 위치를 컴포넌트 정의(정의 파일 node 항목의 `bindings`, library
  chunk)로 정하기만 하고 연결은 후속입니다. 지금 `PropertyLink`는 호출자가 넘깁니다(ADR-0133).
- binding 편집 command·CLI·MCP 입력, 최종 값 계산(binding을 scene·내보내기에 반영)은 후속입니다.

## Alternatives

- **별도 파일(`design/bindings.stellar.yaml`)**: 한 곳에 모이지만 node를 지우거나 옮길 때 다른 파일을 함께 고쳐야 하고 node
  단위 Git 병합·source span과 어긋납니다. 가이드처럼 node 항목에 둡니다.
- **owner node 항목에 둠**: Component owner·조상 owner면 binding이 target과 다른 파일로 갈 수 있습니다. target root가
  속성의 주인이라 그 node에 둡니다(owner는 필드).
- **bindings crate 타입을 document가 직접 씀**: crate graph 규칙을 깹니다. 같은 bytes 형식을 두 곳에 두고 통합 시험으로
  대조합니다.
- **binding 전체를 문서 하나의 속성 값으로**: 서로 다른 binding의 동시 편집이 늘 충돌합니다. binding마다 속성 하나입니다.
- **외부 반영이 binding 변경을 거부(fail closed)**: 외부 편집이 binding을 바꿀 때마다 창이 외부 변경 전체를 반영하지
  못합니다. 변경 tag를 더했습니다.

## Consequences

- binding이 텍스트 원본·chunk cache·의미 diff·merge·외부 반영·undo를 같은 경로로 지납니다. binding이 없는 문서의 원본·chunk·
  snapshot bytes는 그대로입니다.
- 저장된 binding의 orphan 상태(참조 대상 없음)는 저장하지 않고 열 때 bindings 계층이 다시 판정합니다(ADR-0026 결정 1).

## Compatibility

- 새 chunk 확장 절 tag(`0x03`)·새 원본 키(`bindings`)·새 command 변경 tag(11)는 이전 Stellar가 거부합니다(손실 저장 없음).
  binding이 없는 문서는 이전과 같은 bytes입니다.
- 보호 경로 `crates/core-types`: `reserved::guides::{SUBTREE_SECTION_NODE_BINDINGS, SNAPSHOT_NODE_BINDING}` 추가.
- command codec version 10. history journal은 header의 codec version으로 모르는 tag를 담은 journal의 복원만 포기합니다
  (ADR-0079).
- 공개 Rust API: `stellar_document::binding_record`, `DocumentRecords::bindings`, `DocumentModel::{binding, all_bindings,
  node_bindings, set_binding, remove_binding}`, `DocumentViolation::Binding`, `BindingViolation`(`ForeignOwner` 포함),
  `SnapshotViolation::DuplicateBindingTarget`, `SubtreeSections::bindings`,
  `guides::persist::encode_sections(&SubtreeSections)`(시그니처 변경), `SectionError::{Binding, ForeignBinding}`,
  `stellar_semantic_diff::bindings`, `SnapshotError::BindingTargetMissing`, `RecordChange::Binding`,
  `RecordTarget::Binding`, `EditContext::{set_binding, remove_binding}`. `DocumentRecords`·`SubtreeSections` struct
  literal에 `bindings` 필드가 늘었습니다.

## Performance

- 저장·열기·snapshot은 binding 수에 선형이고, binding이 없으면 확장 절 확인 하나입니다. 모델의 `set_binding` target 중복 검사는
  살아 있는 binding 수에 선형입니다(편집 command가 생기면 target 색인으로 바꿀 수 있음). 성능 예산 값은 바꾸지 않았고 기준 장비
  실측은 하지 않았습니다.

## Security

- binding decoder는 ADR-0026 규칙(길이 확인 후 할당, 잉여 bytes·모르는 tag 거부, 재인코딩 일치)을 따르며 panic하지 않습니다.
  모든 잘림 위치를 거부하는 시험이 있습니다. 원본 식은 ADR-0161 parser 상한을 따릅니다.

## Migration

없습니다. binding은 새 선택 데이터이고, 없으면 binding이 없는 것입니다.

## 개정(2026-12-01, 반박 검토 반영)

- **외부 반영 순서(결정 6)**: 처음 구현은 binding 변경을 id 순으로 하나씩 넣어, 같은 속성의 binding을 다른 id로 바꾼 변경이
  한쪽 id 순서에서는 반영이, 다른 쪽에서는 undo가 "같은 target 속성에 binding이 이미 있습니다"로 실패했습니다(열린 창이
  Git checkout의 binding 교체를 반영하지 못함). 바뀌는 binding을 모두 먼저 지우고 넣도록 고쳤습니다.
- **같은 속성의 두 binding 병합(결정 5)**: 처음 구현은 경로가 달라 clean으로 합쳐졌고, 결과 문서는 문서 validator가 거부해
  병합 오류가 되었습니다. snapshot validator 위반과 invalid-result conflict로 바꿨습니다.
- **node owner(결정 1)**: 처음 validator는 node owner가 문서 node이기만 하면 받아, target이 아닌 owner node를 지우면 binding만
  남아 문서 검증이 실패했습니다. node owner를 target root 자신으로 정했습니다. 이 형식으로 저장된 binding은 이 묶음 전에는
  없었으므로 옮길 데이터는 없습니다.

## 개정(2026-12-01, 정의 tree node Binding 연결)

- **결정 7.** 후속으로 둔 컴포넌트 정의 tree node의 Binding 저장을 ADR-0165 결정 1이 연결했습니다. 메모리는
  `ComponentEntry::bindings`와 `ComponentLibrary::{set_binding, remove_binding}`이고, component library bytes에는 entry 뒤
  확장 절(tag `0x01`)로, 컴포넌트 정의 파일에는 node 항목의 선택 키 `bindings`(결정 4와 같은 표기)로 둡니다. 의미 snapshot은
  결정 5와 같은 속성을 정의 node 객체에 두고, 컴포넌트 역투영과 컴포넌트 원본 merge driver가 그 속성에서 Binding을
  되살립니다. owner는 그 컴포넌트(`Component`)만 받고(정의 tree 안에서는 컴포넌트가 Property Drilling 경계), target root는 그
  정의 tree node입니다. Binding이 없는 컴포넌트·library의 bytes는 그대로입니다.
- 정의 node Binding에서 `PropertyLink`(ADR-0133)를 만드는 일은 ADR-0163이 내보내기·조회에 연결했습니다. 편집 command는 여전히
  후속입니다.

## 개정(2026-12-01, ADR-0163): 결정 7의 최종 값 계산

- 결정 7이 후속으로 둔 "최종 값 계산(binding을 scene·내보내기에 반영)"을 ADR-0163이 정합니다. 저장된 scene node binding은
  프로젝트 기본 Target Profile 환경으로 평가해 render(PNG·SVG)·web·native 내보내기·조회에 반영하고, 평가가 실패하면
  binding 없는 값으로 그리고 `binding-evaluation-failed`로 알립니다(ADR-0163 결정 3·5).
- 캔버스(runtime)는 아직 Binding 결과를 넘기지 않아 binding target에 `binding-not-evaluated` 기록만 남깁니다(ADR-0163 결정 4).
  binding 편집 command·CLI·MCP 입력은 여전히 이 결정 밖입니다.
- 컴포넌트 정의 tree node binding 가운데 연결(`PropertyLink`)이 아닌 식 binding은 아직 평가하지 않습니다. 인스턴스 안 그
  정의 node는 정의 값으로 그리고 `binding-not-evaluated`로 알립니다(ADR-0163 결정 1).
