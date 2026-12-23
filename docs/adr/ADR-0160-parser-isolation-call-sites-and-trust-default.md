# ADR-0160: 이미지·글꼴 해석 격리를 실제 호출 지점에 연결하고, 신뢰하지 않은 프로젝트에서는 worker를 기본으로 쓴다

## Status

Accepted (2026-12-01). engine lane `parser-isolation`(파일 해석 격리 연결)의 결정입니다. ADR-0143 Consequences의 후속
("실제 호출 지점은 아직 in-process parser를 직접 부릅니다. 정책 연결과 설정 key, 앱 bundle에 worker 실행 파일을 넣는 일은
후속")을 닫습니다. 앱 bundle에 worker를 넣는 일은 이 결정에 들지 않습니다(Consequences). ADR-0143 본문은 고치지 않고
개정 절을 더합니다. 보호 경로(`crates/storage`·`crates/core-types`·`crates/ffi`·`schemas`·`config/performance-budgets.yaml`)는
바꾸지 않습니다.

## Context

- ADR-0143은 PNG decoder와 font parser를 요청마다 별도 process에서 실행하는 worker(`tools/stellar-parser-worker`)와 정책 값
  (`ParserIsolation`, 기본 in-process)을 만들었습니다. 그러나 crates·tools에서 `isolate::`·`ParserIsolation`·`run_isolated`를
  쓰는 곳은 격리 모듈 자신과 worker crate뿐이었습니다(grep으로 확인). 실제 호출 지점은 모두 앱·CLI process 안에서
  해석했습니다.
  - 저장 View 내보내기(`stellar export png|svg`, MCP `document.export_png`)의 이미지 asset: `ops::export_view`의
    `GenerationAssets::encoded_image`가 `decode_png`를 부릅니다. 사전 진단과 렌더가 같은 asset을 다시 물어 PNG 하나를
    내보내기 한 번에 세 번 decode했습니다(사전 진단, 렌더의 asset 조회, 렌더의 texture 해석).
  - 앱 runtime의 project 글꼴 loader: `canvas::text::fonts::FaceLoader`가 `project::fonts::document::load_document_face` →
    `ProjectFontRecord::load_face` → `FontFace::from_bytes`로 엽니다.
  - project 글꼴 가져오기: `project::fonts::project_font::import_project_font`는 container probe(`sfnt::read_font_file`)만
    하고 shaping parser를 지나지 않은 bytes를 record로 남깁니다.
- 앱은 Git으로 받은 프로젝트를 엽니다. 프로젝트 신뢰(`TrustStatus`, OS 사용자 데이터 신뢰 저장소)는 기본이 신뢰하지
  않음이고, 신뢰하지 않은 프로젝트는 제한 모드입니다(아키텍처 §37.1). release는 `panic = "abort"`라 parser 하나의
  결함이 앱이나 CLI를 끝냅니다.
- crate 방향: worker crate는 `project`·`ops`·`runtime`에 닿지 않습니다(`reach::FORBIDDEN_REACH`). `stellar-cli`는 `ops`·
  `diagnostics`에만 의존합니다. `project`는 worker crate에 의존하지 않습니다.
- 출시 inventory(`docs/release/initial-release-features.yaml`)의 `release_build.bundled_executables`는 `[]`입니다. 앱 bundle에는
  worker 실행 파일이 없습니다(이번에 확인). ADR-0144 개정(2026-11-30)은 worker를 bundle에 넣을 때 inventory 형식(판 2)과
  검사를 같은 변경에서 바꾸라고 정했습니다.
- 사용자 설정 저장소는 아직 없습니다. 실행 환경으로 정하는 값은 `STELLAR_USER_DATA_DIR`(ADR-0028 개정) 선례가 있습니다.

## Decision

1. **설정 key.** 환경 변수 `STELLAR_PARSER_ISOLATION`입니다(`stellar_assets::isolate::setting`).
   - `auto`(없거나 빈 값일 때 기본): 신뢰한 프로젝트는 in-process, 그 밖은 worker.
   - `worker`: 모든 프로젝트를 worker에서 해석합니다. `in-process`: 모든 프로젝트를 앱 안에서 해석합니다(ADR-0143 이전 동작).
   - 그 밖의 값(모르는 값, UTF-8이 아닌 값)은 `worker`로 읽습니다(fail closed).
   - 프로젝트 파일(`stellar.yaml` 등)은 이 값을 정하지 못합니다. 신뢰하지 않은 프로젝트가 스스로 격리를 끌 수 없어야 하기
     때문입니다.
2. **신뢰 판정.** `auto`일 때만 신뢰 저장소를 읽습니다(`stellar_ops::parser_isolation`). 판정 기준은 앱·CLI·headless MCP와
   같은 OS 사용자 데이터 신뢰 저장소(`FileTrustStore`)와 `ProjectIdentity`(프로젝트 id + 실제 경로)입니다. 저장소가 없거나
   읽지 못함, 경로·identity를 만들지 못함, `stellar.yaml`을 읽지 못함은 모두 신뢰하지 않음입니다.
   - CLI·MCP 내보내기: 연 snapshot의 루트와 프로젝트 id(`snapshot_parser_isolation`).
   - 앱 글꼴 loader: 루트의 `stellar.yaml`에서 프로젝트 id를 읽습니다(`root_parser_isolation`). loader thread에서 face를
     처음 읽을 때 한 번 정합니다.
3. **worker 위치.** `STELLAR_PARSER_WORKER`에 절대 경로가 있으면 그 파일, 없으면 현재 실행 파일과 같은 폴더의
   `stellar-parser-worker`입니다(`WorkerProcess::locate`). 값이 절대 경로가 아니면 다른 위치를 찾지 않고 실행할 수 없는 빈
   경로를 둡니다. 상한은 ADR-0143 결정 4의 기본값(10초, 1 GiB, 요청 512 MiB + 4 KiB, 응답 288 MiB)입니다. PNG 검사만
   메모리 상한을 decoder 상한에서 계산한 값으로 올립니다(결정 5).
4. **실패 결과(모든 호출 지점 공통).** worker가 결과를 내지 못하면(worker 없음 = `SpawnFailed`, crash, 시간 상한, 메모리
   상한, 잘못된 응답) 그 입력은 쓰지 않습니다. in-process로 대신 해석하지 않습니다. PNG parser의 typed 거부(잘린 PNG
   등)는 두 정책에서 같은 값이고 이전과 같은 결과입니다. 글꼴은 다릅니다(2026-12-01 개정): in-process 정책은 검사하지 않으므로
   (`InProcessFonts`) 검사 job에만 있는 거부, 곧 256 MiB(`MAX_PROBE_FONT_BYTES`)를 넘는 글꼴과 표본 shaping·표본 길이 검사에
   실패하는 글꼴은 worker 정책에서만 거부됩니다. SFNT가 아닌 bytes처럼 face를 열 때의 거부는 두 정책에서 같습니다.
   - 내보내기: worker 실패는 `ViewExportError::Rejected`(CLI `png-rejected`·`svg-rejected`, 종료 1)이고 파일을 쓰지 않습니다.
     `--accept-issues`로도 넘기지 않습니다. 메시지는 asset id와 진단입니다. typed 거부는 이전처럼 읽을 수 없는 이미지(없는
     이미지 사전 진단)입니다.
   - 고치는 방법 안내(`stellar_ops::parser_isolation::worker_failure_hint`): worker를 시작하지 못함, 메모리 상한, 시간 상한에만
     붙입니다. 안내는 그때의 설정 값에 맞춥니다. `auto`(없음·빈 값)이면 프로젝트 신뢰 또는 `in-process` 설정을 알리고,
     `worker`이거나 모르는 값이면 그 값(모르는 값은 그대로 보여 줌)이 신뢰한 프로젝트도 worker로 보낸다는 것과 `auto`·
     `in-process`로 바꾸는 방법을 알립니다. 설정이 `in-process`인데 worker를 썼다면 호출자가 정책을 직접 넘긴 것이므로 설정
     안내를 붙이지 않습니다. crash·잘못된 응답처럼 parser가 그 입력에서 실패한 경우에는 앱 안 해석을 권하지 않습니다.
   - 앱 글꼴 loader: 그 face는 읽지 못한 face(`None`)이고 기본 chain으로 그립니다. 같은 face·record 조합은 다시 시도하지
     않습니다(기존 load 실패와 같은 cache).
   - 가져오기: `ProjectFontImportError::FaceCheck { face_index, failure }`이고 record를 만들지 않습니다. 이미 복사한 content는
     record가 가리키지 않으므로 기존 `SourceChanged`와 같이 asset GC가 회수합니다.
5. **이미지 asset(내보내기).** `ops::export_view`가 준비 단계에서 그리는 이미지 asset마다 한 번 검사합니다.
   - 새 job `PngCheckJob`(parser 종류 `PngCheck`, frame code 3)은 같은 `decode_png`를 끝까지 실행하고 pixel 없이
     크기·형식(`PngSummary`)만 돌려줍니다. `PngDecodeJob`으로 pixel(최대 256 MiB)을 pipe로 받아도 호출 지점은 크기만 쓰기
     때문입니다.
   - 검사 결과는 asset마다 한 번 만들어 사전 진단·렌더(CPU target)·SVG writer가 같이 씁니다. 렌더는 검사를 통과한 같은
     bytes를 같은 상한(`DecodeLimits::default()`)으로 앱 안에서 다시 decode합니다. decoder는 결정론적이라 worker 상한 안에서
     끝난 입력은 같은 경로를 같은 결과로 지납니다(ADR-0143 결정 5의 글꼴과 같은 근거). 그래서 decode 횟수는 asset 하나에
     세 번에서 두 번(검사 1 + texture 1)으로 줄었습니다.
   - **검사의 worker 메모리 상한은 decoder 상한에서 계산합니다.** `check_png_isolated`는 worker 정책의 메모리 상한을
     `png_check_memory_bytes(입력 길이, 검사 상한)` 이상으로 올려 요청합니다. 정책 값이 더 크거나 상한이 없으면(0) 그대로
     둡니다. 계산은 `decode_png`가 만드는 buffer의 용량 합입니다(worker allocator는 용량을 셉니다).
     - 해제 data: 길이는 `max_inflated` 이하이고 `9 × max_pixels` 이하입니다(16-bit RGBA는 pixel 하나에 8 byte, 행마다 filter
       1 byte). 한 byte씩 늘어나므로 용량은 길이 이상의 가장 작은 2의 거듭제곱입니다.
     - 행 buffer 둘: 각각 `8 × max_pixels`·`max_inflated` 이하(높이 1인 가장 넓은 이미지에서 최대).
     - RGBA 출력 `4 × max_pixels`, ICC profile 두 벌(다음 `iCCP`를 읽는 동안), 여유 1 MiB.
     - 입력에서 나온 buffer(요청 payload, job 입력 사본, IDAT 모음, chunk 목록, `tRNS`·`PLTE`, `iCCP` 이름): 입력 길이의 8배.
     - 기본 decoder 상한에서는 2337 MiB + 입력 × 8입니다(내보내기 asset 입력은 32 MiB 이하).
   - 이유: 앱 안 재해석이 같은 decoder 상한으로 같은 bytes를 decode하므로, worker 상한이 decoder 최악 사용량보다 낮으면 앱이
     decode할 수 있는 유효한 이미지를 거부할 뿐 앱을 지키지 못합니다. 고정 1 GiB에서는 최대 pixel 수의 16-bit RGBA(8192²)가
     메모리 상한으로 끝났습니다(필요한 상한 1282 MiB를 이분 탐색으로 확인). worker 상한은 decoder가 자기 상한보다 많이
     할당하는 결함을 앱 안 재해석 전에 잡는 마지막 방어선으로 남습니다. 경계 입력(기본 상한의 8192² 16-bit RGBA, 작은
     상한에서 정사각형·높이 1·입력 buffer 최대 모양)은 worker crate 시험이 검사 상한에서 decode되는지 확인합니다.
   - 진입점: `export_view_png`·`render_view_png`·`prepare_view_png`·`export_view_svg`·`render_view_svg`는 결정 1·2로 정책을
     정하고, 같은 이름의 `_with` 함수는 정책을 받습니다. CLI와 MCP는 바꾸지 않고 ops 기본 진입점으로 연결됩니다.
6. **글꼴(앱 loader·가져오기).** `project` crate에 검사 interface `fonts::check::FontFaceCheck`를 둡니다. `load_face`·
   `load_document_face`·`import_project_font`는 검사를 인자로 받고, 통과한 bytes만 shaping parser로 엽니다. 구현은 ops의
   `ParserFontCheck`입니다: worker 정책이면 ADR-0143의 font 검사 job(face 로드·cmap·표본 shaping·외곽선)을 실행하고,
   in-process 정책은 검사하지 않습니다(`enabled() == false`, 가져오기는 검사만을 위해 content를 다시 읽지 않음).
   - 가져오기는 hash로 검증한 저장 content의 모든 face를 검사합니다. 아직 제품 호출자가 없으므로 호출자가 검사를 넘겨야
     하는 서명으로 바꿔, 나중의 호출자가 정책을 빠뜨리지 못하게 합니다.
   - 앱 기본 chain(시스템 글꼴)은 OS가 설치한 파일이라 프로젝트 내용이 아닙니다. 앱 안에서 엽니다.
7. **crate 방향.** `stellar-ops → stellar-parser-worker` edge를 더합니다(`crate_graph::allowed_edges`, 의존 그래프 문서).
   runtime과 CLI는 ops를 통해서만 씁니다(`stellar_ops::parser_isolation`, `stellar_ops::parser_worker`). worker crate는 여전히
   `project`·`ops`·`runtime`에 닿지 않습니다. `project`는 worker crate에 의존하지 않습니다(결정 6의 interface).

## Alternatives

- **worker가 없으면 in-process로 대신 해석(fail open)**: 지금 앱 bundle에는 worker가 없으므로 앱의 신뢰하지 않은 프로젝트는
  늘 격리되지 않은 채 동작하고, 그 사실이 드러나지 않습니다. 격리가 기본이라는 약속이 포장 상태에 따라 조용히 사라지므로
  탈락. 대신 실패 메시지에 고치는 방법을 적습니다.
- **프로젝트 파일(`stellar.yaml`)에 설정 key**: 신뢰하지 않은 프로젝트가 스스로 격리를 끌 수 있어 탈락.
- **새 사용자 설정 파일**: 설정 저장소·형식·migration이 새로 필요하고 앱 UI는 다시 설계 중입니다. 환경 변수는 앱(실행
  환경)·CLI·MCP에서 같은 값으로 읽힙니다. 설정 UI가 생기면 같은 세 값으로 옮길 수 있습니다.
- **`PngDecodeJob`의 pixel로 렌더(앱 안 decode 없음)**: export crate의 `EncodedImage`·`ExportAssetSource` 계약을 decode된
  pixel을 싣도록 바꿔야 하고(Metal target 포함), pixel 전체를 pipe로 옮깁니다. 결정론 근거로 앱 안 재해석을 받아들인 글꼴과
  같은 방식으로 두었습니다.
- **`project`가 worker crate에 직접 의존**: domain crate가 tool crate와 export·scene·renderer-core까지 끌어옵니다. 검사
  interface 하나로 충분해 탈락.
- **`sfnt::read_font_file`(container probe)도 worker로**: worker crate는 `project`에 닿을 수 없으므로 parser를 `text`로 옮기는
  구조 변경이 필요합니다. 이 결정에서는 하지 않습니다(Consequences).
- **PNG 검사와 렌더의 decoder 상한을 1 GiB worker에 맞게 낮춤**: 해제 data 용량이 2의 거듭제곱으로 늘어나므로 최대 pixel
  수의 16-bit RGBA를 받으려면 1 GiB가 해제 data만으로 찹니다. 낮추면 8192² 16-bit RGBA를 신뢰한 프로젝트(in-process)에서도
  거부하게 되어 기준 commit보다 받는 이미지가 줄고, 렌더의 `DecodeLimits::default()`(export crate)도 바꿔야 해서 탈락.
- **PNG 검사의 메모리 상한을 없앰(0)**: decoder가 자기 상한보다 많이 할당하는 결함을 앱 안 재해석 전에 잡지 못하므로 탈락.
- **worker 실패를 새 오류 variant·CLI code로**: `ViewExportError`는 CLI·MCP가 모든 variant를 나눠 처리하므로 바깥 crate
  변경이 커집니다. 진행할 수 없는 준비 결과라는 점에서 기존 `Rejected`와 같아 그 값을 씁니다.

## Consequences

- 신뢰하지 않은 프로젝트의 이미지 asset 내보내기(CLI·MCP)와 앱 project 글꼴 열기는 worker에서 먼저 해석되고, parser crash·
  메모리 폭주·무한 loop는 worker만 끝냅니다. 시험: `ops` `export_png::view::isolation_tests`, `parser_isolation::tests`,
  runtime `canvas::text::fonts::tests`, project `fonts::project_font::tests`, worker crate `tests/isolation.rs`.
- **앱 bundle(알려진 회귀, 별도 후속)**: 앱 bundle에는 worker가 없습니다(`release_build.bundled_executables: []`). 그래서
  앱에서 신뢰하지 않은 프로젝트의 project 글꼴은 이 변경부터 기본 chain으로 그립니다(결정 4). 프로젝트를 Git으로 받아 처음
  연 상태가 이 경우이고, 기준 commit에서는 같은 글꼴을 열었습니다. 실패한 face는 cache되어 다시 시도하지 않지만, 앱 안에서
  프로젝트 신뢰를 승인·철회하면 loader가 그 root의 결과를 버리고 창 글꼴 cache도 받아 둔 face를 버린 뒤 창 scene을 다시
  게시해, 새 정책으로 다시 읽습니다(2026-12-01 개정). 그래서 앱 안에서 프로젝트를 신뢰하면 앱을 다시 열지 않아도 그 글꼴로
  그리고, 철회하면 신뢰 아래 앱 안에서 연 face를 더 쓰지 않습니다. `STELLAR_PARSER_ISOLATION=in-process`도 앱
  안에서 엽니다(실행 환경 값이라 앱을 다시 열 때 적용).
  - 선택: worker를 bundle에 넣는 일은 이 변경에 넣지 않고 별도 후속으로 둡니다. ADR-0144 개정(2026-11-30)대로 출시
    inventory 형식 판 2, 그 검사(`xtask` release inventory), Xcode build phase를 같은 변경에서 바꿔야 하는데, 이 작업 묶음이
    맡은 범위(이미지·글꼴 해석 호출 지점과 worker crate) 밖입니다. 이 변경을 통합할 때는 그 후속을 작업 행으로 등록하고,
    앱에서 신뢰하지 않은 프로젝트의 글꼴이 기본 chain으로 그려진다는 것을 알려진 회귀로 남깁니다.
  - fail open(worker가 없으면 앱 안에서 해석)으로 회귀를 피하지 않는 이유는 Alternatives 첫 항목과 같습니다.
- **시간 상한**: PNG 검사의 시간 상한은 10초 그대로입니다. 기본 decoder 상한의 경계 입력(8192² 16-bit RGBA, 2^26 × 1
  16-bit RGBA)은 release worker에서 약 1.3초였습니다(부하 15 안팎). 최적화 없는 시험 build는 같은 입력에 약 13초라, 경계
  시험만 시간 상한을 늘립니다.
- CLI를 cargo로 빌드하면 worker는 같은 target 폴더에 생깁니다(`cargo build --workspace`). `stellar` 실행 파일만 따로 옮기면
  신뢰하지 않은 프로젝트의 이미지 내보내기는 `png-rejected`로 실패합니다(메시지가 방법을 알림). 최적화 없는(debug) worker는
  경계 크기 이미지(8192² 16-bit RGBA)의 검사가 시간 상한 10초를 넘겨 `png-rejected`가 될 수 있습니다(2026-12-01 재현: debug
  `stellar`와 같은 폴더의 debug worker, 11.0초 뒤 종료 1). 그때는 `STELLAR_PARSER_WORKER`로 release worker를 지정합니다.
- `sfnt::read_font_file`(가져오기와 시스템 글꼴의 container probe)은 계속 앱 안에서 실행합니다. worker crate가 `project`에
  닿지 않게 하려면 parser를 `text`로 옮기는 구조 변경이 필요합니다.
- 앱 글꼴 loader는 face를 처음 읽을 때 정책을 정하고 그 결과(읽지 못한 face 포함)를 cache하며, 창마다 오래 사는 글꼴
  cache(`FontCache`)는 loader에서 받은 face를 registry에 듭니다. 앱 안에서 프로젝트 신뢰를 승인·철회하면 loader가 그 root의
  결과를 버리고, 창 글꼴 cache는 loader의 버림 횟수가 바뀐 것을 보고 받아 둔 face를 모두 버려, 다음 그리기가 새 정책으로 다시
  읽습니다(2026-12-01 개정). 앱 밖(CLI 등)에서 신뢰를 바꾸면 record가 바뀌거나 앱을 다시 열 때 새로 정합니다.
- 시험 실행(`cargo test`)은 `STELLAR_USER_DATA_DIR`이 시험 폴더라 프로젝트가 신뢰하지 않음입니다. 제품 진입점을 쓰는 시험은
  worker를 찾지 못해 실패할 수 있으므로, 해석 위치와 무관한 시험은 정책을 명시합니다(`FaceLoader::spawn_with`,
  `*_with` 진입점).

## Compatibility

- 저장 형식·FFI·schema 변경은 없습니다. CLI·MCP 출력 형식과 오류 code 집합도 같습니다(worker 실패는 기존 `png-rejected`·
  `svg-rejected`).
- worker frame: parser 종류 `PngCheck`(code 3)를 더합니다. frame은 같은 build의 host와 worker 사이에서만 쓰므로 판 번호는
  올리지 않습니다(ADR-0143 개정).
- 공개 API: `stellar_assets::isolate::{IsolationSetting, SETTING_ENV, WORKER_PATH_ENV, FLAG_AUTO, WorkerProcess::locate}`,
  `stellar_parser_worker::{PngCheckJob, PngSummary, png::check_png_isolated, png::png_check_memory_bytes}`,
  `stellar_ops::parser_isolation`(`worker_failure_hint` 포함),
  `stellar_project::fonts::check`가 새로 생깁니다. `ProjectFontRecord::load_face`·`load_document_face`·`import_project_font`는
  검사 인자를 더 받고, `ProjectFaceError::Check`·`ProjectFontImportError::FaceCheck` variant가 생깁니다.

## Performance

성능 예산 파일은 바꾸지 않습니다. DEV-MAC(Apple Silicon), release build, 다른 작업 11개가 동시에 빌드하는 부하에서 잰 값입니다.

- 요청 하나당 worker 추가 시간(`STELLAR_MEASURE_FONT=/System/Library/Fonts/Supplemental/Arial.ttf cargo test -p
  stellar-parser-worker --release --test isolation -- --ignored --nocapture measure`, 실행 하나가 50회 중앙값). worker 쪽 값은
  다른 작업과의 CPU 경쟁에 따라 실행마다 수 배씩 달라지고, 1분 부하 평균으로 범위가 정해지지도 않습니다(부하 19\~24에서 다시 잰
  값이 부하가 비슷한 묶음(17\~20)의 최댓값보다 약 2\~7배 컸음, 2026-12-01 개정). 그래서 관측한 전체 범위와 측정 조건만 적습니다. in-process 값은 실행
  사이에 거의 같습니다(PNG 3×2 약 2 µs, 2048×2048 14\~17 ms, Arial.ttf 53\~67 µs).

  | 입력 | worker, 관측한 전체 범위 |
  | --- | --- |
  | PNG 3×2 | 4.9\~77.2 ms |
  | PNG 2048×2048(해제 16 MiB) | 23.0\~93.1 ms |
  | 글꼴 검사 Arial.ttf(773 KB) | 5.1\~98.9 ms |

  측정 조건: DEV-MAC(Apple Silicon) release, 다른 작업 여러 개가 함께 빌드하는 부하. 실행 묶음은 처음 보고(횟수·부하 기록 없음:
  10\~17 ms, 40\~45 ms, 11 ms), 반박 검토 4회(부하 13\~25), 수정 뒤 4회씩 두 번(부하 25\~28, 17\~20), 2차 반박 검토 3회(부하
  19\~24, 입력별 3회 최댓값 PNG 3×2 41.4 ms, 2048×2048 74.0 ms, Arial.ttf 98.9 ms)입니다. 가장 작은 값(약 5 ms)은 처음 보고에서
  잰 process 시작·종료 비용(3.5\~5.8 ms)에 가깝고, 나머지는 감시 loop 간격, 요청 복사, 다른 작업과의 CPU 경쟁으로 봅니다. 다른
  빌드가 없는 기계의 기준 값은 아직 재지 않았습니다.
- `stellar export png`(이미지 asset 하나, 15회 교대 실행 중앙값): 1024×1024 PNG 기준 commit 92.1 ms → in-process 설정 84.0 ms
  → 신뢰하지 않은 프로젝트 기본(worker) 100.1 ms, 신뢰한 프로젝트 기본 84.2 ms. 2048×2048은 498.3 → 385.2 → 424.3 ms.
  이미지가 없는 View는 27.6 → 27.1 ms(차이 없음, 신뢰 저장소 읽기 포함). in-process가 빨라진 것은 asset당 decode가 세 번에서
  두 번으로 줄었기 때문입니다. 출력 PNG는 세 경우 모두 byte 단위로 같습니다.
- 메모리: 이미지 검사 응답은 크기·형식만이라 host가 pixel 응답 buffer(최대 288 MiB)를 잡지 않습니다. 앱 안 재해석은 worker가
  검사 상한(결정 5) 안에서 끝낸 입력에만 일어납니다. worker allocator가 센 최대 사용량(release worker, 요청 frame의 상한을
  이분 탐색, 1 MiB 단위)은 기본 decoder 상한의 경계 입력에서 다음과 같고 모두 검사 상한(이 입력들에서 약 2339\~2341 MiB)
  안입니다.
  - 8192² 16-bit RGBA(파일 0.5 MB): 1282 MiB. 고정 1 GiB에서는 메모리 상한 종료였습니다.
  - 2^26 × 1 16-bit RGBA(행 buffer 최대): 2306 MiB.
  - 8192² 8-bit RGBA: 769 MiB.
- 검사 상한을 올려도 시간은 바뀌지 않습니다(상한은 할당 합을 비교하는 값일 뿐입니다). 미신뢰 프로젝트에서 8192² 16-bit RGBA
  이미지 asset 하나를 debug `stellar`와 release worker로 내보내면 성공(종료 0)이고 23.9초였습니다. release worker의 검사는 약
  1.3초이고, 나머지는 최적화 없는 build의 앱 안 재해석과 렌더입니다.

## Security

- 신뢰하지 않은 프로젝트의 이미지·글꼴 bytes는 기본으로 worker에서 먼저 해석되고, 앱·CLI는 worker가 통과시킨 bytes만
  해석합니다. 검사하지 않는 경로(표본 밖 글꼴 glyph의 lazy table 읽기)는 ADR-0143 결정 5와 같이 기존 무 panic 계약이 맡습니다.
- 격리를 끄는 값은 실행 환경에만 둘 수 있고, 모르는 값은 가장 엄한 값으로 읽습니다. worker 위치 환경 변수는 절대 경로만
  받습니다. worker에게는 여전히 bytes만 넘기고 환경 변수는 비웁니다.
- 실패 메시지는 asset id와 진단 종류만 담고 파일 경로를 담지 않습니다.

## Migration

없음. 기존 데이터와 저장 형식은 그대로입니다. `load_face`·`load_document_face`·`import_project_font`를 부르는 코드는 검사
인자(`ParserFontCheck` 또는 `InProcessFonts`)를 넘깁니다.

## 개정(2026-12-01, 신뢰 승인·철회 뒤 글꼴 다시 읽기·문장 정정·release 끝에서 끝 기록)

- **신뢰를 바꾸면 그 root의 글꼴 결과를 버립니다.** 앱 글꼴 loader(`FaceLoader`)의 cache key에는 정책이 없고 읽지 못한 face(`None`)도
  남아, 앱 안에서 신뢰를 승인해도 앱을 다시 열기 전까지 기본 chain으로 그렸습니다(회귀 완화책 "신뢰하면 앱 안에서 엶"이 효과 없음).
  이제 `check_project_trust`가 승인·철회를 기록하면 `FaceLoader::forget_root`로 그 root의 결과(읽지 못한 face 포함)를 버립니다.
  background loader는 받은 순서대로 처리하고(앞서 접수한 읽기의 결과도 버림) 버린 것이 있으면 `notify`로 창 scene을 다시 게시해,
  다음 그리기가 새 정책으로 다시 읽습니다. 조회(`decision == None`)는 버리지 않습니다(정책을 바꾸지 않음). key에 정책 종류를 넣는
  방법은 그리기마다 정책(신뢰 저장소와 `stellar.yaml`)을 읽어야 해서 택하지 않았습니다.
  - 창마다 오래 사는 글꼴 cache(`FontCache`)는 registry에 없는 face만 loader에 묻습니다. 그래서 loader만 버리면 승인 방향(실패한
    face는 registry에 없음)은 다시 읽지만, 철회 방향은 신뢰 아래 앱 안에서 연 face를 그 창을 다시 열거나 글꼴 record가 바뀔
    때까지 썼습니다(반박 검토에서 지적, 시험으로 재현). loader는 결과를 버릴 때마다 버림 횟수(`FaceLoader::forgets`)를 올리고
    (버린 것이 있을 때만, 같은 lock 안에서 버린 뒤), 창 cache는 scene을 만들 때(`sync_registrations`) 그 값이 만들 때와 다르면
    받아 둔 face를 모두 버리고 다시 받습니다. 대체 글꼴로 만든 layout과 공유 scene은 loader 알림이 부르는 다시 게시 경로가 이미
    버립니다. 버림 횟수는 root를 나누지 않아, 다른 프로젝트 창도 face를 한 번 다시 받습니다(드문 사용자 동작이라 단순한 쪽을
    택함). 철회를 처리하는 `AppRuntime::project_trust`에서 같은 폴더 창의 cache만 비우는 방법은 loader가 결과를 버리기 전에 창이
    옛 결과를 다시 받을 수 있어(loader thread가 `Forget`을 아직 처리하지 않음) 택하지 않았습니다.
  - 시험: runtime `canvas::text::fonts::tests::trust_decisions_drop_the_roots_cached_faces`(loader cache, 제품과 같은 OS 신뢰
    저장소 정책, worker 없음), `trust_decisions_reach_a_window_font_cache`(같은 정책에서 창 cache가 승인 뒤 project 글꼴, 철회 뒤
    기본 chain으로 그림; 고치기 전에는 철회 뒤에도 project 글꼴이라 실패), `background_forget_notifies_and_reloads_under_the_new_policy`
    (버림 횟수가 알림 전에 오르고, 버린 것이 없으면 그대로). Consequences의 해당 문장을 고쳤습니다.
- **결정 4의 typed 거부 문장**을 PNG로 한정하고 글꼴 예외(검사 job에만 있는 256 MiB·표본 shaping·표본 길이 거부)를 적었습니다.
- **Performance의 worker 추가 시간 표**를 1분 부하 평균별 범위에서 관측한 전체 범위와 측정 조건으로 바꿨습니다. 다시 재지는
  않았습니다(부하 없는 기준 값은 남은 일).
- **release 끝에서 끝 기록**(fe859fc1 뒤 처음): 신뢰하지 않은 프로젝트(측정 프로젝트 `write_measurement_project`, 8192² 16-bit RGBA
  PNG asset 하나, 파일 0.8 MB)를 release `stellar`와 같은 폴더의 release worker로 `stellar export png` 하면 종료 0이고(10.2초, 부하
  31\~37), `STELLAR_PARSER_ISOLATION=in-process` 출력(7.9초)과 byte 단위로 같습니다(SHA-256 `d1095279…`). 같은 프로젝트에서
  `STELLAR_PARSER_WORKER=/nonexistent/…`이면 `png-rejected`라 auto 정책이 worker를 쓴 것이 맞습니다. debug `stellar`와 같은 폴더의
  debug worker는 시간 상한으로 `png-rejected`(11.0초)이고, debug `stellar`와 release worker는 종료 0(53.1초)이며 출력이 같습니다.
  Consequences와 `docs/guides/stellar-cli.md`(이미지 격리 항목)에 debug worker 안내를 더했습니다.
