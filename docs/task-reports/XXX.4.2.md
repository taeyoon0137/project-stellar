# 작업 보고서: XXX.4.2 프리뷰 입력 기록·재생

- WBS: XXX.4.2
- 작업명: 프리뷰 입력을 입력 재생 파일 형식으로 기록·재생해 같은 값 trace 재현, 기록 파일은 프로젝트 밖 사용자 위치.
- 상태: 부분 완료 (`[~]`) — 엔진 범위는 끝났습니다. 기록→재생 trace byte-identical, 프로젝트 working tree 변경 0을 headless 시험으로 확인했습니다. 셸 입력
  (view px → 이벤트 원천 node, XXX.4.1)을 기록에 잇는 일은 UI 재설계 뒤입니다.
- 결정: ADR-0141 결정 1
- 선행: XXX.4.1(셸 부분 미완), XVI.2.2

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, 로컬 검증).

## 변경 파일 목록

- `crates/prototype/src/recording.rs`(신규): `stellar-preview-replay v1` 형식, `record_view`·`record_component`,
  `replay_view`·`replay_component`, `subject_bytes`.
- `crates/prototype/src/session.rs`: `reduced_motion` 변경 로그(`motion_preference_log`).
- `crates/prototype/src/lib.rs`, `crates/prototype/tests/inventory.rs`: module 등록과 inventory 대상 추가.
- `crates/prototype/tests/preview_recording.rs`(신규).
- `crates/runtime/src/preview_recording.rs`(신규), `crates/runtime/src/lib.rs`: 사용자 위치 저장소, 위치 검사, 대상 hash.
- `tests/integration/tests/prototype_recording.rs`(신규).

## 구현 요약

- 기록은 XVI.2.1 입력 재생 파일과 같은 규칙(줄 단위, version 줄, 대상 content hash, 결정적 표기, 같은 수 표기)의 별도
  종류입니다. 대상은 컴포넌트 또는 View(+ View 변수 유효 값), 시각은 프리뷰 tick, 입력은 인스턴스 key와 원천 node입니다.
- 재생은 대상 hash(SHA-256)가 같을 때만 기록과 같은 tick 수를 돌립니다.
- 파일은 OS 사용자 데이터 영역 아래 `xyz.taeyoon.stellar/preview-recordings/`가 기본이고, 프로젝트 안(symlink 포함) 위치는
  거부합니다. prototype crate는 파일에 접근하지 않습니다(inventory).

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-prototype` | 통과(lib 14, 통합 test 12개 파일 29개, 그 가운데 `preview_recording.rs` 6개). |
| `cargo test -p stellar-runtime --lib preview_recording` | 통과(5개). |
| `cargo test -p stellar-integration-tests --test prototype_recording` | 통과(3개). |

시험:

- `prototype_recording.rs::recording_outside_the_project_replays_byte_identically`: 통합 fixture를 90 tick 돌려 기록하고 사용자
  위치에 쓴 뒤 읽어 재생하면 trace가 byte 단위로 같습니다(두 번). 프로젝트 안 위치는 거부하고, 프로젝트 폴더 bytes와
  `git status --porcelain --ignored`가 전후 같습니다.
- `prototype_recording.rs::replay_refuses_a_changed_document`: MotionSpec 하나를 지운 문서는 hash가 달라 거부합니다.
- `preview_recording.rs`(prototype): 컴포넌트 기록 왕복과 trace 일치, 환경 값 기록, 세션 중 `reduced_motion` 변경 기록,
  정규형이 아닌 수·대문자 id·모르는 줄·tick 순서 위반 거부, 인스턴스 대상 입력 왕복.
- `runtime::preview_recording::tests`: 프로젝트 밖 저장·읽기, 프로젝트 안·상대 경로·`..`·잘못된 이름 거부(폴더도 만들지
  않음), 프로젝트를 가리키는 symlink 거부, UTF-8이 아닌 파일·폴더 거부, SHA-256 값.

## 차이(작업 지시와 다른 점)

- 기록은 XVI.2.1 `stellar-replay` 파일 자체가 아니라 같은 규칙의 별도 종류입니다(ADR-0141 결정 1, Alternatives). XVI.2.1
  형식은 synthetic fixture 전용이고 xtask 안에 있어 제품 crate가 쓸 수 없습니다.

## 남은 위험 / 한계

- 셸 입력 연결과 앱 호스트(runtime → prototype edge)가 남았습니다.
- 문서를 편집한 뒤에는 이전 기록을 재생하지 않습니다(hash 불일치 거부).

## 검토 보완

- 세션 중 `reduced_motion`을 바꾸면 세션 환경 값도 바뀌어, 컴포넌트 기록의 `environment reduced_motion` 줄이 여는 순간 값이
  아니라 마지막 값으로 적혔습니다. 열 때 꺼져 있다가 중간에 켠 세션은 재생이 첫 tick부터 켜진 상태로 돌아 trace가 달랐습니다.
  세션 환경은 여는 순간 값으로 두고 지금 값은 `PreviewSession::reduced_motion`이 답하게 고쳤습니다
  (`preview_recording.rs::a_mid_session_change_does_not_rewrite_the_opening_environment`).
- 대상 hash가 문서 Context만 담아, Target Profile override가 바뀐 뒤 같은 profile id로 다시 만든 Context로도 재생을 받아들였습니다.
  `subject_bytes`가 프리뷰가 쓴 override Context를 받아 hash에 넣습니다(ADR-0141 결정 1.3,
  `prototype_recording.rs::the_override_context_is_part_of_the_subject_hash`).
