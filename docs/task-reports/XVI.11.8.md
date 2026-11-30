# 작업 보고서: XVI.11.8 release feature inventory 검사

- WBS: XVI.11.8
- 작업명: release feature inventory를 검사해 내장 터미널, MCP, agent, export, plugin, codegen, 고급 Git UI가 초기 빌드에 노출되지 않음을 확인
- 상태: 부분 완료 (`[~]`) — 검사와 검증 기준(로드맵 기능 명령·메뉴·API 비활성)은 끝났습니다. 선행 XIV.13.7이 `[ ]`, XVI.8.6이 `[~]`라 계획서 §1.2 규칙 4에 따라 `[x]`로 올리지 않습니다.
- 결정: [ADR-0144](../adr/ADR-0144-release-inventory-checklist-conformance-streaming-gate.md) 결정 5·6
- 선행: XIV.13.7, XVI.8.6

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, 로컬 검증).

## 변경 파일 목록

- `docs/release/initial-release-features.yaml`(신규) — 초기 릴리스 빌드 설정(release package·profile·target·cargo feature·번들 추가 실행 파일)과 로드맵 기능 7개 inventory.
- `tools/xtask/src/release_inventory.rs`(신규), `tools/xtask/src/release_inventory/tests.rs`(신규) — `cargo xtask release-inventory`.
- `tools/xtask/src/lib.rs`(module 등록 한 줄), `tools/xtask/src/commands.rs`(명령 등록).
- `tools/xtask/Cargo.toml`·`Cargo.lock`(`stellar-git-porcelain` 의존 등록 한 줄: 고급 Git 쓰기 flag 기본값 확인).
- `tools/xtask/src/crate_graph/manifest.rs`(제한 TOML 해석기 확장: `[features].default`, target 표, `edition`·`autolib`·`autobins`·`autotests`), `tools/xtask/src/crate_graph/targets.rs`(신규, Cargo target 발견)·`targets/tests.rs`(신규), `tools/xtask/src/crate_graph.rs`(module 등록) — 세 번째 검토.
- `tools/xtask/src/rust_source.rs`(신규, xtask 공용 소스 lexer), `tools/xtask/src/lib.rs`(module 등록) — 세 번째 검토.
- `docs/task-reports/XVI.11.8.md`(신규).

## 구현 요약

- **빌드 설정**: inventory의 `release_build`가 앱이 링크하는 Rust 코어 빌드(XVI.9.1의 `cargo build -p stellar-ffi --release --locked --target aarch64-apple-darwin`)를 적습니다. 검사는 이 선언을 실제 빌드 명령과 대조합니다. Xcode project(`apps/macos/Stellar.xcodeproj/project.pbxproj`)의 `Build Rust core (cargo)` build phase 스크립트를 읽어, 모든 `cargo build`가 release package만 빌드하고 cargo feature(`-F`·`--features`·`--all-features`)를 켜지 않으며 `-p stellar-ffi --release --target aarch64-apple-darwin` 명령이 있는지 봅니다. phase를 찾지 못하면 위반입니다. 그 밖에 inventory의 cargo `--features`가 비어 있고, release package manifest의 `default` feature가 비어 있으며, 번들 추가 실행 파일에 기능 실행 파일(`stellar-mcp`, 에이전트 테스트 대역)이 없음을 봅니다. `default` feature는 crate graph 검사와 같은 제한 TOML 해석기(`crate_graph::manifest::parse_manifest`)로 읽으므로 `[ features ]`, `"default" = [..]`, `features.default = [..]`, `features = { default = [..] }`를 같은 값으로 보고, 해석할 수 없는 manifest(`default = "x"`, `[features.default]`, 같은 key 두 번)는 위반입니다.
- **기능 inventory**: 계획서가 나열한 일곱 기능(terminal, mcp, agent, export, plugin, codegen, advanced-git-ui)이 모두 있어야 하고 `exposure`는 `off`만 허용합니다. 기능마다 링크 정책을 둡니다.
  - `absent`(terminal, mcp, plugin): release package가 기능 crate(`stellar-terminal`, `stellar-mcp-core`, `stellar-mcp`, `stellar-plugin-host`)에 normal·build 의존으로 전이적으로도 도달하지 않습니다. 기존 crate graph 해석기(`crate_graph::manifest`·`reach_paths`)를 씁니다.
  - `inert`(agent, export, codegen, advanced-git-ui): crate가 링크되는 이유를 적고(runtime의 에이전트 상태 기계, ops의 headless 내보내기·코드 생성 경로, git-porcelain에 초기 기능과 고급 core API가 함께 있음), 셸 경계에 진입점이 없음을 확인합니다. 실제로 링크되지 않으면 inventory가 낡았다고 보고합니다.
- **셸 경계 API·명령·메뉴**: 앱이 코어에 닿는 길은 C ABI뿐입니다(ADR-0013). 헤더(`stellar_ffi.h`) 식별자, FFI 소스(`crates/ffi/src/**`) 식별자, 셸 공유 명령 이름(`AppCommand::ALL`의 `edit.undo` 등, 셸 메뉴 명령 ID)을 모아 기능 이름 조각(`agent`, `export`, `stash`, `sparse_checkout` 등)이 있으면 위반입니다. 주석·문자열·수 literal은 빼고(xtask 공용 소스 lexer `rust_source::tokenize`: Rust 중첩 block 주석, raw·byte·C string, 문자 literal과 lifetime 구분, 닫히지 않은 주석·문자열은 오류), 식별자를 `_`·`.`·대소문자 경계로 나눈 조각 단위로 비교합니다(`release`는 `lease`가 아님). 기능과 무관한 예외(`fetch_add`)는 inventory `surface_allow`에 이유와 함께 적고, 쓰이지 않는 예외는 낡았다고 보고합니다.
- **고급 Git 쓰기 flag**: `AdvancedFeatureFlags::default()`에서 모든 쓰기 기능이 꺼져 있고 승인된 구현 작업이 없습니다(XXVI.4.2). 시스템 Git 사용 자체는 막지 않습니다.
- **앱 번들**: `--app <Stellar.app>`이면 번들 안 파일 이름에 기능 실행 파일이 없음을 확인합니다(번들 allowlist는 XVI.9.2 `bundle_check.sh`).
- **기능 실행 파일 목록의 완전성**: 기능 crate가 만드는 실행 파일이 모두 그 기능의 `executables`에 있어야 합니다. 실행 파일은 같은 manifest 해석기가 읽은 target 표에 Cargo target 규칙(`crate_graph::targets::package_targets`: 명시 `[[bin]]`·inline `bin = [{ .. }]`, 자동 발견 `src/main.rs`·`src/bin/*.rs`·`src/bin/*/main.rs`, `autobins`, edition 2015 기본값)을 적용해 찾습니다. 빠지면 `inventory-stale`이고, 기능 crate manifest를 찾거나 읽거나 해석하지 못하면(이름 없는 `[[bin]]`, `[bin]`, 문자열이 아닌 이름) 위반(`feature-executables`)입니다. package 이름 → manifest는 crate graph 검사와 같은 manifest 해석기(`crate_graph::manifest::parse_manifest`)와 member 규칙(`member_manifests`)으로 찾습니다. release package manifest를 읽지 못하면 `default` feature 검사를 건너뛰지 않고 위반으로 둡니다. 비판적 검토에서 plugin의 `stellar-plugin-bindgen`이 목록에 빠져 있던 것을 이 검사로 찾아 더했습니다. 작업 통합 뒤(XXI.3.4가 plugin-host에 `stellar-plugin-lint` 실행 파일을 더함) 같은 검사가 inventory를 낡았다고 보고해 `stellar-plugin-lint`도 더했습니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p xtask --lib release_inventory` | 14 passed, 0 failed (세 번째 검토 뒤 `release_inventory crate_graph`: 66 passed) |
| `cargo clippy -p xtask --all-targets -- -D warnings` | 경고 0 |
| `cargo xtask release-inventory` | 기능 7개 off, absent 3개 링크 없음, inert 4개 링크(진입점 0), 셸 경계 이름 4,303개 검사, 위반 0, 종료 0. 세 번째 검토 뒤 4,082개: 공용 lexer는 수 literal 접미사(`0x7Fu8`의 `x7Fu8`)와 byte string 접두어(`b`)를 식별자로 세지 않음(빠진 이름 224개를 이전 규칙과 대조해 모두 이 두 종류로 확인) |
| 최종 검증(`check-core` 등) | lane 결과 보고에 기록 |

| 검사 | 결과 |
|---|---|
| roadmap feature command/menu/API disabled(검증 기준) | 통과: 헤더·FFI 소스·셸 공유 명령에 기능 진입점 0, 고급 Git 쓰기 flag 전부 off |
| release 빌드가 terminal·MCP·plugin crate에 도달 | 0 |
| cargo feature·번들 기능 실행 파일 | 0 |
| Xcode Rust 코어 build phase의 cargo 명령과 `release_build` 불일치 | 0 |

## 테스트

- `repository_release_build_exposes_no_roadmap_feature`: 저장소 전체 검사 위반 0, absent 기능 링크 0, inert 기능 링크 확인.
- `inventory_lists_every_required_feature_off`, `exposed_or_missing_feature_is_rejected`(on, 누락, inert 사유 없음, 없는 crate).
- `build_settings_reject_features_and_bundled_feature_executables`(cargo feature, `stellar-mcp` 번들).
- `default_feature_is_read_by_the_crate_graph_parser`(세 번째 검토): `[ features ]`·`"default"`·`'default'`·`["features"]`·표 밖 `features.default`·inline `features = { default = .. }`·주석 있는 여러 줄 배열 모두 켜진 default feature로 봄, `default = "x"`·`[features.default]`·`[[features]]`·같은 key 두 번·값 뒤 다른 내용·`default.x`는 해석 실패 위반, 빈 default와 default 없음은 통과. 이전 줄 단위 읽기에서는 앞의 다섯 형태가 통과했습니다.
- `link_policy_catches_absent_crate_reach_and_stale_inert`(runtime 경유 terminal 도달 경로 보고, dev 의존 제외, 낡은 inert 보고).
- `entry_points_on_shell_surface_are_rejected`(헤더 export 함수, FFI 소스 agent 경로, `git.stash` 명령 위반; `stellar_window_canvas_png`는 통과), `surface_allow_is_exact_name`.
- `feature_crate_binaries_must_be_listed_as_executables`(저장소 기능 crate 실행 파일 전부 적힘, `stellar-plugin-bindgen`을 빼면 위반, manifest 없음 위반), `package_manifests_use_the_crate_graph_parser`.
- `feature_executables_follow_cargo_bin_targets`(세 번째 검토): 임시 package에서 `name = '..'`(literal string), `[[ bin ]]`(머리글 공백), inline `bin = [{ .. }]`, `src/bin/*.rs`·`src/bin/*/main.rs` 자동 발견, `src/main.rs`, `autobins = false`를 bin target 규칙으로 읽고 목록에 없는 실행 파일은 `inventory-stale`, 이름 없는 `[[bin]]`·`[bin]`·숫자 이름은 `feature-executables` 위반. 이전 읽기에서는 앞의 세 형태가 각각 통과하고 자동 발견은 오류였습니다(반박 검토에서 literal string과 머리글 공백을 따로 나눈 경우로 확인).
- `crate_graph::targets` 시험(세 번째 검토): `targets_match_cargo_metadata`(같은 manifest 여섯 가지를 `cargo metadata`와 lib·bin·test target·required-features·test 값까지 비교: 머리글 공백·literal string, inline target 배열, 이름만 쓴 명시 target 경로 추론, `autobins`·`autotests`, `./` 경로로 같은 파일을 가리킨 명시 target, edition 2015, `edition.workspace = true`), `invalid_target_declarations_fail_closed`, `repository_targets_are_found`(git-porcelain `fixture_harness`의 required-features, plugin-host 실행 파일 둘).
- `build_phase_is_read_from_the_xcode_project_and_matches_release_build`: pbxproj object 정의에서만 스크립트를 읽음(목록 참조·다른 phase 무시), 저장소 phase가 `release_build`와 맞음, `--features`·`-F`·`--all-features`·다른 package·package 없는 `cargo build`는 위반, 붙여 쓴 짧은 옵션(`-Fagent`, `-rFagent`, `-pstellar-mcp`), 한 줄에 `&&`·`;`로 이은 두 번째 명령, `\`로 다음 줄에 넘긴 인자, `cargo b`·`cargo +toolchain build`·`cargo --locked build`·경로로 부른 cargo도 같은 규칙으로 봄, `command -v cargo`·문자열 속 cargo는 build 명령이 아님, target·`--release`가 다르면 `release_build` 불일치, phase 없음 위반.
- `identifier_parts_and_words`, `code_identifiers_skip_comments_and_strings`, `advanced_git_write_flags_are_off`, `app_bundle_scan_finds_feature_executables`.

## 성능

- 해당 없음(정적 검사, 0.2 s 이하).

## 차이(작업 지시와 다른 점)

- 계획서는 "초기 빌드"를 말하지만 macOS 셸 UI는 ADR-0098로 지워졌습니다. 메뉴는 셸 공유 명령 ID(`AppCommand`)로, API는 C ABI 헤더와 FFI 소스로 판정합니다. 셸을 다시 만들면 셸 메뉴 명령도 이 명령 ID를 쓰므로 같은 검사가 적용됩니다.
- 빌드 설정은 Xcode project의 Rust 코어 build phase 스크립트(실제 빌드 명령)와 Cargo manifest에서 읽고 inventory `release_build`와 대조합니다. 앱 디렉터리는 읽기만 합니다. `scripts/macos/rust_core_phase_check.sh`(XVI.9.1)는 그 phase가 Xcode 환경에서 실행되는지 보고, cargo 인자 판정은 이 검사가 합니다.
- 비판적 검토에서 처음 구현이 `release_build`를 inventory 선언으로만 확인해 실제 build phase에 `--features`나 다른 package가 들어가도 통과하던 것을 고쳤습니다. 기능 crate manifest를 `crates/`·`tools/` 줄 검색으로 찾던 별도 경로도 crate graph 해석기로 바꿨습니다. 두 번째 검토에서는 그 대조가 줄마다 첫 `cargo build`만 보고 정확한 낱말(`-F`, `-p`)만 읽어, `-Fagent`처럼 붙여 쓴 옵션, `&&`로 이은 두 번째 명령, `\`로 다음 줄에 넘긴 `--features`를 놓치던 것을 고쳤습니다(스크립트를 명령 문장으로 나눈 뒤 cargo 짧은 옵션 규칙대로 읽음). 세 번째 검토에서는 release inventory가 `default` feature와 `[[bin]]` 이름을 crate graph 해석기와 따로 줄 단위 문자열로 읽어, 유효한 TOML 형태(`name = 'stellar-mcp'`, `[[ bin ]]`·`[ features ]`, `"default" = [..]`, `features.default = [..]`)를 조용히 통과시키던 것을 고쳤습니다. 줄 단위 읽기를 지우고 crate graph 해석기를 넓혀(`[features].default`, target 표, 자동 발견 설정) 그 해석기만 씁니다.
- agent·export·codegen·고급 Git 코드는 앱에 링크됩니다. 노출하지 않는 근거는 진입점 부재이며, crate를 앱 링크에서 빼는 구조 변경은 하지 않았습니다(ADR-0144 결정 6).

## 남은 위험 / 한계

- 셸 경계 판정은 이름 조각 기반입니다. 기능을 다른 이름으로 부르는 진입점(예: 줄임말)은 `api_words`에 더해야 잡힙니다.
- `inert` 기능은 진입점이 없어도 코드가 링크되어 있어, 앱 시작 경로가 직접 그 코드를 부르면(예: runtime이 생성 시 세션 시작) 이 검사가 잡지 못합니다. 지금 runtime 소스(시험 제외)에는 구독 CLI 실행(`launch`·`preflight`)이나 IPC 대기(`listen`) 호출이 없습니다(검색으로 확인). 이 성질을 고정하는 자동 검사는 없습니다.
- 선행 XIV.13.7(고급 Git UI 전용 inventory test)은 셸 UI 재설계 뒤 작업입니다.
- Cargo target 규칙은 bench·example target을 찾지 않고(실행 파일로 번들되지 않음) edition 2015 legacy 경로(`src/<name>.rs`)는 추론하지 않고 오류로 둡니다. release package가 의존하는 crate의 `default` feature는 보지 않습니다(지금 workspace crate에 `default` feature가 없고, absent 판정은 optional 의존까지 graph에 넣어 봅니다).
