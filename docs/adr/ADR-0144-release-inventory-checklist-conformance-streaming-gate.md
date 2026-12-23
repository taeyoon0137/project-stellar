# ADR-0144: 초기 릴리스 기능 inventory·수용 기준 체크리스트·파일 형식 conformance runner·스트리밍 부하 게이트

## Status

Accepted (2026-11-24). engine lane `release-inventory`의 결정입니다. 계획서 XVI.11.8, XVI.11.9, XXVIII.2.2, XXIX.6.7의
엔진 부분을 다룹니다. 보호 경로(`crates/core-types`·`crates/storage`·`crates/ffi`·`schemas`·`config/performance-budgets.yaml`)는
바꾸지 않습니다. 기존 ADR 본문은 고치지 않습니다.

2026-12-16 [첫 출시 기능 검증 개정](#agent-release "앱 내 에이전트와 MCP를 필수로 바꾼 판정 기준")이 기존 비노출 기준 중 에이전트와 MCP 항목을 대체합니다.

- 개정(2026-11-30): 결정 5의 manifest 읽기를 crate graph 검사의 제한 TOML 해석기 하나로 합칩니다. release inventory가
  따로 두던 줄 단위 manifest 읽기(`default` feature, `[[bin]]` 이름)는 지웁니다. 결정 8의 자동 증빙(`경로::함수`)을 기본
  시험 실행(macOS arm64, cargo feature 없는 `cargo test`)에서 실제로 도는 시험으로 좁히고, 소스는 xtask 공용 소스
  lexer 하나로 읽습니다. 파일 링크는 자격 증명 없이 도는 script(머리 주석 선언)만 자동 증빙으로 셉니다.

## Context

- 초기 릴리스 G8(Phase XVI 완료 조건) 앞에 남은 엔진 쪽 검사가 네 가지입니다. (1) 로드맵 기능(아키텍처 §4.2)이 초기 빌드에
  노출되지 않음, (2) 아키텍처 §41 수용 기준마다 증빙이 연결됨, (3) 파일 형식 corpus(XXVIII.2.1)를 공식 구현으로 판정하는
  runner와 기대 결과 schema, (4) 에이전트 출력 스트리밍 중 캔버스 인터랙션 계약(§6.2\~§6.4).
- 사용자 방향(2026-11-23): 엔진·기능만 만들고 Swift UI·셸 FFI는 더하지 않습니다. macOS 셸 UI는 ADR-0098로 지워졌습니다.
  검증은 Rust 시험·CLI로 합니다.
- 앱이 코어에 닿는 길은 C ABI(`crates/ffi`, `stellar_ffi.h`)뿐입니다(ADR-0013). 앱이 링크하는 Rust 코어는 `stellar-ffi`
  release staticlib이고(XVI.9.1), 그 전이 의존에는 `stellar-runtime`을 거쳐 agent·export·codegen crate와 고급 Git core
  API(`stellar-git-porcelain::advanced`)가 들어 있습니다. terminal·MCP·plugin crate는 들어 있지 않습니다.
- corpus manifest(`docs/spec/conformance/manifest.yaml`)의 기대 결과는 저장소 밖 임시 도구로 만들었고, 오류 이름은 "기준 구현
  오류 값의 variant 이름을 바깥부터 `/`로 이은 문자열"입니다(README §5.2). 오류 enum이 바뀌면 manifest를 다시 만들어야 하는데
  이를 강제하는 저장소 검사가 없었습니다.
- XXIX.6.6 출력 격리 inventory는 `crates`·`tools`·`apps` 소스에 공급자 출력 형식 표지와 디코더 이름이 agent-host 밖에 없음을
  검사합니다. 성능 게이트는 xtask(`tools/`)에서 돌아야 하지만 제품 수신처(`SessionOutput`)를 만들려면 디코더 종류를 골라야
  합니다.

## Decision

### 파일 형식 conformance runner (XXVIII.2.2)

1. **구현 경계와 runner.** `cargo xtask conformance`가 corpus manifest를 기준 제한 YAML loader로 읽고, 기대 결과 schema로
   검사하고, corpus 무결성(sha256, 복사 원본 byte 동일, 입력·seed 누락, `# expect:` 주석)을 확인한 뒤 모든 항목을 구현으로
   실행합니다. 구현 경계는 `Implementation::run(target, input) -> Outcome(Accepted{canonical}·Rejected(이름)·Failed)`입니다.
   공식 구현은 제품 reader·writer를 README §5.1 절차 그대로 부르고 별도 parser를 두지 않습니다. 외부 구현은 실행 파일 규약
   (`<exe> <target> <입력 파일>` → `ok`[+`canonical:true|false`] 또는 `error:<이름>`)으로 붙입니다(아키텍처 §35 독립 구현
   상호 검증).
2. **기대 결과 schema.** 기준은 Rust 검사 하나(`conformance::corpus::parse_manifest`)이고, `--schema`가 같은 상수로 JSON
   Schema(draft 2020-12, `stellar.conformance-expected-result.v1`)를 냅니다. 규칙: 닫힌 키 집합, `valid` ⇔ `expect: ok`,
   `canonical`은 받아들임 항목이면서 writer가 있는 대상(`restricted-yaml` 제외)에만 필수, `copied` ⇔ `source`, 상대 경로에
   `..`·절대 경로 금지, `sha256:` + 소문자 hex 64자, id 유일.
3. **오류 이름.** 오류 값의 `Debug` 표현에서 하나의 규칙으로 만듭니다: variant·값 타입 이름을 `/`로 잇고, tuple 인자 문자열과
   `reason`·`path` 문자열 field는 `[...]`, 수만 감싼 값 wrapper(`StableId(…)`)와 그 밖의 문자열·수는 버립니다. 공식 구현은 이름까지
   같아야 하고(strict), 외부 구현은 받아들임·거부와 canonical만 봅니다(README §5.2: 이름은 형식 계약이 아님).
4. **기대 결과 갱신.** `--bless`는 공식 구현 결과로 `validity`·`expect`·`canonical`만 다시 쓰고(기준 canonical writer, 다른
   줄 불변) 바뀐 항목을 보고합니다. corpus 소유 작업이 실행하고 바뀐 줄을 리뷰합니다. 저장소 corpus의
   `document-definition-trailing`은 Text style 표 도입 뒤 오류 이유가 `trailing bytes`에서 `Text style 표 형식`으로 바뀌어
   지금 어긋나 있습니다. corpus는 이 lane의 소유 경로가 아니라 고치지 않고, 시험이 이 어긋남을 정확히 하나로 고정합니다.
   이 어긋남은 이름만의 차이가 아닙니다. 의미 명세 §2.5는 끝 잔여 bytes를 거부한다고만 적고 기준 구현은 문서 정의 뒤 유효한
   Text style 표를 받아들이므로, `--bless`만으로 닫지 않고 §2.5와 corpus 항목(Text style 표가 붙은 정의)을 함께 고칩니다.

### release feature inventory (XVI.11.8)

5. **빌드 설정과 inventory.** `docs/release/initial-release-features.yaml`이 초기 릴리스 빌드 설정(release package
   `stellar-ffi`, profile, target, cargo `--features` 없음, 번들 추가 실행 파일 없음)과 계획서의 일곱 기능(terminal, mcp, agent,
   export, plugin, codegen, advanced-git-ui)을 적습니다. `exposure`는 `off`만 허용합니다. `cargo xtask release-inventory`가
   inventory 형식, cargo feature·`default` feature, 번들 기능 실행 파일(`--app`이면 빌드한 번들도), 링크 정책, 셸 경계,
   고급 Git 쓰기 flag(XXVI.4.2)를 검사합니다. `release_build`는 선언으로 끝나지 않고, 앱이 실제로 실행하는 빌드 명령인 Xcode
   project의 `Build Rust core (cargo)` build phase 스크립트와 대조합니다: `cargo build`가 release package만 빌드하고 cargo
   feature(`-F`·`--features`·`--all-features`)를 켜지 않으며, `-p <package> --release --target <target>` 명령이 있어야
   합니다. 기능 crate가 만드는 실행 파일은 모두 그 기능의 `executables`에 있어야 합니다. release package의 `default`
   feature와 기능 crate 실행 파일은 crate graph 검사와 같은 제한 TOML 해석기(`crate_graph::manifest`)로만 읽습니다. 실행
   파일은 그 결과에 Cargo target 규칙(`crate_graph::targets`: 명시 `[[bin]]`·inline `bin = [..]`, 자동 발견
   `src/main.rs`·`src/bin/*.rs`·`src/bin/*/main.rs`, `autobins`, edition 2015의 자동 발견 기본값)을 적용해 찾고, package
   이름 → manifest도 같은 해석기·member 규칙으로 찾습니다. build phase나 release package manifest를 읽거나 해석하지 못하거나
   target 선언을 해석하지 못하면(이름 없는 `[[bin]]`, `[bin]`, 문자열이 아닌 `default`) 검사를 건너뛰지 않고 위반입니다(닫힌
   쪽 실패).
6. **링크 정책은 두 가지.** `absent`(terminal·mcp·plugin)는 release package가 기능 crate에 normal·build 의존으로 전이적으로도
   도달하면 위반입니다(기존 crate graph 해석기 사용). `inert`(agent·export·codegen·advanced-git-ui)는 링크되는 이유를 적고, 셸
   경계 — C ABI 헤더 식별자, FFI 소스 식별자, 셸 공유 명령 ID(`AppCommand`, 셸 메뉴 명령 이름) — 에 기능 이름 조각이 없어야
   합니다. 조각은 식별자를 `_`·`.`·대소문자 경계로 나눈 단위입니다. 기능과 무관한 식별자(`fetch_add`)는 이유와 함께
   `surface_allow`에 두고, 쓰이지 않는 예외와 실제로 링크되지 않는 `inert` 항목은 낡았다고 보고합니다. agent 등 inert crate를
   앱 링크에서 빼는 구조 변경은 하지 않습니다(runtime이 상태 기계를 보유하고, 노출 여부는 진입점이 정함).

### 수용 기준 체크리스트 (XVI.11.9)

7. **항목은 §41에서 읽습니다.** `cargo xtask release-checklist`가 아키텍처 §41 소제목·목록을 문서에서 직접 읽고,
   `docs/release/acceptance-evidence.yaml`(원본)의 연결로 `docs/release/initial-release-checklist.md`(생성 결과물)를 만듭니다.
   §41에 없는 항목·중복·연결 없는 항목은 위반입니다. `--check`는 결과물이 최신이고 위반 0일 때만 통과합니다.
8. **증빙 종류와 미증빙.** 자동(테스트 artifact: `경로::함수`는 기본 시험 실행에서 실제로 도는 `#[test]` 함수, `경로`는 자격
   증명 없이 도는 검사 script), 수동(owner 역할·증거 파일·절차가 모두 필요), 보류(ADR 결정 파일과 이유). 링크가 하나라도 무효면 그 항목은
   미증빙입니다. 항목마다 구현 행 ID를 적고 원장에 있는지 확인하지만, 행 상태는 결과물에 넣지 않습니다(원장은 통합 때마다
   바뀌므로 다른 작업의 통합만으로 결과물이 낡지 않게). 체크리스트는 연결의 완전성을 판정하고, 테스트 통과와 기준 장비 실행은
   G8 release report(XVI.11.7)가 판정합니다.
   - 기본 시험 실행은 실행 환경 `DEV-MAC`·`CI-MAC`·`REF-MAC`(macOS arm64)에서 cargo feature 없이 돌린 `cargo test`(test
     profile)입니다. `cfg` 값은 `unix`·`test`·`debug_assertions`·`target_os = "macos"`·`target_arch = "aarch64"` 등이 참이고
     `feature = ..`·`windows`와 모르는 이름은 거짓입니다. `feature = ..`가 거짓인 것은 package에 default feature가 없을 때만
     맞습니다(있으면 `cargo test`가 그 feature를 켜 `cfg(not(feature = ..))`·`cfg_attr(feature = .., ignore)` 판정이 뒤집힘).
     그래서 `[features].default`가 비어 있지 않은 package의 시험은 증빙으로 세지 않습니다.
   - 판정은 xtask 공용 소스 lexer(`rust_source`)와 crate graph manifest 해석기·target 규칙(결정 5)으로 합니다. (a) 함수가 그
     파일 module 범위(파일·inline module 안, 함수 본문·`impl`·macro 정의·macro 호출 인자 `m!(..)`·`m![..]` 밖)에 있고,
     `cfg_attr`를 그 환경으로 펼친 속성에 `#[test]`가 있고 `#[ignore]`가 없습니다(`#[cfg_attr(.., ignore)]` 포함, 여러 줄
     속성과 빈 줄은 Rust처럼 읽음). (b) 함수,
     감싼 inline module, 파일 첫머리 `#![cfg]`, 그 파일을 선언한 `mod 이름;`의 `cfg`가 모두 참입니다. (c) 파일이 Rust module
     경로 규칙대로 `mod` 선언을 거쳐 lib·bin·test target 루트에 닿고, 그 target에 `required-features`·`test = false`·
     `harness = false`가 없습니다.
   - workspace 전체 실행에서 다른 crate의 dev 의존이 feature를 켜 주는 시험(git-porcelain `fixture_harness`의
     `test-support`)도 세지 않습니다. 그 feature는 다른 crate의 선언에 따라 바뀌고 package 단독 실행(`cargo test -p`)에서는
     돌지 않습니다. `#[path]` module, inline module 안의 `mod` 선언, macro가 만든 시험, 해석할 수 없는 소스·속성·`cfg`·
     manifest는 증빙으로 세지 않습니다(닫힌 쪽 실패).
   - 파일 링크(`경로`)는 `#!`로 시작하는 실행 script이고 머리 주석에 `# 자격 증명: 없음`과 `# 자격 증명: 필요` 가운데 하나를
     선언합니다. `없음` script가 주석이 아닌 줄에서 파일 이름으로 부르는 `scripts/` 아래 script도 전이적으로 모두 `없음`이어야
     합니다. 선언이 없거나 `필요`인 script(`sign_release.sh`: 서명 identity, `notarize.sh`: 공증 자격 증명)는 자동 증빙이
     아니고 수동 절차에 적습니다. 자동 증빙은 자격 증명 없이 누구나 다시 돌릴 수 있어야 하기 때문입니다.

### 스트리밍 부하 성능 게이트 (XXIX.6.7)

9. **부하는 제품 실행기와 제품 수신처.** `stellar_bench_fixtures::agent_stream`이 구독 CLI 테스트 대역(XXIX.2.2)을 제품 실행기
   (`preflight`·`launch`)로 실행하고, 출력은 제품 수신처 `SessionOutput`(원문 버퍼 8 MiB + 디코더 + 채팅 목록)이 받습니다.
   출력 내용은 agent-host 디코더 fixture(`normal.jsonl`)를 반복한 것이라 공급자 형식을 새로 쓰지 않습니다. 디코더 종류를 고르는
   코드는 `benchmarks/fixtures`에 두어 XXIX.6.6 격리 검사 범위(`crates`·`tools`·`apps`) 밖에 있습니다. 이 crate는 제품 crate가
   아니고 제품 코드가 의존하지 않습니다(ADR-0019). 대역 서명 확인은 정해 둔 결과로 대신합니다.
10. **측정과 판정.** `cargo xtask release-streaming-gate`가 부하를 시나리오·보기 모드마다 새로 시작하고, 그동안 core replay
    (XVI.2.2)를 실행합니다. 판정: (a) 재생 결과가 release gate(p50·p95·p99·통제 가능 상한·sample 수)를 통과하고 Hover·Select는
    §6.4 상한(`hover_limit_us`) 이하, (b) 120 Hz UI 스레드의 frame 일(새 채팅 item·신호·원문 통계 가져오기) 한 번이
    `thread_occupancy_max_us` 이하, (c) 모든 poll에서 원문 버퍼 길이 ≤ 상한, (d) 재생하는 동안 reader가 출력 조각을 처리하지 못한
    구간(연속한 두 조각의 수신처 처리 끝 사이)이 100 ms를 넘은 적 0, 측정 끝까지 출력 지속, 디코더 실패 0. 수신 정지는 수신처 앞
    sink(`ReceptionClock`)에서 잽니다. UI poll은 수신처와 같은 lock을 기다리므로, UI 쪽에서 받은 byte 증가를 보면 lock 때문에
    수신이 막힌 동안 관찰자도 막혀 정지를 놓칩니다. 보기 모드는 채팅(`chat`)과 원문 보기 열림(`raw`: worker가 100 ms마다
    표시 텍스트 준비, ADR-0005 §6)입니다. 기준값은 모두 `config/performance-budgets.yaml`에서 읽습니다. 결과 JSON
    (`stellar.streaming-gate-result.v1`)은 보기 모드마다 부하 중 인터랙션 결과를 core replay와 같은 표준 성능 결과
    (`stellar.performance-result.v2`, 환경·fixture hash·profile 포함, 같은 writer)로 담고, UI poll·원문 버퍼·수신 값, 재생하는
    동안 수신처 lock 한 번 점유 최대(`lock_hold_max_ns`, 기다린 시간 제외, ADR-0092 개정)와 게이트 위반을 따로 담습니다. lock 점유는
    UI poll 시간에서 lock 보유와 lock 대기·스케줄링 지연을 나눠 보는 관찰값이고 판정하지 않습니다(UI 영향은 (b)가 판정). release
    근거는 기준 장비(`REF-MAC`) release build 결과뿐이고, 다른 환경의 결과는 관찰입니다.

## Alternatives

- **오류 enum마다 이름 대응표**: 오류 타입 30여 개를 손으로 대응하면 enum 변경을 놓치고 대응표가 두 번째 기준이 됩니다. `Debug`
  규칙 하나가 어긋남을 바로 드러냅니다.
- **corpus manifest를 이 lane에서 고침**: 한 줄 갱신이지만 소유 경로 밖이고, 갱신 자체가 리뷰 대상이라 corpus 소유 작업에 둡니다.
- **기능 crate를 앱 링크에서 제거**(cargo feature로 agent·export 분리): runtime·ops 구조 변경이 크고 사용자가 요청하지 않았습니다.
  진입점 검사로 노출을 막습니다.
- **release inventory 전용 줄 단위 manifest 읽기**: 같은 manifest를 두 parser가 읽으면 판정이 갈립니다. 줄 단위 읽기는
  머리글 공백(`[ features ]`·`[[ bin ]]`), 따옴표 key(`"default"`), literal string(`name = 'stellar-mcp'`), dotted
  key(`features.default`)·inline 표·inline target 배열(`bin = [{ .. }]`)을 놓쳐, 켜진 `default` feature와 목록에 없는 실행
  파일을 조용히 통과시켰습니다.
- **빌드 설정을 inventory 선언만으로 판정**: inventory의 `release_build`와 실제 빌드 명령이 따로 바뀔 수 있어 두 번째 기준이
  됩니다. ADR-0098 뒤에도 빈 창 셸의 Xcode project가 Rust 코어를 빌드하므로, 그 build phase 스크립트를 읽어 대조합니다(앱
  디렉터리는 읽기만 하고 바꾸지 않습니다). `scripts/macos/rust_core_phase_check.sh`는 그 phase가 실행되는지만 보고 cargo
  인자를 판정하지 않습니다.
- **함수 바로 위 줄만 보는 속성 검사**: 여러 줄 속성, 감싼 module·파일·`mod` 선언의 `cfg`, `impl` 안 함수, 어느 target에도
  컴파일되지 않는 파일, required-features 시험 target을 구분하지 못합니다. Rust 항목 구조를 소스 lexer 하나로 읽습니다.
- **자격 증명 script 목록을 검사 코드에 둠**: script가 무엇을 요구하는지를 검사 코드가 따로 적으면 두 번째 기준이 되고, 목록에
  없는 새 script는 자동 증빙으로 통과합니다(열린 쪽 실패). script가 머리 주석에 스스로 선언하고, 선언이 없으면 자동이 아닙니다.
- **workspace 전체 실행의 feature 통합을 참으로 봄**: `cargo test --workspace`에서는 다른 crate의 dev 의존이 feature를 켜 주지만,
  그 값은 다른 crate 선언에 따라 바뀌고 package 단독 실행에서는 돌지 않아 증빙이 흔들립니다.
- **체크리스트에 원장 상태 포함**: 통합 때마다 결과물이 낡아 다른 작업의 검사가 실패합니다.
- **스트리밍 부하를 in-process thread로만 생성**: pipe·reader 스레드·프로세스 경로가 빠집니다. in-process 출처는 시험용으로만 둡니다.
- **게이트 harness를 xtask에 둠**: 디코더 종류 이름이 `tools/` 소스에 들어가 XXIX.6.6 격리 검사에 걸립니다.

## Consequences

- 긍정: 파일 형식 기대 결과가 저장소 검사가 되고 독립 구현을 같은 runner로 판정할 수 있습니다. 로드맵 기능 노출이 빌드 설정·셸
  경계 검사로 고정됩니다. §41 항목마다 증빙 연결이 생깁니다. 스트리밍 중 인터랙션 계약을 headless로 잴 수 있습니다.
- 부정: `#[path]` module과 macro가 만든 시험은 링크할 수 없고, 링크 파일의 package가 workspace member인지는 보지 않습니다.
  Cargo target 규칙은 bench·example target을 찾지 않고 edition 2015 legacy 경로(`src/<name>.rs`)를 추론하지 않습니다
  (그런 선언은 오류로 둡니다). `cargo xtask conformance`는 corpus가 갱신될 때까지 1개 실패(종료 65)입니다. 연결된 테스트 이름을 바꾸면 체크리스트
  검사가 실패합니다(의도). 셸 경계 판정은 이름 조각 기반이라 다른 이름의 진입점은 `api_words`에 더해야 잡힙니다.
- 측정 관찰(DEV-MAC release build, 작업 보고서 XXIX.6.7, 원문 보기 준비를 수신처 lock 밖으로 옮긴 뒤 2026-11-30에 다시 잼): 측정
  20개 모두 UI poll 단일 점유가 2 ms를 넘었습니다(292 ms\~1.35 s). 인터랙션은 variant-change만 gate를 넘었고(p50 24.1 ms), 부하
  없는 core replay 기준선도 넘으므로(p50 25.9 ms) 스트리밍과 무관합니다. 원문 버퍼 상한은 모든 poll에서 지켰고, 무수신 구간 최대는
  `raw` 모드 0.82\~4.1 ms, `chat` 모드 0.72\~2.8 ms로 두 모드가 같은 범위입니다(고치기 전 `raw` 21\~80 ms). 수신처 lock 한 번 점유
  최대는 0.65\~4.1 ms입니다. 판정 (c)는 원문 버퍼가 스스로 보고하는 길이만 봅니다. `RawBuffer::push`가 같은 lock 안에서 매번
  상한으로 자르므로 이 값은 구조상 상한을 넘을 수 없고, 프로세스 메모리(채팅 목록, 디코더 버퍼, 원문 보기 표시 텍스트와 그
  snapshot이 잡은 block)는 재지 않습니다. 검증 기준의 메모리 상한 유지를 재려면 측정 방법과 예산 key가 따로 필요합니다. 측정 때
  load average는 약 4\~5였습니다. 부하 상태는 관찰일 뿐 판정 근거가 아닙니다.
- 코드·측정에서 확인한 사실과 추정: 원문 보기 표시 텍스트 준비는 이제 lock 안에서 snapshot(block `Arc` 복사)만 하고 변환은 lock
  밖에서 합니다(ADR-0092 개정). 그래도 UI poll이 오래 걸린 것은 lock 보유(최대 4.1 ms)가 아니라 lock을 얻기까지 기다린 시간입니다
  (측정 하나의 poll 수 4\~673회, 원문 보기 준비 호출도 변환 약 20\~25 ms보다 긴 235 ms\~1.42 s). 원인은 경합으로 추정합니다. reader는
  pipe가 늘 차 있어 조각 처리(디코드 포함 약 0.5\~0.7 ms) 사이에 lock을 곧바로 다시 잡고, std `Mutex`는 기다린 순서를 보장하지
  않습니다. 저장소에 남기지 않은 임시 측정(release, in-process)에서 reader가 조각 사이에 쉬지 않으면 UI 대기 최대 2.7 s·lock 점유
  최대 1.9 ms였고, 조각 사이에 20 µs를 두면 UI 대기 최대 29 ms였습니다. UI가 수신처 lock을 기다리지 않는 증분 전달이나 디코드를
  수신처 lock 밖으로 옮기는 수정은 agent-host 후속 작업 몫입니다.

## Compatibility

- 파일 형식·공개 API·FFI 변경 없음. corpus manifest 형식은 그대로이고 schema는 기존 형식을 기술합니다.
- 새 xtask 명령 4개(`conformance`, `release-inventory`, `release-checklist`, `release-streaming-gate`).

## Performance

- 성능 예산 값은 바꾸지 않습니다. 스트리밍 게이트는 기존 `release_gate`와 예산 key(`thread_occupancy_max_us`, `hover_limit_us`)를 씁니다.

## Security

- 체크리스트는 서명 identity·공증 자격 증명이 필요한 script를 자동 증빙으로 세지 않습니다. 자격 증명은 저장소에 두지 않고
  수동 절차의 owner가 다룹니다.
- 대역 서명 확인 대용(`TestDoubleVerifier`)은 benchmark crate에만 있고 제품 경로에 없습니다. 게이트 결과 JSON은 개수·시간만 담고
  출력 내용·경로를 담지 않습니다. inventory는 MCP·에이전트 실행 파일이 앱 번들에 들어가지 않음을 검사합니다.

## Migration

- 없음. corpus 기대 결과 갱신은 `cargo xtask conformance --bless`로 corpus 소유 작업이 합니다.

## 개정(2026-11-30, spec-corpus: 문서 정의 뒤 Text style 표)

1. **문서 정의 뒤 Text style 표는 의도한 형식이고, 고칠 쪽은 명세와 corpus입니다.** 결정 4가 남긴
   `document-definition-trailing` 어긋남을 닫습니다. 근거:
   - 894f2918(`Feat: 문서 기본 타이포그래피와 스타일 표의 저장 및 속성별 병합 연결`)이 한 commit에서
     `DocumentDefinition::encode`가 비어 있지 않은 표를 정의 뒤에 붙이고, `decode`가 남은 bytes를 그 표로 읽고, 표가 있는
     DocumentManifest를 pointer schema 2로 저장하게 했습니다. ADR-0067 §4가 이 저장 상태를 현행 구현 기록으로 적고 있습니다.
   - 새 프로젝트의 문서는 처음부터 표를 가집니다(`stellar_project::create::initial_document`가
     `DocumentTextStyles::initial`을 넣음). decoder를 명세 문구대로 고쳐 끝 잔여 bytes를 모두 거부하면 저장된 모든 새 문서를
     읽지 못합니다.
   - 의미 명세는 "코드와 이 문서가 다르면 이 문서가 틀린 것"이라고 정합니다. 명세 기준 commit `24728e3`은 894f2918보다
     앞이라 표를 적지 못했습니다.
2. **명세.** 의미 명세 §2.5에 `definition = document ‖ text_styles?`와 §2.5.1 `STTS` v1 byte 규칙(필드, 값 규칙, canonical
   규칙, decode가 보지 않는 것)을 적었습니다. 남은 bytes는 전체가 표 하나여야 하고, 아니면 `Malformed[Text style 표 형식]`,
   빈 표는 `Malformed[빈 Text style 표 중복 표현]`입니다. decoder는 바꾸지 않았습니다.
3. **corpus.** 받아들이는 항목 `document-definition-text-styles`(모든 절을 한 번씩 쓰는 표)와 거부 항목 다섯(잘림, 표 뒤
   잔여 1 byte, version 2, 빈 표, 문단 index 역순)을 더했습니다. 새 항목의 기대 결과는 명세 절에서 정해 적었고, §2.5·§2.5.1
   규칙을 옮긴 저장소 밖 별도 판정기(scratch)와 기준 구현이 모두 같은 결과를 냈습니다. 낡은 `document-definition-trailing`은 `--bless`로
   `Malformed[Text style 표 형식]`으로 갱신했고 바뀐 줄은 그 하나입니다. `baseline_commit`은 기대 결과를 다시 확인한
   `d966736`으로 고쳤습니다(`--bless`는 이 값을 바꾸지 않습니다). 시험의 `KNOWN_DRIFT`는 비었고, `cargo xtask conformance`는
   68개 항목 모두 통과(종료 0)입니다.
4. **갱신 절차 보완.** 기준 구현의 동작이 바뀌어 항목이 어긋나면 `--bless` 전에 그 동작을 근거 명세 절이 적고 있는지 봅니다.
   적고 있지 않으면 명세와 그 동작을 보여 주는 corpus 항목을 함께 고칩니다. 이름만 갱신하면 명세와 기준 구현의 차이가
   가려지기 때문입니다(corpus README §7).

- 호환성: 파일 형식·공개 API·FFI 변경 없음. 명세가 기존 bytes를 적은 것이고, corpus manifest 형식은 그대로입니다.

## 개정(2026-11-30, spec-corpus: 외부 구현 시간 제한)

1. **외부 구현 실행마다 시간 제한.** 결정 1의 외부 구현 규약은 프로세스가 끝나고 표준 출력이 닫힐 때까지 기다렸습니다
   (`Command::output`). 판정하지 못하고 멈춘 구현 하나(끝나지 않는 프로세스, 끝났지만 자손이 표준 출력을 잡고 있는 경우)가
   runner 전체를 멈췄습니다. 이제 입력마다 실행 시작부터 표준 출력이 닫히고 프로세스가 끝날 때까지 시간 제한이 있습니다.
   기본 10초이고, `--timeout <초>`(1 이상, `--implementation`과만)로 바꿉니다. 넘으면 직접 자식을 강제 종료·회수하고 결과는
   `Outcome::TimedOut { limit }`입니다. 시계로 마감 시각을 나타낼 수 없을 만큼 긴 제한(예: `--timeout`에 `u64` 최댓값)은
   제한이 없는 것과 같습니다. 마감 시각 계산이 overflow로 panic하지 않게 합니다.
2. **결과 종류.** `TimedOut`은 판정에서 항상 실패이고(`시간 제한 <ms> ms 안에 끝나지 않음`), 보고서 요약이 따로 셉니다
   (`실패(시간 제한 초과 N)`). 판정하지 못한 결과(`TimedOut`·`Failed`)의 이유 문구는 `Outcome::undecided_reason` 한 곳에서
   만들고 판정과 `--bless`가 함께 씁니다. 공식 구현은 같은 프로세스 안의 함수 호출이라 시간 제한이 없고, `--bless`는 공식
   구현만 쓰므로 이 결과가 나오지 않습니다(나오면 판정하지 못한 항목과 같이 갱신하지 않고 오류).
3. **표준 출력 상한.** 표준 출력은 64 KiB까지만 읽고, 넘으면 강제 종료하고 판정 실패(`Failed`)입니다. 규약 출력은 두
   줄이므로, 끝없이 출력하는 구현이 시간 제한 동안 runner 메모리를 키우지 않게 합니다.

- 대안: 시간 초과를 `Failed`에 넣기. 출력 형식 오류와 원인(느리거나 멈춘 구현)이 달라 제한을 늘릴지 구현을 고칠지 구분할 수
  없어 따로 둡니다. 자손까지 process group으로 종료하기(`stellar-git-porcelain`의 `cancel`과 같은 방식). 그 구현은 crate 안
  (`pub(crate)`)의 Git 명령 전용이고, 같은 종료 절차를 xtask에 다시 두지 않으려고 직접 자식만 종료합니다.
- 한계: 강제 종료 뒤 남은 자손은 스스로 끝날 때까지 남습니다. runner는 그 자손을 기다리지 않고(표준 출력 읽기 스레드만 자손이
  pipe를 닫을 때 끝남) 다음 항목으로 넘어갑니다.
- 호환성: 파일 형식·공개 API·FFI 변경 없음. 외부 구현 규약의 출력 형식은 그대로이고, 시간 제한과 출력 상한이 더해졌습니다.

## 개정(2026-11-30, parser worker 실행 파일을 앱 bundle에 넣을 때의 release_build)

1. **지금 전제.** 결정 5의 `release_build`는 앱이 Rust 코어 package 하나(`stellar-ffi`)만 빌드하고 번들 추가 실행 파일이
   없다는 전제입니다. 검사도 그 전제를 따릅니다. build phase는 그 package만 빌드해야 하고, default feature는 그 package
   manifest에서 읽고, `absent` 기능 crate 도달(결정 6)은 그 package에서 잽니다. `bundled_executables`는 꺼진 기능의
   실행 파일이 아닌지만 봅니다.
2. **결정.** ADR-0143의 parser worker 실행 파일(`stellar-parser-worker`)을 앱 bundle에 넣는 후속 작업은 inventory 형식과
   검사를 같은 변경에서 바꿉니다(ADR-0143 개정, 같은 날짜).
   - 형식: `release_build`가 여러 package를 받고, 번들 실행 파일마다 이름과 그것을 만드는 package를 적습니다. 형식이
     바뀌므로 inventory `schema_version`을 `"2"`로 올리고, 검사는 `"1"`을 받지 않습니다. 두 형식을 함께 읽는 경로는
     두지 않습니다.
   - 검사: (a) build phase의 모든 `cargo build`가 선언한 package만 빌드하고, package마다
     `-p <package> --release --target <target>` 명령이 있습니다. (b) package마다 default feature가 비어 있고 cargo
     feature를 켜지 않습니다. (c) `absent` 기능 crate 도달은 모든 package에서 0입니다. (d) 번들 실행 파일 이름은 그것을
     만드는 package의 bin target(결정 5의 Cargo target 규칙)에 있어야 합니다.
3. **한쪽만 바꾸지 않는 이유.** build phase만 바꾸면 검사가 위반으로 실패하고, inventory에 실행 파일 이름만 더하면 새
   package의 feature와 의존 도달이 검사 밖에 남아 앱이 싣는 것과 검사가 보는 것이 달라집니다.

- 호환성: 이 개정은 형식·검사를 바꾸지 않습니다. worker를 bundle에 넣기 전까지 지금 `release_build`(package 하나,
  `bundled_executables: []`)와 검사가 그대로 맞습니다.

<a id="agent-release"></a>

## 개정 · 첫 출시의 에이전트 검증

2026-12-16 [앱 내 세션·외부 MCP·스킬을 첫 출시에 포함한 결정](ADR-0005-agent-tool-layers.md#initial-release "제품 범위와 기존 권한 경계")에 따라 [기존 비노출 판정](#release-feature-inventory-xvi118 "기능별 링크 상태와 실행 파일 확인 방식")을 변경합니다. 현재 검사기는 두 기능이 꺼져 있어야 통과하므로 과거 결과로 첫 출시를 승인할 수 없습니다.

[전환 작업](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#agent-release "출시 후보 번들과 증빙의 변경 순서")에서 실제 앱의 패널과 번들된 MCP 브리지, 사용 가능한 작업 스킬을 확인합니다. 앱에 들어갈 필수 기능과 여전히 제외할 기능을 각각 검증해야 합니다. 에이전트 지원을 이유로 별도 터미널·플러그인 등의 노출을 허용하지 않습니다. 사용자 컴퓨터에 외부 스킬이 설치되어 있어야 한다는 조건도 두지 않습니다. 이 개정은 판정 기준을 정하며 검사기와 번들 전환은 아직 미완료입니다.

## 개정(2026-12-01, spec-conformance: 텍스트 원본 대상)

[ADR-0171](ADR-0171-text-source-conformance-corpus-and-spec-alignment.md)이 결정 1·2·3을 넓힙니다.

1. **runner 경계.** 결정 1의 `Implementation::run(target, input)`의 입력은 `Input`(파일 bytes 또는 디렉터리)입니다. Git 원본인
   텍스트 원본 대상 `text-source`는 `design` 폴더 하나를 입력으로 받고, runner가 corpus 디렉터리를 임시 사본으로 만들어 넘깁니다.
   외부 실행 파일 규약은 `<exe> <target> <입력 경로>` 그대로이며 `text-source`의 입력 경로는 그 폴더입니다.
2. **기대 결과 schema.** 결정 2의 schema는 manifest 형식 2(`stellar.conformance-expected-result.v2`)입니다. 디렉터리 항목의
   `sha256`은 디렉터리 digest, 새 항목 키 `generate`(디렉터리 대상만)는 저장소에 둘 수 없는 입력(sparse 0x00 파일, symlink,
   macOS 도구가 메타데이터로 다루는 `._` 이름 파일)을 임시 사본에 만드는 지시입니다. 디렉터리 항목은 `origin: generated`만
   받습니다. runner는 형식 1도 읽습니다.
3. **오류 이름.** 결정 3의 `Debug` 규칙은 `text-source`에 쓰지 않습니다. 그 대상의 이름은 열기 진단의 code와 위치
   `<code>@<경로>[:<줄>[:<열>]]`입니다.

- 호환성: 파일 대상의 경계·규약·이름은 그대로입니다. `baseline_commit`은 `58976e0`입니다.

## 개정(2026-12-01, 스트리밍 gate의 결과 schema·재생 culling·계약 시나리오)

1. **결과 schema.** 결정 10의 인터랙션 결과는 core replay와 같은 writer라 schema가 함께 바뀌었습니다. ADR-0158 결정 5에서
   `stellar.performance-result.v3`(판정 밖 단계 예산 경고 `span_warnings`), ADR-0170에서 v4(`gate.verdict`, `open_ns`, 첫 render
   graph compile 재사용)입니다. 결정 10 본문의 `stellar.performance-result.v2`는 그때의 이름입니다. 바깥 형식
   `stellar.streaming-gate-result.v1`의 key는 그대로입니다. 스트리밍 gate는 잰 시나리오만 판정하므로 `not_connected`가 나오지
   않습니다.
2. **재생 culling이 판정에 들어갑니다.** 이 gate는 replay runner(`run_replay`)를 기본 fixture(`visible-nodes` 20,000)로 돌립니다.
   ADR-0158 결정 4 뒤 runner는 frame마다 공간 인덱스로 가시 후보를 고르므로, 가시 후보 계산이 T4에 들어가 이 gate의 release gate
   판정(p50·p95·p99·통제 가능한 최댓값)과 Hover·Select의 §6.4 상한(`hover_limit_us`) 판정에도 들어갑니다. 지금 앱의 그리기
   경로는 culling을 하지 않습니다(ADR-0158 Consequences). 변경 전후 측정은 ADR-0158 개정(2026-12-01, 판정 범위와 측정 정리)에
   있습니다.
3. **기본 시나리오.** `--scenario`를 주지 않으면 core replay가 실행할 수 있는 gate 시나리오 전체이고, ADR-0170 결정 2로 §6.4
   단일 속성 변경(`property-edit`)이 더해졌습니다.
4. **fixture 오류의 종료 코드.** `--size`가 fixture 허용 범위를 벗어나면 `cargo xtask replay`와 같이 입력 오류 64이고, 명세는
   맞는데 생성이 실패하면 내부 오류 70입니다(ADR-0170 결정 5). 전에는 둘 다 70이었습니다. 측정을 시작하기 전에 끝나므로 대역을
   실행하지 않습니다.

- 호환성: 결과 JSON 안 인터랙션 결과의 schema 이름과 fixture 명세 오류의 종료 코드(70 → 64)만 바뀝니다. 결과나 종료 코드를
  읽는 도구는 저장소에 없습니다.
