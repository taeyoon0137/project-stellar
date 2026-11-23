# ADR-0142: render·export 명령 체계, 생성 파일 단방향 경고, 외부 writer generation 판정, export background 정책

## Status

Accepted (2026-11-24). engine lane `cli-render-export`의 결정입니다. 계획서 XXIV.1.4(render·export 명령, 결정 1·2·3),
XXII.5.3(생성 코드를 다시 가져오지 않는다는 문서·경고, 결정 4)의 결정을 담습니다. ADR-0116 결정 5(`stellar export png`)와 ADR-0106 결정 8·9
(생성 파일 집합·출력 디렉터리 쓰기), ADR-0091(SVG 래스터 경계)의 후속이며 그 본문은 고치지 않습니다. 보호 경로
(`crates/storage`·`crates/core-types`·`crates/ffi`·`schemas`·`config/performance-budgets.yaml`)는 바꾸지 않습니다.

## Context

- 저장 View 이미지 내보내기는 PNG만 명령이 있었습니다(`stellar export png`, ADR-0116 결정 5). export crate에는 결정론
  SVG writer(XX.3)가 있었지만 저장 문서에서 SVG를 만드는 ops 경로와 명령이 없었습니다.
- 생성 코드 명령은 이름이 흩어져 있었습니다. `export-web`, `export-styles`는 최상위 명령이고 `export`는
  `swiftui|appkit|compose|png`만 받았습니다. 생성 파일 집합(`GeneratedFiles`, 머리 marker 포함)과 사용자 파일을
  보존하는 출력 디렉터리 쓰기(`export_web_write::replace_directory`, XXII.5.2)는 있었지만 제품 호출자가 없어, 사용자가
  받는 생성 코드에는 "Stellar로 가져오지 않습니다" 경고가 붙지 않았습니다.
- 기술 아키텍처 §17.3: 단방향 코드 생성만 하며 생성 코드의 역수입과 자동 동기화는 하지 않습니다. §34: SVG는 모든
  텍스트를 Path로, 정확히 표현할 수 없는 최소 하위 트리만 래스터화합니다.
- headless 도구(CLI)에는 GPU backend도 Text layout도 없습니다(ADR-0005 §8). CPU target(`SoftwareTarget`)은 shadow·blur·
  Normal이 아닌 blend를 그리지 않습니다.
- 사용자 방향(2026-11-23): 엔진·기능만 만들고 UI·셸 FFI는 만들지 않습니다. 검증은 Rust 시험·CLI·MCP입니다.

## Decision

### 결정 1. PNG·SVG는 준비 함수 하나를 함께 씁니다

- `stellar_ops::export_view::prepare_view(snapshot, request, format)`가 앱과 같은 scene 변환 → 입력 고정 → 사전 진단 →
  진행 허가를 한 번에 합니다. ADR-0116 결정 5의 규칙(저장 generation만, 빠진 node는 `omit_skipped`, 확인할 진단은
  `accept_issues`, PNG가 아닌 이미지 거부, generation 번호로 asset·font revision 고정)은 이 함수에만 있습니다.
  `export_png::view::prepare_view_png`는 PNG 옵션 검사 뒤 이 함수를 부르고, 공개 API(`ViewPngRequest`·`ViewPngError`,
  MCP `document.export_png`)는 그대로입니다.
- SVG는 `stellar_ops::export_svg::{render_view_svg, export_view_svg}`입니다. 같은 준비 결과를 SVG writer
  (`write_svg`)로 쓰고 storage atomic 쓰기로 저장합니다. 쓰기에 실패하면 최종 경로는 이전 상태입니다.
- headless 도구는 래스터 경계 rasterizer를 주지 않습니다(`NoRasterizer`). 래스터 경계가 필요한 기능은 사전 진단이 형식
  차단으로 거부하고, 거부 문장에 node와 기능 이름을 담습니다. CPU target이 그 효과를 그리지 않으므로 PNG로 래스터
  경계를 근사하지 않습니다. offscreen rasterizer가 생기면 `prepare_view`의 rasterizer 인자와 SVG writer의
  `write_svg_with`만 바꿉니다.
- Text는 headless Text layout이 없어 scene 변환이 넣지 못합니다. PNG와 같이 빠진 node로 보고합니다. SVG에 `<text>`
  요소나 font를 넣는 대체 경로를 만들지 않습니다(§34).

### 결정 2. 명령 체계는 `render`와 `export <하위 명령>`입니다

- `stellar render <경로> <문서> <View> --output <파일> [--format png|svg]`가 이미지 명령입니다. 형식은 `--format`이 없으면
  출력 확장자로 정합니다. `--format`과 확장자가 다르면 요청 검사(ExportRequest 확장자 규칙)가 거부합니다.
- `stellar export png|svg|web|styles|swiftui|appkit|compose`가 내보내기 명령 체계입니다. `export png|svg`는 형식을 고정한
  `render`(같은 인자 해석, 같은 ops 함수)이고, `export web`·`export styles`는 옛 `export-web`·`export-styles`와 같은
  실행 경로입니다. 옛 이름은 호환을 위해 그대로 둡니다(같은 함수로 보내는 별칭이며 따로 해석하지 않습니다).
- 하위 명령의 `<경로> <문서> <View> [--frame] [--platform] [--target] [--out-dir]` 해석은 `export::parse_view_args` 하나입니다.
- 준비 실패의 종료 코드·code 분류는 `render::prepare_error` 하나입니다. code만 형식 접두어(`png-`·`svg-`)가 다릅니다.
  기존 `export png` 오류 code는 바뀌지 않습니다.

### 결정 3. `--out-dir`는 같은 생성 결과를 생성 파일 집합으로 씁니다

- `stellar_ops::export_files::code_files`는 JSON 결과와 같은 ops 함수(`export_web_frame_node`, `export_react_native`,
  `export_native`)의 결과를 codegen `GeneratedFiles`에 넣습니다. 파일 경로는 `index.html`, `styles.js`, codegen의 Apple·
  Compose 파일 이름(`NativeTarget::file_path`, 생성 옵션과 같은 값)입니다. 두 번째 생성 경로는 없습니다.
- 쓰기는 `export_web_write::replace_directory`입니다. 출력 디렉터리가 없거나 비었거나 이전 생성 manifest 목록 파일만
  있을 때만 임시 디렉터리 교체로 씁니다. 사용자 파일이 있으면 아무것도 바꾸지 않고 `export-user-files`로 실패합니다.
- 오류 진단이 있으면 파일 집합이 비고 아무것도 쓰지 않습니다.
- `export styles --target web`은 파일로 쓰지 않습니다. Web CSS는 `export web`의 `index.html`에 이미 있고, CSS 규칙
  문장을 따로 만들면 두 번째 formatter가 되기 때문입니다.

### 결정 4. 생성 코드는 다시 가져오지 않으며, 그 사실을 파일 머리·결과·문서로 알립니다(XXII.5.3)

- 생성 파일은 첫 줄(HTML은 doctype 다음)에 codegen `GENERATED_NOTICE`("직접 고친 내용은 다음 생성 때 사라지고 Stellar로
  가져오지 않습니다")를 형식별 주석으로 담습니다. 이 문장은 codegen `output.rs` 한 곳에만 있고, `--out-dir` 결과 JSON의
  `notice`와 문서(`docs/guides/generated-code.md`)가 같은 문장을 씁니다.
- 생성 코드를 읽어 문서로 되돌리는 명령·MCP 도구·앱 기능을 만들지 않습니다. CLI 명령 목록은 시험의 inventory와 같아야 하고,
  명령을 더하는 변경은 그 inventory를 고치면서 이 규칙을 다시 확인합니다. 파일을 입력으로 받는 명령(`apply`, `css paste`,
  `text-source check`)에 생성 파일을 주면 문서가 바뀌지 않는다는 시험을 둡니다.
- 지금은 UI가 없으므로(2026-11-23 사용자 방향) "UI 경고"는 CLI 결과 `notice`와 생성 파일 머리 경고로 대신합니다. 앱 UI를
  다시 만들 때 내보내기 화면이 같은 `GENERATED_NOTICE`를 보여 줍니다.

## Alternatives

- **SVG에 CPU target으로 래스터 경계 그리기**: CPU target이 래스터 경계가 필요한 효과 자체를 그리지 않아 결과가 틀립니다.
  거부가 맞습니다.
- **`export-web`·`export-styles` 제거**: 기존 시험·MCP 설명·문서가 쓰는 이름입니다. 같은 실행 경로로 보내는 별칭이면
  이중 구현이 아니므로 남깁니다.
- **JSON 결과의 `source`·`html`에도 머리 경고 넣기**: 기존 golden·MCP 출력이 바뀌고, JSON은 파일이 아닙니다. 파일로 쓸
  때만 경고가 붙습니다. JSON 결과에는 `--out-dir` 모드에서 `notice` field로 같은 문장을 줍니다.
- **SVG 전용 준비 함수**: PNG와 규칙이 갈라집니다. 준비는 하나로 둡니다.

## Consequences

- 저장 View를 CLI 하나로 PNG·SVG로 받을 수 있고, 생성 코드를 머리 경고가 붙은 파일로 받을 수 있습니다.
- `stellar export png` 결과 JSON에 `format` field가 더해졌습니다(기존 field는 그대로).
- MCP에는 SVG 도구를 더하지 않았습니다(mcp-core는 이 lane 소유 밖). 같은 `render_view_svg`를 쓰면 됩니다.
- 래스터 경계가 필요한 View와 Text가 있는 View는 headless SVG로 받을 수 없습니다(확인하면 Text를 뺀 결과).

## Compatibility

- 파일 포맷·FFI 변경 없음. 기존 CLI 명령 이름·인자·오류 code는 그대로이고, 새 명령과 하위 명령·옵션만 더했습니다.
- ops 공개 API: `ViewPngError::into_prepare`, `export_view`·`export_svg`·`export_files` module, `NativeTarget::file_path`를
  더했습니다. `export_png::view::{SkippedNode, BASE_PROFILE}`은 `export_view`의 같은 항목을 다시 냅니다.

## Performance

- 준비 경로는 PNG와 같고 SVG writer는 node마다 한 번 순회합니다. 인터랙션 경로가 아닌 headless 명령입니다.

## Security

- 출력은 요청한 절대 경로(확장자 검사)나 사용자 파일이 없는 출력 디렉터리에만 씁니다. 디렉터리를 만들지 않습니다
  (`--out-dir`는 replace_directory 규칙대로 새 디렉터리 하나만). symlink는 따라가지 않습니다(XXII.5.2).
- 프로젝트 파일은 읽기만 합니다.

## Migration

- 없음. 기존 명령은 그대로 동작합니다.
