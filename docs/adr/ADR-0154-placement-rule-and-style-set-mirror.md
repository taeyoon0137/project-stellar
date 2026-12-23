# ADR-0154: 배치 판정 하나와 모델의 기본값 세트 거울

## Status

Accepted (2026-12-01).

- ADR-0082 결정 1("레이아웃, scene, 속성 탭, CLI·MCP 출력, codegen이 모두 같은 해석 함수 하나")을 배치 판정까지 넓힙니다.
- ADR-0089 결정 4·9, ADR-0125 결정 3·6, ADR-0134 결정 2를 개정합니다. 각 ADR에 개정 절을 더했습니다.
- 점검에서 재현한 지적 I14(사용자 기본값 세트가 scene·캔버스·PNG·SVG에 반영되지 않음), I16(layout style cache key 충돌),
  I17(배치·크기 규칙이 경로마다 다름), I19·P09(한 longhand 판정이 전체 해석과 문자열 복제를 함), P10(layout 입력 hash의
  u128 나머지 연산), P07(cold 첫 상호작용)을 다룹니다.

## Context

- 값은 `style_defaults::resolve` 하나로 풀지만, 그 값을 어떤 배치로 쓰는지는 세 곳이 따로 정했습니다.
  - scene(`scene::document::layout::placement_rule`): 부모의 풀린 `display`가 `flex`·`grid`이거나 자식이 `position`을
    명시하면 layout 결과로 그리고, 그 밖에는 저장 transform으로 그립니다(ADR-0125 결정 3).
  - Web·React Native·native 내보내기(`ops::export_css::plan_element`): 부모가 `display`를 명시하기만 해도(`block`
    포함) 흐름 부모로 보았습니다. `position: absolute`를 명시하고 inset이 없으면 저장 이동을 `left`·`top`으로 냈습니다
    (ADR-0089 결정 4).
  - 조회·MCP: 풀린 값만 보여 주고 실제로 쓰인 배치는 보여 주지 않았습니다. 자유 배치 자식은 `position: static`으로
    보였지만 실제로는 저장 이동 위치에 놓였습니다.
- 그래서 같은 문서가 경로마다 다르게 나왔습니다(재현: `display: block`을 명시한 컨테이너의 자식은 SVG에서 저장 위치,
  `export-web`에서 block 흐름).
- ComponentInstance 상자 크기도 갈렸습니다. scene은 인스턴스를 `width`·`height` `auto`(정의 root 크기는 내용 크기)로 풀어
  흐름 컨테이너가 교차축으로 늘였고(ADR-0134 결정 2), 내보내기는 정의 root 크기로 고정했고, 조회는 `auto`를 보였습니다.
  같은 줄의 일반 Frame은 payload 크기가 언제나 명시 값이라 늘지 않았습니다.
- 모델은 활성 기본값 세트의 이름만 들고 있었습니다(ADR-0086 결정 10). `model_style_set`은 이름이 내장 세트가 아니면
  진단 없이 `css`를 돌려줬습니다. 그래서 사용자 세트를 고른 프로젝트는 캔버스 편집 판정·scene·PNG·SVG가 `css`로,
  조회·`export-web`은 사용자 세트로 풀렸습니다. migration step `split_frame_position`도 레코드에서 만든 모델(언제나
  `css`)로 흐름 부모를 판정했습니다.
- 배치 판정이 longhand 한두 개를 읽으려고 `resolve` 전체(40개 값과 값마다 세트 이름 `String` 복제)를 불렀습니다.
  ADR-0082 Performance("(노드 종류, longhand id) → 값 표 조회", "세트 이름은 세트 표 index")와 달랐습니다.
- scene의 record 없는 node style cache key가 `payload_size(...).unwrap_or((0, 0))`이라, 크기가 없는 Line과 0×0 도형이 같은
  key였습니다. 먼저 계산한 쪽 style을 다른 쪽이 써서 형제 위치가 틀리고, 증분 결과가 전체 재계산과 달랐습니다.
- layout 입력 hash의 check 값은 byte마다 `u128 % (2^61 - 1)`을 계산했고, 이것이 소프트웨어 나눗셈(`__umodti3`)이 되어
  layout 전체 계산(cold 첫 상호작용, Variant 변경)의 큰 몫이었습니다.

## Decision

1. **배치 판정은 `commands::arrange::align`의 함수 하나입니다.**
   - 판정 결과 `Placement`는 `root`·`flow`·`inset`·`free` 넷입니다. 규칙(`classify`)은 다음과 같습니다.
     - 배치 root(View root, 내보내는 root)는 `root`입니다.
     - 풀린 `position`이 `static`·`relative`이면, 부모가 흐름 컨테이너이거나 `position`을 명시했을 때 `flow`, 아니면
       `free`입니다.
     - 풀린 `position`이 `absolute`이면, `position`이나 inset(`top`·`right`·`bottom`·`left`)을 명시했을 때 `inset`,
       아니면 `free`입니다.
   - 흐름 컨테이너는 Fragment를 건너뛴 첫 상자 조상 Frame 중 **풀린** `display`가 `flex`·`grid`인 것입니다
     (`container_context`, `container_flow`). `display`를 명시했는지는 보지 않습니다. 같은 `display` 값은 명시했든
     기본값이든 같은 배치를 냅니다. 그러지 않으면 기본값과 같은 값을 명시하는 것만으로 화면이 달라집니다.
     출처(명시 여부)로 배치를 가르는 것은 아래의 `position`·inset뿐이고, 이유는 다음 항목입니다. 옛 `layout_mode`
     Frame은 흐름 컨테이너가 아닙니다.
   - 명시 여부를 보는 것은 `position`과 inset뿐입니다. 이것은 "이 node의 위치를 CSS로 정한다"는 표시이고, IX.11.9
     migration이 Free 자식에 `position: absolute; left; top`을 쓰는 것과 같은 뜻입니다. 그 표시가 없는 자식의 위치
     원본은 아직 저장 transform 이동입니다(`free`).
   - 이 판정을 쓰는 곳:
     - scene: `placement_rule`은 `flow`·`inset`을 Layout, `free`를 Stored로 바꿀 뿐입니다.
     - 내보내기: `plan_element`가 부모 문맥(`ParentLayout::context`)과 node 값으로 같은 `classify`를 부릅니다. React
       Native·SwiftUI·AppKit·Compose 출력은 이 계획을 그대로 씁니다. `ops::export_css::Placement`는 같은 타입입니다.
     - 조회·MCP: `node_layout`(CLI `query … node`, `style-defaults resolve`, MCP `document.copy_css`)의 `layout`에
       `placement`를 더합니다.
   - 내보내기에 생기는 차이(ADR-0089 결정 4 개정):
     - `display: block`을 명시한 부모의 자식은 `position`을 명시하지 않으면 `free`입니다(이전 `flow`).
     - `position: absolute`를 명시하고 inset이 없으면 `inset`입니다. inset은 `auto`(정적 위치)이고 저장 이동은 시각
       이동입니다(이전 `free`, 저장 이동을 `left`·`top`으로 냄). scene과 캔버스 inset 이동(ADR-0125 결정 8)이 이 뜻입니다.
     - `free` 요소가 inset을 명시했으면 그 inset을 내지 않고 `ignored-free-inset` 정보 진단을 냅니다. scene도 그 node를
       저장 위치에 그립니다.
     - 정보 진단 `layout-not-on-canvas`("캔버스는 아직 CSS 레이아웃 결과로 그리지 않아…")는 ADR-0125 뒤로 맞지 않습니다.
       code를 `layout-browser-measurement`로 바꾸고, 캔버스와 같은 규칙이며 브라우저 글꼴 측정과 subpixel 반올림만
       다를 수 있다고 알립니다.
2. **모델은 활성 기본값 세트를 평탄화한 결과까지 거울로 듭니다.**
   - `DocumentModel`은 `ActiveStyleDefaults`(세트 이름, 사용자 세트 원본 `UserSets`, 둘로 평탄화한 `FlatSet` 또는
     그 오류)를 듭니다. `SetStyleDefaults`와 그 undo는 이름만 바꾸고 같은 사용자 세트로 다시 평탄화합니다. 내장
     세트는 공유 평탄화 결과(`builtin_shared`)를 씁니다.
   - 문서를 연 쪽이 이름과 사용자 세트를 함께 넣습니다: ops `ProjectSnapshot::document_model`
     (`model_style_defaults`), 앱 창 session의 디스크 읽기(`read_disk_state`가 `design/style-defaults/`를 읽음).
   - 사용자 세트 파일을 읽지 못하면(파일 하나라도 형식 오류 …) 거울은 그 읽기 오류(`UserSetsReadError`: 진단 code와
     파일 경로를 담은 문장)를 함께 듭니다(`ActiveStyleDefaults::with_unreadable_user_sets`, `from_read`).
     - 내장 세트(`css`·`react-native`)를 고른 프로젝트는 그대로 풀립니다. 관계없는 세트 파일 하나 때문에 그리지 못하는
       일은 없습니다. 캔버스 엔진, `render`, 내보내기, 조회가 같은 결과입니다. 깨진 파일은 `stellar style-defaults
       list`·`show`가 파일 오류로 알립니다.
     - 사용자 세트를 고른 프로젝트는 `StyleDefaultsError::UnreadableUserSets`(code
       `style-defaults-user-sets-unreadable`)로 풀리지 않고, 문장에 진짜 원인(깨진 파일과 그 code)이 남습니다. 이전처럼
       빈 표로 풀어 "세트가 없습니다"만 남기지 않습니다. 이름만 바꾸는 `SetStyleDefaults`·undo도 같은 규칙입니다.
     - 읽기 오류를 세트 이름이 실제로 참조하는 파일로 좁히지는 않습니다. 사용자 세트 파일 읽기(`load_user_sets`)는 CLI·
       MCP 스냅샷과 같은 함수 하나이고, 사용자 세트 프로젝트에서 깨진 파일을 고칠 때까지 진단으로 보이는 편이 낫습니다.
   - 모델을 복제하거나 다시 만드는 경로는 이름만이 아니라 거울 전체를 옮깁니다(`replace_style_defaults`): 앱 crash
     복구(복구 payload에는 세트가 없으므로 창이 디스크에서 연 거울을 그대로 씁니다. 그래서 복구 뒤 저장이
     `stellar.yaml`을 되쓰지 않습니다), command lease 미리보기, 병합 결과 저장(스냅샷의 거울
     `ProjectSnapshot::model_style_defaults`를 모든 문서에 넣습니다).
     - 원본 저장(ADR-0150)은 모델 사본을 만들지 않습니다. CLI·MCP 저장(`ops::snapshot::save`)과 앱 창 저장 모두 문서 레코드와
       영속 Context로 인코딩하고(`DocumentSave`), 세트 이름은 `stellar.yaml`에서 따로 읽고 씁니다(2026-12-01 개정에서 고침).
   - `model_style_set(model)`은 `Result<&FlatSet, &StyleDefaultsError>`입니다. 풀지 못하면 `css`로 바꾸지 않습니다.
     경로마다 그 오류를 다음처럼 다루고, 원인(오류 code와 문장)을 버리지 않습니다.
     - scene `DocumentLayout::build`는 code와 문장을 `error`에 남기고, 배치를 정할 수 없어 root 밖 node를
       `layout-not-evaluated`로 뺍니다. runtime 캔버스 엔진(`CanvasLayout`)은 이 scene 결과를 그대로 씁니다.
     - 캔버스 편집(이동·크기·정렬·분배·순서·흐름 drag·inset 이동·키보드)은 그 오류를 담은
       `TransformError::StyleDefaults`로 거부합니다. drag 중 놓을 자리 미리보기(`DropTarget::Rejected`)만 고정 code
       `style-defaults`입니다. 그 drag는 시작할 때 이미 같은 오류로 거부되므로 원인은 시작 거부에 있습니다.
     - `render`(PNG·SVG), 내보내기(Web·React Native·native), 조회·MCP(`node_layout`)도 스냅샷 전체의 세트 파일 상태
       (`ProjectSnapshot::style_defaults`)가 아니라 그 문서 모델의 거울(`DocumentModel::style_set`)로 판정합니다.
       `render`는 거부 문장에, 내보내기는 `invalid-style-defaults` 진단 문장에 code와 문장을 담습니다. 조회는 `layout`
       대신 그 code의 `error`를 냅니다(조회 결과에는 지금처럼 프로젝트 문자열을 넣지 않습니다).
   - 내보내기는 파일을 다시 읽어 평탄화하지 않고 문서 모델 거울을 씁니다(ADR-0089 결정 9 개정). 거울은 스냅샷이 열 때
     읽은 사용자 세트로 만들므로 scene·`render`·조회·내보내기가 같은 세트를 씁니다.
   - `DocumentLayout::update`는 세트 이름이 아니라 평탄화한 내용으로 전체 다시 계산 여부를 정합니다(ADR-0125 결정 6
     개정). 이름이 같아도 사용자 세트 내용이 바뀌면 다시 계산합니다.
   - migration step `split_frame_position`은 `split_frame_border`처럼 활성 세트(`&FlatSet`)를 인자로 받습니다.
3. **ComponentInstance 상자 크기는 Frame과 같은 규칙입니다(ADR-0134 결정 2 개정).**
   - 인스턴스는 정의 root Frame을 그리므로, 정의 root payload 크기가 명시 `width`·`height`입니다
     (`instance_layout_record`). 흐름 컨테이너가 교차축으로 늘이지 않습니다. 같은 줄의 일반 Frame과 같습니다.
   - 인스턴스 layout record에 `width`·`height`가 있으면 그 축은 record 값이 이깁니다. `height: auto`를 명시하면 그 축은
     늘어날 수 있습니다(정의 root 크기가 내용 크기).
   - scene layout, 조회(값 출처 `explicit`), 내보내기(정의 root 크기)가 같은 크기를 냅니다. 내보내기는 인스턴스의 명시
     `width`·`height`를 지금처럼 `unsupported-layout`으로 거부합니다.
   - 인스턴스 안쪽(정의 subtree 전체)은 scene처럼 흐름 배치를 열지 않습니다. 내보내기도 인스턴스 root와 그 아래 모든
     단계(펼친 정의 node)의 자식 부모 문맥을 흐름 밖으로 두어 저장 배치(`free`)로 냅니다. Frame 기본 `display`가
     `flex`인 세트에서도 정의 root의 손자 이하가 흐름 item이 되지 않습니다. 정의 tree layout은 ADR-0125 Consequences대로
     후속입니다.
4. **한 longhand 해석은 할당하지 않습니다.**
   - `ValueSource`는 `explicit`·`default` 두 값의 고정 크기 enum입니다. 어느 세트의 기본값인지는 값을 푼 세트 이름 하나가
     정합니다(`ValueSource::label`). 값마다 세트 이름을 복제하지 않습니다. 조회·MCP 출력 형식(`default(<세트>)`)은
     그대로입니다.
   - `style_defaults::resolve_longhand(set, kind, record, payload_size, longhand)`가 longhand 하나를 `Cow`로 풉니다.
     `resolve_kind`는 longhand마다 같은 함수를 불러 규칙이 하나입니다. 배치 판정(`flow_parent`, `classify` 입력,
     `container_context`)과 scene의 Text 줄 너비가 이 함수를 씁니다.
   - scene의 record 없는 node style cache key는 (종류, payload 크기 유무와 bit, Stored 여부)입니다. Line과 0×0 도형이
     같은 key가 되지 않습니다.
5. **layout 입력 hash의 check 값은 Mersenne 축약으로 계산합니다.**
   - `x mod (2^61 - 1)`을 `(x & M) + (x >> 61)`로 두 번 접고 한 번 빼서 구합니다. 결과는 이전 `%`와 bit 단위로 같아 cache
     key와 가상 node id가 바뀌지 않습니다(무작위·경계 입력 비교 시험).
   - hash 합성 방식(부모 subtree hash가 자식 수에 비례)은 바꾸지 않습니다. 바꾸면 hash 값이 달라지므로 따로 정합니다.

## Alternatives

| 대안 | 판단 |
|---|---|
| `display`를 명시한 부모(`block` 포함)를 흐름 부모로 봄(ADR-0089 원안) | 채택하지 않음. 같은 `display: block`이 명시냐 기본값이냐로 다른 배치가 됩니다. scene에서 따르면 캔버스 편집(흐름 drag·키보드 순서·정렬)에 block 흐름 문맥을 새로 열어야 하고, 기존 문서 화면이 바뀝니다 |
| `position` 명시 여부도 보지 않고 풀린 값만으로 판정 | 채택하지 않음. 위치 원본이 저장 transform인 Free 자식(IX.11.9 migration 전)이 모두 CSS block 흐름으로 쌓여 기존 문서 화면이 바뀝니다(ADR-0125 대안표와 같은 이유) |
| 명시 `position: absolute` + inset 없음을 내보내기처럼 저장 이동 `left`·`top`으로 봄 | 채택하지 않음. CSS 뜻(정적 위치)과 다르고, 캔버스 inset 이동(ADR-0125 결정 8)이 이미 정적 위치에서 시작합니다 |
| 인스턴스 stretch 유지(ADR-0134 결정 2)하고 내보내기를 맞춤 | 채택하지 않음. 정의 root 크기를 내용 크기로 쓰면서 늘어날 수 있게 하는 CSS가 축마다 달라(`flex-basis`, `min-*` …) 근사가 됩니다. 같은 줄 Frame과도 다른 규칙입니다 |
| 모델은 이름만 두고 `SceneSourceOptions`·`LayoutInputs`에 세트를 넘김 | 채택하지 않음. 캔버스 편집 판정·migration·commands 등 모델만 받는 호출자가 많아 세트를 넘기는 자리가 경로마다 생기고, undo가 세트를 함께 되돌리지 못합니다 |
| 모델이 평탄화 결과만 듦(사용자 세트 원본 없이) | 채택하지 않음. 이름만 바꾸는 `SetStyleDefaults`와 undo가 다시 평탄화할 수 없습니다 |
| 세트를 풀지 못하면 `css`로 그리고 경고 | 채택하지 않음. 사용자 세트 프로젝트의 배치가 조용히 달라지고 그 상태로 편집 command를 만듭니다(I14) |
| `render`·내보내기·조회가 스냅샷의 세트 파일 상태 전체로 거부 판정 | 채택하지 않음. 내장 세트를 고른 프로젝트도 관계없는 파일 하나 때문에 거부되어, 같은 상태에서 그리는 캔버스 엔진과 경로마다 결과가 달라집니다 |
| 캔버스 편집 거부는 고정 code(`style-defaults`)만 냄 | 채택하지 않음. 사용자 세트 프로젝트에서 어느 파일이 깨졌는지 알 수 없습니다. 거부 오류가 세트 오류를 그대로 담습니다 |
| 사용자 세트 파일을 읽지 못하면 빈 표로 평탄화 | 채택하지 않음. 사용자 세트 프로젝트의 오류가 "세트가 없습니다"가 되어 깨진 파일을 알 수 없습니다 |
| 고른 세트의 `extends` 사슬이 참조하는 파일만 읽기 실패로 봄 | 이번에는 채택하지 않음. 사용자 세트 파일 읽기(`load_user_sets`)를 CLI·MCP 스냅샷과 나눠야 하고, 사용자 세트 프로젝트에서는 깨진 파일을 바로 알리는 편이 낫습니다 |
| 판정 결과를 변환마다 node별 표로 미리 계산 | 이번에는 채택하지 않음. 한 longhand 해석으로 판정 비용이 충분히 줄었고(Performance), 표는 증분 갱신마다 무효화 규칙이 하나 더 생깁니다 |

## Consequences

- 같은 문서가 캔버스 엔진(runtime `CanvasLayout`·캔버스 편집), `render`(PNG·SVG), `export-web`·`export-styles`·native
  내보내기, 조회·MCP에서 같은 배치와 크기를 냅니다. 재현 문서(`css`·`react-native`·사용자 세트 `mine`, `display: block` 컨테이너, flex 컨테이너 안 인스턴스)에서
  `mine.svg`가 `react-native` 결과와 byte까지 같고, `display: block` 컨테이너 자식은 SVG와 HTML 모두 저장 위치
  (`left: 100px`), 인스턴스는 SVG·HTML·조회 모두 60×30입니다. `react-native` 세트에서 정의 root의 손자도 SVG와 HTML이
  같은 저장 위치입니다(CLI 시험 `instance_grandchildren_keep_stored_positions_in_render_and_export_with_flex_defaults`).
- 관계없는 사용자 세트 파일 하나가 깨진 프로젝트:
  - 내장 세트를 골랐으면 캔버스 엔진, `render`, 내보내기, 조회가 모두 그대로 풉니다. `render` SVG는 기준 `f678705f`
    바이너리의 `render`와 byte까지 같습니다. 기준에서 실패하던 내보내기·조회(`style-defaults resolve` 포함)는 이제
    결과를 냅니다. 깨진 파일은 `stellar style-defaults list`·`show`가 알립니다.
  - 사용자 세트를 골랐으면 모든 경로가 `style-defaults-user-sets-unreadable`로 거부합니다. 깨진 파일과 그 code는 모델
    오류 값, 캔버스 엔진의 layout 오류(`DocumentLayout::error`)와 편집 거부(`TransformError::StyleDefaults`),
    `render`(PNG·SVG) 거부 문장, 내보내기 `invalid-style-defaults` 진단 문장에 남습니다. 조회·MCP는 code만 냅니다.
  - macOS 앱 화면에는 아직 이 문장이 나오지 않습니다. FFI가 캔버스 편집 오류와 layout 오류를 셸에 넘기지 않고, 셸
    캔버스는 아직 저장 transform으로 그리는 이전 행 목록(`CanvasScene`)을 씁니다. 셸에 보이는 일은 UI를 다시 설계할 때
    캔버스 엔진과 함께 연결합니다.
  - 앱 crash 복구 뒤에도 세트 거울이 열 때와 같습니다.
- 내보내기 결과가 바뀌는 경우가 있습니다(결정 1). 기존 golden 중 바뀐 것은 `display: block` 명시 부모의 자식 하나
  (`export_css` fixture node 16)이고, CLI export golden 네 개(`css`·`react-native` × Web·RN)에서 그 요소가
  `position: absolute` + `left`·`top`이 됐습니다. 조회 golden(`query-node.json`, `layout-provenance.json`)에는
  `placement`가 더해졌습니다.
- scene 결과가 바뀌는 경우: 흐름 컨테이너 안 인스턴스가 더 이상 교차축으로 늘지 않습니다. 기본값이 `absolute`인 사용자
  세트에서 inset을 명시한 node가 Layout으로 그려집니다. Line과 0×0 도형이 함께 있는 흐름 컨테이너가 올바른 위치로
  그려집니다. 그 밖의 문서(재생 fixture 포함)는 scene hash가 같습니다.
- 조회 `layout` 결과에 `placement`가 더해집니다. 인스턴스 `width`·`height`가 정의 root 크기(`explicit`)로 보입니다.
- 사용자 세트 파일을 앱 밖에서 고치면 열린 창의 외부 변경 반영이 그 파일을 다시 읽어 세트 거울을 바꿉니다(2026-12-01
  개정). 이 결정을 처음 넣을 때는 창을 다시 열어야 반영됐습니다.

## Compatibility

- 저장 형식·command codec·FFI 변경은 없습니다.
- 공개 API:
  - document: `ValueSource::Default`가 필드 없는 값이 되고 `Display` 대신 `label(set)`을 둡니다. `resolve_longhand`,
    `builtin_shared`, `ActiveStyleDefaults`(`with_unreadable_user_sets`·`from_read` 포함), `UserSetsReadError`,
    `StyleDefaultsError::UnreadableUserSets`(code `style-defaults-user-sets-unreadable`)가 생겼습니다.
    `DocumentModel::style_set`·`style_defaults_state`·`replace_style_defaults`가 생겼습니다.
  - commands: `model_style_set`이 `Result`를 돌려줍니다. `Placement`, `PlacementInput`, `classify`, `placement`,
    `container_context`, `container_flow`, `instance_layout_record`가 생겼습니다.
  - project: `split_frame_position`이 `&FlatSet`을 받습니다(제품 step 목록에는 아직 없음).
  - ops: `export_css::Placement`는 `commands`의 같은 타입입니다. `ParentLayout::flow`가 `context: FlowParent`로
    바뀌었습니다. `StyleContext::load`는 문서 모델을 받고 그 거울의 오류(`&StyleDefaultsError`)를 돌려줍니다.
    `LayoutUnavailable::StyleDefaults`의 code는 `StyleDefaultsError::code`입니다. `NodeLayout::placement`가 생겼습니다.
  - runtime: `TransformError::StyleDefaults(StyleDefaultsError)`가 생겼습니다. 이전 `TransformError::Disabled("style-defaults")`
    거부는 이 값입니다.
- CLI·MCP 출력: `layout` 객체에 `placement` 문자열이 더해집니다. 내보내기 진단 code `layout-not-on-canvas`가
  `layout-browser-measurement`로 바뀌고 `ignored-free-inset`이 생겼습니다.
- 사용자 세트 파일 하나가 깨진 프로젝트의 CLI·MCP 출력:
  - 내장 세트 프로젝트: `export-web`·`export-styles`·native 내보내기와 `query … node`·`style-defaults resolve`·MCP
    `document.copy_css`가 오류 대신 결과를 냅니다.
  - 사용자 세트 프로젝트: 조회·`style-defaults resolve`의 오류 code가 파일 오류 code(`style-defaults-unknown-longhand`
    등)에서 `style-defaults-user-sets-unreadable`로 바뀝니다. 내보내기 `invalid-style-defaults` 진단 문장은 같은 파일
    오류를 "사용자 세트 파일을 읽지 못해 세트 …을 풀 수 없습니다" 문장 안에 담습니다.

## Performance

같은 기계(Apple M3 Max, release)에서 같은 명령으로 고치기 전(`f678705f`)과 후를 번갈아 쟀습니다. 다른 빌드 여러 개가
함께 돌아(load average 19–41) 절대값이 흔들립니다. 결과는 바뀌지 않았습니다. 재생 시나리오 20개의 scene hash가 고치기
전과 모두 같습니다.

| 측정 | 고치기 전 | 고친 뒤 |
|---|---|---|
| 배치 문맥 판정(`flow_parent`), 가시 2만 fixture 23,002 node | 57.5 ms(2.50 µs/node) | 6.8 ms(0.30 µs/node) |
| scene 배치 규칙(`placement_rule`), 같은 node | 57.4 ms | 5.9 ms |
| node 하나 전체 해석(`resolve`), 같은 node | 24.4 ms(1.06 µs/node) | 6.5 ms(0.28 µs/node) |
| layout 입력 hash `write_bytes` 4 MB | 69.9 ms(17.5 ns/byte) | 15.1 ms(3.8 ns/byte) |
| 가시 2만 layout 전체 다시 계산(`rebuild_layout`) | 188.4 ms | 82.6 ms |
| 가시 2만 문서 → scene source 전체(layout 포함) | 326.2 ms | 102.5 ms |
| 재생 cold 시나리오 첫 상호작용(controllable max, 10개, 3회 최솟값) | 191–528 ms | 89–107 ms |
| 재생 Variant 변경 p50(3회 중앙값, cold / warm) | 37.2 / 74.2 ms | 23.0 / 23.7 ms |

- 앞의 여섯 줄은 점검용 계측 프로그램(`probe resolve`·`hash`·`cold 20000`)을 같은 시간대에 번갈아 실행한 값입니다. 재생은
  `cargo xtask replay run <cold 시나리오 10개> variant-change.warm.replay`(release)를 기준·고친 뒤 번갈아 3회 돌렸습니다.
- cold 첫 상호작용은 여전히 단일 상호작용 상한 10 ms(ADR-0096 결정 5)를 넘습니다. 남은 비용은 layout 엔진의 전체 계산과
  scene 변환·공간 인덱스 구성입니다. cold 정의(첫 event에서 전부 만듦)와 단일 상한을 함께 쓰는 판정은 이 결정에서 바꾸지
  않습니다.

## Security

- 새 입력 경로가 없습니다. 앱 창 session은 CLI·MCP 스냅샷과 같은 `load_user_sets`(크기·개수·symlink 제한)로 사용자 세트
  파일을 읽습니다.

## Migration

- 데이터 migration은 없습니다.
- 코드: `model_style_set` 호출자는 오류를 처리합니다(편집 거부 또는 진단). `ValueSource::Default { set }` 패턴은
  `ValueSource::Default`로 바꾸고, 표기는 `ValueSource::label(set.name())`을 씁니다.

## 개정(2026-12-01, 통합 확인: Performance 표의 기준)

- Performance 표는 이 결정만 더한 build와 `f678705f`를 비교한 값입니다. 다른 작업과 합친 build로 다시 재지 않았습니다. 특히
  재생 두 줄(cold 첫 상호작용, Variant 변경)은 합친 뒤 재생 runner가 culling·Variant 대상 변경을 함께 하므로(ADR-0158 결정 4)
  같은 명령이라도 표의 값과 비교할 수 없습니다. 계측 프로그램 여섯 줄의 결론(할당 없는 판정, Mersenne 축약)은 코드가 그대로라
  유지됩니다. 합친 build의 값은 다시 잰 뒤 이 절에 더합니다.

## 개정(2026-12-01, 외부 세트 반영·매니페스트 읽기 오류·drag 미리보기)

- **외부에서 바뀐 사용자 세트 파일을 열린 창이 받습니다.** 이전에는 외부 변경 반영(`adopt_external`)이 세트 거울을 그대로 두어,
  앱 밖에서 `design/style-defaults/*.stellar.yaml`을 고치면 창을 다시 열 때까지 앱 캔버스는 옛 세트로, CLI `render`·내보내기는 새
  세트로 풀었습니다.
  - 외부 변경 반영(`ProjectWindowSession::sync_external_hinted`)은 사용자 세트 파일을 다시 읽어(`read_user_sets`, 열기와 같은
    `load_user_sets`) 지금 거울과 다르면 바꿉니다. 감시 event가 알린 파일 목록이 있으면 그 목록에 세트 파일이 있을 때만 읽고, 세트
    파일은 원본 base 밖이라 원본 판정 목록에서 뺍니다(그래서 세트 파일만 바뀐 event는 원본 전체를 읽지 않음). 목록을 모르면(감시
    시작 직후, 넘침, 수동 반영) 늘 읽습니다.
  - 세트 이름은 창 모델의 값을 그대로 둡니다. 창이 바꿔 아직 쓰지 않은 이름을 잃지 않고, 외부에서 바뀐 `stellar.yaml` 이름을
    되쓰지도 않습니다(결정 2의 열기·저장 규칙 그대로). 깨진 세트 파일은 열기와 같이 거울이 그 읽기 오류를 듭니다.
  - 거울은 영속 레코드 밖이라 history 항목을 만들지 않습니다. 캔버스 scene이 새 세트로 다시 풀리도록 문서 revision을 하나 올리고,
    clean 창은 clean으로 남깁니다(저장할 것이 생기지 않음). 제스처(history preview) 중이면 미루고 끝난 뒤 반영합니다.
  - 원본·generation이 그대로이고 세트만 바뀌었으면 결과는 새 값 `ExternalSync::StyleDefaults`이고, 앱 runtime은 그 창에 표시 변경을
    알립니다. 세트를 바꾼 창이 있으면 창끼리 공유하던 scene(옛 세트로 평가)을 버립니다.
  - 시험: runtime `window_session::source_tests::an_external_user_style_set_edit_reaches_the_open_window_without_reopening`
    (창 거울 = 스냅샷 거울 `ProjectSnapshot::model_style_defaults`, 원본 전체 읽기 0회, clean 유지),
    `app::autosave::pipeline_tests::an_external_user_style_set_edit_drops_the_shared_scenes`.
- **앱 창이 `stellar.yaml`을 읽지 못하면 오류입니다.** 디스크 읽기(`read_disk_state`)가 `active_style_defaults` 실패를 `css`로
  바꾸던 것을 `WindowSessionLoadError::Manifest`로 알립니다. 열기·다시 불러오기는 그 오류로 실패하고, 외부 변경 반영은 반영하지
  않음(`ExternalRejection::Load`)입니다. 이 결정이 없애려던 "조용히 `css`로 바꿈"과 같은 모양이 매니페스트 쪽에 남아 있었습니다.
  보통은 프로젝트를 열 때(`stellar.yaml` probe) 먼저 실패하므로, 열기 사이에 파일이 바뀐 경우에 지납니다. 시험
  `an_unreadable_manifest_is_an_error_not_the_css_set`.
- **drag 중 놓을 자리 미리보기(`DropTarget::Rejected("style-defaults")`)는 고정 code로 둡니다.** 시작(`MoveDrag::begin`)이 같은
  오류를 원인과 함께 먼저 거부하므로, 이 분기는 drag를 시작한 뒤 세트 거울이 풀 수 없게 바뀔 때만 지납니다. 지금 앱에는
  `MoveDrag`·`FlowDrag`의 제품 호출자가 없어(2026-12-01 `rg`로 확인, 시험만 부름) 실제로 지나는 경로가 없습니다. 그래서 타입을
  바꾸지 않고 주석과 시험(`a_style_set_that_breaks_during_a_drag_rejects_the_drop_with_the_fixed_code`)으로 고정합니다. drag를 앱에
  연결할 때 원인을 실을지 다시 정합니다. 같은 시험에서 본 것: 세트가 깨진 뒤의 `commit(DropTarget::Stay)`는 자유 이동을 그대로
  적용합니다(`apply_edit`의 Move가 세트를 다시 보지 않음). 결정 2의 "캔버스 편집은 세트 오류로 거부"와 어긋날 수 있어 drag 연결
  때 함께 봅니다.
- 결정 2의 "원본 저장의 인코딩용 사본은 아직 이름만 옮긴다" 예외 문장은 원본 저장 통합 뒤 사실과 달라 고쳤습니다. 원본 저장은
  레코드와 Context로 인코딩해 모델 사본을 만들지 않습니다.

## 개정(2026-12-01, 통합: layout 입력 hash 합성 방식과 cold 값의 정의)

- 결정 5가 "따로 정한다"고 남긴 layout 입력 hash 합성 방식은 [ADR-0168](ADR-0168-layout-incremental-correctness-and-interaction-latency.md)
  결정 3(단어 단위 primary와 check)입니다. 이 ADR의 결정(check 값의 Mersenne 축약, 배치 판정 함수 하나)은 바뀌지 않습니다.
- Performance 표의 "재생 cold 시나리오 첫 상호작용"(89–107 ms)은 옛 cold 정의(측정 첫 event에서 scene·공간 인덱스·layout을
  처음부터 만듦)의 값입니다. cold 정의가 "문서를 연 직후, 그리기 경로가 빈 상태의 첫 상호작용"으로 바뀌어(ADR-0170 결정 3) 같은
  명령의 새 값과 비교할 수 없습니다. 측정 작업의 runner로 다시 잰 합친 build의 Variant 변경·cold 첫 상호작용·열기 값은
  ADR-0168의 "통합: 같은 재생 runner로 다시 잰 값" 개정 절에 있습니다. 최종 값 작업을 합치면 Variant 경로가 바뀌므로 그 build에서
  한 번 더 잽니다.
