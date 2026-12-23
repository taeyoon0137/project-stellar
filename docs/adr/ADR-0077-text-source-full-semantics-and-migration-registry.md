# ADR-0077: 텍스트 원본 전체 의미·쓰기 v4·다중 파일 배치·제품 migration registry

## Status

Accepted (2026-11-23). 엔진 lane `text-source-codec`(V.10.3·V.10.4·IX.11.21·V.10.8·V.10.9·V.10.10, V.10.7 준비)의
결정입니다. [ADR-0059](ADR-0059-text-source-files-with-chunk-cache.md)와
[ADR-0061](ADR-0061-text-source-format-and-layout.md)의 본문은 고치지 않고, 이 ADR이 다음을 대체·보완합니다.

- ADR-0061 결정 2의 Frame 파일 키 이름과 줄 순서 → 아래 결정 2.
- ADR-0061 결정 4의 쓰기 버전(View v2, 컴포넌트 v3) → 아래 결정 2(둘 다 v4).
- ADR-0061 결정 5의 컴포넌트 파일 이름 규칙과 단일 View 임시 배치 → 아래 결정 1.
- ADR-0061 결정 6의 "catalog 형식은 IX.11.21 뒤 설계" → 아래 결정 1·3(catalog 형식 확정).

## Context

- ADR-0059·0061의 텍스트 원본은 단일 View(Frame·Fragment·도형·Text·인스턴스 배치)와 Free Frame 컴포넌트만
  담았습니다. Path·Image·대부분의 modifier·Text style 표 전체·글꼴·이미지 record는 쓸 수 없어, 기존 generation을
  텍스트로 옮기면 의미가 빠졌습니다(V.10.4 미완).
- ADR-0061의 Frame 파일 키는 registry 이름과 달랐습니다(`background`, `border-color`·`border-width`, 이름순 줄).
  ADR-0074의 "CSS 속성·값 그대로" 원칙과 css-registry lane(IX.11.1·IX.11.2·IX.11.22)이 정하는 registry 어휘를
  파일이 따르지 않았습니다.
- 제품 문서 migration registry가 없어 `SavedProjectLoader::open`은 schema를 보지 않고 current generation을 열었고,
  옛 schema bytes를 읽을 고정 decoder도 없었습니다(IX.11.21).
- 앱·AI 에이전트가 같은 파일을 편집하려면 node가 어느 파일 몇 번째 줄인지 core가 알려 줘야 합니다(UX.7.5 코어).

## Decision

1. **배치(다중 파일 원본).** project 루트의 `design/` 아래에 다음을 둡니다.
   - `document.stellar.yaml`: 문서 id·이름과 페이지 목록, 페이지마다 View 파일 참조(`design/` 기준 상대 경로) 순서.
   - `pages/<page-slug>/<view-slug>.stellar.yaml`: View 하나(id·이름·root Frame)와 그 node.
   - 큰 Frame은 하위 파일 `pages/<page-slug>/<view-slug>/<frame-slug>.stellar.yaml`로 나누고 부모 파일의 `nodes`에
     `$ref: <참조 파일 기준 상대 경로>` 항목을 둡니다. 분할 임계값은 **직계 자식 2,000개** 또는 **파일 1 MiB**입니다.
     직계 자식이 2,000개를 넘는 Frame은 항상 나누고, 파일이 1 MiB를 넘으면 그 파일 안에서 하위 tree가 가장 큰
     Frame부터 나눕니다. 하위 tree가 64 KiB 미만인 Frame은 1 MiB 때문에 나누지 않습니다(작은 Frame을 하나씩 떼어
     파일이 폭증하지 않게). 그런 Frame만 남은 1 MiB 초과 파일은 쓰기를 거부합니다. 결과는 모델만의 함수입니다.
   - `components/<이름>-<hash12>.stellar.yaml`: 컴포넌트 정의 하나 = 파일 하나. 컴포넌트는 ADR-0061 결정 5의 파일
     이름(표시 이름 + StableId SHA-256 앞 12자리)을 그대로 씁니다. CLI `component-source create`는 다른 파일을
     옮기지 않고 한 파일만 만드는 증분 명령이라, 이름이 겹쳐도 다른 파일 이름을 바꿀 필요가 없는 이 규칙이 맞습니다.
     이름을 바꾸면 이 파일 하나가 옮겨져 Git rename이 됩니다.
   - `tokens/<slug>.stellar.yaml`: token set 하나 = 파일 하나. token 모델(`stellar-bindings`)은 crate 정책상
     project가 의존할 수 없어, 파일 의미는 core 값(token id·이름·기본 표현식 node id·리터럴 값)으로 정의합니다.
     `TokenSet`과의 변환은 bindings를 쓰는 계층이 맡습니다(현재 제품 generation에는 token chunk가 없습니다).
   - `assets/catalog.stellar.yaml`: 이미지 asset record, 등록 글꼴(ProjectFontRecord와 글꼴 파일 AssetRecord), 문서별
     Text style 표의 유일한 원본. 문서·View·컴포넌트는 asset StableId·글꼴 file hash·style index로 참조만 합니다.
   - 페이지·View·분할 Frame·token set 파일 이름은 표시 이름의 slug이고 정체성은 파일 안의 StableId입니다. slug는 ASCII 소문자·숫자·`-`(최대 64자)만
     쓰며(파일 시스템·Git의 Unicode 정규화 차이 방지), 비면 종류 이름(`page`, `view`, `frame`, `component`,
     `tokens`)입니다. 같은 폴더에서 slug가 겹치면 겹친 항목 모두에 StableId SHA-256 앞 12자리를 붙입니다. 이름을
     바꾸면 그 파일 하나만 옮겨 Git rename이 됩니다. reader는 파일 이름을 식별에 쓰지 않습니다.
   - 한 프로젝트의 텍스트 원본은 root 문서 하나입니다. root 문서가 둘 이상인 generation은 쓰기를 거부합니다.
2. **쓰기 버전 v4.** View 원본·컴포넌트 원본·다중 파일 원본은 모두 `schema_version: "4"`만 씁니다.
   - 영속 속성 하나 = 키 하나·한 줄입니다. 키는 document 속성 registry(`frame_metadata`·`payload_metadata`·
     `modifier_metadata`)의 `name`이고 줄 순서는 registry 순서입니다. codec은 registry를 조회만 하므로 registry가
     이름을 CSS longhand로 고치거나 묶음 key를 나누면 codec 코드를 고치지 않고 파일 키가 따라갑니다.
   - 모델이 아직 묶음 값인 Frame `border`(색·두께 하나)는 CSS longhand 열두 줄(`border-{top,right,bottom,left}-{width,
     style,color}`)로 씁니다. 네 변은 같은 값이어야 하고, 테두리가 없으면 CSS 초기값(`medium`·`none`·
     `currentcolor`)입니다. 변마다 다른 값은 모델이 표현하지 않으므로 거부합니다. `clipping`과 `layout-mode`는
     stellar-only 키입니다.
   - 값은 CSS 문법입니다: 길이 `<number>px`, 각도 `<number>deg`, 색 `color(<space> r g b[ / a])`, 행렬
     `matrix(a, b, c, d, tx, ty)`, 단색 배경 없음 `transparent`. float은 정확히 왕복하는 최단 10진 표기만 받고 같은
     값의 다른 표기는 거부합니다.
   - registry에 key가 없는 모델 필드(도형 경계 원점, Path 명령, Image asset·crop·색 공간, Text 본문·문단·run,
     인스턴스 참조·override)는 codec 고유 키를 씁니다. Path 명령·문단·style run은 한 항목 한 줄입니다.
   - 모든 node 종류(Frame·Fragment·도형 넷·Path·Text·Image·ComponentInstance)와 모든 modifier 종류를 씁니다.
     modifier 항목의 키도 registry 이름(`enabled`, `order`, `fill.color` 등)입니다.
   - 모르는 키·값·버전은 거부합니다. View v1·v2와 컴포넌트 v1~v3은 읽기 전용이며 실제 편집 때만 v4로 다시 씁니다.
     같은 번호를 재정의하지 않습니다. 단, registry 이름이 공개 포맷 동결(V.10.7 전환) 전에 바뀌면 v4 파일 키도
     바뀝니다. 이 기간의 v4 파일은 명시 export로만 만들어지므로 다시 export합니다.
   - Git 병합 단위는 줄입니다. 바로 이웃한 두 줄(registry 순서에서 `width`와 `height`, 이웃한 모서리)을 서로 다른
     브랜치가 바꾸면 Git 텍스트 충돌로 남고 자동 해결은 merge driver(XXIV.2.1) 이후입니다. 사이에 다른 줄이 있는
     속성(예: `background`와 `width`)은 일반 `git merge`로 합쳐집니다.
   - CLI·MCP의 컴포넌트 조회 JSON 키는 MCP catalog schema가 고정한 기존 한 줄 표현을 유지합니다. 조회 payload를
     registry 이름으로 바꾸는 일은 css-registry lane이 MCP schema와 함께 합니다.
3. **손실 저장 없음.** 텍스트로 정확히 복원할 수 없는 의미가 하나라도 있으면 쓰기를 거부하고 generation을
   그대로 둡니다. 현재 거부 대상: Text style의 고정 face family, 해석할 수 없거나 알 수 없는 bytes를 보존한
   typography, 보존된 unknown optional field, 컴포넌트 Property·Slot·
   상태 머신(표현식 문법이 정해지기 전), 리터럴이 아닌 token 기본 표현식과 리터럴로 쓰지 않는 값 타입(enum·
   gradient·shadow·typography·resource-ref), 하나를 넘는 root 문서, 알 수 없는 chunk.
4. **제품 migration registry(IX.11.21).** `crates/project/src/migration/`에 둡니다.
   - 제품 schema version은 generation manifest의 `schema_version`이고 현재 1입니다. 제품 step 표
     (`PRODUCT_STEPS`)만 제품 registry에 들어가며 1부터 빈틈 없이 이어져야 합니다. storage의 시험용 noop step과
     xtask fixture step은 이 표를 지나지 않아 번호가 섞이지 않습니다.
   - IX.11.6·IX.11.9·IX.11.10·IX.11.11의 schema 변경은 공개 포맷(Phase XXVIII) 전 version 증가 한 번(1 → 2)으로
     묶습니다. step은 옛 bytes를 schema version별 고정 decoder 사본으로 읽습니다. schema 1 Frame은 현재 타입과 독립된
     `FrameV1` 사본이고, 다른 payload는 현재 decoder와 bytes가 같아 golden 테스트로 고정합니다.
   - `SavedProjectLoader::open`은 V.8.1 판정을 적용합니다: 같은 schema는 편집 가능, 낮은 schema는 경로가 있으면
     메모리에서만 migration한 읽기 전용, 경로가 없거나 높은 schema는 거부. generation manifest에는 schema version만
     있고 `minimum_reader_version`·`minimum_writer_version` 선언이 없으므로, 높은 schema를 읽기 전용으로 열 근거가
     없어 거부합니다. 이 loader는 디스크를 쓰지 않습니다. 이 loader를 쓰는 곳은 읽기·비교 소비자(Git
     snapshot HEAD·Index·commit·merge base, staging 후보, 충돌 열기)이며 메모리에서 최신 schema로 맞춰집니다.
   - 편집하려고 여는 경로(앱 창 session 열기)는 아키텍처 §36과 IX.11.21 행 정의대로 V.8.4 경로(temp generation, 검증
     뒤 current 전환)로 디스크에 migration하고, 결과는 Working Tree 변경으로 남기며 Git commit은 하지 않습니다. 원본
     세대는 그대로 남습니다. 이 연결은 `crates/runtime`의 창 session 열기(`ProjectWindowSession::load`)와 headless
     읽기(`crates/ops`의 `open_snapshot`)가 맡으며 이 lane의 소유 범위 밖입니다. 두 경로는 지금 schema 판정 없이
     current generation을 직접 엽니다. 제품 step이 아직 없어(schema 1뿐) 지금 도달하는 경우는 없지만, 첫 제품
     step(1 → 2)과 함께 두 경로를 이 판정에 연결해야 합니다. 그 전까지 디스크에 새 generation을 쓰는 일은 명시
     `stellar migrate`(V.8.4 경로)만 합니다.
5. **기본 열기·저장 전환(V.10.7) 조건.** 이 lane은 전환하지 않습니다. 전환은 (가) 기존 generation fixture 전체의
   semantic snapshot 동일성 corpus 통과, (나) 다중 파일 저장 journal(V.10.5) 연결, (다) 외부 변경 반영(V.10.6)
   연결 뒤에 합니다. 전환 뒤 generation은 읽기·이전 전용이고 chunk는 원본 hash 키로 된 `.stellar/cache/` 파생물입니다.
   그 전까지 다중 파일 원본은 명시 export로 프로젝트 밖에만 만들어 두 원본을 동시에 쓰지 않습니다.
6. **node → 줄 범위(V.10.10).** codec이 쓴 텍스트의 `nodes` 항목에서 span table(node StableId → `design/` 기준
   파일·시작 줄·끝 줄)을 만듭니다. 읽을 때는 디스크 bytes를 같은 규칙으로 스캔하므로 줄 번호는 그 파일 기준입니다.

## Alternatives

| 대안 | 판단 |
|---|---|
| ADR-0061의 이름순 Frame 줄 순서 유지 | width·height처럼 자주 따로 바뀌는 줄을 떨어뜨리지만, 파일 키가 registry와 따로 놀아 codegen·MCP와 이름이 갈립니다. lane 결정대로 registry 순서를 씁니다. 미선택 |
| 묶음 `border`를 두 줄(`border-color`·`border-width`)로 유지 | CSS shorthand 이름이라 "CSS 그대로" 원칙과 다릅니다. 미선택 |
| 색을 `#rrggbb[aa]`로 쓰기 | 8비트로 반올림되어 왕복하지 않습니다. 미선택 |
| 파일 이름에 항상 StableId 접미사 | 이름 변경마다 diff가 커지고 읽기 어렵습니다. 충돌 때만 붙입니다. 미선택 |
| Unicode slug | 같은 이름이 NFC·NFD 두 경로가 될 수 있습니다. 미선택 |
| migration을 storage crate에 두기 | storage는 document에 의존하지 않아 node record를 해석하지 못합니다. 미선택 |
| 모든 열기(읽기·비교 소비자 포함)에서 옛 schema를 디스크에 migration | Git snapshot·staging 후보·충돌 열기 같은 읽기 소비자가 Working Tree를 바꾸게 됩니다. 읽기 소비자는 메모리 migration만 하고, 디스크 migration은 편집 열기(V.8.4 경로)와 명시 `stellar migrate`만 합니다. 미선택 |

## Consequences

- 장점: 기존 generation의 전체 의미(모든 node·modifier·컴포넌트 tree·Text style 표·글꼴·이미지 record)를 텍스트로
  손실 없이 옮기고 다시 읽어 같은 semantic snapshot을 얻습니다. 파일 키가 registry 어휘를 따라 codegen·MCP와
  이름이 맞춰집니다. AI·CLI가 node의 파일·줄을 바로 찾습니다.
- 단점: registry 순서에서 이웃한 줄(width·height, 이웃한 모서리)은 Git 텍스트 충돌입니다(ADR-0061보다 후퇴).
  Frame 하나가 테두리 열두 줄을 써 파일이 길어집니다. 컴포넌트 Property·Slot·상태 머신과 표현식 token은 아직
  텍스트로 쓰지 않습니다.

## Compatibility

- 파일 포맷: View·컴포넌트 원본 쓰기 버전이 v4로 바뀝니다. 커밋된 View v1·v2, 컴포넌트 v1~v3은 계속 읽습니다.
  공개 포맷 동결 전이라 외부 호환 약속은 없습니다.
- 컴포넌트 파일 이름: ADR-0061 결정 5 규칙을 그대로 씁니다.
- 공개 API: `SavedProjectError`에 `Schema`·`Migration`이 추가되었고, 새 schema generation은 열기 단계에서 거부됩니다.
  CLI·MCP 조회 JSON은 바뀌지 않습니다.
- FFI·보호 경로(`crates/core-types`, `crates/storage`, `crates/ffi`, schemas, 성능 예산)는 바꾸지 않습니다.

## Performance

- 다중 파일 export·check는 전체를 해석·검증합니다. 빠른 열기와 cache GC는 V.10.7 전환에서 원본 hash 키 cache로
  연결하고 그때 열기·저장 예산을 실측합니다. 1 MiB 파일 상한으로 파일 하나의 해석 비용을 묶습니다.

## Security

- 모든 파일은 기존 제한 YAML loader(파일당 1 MiB, 중첩 64)로 읽습니다. `$ref`는 참조 파일 아래의 상대 경로만
  받고 `..`·절대 경로·symlink를 거부하며, 같은 파일을 두 번 참조하거나 참조하지 않은 파일이 있으면 거부합니다.
  다중 파일 원본 전체 읽기는 64 MiB, 파일 4,096개로 제한합니다.

## Migration

- 기존 프로젝트는 `stellar text-source export-project`로 generation을 다중 파일 원본으로 옮깁니다. 변환은 다시 읽은
  결과의 semantic snapshot이 원본과 같을 때만 성공하며 원본 generation은 바꾸지 않습니다.
- 단일 View v2·컴포넌트 v3 파일은 다음 실제 편집에서 v4로 바뀝니다.

## 개정(2026-11-23, integration-followups)

1. **CSS 값은 문서 formatter·parser 하나로 씁니다.** 결정 2의 값 문법에서 길이·각도·백분율·시간·수·색·행렬은 codec 자체
   함수를 두지 않고 `stellar_document::css::value`(ADR-0075 결정 5)의 `format_*`·`parse`를 씁니다. 읽기는 그 parser로
   해석한 값을 같은 formatter로 다시 쓴 결과가 입력과 byte 단위로 같아야 합니다. 그래서 결정론적 bytes 규칙(같은 값의
   다른 표기 거부)은 그대로이고, 같은 값의 CSS 텍스트가 속성 패널·`stellar css`·텍스트 원본에서 같습니다.
   - 색: 8비트로 정확한 sRGB는 소문자 `#rrggbb[aa]`, 그 밖은 `color(srgb …)`·`color(display-p3 …)`입니다. lane 시점의
     v4는 모든 색을 `color()`로 썼습니다.
   - 행렬: 단위 행렬은 `none`, 그 밖은 `matrix(a, b, c, d, tx, ty)`입니다.
   - 수: `-0`은 `0`으로 씁니다. 문서 값 타입(`FiniteF32`)이 이미 `-0`을 `0`으로 정규화하므로 의미 손실은 없습니다.
   - 참조·참조 목록·순서 키·불리언·정수는 CSS 값이 아니므로 codec 함수를 유지합니다.
2. **호환성.** v4는 아직 기본 저장 형식이 아니고(결정 5, V.10.7 전) 저장소에 커밋된 v4 파일은 golden뿐입니다. 이 개정 전에
   명시 export로 만든 v4 파일에 8비트 정확 sRGB의 `color(srgb …)`나 단위 행렬 `matrix(1, 0, 0, 1, 0, 0)`가 있으면 읽기를
   거부하므로 다시 export합니다. 옛 표기를 함께 받으면 같은 값의 bytes가 둘이 되어 결정 2의 결정론적 bytes 규칙이 깨지므로
   받지 않습니다. `schema_version`은 그대로 `"4"`입니다.
3. **migration fixture runner는 제품 registry.** `cargo xtask test-migrations`는 storage의 시험용 noop step이 아니라
   `stellar_project::migration::product_registry`로 `PRODUCT_SCHEMA_VERSION`까지 변환하고, 결과가 제품 열기 판정에서
   편집 가능인지 확인합니다(결정 4의 "제품 step 표만 제품 registry"). schema 1 고정 bytes golden은 모든 node 종류(Frame·
   Rectangle·Text에 더해 Ellipse·Line·Polygon·Path·Image·Fragment·ComponentInstance)를 덮습니다.

## 개정(2026-12-01, 분할 배치)

1. **분할 배치.** 결정 1의 분할 규칙(직계 자식 2,000개 또는 파일 1 MiB, 하위 tree가 큰 Frame부터, 나눌 Frame이 없으면 쓰기
   거부)은 [ADR-0147](ADR-0147-text-source-split-layout-parts-and-stable-names.md)이 대체합니다. 분할은 View마다 그 View의
   node만 보고, 하위 tree가 64 KiB 이상인 Frame은 항상 자기 하위 파일이며, 파일 하나에 다 들어가지 않는 형제 목록은 묶음
   파일(`format: stellar-part`)로 나눕니다. 결과는 여전히 모델만의 함수입니다.
2. **파일 이름.** 결정 1의 slug 규칙에 더해, slug가 이름을 다 담지 못하면(비었거나 ASCII가 아닌 문자·숫자가 있음) 처음부터
   StableId 접미사를 붙이고, 분할 Frame 하위 파일은 항상 접미사를 붙입니다(ADR-0147 결정 4). Alternatives의 "파일 이름에 항상
   StableId 접미사"는 페이지·View·token set에는 여전히 고르지 않습니다.

## 개정(2026-12-01, 크기 한도)

1. Security의 "다중 파일 원본 전체 읽기는 64 MiB, 파일 4,096개"는
   [ADR-0148](ADR-0148-text-source-size-limits-for-read-and-write.md)이 대체합니다. 전체 512 MiB, 파일 32,768개이고, 쓰기(원본
   저장·export)도 쓰기 전에 같은 한도를 검사합니다.
2. 그 가운데 `components/` 바로 아래 컴포넌트 정의 파일은 컴포넌트만 읽는 경로의 한도(4,096개, 64 MiB)를 그대로 몫으로
   두고, 읽기와 쓰기가 함께 검사합니다(ADR-0148 결정 4).

## 개정(2026-12-01, read-robust)

1. **디스크 원본의 node 줄 범위는 loader event 위치로 찾습니다(결정 6 보완, ADR-0149 결정 3).** 결정 6은 "디스크 bytes를
   같은 규칙으로 스캔"한다고 했지만, 그 규칙은 canonical writer 모양(`nodes:`, `  -` 한 줄, 다음 줄 `    id: "<id>"`)만
   알아서 reader가 받아들이는 손 편집(따옴표 없는 id, `- id:` 압축 표기, 항목 안 빈 줄 등)에서 node를 놓치거나 범위를
   잘랐습니다. 디스크 원본은 제한 loader의 위치 tree로 최상위 `nodes` 항목의 `-` 줄부터 마지막 내용 줄까지를 찾습니다.
   writer가 방금 쓴 텍스트(`encode`의 표)는 같은 결과를 내는 빠른 줄 스캔을 그대로 씁니다.

## 개정(2026-12-01, 식 문장 schema 5)

1. 결정 2의 쓰기 버전(모두 `schema_version: "4"`)은
   [ADR-0161](ADR-0161-expression-formula-text-and-readable-semantics.md) 결정 4가 바꿉니다. 식 문장이 있는 token set·
   Context·컴포넌트 interface 파일과 Variant 목록·새 값 리터럴이 있는 View 파일(다중 파일·단일 View)은 `"5"`이고, 새 표기가
   없는 파일은 그대로 `"4"`입니다. `"4"` 파일의 옛 hex 표기도 계속 읽습니다.

## 개정(2026-12-01, spec-conformance: 전환 뒤 registry 이름)

1. 결정 2의 "registry 이름이 공개 포맷 동결(V.10.7 전환) 전에 바뀌면 v4 파일 키도 바뀝니다"는 전환 전 규칙입니다. 전환
   ([ADR-0088](ADR-0088-text-source-default-and-chunk-cache.md)) 뒤에는 같은 결정의 "같은 번호를 재정의하지 않습니다"가 그대로
   적용되어, registry 이름을 바꾸어 파일 키가 바뀌는 변경은 텍스트 원본 schema 변경입니다. 새 schema 번호로 쓰고 옛 번호 파일의
   키도 계속 읽습니다([ADR-0171](ADR-0171-text-source-conformance-corpus-and-spec-alignment.md) 결정 5).
2. 텍스트 원본 명세의 키 표와 시험(`crates/project/tests/text_source_spec_keys.rs`)이 registry 이름·순서와 writer 출력을 대조하므로,
   registry 이름 변경은 이 시험을 통해 드러납니다.
