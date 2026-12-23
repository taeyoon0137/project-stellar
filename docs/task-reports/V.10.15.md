# [V.10.15 · Flow 버전 호환성](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#v10-의미-단위-텍스트-원본-전환-adr-0059 "기존 프로젝트와 필수 정보 보호")

- WBS: V.10.15
- 상태: 부분 완료 (`[~]`) — 계획서 표기와 같습니다. 남은 범위는 아래 남은 위험에 적었습니다.
- [2A.3 · 버전 호환성](../roadmap/engine.ko.md#unit-2a-3 "버전 호환성 검증 조건") · [분리 기준 55963cc0](https://github.com/taeyoon0137/project-stellar/commit/55963cc006b8ae41de95e1cb7a72e1c541bf4b80 "develop") · `fix/guard-source-versions`
- [작업표](../roadmap/weights.ko.md#credit "병합한 제품 결과의 집계")에서 첫 출시 0.82%, 전체 0.74%입니다. 같은 행의 보고서는 한 번만 집계합니다.

## 변경 파일

- [판독기](../../crates/project/src/document_io/flow_source.rs "내용보다 먼저 버전 판정")는 이후 버전에서 본문 필드가 달라져도 버전 정보를 먼저 알립니다.
- [문서 저장](../../crates/project/src/document_io/session.rs "Flow 쓰기와 삭제 차단")은 잘못된 저장 목록에 Flow 경로가 들어가도 저널을 쓰기 전에 거부합니다. [구형 배치 이동](../../crates/project/src/cache.rs "기존 원본 및 저장 위치 확인")과 [형식 변환](../../crates/project/src/cache_convert.rs "변환 표식을 만들기 전 확인")은 필요한 정의를 읽을 수 있어야 합니다. 문서만 저장할 때 Flow 전체를 다시 해석하지 않습니다.
- [기존 호환성 기준](../spec/stellar-format-compatibility.md "구형 형식 판정")에 이어 [국문 호환성 표](../guides/stellar-cli.ko.md#flow-source "저장·조회·변환 조건")와 [영문 표](../guides/stellar-cli.md#flow-source "Flow source compatibility"), 양쪽 engine·coverage, 계획서와 원장에 범위를 기록했습니다.

## 필수 실행 환경

`DEV-MAC`에서 이 작업 트리 안의 임시 Git 폴더와 `STELLAR_USER_DATA_DIR=$PWD/target/investigation-user`를 사용했습니다.

## 실행한 명령 / 검증

| 명령 | 결과 |
| --- | --- |
| `cargo check --offline --locked -p stellar-cli`, `cargo build --offline --locked -p stellar-cli` | 0. 개발용 CLI 빌드 |
| Flow가 없는 프로젝트에서 `stellar flow-source list` | 0. 빈 목록. 루트에 기존 `.git`과 `stellar.yaml`만 남았습니다. |
| 필드 구성이 다른 버전 2에 `flow-source list`와 `flow-source put` | 69. 현재 해시를 제출해도 파일명과 미지원 버전이 표시됐습니다. 기존 SHA-256은 앞 여덟 자리가 `b00b98b3`이며 전체 해시가 유지됐습니다. |
| 버전 1에 모르는 필드를 넣고 `flow-source put` | 69. 키 이름과 경로가 보이고 `8421743e`로 시작하는 원본 해시가 그대로였습니다. |
| 버전 2 정의와 구형 위치에 둔 예시 포인터에 `stellar cache migrate --convert` | 1. 버전을 지원하지 않는다는 이유로 중단했습니다. `shasum -a 256`에서 포인터와 원본 모두 변경이 없었고 변환 표식도 없었습니다. |
| `rustfmt --check`, `git diff --check` | 0. 대상 파일 서식과 공백 확인 |

## 차이

자동화 테스트 없이 CLI로만 확인하고 병합했습니다.

## 남은 위험

구형 프로젝트 변환은 아래의 문서 한 개짜리 사본에 한정합니다. CLI 작업만 확인했으며 앱과 MCP·스킬의 권한은 바꾸지 않았습니다. 자동화 테스트, 성능 측정과 앱 실행은 하지 않았습니다.

## 분리한 작업본에서 확인한 범위

DEV-MAC · `cargo build --locked --offline -p stellar-cli` · `git diff --check`

구형 저장 사본에서 `stellar cache migrate --convert`로 문서 한 개를 변환하고 `stellar flow-source list`로 다시 읽었습니다. Flow는 0개였습니다. 프로젝트와 Flow 각각 버전 2에서 변환 전후의 파일별 SHA-256이 같았습니다. 지원하지 않는 프로젝트와 Flow 버전은 원본을 덮어쓰지 않고 거부했습니다.

## 보완

[원래 PR 11](https://github.com/taeyoon0137/project-stellar/pull/11 "지원하지 않는 원본 버전 보호") 병합 뒤 저장과 변환을 다루는 기존 테스트 일곱 개가 실패했습니다. `stellar.yaml`의 지원 버전은 처음부터 1인데 테스트 자료는 4를 쓰거나 이 파일 없이 저장했습니다. 거부는 이 작업이 의도한 동작이므로 제품 코드는 그대로 두고 저장하는 프로젝트의 테스트 자료만 지원 버전에 맞췄습니다. 읽기만 하는 라이브러리 자료는 버전 값이 그대로 전달되는지 확인하므로 유지했습니다. 보고서에는 상태 줄과 차이 절을 넣고 명령 표 머리글을 양식에 맞췄습니다.
