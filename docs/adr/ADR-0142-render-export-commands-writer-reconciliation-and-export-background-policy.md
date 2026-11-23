# ADR-0142: render·export 명령 체계, 생성 파일 단방향 경고, 외부 writer generation 판정, export background 정책

## Status

Accepted (2026-11-24). engine lane `cli-render-export`의 결정입니다. 계획서 XXIV.1.4(render·export 명령, 결정 1·2·3),
XXII.5.3(생성 코드를 다시 가져오지 않는다는 문서·경고, 결정 4), XXIV.4.6(외부 writer generation 판정, 결정 5), XX.5.3(export
background workload, 결정 6)의 결정을 담습니다. ADR-0116 결정 5(`stellar export png`)와 ADR-0106 결정 8·9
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
- 창 session은 디스크 current가 자기 base와 다르면 current를 만든 writer를 보고 다음 할 일을 정합니다(ADR-0083 결정 2).
  앱 창이면 두 선택지(XII.7.5), 외부(CLI·MCP·Git·다른 프로세스)면 semantic reconciliation(XIII.3.4, ADR-0110)입니다.
  writer 출처는 이 프로세스의 앱 창이 쓴 (root, manifest hash) 기록이며, current 하나만 봤습니다. 그래서 창 B의 base와
  current 사이에 CLI generation이 있어도 current가 다른 앱 창의 저장이면 두 선택지였고, "이 창의 버전으로 저장"이 CLI 변경을
  덮을 수 있었습니다(B가 제스처·저장 진행 중이라 CLI generation 반영을 미룬 동안 A가 그 위에 저장하는 경우).
- generation manifest에는 writer 종류 field가 없습니다(XXIV.4.4 남은 일, storage 보호 경로). 부모는 번호로만 남습니다.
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
  예외는 `--out-dir` 없는 `export web`(= `export-web`)입니다. 이 경로는 기존 `web_frame::run`의 인자 해석을 그대로 쓰며,
  그 파일은 이 결정의 범위 밖이라 바꾸지 않았습니다. 받는 인자(`<경로> <문서> <View> [--frame]`)는 같습니다.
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

### 결정 5. 앱 창 판정은 base 이후 generation 사슬 전체가 앱 창 저장일 때만입니다(XXIV.4.6)

- `stellar_runtime::external_change::generation_writer(root, base, current)`가 current에서 부모 번호를 따라 base까지 갑니다.
  사슬의 모든 generation을 이 프로세스의 앱 창이 기록했을 때만 앱 창이고, 하나라도 아니면 외부입니다. 창 session의
  stale 판정(`stale_judgement`)이 current 하나 대신 이 함수를 씁니다. 텍스트 원본 쪽 판정(원본 digest)은 그대로입니다.
- 부모 번호가 base 번호와 같으면 그 부모는 base입니다. base가 current였던 동안 다른 writer가 쓴 generation은 저장 잠금 안의
  base 비교(XXIV.4.5) 때문에 번호가 base보다 큽니다. base와 current 사이 번호는 보존된 manifest 가운데 그 번호가 정확히 하나이고
  앱 창 기록이어야 이어 갑니다. 지워졌거나(GC), 둘 이상이거나(실패한 저장의 고아), 기록이 아니거나, 읽지 못하면 외부입니다.
- 확신할 수 없으면 외부로 둡니다(fail closed). 외부 판정의 결과는 reconciliation이고, 겹치거나 병합할 수 없으면 그 관찰값에
  한해 두 선택지로 돌아가므로(ADR-0110 결정 2) 잘못된 외부 판정은 정보를 잃지 않습니다. 잘못된 앱 창 판정만 외부 변경을 덮을
  수 있어서 판정을 그쪽으로 기울이지 않습니다.
- writer 종류를 manifest에 기록하는 storage 포맷 변경(XXIV.4.4)은 하지 않습니다. 이 판정은 "앱 창인가 아닌가"만 필요하고,
  그 답은 프로세스 안 기록과 사슬로 정해집니다. 앱을 다시 시작하면 기록이 비어 그 전 저장도 외부로 판정되지만, 다시 연 창의
  base는 그 뒤의 current이므로 판정 대상이 아니고, 판정 대상이 되더라도 결과는 reconciliation(안전한 쪽)입니다.
- 외부 변경이 에이전트 lease와 겹치면 XIX.7.2 절차(세션 종료, 자동 rollback 없음, 에이전트 변경은 로컬 변경으로
  reconciliation)를 그대로 따릅니다. 창 session의 외부 반영 경로가 관찰 대기열에 외부 원본을 넣는 기존 연결(ADR-0124 결정 4·5)을
  바꾸지 않습니다.

### 결정 6. export는 interaction 경로 밖 background 일이고, 그 동안 release gate를 그대로 지켜야 합니다(XX.5.3)

- resource policy: export(`render_view_png`·`render_view_svg`와 `PngJob` worker)는 interaction thread(UI·document·render
  thread)에서 실행하지 않습니다. 입력은 저장 generation에서 만든 불변 scene과 고정 asset·font revision이고(XX.1.2), 문서
  state·history·창 scene과 공유하는 잠금이 없습니다. 출력 쓰기는 같은 디렉터리 temp → rename입니다. 아키텍처 §6.4의
  "저장, Git, 네트워크, 외부 프로세스: 인터랙션 동기 경로에서 실행 금지"에 export를 넣습니다.
- 판정: background thread가 export를 끝없이 반복하는 동안 core replay(`cargo xtask replay`와 같은 `run_replay`, 가시 node
  20,000 fixture의 drag 시나리오, warm, sample `scenario_min_samples`)의 interaction sample에 release gate(XVI.4.4)를 그대로
  적용합니다. 위반이 하나라도 있으면 실패입니다. 같은 재생의 export 없는 결과를 함께 내 차이를 기록합니다. 새 예산 수치는
  만들지 않습니다(`config/performance-budgets.yaml` 불변).
- benchmark는 `benchmarks/fixtures/tests/export_background_benchmark.rs`입니다. 측정은 release `--ignored` 실행이고, 기본
  `cargo test`는 작은 fixture로 구성과 policy(다른 thread, 측정 구간 전체와 겹침, 같은 재생 결과)만 확인합니다. core replay
  runner를 그대로 쓰려고 bench fixture crate가 xtask를 dev 의존합니다(xtask가 이 crate에 의존하므로 integration test 전용).
- core replay에는 GPU 제출이 없어 T5 = T4입니다(XVI.2.2). GPU queue 경합은 이 benchmark 범위 밖이고 앱 runtime 연결 뒤에
  잽니다.

## Alternatives

- **SVG에 CPU target으로 래스터 경계 그리기**: CPU target이 래스터 경계가 필요한 효과 자체를 그리지 않아 결과가 틀립니다.
  거부가 맞습니다.
- **`export-web`·`export-styles` 제거**: 기존 시험·MCP 설명·문서가 쓰는 이름입니다. 같은 실행 경로로 보내는 별칭이면
  이중 구현이 아니므로 남깁니다.
- **JSON 결과의 `source`·`html`에도 머리 경고 넣기**: 기존 golden·MCP 출력이 바뀌고, JSON은 파일이 아닙니다. 파일로 쓸
  때만 경고가 붙습니다. JSON 결과에는 `--out-dir` 모드에서 `notice` field로 같은 문장을 줍니다.
- **SVG 전용 준비 함수**: PNG와 규칙이 갈라집니다. 준비는 하나로 둡니다.
- **writer 종류를 generation manifest에 기록**: CLI·MCP·Git 구분까지 남길 수 있지만 storage 보호 경로 포맷 변경과 ADR이
  필요하고(이 lane 소유 밖), 이 판정에는 필요하지 않습니다. 사슬 판정은 기록이 생겨도 그대로 쓸 수 있습니다(기록이 있는
  generation은 manifest field로, 없는 옛 generation은 프로세스 기록으로).
- **export 전용 interaction 대리 workload**: 제품 T0\~T5 경로가 아니어서 판정 근거가 되지 못합니다. core replay를 그대로 씁니다.
- **export thread 우선순위(QoS) 낮추기로 판정 대신**: 우선순위는 플랫폼 정책이고 측정 없이는 보장이 아닙니다. 먼저 gate로
  재고, 넘으면 그때 QoS·동시 export 수 제한을 더합니다.
- **창이 반영을 미루지 않게 하기**: 제스처 중 반영은 UX.4.1이 막고, 진행 중 저장과의 경합은 ADR-0083이 정했습니다. 미룬 사이의
  사슬을 판정하는 편이 그 규칙을 바꾸지 않습니다.

## Consequences

- 저장 View를 CLI 하나로 PNG·SVG로 받을 수 있고, 생성 코드를 머리 경고가 붙은 파일로 받을 수 있습니다.
- `stellar export png` 결과 JSON에 `format` field가 더해졌습니다(기존 field는 그대로).
- MCP에는 SVG 도구를 더하지 않았습니다(mcp-core는 이 lane 소유 밖). 같은 `render_view_svg`를 쓰면 됩니다.
- 래스터 경계가 필요한 View와 Text가 있는 View는 headless SVG로 받을 수 없습니다(확인하면 Text를 뺀 결과).
- 창 B가 반영을 미룬 사이 CLI generation 위에 다른 창이 저장해도 B는 두 선택지를 받지 않고 세 변경(B·CLI·다른 창)을 병합합니다.
- stale 판정이 사슬 중간을 볼 때만 generation 디렉터리를 읽습니다(current의 부모가 base면 manifest 하나만 읽음).
- `crates/runtime/src/window_session.rs`의 판정 한 곳(이 lane 소유 밖)을 이 함수로 바꿨습니다. 다른 동작은 그대로입니다.

## Compatibility

- 파일 포맷·FFI 변경 없음. 기존 CLI 명령 이름·인자·오류 code는 그대로이고, 새 명령과 하위 명령·옵션만 더했습니다.
- ops 공개 API: `ViewPngError::into_prepare`, `export_view`·`export_svg`·`export_files` module, `NativeTarget::file_path`를
  더했습니다. `export_png::view::{SkippedNode, BASE_PROFILE}`은 `export_view`의 같은 항목을 다시 냅니다.

## Performance

- 준비 경로는 PNG와 같고 SVG writer는 node마다 한 번 순회합니다. 인터랙션 경로가 아닌 headless 명령입니다.
- 사슬 판정은 stale일 때만 돌고(디스크가 창 base와 다를 때), 흔한 경우(다른 창의 저장 한 번)는 current manifest 하나를 읽습니다.
  중간 generation이 있으면 generation 디렉터리의 manifest를 한 번 읽어 번호 색인을 만듭니다. 인터랙션 경로 밖(외부 변경 감시·
  저장 직전)입니다.

## Security

- 출력은 요청한 절대 경로(확장자 검사)나 사용자 파일이 없는 출력 디렉터리에만 씁니다. 디렉터리를 만들지 않습니다
  (`--out-dir`는 replace_directory 규칙대로 새 디렉터리 하나만). symlink는 따라가지 않습니다(XXII.5.2).
- 프로젝트 파일은 읽기만 합니다.

## Migration

- 없음. 기존 명령은 그대로 동작합니다.
