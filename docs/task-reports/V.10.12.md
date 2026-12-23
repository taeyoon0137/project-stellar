# [V.10.12 · Flow 한 개만 잠가 저장하고 Git에서 구분하기](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#v10-의미-단위-텍스트-원본-전환-adr-0059 "화면 없는 Flow 구현 작업표")

- WBS: V.10.12
- 상태: 부분 완료 (`[~]`) — 계획서 표기와 같습니다. 남은 범위는 아래 남은 위험에 적었습니다.
- [2A.1 · 화면 없는 Flow](../roadmap/engine.ko.md#unit-2a-1 "화면 없는 Flow 검증 조건") · [분리 기준 a4785750](https://github.com/taeyoon0137/project-stellar/commit/a4785750ad95b8876045dfe41a283437490bbe9a "develop") · `feat/screenless-flow-storage`
- [작업표](../roadmap/weights.ko.md#credit "병합한 제품 결과의 집계")에서 첫 출시 0.82%, 전체 0.74%입니다. 같은 행의 보고서는 한 번만 집계합니다.

## 필수 실행 환경

`DEV-MAC`. `STELLAR_USER_DATA_DIR=$PWD/target/investigation-user`, `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`을 사용했습니다.

## 변경 파일

`crates/ops/src/{lib,flow_source,git,candidate/session}.rs`. 계획서의 행과 생성 원장, 이 보고서를 포함합니다.

## 구현 요약

프로젝트 저장 잠금을 잡고 기존 저널을 복구한 뒤 ID와 기대 해시를 대조합니다. 프로젝트 전체 파일 크기를 확인하고 한 파일만 저널에 씁니다. 정의를 독립된 Git 선택 단위로 구분했습니다. 세 쪽 문서 병합과 충돌 파일 입력에서 이 정의를 제외했습니다.

## 실행한 명령 / 검증

| 명령 | 결과 |
| --- | --- |
| `cargo check --offline --locked -p stellar-ops` | 0. 개발용 컴파일 |
| `cargo build --offline --locked -p stellar-cli` | 0. 이 작업 트리의 CLI 생성 |
| `cargo run --quiet --locked --offline -p xtask -- generate-ledger` | 0. 1,163개 작업으로 원장 생성 |
| `git diff --check` | 0. 변경한 추적 파일의 공백 검사 |

[원본 세 개를 저장하고 다시 읽은 결과](V.10.13.md "가입과 계정 복구의 취소 경로 및 이전 해시 거부")를 공유합니다.

## 테스트

격리한 예제로 CLI를 직접 사용했습니다. 자동화 테스트와 앱 실행은 하지 않았습니다.

## 성능

성능은 측정하지 않았습니다. 빌드에서 별도 경고 수를 집계하지 않았습니다.

## 차이

작업표 한 행에 속한 제품 변경을 원본 형식, 저장 및 Git, CLI의 세 작업으로 나눴습니다. 개별 승인이나 반영 점수는 추가하지 않았습니다. 로컬 CLI 이외의 도구 권한을 변경하지 않았습니다.

## 남은 위험

Git 개별 선택, 동시 외부 저장과 중단 후 저널 복구는 실제로 대조하지 않았습니다. Flow 충돌을 의미 단위로 해결하지 않습니다.

## 분리한 작업본에서 확인한 범위

DEV-MAC · `cargo build --locked --offline -p stellar-cli` · `git diff --check`

문서와 캐시 없이 두 호출자와 공통 정의를 다시 읽었습니다. 각 복귀 위치와 미정인 만료 안내를 보존했고, 이전 해시로 덮어쓰는 요청은 거부했습니다.

## 보완

[원래 PR 9](https://github.com/taeyoon0137/project-stellar/pull/9 "화면 없는 Flow를 저장하고 다시 여는 변경") 병합 뒤 보고서의 상태 줄과 명령 표 머리글을 [보고서 양식](TEMPLATE.md "완료 보고서의 필수 항목")에 맞췄습니다. 제품 코드와 기존 확인 결과는 바꾸지 않았습니다.
