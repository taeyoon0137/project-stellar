# ADR-0144: 초기 릴리스 기능 inventory·수용 기준 체크리스트·파일 형식 conformance runner·스트리밍 부하 게이트

## Status

Accepted (2026-11-24). engine lane `release-inventory`의 결정입니다. 계획서 XVI.11.8, XVI.11.9, XXVIII.2.2, XXIX.6.7의
엔진 부분을 다룹니다. 보호 경로(`crates/core-types`·`crates/storage`·`crates/ffi`·`schemas`·`config/performance-budgets.yaml`)는
바꾸지 않습니다. 기존 ADR 본문은 고치지 않습니다.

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
    (`stellar.performance-result.v2`, 환경·fixture hash·profile 포함, 같은 writer)로 담고, UI poll·원문 버퍼·수신 값과 게이트
    위반을 따로 담습니다. release 근거는 기준 장비(`REF-MAC`) release build 결과뿐이고, 다른 환경의 결과는 관찰입니다.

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
- 측정 관찰(DEV-MAC release build, 작업 보고서 XXIX.6.7, 수신 정지를 reader 쪽에서 재도록 고친 뒤): 다른 작업이 함께 도는 부하
  (load average 약 33\~49) 아래에서 측정 20개 모두 UI poll 단일 점유가 2 ms를 넘었습니다(6.9 ms\~1.17 s). 인터랙션은
  variant-change만 gate를 넘었고, 부하 없는 core replay 기준선도 넘으므로(p50 25.9 ms) 스트리밍과 무관합니다. 원문 버퍼 상한은
  모든 poll에서 지켰고 무수신 구간은 최대 80 ms로 100 ms를 넘지 않았습니다. 판정 (c)는 원문 버퍼가 스스로 보고하는 길이만 봅니다.
  `RawBuffer::push`가 같은 lock 안에서 매번 상한으로 자르므로 이 값은 구조상 상한을 넘을 수 없고, 프로세스 메모리(채팅 목록, 디코더
  버퍼, 원문 보기 표시 텍스트 복사)는 재지 않습니다. 검증 기준의 메모리 상한 유지를 재려면 측정 방법과 예산 key가 따로 필요합니다. 시스템 부하와 코드 원인을 분리하지 않았으므로 판정
  근거가 아닙니다. 코드에서 확인한 사실: 원문 보기 표시 텍스트 준비(`SessionOutput::raw_display_text`)는 수신 처리(원문 push +
  디코드)와 같은 `SessionOutput` lock 안에서 하므로 그동안 수신과 UI poll이 기다립니다(`raw` 모드 무수신 최대 21\~80 ms). UI poll이
  오래 걸린 시간 대부분은 lock 보유가 아니라 lock 획득 대기 또는 스케줄링 지연입니다(원문 보기를 열지 않은 `chat` 모드에서도 최대
  563 ms, 그동안 무수신 11 ms 이하). lock 밖 준비, UI가 lock을 기다리지 않는 증분 전달 같은 수정은 agent-host 작업 몫입니다.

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
