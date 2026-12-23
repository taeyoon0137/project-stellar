# 텍스트 원본 쓰기 v4

[ADR-0077](../adr/ADR-0077-text-source-full-semantics-and-migration-registry.md)의 형식입니다. 프로젝트의 Git 원본인 다중 파일 원본(`design/**/*.stellar.yaml`, 기본 저장 전환 V.10.7·[ADR-0088](../adr/ADR-0088-text-source-default-and-chunk-cache.md), 아래 다중 파일 원본 절), 단일 View 원본(`stellar text-source export|check`), 컴포넌트 원본(`stellar component-source`)이 이 형식을 씁니다. 파일 머리는 `schema_version: "4"`이고, 식 문장이 있는 token set·Context·컴포넌트 interface 파일과 View 변수 기본값·Variant 조건·override 목록에 새 표기(목록, 값 리터럴)를 쓴 View 파일만 `"5"`입니다(node `bindings`의 식 문장·값 리터럴과 인스턴스 property override의 `literal`은 파일 버전을 바꾸지 않음, ADR-0162·ADR-0165)([ADR-0161](../adr/ADR-0161-expression-formula-text-and-readable-semantics.md), 아래 식 문장 절). View v1·v2와 컴포넌트 v1\~v3은 읽기 전용입니다([단일 View v1·v2](text-view-source-v1.md), [컴포넌트 v1\~v3](component-source-v1.md)).

구현 원본은 [`source_v4/`](../../crates/project/src/document_io/source_v4/)입니다.

## 공통 규칙

- 문법은 기존 제한 YAML 하위 집합과 checked canonical writer입니다(파일당 1 MiB, 중첩 64). 모든 scalar는 문자열로 읽고 codec이 해석합니다.
- 영속 속성 하나 = 키 하나·한 줄입니다. 키는 document 속성 registry(`frame_metadata`·`payload_metadata`·`modifier_metadata`)의 `name`이고 줄 순서는 registry 순서입니다. 지금 이름과 순서는 아래 [키 표](#키-표)이고, 시험(`crates/project/tests/text_source_spec_keys.rs`)이 이 표를 registry와 writer 출력에 대조합니다.
- registry 이름이 바뀌면 파일 키도 따라가는 것은 공개 포맷 동결(기본 저장 전환 V.10.7) 전의 규칙이었습니다(ADR-0077 결정 2). 전환([ADR-0088](../adr/ADR-0088-text-source-default-and-chunk-cache.md)) 뒤에는 같은 schema 번호를 재정의하지 않으므로, registry 이름을 바꾸어 파일 키가 바뀌는 변경은 텍스트 원본 schema 변경입니다. 새 schema 번호로 쓰고 옛 번호 파일의 키도 계속 읽습니다([ADR-0171](../adr/ADR-0171-text-source-conformance-corpus-and-spec-alignment.md) 결정 5).
- 모르는 키·중복 키·모르는 값·모르는 버전과 빠진 필수 키는 거부합니다. 생략할 수 있는 키는 각 절에 적은 선택 키(node `layout`·`guides`·`bindings`, View `variables`·`variants` 등)와 Frame payload의 CSS 초기값 키(아래 Frame 절, ADR-0086 결정 6)뿐이고, 생략하면 기본값으로 읽습니다. writer는 Frame payload 키를 생략하지 않으므로 그 키를 생략한 입력은 받아들이지만 다시 쓰면 bytes가 다릅니다(canonical이 아님). 텍스트로 정확히 복원할 수 없는 의미가 있으면 쓰지 않습니다.
- 읽을 때 mapping의 키 순서는 따지지 않습니다. node 공통 키, `payload`, 문서 node의 `layout`, View mapping이 모두 같습니다. 값은 정규형이어야 하고, 다시 쓰면 키는 registry 순서(`layout`은 longhand 번호 순서)입니다(ADR-0149 결정 4). 목록(sequence) 항목의 순서 규칙은 각 절에 적은 대로 지킵니다.
- node 목록은 StableId 오름차순이고 형제 표시 순서는 `order_key`가 보존합니다. modifier 목록은 `modifier-order` 순서입니다.

## 값 문법

| 종류 | 문법 | 예 |
|---|---|---|
| 길이 | `<number>px` | `1440px` |
| 각도 | `<number>deg` | `-32.5deg` |
| 백분율·시간 | `<number>%`, `<number>ms` | `50%` |
| 수 | 최단 10진(지수 없음) | `0.5` |
| 정수 | 10진(앞자리 0 없음) | `9` |
| 색 | 8비트로 정확한 sRGB는 소문자 `#rrggbb`(알파가 1이 아니면 `#rrggbbaa`), 그 밖은 `color(srgb r g b)`·`color(display-p3 r g b)`, 알파가 1이 아니면 `/ a` | `#ff0000`, `color(display-p3 0.25 0.5 1 / 0.75)` |
| 행렬 | 단위 행렬은 `none`, 그 밖은 `matrix(a, b, c, d, tx, ty)` | `matrix(1, 0, 0, 1, 12.5, -4)` |
| 참조 | 소문자 하이픈 UUID, 없으면 `none` | |
| 참조 목록 | 공백 구분 UUID, 비면 `none` | |
| 순서 키 | byte당 소문자 hex 두 자리 | `80` |

값은 문서 CSS 값 formatter·parser(`stellar_document::css::value`, ADR-0075 결정 5)의 정규형입니다. 읽을 때 그 parser로
해석한 값을 다시 정규형으로 쓴 결과가 입력과 byte 단위로 같아야 합니다. float은 `f32`가 정확히 왕복하는 최단 표기이고
`-0`은 `0`입니다. `1440.0px`, `01`, `#FF0000`, `#f00`, `red`, `rgb(255, 0, 0)`, 8비트로 정확한 sRGB의 `color(srgb …)`처럼
같은 값의 다른 표기는 거부합니다.

## node

```yaml
-
  id: "<StableId>"
  parent: none | "<StableId>"
  order_key: "80"
  visible: "true"
  locked: "false"
  display_name: "..."
  kind: frame | fragment | rectangle | ellipse | line | polygon | path | text | image | component-instance
  payload: <종류별>  # fragment는 scalar none
  layout: {...}      # 문서 node만, 선택. 명시 layout longhand(ADR-0086 결정 6)
  guides: [...]      # 문서 node만, 선택. Frame 가이드·레이아웃 그리드(ADR-0126)
  bindings: [...]    # 문서 node와 컴포넌트 정의 node, 선택. 아래 node 속성 Binding 절(ADR-0162·ADR-0165)
  modifiers: []      # 문서 node만. 컴포넌트 정의 tree node에는 없습니다.
```

키는 위 순서로 씁니다. 읽을 때 순서는 따지지 않습니다(공통 규칙).

### Frame

registry 순서의 키입니다. 지금 registry 이름으로는 `transform`, `clipping`, `background-color`, border longhand 열두 줄, `layout-mode`, `width`, `height`, `border-top-left-radius`, `border-top-right-radius`, `border-bottom-right-radius`, `border-bottom-left-radius`입니다.

- `background-color`: 색 또는 `transparent`(배경 없음).
- 테두리: `border-{top,right,bottom,left}-{width,style,color}` 열두 줄. 모델은 네 변 공통 테두리 하나이므로 네 변이 같아야 합니다. 테두리가 있으면 `<길이>`·`solid`·`<색>`, 없으면 CSS 초기값 `medium`·`none`·`currentcolor`입니다.
- `clipping`(stellar-only): `disabled`, `frame-bounds`, `path <StableId>`.
- `layout-mode`(stellar-only): 참조 또는 `none`.
- 생략: `width`·`height`를 뺀 Frame 키(`transform`, `clipping`, `background-color`, 테두리 열두 줄, `layout-mode`, 네 모서리 반경)는 CSS 초기값이 곧 모델 기본값이라 읽을 때 생략할 수 있고, 생략하면 모델 기본값(`transform` 단위 행렬, `clipping` `frame-bounds`, `background-color` `transparent`, 테두리 없음, `layout-mode` `none`, 반경 `0px`)으로 읽습니다(ADR-0086 결정 6). `width`·`height`는 생략할 수 없습니다. 쓰기는 모든 키를 씁니다.

### 도형

| `kind` | 키 |
|---|---|
| `rectangle` | `width`, `height`, 네 모서리 반경 |
| `ellipse` | `width`, `height`, `origin-x`, `origin-y` |
| `line` | `x1`, `y1`, `x2`, `y2`, `stroke-linecap`(`butt`·`round`·`square`) |
| `polygon` | `width`, `height`, `polygon-sides`, `polygon-rotation`(deg), `polygon-corner-radius`, `origin-x`, `origin-y` |

`origin-x`·`origin-y`는 registry에 key가 없는 경계 원점입니다(codec 키).

### Path

```yaml
payload:
  fill-rule: nonzero | evenodd
  commands:
    - "M <point> x y"
    - "L <point> x y"
    - "C <handle1> <handle2> <point> c1x c1y c2x c2y x y"
    - Z
```

명령 하나가 한 줄이고 point·handle StableId를 보존합니다.

### Text

```yaml
payload:
  content: "확인\n다음"
  paragraphs:
    - "0"
    - "0"
  style-runs:
    - "0 2 0"      # start end style (Unicode scalar offset)
```

### Image

registry 순서대로 `image-asset`(asset StableId), `width`, `height`, `object-fit`(`fill`·`contain`·`cover`·`none`), `image-rendering`(`auto`·`pixelated`), `image-crop`(`x y width height`), `image-color-space`(`none`·`srgb`·`display-p3`)를 씁니다. 모두 registry 이름이며 codec 고유 키는 없습니다.

### 컴포넌트 인스턴스

```yaml
payload:
  component: "<StableId>"
  property-overrides:
    -
      path: none | "<StableId> ..."
      property: "<StableId>"
      type: boolean | number | string | length | percentage | angle | duration | color
      value: "true"
    -
      path: none | "<StableId> ..."
      property: "<StableId>"
      literal: "shadow(0px 2px 4px #ff0000)"   # type·value로 쓸 수 없는 값만
  slot-overrides:
    -
      slot: "<StableId>"
      content: none | "<StableId> ..."
```

`type`·`value`로 쓸 수 없는 값 타입(enum·그라디언트·그림자·typography·resource 참조)은 그 두 키 대신 `literal` 한 줄에 식 문장 값 리터럴(아래 식 문장 절)로 씁니다(ADR-0161 결정 3, ADR-0165 결정 3). 예: `literal: "enum(3329) 2"`, `literal: "shadow(0px 2px 4px #ff0000)"`. 항목 하나는 한 형식만 씁니다. `type`·`value`로 쓸 수 있는 값을 `literal`로 쓴 항목과 두 형식의 키를 섞은 항목은 거부합니다. `literal`은 새 선택 키라 파일 버전을 바꾸지 않고, 이 키를 모르는 이전 Stellar는 모르는 키로 거부합니다.

### modifier

```yaml
-
  id: "<StableId>"
  kind: transform | boolean | stroke-expand | corner | mask | clip | fill | stroke | shadow | blur | blend | opacity
  enabled: "true"
  modifier-order: "40"
  <registry 키>: <값>
```

공통 키 `enabled`·`modifier-order` 뒤에 그 종류의 registry 키를 registry 순서로 씁니다(아래 키 표. 값 예: `mix-blend-mode`는 `normal`·`multiply`·`screen`·`overlay`·`darken`·`lighten`, `boolean-operation`은 `union`·`subtract`·`intersect`·`exclude`). 묶음 key(`shadow-offset`)는 decode 전용이라 파일에 쓰지 않습니다(ADR-0075).

### 키 표

payload 키와 modifier 키의 지금 이름과 줄 순서입니다. registry 열은 registry 이름(registry 순서), codec 열은 registry에 key가 없는 codec 고유 키입니다. payload는 registry 열 다음 codec 열 순서로 씁니다. modifier 항목은 `id`·`kind` 다음 공통 줄, 그다음 그 종류의 줄입니다. `fragment` payload는 mapping이 아니라 scalar `none`이라 키가 없습니다.

| 대상 | registry 키 | codec 키 |
|---|---|---|
| `frame` | `transform`, `clipping`, `background-color`, `border-top-width`, `border-top-style`, `border-top-color`, `border-right-width`, `border-right-style`, `border-right-color`, `border-bottom-width`, `border-bottom-style`, `border-bottom-color`, `border-left-width`, `border-left-style`, `border-left-color`, `layout-mode`, `width`, `height`, `border-top-left-radius`, `border-top-right-radius`, `border-bottom-right-radius`, `border-bottom-left-radius` | |
| `fragment` | | |
| `rectangle` | `width`, `height`, `border-top-left-radius`, `border-top-right-radius`, `border-bottom-right-radius`, `border-bottom-left-radius` | |
| `ellipse` | `width`, `height` | `origin-x`, `origin-y` |
| `line` | `x1`, `y1`, `x2`, `y2`, `stroke-linecap` | |
| `polygon` | `width`, `height`, `polygon-sides`, `polygon-rotation`, `polygon-corner-radius` | `origin-x`, `origin-y` |
| `path` | | `fill-rule`, `commands` |
| `text` | | `content`, `paragraphs`, `style-runs` |
| `image` | `image-asset`, `width`, `height`, `object-fit`, `image-rendering`, `image-crop`, `image-color-space` | |
| `component-instance` | | `component`, `property-overrides`, `slot-overrides` |
| modifier 공통 | `enabled`, `modifier-order` | |
| modifier `transform` | `transform` | |
| modifier `boolean` | `boolean-operation`, `boolean-operands` | |
| modifier `stroke-expand` | `stroke-expand-width` | |
| modifier `corner` | `corner-radius` | |
| modifier `mask` | `mask-image` | |
| modifier `clip` | `clip-path` | |
| modifier `fill` | `fill` | |
| modifier `stroke` | `stroke`, `stroke-width` | |
| modifier `shadow` | `shadow-color`, `shadow-blur`, `shadow-offset-x`, `shadow-offset-y` | |
| modifier `blur` | `blur-radius` | |
| modifier `blend` | `mix-blend-mode` | |
| modifier `opacity` | `opacity` | |

## 단일 View 원본

```yaml
schema_version: "4"
document:
  id: "<StableId>"
  display_name: "..."
  text-styles: none | <Text style 표>
page:
  id: "<StableId>"
  display_name: "..."
view:
  id: "<StableId>"
  display_name: "..."
  root_frame: "<StableId>"
nodes: [...]
```

문서·페이지·View가 하나씩이어야 합니다. 등록 글꼴이 있는 Text style 표는 asset catalog가 필요해 이 파일로 쓰지 않습니다.

### Text style 표

```yaml
document: "<문서 StableId>"
color: inherit | <색>
default-typography: none | "<StableId>"
fonts: []                  # 문서가 등록한 글꼴 file hash 목록(asset catalog 참조)
typography:
  -
    id: "<StableId>"
    font-family: none | "\"Pretendard\", \"system-ui\""
    font-size: medium | <px>
    font-stretch: "100%"
    font-style: normal | italic | oblique <deg>
    font-weight: "400"
    letter-spacing: normal | <px> | <em>
    line-height: normal | <수> | <px>
paragraphs:
  -
    index: "0"
    line-height: auto | <수> | <px>
    text-align: start | center | end | justify
    typography: none | "<StableId>"
    wrapping: wrap | nowrap
runs:
  -
    index: "0"
    color: inherit | <색>
    font-feature-settings: normal | "\"liga\" 1, \"kern\" 0"
    font-variation-settings: normal | "\"wght\" 400"
    letter-spacing: inherit | normal | <px> | <em>
    typography: none | "<StableId>"
```

고정 face를 지정한 family와 해석할 수 없는 typography bytes는 쓰지 않습니다.

## 컴포넌트 원본

```yaml
format: stellar-component
schema_version: "4"
component:
  id: "<StableId>"
  name: "..."
  root: "<root Frame StableId>"
  local-tokens: none | "<TokenRef> ..."
nodes: [...]               # root 포함, StableId 오름차순, modifiers 없음
```

정의 node 항목의 키는 공통 일곱 키와 `payload`, 선택 `bindings`입니다(`source_v4::node::DEFINITION_NODE_KEYS`). `modifiers`·`layout`·`guides`는 없습니다. `bindings`는 정의 tree node 속성의 Binding이고 표기는 아래 node 속성 Binding 절과 같습니다. owner는 `component <이 컴포넌트 StableId>`만 받고, target root는 그 binding을 담은 정의 node입니다(ADR-0165 결정 1). 새 선택 키라 파일 버전(`"4"`)은 그대로이고, 이 키를 모르는 이전 Stellar는 모르는 키로 거부합니다. 정의 node Binding은 component library bytes의 확장 절(tag `0x01`, ADR-0165 결정 1)과 의미 snapshot의 정의 node 객체에도 실립니다.

## 다중 파일 원본(프로젝트 전체 의미)

프로젝트의 Git 원본은 `design/` 아래 이 배치의 파일입니다(기본 저장 전환 V.10.7, [ADR-0088](../adr/ADR-0088-text-source-default-and-chunk-cache.md)). chunk generation은 Git 밖 `.stellar/cache/chunks/`의 로컬 cache입니다([ADR-0122](../adr/ADR-0122-chunk-cache-out-of-git.md), 형식 명세 §2). 앱 창·CLI·MCP 저장이 원본을 쓰고(아래 저장 절), `stellar text-source check-project <design 폴더>`가 프로젝트 열기와 같은 원본 집합(`session::read_source_dir`)과 검증(`session::decode_source`)으로 읽기 전용 검사를 합니다(ADR-0152 결정 7). 다만 `document.stellar.yaml`이 없을 때 열기가 먼저 하는 판정(아래 배치 규칙, ADR-0152 결정 4)은 하지 않고 넘겨받은 폴더를 원본으로 읽습니다. `stellar text-source export-project <프로젝트> <새 design 폴더>`는 저장된 generation을 프로젝트 밖 새 폴더로 내보냅니다(아래 그 밖의 규칙). 구현은 [`source_v4/project.rs`](../../crates/project/src/document_io/source_v4/project.rs)와 원본 집합을 정하는 [`session.rs`](../../crates/project/src/document_io/session.rs)입니다. 공개 적합성 corpus의 `text-source` 대상이 이 형식의 받아들임·거부·canonical 사례를 고정합니다([conformance README](conformance/README.md) §5.1, [ADR-0171](../adr/ADR-0171-text-source-conformance-corpus-and-spec-alignment.md)).

```text
design/
  document.stellar.yaml                                          첫 root 문서: 문서·페이지·View 목록과 참조
  pages/<page>/<view>.stellar.yaml                               View 하나와 node
  pages/<page>/<view>/<frame>-<hash12>.stellar.yaml              큰 Frame 하위 파일($ref)
  pages/<page>/<view>/<부모>.part-<hash12>.stellar.yaml           형제 첫 묶음 파일($ref)
  pages/<page>/<view>/<부모>.part-<hash12>-<hash12>.stellar.yaml  형제 둘째 이후 묶음 파일($ref)
  components/<이름>-<hash12>.stellar.yaml                        컴포넌트 정의 하나
  interfaces/<이름>-<hash12>.stellar.yaml                        그 컴포넌트의 Property·Slot·상태 머신(비었으면 없음)
  tokens/<set>.stellar.yaml                                      token set 하나
  assets/catalog.stellar.yaml                                    이미지·글꼴·Text style 표
  context.stellar.yaml                                           첫 문서의 Component Context(있을 때만)
  documents.stellar.yaml                                         추가 root 문서 목록(둘째 root 문서부터, 있을 때만)
  documents/<slug>/document.stellar.yaml                         추가 root 문서 하나(첫 문서와 같은 배치)
  documents/<slug>/pages/…, assets/catalog.stellar.yaml, context.stellar.yaml
  style-defaults/<이름>.stellar.yaml                             기본값 세트(원본 파일 집합에서 뺌)
```

- `interfaces/`(형식 `stellar-component-interface`): 같은 이름의 컴포넌트 정의 파일과 짝인 Property·Slot·상태 머신입니다(ADR-0131 결정 1). interface가 비었으면 쓰지 않습니다. 정의 파일과 이름이 다르거나, 같은 컴포넌트의 interface가 둘이거나, 빈 interface면 거부합니다. 내용 문법은 [`source_v4/interface.rs`](../../crates/project/src/document_io/source_v4/interface.rs) 모듈 문서와 아래 식 문장 절입니다.
- `context.stellar.yaml`(형식 `stellar-context`): 문서 하나의 Component Context(key·provision·requirement·Slot 공개 목록, ADR-0099 결정 2)입니다. Context가 비었으면 쓰지 않습니다. 추가 root 문서의 Context는 그 문서 폴더의 같은 이름 파일입니다. 이 프로젝트를 library로 쓰는 사용 프로젝트에는 컴포넌트마다 그 컴포넌트가 owner인 선언(requirement·component provision·Slot 공개 목록과 이 항목들이 가리키거나 provision 값 식이 읽는 key 선언)이 export index(`ExportedComponent::context`, `ContextSet` canonical bytes)로 실립니다. 아무 컴포넌트 선언도 가리키지 않는 `library` scope key는 싣지 않습니다(ADR-0165 결정 2). 파일 형식은 바뀌지 않습니다.
- `documents.stellar.yaml`(형식 `stellar-documents`)과 `documents/<slug>/`: 둘째 root 문서부터 generation root 순서로 목록에 두고, 문서 폴더 하나는 첫 문서와 같은 codec·배치입니다. 폴더의 catalog는 그 문서의 Text style 표만 담습니다. 컴포넌트·token·이미지 record는 프로젝트 전체 의미라 첫 문서 쪽에만 씁니다(ADR-0131 결정 3).
- `style-defaults/`: 기본값 세트 파일(ADR-0082 결정 3·4)은 `stellar.yaml`이 고르는 프로젝트 설정이고 이 codec의 파일이 아닙니다. 원본 파일 집합에서 빼지만(`session::read_source_dir`), 아래 크기 한도에는 셉니다.
- 이 배치에 없는 경로의 `.stellar.yaml`은 모르는 경로로 거부합니다. AppleDouble 파일은 아래 그 밖의 규칙 절입니다.
- 프로젝트 열기(`session::read_source`: 앱 창·CLI·MCP 관찰)는 `document.stellar.yaml` 없이 다른 문서 원본 파일이 있으면 원본 없는 프로젝트가 아니라 오류로 봅니다(ADR-0152 결정 4). 컴포넌트·token 원본(`components/`·`tokens/`, `session::is_library_path`)과 기본값 세트 파일만 있는 폴더는 원본 없는 프로젝트입니다. `check-project`와 적합성 corpus는 넘겨받은 `design` 폴더를 원본으로 읽으므로, `document.stellar.yaml`이 없으면 컴포넌트·token 원본만 있는 폴더도 첫 문서 참조 오류로 거부합니다. 두 경로의 오류 위치는 아래 읽기 오류 표의 마지막 두 행입니다.

```yaml
# document.stellar.yaml
format: stellar-document
schema_version: "4"
document:
  id: "<StableId>"
  display_name: "..."
pages:
  -
    id: "<StableId>"
    display_name: "..."
    views:
      - "pages/home/main.stellar.yaml"
```

```yaml
# pages/home/main.stellar.yaml
format: stellar-view
schema_version: "4"
view:
  id: "<StableId>"
  display_name: Main
  root_frame: "<StableId>"
nodes:
  - ...                                             # node, StableId 오름차순
  -
    "$ref": main/grid-1a2b3c4d5e6f.stellar.yaml     # 하위 파일, 경로 오름차순, node 뒤
```

```yaml
# pages/home/main/grid-1a2b3c4d5e6f.stellar.yaml
format: stellar-frame
schema_version: "4"
frame: "<이 파일 root Frame StableId>"
nodes: [...]
```

```yaml
# pages/home/main/grid.part-7f8e9d0c1b2a.stellar.yaml
format: stellar-part
schema_version: "4"
parent: "<부모 node StableId>"
nodes: [...]               # parent의 자식 일부와 그 아래, StableId 오름차순. 나뉜 Frame·묶음은 node 뒤에 $ref
```

### 파일 이름

- 페이지·View·token set 파일과 추가 root 문서 폴더의 이름은 표시 이름의 ASCII slug(소문자·숫자·`-`, 최대 64자)입니다. slug가 비면 종류 이름(`page`, `view`, `tokens`, `document`)입니다. 정체성은 파일 안의 StableId이고 reader는 파일 이름을 식별에 쓰지 않습니다.
- slug가 이름을 다 담지 못하면(slug가 비었거나 이름에 ASCII가 아닌 문자·숫자가 있으면) 처음부터 `-<StableId SHA-256 앞 12자리>`를 붙입니다. 예: View "설정" → `view-<hash12>`, "설정 1" → `1-<hash12>`. 그래서 한국어 이름의 항목은 다른 항목이 생겨도 이름이 바뀌지 않고, 두 브랜치가 각각 더한 항목은 다른 파일입니다(ADR-0147 결정 4).
- 그 밖의 항목은 같은 폴더에서 slug가 겹칠 때만 겹친 항목 모두에 접미사를 붙입니다. 처음부터 접미사가 붙는 항목은 겹침 수에 넣지 않습니다. 접미사 없는 이름이 다른 항목의 `<slug>-<hash12>`와 글자까지 같으면 그 항목에도 접미사를 붙입니다.
- 분할 Frame 하위 파일은 항상 `<slug>-<StableId SHA-256 앞 12자리>`입니다(slug가 비면 `frame`).
- 묶음 파일의 첫 묶음은 `<부모 이름 slug>.part-<부모 hash12>`, 둘째 이후 묶음은 `<부모 이름 slug>.part-<부모 hash12>-<시작 자식 hash12>`입니다(slug가 비면 `node`, hash12는 StableId SHA-256 앞 12자리).
  - 모든 묶음 이름에 부모 hash12가 있어, 부모와 그 자손이 둘 다 묶음을 가지고 이름 slug가 같아도(한국어 이름은 모두 `node`, 기본 이름 "Group"은 둘 다 `group`) 경로가 겹치지 않습니다. 같은 부모의 묶음끼리는 시작 자식이 달라 겹치지 않습니다.
  - 첫 묶음 이름은 부모만으로 정해져, 첫 자식을 지우거나 더 작은 StableId의 자식이 들어와도 그대로입니다.
  - slug에는 `.`이 없어 묶음 이름은 Frame 하위 파일 이름(`<slug>-<hash12>`)과 겹치지 않습니다.

### 분할

[ADR-0147](../adr/ADR-0147-text-source-split-layout-parts-and-stable-names.md)의 규칙입니다. 결과는 모델만의 함수라 같은 모델은 같은 파일 집합·bytes가 됩니다.

- View마다 그 View root 아래 node만 나눕니다. 하위 파일은 그 View의 `pages/<page>/<view>/` 폴더에 둡니다.
- node 크기는 그 node 하나만 담은 `nodes:` 목록을 canonical writer로 쓴 텍스트의 bytes이고, 하위 tree 크기는 그 node와 모든 자손의 node 크기 합입니다.
- 하위 tree 크기가 64 KiB(65,536 bytes) 이상인 Frame(View root 제외)은 자기 하위 파일(`stellar-frame`)입니다. 크기 순위가 아니라 Frame마다 자기 크기로 정합니다.
- 각 node가 들어갈 파일에서 차지할 몫은 자기 node 크기, 나뉜 Frame 자식마다 `$ref` 한 줄(256 bytes로 셈), 나뉘지 않은 자식들의 몫의 합입니다. 아래에서 위로 셉니다. 몫이 파일 한 개에 쓸 수 있는 크기(1 MiB에서 1 KiB를 뺀 값, View root는 View 파일 머리 크기도 뺌)를 넘으면 그 node의 자식 목록 전체를 묶음 파일(`stellar-part`)로 나눕니다. 나뉜 Frame 자식은 `$ref` 한 줄(몫 256 bytes)로 묶음에 들어가므로 그 node의 파일에는 묶음 `$ref`만 남고, 그 node의 몫은 자기 크기와 묶음 `$ref` 줄들이 됩니다. 그래서 나뉜 Frame 자식이 수천 개인 부모도 저장됩니다.
- 묶음 경계: 자식 전부(나뉜 Frame 자식은 `$ref` 한 줄, 몫 256 bytes)를 StableId 오름차순으로 늘어놓습니다. 자식 `c`(몫 `b`)는 `SHA-256("stellar/part-boundary/v1\0" ‖ c의 StableId 16 bytes)`의 앞 8 bytes를 big-endian 수 `u`로 읽어 `u × 262,144 < b × 2^64`이면 새 묶음을 시작합니다(평균 묶음 약 256 KiB). 첫 자식은 첫 묶음을 시작합니다. 묶음에 다음 자식을 더하면 파일 한 개 크기를 넘을 때도 그 앞에서 자릅니다.
- 부모 몫이 이 경계를 넘나드는 편집 하나(경계 바로 아래에서 자식을 더하거나 이름을 길게 바꿈, 또는 그 반대)는 그 부모의 자식 목록 전체를 부모 파일과 묶음 파일 사이에서 한꺼번에 옮깁니다. Git에는 큰 diff로 보입니다. 그 뒤의 편집은 묶음 한두 개만 바꿉니다(ADR-0147 결정 2).
- node 하나가 파일 한 개보다 크거나, 묶음 `$ref` 줄만으로 넘거나, View 파일 머리가 1 MiB에서 머리 여유 1 KiB를 뺀 값 이상이면 쓰지 않습니다. 오류에 View 파일, 원인 node의 StableId·이름, 직계 자식 수, 어림 크기를 넣습니다.

### 참조와 읽기

- 파일 안의 node는 부모가 같은 파일에 있어야 합니다. Frame 하위 파일 root의 부모는 그 파일을 참조한 파일에 있거나, 참조한 파일이 묶음 파일이면 그 묶음의 `parent`입니다. 묶음 파일 `parent`는 그 파일을 참조한 파일의 node입니다(같은 부모의 묶음끼리는 서로 참조하지 않음). 묶음 파일에는 `parent`의 자식(node 또는 Frame `$ref`)이 하나 이상 있어야 하고 `parent` 자신은 없어야 합니다. 나뉜 Frame 자식만 든 묶음에는 node 없이 `$ref`만 있습니다.
- `$ref`는 참조 파일 기준 아래쪽 상대 경로입니다. 대상의 `format`이 `stellar-frame`(`frame` 키)이나 `stellar-part`(`parent` 키)여야 합니다. 참조하지 않은 파일, 두 번 참조한 파일, 모르는 경로, symlink는 거부합니다. View 파일에서 `$ref`를 따라온 횟수가 문서 깊이 상한(64)의 두 배(128)를 넘으면 거부합니다(묶음이 참조한 Frame 하위 파일은 묶음 자식과 같은 node 깊이라 `$ref` 두 번에 node 깊이가 하나 이상 늘어남, ADR-0164 결정 4).
- reader는 배치 규칙(어느 Frame을 나눴는지, 묶음 경계, 파일 이름)을 검사하지 않습니다. 이전 규칙(직계 자식 2,000개·큰 Frame 우선 분할, 접미사 없는 이름)으로 쓴 원본도 읽고, 다음 저장이 위 규칙으로 다시 씁니다.

### 크기 한도

[ADR-0148](../adr/ADR-0148-text-source-size-limits-for-read-and-write.md)의 한도입니다(보안 명세 §4.1).

- 파일 하나 1 MiB, `design/` 아래 모든 `.stellar.yaml`(기본값 세트·추가 root 문서 포함) 32,768개, 합계 1 GiB까지 읽습니다(ADR-0164 결정 2). 그 가운데 `components/` 바로 아래 컴포넌트 정의 파일은 4,096개, 합계 64 MiB까지입니다. 컴포넌트 원본만 읽는 경로(병합 적용, HEAD 컴포넌트 라이브러리, 원본 없는 변환)의 한도와 같은 값이라, 전체 원본이 읽히면 그 경로들도 읽힙니다. 읽기는 내용을 읽기 전에 목록과 metadata 크기로 판정하고, 넘으면 어느 한도인지와 실제 값을 알립니다.
- 쓰기(원본 저장, export)도 쓰기 전에 같은 한도를 검사합니다. 새로 쓸 파일과 디스크에 남는 다른 `.stellar.yaml`을 합쳐 넘으면 아무것도 쓰지 않습니다.

### 그 밖의 규칙

- 문서는 Text style 표를 담지 않고 catalog 항목을 참조합니다.
- root 문서는 첫 문서(`document.stellar.yaml`)와 `documents.stellar.yaml`이 가리키는 추가 root 문서입니다(ADR-0131 결정 3). 앱 창·CLI·MCP 편집과 저장은 첫 문서를 다루고, 추가 root 문서 파일은 CLI·MCP가 그 문서를 바꿀 때만 씁니다(아래 저장 절, ADR-0151).
- 이름이 `._`로 시작하고 내용이 AppleDouble 머리(`00 05 16 07`)로 시작하는 파일은 macOS가 exFAT 같은 볼륨에 만드는 속성 파일이라 원본이 아닙니다. 읽기는 건너뛰고 저장은 건드리지 않습니다(ADR-0149 결정 7). 이름만 `._`인 보통 텍스트는 원본으로 읽습니다.
- hard link가 없는 볼륨에서는 새 원본 파일을 대상이 없음을 확인한 뒤 rename으로 게시합니다(ADR-0149 결정 8).
- `export-project`는 저장된 generation(로컬 cache)의 chunk 전체(문서 chunk, component library, asset metadata)와 `design/`의 컴포넌트·interface 원본을 소비하고, 다시 읽은 의미가 같을 때만 새 폴더에 씁니다. root 문서가 하나인 generation만 받습니다(`project::from_saved`). 출력이 프로젝트 루트 안이면 거부합니다. 이 검사는 generation이 원본이던 기본 저장 전환(V.10.7) 전의 이중 원본 방지 규칙(ADR-0061 결정 5)에서 왔고 전환 뒤에도 그대로입니다. 원본 없이 옛 배치만 있는 프로젝트(root 문서가 둘 이상인 것 포함)는 앱·CLI·MCP 열기의 관찰과 `stellar cache migrate --convert`가 원본으로 바꿉니다(ADR-0131 결정 3).

### 저장

앱 창·CLI·MCP 저장은 원본 파일 집합을 다시 만들 때 의미가 바뀐 파일만 씁니다([ADR-0150](../adr/ADR-0150-incremental-source-encoding-and-hand-edit-preservation.md)).

- 인코딩 결과가 디스크 bytes와 같으면 쓰지 않습니다. 다르더라도 디스크 파일을 제한 loader로 읽은 값이 새 텍스트의 값과 같으면(주석, 따옴표 유무, 들여쓰기, 흐름 표기만 다름) 쓰지 않고 디스크 bytes를 그대로 둡니다. 컴포넌트 원본은 읽어서 다시 쓴 정규 텍스트가 같아도 그대로 둡니다(v1\~v3 포함).
- 의미가 바뀐 파일은 이 절의 정규 텍스트로 씁니다. 그 파일의 주석은 남지 않습니다. 키 순서를 바꾼 파일은 값이 달라 다시 씁니다. 손으로 바꾼 파일 이름은 그 경로를 참조하는 파일을 다시 쓸 때 정규 이름으로 돌아갑니다.
- 원본이 이미 있으면 앱 창·CLI·MCP 저장은 `components/`·`interfaces/`·`tokens/` 파일을 쓰지 않습니다.
- 첫 문서만 바꾼 저장은 추가 root 문서 파일(`documents.stellar.yaml`·`documents/`)을 쓰지 않습니다. CLI·MCP가 추가 root 문서를 바꾸면 `documents/`의 바뀐 파일을 씁니다([ADR-0151](../adr/ADR-0151-multi-root-source-writes-and-own-save-sync.md)).
- 쓰기 전에 다시 만든 파일마다 다시 읽어 의미가 같은지 보고, 파일 사이 규칙을 확인합니다: View 파일에서 `$ref`로 닿는 파일이 그 View의 파일과 정확히 같음, 모든 node가 정확히 한 파일에 있음, 위 "참조와 읽기"의 부모·묶음 규칙(Frame 하위 파일 root의 부모는 참조한 파일의 node이거나 참조한 묶음의 `parent`, 묶음 `parent`는 참조한 파일의 node, 묶음 안 node의 부모는 그 `parent`이거나 같은 파일의 node, 빈 묶음 없음), View 파일에서 따라온 `$ref` 횟수가 문서 깊이 상한(64)의 두 배 이하([ADR-0147](../adr/ADR-0147-text-source-split-layout-parts-and-stable-names.md) 결정 2·5, [ADR-0150](../adr/ADR-0150-incremental-source-encoding-and-hand-edit-preservation.md) 개정). reader가 다시 읽을 수 없는 배치면 아무것도 쓰지 않고 거부합니다.
- 저장 속도를 위한 기록(`.stellar/cache/text-source.layout`)은 Git 밖 로컬 cache이고 원본 형식이 아닙니다. 없거나 깨졌거나 다른 인코더 판이 만들었으면 저장이 모든 파일을 다시 만들어 판정합니다.

### token set

```yaml
format: stellar-tokens
schema_version: "4"         # 계산 token이 있으면 "5"(식 문장)
set:
  id: "<StableId>"
  name: "Brand"
tokens:                     # id 오름차순, 이름은 set 안에서 유일
  -
    id: "<TokenRef>"
    name: "space/4"
    expression: "<기본 표현식 리터럴 node id>"
    type: length
    value: "16px"
  -
    id: "<TokenRef>"
    name: "space/gutter"
    value_type: length      # 리터럴 하나로 쓸 수 없는 기본 식(계산 token)
    expression: "<식 root node id>"
    formula: "{token <TokenRef>} * 2"
```

## 식 문장(schema 5)

[ADR-0161](../adr/ADR-0161-expression-formula-text-and-readable-semantics.md)의 문법입니다. 리터럴 하나인 식은 위
리터럴 형식(`expression`·`type`·`value`)이고, 그 밖의 식은 root node id(`expression`)와 식 문장(`formula`)입니다. 문법은
[`stellar_expressions::text`](../../crates/expressions/src/text.rs), 값 리터럴은
[`source_v4/formula.rs`](../../crates/project/src/document_io/source_v4/formula.rs)입니다.

| 요소 | 표기 | 예 |
|---|---|---|
| 연산 | `+ - * / %`, `== != < <= > >=`, `and or`, 단항 `-`·`not`(결합 수준 순, 비교는 이어 쓰지 않음) | `{token …} * 2 + 4px` |
| 참조 | `{token <id>}`, `{property <id> 0x0108 …}`, `{component-property <id>}`, `{env <이름>}`, `{context <id>}` | `{env viewport_width}` |
| 함수·조건 | 함수 registry 이름 `name(a, b)`, `if(c, a, b)`, `match(x, <리터럴> => a, else => b)` | `clamp(x, 4px, 16px)` |
| 리터럴 | `true`, `"문자열"`, `enum(<타입>) <variant>`, `null(<타입>)`, CSS 값(`16px`, `#ff0000`), `gradient(…)`, `shadow(…)`, `resource(<id>)`, `typography(…)` | `null(color)` |
| node id | child는 부모 id·slot에서 유도한 id가 기본이고 다를 때만 `@<uuid>`, 공유 node는 `^<uuid>` | `(a + b)@<uuid>` |

- 정규형(연산자 양옆 공백 하나, 인자 구분 `, `, 필요한 괄호만)만 받습니다. 식의 AST 깊이는 64단계까지이고(왼쪽 결합 연산
  줄은 항 수가 깊이), 괄호·단항 접두·호출 인자 같은 문법 중첩은 128단계까지입니다. 넘으면 쓰기와 읽기가 모두 오류입니다.
- 식 문장이 하나라도 있는 token set·Context·컴포넌트 interface 파일은 `schema_version: "5"`, 없으면 `"4"`입니다. node
  항목 `bindings`의 식 문장·값 리터럴은 View·Frame·묶음 파일(과 단일 View 원본)의 버전을 바꾸지 않습니다(ADR-0162, 아래
  Binding 절). `"4"`
  파일의 옛 표기(token `ast`, Context `default_ast`·`ast`, interface `<접두>_ast`: canonical AST bytes hex)도 계속 읽고,
  다시 쓰면 식 문장입니다. `"4"` 파일의 식 문장과 `"5"` 파일의 hex 표기는 거부합니다.
- Context 원본은 key default를 `default_expression`·`default_formula`, provision 값을 `expression`·`formula`로 씁니다.
  컴포넌트 interface는 `<접두>_expression`·`<접두>_formula`(`default`·`initial`·`condition`·`to`)입니다.
- 식 문장을 읽지 못하면 메시지에 문장 안 위치를 `식 문장 <N>번째 문자`로 적습니다. N은 파일 줄·열처럼 1부터 센 문자
  열이고, 문장이 끝나서 난 오류는 문장 길이 + 1입니다. 파일 안 위치는 아래 읽기 오류 표를 따릅니다(node `bindings`의
  식은 그 node 항목의 `-`, token·Context·interface 파일의 식은 줄 없이 파일만).

## View 변수·Variant(schema 5)

View 파일 `view`의 `variables`·`variants`([ADR-0126](../adr/ADR-0126-guides-grids-view-variables-persistence.md))는
값 문장으로 쓸 수 없던 값을 식 문장 값 리터럴(`gradient(…)` 등)로 쓰고, Variant override를 사람이 읽는 목록으로 씁니다
(ADR-0161 결정 6).

```yaml
variants:
  -
    id: "<Variant id>"
    when:
      - "<변수 id> = enum(3329) 1"
    properties:                              # 속성 patch, 경로 순(경로를 경로 문법으로 읽은 뒤 " = ")
      - "<node id> 0x0104 = #ff0000"
    structure:                               # 구조 patch, node id 순
      - "<node id> delete"
      - "<node id> move <부모 id> <순서 키>"
      -
        add: "<새 node id>"                  # 또는 replace: "<base node id>" + id: "<새 node id>"
        parent: "<부모 id>"
        order_key: "80"
        kind: frame
        visible: "true"
        locked: "false"
        display_name: "…"
        payload: …                           # node 항목과 같은 payload 문법
    slots:                                   # (인스턴스, slot) 순
      - "<인스턴스 id> <slot id> = <content id 목록|none>"
      - "<인스턴스 id> <slot id> reset"
```

- View 변수 기본값·Variant 조건·override 목록에 이 목록이나 새 값 리터럴을 쓰는 View 파일(다중 파일·단일 View)은
  `schema_version: "5"`, 아니면 `"4"`입니다. node `bindings`의 값 리터럴은 세지 않습니다(ADR-0161 교차 검토 개정). `"4"` 파일의 옛
  표기(`overrides`·`bytes` hex)도 계속 읽습니다.
- 해석할 수 없는 node payload bytes만 `payload_bytes`(hex), 해석할 수 없는 typography 값만 `typography_bytes(<hex>)`로
  보존합니다.

## node 속성 Binding

[ADR-0162](../adr/ADR-0162-node-binding-persistence.md). binding은 target 경로의 root인 node 항목의 선택 키 `bindings`에
binding StableId 순으로 씁니다. 새 선택 키라 파일 버전은 바뀌지 않습니다. 이 키는 문서 node(View·Frame·묶음 파일, 단일 View
원본)와 컴포넌트 정의 파일(`components/`)의 node가 받습니다. 정의 node의 owner는 그 컴포넌트(`component <컴포넌트 StableId>`)만
받습니다(ADR-0165 결정 1, 위 컴포넌트 원본 절).

```yaml
bindings:
  -
    id: "<binding StableId>"
    property: "0x0108"                       # 이 node 기준 속성 경로(key 16진, 끝 [index] 또는 ["key"])
    value_type: length
    owner: "node <StableId>"                 # 이 node 자신. 또는 "component <StableId>"
    expression: "<식 root node id>"
    formula: "{token <TokenRef>} * 2"        # 리터럴 하나면 type·value
```

## asset catalog

`design/assets/catalog.stellar.yaml` 하나가 이미지 asset record, 등록 글꼴, 문서별 Text style 표의 원본입니다. 문서·View·컴포넌트는 asset StableId·글꼴 file hash·style index로 참조만 합니다. 저장은 참조 없는 이미지 record도 그대로 씁니다(undo가 되살릴 수 있음). 정리는 명시 명령 `stellar assets gc`뿐입니다(ADR-0159 결정 5).

```yaml
format: stellar-asset-catalog
schema_version: "4"
images:                      # asset StableId 오름차순
  -
    id: "<asset StableId>"
    content-hash: "sha256:<hex64>"
    media-type: "image/png"
    size: "3"
    source: none | "project <상대 경로>" | "external <출처 지문> <파일 이름>"
fonts:                       # file hash 오름차순, 어떤 문서든 참조해야 함
  -
    file-hash: "sha256:<hex64>"
    asset-id: "<StableId>"
    format: "font/ttf"       # font/ttf·font/otf·font/collection·font/woff·font/woff2
    faces:
      -
        family: none | "..."
        subfamily: none | "..."
        postscript: none | "..."
    license-state: unknown | allowed | restricted | user-confirmed
    license-name: none | "..."
    license-url: none | "..."
    copyright: none | "..."
    notes: none | "..."
    content-hash: "sha256:<hex64>"   # 글꼴 파일 asset record
    media-type: "font/ttf"
    size: "1024"
    source: none | ...
text-styles:                 # 문서 StableId 오름차순, 각 항목은 위 Text style 표
  - ...
```

읽은 글꼴·asset 값은 binary record로 다시 인코딩해 원본 bytes와 같은지 확인합니다. 보존된 unknown optional field가 있는 record, 문서마다 다른 record를 가진 같은 file hash, 값이 문자열 `none`인 이름·라이선스 field는 쓰지 않습니다.

## node 위치(source span)

`stellar query <design 폴더> --source-span <node StableId>`는 node 항목의 파일(`design/` 기준)과 시작·끝 줄(1부터, 끝 포함)을 돌려줍니다. 줄은 디스크 파일 기준입니다. 손으로 고친 파일(따옴표 없는 id, `- id:` 압축 표기, id가 첫 키가 아님, 항목 안 빈 줄·주석, flow 표기)도 reader와 같은 제한 loader로 읽어 찾습니다(ADR-0149 결정 3).

- 시작 줄은 최상위 `nodes` 목록에서 그 항목의 표시 `-`가 있는 줄입니다. `-`가 없는 flow 항목은 첫 내용 줄입니다.
- 끝 줄은 다음 항목(또는 목록 다음 token) 앞의 마지막 내용 줄입니다. 빈 줄과 주석만 있는 줄은 넣지 않습니다.
  - flow 항목(`{…}`)은 닫는 괄호가 있는 줄까지입니다. 괄호만 있는 줄이어도 넣습니다.
  - 항목의 마지막 값이 block scalar(`|`, `>`)면 그 내용 줄은 `#`로 시작해도 주석이 아니라 내용입니다. 내용 줄은 내용 들여쓰기(첫 내용 줄의 들여쓰기, 들여쓰기 표시 `|2` 같은 수가 있으면 부모 들여쓰기 + 그 수) 이상으로 들여쓴 줄입니다. 그보다 덜 들여쓴 `#` 줄은 제한 loader가 주석으로 읽으므로 넣지 않습니다.
  - **현재 구현**(`source_v4::span`의 block scalar 끝 찾기)은 부모보다 더 들여쓴 줄을 모두 내용으로 보아, 부모보다는 더 들여썼지만 내용 들여쓰기보다 덜 들여쓴 `#` 주석 줄도 끝 줄에 넣습니다. 이 차이는 span 쪽을 고칠 대상입니다.
- `$ref` 항목과 id를 StableId로 읽을 수 없는 항목은 표에 없습니다.

## Git 병합

줄이 병합 단위입니다. 사이에 바뀌지 않은 줄이 있는 두 속성(예: `background-color`와 `width`)은 일반 `git merge`로 합쳐집니다. registry 순서에서 바로 이웃한 두 줄(`width`·`height`, 이웃한 모서리)을 서로 다른 브랜치가 바꾸면 일반 Git에서는 텍스트 충돌로 남습니다. `stellar merge-driver install`로 등록한 신뢰 프로젝트에서는 줄 병합이 충돌하면 merge driver가 속성 단위로 합칩니다. 같은 속성을 서로 다른 값으로 바꾼 경우처럼 합칠 수 없으면 충돌로 남고, `stellar merge-driver resolve`로 해결합니다.

## 읽기 오류와 위치

다중 파일 원본을 읽지 못하면 오류에 파일(`design/` 기준)과 1부터 센 줄·열을 붙입니다(ADR-0149 결정 5·6). `stellar text-source check-project`는 메시지 앞에 `경로:줄:열`을 쓰고, 열기·외부 변경의 진단(`SourceDiagnostic`)은 같은 위치와 아래 code를 냅니다(문서 파일이 없을 때만 표의 마지막 두 행처럼 경로마다 다름). CLI·MCP snapshot의 `issues`(`stellar validate`·`query project` 등)는 code가 `source-unreadable`이고, 아래 code는 message 앞 `[code]`로 싣습니다(위치는 `path`·`line`·`column`). 컴포넌트 원본만 읽는 경로(`component-source check`, `query components`·`component`)도 같은 위치(`components/<파일>`)와 분류를 냅니다(ADR-0148·0149 교차 검토 개정).

| 원인 | 위치 | 진단 code |
|---|---|---|
| 제한 YAML 문법 오류(중복 키, anchor, tag 등) | loader가 가리킨 곳 | `yaml-syntax` |
| 남은 Git 병합 충돌 표시(줄 맨 앞 `<<<<<<<`·`\|\|\|\|\|\|\|`·`>>>>>>>`, 줄 전체 `=======`) | 경로 순서로 첫 파일의 첫 표시 줄, 열 1. 내용을 읽은 뒤의 다른 원인보다 먼저 알림. 목록·크기·UTF-8 단계에서 읽기가 실패하면(예: 충돌로 1 MiB를 넘은 파일) 충돌 표시 검사 전에 그 오류 | `merge-conflict` |
| 파일 하나 1 MiB 초과, 원본 파일 수·전체 크기·컴포넌트 몫 상한 초과(ADR-0148) | 그 파일. 합계 한도는 목록 순서로 처음 넘긴 파일(파일 수는 목록이 상한에서 멈추므로 "상한+1개 이상"), 1 MiB 초과가 여럿이면 같은 순서의 첫 파일. 목록은 폴더마다 이름순이고 하위 폴더는 그 이름 자리에서 먼저 훑음(경로 문자열 순서와 달리 `x/` 안 파일이 `x.stellar.yaml`보다 앞) | `file-too-large` |
| 파일을 읽지 못함(권한 등 I/O) | 그 파일(줄 없음). `check-project` 종료 코드는 I/O 종류를 따름 | `io` |
| UTF-8이 아님 | 첫 잘못된 byte의 줄·열. 열은 loader처럼 맨 앞 BOM 다음 문자부터 셈 | `invalid-source` |
| `nodes` 항목의 모르는 키 | 그 키. 같은 이름의 정상 키가 함께 있어 어느 쪽인지 정할 수 없으면 그 항목의 `-` | `unsupported-source` |
| `nodes` 항목의 빠진 키, 값 정규형 위반, 모르는 node 종류, 순서 위반, 부모 위치 위반 | 그 항목의 `-`(메시지에 `node <id>`) | `invalid-source` 또는 `unsupported-source` |
| node 항목 `modifiers`·`layout` 안의 오류 | 모르는 키(modifier `kind` 오타, 모르는 layout longhand)는 그 키. modifier 값 오류는 그 modifier 항목의 `-`, layout 값 오류는 그 longhand 키. 메시지에 `node <id>: modifier <번호>(<id>)` 또는 `layout` 문맥(ADR-0149 교차 검토 개정) | `invalid-source` 또는 `unsupported-source` |
| View·문서 파일의 키·값 오류 | 그 파일의 해당 키(모르는 키는 그 키). View 변수·Variant 오류는 `view` 키이고, 그 표기와 파일 버전이 맞지 않으면 `schema_version` 키. 가리킬 키를 정할 수 없으면 줄 없이 파일만 | 원인 종류 |
| `$ref` 항목의 오류(없는 대상, 위쪽·절대 경로, 같은 파일 두 번 참조, 경로 순서 위반, node 앞의 `$ref`) | 그 `$ref` 항목의 `-` | `invalid-source` |
| Frame 하위 파일·묶음 파일의 머리와 규칙(형식이 `stellar-frame`·`stellar-part`가 아님, root node 없음, 묶음에 `parent`의 자식 없음, `parent`가 참조한 파일에 없음) | 그 하위 파일의 해당 키(`format`·`frame`·`parent`, root·자식 규칙은 `nodes`) | `invalid-source` 또는 `unsupported-source` |
| catalog·Context·token·interface 파일의 오류 | 모르는 키는 그 키(같은 이름이 직접 키와 안쪽 키로 함께 있거나 안쪽에 여러 번 있으면 파일만). 값·식 문장·버전 오류는 줄 없이 파일만(ADR-0149 결정 5). 파일 사이 검사인 catalog Text style 표 오류는 `text-styles` 키, 중복 token set id는 `set` 키 | 원인 종류 |
| 컴포넌트 정의 파일의 오류 | 모르는 키는 오류가 난 자리(최상위·`component` mapping·`nodes` 항목)의 허용 키로 찾아, 같은 이름이 안쪽에 있어도 그 키의 줄·열(ADR-0165 결정 4. 예: 최상위에 더한 `name`은 `component.name`이 아니라 그 줄). 그 밖의 값·버전 오류와 정의 node Binding 검사 오류(owner·target)는 줄 없이 파일만 | 원인 종류 |
| 문서 validator 위반(파일 사이 id 중복, 부모 순환, OrderKey 중복, layout 기록 등) | 첫 위반의 node 항목·View·페이지 정의. Binding 위반은 그 binding 항목의 해당 키(`id`·`owner`·`property`). id 중복이면 먼저 나온 곳도 메시지에 적음 | `invalid-source` |
| 모르는 경로, 참조하지 않은 파일, symlink | 그 파일(줄 없음) | `invalid-source` |
| `document.stellar.yaml`이 없음: `check-project`·적합성 corpus(넘겨받은 폴더를 원본으로 읽음) | `document.stellar.yaml`(줄 없음, 첫 문서 참조 오류). 컴포넌트·token 원본만 있는 폴더도 같음 | `invalid-source` |
| `document.stellar.yaml` 없이 다른 문서 원본 파일이 있음: 프로젝트 열기(관찰·앱 창·CLI·MCP snapshot, ADR-0152 결정 4) | 위치 없음(`path`·`line`·`column` 없음). 메시지에 남은 문서 원본 파일 하나(폴더마다 이름순으로 훑은 첫 파일, 예: `assets/catalog.stellar.yaml`)를 적음. 컴포넌트·token 원본과 기본값 세트 파일만 있으면 오류가 아니라 원본 없는 프로젝트 | `invalid-source` |

모르는 키 오류는 같은 이름의 정상 키 줄을 가리키지 않습니다. 오류를 낸 mapping의 직접 키가 허용되지 않은 이름이면 그 키이고, 허용된 이름이면 더 안쪽에서 한 번만 나오는 같은 이름 키입니다(예: payload 안에 잘못 넣은 `display_name`은 node의 `display_name` 줄이 아니라 그 줄). 위치를 정할 수 없으면 오류를 낸 항목이나 파일만 가리킵니다.

충돌 표시는 merge driver(`stellar merge-driver install`)를 쓰지 않은 텍스트 merge가 남깁니다. `stellar merge-driver resolve`로 해결하거나 표시를 지운 뒤 다시 엽니다.
