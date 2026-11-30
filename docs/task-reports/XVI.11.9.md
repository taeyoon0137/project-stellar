# 작업 보고서: XVI.11.9 초기 릴리스 수용 기준 체크리스트 자동 생성

- WBS: XVI.11.9
- 작업명: 초기 릴리스 수용 기준 체크리스트를 자동 생성하고 각 항목을 테스트 artifact에 링크. 수동 확인만 있는 항목은 owner와 증거 명시
- 상태: 부분 완료 (`[~]`) — 생성기와 검증 기준(미증빙 항목 0)은 끝났습니다. 선행 XVI.11.7(G8 release report)이 `[ ]`이고 XVI.11.8이 `[~]`라 계획서 §1.2 규칙 4에 따라 `[x]`로 올리지 않습니다.
- 결정: [ADR-0144](../adr/ADR-0144-release-inventory-checklist-conformance-streaming-gate.md) 결정 7·8
- 선행: XVI.11.7, XVI.11.8

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, 로컬 검증).

## 변경 파일 목록

- `docs/release/acceptance-evidence.yaml`(신규, 원본) — §41 항목 30개의 증빙 연결(테스트 artifact, 수동 절차, 보류 결정, 구현 행, 실행 환경).
- `docs/release/initial-release-checklist.md`(신규, 생성 결과물).
- `tools/xtask/src/release_checklist.rs`(신규), `tools/xtask/src/release_checklist/tests.rs`(신규) — `cargo xtask release-checklist [--check]`.
- `tools/xtask/src/lib.rs`(module 등록 한 줄), `tools/xtask/src/commands.rs`(명령 등록).
- `docs/task-reports/XVI.11.9.md`(신규).
- `tools/xtask/src/release_checklist/test_link.rs`(신규, 시험 링크 판정), `tools/xtask/src/rust_source.rs`(xtask 공용 소스 lexer에 속성·module·함수 항목과 `cfg` 해석 추가), `tools/xtask/src/crate_graph/targets.rs`(XVI.11.8과 공용 Cargo target 규칙) — 세 번째 검토.
- `scripts/macos/{bundle_check,codesign_bundle,notarize,release_build,rust_core_phase_check,sign_release,smoke}.sh`(머리 주석에 자격 증명 선언 한 줄), `docs/release/acceptance-evidence.yaml`(`sign_release.sh`를 tests에서 뺌)·`initial-release-checklist.md`(다시 생성) — 세 번째 검토.

## 구현 요약

- **항목**: 아키텍처 §41의 소제목(플랫폼·성능·문서·저장·Git·라이브러리)과 목록 30개를 문서에서 직접 읽습니다. 증빙 연결의 `group`·`item`은 §41 문구와 글자까지 같아야 하며, §41에 없는 항목·중복 연결·연결 없는 항목은 위반입니다. §41이 바뀌면 체크리스트가 낡았다고 보고합니다.
- **증빙 종류**: 자동(테스트 artifact, `경로::함수`는 기본 시험 실행에서 실제로 도는 `#[test]` 함수, `경로`는 자격 증명 없이 도는 검사 script), 수동(owner·증거 파일·절차가 모두 있어야 함), 보류(ADR 결정 파일과 이유). 테스트 링크·수동 증거·보류 결정은 모두 저장소 root 기준 상대 경로의 파일이어야 하고(절대 경로·`..` 거부), 보류 결정은 `docs/adr/ADR-*`입니다. 링크가 하나라도 무효면 그 항목은 미증빙입니다.
- **기본 시험 실행**: 실행 환경 `DEV-MAC`·`CI-MAC`·`REF-MAC`(macOS arm64)에서 cargo feature 없이 돌린 `cargo test`입니다(`release_checklist::test_link`). xtask 공용 소스 lexer(`rust_source::scan_items`)로 Rust 항목 구조를 읽어 (a) 함수가 module 범위(함수 본문·`impl`·macro 정의·macro 호출 인자 `m!(..)`·`m![..]` 밖)에 있고 `cfg_attr`를 펼친 속성에 `#[test]`가 있고 `#[ignore]`가 없으며(`#[cfg_attr(not(feature = ..), ignore)]` 포함), (b) 함수·감싼 inline module·파일 첫머리 `#![cfg]`·그 파일을 선언한 `mod 이름;`의 `cfg`가 모두 참이고(`unix`·`target_os = "macos"`·`test`는 참, `feature = ..`·`windows`는 거짓, 그래서 `[features].default`가 있는 package의 시험은 세지 않음), (c) 파일이 Rust module 경로 규칙대로 `mod` 선언을 거쳐 lib·bin·test target 루트에 닿고 그 target에 `required-features`·`test = false`·`harness = false`가 없어야 증빙입니다. target은 XVI.11.8과 같은 crate graph manifest 해석기와 Cargo target 규칙(`crate_graph::targets`)으로 찾습니다. workspace 전체 실행에서 다른 crate의 dev 의존이 feature를 켜 주는 시험(git-porcelain `fixture_harness`)도 세지 않습니다(ADR-0144 결정 8 개정).
- **자격 증명 없는 script**: 파일 링크는 `#!`로 시작하고 머리 주석에 `# 자격 증명: 없음`을 선언한 script여야 하고, 그 script가 주석이 아닌 줄에서 파일 이름으로 부르는 `scripts/` 아래 script도 전이적으로 모두 `없음`이어야 합니다(`release_checklist::test_link::check_script_link`). 선언이 없거나 `# 자격 증명: 필요`인 script(`sign_release.sh`, `notarize.sh`)는 자동 증빙이 아니고 수동 절차에 적습니다.
- **연결 행**: 항목마다 구현 행 ID를 적고 원장에 있는지 확인합니다(없는 행은 위반). 원장 상태는 결과물에 넣지 않고 CLI가 verified가 아닌 행을 출력합니다. 원장은 통합 때마다 다시 생성되므로, 상태를 결과물에 넣으면 다른 작업의 통합만으로 체크리스트가 낡게 됩니다.
- **생성·검사**: `cargo xtask release-checklist`가 `docs/release/initial-release-checklist.md`를 쓰고, `--check`는 결과물이 최신이고 위반 0일 때만 종료 0입니다.
- **결과**: 30개 항목 중 자동 29(그중 "네이티브 설치·서명·업데이트"는 자동 + 수동: 자동은 자격 증명 없는 `bundle_check.sh`·`release_build.sh`(번들 구조·ad-hoc 서명 구조)와 `smoke.sh`(업데이트 fixture), 수동은 owner `product-owner`, 증거 `docs/task-reports/XVI.9.4.md`, Developer ID 서명·공증 절차), 보류 1(Windows 11 x64, ADR-0006), 미증빙 0.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p xtask --lib release_checklist` | 9 passed, 0 failed(세 번째 검토 뒤에도 9 passed: 이전 `#[ignore]` 시험을 기본 실행 판정 시험으로 바꿈) |
| `cargo clippy -p xtask --all-targets -- -D warnings` | 경고 0 |
| `cargo xtask release-checklist` | 항목 30개, 미증빙 0, verified가 아닌 연결 행 17개 출력, 종료 0 |
| `cargo xtask release-checklist --check` | 결과물 최신, 종료 0 |
| 최종 검증(`check-core` 등) | lane 결과 보고에 기록 |

| 검사 | 결과 |
|---|---|
| 미증빙 항목 0(검증 기준) | 통과 |
| 모든 테스트 링크가 실제 `#[test]` 함수·파일을 가리킴 | 통과(링크 67개). 세 번째 검토 뒤 함수 링크 61개 모두 기본 시험 실행 판정 통과 |
| 수동 확인 항목의 owner·증거·절차 | 통과(1개) |

## 테스트

- `repository_checklist_has_no_unproven_item_and_is_current`: 저장소 체크리스트 위반 0, 미증빙 0, 항목 30개, 결과물이 최신.
- `manual_and_deferred_items_name_owner_evidence_and_decision`: 수동 항목의 owner가 결과물에 나오고 보류 항목은 ADR을 가리킴.
- `criteria_are_read_from_section_41_in_order`, `missing_and_broken_evidence_is_unproven`(없는 함수·없는 파일·연결 없음은 미증빙, §41에 없는 항목·중복·없는 행은 위반), `manual_only_item_needs_existing_evidence`(없는 파일·저장소 밖 절대 경로·`..` 경로는 증거가 아님), `deferred_item_needs_an_adr_in_the_repository`(ADR이 아닌 문서·저장소 밖 경로는 보류 근거가 아님, 두 번째 검토에서 추가), `test_links_require_a_test_function`(시험이 아닌 함수와 저장소 밖 경로 거부), `tests_outside_the_default_run_are_not_evidence`(세 번째 검토, 이전 `ignored_tests_and_detached_attributes_are_not_evidence`를 넓힘): 임시 package에서 `#[ignore]`, `#[cfg(feature = "x")]`, `#[cfg(windows)]`, `#[cfg_attr(not(feature = "x"), ignore)]`, 여러 줄 `cfg_attr`, feature로 끈 inline module·파일(`#![cfg]`)·`mod` 선언, `#[path]` 선언, 어디서도 선언하지 않은 파일, `impl`·macro 호출 인자 안 함수, 다른 항목에 붙은 `#[test]`, 주석 처리한 `#[test]`, 해석할 수 없는 `cfg`, required-features·`harness = false` 시험 target은 거부하고, `#[cfg(unix)]`·`#[cfg(target_os = "macos")]`·`#[cfg(all(test, not(windows)))]`·`#[cfg_attr(unix, test)]`·`#[cfg_attr(feature = "x", ignore)]`, `#![cfg(unix)]` inline module, `d.rs` 아래 `d/m.rs` module, windows에서만 `path`를 바꾸는 `cfg_attr` 선언, 속성과 함수 사이 빈 줄, 통합 시험은 받음. 이전 검사에서는 거부 항목 대부분이 증빙으로 통과했습니다. `test_links_require_a_test_function`은 저장소 git-porcelain `fixture_harness`(required-features) 시험 링크와 `sign_release.sh`·`notarize.sh` 파일 링크 거부를 더 봅니다. `script_links_must_run_without_credentials`(세 번째 검토): `없음` script와 그것이 부르는 `없음` script는 받고, `필요` script, `필요` script를 직접·전이적으로 부르는 script, 선언 없는 script를 부르는 script, 선언 없음·두 번·모르는 값, 실행 script가 아닌 파일은 거부, 주석에만 나온 script 이름과 이름 일부(`resign.sh` 안 `sign.sh`)는 부르는 것으로 보지 않음, 자격 증명 script를 tests에 적은 항목은 수동 절차가 있어도 미증빙. 이전 검사에서는 파일이 있기만 하면 증빙이었습니다. `evidence_format_is_closed`.

## 성능

- 해당 없음(정적 생성, 0.2 s 이하).

## 차이(작업 지시와 다른 점)

- 체크리스트는 증빙 연결의 완전성을 판정합니다. 연결한 테스트가 기준 장비에서 통과했는지는 G8 release report(XVI.11.7, 미착수)가 판정합니다. 성능 항목 두 개는 `REF-MAC` 실행이 필요하고 연결 행 XVI.4.6·XVI.11.7이 `not_started`입니다.
- 계획서 문구의 "수동 확인만 있는 항목"은 지금 없습니다. 서명·공증처럼 자격 증명이 필요한 단계는 수동 절차에 적고, 같은 항목의 자동 증빙은 자격 증명 없이 도는 script뿐입니다.
- "네이티브 설치·서명·업데이트"는 처음 연결에 업데이트 쪽 artifact가 없었습니다(번들·서명·release 빌드 script만). 두 번째 검토에서 업데이트 채널 격리·승인 gate fixture(`--update-check`, XVI.9.5)를 실행하는 `scripts/macos/smoke.sh`를 더했습니다. 업데이트 전 열린 프로젝트 보존(XVI.9.6)은 행이 `blocked`라 fixture가 없습니다.
- §41의 "Windows 11 x64"는 ADR-0006(사용자 결정)으로 보류 항목입니다.
- 세 번째 검토에서 테스트 링크 검사가 함수 바로 위 줄의 `#[ignore]`만 걸러, `#[cfg(feature = ..)]`·`#[cfg_attr(.., ignore)]`가 붙은 시험과 required-features 시험 target 안의 시험처럼 기본 시험 실행에서 돌지 않는 시험을 자동 증빙으로 받던 것을 고쳤습니다. 속성과 함수 사이 빈 줄은 Rust에서 같은 항목이므로 이제 받습니다(이전 줄 단위 검사는 바로 위 줄만 봐서 거부했습니다). 같은 검토에서 Developer ID 서명 identity가 있어야 도는 `scripts/macos/sign_release.sh`가 "네이티브 설치·서명·업데이트"의 자동 증빙으로 세어지던 것을 고쳤습니다. script가 머리 주석에 자격 증명 필요 여부를 선언하고, 선언이 `없음`인 script만 자동 증빙입니다. `sign_release.sh`는 tests에서 빼고 수동 절차에만 둡니다.
- 세 번째 검토의 반박 검토에서 소스 항목 판정(`rust_source::scan_items`)이 중괄호 구간만 module 범위 밖으로 보아, macro 호출 인자(`skip!( #[test] fn x() {} );`·`m![..]`) 안의 `#[test]` 함수를 module 범위 시험으로 세던 것을 고쳤습니다. macro가 그 함수를 만드는지 알 수 없으므로 소괄호·대괄호 구간 안 항목도 module 범위가 아닙니다(`pub(crate)` 같은 괄호 한정어는 속성을 끊지 않음). 괄호 짝이 맞지 않으면 해석 오류입니다. 시험: `rust_source::tests::items_inside_macro_call_arguments_are_not_module_items`, `tests_outside_the_default_run_are_not_evidence`의 `in_macro_call`(고치기 전 코드에서는 둘 다 실패).
- 같은 반박 검토에서 `feature = ..`를 언제나 거짓으로 보는 판정이 package에 default feature가 있으면 틀린다는 것을 고쳤습니다. 그런 package에서 `cargo test`는 default feature를 켜므로 `#[cfg(not(feature = "x"))]` 시험은 컴파일되지 않고 `#[cfg_attr(feature = "x", ignore)]` 시험은 무시되는데, 이전 판정은 둘 다 증빙으로 받았습니다. `[features].default`가 비어 있지 않은 package의 시험은 증빙으로 세지 않습니다(지금 workspace package에는 default feature가 없음). 시험: `tests_in_packages_with_default_features_are_not_evidence`(고치기 전 코드에서는 실패).

## 남은 위험 / 한계

- 테스트 이름을 바꾸거나 지우면 체크리스트 검사가 실패합니다(의도한 동작). 다른 작업이 연결된 테스트를 바꿀 때 `acceptance-evidence.yaml`을 함께 고쳐야 합니다.
- 연결 테스트의 선택은 리뷰 판단입니다. 테스트가 항목의 전부를 검증한다는 뜻은 아니며, 항목별 대표 증빙입니다.
- 시험 링크 판정은 `#[path]` module, inline module 안의 `mod` 선언, macro가 만든 시험을 해석하지 않고 증빙으로 세지 않습니다. 링크 파일의 package가 workspace member인지는 보지 않습니다. 기본 시험 실행 환경은 macOS arm64로 고정이고, 실행 환경을 늘리면 `release_checklist::test_link::default_run_cfg`를 함께 고칩니다. script의 자격 증명 선언은 script 작성자가 적고 리뷰가 확인합니다. 검사는 선언과 `scripts/` 아래 script 호출(파일 이름)만 보고, script 안에서 직접 키체인·공증 도구를 부르는지는 판정하지 않습니다.
- verified가 아닌 연결 행 17개(XVI.9.2\~XVI.9.6, XVI.11.3\~XVI.11.7 등)가 남아 있습니다.
