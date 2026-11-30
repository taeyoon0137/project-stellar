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

## 구현 요약

- **항목**: 아키텍처 §41의 소제목(플랫폼·성능·문서·저장·Git·라이브러리)과 목록 30개를 문서에서 직접 읽습니다. 증빙 연결의 `group`·`item`은 §41 문구와 글자까지 같아야 하며, §41에 없는 항목·중복 연결·연결 없는 항목은 위반입니다. §41이 바뀌면 체크리스트가 낡았다고 보고합니다.
- **증빙 종류**: 자동(테스트 artifact, `경로::함수`는 그 파일의 `#[test]` 함수가 있어야 하고 `#[ignore]` 시험은 증빙이 아님, `경로`는 검사 script 등 파일), 수동(owner·증거 파일·절차가 모두 있어야 함), 보류(ADR 결정 파일과 이유). 테스트 링크·수동 증거·보류 결정은 모두 저장소 root 기준 상대 경로의 파일이어야 하고(절대 경로·`..` 거부), 보류 결정은 `docs/adr/ADR-*`입니다. 링크가 하나라도 무효면 그 항목은 미증빙입니다.
- **연결 행**: 항목마다 구현 행 ID를 적고 원장에 있는지 확인합니다(없는 행은 위반). 원장 상태는 결과물에 넣지 않고 CLI가 verified가 아닌 행을 출력합니다. 원장은 통합 때마다 다시 생성되므로, 상태를 결과물에 넣으면 다른 작업의 통합만으로 체크리스트가 낡게 됩니다.
- **생성·검사**: `cargo xtask release-checklist`가 `docs/release/initial-release-checklist.md`를 쓰고, `--check`는 결과물이 최신이고 위반 0일 때만 종료 0입니다.
- **결과**: 30개 항목 중 자동 29(그중 "네이티브 설치·서명·업데이트"는 자동 + 수동: owner `product-owner`, 증거 `docs/task-reports/XVI.9.4.md`, Developer ID 서명·공증 절차), 보류 1(Windows 11 x64, ADR-0006), 미증빙 0.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p xtask --lib release_checklist` | 9 passed, 0 failed |
| `cargo clippy -p xtask --all-targets -- -D warnings` | 경고 0 |
| `cargo xtask release-checklist` | 항목 30개, 미증빙 0, verified가 아닌 연결 행 17개 출력, 종료 0 |
| `cargo xtask release-checklist --check` | 결과물 최신, 종료 0 |
| 최종 검증(`check-core` 등) | lane 결과 보고에 기록 |

| 검사 | 결과 |
|---|---|
| 미증빙 항목 0(검증 기준) | 통과 |
| 모든 테스트 링크가 실제 `#[test]` 함수·파일을 가리킴 | 통과(링크 67개) |
| 수동 확인 항목의 owner·증거·절차 | 통과(1개) |

## 테스트

- `repository_checklist_has_no_unproven_item_and_is_current`: 저장소 체크리스트 위반 0, 미증빙 0, 항목 30개, 결과물이 최신.
- `manual_and_deferred_items_name_owner_evidence_and_decision`: 수동 항목의 owner가 결과물에 나오고 보류 항목은 ADR을 가리킴.
- `criteria_are_read_from_section_41_in_order`, `missing_and_broken_evidence_is_unproven`(없는 함수·없는 파일·연결 없음은 미증빙, §41에 없는 항목·중복·없는 행은 위반), `manual_only_item_needs_existing_evidence`(없는 파일·저장소 밖 절대 경로·`..` 경로는 증거가 아님), `deferred_item_needs_an_adr_in_the_repository`(ADR이 아닌 문서·저장소 밖 경로는 보류 근거가 아님, 두 번째 검토에서 추가), `test_links_require_a_test_function`(시험이 아닌 함수와 저장소 밖 경로 거부), `ignored_tests_and_detached_attributes_are_not_evidence`(`#[ignore]` 시험과 함수에 붙지 않은 `#[test]`는 증빙이 아님, 비판적 검토에서 추가), `evidence_format_is_closed`.

## 성능

- 해당 없음(정적 생성, 0.2 s 이하).

## 차이(작업 지시와 다른 점)

- 체크리스트는 증빙 연결의 완전성을 판정합니다. 연결한 테스트가 기준 장비에서 통과했는지는 G8 release report(XVI.11.7, 미착수)가 판정합니다. 성능 항목 두 개는 `REF-MAC` 실행이 필요하고 연결 행 XVI.4.6·XVI.11.7이 `not_started`입니다.
- 계획서 문구의 "수동 확인만 있는 항목"은 지금 없습니다. 서명·공증처럼 자격 증명이 필요한 단계는 자동 script와 수동 절차를 함께 적었습니다.
- "네이티브 설치·서명·업데이트"는 처음 연결에 업데이트 쪽 artifact가 없었습니다(번들·서명·release 빌드 script만). 두 번째 검토에서 업데이트 채널 격리·승인 gate fixture(`--update-check`, XVI.9.5)를 실행하는 `scripts/macos/smoke.sh`를 더했습니다. 업데이트 전 열린 프로젝트 보존(XVI.9.6)은 행이 `blocked`라 fixture가 없습니다.
- §41의 "Windows 11 x64"는 ADR-0006(사용자 결정)으로 보류 항목입니다.

## 남은 위험 / 한계

- 테스트 이름을 바꾸거나 지우면 체크리스트 검사가 실패합니다(의도한 동작). 다른 작업이 연결된 테스트를 바꿀 때 `acceptance-evidence.yaml`을 함께 고쳐야 합니다.
- 연결 테스트의 선택은 리뷰 판단입니다. 테스트가 항목의 전부를 검증한다는 뜻은 아니며, 항목별 대표 증빙입니다.
- verified가 아닌 연결 행 17개(XVI.9.2\~XVI.9.6, XVI.11.3\~XVI.11.7 등)가 남아 있습니다.
