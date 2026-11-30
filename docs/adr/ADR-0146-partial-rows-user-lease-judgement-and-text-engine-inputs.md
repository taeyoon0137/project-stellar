# ADR-0146: 사용자 편집 경로의 에이전트 lease 판정을 연결하고, 문단 strut와 letter-spacing을 text 엔진 입력에 넣는다

## Status

Accepted (2026-11-24). engine lane `partial-sweep`(부분 완료 행 정리)의 결정입니다. ADR-0093 Consequences("앱 runtime의
사용자 편집 경로를 `execute_leased`로 바꾸고 창마다 조정자에서 lease 목록을 읽는 일", "`stellar apply`가 쓰기 전에 조정자의
lease 목록으로 같은 판정을 하는 일")와 IX.11.12 보고서 차이 절("runtime이 letter-spacing과 문단 strut를 엔진에 넘기는
연결")의 후속입니다. ADR-0093·ADR-0075 본문은 고치지 않습니다. 보호 경로(`crates/storage`·`crates/core-types`·`crates/ffi`·
`schemas`·`config/performance-budgets.yaml`)는 바꾸지 않습니다.

## Context

- 판정 함수(`LeaseTable::judge`)와 실행(`execute_leased`), 프로젝트 조정자(`ProjectLockCoordinator`)는 commands crate에 있고
  에이전트 편집 경로는 이미 씁니다. 그러나 앱 창의 사용자 편집(창 history 기록·preview·Undo·Redo)과 `stellar apply`는
  판정 없이 `execute_transaction`을 불렀습니다. 그래서 에이전트가 잠근 subtree를 사용자가 그대로 바꿀 수 있었습니다
  (XIX.4.3·XIX.4.5 남은 범위).
- gesture 표시(`begin_gesture`)와 대기 요청 재시도(`retry_waiting`)도 함수만 있고 앱 경로에서 부르는 곳이 없었습니다
  (XIX.4.7 남은 범위).
- 사용자 편집은 commit마다 이 프로젝트의 모든 창·프로세스의 lease를 봐야 합니다. 조정자 조회는 디렉터리 하나와 항목
  파일마다 `flock` 확인입니다(ADR-0093 Performance). lease가 없는 대부분의 프로젝트에서 글자 입력마다 이 비용을 내면 안
  됩니다.
- text 엔진은 IX.11.12에서 inline box별 half-leading, strut(`lay_out_paragraph_with_strut`), letter-spacing
  (`ShapedParagraph::with_letter_spacing`)을 갖췄지만, 증분 엔진 요청(`LayoutRequest`)에 그 입력이 없어 앱 그리기 경로가
  쓸 수 없었습니다. 앱 그리기 경로는 `letter-spacing`·`line-height`가 기본값이 아니면 Text를 그리지 않았습니다.

## Decision

1. **창 history가 사용자 편집을 판정합니다.** `History`가 lease 목록(`set_leases`)을 갖고, 기록(`record_document`,
   `record_grouped`)·preview(`update_preview`)·Undo·Redo가 모두 `execute_leased_as`로 실행합니다. 사용자 출처 transaction은
   사용자로 판정하고, Undo·Redo 재생은 기록된 항목의 출처와 관계없이 사용자로 판정합니다(지금 키를 누른 사람의 편집).
   에이전트 출처 transaction은 이 경로에서 판정하지 않습니다. 에이전트 편집은 자기 lease로 판정하는 `stellar_history::agent`
   경로가 적용합니다. preview 취소(`cancel_preview`)는 preview 자신을 되돌리는 일이라 판정하지 않습니다. 거부는
   `HistoryError::Lease`이고 문서·revision·history는 실행 전 상태입니다. commands에 판정 주체를 호출자가 정하는
   `execute_leased_as`를 더했고 `execute_leased`는 그 함수를 출처 주체로 부릅니다(판정 경로 하나).
2. **창 세션이 commit 전에 조정자를 읽습니다.** `ProjectWindowSession::refresh_leases`가 기록·Undo·Redo·속성 연속 조작
   시작 앞에서 lease 목록을 읽어 history에 넣습니다. 조정자는 창의 저장 잠금 디렉터리 아래 처음 한 번 엽니다.
   읽기는 commands의 `LeaseWatch`가 합니다. 마지막 목록이 비어 있고 조정 디렉터리 수정 시각이 그때와 같으면 디렉터리를
   다시 읽지 않습니다. 항목 생성·삭제는 모두 coordinator 잠금 안에서 하므로, 같은 잠금 안에서 읽은 수정 시각이 같으면
   항목 목록도 같습니다. 목록이 비어 있지 않으면 쥔 프로세스 종료 확인이 필요해 늘 다시 읽습니다. 조정자를 읽지
   못하면(입출력 오류, 손상 항목) 판정할 수 없으므로 편집을 거부합니다(fail closed, `WindowSessionEditError::Leases`).
   OS 사용자 데이터 위치 자체를 모르면(`HOME` 없음) 이 프로세스가 참여할 조정자가 없고 저장도 할 수 없으므로 빈 목록으로
   판정합니다.
3. **`stellar apply`도 같은 조정자와 같은 판정을 씁니다.** `stellar_ops::lock::lease_location`이 조정자 위치(`<저장 잠금
   디렉터리>/agent-leases`, 저장 잠금과 같은 identity key)를 정하고, 앱 창·에이전트 편집(`open_project_coordinator`)·
   `ops::apply`가 모두 이 함수로 엽니다. `ops::apply`는 dry-run·쓰기 모두 `execute_leased`로 적용하고, 거부는 기존
   `ApplyError::Rejected`(처음 lease 안을 바꾼 입력 위치, 사유 문장)입니다. 조정 디렉터리가 아직 없으면 lease를 잡은 쪽이
   없으므로 만들지 않고 빈 목록입니다(dry-run이 사용자 데이터 영역에 디렉터리를 만들지 않음). 조정자를 읽지 못하면
   `ApplyError::Lock`(저장 잠금과 같은 종료 코드 경로)입니다. merge driver 모드(`LockPolicy::None`)는 임시 경로만 쓰므로
   판정하지 않습니다.
4. **사용자 조작 표시.** `ProjectWindowSession::begin_gesture(id, nodes)`가 조작 대상의 subtree를 조정자에 gesture로
   표시하고, lease 안 node(또는 lease root의 조상)이면 `WindowSessionEditError::GestureBlocked`로 시작을 거부합니다.
   `end_gesture`가 표시를 풉니다. 앱 에이전트 창(`AgentWindow::end_gesture`)은 표시를 푼 뒤 그 조작 때문에 기다리던
   lease 요청을 지금 문서로 다시 시도합니다(`retry_waiting`). 셸 pointer 연결은 UI 재설계 때 이 두 함수를 부릅니다.
5. **문단 strut와 letter-spacing을 text 엔진 요청에 넣습니다.** `ParagraphInput`·`ParagraphSpec`에 문단 root inline box
   style(`strut_style`), `TextStyleSpec`에 CSS `letter_spacing`을 더했습니다. strut style은 shaping 결과의 기본 metric(빈 줄
   높이와 줄마다의 최소 inline box)을 정하고, 없거나 style 표 밖이면 이전처럼 첫 span style입니다. letter-spacing은 shaping
   결과에 `with_letter_spacing`으로 더합니다. 두 값은 shaping cache key(`style_hash`)와 검증 값에 들어가 바뀐 paragraph만 다시
   계산합니다. 둘 다 기본값이면 결과가 이전과 같습니다.
6. **앱 그리기 경로의 Text 입력.** runtime의 문서 Text 변환은 문단 root style(문단 typography를 run 없이 해석한 style)을
   strut style로 넘기고, run마다 해석한 `letter-spacing`을 style 표에 넣습니다. 엔진은 줄 높이를 문단 단위로만 받으므로
   `line-height`는 문단 값 하나입니다. 문단 `ParagraphStyle.line_height`가 `Auto`가 아니면 그 값을, `Auto`이면 문단 root
   typography의 CSS `line-height`(`normal`→`Auto`, `<number>`→배율, `<length>`→고정)를 씁니다. 두 값은 같은 CSS 의미입니다
   (document `LineHeight` 문서 주석). run typography의 `line-height`가 문단 값과 다르면 엔진이 그 의미를 표현하지 못하므로
   이전처럼 그 Text를 이 경로로 그리지 않습니다(조용히 다른 값으로 그리지 않음).

## Alternatives

- **편집마다 조정 디렉터리 전체 읽기**: 결과는 같지만 lease가 없는 프로젝트의 글자 입력마다 디렉터리 읽기와 파일 열기
  비용이 듭니다. 수정 시각 비교로 같은 정확도를 지키며 `stat` 하나로 줄였습니다.
- **조정자 변경 알림(kqueue·FSEvents)으로 목록 갱신**: 플랫폼 의존 코드가 commands crate에 들어가고, 알림 지연 동안 판정이
  낡을 수 있습니다. 수정 시각 비교는 commit 시점에 동기적으로 맞습니다.
- **Undo·Redo를 기록 출처로 판정**: 에이전트 출처 항목을 사용자가 Undo할 때 그 lease가 끝났으면 `UnknownLease`로 늘
  거부되어 Undo가 막힙니다. 키를 누른 사용자 기준이 §31.4 "잠긴 subtree는 사용자 편집을 막음"과 맞습니다.
- **조정자를 읽지 못하면 판정 없이 편집 허용**: 손상된 항목이나 권한 오류가 lease를 숨겨 사용자가 잠긴 subtree를 바꿀 수
  있습니다. ADR-0132 결정 1(fail closed)과 같은 방향으로 거부합니다.
- **문단 line-height와 run line-height를 inline box마다 따로 엔진에 넘기기**: 엔진 `line_box`가 문단 줄 높이 하나를 받는
  구조라 엔진 형식을 크게 바꿔야 합니다. run 값이 다른 Text는 그리지 않는 기존 규칙을 유지했습니다.

## Consequences

- 같은 프로젝트의 모든 창과 `stellar apply`가 에이전트 lease 안의 사용자 편집을 같은 판정으로 거부합니다. Undo·Redo도
  막히고, 거부된 항목은 stack에 남아 lease가 풀린 뒤 다시 할 수 있습니다.
- `HistoryError`에 `Lease`, `WindowSessionEditError`에 `Leases`·`GestureBlocked` 갈래가 생겼습니다. 앱 요청 실패 코드는
  기존 `HistoryUnavailable`·`UnknownView` 묶음을 씁니다.
- 셸이 gesture 시작·끝에서 `begin_gesture`·`end_gesture`를 불러야 XIX.4.7이 앱에서 동작합니다(UI 재설계 때).
- 전역 resource(token·component definition·asset) 쓰기 경로의 `check_external` 연결(XIX.4.4)은 이 결정 범위가 아닙니다.
  사용자 편집 command(`CommandKind`)에는 이 resource를 바꾸는 갈래가 없습니다.
- 앱 그리기 경로가 `letter-spacing`과 `line-height`가 있는 Text를 그립니다.
- 이 작업이 훑은 부분 완료 행과 판정은 아래와 같습니다. 이 결정 밖의 행은 시험·재측정·보고서 확인만 했습니다. 작업 정의의
  대상은 Phase I\~XVII이지만, Phase XIX의 lease 판정 행(XIX.4.3·XIX.4.5·XIX.4.7)과 XIX.6.8은 엔진만으로 끝나고 다른 작업과
  겹치지 않아 함께 처리했습니다.

| 묶음 | 행 | 이 작업의 처리 |
|---|---|---|
| 남은 범위를 끝냄(선행도 `[x]`) | XIX.4.3, XIX.4.5, IX.9.1, XII.10.6, X.10.4, X.3.6 | 구현 또는 시험·재측정 뒤 보고서 갱신 |
| 남은 범위를 끝냄(선행이 `[~]`) | XIX.4.7(XII.3.7), IX.11.12(IX.11.11·IX.11.21), IX.11.25(IX.11.6), IX.11.27(IX.11.25), XIX.6.8(XIX.5.5 사슬) | 같음. 선행이 풀리면 통합 때 `[x]` |
| 선행만 남음 | V.10.5, V.10.6, V.10.10, IX.11.6, IX.11.26, IX.11.29, IX.11.30, IX.11.31, IX.10.4, IX.10.9, IX.10.10, XI.11.3, XII.10.26, XII.10.40, XIII.8.4, XIII.8.7, XVI.1.3\~XVI.1.5, XVI.2.1, XVI.2.2, XVI.4.1\~XVI.4.5, XVI.8.1\~XVI.8.6, XVI.11.3, XVI.11.5 | 손대지 않음(통합 때 원장이 선행으로 판정) |
| 셸 UI·셸 FFI가 남음 | II.5.1, XII.3.5, XII.3.7, XII.6.3, XII.10.9\~XII.10.11, XII.10.14, XII.10.16, XII.10.17, XII.10.19\~XII.10.21, XII.10.24, XII.10.33\~XII.10.38, XII.10.41, XIII.8.3, XVI.1.1, XVI.1.2, XVI.2.6 | 사용자 방향(2026-11-23)으로 제외 |
| Windows | VIII.4.6, VIII.9.3, X.10.7, XIV.14.1, XVI.11.1 | ADR-0006으로 제외 |
| 기준 장비·GPU·배포 | V.10.7, XI.7.4, XI.8.2, XII.10.43, XVI.9.2, XVI.9.4, XVI.9.5 | REF-MAC 실측·실제 창·clean machine·서명이 남아 제외 |
| 소유 밖 경로가 필요 | IX.10.3(crate 간선·`docs/spec`), XIII.5.5(commands → assets 간선), IX.11.8(속성 모델 문서·`config/dependencies.yaml`), XVI.3.3(`benchmarks/fixtures`), XVI.2.5(`tools/xtask` 재생), IX.11.20(export → document 간선) | 제외 |
| 큰 선행 기능이 필요 | IX.11.9, IX.11.10, IX.11.11, IX.11.21(첫 제품 schema step 1→2와 Frame payload 4변 교체, FFI 영향), XII.10.12·XII.10.13·XII.10.44(IX.11.9·IX.11.10 결과), IX.9.2(drilling 값 평가기), XI.2.4(Variant 값 → payload 쓰기 함수), X.11.2(IX.9.2와 resolver adapter), IX.11.19(Apple·Android capability 항목) | 제외 |
| 다른 작업과 겹침 | XVI.11.4(Git·라이브러리 후속), XIX.5.4·XIX.5.5(MCP attached) | 제외 |

## Compatibility

- 파일 포맷·schema·FFI 변경은 없습니다. lease 항목 파일 형식은 그대로입니다.
- 공개 API 추가: `stellar_commands::lock::lease::execute_leased_as`, `stellar_commands::lock::coordinator::LeaseWatch`,
  `stellar_history::history::History::{set_leases, leases}`, `WindowHistory::set_leases`, `HistoryError::Lease`,
  `stellar_ops::lock::{lease_location, lease_coordinator, coordinator_error}`, `ProjectWindowSession::{begin_gesture,
  end_gesture, gesture_active}`, `AgentWindow::{begin_gesture, end_gesture}`, text 엔진 `ParagraphInput::strut_style`·
  `ParagraphSpec::strut_style`·`TextStyleSpec::letter_spacing`(struct literal을 쓰는 호출자는 field를 더해야 함).

## Performance

- lease가 없는 프로젝트의 사용자 편집 commit 비용은 조정 디렉터리 `stat` 하나와 빈 목록 복제입니다. lease가 있으면
  ADR-0093 Performance대로 디렉터리 읽기와 판정 비용이 더해집니다. 포인터 이동마다 기록하는 경로(캔버스 이동의 `apply_grouped`,
  속성 연속 조작의 preview 갱신)도 사건마다 같은 관찰기를 거치므로, lease가 없으면 이동마다 `stat` 하나이고 조작 도중
  잡힌 lease도 다음 사건에서 봅니다. `History`의 preview 갱신 자체는 마지막으로 넣은 목록으로 판정합니다.
- text 엔진은 strut·letter-spacing이 기본값이면 추가 비용이 없습니다(사본을 만들지 않음). letter-spacing이 있으면
  paragraph당 run glyph 수에 비례하는 사본 하나가 shaping cache에 들어갑니다.

## Security

- 잠긴 subtree의 사용자 편집 우회 경로(창 history, `stellar apply`)를 닫았습니다. 조정자를 읽지 못하면 거부합니다.
- 조정 디렉터리와 항목 파일 규칙(소유자 전용, symlink 거부)은 그대로입니다.

## Migration

- 저장 데이터 migration은 없습니다. text 엔진 struct literal 호출자는 새 field를 기본값(`None`, `LetterSpacing::Normal`)으로
  채웁니다.

## 개정(2026-11-30, 에이전트 lease 교차 검토)

통합 뒤 교차 검토가 사용자 편집·외부 쓰기 경로에서 찾은 문제를 고치며 아래를 정합니다. 위 결정 본문은 그대로 두고 이 절이
우선합니다.

1. **조정자 위치는 창 session 하나에서 정합니다(결정 2·3 보완).** 창의 에이전트 편집 상태(`WindowAgentEdit`)가 따로 갖던
   잠금 디렉터리 설정(`with_lock_dir`)을 없앴습니다. 에이전트 lease 요청은 조정자를 창 session의 저장 잠금 디렉터리
   (`ProjectWindowSession::lock_dir`)에서 엽니다. 그래서 창 판정·조작 표시·에이전트 lease가 늘 같은 위치입니다. 이전에는
   창 session만 다른 디렉터리로 열면 에이전트가 OS 기본 위치에 lease를 잡아 같은 창의 사용자 편집이 그 lease를 보지
   못했습니다. 시험은 창을 `load_with_lock_dir`로 열고, 앱 runtime이 연 창은 시험 전용 `set_lock_dir`로 같은 값을 둡니다.
2. **판정용 읽기는 조정 디렉터리를 만들지 않습니다(결정 2 수정).** 사용자 편집·preview·Undo·Redo 판정과 아래 3의 판정은
   이 프로젝트 key의 조정 디렉터리가 없으면 만들지 않고 빈 목록으로 판정합니다. 결정 3의 `stellar apply`와 같은 규칙이고,
   연 뒤 디렉터리가 지워졌을 때도 같습니다. 디렉터리가 있는데 읽지 못하면(입출력 오류, 손상 항목) 이전처럼 편집을
   거부합니다(fail closed). 위치(경로·key)는 처음 한 번 정해 두므로 디렉터리가 없는 동안 편집 비용은 `stat` 하나입니다.
   조정 디렉터리는 조작 표시(gesture)를 쓸 때와 창의 에이전트 편집 상태가 조정자를 열 때(lease 요청, 세션 종료 절차)만
   만듭니다. 표시는 다른 창·프로세스의 lease 요청이 봐야 하므로 없으면 만듭니다.
3. **UseCurrentWindow도 lease를 판정합니다(새 결정).** stale 두 선택지의 "이 창 버전으로 저장"(`resolve_stale` →
   `save_over_judged`)은 최신 디스크 문서 전체를 이 창 문서로 바꿉니다. 다른 창의 자동 저장에 lease 안 에이전트 batch가
   들어 있으면 판정 없이 그 node를 옛 값으로 되썼습니다. 이제 쓰기 전에 조정자 lease 목록(2의 규칙)을 읽고, 최신 디스크
   문서에서 이 창 문서로 가는 차이를 외부 원본 반영과 같은 `ApplyExternalSnapshot` 하나로 만들어 최신 문서 사본에 사용자
   편집으로 판정합니다(`execute_leased_as`, 판정 경로 하나). 차이가 활성 lease subtree(또는 lease root 조상의 이동)와
   겹치면 `StaleResolveError::Leased(위반)`이고 아무것도 쓰지 않습니다. 조정자를 읽지 못하면 `StaleResolveError::Leases`,
   차이를 만들거나 실행하지 못하면 `Unjudged` 위반입니다(fail closed). 이 창 자신의 에이전트 세션이 쥔 lease도 구분하지
   않습니다. 결정 1과 같이 사용자 동작은 어떤 lease 안도 바꾸지 않으므로, 그 경우 에이전트가 끝난 뒤에 고릅니다.
4. **gesture 뒤 다시 시도는 기다리는 쪽 조회가 합니다(결정 4 보완).** gesture는 프로젝트 조정자 항목이라 같은 프로젝트의
   다른 창·다른 프로세스의 lease 요청도 `WaitingForGesture`로 둡니다. 그런데 표시를 끝내는 쪽(다른 창, 다른 프로세스, 다음
   `begin_gesture`가 조용히 끝낸 표시)은 그 요청을 모르고, `AgentWindow::end_gesture`는 이 창의 요청만 다시 시도했습니다.
   그래서 25 s 상한(`APPROVAL_WAIT`)에서 `approval-expired`로 닫힐 수 있었습니다. 이제 승인 대기 상태 조회
   (`AgentWindow::poll_pending`, 앞단의 `Status` 요청)와 상한 닫기(`expire_pending`)가 gesture 대기 요청을 먼저 다시
   시도합니다(`retry_waiting_leases`). 앞단은 판정 신호 또는 1 s 재확인마다 조회하므로 조작이 끝난 뒤 1 s 안에 획득합니다.
   `AgentWindow::end_gesture`의 이 창 즉시 재시도는 그대로입니다. 다시 시도는 문서를 바꾸지 않습니다(ADR-0139 결정 5).
5. **속성 연속 조작(scrub)을 사용자 조작으로 표시합니다(결정 4 연결).** 속성 패널 scrub(`edit_selection_property`의
   연속·끝 단계)은 preview를 여는 첫 단계에서 선택 node로 `begin_gesture`를 부릅니다. 선택이 활성 lease와 겹쳐 표시를
   쓸 수 없으면(`GestureBlocked`: lease 안 node 또는 lease root의 조상) 표시 없이 진행하고, 바꿀 수 있는지는 확정 입력과
   같은 history 판정(결정 1)이 정합니다. 그래서 lease root 조상의 크기처럼 확정 입력이 바꿀 수 있는 속성은 scrub도 바꾸고,
   lease 안 node의 scrub은 확정 입력과 같은 `HistoryUnavailable`로 거부합니다. 표시가 없는 동안 겹치지 않는 다른 lease
   요청은 기다리지 않고 승인될 수 있습니다. 그 lease가 선택의 다른 node를 덮으면 다음 단계 판정이 scrub을 거부하고(확정
   입력과 같은 결과), 선택 가운데 겹치지 않는 node만 따로 표시하지는 않습니다. 조정자를 읽거나 쓰지 못하면(`Leases`)
   이전처럼 거부합니다.
   preview가 닫히면(끝, 취소, 거부된 요청, 다른 단계) `AgentWindow::end_gesture`로 표시를 풀고 이 창의 기다리던 요청을
   다시 시도하며, 다시 시도한 요청이 있으면 판정 신호를 깨웁니다. 캔버스 pointer 조작 연결은 그대로 UI 재설계 때입니다.

### 대안

- **gesture가 끝나는 모든 경로에서 프로젝트의 모든 창을 다시 시도**: 같은 프로세스의 창에만 닿고 다른 프로세스의 gesture
  끝은 볼 수 없습니다. 기다리는 쪽 조회는 끝난 곳과 관계없이 조정자를 보므로 모든 경우를 덮습니다.
- **job마다(상태 게시 앞) 대기 요청 다시 시도**: 조회보다 자주 조정 디렉터리를 읽고, 기다리는 쪽이 없을 때도 읽습니다.
- **UseCurrentWindow의 lease 겹침을 reconciliation으로 보냄**: 이 writer는 앱 창이라 병합 base·결과 규칙(ADR-0110)이 맞지
  않습니다. lease 안 변경은 에이전트가 끝난 뒤 같은 선택이나 UseLatestDisk로 정보를 잃지 않고 받을 수 있어 거부가 단순합니다.
- **판정용 읽기도 디렉터리를 만듦(이전)**: 에이전트를 쓰지 않아도 모든 사용자 편집이 사용자 데이터 영역에 디렉터리를 만들고,
  그 생성이 실패하면 편집을 거부했습니다. 디렉터리가 없으면 lease를 잡은 쪽이 없으므로 빈 목록이 같은 판정입니다.

### 결과

- 같은 창의 사용자 편집과 에이전트 lease가 시험·제품 모두 같은 조정자를 봅니다.
- 이 창 버전으로 저장이 다른 창의 lease 안 에이전트 변경을 덮지 않습니다.
- 다른 창·프로세스에서 끝난 gesture 때문에 기다리던 lease 요청이 상한 전에 승인됩니다.
- 에이전트를 쓰지 않는 프로젝트의 사용자 편집은 lease 조정 디렉터리를 만들지 않습니다. 속성 scrub은 조작 표시를 위해
  만듭니다(`docs/release/initial-release-features.yaml` agent 항목 reason).

### 호환·성능

- 파일 포맷·schema·FFI 변화는 없습니다. 공개 API: `WindowAgentEdit::with_lock_dir` 삭제(시험만 사용), `StaleResolveError`에
  `Leased`·`Leases` 갈래, `AgentWindow::poll_pending` 추가.
- lease가 없는 프로젝트의 편집 비용은 조정 디렉터리 `stat` 하나로 같습니다. 상태 조회는 gesture 대기 요청이 있을 때만
  조정자를 읽습니다. UseCurrentWindow 판정은 이 문서에 lease가 있을 때만 최신 문서 사본을 만들어 판정합니다.
