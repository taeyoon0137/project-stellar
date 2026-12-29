# 저장한 View 또는 Frame을 HTML과 CSS로 내보내기

[English](web-frame-export.md "HTML과 CSS 내보내기 영문 명세") · **한국어**

`stellar export-web`은 저장한 상태 하나를 독립 HTML 문서로 출력합니다. 지원하는 Frame·Fragment·Rectangle과 컴포넌트를 대상으로 하며, Text나 미지원 요소를 만나면 오류를 반환합니다.

## 입력과 실행

```sh
stellar query /path/to/project project
stellar export-web /path/to/project DOCUMENT_UUID VIEW_UUID > /tmp/view-result.json
# 위 명령의 종료 코드가 0일 때만 추출합니다.
jq -jer '.result.html' /tmp/view-result.json > /tmp/view.html
```

입력은 `ProjectSnapshot`이 연 **저장된 프로젝트의 명시한 문서·View**입니다. 텍스트 원본이 로컬 캐시보다 앞서거나
읽을 수 있는 캐시가 없으면 텍스트 원본에서 읽고, 그 밖에는 캐시 generation에서 읽습니다. 앱에서 편집 중인 active
document를 내보내려면 먼저 저장하고 그 문서 ID와 View ID를 지정합니다. CLI가 앱의 활성 창을 추측하거나
미저장 편집을 읽지 않습니다. 기본 출력 범위는 `ViewDefinition.root_frame` 아래입니다. 다른 View의 node는 포함하지 않습니다. 문서 loader는 같은 문서의 모든 View를 검증하므로, 선택 밖 View의 저장 손상까지 무시하지는 않습니다.

선택 범위를 좁히려면 다음처럼 실행합니다. 두 옵션은 각각 생략할 수 있습니다.

```sh
stellar export-web /path/to/project DOCUMENT_UUID VIEW_UUID --frame FRAME_UUID --variant VARIANT_UUID
```

- `--frame`은 해당 View에 저장된 Frame을 출력 루트로 사용합니다. 조상 좌표를 제외하고 조상의 숨김은 유지합니다. Slot 안의 Frame은 컴포넌트 정의에서 Slot을 담는 노드와 그 조상의 숨김도 상속합니다. 이때 선택 범위 안에 인스턴스가 없어도 컴포넌트 원본 해시를 기록합니다.
- `--variant`는 지정한 Variant의 조건과 일치하는 규칙을 적용합니다. Context 값은 Binding으로 전달합니다. 실행 중 전환이나 Motion은 출력하지 않습니다.
- `--variant`를 생략하면 기본 View를 사용합니다. 앱에서 선택한 Variant를 추측하지 않습니다.

텍스트 원본이 기본 원본이고 generation은 로컬 캐시입니다. 이 명령은 프로젝트 폴더를 받으며,
`text-source export`로 따로 내보낸 단일 View 파일은 받지 않습니다.

출력은 기존 `stellar-cli/result` v1 JSON envelope입니다. `result`는 `revision`, `document`, `view`,
`root_frame`, `variant`, `format`, `html`을 가집니다. `variant`는 생략하면 `null`입니다. `format`은 `fixed-free-frame-html` 또는 `css-layout-html`입니다.
출력하는 요소에 layout 기록이 있거나 활성 기본값 세트가 그 요소 종류의 Web 기본값과 다르면 `css-layout-html`입니다. `html`은 doctype·UTF-8 meta·viewport·
내장 CSS를 가진 독립 문서입니다. 외부 stylesheet·script·font·asset·네트워크 요청이 없습니다.
CLI 자체는 파일을 만들거나 Git·프로젝트를 수정하지 않습니다. 리다이렉션 위치는 호출자가 정합니다.

새 프로젝트가 저장하는 문서 manifest v2의 기본 글꼴 표는 Frame과 Rectangle의 기하·색에 영향을 주지 않습니다. 출력 범위에 실제 Text 레이어가 있으면 해당 노드 ID와 함께 오류를 반환합니다.

## 허용 입력 값과 출력 규칙

정책은 [CSS 속성](../adr/ADR-0024-css-based-design-properties.md "디자인 속성의 CSS 기준")과 [코드 생성 방향](../adr/ADR-0025-prototyping-context-codegen-direction.md "프로토타입과 코드 생성의 경계"), [속성 모델](../design/property_model.md "속성과 저장 값의 기준")을 따릅니다. 실제 값은
`crates/document/src/frame.rs`, `records.rs`, `fragment.rs`, `crates/core-types/src/color.rs`가 기준입니다.
현재 저장 모델의 값만 투영하고 property bundle·variant·longhand key·layout record를 정의하거나 바꾸지
않습니다. longhand는 출력 CSS의 표현이며 새 문서 스키마가 아닙니다.

| 저장된 입력 | 출력 |
|---|---|
| `layout_mode: None` Frame | 고정 Free 배치. root는 `position: relative`, 자식은 `absolute` |
| `size` | `width`, `height` px와 `box-sizing: border-box` |
| 자식 affine의 tx·ty | `left`와 `top`에 이동의 정수부에서 가장 가까운 Frame 부모의 border 두께를 뺀 값을 둡니다. 소수부는 같은 부모 좌표계의 CSS matrix 이동에 둡니다. Fragment는 좌표계를 만들지 않습니다 |
| root affine의 tx·ty | 페이지 캔버스 배치이므로 생략. 다른 선형 성분은 보존 |
| affine a·b·c·d | `matrix(a, b, c, d, tx소수부, ty소수부)`와 `transform-origin: 0px 0px`. root의 마지막 두 값은 0입니다. 회전·scale 분해 없음 |
| 단색 background | `background-color`. 없음은 `transparent` |
| border | 네 변의 width·style·color longhand. 같은 두께의 `solid`. 없으면 0px·none·transparent |
| 네 corner radius | 좌상·우상·우하·좌하 각각 px longhand. CSS의 겹침 반경 정규화 적용 |
| `Clipping::Disabled` | `overflow-x/y: visible` |
| `Clipping::FrameBounds` | `overflow-x/y: clip; overflow-clip-margin: border-box`로 바깥 경계까지 자식을 표시하고, 둥근 모서리가 있으면 `clip-path: border-box`로 그 윤곽을 적용 |
| `visible: false` | `display: none`과 기존 접근성 mapper의 숨김 처리. Fragment 조상 숨김도 상속 |
| Fragment | element·좌표계 없이 자식을 제자리에서 펼침 |
| OrderKey | DOM 순서. 모든 Frame에 `z-index: 0`으로 stacking context 생성 |
| StableId | 기존 `web::aria::element_id`의 안정적인 ID |
| 표시 이름·잠금 | 편집 메타데이터. 이름을 Text·button·role·label로 해석하지 않음 |

### 배치한 Free Frame 컴포넌트

인스턴스를 펼칠 때는 요청당 한 번 프로젝트의 `design/components/*.stellar.yaml`을 기존 라이브러리
로더로 검증합니다. 같은 정의를 가리키는 모든 인스턴스가 같은 메모리 사본을 사용합니다. `result.revision`은
캐시에서 읽으면 그 generation을 가리키고, 텍스트 원본에서 읽으면 다음 generation 번호와 현재 캐시·원본 파일
집합으로 계산한 hash입니다. 활성 기본값 세트가 `css`가 아니면 그 선택도 hash에 더합니다. 인스턴스가 있을 때 추가되는 `result.component_source_hash`는 읽은 파일명과
바이트 집합의 SHA-256입니다. 텍스트 원본으로 옮기지 않은 프로젝트에서는 Git에서 정의만 바꾸면 `revision`이 같아도
다음 호출의 결과가 달라집니다.

캔버스와 같은 방식으로 정의 root Frame의 원래 tx·ty를 제거하고 선형 변환 뒤에 인스턴스의 활성
Transform을 순서대로 합성합니다. 자식은 정의의 상대 좌표와 OrderKey, 부모의 배치·테두리·클립을 따릅니다.
조상이나 인스턴스, 정의 node가 숨겨지면 하위도 숨깁니다. 잠금은 편집 메타데이터입니다.
인스턴스 root의 DOM ID는 문서 인스턴스 ID입니다. 정의 자식의 ID는 인스턴스 경로의 모든 ID와 정의 node ID를 차례로 `-`로 잇습니다. 각 부분은 `s-` 뒤에 32자리 16진수를 붙입니다. 같은 정의를 중첩해 재사용해도 경로가 다르면 구분됩니다.

정의의 루트는 배치 가능한 Free Frame이어야 합니다. 하위 Frame, Fragment, 중첩 인스턴스를 순서대로 펼칩니다. 인스턴스 크기에는 px 또는 auto를 허용합니다. 활성 인스턴스 modifier로는 Transform만 허용합니다.
유효한 Slot 내용은 펼친 부모 아래에서 결정된 순서대로 출력합니다. 인스턴스 소유 자식은 저장한 ID를 유지하며, 일반 문서 node와 같은 Binding·modifier·출력 제한을 적용합니다. 저장한 부모와 순서 키는 변경하지 않습니다.

인스턴스 Property override는 노드 최종 값 [규칙](../adr/ADR-0163-node-final-values-and-binding-evaluation-errors.md "노드 최종 값과 평가 오류")으로 정의 node에 얹습니다. 정의 node 속성과 공개 Property의
연결(owner가 컴포넌트이고 source가 Property 참조 하나인 [Binding](../adr/ADR-0162-node-binding-persistence.md "노드 Binding의 저장과 연결"))이 있고 override가 Property 규칙
(선언·공개·타입·직접 접근)을 지키면, 그 값을 속성 registry(`SetProperty`와 같은 쓰기 경로)로 정의 node에 쓴 뒤
배치합니다. 캔버스·`render`와 같은 함수·같은 쓰기 경로라 같은 값입니다. 배치를 받는 정의 root의 크기처럼 layout이
읽는 속성은 인스턴스 상자라 아직 반영하지 않습니다. 반영하지 못한 override는 아래 표의 이유 code로 오류이고, 정의
값으로 조용히 내지 않습니다. Property 선언은 `design/interfaces/`에서, 연결은 `design/components/`에서 읽습니다. 연결이
없는 override는 `unlinked-override`, 규칙 위반은 `invalid-override`로 실패합니다. 정의 node의 연결이 아닌 binding(식
binding)은 아직 평가하지 않으므로 그 정의 node를 펼친 인스턴스는 `binding-not-evaluated`로 실패합니다. 라이브러리 검증은 기존 프로젝트 안 경로·4,096개 파일·64 MiB 총량 제한을 사용합니다.
캔버스처럼 배치된 각 Frame의 누적 affine은 역변환 가능해야 합니다.
컴포넌트 펼침은 한 번의 출력에서 16,384개까지이며 대기 중인 자식도 상한 검사에 포함합니다. 펼침 깊이는 루트 0부터 최대 256입니다. 일반 문서의 Frame 수에는 이 확장 제한을 적용하지 않습니다.

### 색과 기하 범위

색은 저장된 sRGB/Display P3 태그와 **straight RGBA**를 유지합니다. 속성 모델에 따라 모든 채널이
8-bit 왕복되는 sRGB만 hex로 출력하고, 나머지는 `color(srgb ...)` 또는 `color(display-p3 ...)`입니다.
확장 RGB 채널도 clamp하거나 색공간을 변환하지 않습니다. 숫자는 기존 codegen의 최단 f32 왕복 formatter를
사용합니다. 이는 선언 값의 보존이며 브라우저의 gamut mapping·래스터화·alpha 합성 픽셀까지 동일하다는
뜻은 아닙니다. 부분 투명 색은 node ID가 있는 `browser-color-compositing` 경고를 반환합니다.

브라우저 기준은 **Chromium, DPR 1, zoom 100%**, CSS Color 4와
`overflow-clip-margin: border-box`와 `clip-path: border-box` 지원입니다. 고정 CSS 값의 범위를 다음처럼 제한합니다.

- 크기·자식 위치·반경은 절댓값 1,000,000px 이하입니다. 크기·반경은 모델처럼 비음수입니다.
- affine 선형 성분은 절댓값 1024 이하이며 누적 변환 후 네 모서리는 유한한 ±1,000,000px 안이어야 합니다.
  출력하지 않는 root 캔버스 tx·ty에는 이 제한을 적용하지 않습니다.
- 테두리는 비음수 **정수 px**이고 두 배 두께가 너비·높이를 넘지 않아야 합니다. 소수 폭은 device-pixel
  snapping으로 바뀌고, 과도한 두께는 CSS의 최소 border box가 저장 크기보다 커지므로 거부합니다.
- 위치의 정수부는 0 방향으로 절삭합니다. 소수부는 CSS transform에서 더하므로 확대 전에 LayoutUnit으로 반올림되지 않습니다.
- 너비·높이가 1/64px 격자 밖이면 인접한 두 격자점 중 먼 쪽까지의 거리를 사용해 누적 affine 이후 각 축의 오차 상한을 계산합니다.
  화면에서 1/64px를 넘을 수 있으면 해당 node에 `unsupported-frame-value`를 반환합니다. 예를 들어 128배 확대에서
  너비 10.005px는 브라우저가 10px로 배치해 화면 너비가 0.64px 달라지므로 거부합니다. zoom·DPR 변경이나
  모든 브라우저 버전에 대한 적합성을 보장하지 않습니다. 출력 문서에 다른 CSS를 주입하는 경우도 범위 밖입니다.

CSS 동작은 [테두리 두께 계산](https://www.w3.org/TR/css-backgrounds-3/#border-width "CSS 테두리 두께"), [클립 범위](https://www.w3.org/TR/css-overflow-3/#overflow-clip-margin "자식 표시 범위"), [색공간과 color()](https://www.w3.org/TR/css-color-4/#color-function "색공간을 명시하는 색 함수")를 따릅니다.

## Rectangle Shape

실제 `ShapeGeometry::Rectangle`도 같은 고정 CSS formatter로 출력합니다. `size`와 네 개의
`corner_radius`는 geometry에서 읽고 CSS의 반경 겹침 정규화를 적용합니다. Shape는 border·자식 clip이
없으며 Fill이 없으면 투명합니다. 이름에서 접근성 label을 만들지 않는 장식용 `div`입니다.

modifier는 캔버스와 공유하는 평가 함수 `stellar_document::shape::evaluate_shape_modifiers` 한 곳의 규칙으로
읽습니다. OrderKey 순서의 **활성 Transform 0개 이상 → 활성 단색 Fill 최대 1개 → 활성 단색 Stroke 최대
1개**이고, Transform은 `identity.then(first).then(next)`로 합성합니다. Fill·Stroke 뒤 Transform, 두 번째
Fill·Stroke, Stroke 뒤 Fill, Opacity·그 밖의 활성 modifier는 오류입니다. 비활성 항목은 건너뜁니다.
웹 출력은 이 결과 중 Stroke(path 가운데 정렬 선)를 CSS border로 같게 낼 수 없으므로, 평가에 성공해도 Stroke가
있으면 오류입니다. Frame의 modifier 거부 규칙은 그대로 유지합니다.
색공간·straight RGBA·부분 투명 경고·부모 Frame border 보정·숨김·선택 View 범위·숫자 한계는
기존 Frame과 같습니다. 실제 renderer처럼 누적 affine의 역변환이 없는 Rectangle은 거부합니다.

snapshot은 이후 modifier를 저장해도 고정됩니다.
변환된 실효 반경에서 모서리의 안티앨리어싱은 브라우저와 캔버스에 따라 달라질 수 있습니다. 둥근
Rectangle은 node ID를 포함한 `browser-rectangle-curve` 경고를 반환합니다. 직각 Rectangle에는
이 경고를 반환하지 않으며, 경고만으로 HTML 출력을 실패시키지 않습니다.

## 실패와 한계

출력 범위의 숨겨진 node도 검증합니다. 오류가 하나라도 있으면 `html: null`, 종료 코드 1,
`web-export-failed`이며 부분 HTML을 성공 결과로 반환하지 않습니다. 진단 message에 해당 node ID를 넣습니다.

| 조건 | 진단 |
|---|---|
| 저장된 layout 참조(정의·해석 경로 없음) | `unsupported-layout` |
| Text·Rectangle 이외 Shape·Path·Image | `unsupported-node` |
| Frame modifier stack(비활성 항목도 포함), Rectangle의 미지원 활성 modifier·순서와 Stroke | `unsupported-modifier` |
| 잘못된 컴포넌트 원본 집합 | `invalid-component-source` |
| 미해결 정의, 잘못된 Slot 내용, 배치 불가, 펼침 상한 초과 | `unsupported-component-instance` |
| 해석할 수 없는 Variant | `invalid-view-variant` |
| 구조를 변경하는 Variant 규칙 | `unsupported-structure` |
| 거부된 Variant Slot 변경 | `rejected-slot-change` |
| 활성 스타일 기본값 해석 실패 | `invalid-style-defaults` |
| 인스턴스 override를 받는 정의 node 속성 연결이 없음 | `unlinked-override` |
| 인스턴스 override가 Property 규칙(선언·공개·타입·직접 접근)을 어김 | `invalid-override` |
| 최종 값을 속성 registry가 쓰지 못함(속성 없음·타입·범위·값 없음) | `unwritable-value` |
| 인스턴스 상자가 사용하는 가상 정의 root의 배치 입력 속성을 변경하는 override | `layout-input-value` |
| Binding target이 속성 하나(key 하나, tail 없음)가 아님 | `unsupported-value-path` |
| Binding 평가 실패(0으로 나누기, 읽지 못한 binding, 서로를 읽는 순환 등) | `binding-evaluation-failed` |
| 인스턴스 정의 node의 연결이 아닌 binding을 아직 평가하지 않음 | `binding-not-evaluated` |
| Path clipping | `unsupported-clip` |
| 숫자·테두리·변환 범위 위반 | `unsupported-frame-value` |
| 현재 형식 profile 없이 옛 형식 target profile 항목만 있음(기본 profile 없음) | `unsupported-target-profile` |
| 기본 target profile이 pin한 registry release를 모름 | `target-profile-registry-unavailable` |
| document-manifest/view-tree 외 chunk | `unsupported-record` |
| 캐시에서 읽을 때 문서 manifest schema 1·2, 그 밖의 chunk schema 1 외 포인터. 텍스트 원본에서 읽으면 검사하지 않음 | `unsupported-record-schema` |
| 기존 접근성 mapper/정적 검사 오류 | `accessibility-mapping`, `html-accessibility-check` |

해석하지 못하는 project chunk·profile은 선택 View에 대한 영향 범위를 판정할 수 없으므로 **선택 root ID**에
진단하고 보수적으로 실패합니다. node 의미·control·token·Variant·Context·Motion을 빈 가상 데이터로
채우지 않습니다.

**값 평가** · 저장된 scene node Binding은 프로젝트 기본 Target Profile(`stellar.yaml`의
`default_target_profile`, 내장 registry catalog로 해석)의 환경 값(`platform`·`os_version`·`api_level`)과 문서 Context로
평가해 그 node 속성에 얹습니다. profile이 없으면 profile 없음 환경입니다. 기본 profile을 쓰면 선택 root에
`target-profile` 정보 진단(오류 아님)을 냅니다. Binding이 읽는 다른 속성 값과 평가 실패 때의 대체 값은 문서 저장
값이고, 실패한 Binding은 그 node의 `binding-evaluation-failed` 오류입니다. 서로를 읽는 순환에 있는 Binding도 그
Binding만 실패이고 다른 Binding은 평가합니다(선택 root 오류가 아님). 프로젝트 토큰은 먼저 풀어
그 값을 씁니다([프로젝트 토큰 해석](../adr/ADR-0219-resolve-project-tokens-in-one-place.md "프로젝트 토큰 값을 결정하는 규칙")). 값이 없는 토큰을 읽는 Binding은 평가 실패입니다. 저장된 scene node의 크기와 표시 여부도 속성 규칙에 맞는 Binding 값을 적용합니다. 인스턴스 node를 대상으로 한 Binding도 같은 규칙입니다. 인스턴스는 공통 필드(표시 여부·잠금·이름)만 속성이라
그 밖의 값은 `unwritable-value` 오류입니다. 값 규칙은 캔버스·`render`·조회와 같은 함수입니다.
native 내보내기(`stellar export swiftui|appkit|compose`)는 같은 투영에 대상의 내장 profile 환경을 넘깁니다.

현재 지원하는 Frame/Fragment/Rectangle 저장 레코드에는 그런 의미가 연결되지 않아 범위 경고를 항상
출력합니다. 경고 code는 `css-layout-html`로 출력하면 `css-layout-scope`, 그 밖에는 `fixed-free-frame-only`입니다. Text는 문자열만으로 글꼴·paragraph·run 스타일을 복구할 수 없어 거부합니다.
저장된 layout longhand는 `css-layout-html`로 출력합니다. 반응형 layout·동작하는 control·Text UI는 후속 구현입니다.

없는 프로젝트·문서·View·Frame과 generation도 텍스트 원본도 없는 프로젝트는 66, 손상·미지원 generation schema는 65, 인자 오류는 64입니다.
인자 오류는 기존 CLI 규칙대로 stdout에 JSON을 출력하지 않습니다.

## 구현 경계와 검증

`ops::web_frame`이 저장 model을 읽고 선택 범위와 지원 여부를 판단합니다. 구조는 기존 접근성 생성기 →
snapshot → `build_accessibility_ir` → `web::aria::map_accessibility` → 정적 검사를 사용합니다.
`web::frame::FrameStyle`은 요소 하나의 core 값만 받는 CSS formatter 입력입니다. 새 트리 IR·PropertyKey·
capability registry·저장 형식이 아니며 `CodegenSources`의 없는 layout/profile을 꾸며내지 않습니다.
의존 간선과 외부 의존성은 늘리지 않습니다.

```sh
cargo test -p stellar-codegen -p stellar-ops -p stellar-cli
```

`crates/codegen/src/web/tests.rs`의 `site_profile_maps_to_golden_html_and_passes_static_check`는 접근성 의미의 HTML을 golden과
비교합니다. `crates/ops/src/export_web/tests.rs`의 `identifiers_are_escaped_and_selectors_point_at_ids`는 이름과 텍스트의
escape를 확인합니다. `tools/stellar-cli/tests/export_styles.rs`의 `two_sets_by_two_targets_match_goldens_and_leave_project_bytes_unchanged`는
저장한 View를 실제 `stellar export-web`으로 내보내 `css-layout-html` 결과를 golden과 비교하고, 반복 출력과 프로젝트 바이트가
그대로인지 확인합니다.
브라우저 표시는 자동 검사하지 않습니다. 확인할 때는 위 [입력과 실행](#입력과-실행 "저장된 View를 HTML로 내보내기")대로 만든 `view.html`을
위 기준의 Chromium에서 열고, 같은 View를 앱 캔버스와 나란히 비교합니다.
