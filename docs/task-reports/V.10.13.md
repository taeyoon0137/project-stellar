# [V.10.13 · 화면 없는 Flow를 저장하고 다시 읽는 명령](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#v10-의미-단위-텍스트-원본-전환-adr-0059 "화면 없는 Flow 구현 작업표")

- WBS: V.10.13
- 상태: 부분 완료 (`[~]`) — 계획서 표기와 같습니다. 남은 범위는 아래 남은 위험에 적었습니다.
- [2A.1 · 화면 없는 Flow](../roadmap/engine.ko.md#unit-2a-1 "화면 없는 Flow 검증 조건") · [분리 기준 a4785750](https://github.com/taeyoon0137/project-stellar/commit/a4785750ad95b8876045dfe41a283437490bbe9a "develop") · `feat/screenless-flow-storage`
- [작업표](../roadmap/weights.ko.md#credit "병합한 제품 결과의 집계")에서 첫 출시 0.82%, 전체 0.74%입니다. 같은 행의 보고서는 한 번만 집계합니다.

## 필수 실행 환경

`DEV-MAC`. `STELLAR_USER_DATA_DIR=$PWD/target/investigation-user`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`을 사용했습니다.

## 변경 파일

`tools/stellar-cli/src/{lib,cli,flow_source}.rs`, [국문 안내](../guides/stellar-cli.ko.md#flow-source "호출과 미정 문구")와 [영문 안내](../guides/stellar-cli.md#flow-source "Screenless Flow source"), 로드맵의 engine·coverage 양쪽 판. 계획서의 행과 생성 원장, 이 보고서를 포함합니다.

## 구현 요약

`flow-source list`, `show`, `put`은 저장된 원본에서 동작합니다. `show`는 호출별 대상 누락과 직접 선언이 없는 결과를 구분합니다. 미정 문구는 빈 문자열이고 안내하지 않으면 키를 생략합니다.

## 실행한 명령 / 검증

| 명령 | 결과 |
| --- | --- |
| `cargo check --locked --offline -p stellar-cli` | 0. 개발용 컴파일 |
| `cargo build --offline --locked -p stellar-cli` | 0. 이 작업 트리의 CLI 생성 |
| `cargo run --quiet --locked --offline -p xtask -- generate-ledger` | 0. 1,163개 작업으로 원장 생성 |
| `git diff --check` | 0. 변경한 추적 파일의 공백 검사 |
| `stellar flow-source put <project> <file>` | 0. 본인인증·가입·계정 복구를 따로 저장했습니다. |
| `stellar flow-source list <project>` 및 `stellar flow-source show <project> <id>` | 0. 새 Git 폴더에 `stellar.yaml`과 `design/`만 복사했습니다. 정의 세 개가 보였고 캐시가 생기지 않았습니다. |
| `stellar flow-source put <project> <file> <expected-hash>` | 0. 가입의 취소 문구만 수정했습니다. 같은 이전 해시를 한 번 더 주면 75로 거부됐습니다. |

ID의 공통 부분은 `0195c530-3acd-7bc1-8414-c213f61cb`입니다.

| 호출자 → 호출 위치 → 대상의 ID 끝자리 | 취소 후 복귀 | 유지할 입력 | 만료 안내 / 재시도 |
| --- | --- | --- | --- |
| 가입 952 → 953 → 951 | `joinForm` | `alias` | 미정 / `same-call` |
| 계정 복구 954 → 955 → 951 | `lookup` | `hint` | 미정 / `same-call` |

`shasum -a 256`으로 확인한 가입 원본 해시의 첫 여덟 글자는 `900ce0a0`에서 `5942ccd6`으로 바뀌었습니다. 본인인증 `b200aa2f`와 복구 `abc1e6fd`는 유지됐습니다. 이전 해시로 쓰기를 거부한 뒤에도 세 파일은 그대로였습니다.

## 테스트

격리한 예제로 CLI를 직접 사용했습니다. 자동화 테스트와 앱 실행은 하지 않았습니다.

## 성능

성능은 측정하지 않았습니다. 빌드에서 별도 경고 수를 집계하지 않았습니다.

## 차이

작업표 한 행에 속한 제품 변경을 원본 형식, 저장 및 Git, CLI의 세 작업으로 나눴습니다. 개별 승인이나 반영 점수는 추가하지 않았습니다. 로컬 CLI 이외의 도구 권한을 변경하지 않았습니다.

## 남은 위험

앱과 MCP 및 스킬에서 같은 작업을 수행하는 경로는 아직 없습니다.

## 분리한 작업본에서 확인한 범위

DEV-MAC · `cargo build --locked --offline -p stellar-cli` · `git diff --check`

문서와 캐시 없이 두 호출자와 공통 정의를 다시 읽었습니다. 각 복귀 위치와 미정인 만료 안내를 보존했고, 이전 해시로 덮어쓰는 요청은 거부했습니다.

## 보완

[원래 PR 9](https://github.com/taeyoon0137/project-stellar/pull/9 "화면 없는 Flow를 저장하고 다시 여는 변경") 병합 뒤 `help_runs_without_app_gui_or_environment`와 `no_command_imports_generated_code_back`이 실패했습니다. [도움말 기대 파일](../../tools/stellar-cli/tests/fixtures/help.txt "CLI 도움말 전체 문구")과 명령 목록에 `flow-source`를 넣었습니다. 생성된 HTML·JavaScript·Swift 파일을 `flow-source put`에 넘겨도 프로젝트 파일이 그대로인지도 같은 테스트에서 확인합니다. 보고서의 상태 줄과 명령 표 머리글도 양식에 맞췄습니다.
