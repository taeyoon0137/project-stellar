# ADR-0163: 노드 최종 값 규칙, Binding 평가 오류 대체, 내보내기 Target Profile 환경

## Status

Accepted (2026-12-01). ADR-0084 결정 5(View Variant는 표시 patch만 적용하고 나머지는 셈)를 개정하고(ADR-0084 개정 절),
ADR-0133 결정 3(Detach의 Property override 반영)의 규칙 위치를 옮기고, ADR-0159 결정 4가 범위 밖으로 둔 내보내기의 Target
Profile 해석을 정합니다(ADR-0159 개정 절). ADR-0162 결정 7이 후속으로 둔 최종 값 계산(binding을 화면·내보내기에 반영)을
정합니다(ADR-0162 개정 절). 저장 형식과 보호 경로는 바꾸지 않습니다. 반박 검토 1차·2차 보완은 끝의 개정 절에 있습니다.

## Context

- **경로마다 다른 값(앞 점검 I18).** 같은 인스턴스가 경로마다 다른 값이었습니다.
  - 캔버스·render(scene 변환): 인스턴스 payload의 Property override를 읽지 않고 정의 값을 진단 없이 그렸습니다. View
    Variant는 표시 여부 patch만 적용하고 나머지는 개수만 셌습니다.
  - export-web: override가 있는 인스턴스를 `unsupported-component-instance`로 거부했습니다.
  - Detach: 연결(`PropertyLink`)이 주어지면 commands 안의 함수로 payload에 따로 썼습니다.
  - 프리뷰: binding과 Variant를 따로 평가했습니다.
  - 시작점 58976e04에서 재현 시험을 돌렸습니다. 인스턴스에 color override를 넣은 scene 변환은 skip 기록 없이 정의 값을
    그렸습니다(`zz_repro_instance_override_is_not_silently_drawn` 실패, `skipped={}`).
- **평가 오류 규칙 없음(앞 점검 I20).** 명세는 끊어진(orphan) binding만 "대상 Property의 선언 기본값"으로 그립니다(아키텍처
  §14.4). 살아 있는 binding이 평가 중 실패할 때(0으로 나누기 등)는 규칙이 없었습니다.
  - bindings scheduler는 오류를 node 값으로 남겼습니다.
  - 프리뷰는 오류를 "값 없음"으로 바꾼 뒤 Variant 값을 `or_insert`로 넣어, 실패한 binding이 같은 속성의 Variant 값을
    가렸습니다. 시작점 재현 시험 `zz_repro_failing_binding_hides_variant_value`가 실패했습니다.
- **저장한 binding이 화면에 없음.** ADR-0162로 binding을 저장·diff·merge할 수 있지만, 화면과 내보내기 값에는 반영되지
  않았습니다.
- **profile이 있으면 내보내기 거부.** 내보내기가 저장된 Target Profile을 해석하지 않았습니다. 그래서 profile 항목이 하나라도
  있으면 web은 `unsupported-target-profile`, PNG·SVG는 `RegistryUnavailable`(확인 필요)이었습니다(ADR-0159 결정 4 범위 밖).
- **crate 제약.** document는 expressions에만, bindings는 expressions에만 의존합니다. scene은 commands·document·layout에, ops는
  bindings·prototype 없이 의존합니다. 속성 registry 쓰기(`write_property`, `PropertyValue`)는 commands에 있습니다. Context
  경로표를 만드는 함수(`prototype::context::context_graph`)는 prototype에 있습니다.

## Decision

### 1. 최종 값 규칙은 document 한 곳(`component::final_values`)

- **scene node 층**: 저장 값 → View Variant 속성 patch → 살아 있는 Binding 값 순서입니다.
  - Binding 값이 같은 속성의 Variant 값을 이깁니다.
  - Binding 평가가 실패하면 binding 값이 없는 것으로 보고 아래 층을 씁니다(결정 3).
- **인스턴스 안 정의 node 층**: 정의 node 저장 값 → 연결된 Property의 인스턴스 override입니다.
  - 연결(`PropertyLink`)은 owner가 컴포넌트이고 target이 속성 하나이며 source가 Component Property 참조 하나뿐인
    binding입니다(`PropertyLink::from_record`, ADR-0162 결정 7).
  - IX.2.3 규칙(`check_override`: 선언·공개·타입·직접 접근)을 지키는 직접 override만 씁니다. chain 마지막 인스턴스의
    override를 씁니다(nested 인스턴스는 정의에 저장된 그 인스턴스 payload).
  - override가 없으면 정의 node 저장 값 그대로입니다(희소 override, §15.1). Detach의 기존 규칙과 같습니다.
  - 연결이 아닌 정의 node binding(식 binding: Property 값 계산, Context·토큰 읽기 등)은 아직 평가하지 않습니다. 그
    target은 정의 값으로 그리고 `binding-not-evaluated`입니다(진단의 node는 바깥 scene 인스턴스, 정의 node는 그 target
    root). 정의 binding record를 `PropertyLinks::from_records`에 넘기면 연결과 이 binding으로 나뉩니다. 평가하려면
    인스턴스의 Property 값을 Context로 둔 정의 tree 평가가 필요해 후속입니다.
- 두 층 묶음은 겹치지 않습니다. Variant patch와 scene Binding은 scene node를, override는 정의 node를 가리킵니다(§16
  "Nested Component 내부 변경은 Property·Drilling·Slot만").
- `PropertyLink`는 이 모듈로 옮겼습니다. `stellar_commands::detach::PropertyLink`와 runtime `canvas::instance::PropertyLink`
  경로는 재노출로 그대로입니다.
- **경로가 부르는 함수는 셋입니다.** scene node(인스턴스 포함)는 `apply_scene_values`, 인스턴스 안 node(가상 정의
  node·Slot content)는 `apply_expanded_values`, scene 인스턴스의 반영할 곳 없는 override는 `instance_unapplied`입니다.
  layout이 값을 읽는 자리(scene 인스턴스가 배치하는 정의 root, Slot content)는 `layout_reads` 하나가 정합니다. scene
  변환·web 투영·조회가 같은 함수를 부르므로 같은 값과 같은 진단입니다.
- **반영하지 못한 값**(`UnappliedValue`)은 같은 이유 code로 모든 경로가 냅니다.

| 이유 | code |
|---|---|
| override한 Property를 쓰는 정의 node 속성 연결이 없음 | `unlinked-override` |
| override가 Property 규칙(선언·공개·타입·직접 접근)을 어김 | `invalid-override` |
| 속성 registry가 값을 쓰지 못함(속성 없음·타입·범위·null) | `unwritable-value` |
| 경로가 속성 하나(key 하나, tail 없음)가 아님 | `unsupported-value-path` |
| layout이 읽는 속성인데 layout 전 반영을 아직 잇지 않음(결정 4) | `layout-input-value` |
| Binding 평가 실패(대체 규칙 적용, 서로를 읽는 순환 포함) | `binding-evaluation-failed` |
| 호출자가 Binding을 평가하지 않음(Binding 결과 입력 없음, 결정 4), 아직 평가하지 않는 정의 node 식 binding | `binding-not-evaluated` |

### 2. 값 쓰기는 commands 속성 registry 하나

- document는 `ValueRegistry` trait(쓰기·layout 입력 판정·읽기)만 둡니다. 구현은 commands의
  `detach::RegistryValues` 하나입니다.
  - 쓰기: `registry_value`(단위 유지 변환)와 `write_property`. `SetProperty`와 같은 경로입니다. Text 본문은 본문 교체로
    씁니다.
  - layout 입력: registry 무효화 class에 layout이 있는 속성, 표시 여부, Text 본문입니다.
  - 읽기: registry 값을 같은 단위의 `TypedValue`로 바꿉니다.
- scene 변환, web·native 투영, 조회, Detach가 이 구현을 씁니다. 시험
  `registry_values_write_like_set_property_and_read_back_the_same_units`가 `SetProperty` 쓰기와 같은 record가 되는지
  봅니다.
- 앞 점검은 `registry_value`·`write_linked_value`를 document 쪽으로 옮기자고 했습니다. `PropertyValue`·`write_property`가
  commands 타입이라 옮기려면 document에 두 번째 payload 쓰기 경로가 필요해 그렇게 하지 않았습니다(Alternatives).

### 3. 살아 있는 Binding의 평가 오류는 대체 값과 진단

- bindings scheduler(`BindingEvaluator`)에서 `Producer::Binding`의 평가가 실패하면 target 값은 다음 순서의 대체 값입니다.
  실패는 `BindingFailure { binding, error, fallback }`로 남습니다.
  1. target의 **선언 기본값**(orphan과 같은 값, §14.4). `with_orphans`가 받은 선언 기본값 가운데 참조 없는 닫힌 식만
     씁니다. 참조가 있는 기본값은 의존 간선이 없어 증분 재평가가 따라가지 못하기 때문입니다.
  2. **binding 없는 값**: source 제공자가 그 target 속성에 준 저장 값입니다.
  3. 둘 다 없으면 값은 오류로 남습니다(읽는 binding도 dependency 오류).
- 읽는 binding은 대체 값으로 계산합니다. 마지막 정상 값은 쓰지 않습니다(§14.4와 같은 원칙). 입력이 고쳐지면 증분
  재평가가 실패 기록을 지웁니다.
- 최종 값 층에서는 선언 기본값만 binding 값입니다. 그 밖의 실패는 binding 값이 없어 Variant patch나 저장 값을 쓰고,
  `binding-evaluation-failed` 진단을 남깁니다.
- 프리뷰(`PresentationPreview`)도 같은 규칙입니다. 실패한 binding이 Variant 값을 가리지 않고, 실패는
  `binding_failures()`로 남습니다.
- **평가 graph를 만들지 못하는 구조 오류**도 그 binding의 평가 실패입니다. View 전체를 거부하지 않습니다
  (`evaluate_scene_bindings`).
  - binding cycle: cycle 위 binding만 실패(값 없음)로 두고 빼낸 뒤 나머지를 다시 평가합니다. 뺀 binding의 target은
    binding이 없는 속성이 되므로, 그 target을 읽는 binding은 binding 없는 값(저장 값)을 읽습니다. 실패 대체 값과 같은
    값입니다.
  - 그 밖의 구조 오류(Context 해석·graph 구성): 범위 안 binding이 모두 실패입니다.
  - 문서 계층(`set_binding`)은 cycle을 검사하지 않습니다. 원본 텍스트를 손으로 고치거나 병합하면 cycle이 생길 수 있어,
    평가 쪽이 이 규칙으로 받습니다.

### 4. scene 변환

- `SceneSourceOptions::values`(Binding 결과·연결)를 받습니다. 쓰기는 `RegistryValues`입니다.
- **scene node**(인스턴스 포함)
  - 표시 여부 patch는 지금처럼 layout과 함께 반영합니다.
  - 나머지 Variant 속성 patch와 Binding 값은 node record에 얹습니다. 인스턴스 record는 공통 필드(표시 여부·잠금·이름)만
    registry 속성이라, 인스턴스를 대상으로 한 다른 값은 `unwritable-value`입니다. 표시 여부 Binding은 아래 layout 입력
    규칙으로 `layout-input-value`입니다.
  - layout 계산은 변환 전에 저장 모델로 하므로, layout이 읽는 속성(크기·표시 여부·Text 본문 등)은 아직 얹지 않고
    `layout-input-value`입니다. layout이 최종 값을 읽게 하는 일은 layout 코드를 맡은 쪽의 후속입니다.
- **가상 node**
  - 연결된 override를 얹습니다. 배치를 받는 정의 root의 layout 입력(크기)은 인스턴스 상자라 얹지 않습니다.
  - 그 밖의 정의 node는 layout이 읽지 않으므로 크기도 얹습니다.
  - 인스턴스 소유 scene node(Slot content)는 scene node 층입니다.
  - 연결이 아닌 정의 node binding의 target은 `binding-not-evaluated`입니다(결정 1).
- **Boolean operand**
  - operand는 source에 넣지 않지만(host 결과에 흡수) scene node이므로 같은 값 층(`apply_scene_values`)을 얹은 payload로
    host 결과의 operand geometry를 만듭니다. Binding·Variant로 얹은 반경은 같은 반경을 저장한 결과와 같습니다.
  - layout 입력 속성(크기 등)도 scene node 규칙 그대로 얹지 않고 `layout-input-value`입니다. operand는 layout에서
    `display: none`이라 layout이 그 크기를 읽지 않지만, 조회·Variant 셈과 같은 함수·같은 code를 내려고 규칙을 나누지
    않았습니다.
  - operand는 source에 없으므로 반영하지 못한 operand 값은 결과를 그리는 host의 `UnappliedValue` 기록입니다(진단의
    node는 operand). geometry를 만들지 못해 operand가 빠지면(기존 skip 기록) 그 operand의 값 진단은 남기지 않습니다.
  - operand 값 층이 바뀌면 `scene_edits`가 host를 다시 변환합니다(값 층이 바뀐 node와 같은 operand 규칙).
- **반영하지 못한 값**
  - 그 node는 그리고, `SkipReason::UnappliedValue`(code `unapplied-value`, `drawn()`이 참)로 기록합니다. 기존 skip
    기록과 같은 증분 기록 경로입니다. source에 넣은 node에만 기록하고, 인스턴스는 자기 값 층과 override 진단을 한
    기록으로 남깁니다.
  - 자세한 목록은 같은 변환을 한 번 더 하는 `unapplied_values`가 냅니다.
- `unapplied_variant_patches`는 구조·slot patch와, node에 얹지 못하는 속성 patch의 수입니다.
- **평가하지 않은 binding**: `SceneSourceOptions::values.bindings`가 `None`이면 호출자가 Binding을 평가하지 않은
  것입니다. 문서에 저장된 scene node binding의 target은 저장 값(Variant 값이 있으면 그 값)으로 그리고
  `binding-not-evaluated`로 기록합니다. 평가한 호출자는 binding이 없어도 빈 결과(`Some`)를 넘깁니다. 그래서 Binding
  결과를 아직 넘기지 않는 캔버스도 다른 값을 조용히 그리지 않습니다.
- **증분 반영**
  - Variant 전환, Binding 결과 변경, 연결 변경은 change set에 없습니다.
  - `scene_edits`는 마지막 값 입력의 사본(표시 여부 Boolean patch 밖의 Variant 속성 patch, Binding 결과, 연결, 평가하지
    않은 binding)과 이번 입력을 값으로 비교합니다(`ValueState`).
    - 같으면 색인·지문을 다시 만들지 않고, 문서가 바뀐 node(change set의 바뀐·삽입·삭제 node)의 Variant 셈만 다시
      합니다. 그래서 값 층이 그대로인 편집에서 Variant patch·Binding 수에 비례하는 일은 비교 한 번입니다.
    - 다르면 처음부터 만들고, node별 값 층 지문(`SceneValueIndex::marks`)이 바뀐 node만 다시 변환합니다. 연결이 바뀌면
      View의 인스턴스를 모두 다시 변환합니다(연결은 인스턴스 안 정의 node 값을 바꾸고, 컴포넌트 정의와 함께 드물게 바뀜).
  - 속성 registry 쓰기(`RegistryValues::write`)는 새 값을 다 검사한 뒤에만 대입하므로 record를 복제하지 않습니다. Variant
    셈은 node마다 record를 한 번 복제해 그 사본에 차례로 씁니다.

### 5. 환경 입력은 프로젝트 기본 Target Profile

- `ops::node_values::project_profile`이 `stellar.yaml`의 기본 profile(`default_target_profile`)을 내장 registry
  catalog(`builtin::catalog`)로 해석합니다.
- 그 profile 환경 값(`platform`·`os_version`·`api_level`)이 Binding 평가 환경입니다. profile이 없으면 profile 없음(generic)
  환경입니다.
- 해석할 수 없는 경우는 지금처럼 진단입니다.
  - 현재 형식 profile이 없고 옛 형식 항목만 있음(ADR-0159 결정 4: 옛 항목은 profile이 아님): web 오류
    `unsupported-target-profile`, render 확인 필요(`ProfileNotValidated`). native는 대상의 내장 profile을 쓰므로 영향이
    없습니다.
  - pin한 registry release를 모름: web 오류 `target-profile-registry-unavailable`, render 확인 필요.
- **render(PNG·SVG)**
  - profile key는 기본 profile id입니다(없으면 `base`).
  - 해석했으면 검사한 profile(`Validated`)입니다. CPU target·SVG writer가 그리는 요소는 registry 1에서 모든 profile이
    지원(Native)하므로 요소 진단은 없습니다.
  - 그리는 효과 가운데 registry 표가 profile마다 다르게 정한 drop shadow·layer blur는 capture node마다 그 profile 상태로
    진단합니다(`export_view::effect_findings`). Native는 진단이 없고, Approximated·Deprecated는 참고, Unsupported·미등록은
    확인이 필요한 진단입니다(preflight 규칙). 예: Android API 27의 layer blur는 Unsupported라 확인 필요입니다. scene이 그리는
    효과는 이 둘뿐입니다. pin한 표를 읽지 못하면 검사하지 못한 profile입니다.
  - profile이 없으면(generic 환경) 진단이 없습니다.
- **web**: 기본 profile을 쓰면 선택 root에 정보 진단 `target-profile`을 냅니다.
- **native**: 지금처럼 대상의 내장 profile(iOS·macOS 26.0, Android API 35)이고, 값도 그 환경으로 평가합니다.
- Target Profile별 Context override(`ProfileOverrideSet`)는 저장 위치가 없어 적용하지 않습니다. Context는 문서 Context입니다.
- 토큰 registry는 제품 경로에 아직 연결되지 않아 비어 있습니다. 그래서 토큰을 읽는 Binding은 결정 3을 따릅니다.

### 6. crate 의존: ops → prototype

- scene Binding 평가(Context 경로표 포함)는 프리뷰가 쓰던 코드를 `prototype::presentation::evaluate_scene_bindings`로
  내었습니다.
- render·web·native·조회는 `ops`에서 이 함수를 씁니다(`ops::node_values::view_values_with_tokens`). 새 edge는 ops → prototype이고
  `crate_graph.rs`와 의존 그림에 적었습니다.
  - prototype은 core-types·expressions·document·bindings에만 의존하므로 순환이 없습니다.
  - ops의 도달 집합에는 prototype 하나가 더해집니다. 이전에는 prototype에 의존하는 crate가 없었습니다. prototype의 normal
    의존(core-types·expressions·document·bindings)에는 ops가 이미 닿으므로(bindings·expressions는 integrity를 거침) 그
    밖은 늘지 않습니다. `cargo xtask validate-crate-graph`가 금지 도달 없이 통과합니다.
- scene은 새 의존이 없습니다. 규칙은 document에 있고, 쓰기는 이미 의존하는 commands에 있으며, Binding 결과는 입력으로
  받습니다.
- binding이 읽는 다른 속성 값과 실패 대체 값은 ops가 문서 저장 값(속성 registry 읽기)으로 줍니다. 프리뷰는 주지 않으므로
  다른 속성을 읽는 binding은 결정 3의 오류 경로입니다(지금과 같음).

### 7. 경로별 진단 처리(같은 code)

- **캔버스(scene)**: `SkipReason::UnappliedValue` 기록입니다. node는 그립니다.
- **render(PNG·SVG)**: 확인이 필요한 사전 진단(`ConfirmationRequired`, `accept_issues`로 진행)입니다. 문장은
  `<code>: <설명>`입니다. binding cycle도 그 binding의 실패라 확인하면 그립니다.
- **web·native**: 오류 진단입니다(HTML·소스 없음). fail-closed 출력입니다.
- **조회**: `query::node_values`가 얹은 값(출처 `variant`·`override`·`binding`)과 반영하지 못한 값을 냅니다. 그 node가
  target인 읽지 못한 binding record도 render·web처럼 `binding-evaluation-failed`로 냅니다(`ViewValues::unreadable_on`).

## Alternatives

- **registry 쓰기를 document로 옮김(앞 점검 제안)**: document에 Frame·Shape·Image 속성 쓰기를 다시 구현해야 합니다.
  `SetProperty`와 두 쓰기 경로가 생겨 결과가 갈릴 수 있습니다. trait 하나와 구현 하나로 대신했습니다.
- **document와 bindings 사이의 새 crate**: 새 crate가 Context 경로표를 만들려면 prototype의 `context_graph`를 옮기거나
  복제해야 합니다. 그 함수는 프리뷰 세션 등 다른 곳도 씁니다. prototype은 문서·binding 위의 순수 계산 crate이고, 이미
  평가 코드가 있어 그대로 다시 썼습니다. 이름이 맞는 crate로 나누는 일은 Context 경로표의 주인을 함께 정할 때
  합니다.
- **ops → bindings만 더하고 Context 없이 평가**: Context를 읽는 binding이 늘 실패합니다. 프리뷰와 다른 평가가 됩니다.
- **오류 때 마지막 정상 값**: §14.4가 금지합니다(저장하지도 쓰지도 않음).
- **오류 때 타입의 안전값**(손상 기본값과 같은 규칙): 아무도 고르지 않은 값(투명색, 0)을 그립니다. binding 없는 값은
  binding을 만들기 전 사용자가 보던 값이라 덜 놀랍습니다.
- **오류를 그대로 전파(이전 동작)**: 한 binding의 실패가 읽는 binding 전체를 오류로 만들고, 프리뷰는 Variant 값까지
  가렸습니다.
- **layout 입력 값도 변환에서 얹음**: layout 상자(저장 값)와 그린 크기가 달라집니다. layout이 최종 값을 읽기 전까지
  진단으로 둡니다.
- **render에서 반영하지 못한 값을 빠진 node(`SkippedNodes`)로 거부**: node는 그렸으므로 빠진 node가 아닙니다. 확인
  필요로 두었습니다.

## Consequences

- **고쳐진 것**: 연결이 있으면 캔버스·render·web·native·조회·Detach가 같은 함수와 같은 registry 쓰기로 같은 override
  값을 씁니다. 연결이 없으면 모든 경로가 같은 code로 알립니다. 정의 값으로 조용히 그리지 않습니다.
- **연결 데이터**: 컴포넌트 정의에 저장한 연결(owner 컴포넌트 binding, ADR-0165 결정 1)을 render·web·native·조회에 넘깁니다.
  연결이 없는 Property의 override가 있는 인스턴스의 영향은 다음과 같습니다.
  - PNG·SVG: `accept_issues`가 필요합니다.
  - web·native: `unlinked-override`(규칙 위반이면 `invalid-override`)로 실패합니다.
  - `ops::node_values::view_values_with_tokens`는 `PropertyLinks::from_records`에 정의 binding 전체를 넘깁니다. 그래서 연결이 아닌 식
    binding은 `binding-not-evaluated`가 됩니다(결정 1).
- **캔버스**: runtime은 아직 Binding 결과·연결을 넘기지 않습니다(`values: Default`). 그래서 캔버스에는 Variant 속성 patch만
  얹습니다. override와 문서의 scene node binding target은 `UnappliedValue` 기록(`unlinked-override`·
  `binding-not-evaluated`)이라 다른 값을 조용히 그리지는 않지만, 내보내기와 값은 다릅니다. runtime은 지금 이 기록을 화면에
  내지 않습니다. runtime이 `ops::node_values::view_values_with_tokens`(또는 같은 입력)를 넘기는 일은 통합 확인 항목입니다.
- **layout 입력 값**: Variant·Binding·root override의 크기·표시 여부 값은 아직 반영하지 않습니다. layout 코드가 최종 값을
  읽어야 합니다.
- **무효화**: binding·token·Context 편집이 scene을 무효화하려면 다음 두 가지가 필요합니다.
  - binding 편집 command가 target node 변경을 change set에 기록해야 합니다.
  - 호출자가 새 Binding 결과를 넘겨야 합니다. 그러면 `scene_edits`가 값 지문으로 그 node를 다시 변환합니다.
- **조회**: `query::node_values`의 CLI·MCP 출력 연결은 아직 없습니다.
- **효과 capability**: render는 그리는 drop shadow·layer blur를 profile 상태로 진단합니다. 속성 path가 없는 node 수준
  진단입니다(registry 표가 path 단위 규칙을 두지 않음).
- **토큰 registry**: 제품 경로에 연결되지 않았습니다.
- 위 캔버스의 Binding과 토큰 항목은 [ADR-0219](ADR-0219-resolve-project-tokens-in-one-place.md)가 대신합니다.

## Compatibility

- 파일·chunk·원본 형식은 바뀌지 않습니다. writer를 바꾸지 않아 같은 모델은 같은 bytes입니다.
- 공개 Rust API
  - 새 module `stellar_document::component::final_values`, `instance::placed_frame`.
  - `PropertyLink`를 옮기며 `PartialOrd`·`Ord`·`Hash`를 더했습니다.
  - `stellar_commands::detach::RegistryValues`.
  - `SceneSourceOptions::values`가 새 field입니다. `..Default::default()` 없는 struct literal은 field를 더해야 합니다
    (runtime 세 곳을 고침).
  - `SkipReason::UnappliedValue`, `SkipReason::drawn`, `stellar_scene::document::unapplied_values`.
  - `BindingEvaluator::{failure, failures}`, `BindingFailure`, `FailureFallback`.
  - prototype의 `evaluate_scene_bindings`, `SceneBindingInputs`, `model_bindings`, `environment_from_codes`,
    `PresentationPreview::binding_failures`.
  - ops의 `node_values` module, `query::{node_values, NodeFinalValues, FinalValue}`.
  - 반박 검토 1차 보완으로 더하거나 바꾼 것
    - `final_values::{AppliedValues, apply_scene_values, apply_expanded_values, layout_reads, expanded_record,
      has_expanded_values}`, `UnappliedReason::NotEvaluated`.
    - `SceneValueIndex::build`가 평가하지 않은 binding 목록 인자를 받습니다(넷째 자리, 없으면 빈 iterator).
    - `evaluate_scene_bindings`는 `Result`가 아니라 결과를 바로 돌려줍니다(구조 오류도 binding 실패).
      `PresentationError`의 `Display`는 Debug 출력이 아닌 문장입니다.
    - `FinalValue::chain`(정의 node 값의 인스턴스 chain).
  - 반박 검토 2차 보완으로 더하거나 바꾼 것
    - `PropertyLinks::unevaluated`. `PropertyLinks::from_records`는 owner가 컴포넌트인 record만 받고, 연결이 아닌 record를
      평가하지 않는 binding으로 모읍니다(이전에는 버림). `is_empty`는 둘 다 없을 때 참입니다.
    - `ops::node_values::ViewValues::unreadable_on`.
- 동작이 바뀐 곳
  - 실패한 binding producer의 scheduler 값은 대체 값이 있으면 그 값입니다(이전에는 `Err`).
  - 프리뷰 값 trace는 scene binding이 실패한 경우에만 바뀝니다(이전 `null` 항목 → Variant 값 또는 항목 없음).
  - binding cycle이 있는 View는 render·web·조회·프리뷰가 View 전체 오류를 내지 않고 그 binding의 실패로 냅니다.
  - Binding 결과를 넘기지 않는 scene 변환(캔버스)은 문서의 scene node binding target에 `UnappliedValue` 기록을
    남깁니다.
  - 인스턴스 scene node를 대상으로 한 값은 scene·render·조회에서도 얹거나 진단합니다(이전에는 web만 오류).
  - render는 기본 profile에서 그리는 drop shadow·layer blur를 profile 상태로 진단합니다(Unsupported면 확인 필요).
  - Boolean operand의 Variant 속성 patch·Binding 값이 host 결과에 반영되고, 반영하지 못한 값은 host 기록과 render 확인
    진단입니다(이전에는 저장 값으로 진단 없이 그림).
  - 조회는 그 node가 target인 읽지 못한 binding을 `binding-evaluation-failed`로 냅니다.
- web 진단 code
  - override 때문에 `unsupported-component-instance`를 내지 않습니다. 새 code는 결정 1 표의 code와 `target-profile`,
    `target-profile-registry-unavailable`입니다.
  - `unsupported-target-profile`은 옛 형식 항목만 있을 때로 좁혔습니다.
  - CLI 시험 하나의 기대 code를 `invalid-override`로 바꿨습니다. golden 파일은 바뀌지 않았습니다.
- render 확인 필요 진단에 반영하지 못한 값이 더해집니다. 기본 profile이 있으면 profile key가 그 id입니다.

## Performance

- 처음 변환은 Variant 속성 patch와 Binding 결과를 한 번 훑어 node별 색인과 지문을 만듭니다(patch·binding 수에 비례).
  `scene_edits`는 값 입력을 마지막 사본과 비교해, 같으면 색인·지문을 그대로 쓰고 바뀐 문서 node의 Variant 셈만 다시
  합니다(결정 4). 값 층이 없는 node는 hash 조회 한 번입니다. 값을 얹는 node만 record를 복제해 씁니다.
- Boolean host는 operand마다 값 층을 hash로 한 번 찾고, 값 층이 있는 operand만 record를 복제해 씁니다. 따로 재지
  않았습니다.
- 내보내기·조회는 View subtree node 목록을 한 번 더 훑습니다. binding이 있을 때만 Binding을 평가합니다. 반영하지 못한
  값이 있을 때만 변환을 한 번 더 합니다.
- Variant 전환 재생을 쟀습니다. 성능 예산 값은 바꾸지 않았고 gate 판정은 하지 않았습니다.
  - 재생 파일: `cargo xtask replay record variant-change --cache warm|cold`(가시 2만 fixture, event 1,000개).
  - 명령: 시작점 58976e04와 이 결정 코드(1dd3ed4f)의 release `xtask replay run`을 같은 재생 파일로 번갈아 3회
    돌렸습니다.
  - 다른 묶음의 빌드가 함께 돌아 load average가 38에서 12로 내려가는 동안 쟀습니다.
  - 두 빌드의 scene semantic hash는 모두 같습니다(`56e00282…`).

| 회차(load average 1분) | 시작점 warm p50 / p99 | 이 결정 warm p50 / p99 | 시작점 cold p50 / p99 | 이 결정 cold p50 / p99 |
|---|---|---|---|---|
| 1(38.2 → 29.4) | 26.5 / 54.1 ms | 21.4 / 30.4 ms | 23.8 / 56.1 ms | 20.9 / 34.8 ms |
| 2(20.7 → 17.7) | 22.7 / 33.5 ms | 19.6 / 25.2 ms | 19.3 / 45.5 ms | 19.3 / 23.5 ms |
| 3(12.0 → 14.3) | 21.0 / 35.7 ms | 20.8 / 29.6 ms | 21.7 / 35.5 ms | 20.7 / 53.3 ms |

- 표준 Variant 전환 재생은 표시 patch만 바꿉니다. 그래서 이 측정은 값 층 색인·지문 비용을 봅니다. 늘어난 것은 보이지
  않습니다. 차이는 부하 변동 범위 안입니다. 매 회차 시작점을 먼저 돌려 시작점이 부하가 높은 쪽에 놓였으므로, 이 표는
  "이 결정이 빠름"의 근거가 아니고 "늘지 않음"만 보입니다.
- 속성 patch를 얹는 Variant의 편집 비용은 반박 검토 1차 보완에서 따로 쟀습니다(개정 절).
- 계약(p50 5 ms, 단일 10 ms) 밖인 것은 이전과 같습니다. 판정은 측정 gate를 맡은 쪽 몫입니다.

## Security

- 새 입력 경로가 없습니다. Binding 평가는 기존 bytecode VM과 기본 평가 한도(`EvalLimits::DEFAULT`)를 씁니다. 파일·
  네트워크에 접근하지 않습니다. Target Profile은 이미 검증해 읽은 `stellar.yaml` 모델을 내장 catalog로만 해석합니다.

## Migration

없습니다. 저장 데이터는 바뀌지 않습니다. `SceneSourceOptions`를 field 전부로 만드는 코드는 `values: Default::default()`를
더합니다.

## 개정(2026-12-01, 반박 검토 1차)

반박 검토가 여덟 가지를 지적했습니다. 모두 재현하거나 코드로 확인한 뒤 고쳤고, 위 결정 본문을 그에 맞게 고쳤습니다.

- **인스턴스 scene node의 값(반드시).** scene 변환이 인스턴스 node의 값 층을 건너뛰어, 인스턴스를 대상으로 한 Binding
  값·평가 실패를 캔버스·PNG·SVG·조회가 진단 없이 버렸고 web만 오류로 거부했습니다. 시작점 f47d9577에서 새 시험
  `instance_binding_values_have_the_same_code_in_every_path`가 실패했습니다(PNG가 확인 없이 준비됨). 이제 인스턴스도
  scene node 값 층을 얹고(결정 4), 인스턴스 → 정의 node 값 조합을 함수 셋으로 모았습니다(결정 1). 조회는 nested
  인스턴스 chain까지 펼친 정의 node 값을 냅니다. 정의 root의 layout 판정(조회는 root id, scene은 배치 유무로 달랐음)도
  `layout_reads` 하나입니다.
- **binding cycle(권장).** 저장된 binding에 cycle이 있으면 PNG·SVG는 `accept_issues`로도 거부했고(Debug 출력 문장), web·
  조회는 View 전체가 실패했습니다. 시작점에서 새 시험 `a_binding_cycle_fails_only_its_bindings_and_the_view_still_exports`가
  `Rejected("…Scheduler(Cycle(…))")`로 실패했습니다. 이제 cycle 위 binding만 실패입니다(결정 3).
- **값 입력이 그대로인 편집의 비용(권장).** `scene_edits`가 편집마다 Variant 속성 patch 수에 비례해 색인·지문·Variant 셈을
  다시 만들었습니다. 이제 값 입력 사본과 비교합니다(결정 4). 측정은 아래 표입니다.
- **render의 효과 capability(권장).** 기본 profile을 해석하면 효과 capability를 보지 않고 `Validated`(발견 없음)로
  보고했습니다. 시작점에서 새 시험 `render_checks_drawn_effects_against_the_default_profile`(Android API 27 + layer blur)이
  확인 없이 준비되어 실패했습니다. 이제 registry 표로 진단합니다(결정 5).
- **캔버스의 Binding(권장).** runtime이 Binding 결과를 넘기지 않아 binding이 있는 속성을 진단 없이 저장 값으로 그렸습니다.
  runtime 연결은 runtime 쪽 통합 항목으로 남기고, 그전까지 scene 변환이 `binding-not-evaluated`를 기록합니다(결정 4).
  runtime은 이 기록을 아직 화면에 내지 않습니다.
- **ADR-0084·ADR-0162 개정 절(권장).** 두 ADR 끝에 이 결정을 가리키는 개정 절을 더했습니다.
- **결정 5의 native 문장(사소).** 옛 형식 항목만 있을 때 native는 대상 내장 profile을 쓰므로 오류가 아닙니다. 문장을
  고쳤습니다.
- **연결 변경(사소).** 값 지문에 연결이 없어 change set 없이 연결만 바뀌면 인스턴스를 다시 변환하지 않았습니다. 연결이
  바뀌면 View의 인스턴스를 다시 변환합니다(결정 4).

**측정.** release 시험 `scene::document::final_value_tests::measure_scene_edits_with_unchanged_value_inputs`(무시됨,
`--ignored --nocapture`)를 시작점 f47d9577과 이 보완에 같은 코드로 넣고 두 빌드를 시작점부터 번갈아 3회 돌렸습니다(load
average 1분 11.4에서 10.1). Frame 2,000개 View에서 각 60회의 `scene_edits` p50입니다. 앞서 load average 15.7\~21.2에서 돌린
판(전환 행 없음)도 값 입력이 그대로인 행은 같은 경향이었습니다(시작점 1.20\~1.28 ms, 보완 0.017\~0.026 ms).

| Variant / 편집 | 시작점 p50(3회) | 보완 p50(3회) |
|---|---|---|
| 배경 속성 patch 2,000개 / change set 없음 | 1.220\~1.237 ms | 0.016\~0.017 ms |
| 배경 속성 patch 2,000개 / Frame 하나 배경 변경 | 1.195\~1.270 ms | 0.023\~0.025 ms |
| 배경 속성 patch 2,000개 / Variant 전환(빈 Variant와 번갈아) | 3.875\~3.988 ms | 3.923\~4.092 ms |
| 표시 여부 patch 2,000개 / change set 없음 | 0.205\~0.216 ms | 0.203\~0.209 ms |
| 표시 여부 patch 2,000개 / Frame 하나 배경 변경 | 0.212\~0.223 ms | 0.203\~0.213 ms |
| 표시 여부 patch 2,000개 / Variant 전환 | 9.511\~9.953 ms | 9.685\~9.827 ms |

- 값 입력이 그대로인 편집은 patch 수에 비례하던 약 1.2 ms가 사라졌습니다. 남은 일은 사본 비교입니다.
- 입력이 바뀌는 Variant 전환은 모든 Frame을 다시 변환하므로 두 빌드가 같은 범위입니다. 표시 여부 Boolean patch는 사본에
  넣지 않습니다(`variant_visible`이 맡음).
- 표준 Variant 전환 재생(가시 2만 fixture)은 이번에 다시 재지 않았습니다. 그 재생은 표시 여부 patch만 바꾸므로 위 표의
  표시 여부 행과 같은 경로입니다. 측정 뒤 release target을 지웠습니다.

## 개정(2026-12-01, 반박 검토 2차)

반박 검토가 다섯 가지를 더 지적했습니다. 각각 재현하거나 코드·문서로 확인한 뒤 고쳤고, 위 결정 본문을 그에 맞게
고쳤습니다.

- **Boolean operand의 값(반드시).** scene 변환은 operand를 값 층을 보기 전에 빼고, host가 operand 저장 값으로 결과를
  만들었습니다. 조회는 같은 함수로 "얹었다"고 냈습니다. 시작점 c0d28426에서 새 시험이 실패했습니다.
  - scene: `boolean_operand_values_shape_the_host_result`(binding 반경을 얹은 결과가 같은 반경을 저장한 결과와 다름),
    `unapplied_operand_values_are_reported_on_the_host`(host 기록 없음), `an_operand_value_change_reconverts_the_host`.
  - ops: `boolean_operand_values_are_drawn_and_reported_like_the_query`(PNG가 확인 없이 준비됨).
  - 이제 operand에 scene node 값 층을 얹은 payload로 geometry를 만들고, 반영하지 못한 값은 host 기록입니다(결정 4).
- **정의 node 식 binding(권장).** 컴포넌트 정의 tree node binding 저장(ADR-0162 개정, 다른 묶음)이 통합되면, 연결이
  아닌 binding은 `PropertyLinks::from_records`가 버려 모든 경로가 진단 없이 정의 값으로 그렸을 것입니다. 이제 그
  binding을 평가하지 않는 binding으로 모아 `binding-not-evaluated`로 냅니다(결정 1). 시험은
  `definition_bindings_that_are_not_links_are_reported`(document)와
  `definition_bindings_that_are_not_links_are_reported_on_the_virtual_node`(scene)입니다. 정의 binding은
  ADR-0165가 저장하고 이 결정의 내보내기·조회가 읽습니다.
- **조회의 읽지 못한 binding(사소).** render·web은 읽지 못한 binding record를 `binding-evaluation-failed`로 냈지만 조회는
  내지 않았습니다(코드로 확인). 이제 그 node가 target인 record를 같은 code로 냅니다(결정 7). 문서 계층이 같은 target
  중복을 막아 저장된 문서로는 만들기 어려우므로, 시험 `unreadable_bindings_are_reported_on_their_target_node`는 입력을
  직접 만들어 봅니다.
- **도달 집합 문장(사소).** 시작점의 모든 `Cargo.toml`을 보니 prototype에 의존하는 crate가 없었습니다. ops의 도달
  집합에 prototype이 더해지므로 결정 6과 의존 그림의 문장을 고쳤습니다.
- **ADR-0162 끝 개정 절의 병합 겹침(사소).** 이 결정의 ADR-0162 개정 절과 다른 묶음의 같은 파일 끝 추가가 겹칩니다.
  결정 내용은 바뀌지 않아 이 ADR에는 적지 않고 통합 기록으로 넘깁니다.
