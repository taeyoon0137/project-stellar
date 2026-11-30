# 작업 보고서: XXX.6.1 프로토타입 통합 fixture

- WBS: XXX.6.1
- 작업명: motion 토글 버튼, drag sheet, Context 테마 전환 카드, 10단계 nested component 공개 포트 연결 통합 fixture.
- 상태: 부분 완료 (`[~]`) — 검증 기준(validator 0 오류, 재생 trace byte-identical)은 headless 시험으로 확인했습니다. 선행
  XXX.3.6·XXX.2.4·XXX.7.13이 `[~]`이므로 계획 1.2 규칙 4에 따라 `[x]`로 두지 않습니다. 세 선행이 `[x]`가 되면 다시 판정합니다.
- 결정: ADR-0141 결정 3·4
- 선행: XXX.3.6, XXX.2.4, XXX.7.13

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, 로컬 검증).

## 변경 파일 목록

- `tests/integration/tests/prototype_common/mod.rs`: fixture 문서와 validator 모음(XXX.4.3 commit에서 추가).
- `tests/integration/tests/prototype_fixture.rs`(신규).
- `crates/prototype/src/edit.rs`, `crates/prototype/src/context.rs`: 진단 입력 보정(별도 Fix commit).

## 구현 요약

- View 하나에 네 scene 인스턴스를 둡니다. 토글(Activate → `on`, 배경·knob MotionSpec 200ms, knob 폭은 환경 `platform`), drag
  sheet(DragY payload → `offset`, DragEndY → `dragging=false` 순간 spring 복귀), Context 카드(View root provision 두 key, `dark`에
  따라 읽는 key가 바뀌고 MotionSpec 250ms, View 변수 `alt` Variant가 provision 값을 바꿈), 10단계 chain(L10 Activate·root 배경을
  `plan_expose`로 공개 Event·Property로 내보내고 L9\~L1이 안쪽 공개 Event를 받아 다시 내보냄, L9가 L10 공개 Property override).
- validator: 컴포넌트마다 그래프 진단(expression 타입·포트 타입·상태 머신·MotionSpec), Context validator(`validate_context`와
  `OwnerContextInputs`), View Variant model 진단.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-integration-tests --test prototype_fixture` | 통과(3개). |

시험(`prototype_fixture.rs`):

- `fixture_has_no_validator_errors`: 진단 0개. Card의 requirement 하나를 빼면 진단이 나옵니다(validator가 실제로 잡음). chain
  세션이 인스턴스 10개(scene + nested 9)를 펼칩니다.
- `fixture_behaves_and_replays_byte_identically`: 160 tick 스크립트 뒤 토글 `on`·knob 24px, sheet `top` 0px 복귀, 카드 배경 =
  dark provision 값, L10 탭이 L1 `lit`을 뒤집고 배경이 바뀜. 기록 → 텍스트 → 읽기 → 재생 trace가 같고, fixture를 다시 만들어
  돌려도 같습니다.
- `drag_sheet_follows_the_pointer_then_springs_back`: drag 중 `top`이 80px을 따라가고 놓은 뒤 spring 중간 값이 0과 80 사이입니다.

## 차이(작업 지시와 다른 점)

- 없음.

## 남은 위험 / 한계

- nested 인스턴스 정의의 binding(예: L10 공개 Property로 칠한 배경)은 프리뷰가 평가하지 않습니다. 공개 Property 연결은
  validator와 Property override 값까지만 확인합니다.

## 검토 보완

- 상태를 `[x]`에서 `[~]`로 바꿨습니다. 선행 XXX.3.6·XXX.2.4·XXX.7.13이 `[~]`입니다(계획 1.2 규칙 4).
