# 작업 보고서: XXX.4.3 View presentation 단위 프리뷰

- WBS: XXX.4.3
- 작업명: 프리뷰를 View presentation 단위로 열고 View 변수 assignment와 TargetProfile 환경을 고정해 실행.
- 상태: 부분 완료 (`[~]`) — 엔진 범위의 검증 기준(같은 View의 두 presentation 프리뷰가 서로 독립된 state)은 headless 시험으로
  확인했습니다. 선행 XXX.4.1이 `[ ]`이므로 계획 1.2 규칙 4에 따라 `[x]`로 두지 않습니다. 셸 화면에 presentation 프리뷰를 그리는
  일(XXX.4.1)은 UI 재설계 뒤이고, XXX.4.1이 `[x]`가 되면 이 행을 다시 판정합니다.
- 결정: ADR-0141 결정 2
- 선행: XXX.4.1(셸 부분 미완), IX.7.9, IX.10.7

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, 로컬 검증).

## 변경 파일 목록

- `crates/prototype/src/session.rs`: `PreviewSession::open`, `SessionSubject`, `SessionOptions`, 환경 key 전부 고정, Context
  해석기 연결, nested instance 재귀 펼침, `TickInput::InstancePointer`·`InstanceEvent`, nested 상태를 담은 값 trace.
- `crates/prototype/src/presentation.rs`(신규): `PresentationPreview`, `PreviewDocument`, `FixedEnvironment`.
- `crates/prototype/src/lib.rs`, `crates/prototype/tests/inventory.rs`: module 등록과 inventory 대상 추가.
- `tests/integration/tests/prototype_common/mod.rs`(신규): 통합 fixture(XXX.6.1과 공유).
- `tests/integration/tests/prototype_presentation.rs`(신규).

## 구현 요약

- presentation 하나 = scene ComponentInstance마다 세션 하나. presentation 둘은 상태 store·motion·입력 로그·trace를 공유하지
  않습니다.
- assignment는 열 때 View 변수로 검사하고 Variant resolver로 한 번 적용합니다(provision 값 경로 → Context, 그 밖 속성
  patch → scene 값, `Delete` → 그 subtree 인스턴스 제외).
- 환경 key 11개를 열 때의 값으로 고정합니다. Target Profile 환경은 `ProfileEnvironment` 값으로 만든 환경을, Target Profile
  override를 넣은 Context는 `stellar_ops::context::resolve_context_overrides` 결과를 `FixedEnvironment`로 넘깁니다.
- 문서는 공유 참조로만 읽습니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-prototype` | 통과(lib 14, 통합 test 12개 파일 29개). |
| `cargo test -p stellar-integration-tests --test prototype_presentation` | 통과(5개). |
| `cargo clippy -p stellar-prototype -p stellar-runtime -p stellar-integration-tests --all-targets -- -D warnings` | 통과. |

시험(`prototype_presentation.rs`):

- `two_presentations_of_one_view_have_independent_state`: 같은 View를 `PresentationCanvas`에 두 번 배치(정의 공유 확인)하고
  한쪽 토글만 탭하면 그쪽만 `on = true`, 입력 로그 2/0, trace가 다릅니다. 같은 presentation의 다른 인스턴스 상태도 그대로입니다.
- `assignment_is_fixed_per_presentation`: `alt=false`는 View root provision 값, `alt=true`는 Variant 값으로 카드 배경이
  정해집니다. 없는 변수 assignment는 거부합니다.
- `target_profile_environment_is_fixed`: Apple profile 환경에서 knob 폭 28px, profile 없음에서 20px. profile override가 없을 때
  ops 경로 Context와 문서 함수 경로 결과가 같습니다. tick이 지나도 환경이 유지됩니다.
- `previewing_does_not_change_the_document`: 프리뷰 조작 뒤 프로토타입 상태 bytes와 문서 record가 같습니다.
- `unknown_view_and_hidden_instances`: 없는 View 거부, 세션이 없는 인스턴스 입력은 버리고 셉니다.

## 차이(작업 지시와 다른 점)

- 셸의 presentation 프리뷰 화면(XXX.4.1)은 2026-11-23 사용자 방향에 따라 만들지 않았습니다.

## 남은 위험 / 한계

- nested 인스턴스 정의의 binding은 평가하지 않습니다(상태만 펼침, ADR-0094 Consequences 그대로).
- Variant `Add`·`Move` 구조 patch로 생기는 인스턴스는 세션을 만들지 않습니다.
- 앱 호스트가 프리뷰를 소유하려면 runtime → prototype crate 허용 edge가 필요합니다(UI 재설계 때).

## 검토 보완

- 상태를 `[x]`에서 `[~]`로 바꿨습니다. 선행 XXX.4.1이 `[ ]`입니다(계획 1.2 규칙 4).
