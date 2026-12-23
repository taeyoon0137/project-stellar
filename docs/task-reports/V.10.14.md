# [V.10.14 · 이동한 Flow 참조 유지](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#v10-의미-단위-텍스트-원본-전환-adr-0059 "호출 대상과 실제 파일 위치")

- WBS: V.10.14
- 상태: 부분 완료 (`[~]`) — 계획서 표기와 같습니다. 남은 범위는 아래 남은 위험에 적었습니다.
- [2A.2 · 참조 유지](../roadmap/engine.ko.md#unit-2a-2 "참조 유지 검증 조건") · [분리 기준 8c9c26a3](https://github.com/taeyoon0137/project-stellar/commit/8c9c26a3ba8b52ca68751be17f96eaa7fd7152b9 "develop") · `feat/stable-flow-references`
- [작업표](../roadmap/weights.ko.md#credit "병합한 제품 결과의 집계")에서 첫 출시 0.82%, 전체 0.74%입니다. 같은 행의 보고서는 한 번만 집계합니다.

## 필수 실행 환경

`DEV-MAC`에서 사용자 데이터는 이 트리의 `target/investigation-user`로 한정했습니다.

## 변경 파일

[원본 판독기](../../crates/project/src/document_io/flow_source.rs "폴더별 경로와 호출 ID 해석"), [CLI 응답](../../tools/stellar-cli/src/flow_source.rs "직접 대상과 진단 필드"), [기술 결정](../adr/ADR-0183-flow-references.md "경로와 ID"), 기술 기준과 CLI 안내 양쪽 판, engine·coverage 양쪽 판, 계획서와 생성 원장, 이 보고서입니다.

## 실행한 명령 / 검증

| 명령 | 결과 |
| --- | --- |
| `cargo check --locked --offline -p stellar-cli`, `cargo build --locked --offline -p stellar-cli` | 0. 개발용 CLI를 만들었습니다. |
| `stellar flow-source put` | 0. 공용 인증을 `design/flows/account/shared/auth.stellar.yaml`로 옮긴 뒤 이름을 공통 인증으로 바꿨습니다. 같은 파일에 기록됐습니다. |
| `stellar flow-source show` | 0. 가입과 계정 복구에서 직접 대상을 읽었습니다. 이름·경로·해시 앞 여덟 자리 `d9e37885`가 같았습니다. |
| `stellar flow-source put` 및 `show` | 0. 가입의 대상만 없는 ID로 바꾸자 해당 호출의 `calls[0].target`에만 `missing-target`이 남았습니다. 계정 복구의 진단은 비어 있고 해시는 `abc1e6fd`로 시작하는 기존 값과 같았습니다. |
| `rustfmt --check`, `git diff --check` | 0. 변경한 Rust 파일과 추적 파일 공백을 확인했습니다. |

## 테스트와 성능

독립된 임시 Git 폴더에서 화면이나 캐시 없이 CLI를 사용했습니다. 저널 폴더가 만들어졌고 문서 캐시는 없었습니다. 앱, 자동화 테스트, 성능 측정은 실행하지 않았습니다.

## 차이

자동화 테스트 없이 CLI로만 확인하고 병합했습니다.

## 남은 위험

선행 작업이 병합되면 기준을 다시 비교합니다. 동시 이동, 유니코드 정규화와 대소문자 충돌은 실환경에서 확인하지 않았습니다. 이 경로는 CLI용이며 앱·MCP·스킬에 권한을 추가하지 않았습니다.

## 분리한 작업본에서 확인한 범위

DEV-MAC · `cargo build --locked --offline -p stellar-cli` · `git diff --check`

공통 정의를 옮기고 이름을 바꿔도 두 호출자가 같은 정의를 찾았습니다. 대상 하나를 끊자 해당 호출에만 진단이 나왔습니다.

## 보완

[원래 PR 10](https://github.com/taeyoon0137/project-stellar/pull/10 "이동하거나 이름을 바꾼 Flow의 참조 유지") 병합 뒤 보고서의 상태 줄, 차이 절, 명령 표 머리글을 [보고서 양식](TEMPLATE.md "완료 보고서의 필수 항목")에 맞췄습니다. 제품 코드와 기존 확인 결과는 바꾸지 않았습니다.
