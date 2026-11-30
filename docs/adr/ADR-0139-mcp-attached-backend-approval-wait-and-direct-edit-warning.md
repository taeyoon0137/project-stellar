# ADR-0139: MCP attached backend, 승인 대기 결과, 승인 command 경로, 직접 파일 편집 경고

## Status

Accepted (2026-11-24). engine lane `mcp-attached`의 결정입니다. 계획 XIX.5.4, XIX.5.5, XIX.8.2, XIX.9.4, XIX.9.5, XIX.9.7의
엔진 부분을 정합니다.

- ADR-0005 §3(backend·결과 종류·변경 불가 경로), ADR-0085(결과 종류·종료 코드·상한), ADR-0093(lease), ADR-0100(완료·종료
  절차), ADR-0112(crate 경계·I/O 스레드), ADR-0124(frame·관찰 대기열), ADR-0132(bridge frame 연결)의 결정은 그대로이고 이
  ADR은 그 위에 남은 연결을 정합니다.
- 보호 경로(core-types, storage, ffi, schemas, 성능 예산)는 바꾸지 않습니다. 셸 FFI와 Swift UI는 범위가 아닙니다(2026-11-23
  엔진 우선 방향). 경고 상태는 엔진 상태 값으로만 내고 표시는 UI 재설계 때 합니다.

## Context

- 사용자가 승인한 에이전트 batch는 document thread `Command` lane job(`AppRuntime::apply_agent_proposal`)에서 적용되지만, 창
  session이 사용자 command를 기록하기 전에 하는 외부 library 읽기 전용 사전 검사(`ProjectWindowSession::check_libraries`,
  ADR-0127 결정 3)를 거치지 않았습니다. 같은 편집이 사용자 경로에서는 거부되고 에이전트 경로에서는 적용될 수 있었습니다.
- MCP bridge(`stellar-mcp`)의 서버 루프는 headless backend만 처리했습니다. `--attach`는 앱과 handshake만 하고 tool을
  내놓지 않았고, attached link(`AttachedLink`, ADR-0132 결정 3)는 서버 루프와 이어지지 않았습니다. backend를 고르는 규칙도
  없었습니다(명시 `--attach`·`--headless`뿐).
- 앱 쪽 앞단(`AgentFrontEnd`)은 lease 요청과 제안을 승인 대기로 두자마자 `lease-requested`·`queued`로 답했습니다. 에이전트는
  사용자 판정(승인·거부)을 알 수단이 없었고, 사용자가 응답하지 않는 요청은 세션이 끝날 때까지 남았습니다.
- ADR-0005 §3은 결과 범주가 XIX.3·XIX.4 판정을 그대로 나타내고, 응답이 없거나 세션이 끝나면 대기 요청을 거부로 닫으라고
  정합니다. 범주와 대기 상한은 XIX.9.5가 정합니다.
- 아키텍처 §31.6: agent가 MCP를 쓰지 않고 파일을 직접 고치면 일반 외부 파일 변경입니다. 이 경로는 lease·승인·출처 표시
  밖이므로 사용자가 그 사실을 알아야 합니다(XIX.8.2).

## Decision

### 1. 승인 command는 사용자 command와 같은 창 경로를 탑니다 (XIX.5.4)

- 승인한 제안의 batch 하나는 사용자 command와 같은 document thread `Command` lane job 하나입니다(기존).
- batch를 적용하기 전에 사용자 command와 같은 `ProjectWindowSession::check_libraries`로 외부 library 읽기 전용 사전 검사를
  합니다. 검사 함수는 하나이고 에이전트용 판정을 따로 두지 않습니다(가시성만 `pub(crate)`로 넓힘). 거부되면 그 batch와 남은
  부분은 적용하지 않고 제안을 버립니다(ADR-0124 결정 6의 거부 batch 규칙과 같음). 결과 범주는 `rejected`/`library-read-only`입니다.
- Binding·Layout·Scene 무효화는 따로 부르지 않습니다. 창 scene cache(`CanvasCache::current`)와 layout 변환은 작업 문서 revision을
  key로 쓰므로 batch 적용이 revision을 올리면 사용자 command와 같은 방식으로 무효화됩니다. 자동 저장도 job 뒤 상태 게시에서
  revision·dirty를 관찰합니다(`autosave::observe`). 그래서 같은 trace(자동 저장 trace, scene 재생성, revision·dirty)가 나옵니다.
- 승인 batch는 창 history에 batch마다 기록하지 않습니다. 확정은 결정 2입니다.

### 2. 임시 작업 그룹 (XIX.5.5)

- 한 lease 동안 적용한 batch는 출처 색인(`AgentChangeProvenance`)에 `InProgress`로 쌓이고, 이것이 임시 작업 그룹입니다. 정상
  `CompleteAgentEdit`는 그 batch 전체를 "에이전트 편집" history 항목 하나로 확정합니다(ADR-0100, 다시 실행하지 않음). 기존
  구현을 그대로 쓰고 검증(10 batch → 항목 1, Undo 한 번에 전부)을 더합니다.

### 3. 직접 파일 편집 경고 상태 (XIX.8.2)

- 창마다 `DirectEditWarning` 상태 값을 둡니다(창 메모리 전용, 직렬화 없음).
  - `Inactive`: 이 창에 활성 에이전트 세션이 없습니다.
  - `Unprotected { sessions }`: 활성 세션이 있습니다. terminal에서 파일을 직접 고치면 lease·승인·출처 표시 밖의 일반 외부 변경이
    된다는 상시 안내입니다.
  - `ExternalWriteSeen { writes, ended_sessions }`: 활성 세션이 있는 동안 외부 파일 변경이 일반 외부 변경 경로(창 session의
    `sync_external`·reconciliation, 문서 밖 의미 받기)로 들어왔습니다. `ended_sessions`는 그 변경이 lease와 겹쳐 끝낸 세션 수입니다.
    사용자가 확인(`UserUiAction`)할 때까지 남습니다.
- 외부 변경을 에이전트 출처로 분류하지 않습니다. 쓴 프로세스가 agent인지 알 수 없고(§31.6), 출처 색인·승인 경로에 넣지
  않습니다. 세는 곳은 관찰 대기열(`AgentWatch::note_external`)과 문서 밖 의미 비교 하나입니다.

### 4. attached backend와 backend 선택 (XIX.9.4)

- 새 실행 방식 `stellar-mcp --project <절대 경로> [--instance <id>]`는 세션 시작 때 backend를 한 번 고르고 고정합니다.
  1. registry 목록을 그대로 믿지 않고, 고른 endpoint에 지금 연결해 앱 측과 같은 기준으로 인증·handshake합니다(XIX.1.7
     `attach_with`). 성공하면 attached backend입니다.
  2. 앱 없음(실행 중 앱 없음, 지정 instance 없음, 앱이 응답 없이 닫음)과 검증 실패(인증 실패, 다른 사용자, 안전하지 않은
     registry, handshake 위반·시간 초과, 입출력 오류)는 앱에 보낸 byte 없이 headless 읽기 backend로 갑니다. headless는 앱에
     닿지 않으므로 거짓 endpoint에 아무것도 보내지 않습니다. 이유는 stderr 로그 한 줄에만 남깁니다.
  3. 앱이 여러 개인데 instance를 고르지 않았으면 고르지 않고 64 `usage`로 끝냅니다(임의 선택 금지).
  4. 앱이 시작한 bridge(결합 token 환경 변수 있음, XIX.1.8)는 시작한 창에 묶여야 하므로 headless로 바꾸지 않고 `--attach`와 같은
     실패 종료입니다.
- 명시 `--attach`와 `--headless`는 그대로입니다. `--attach`도 attached backend로 서버를 시작합니다.
- attached backend의 tool 목록은 link가 처리하는 편집 tool 세 개입니다: `document.begin_agent_edit`, `document.propose_commands`,
  `document.complete_agent_edit`(새 tool 정의, Propose 권한, attached 전용). resource와 읽기 tool은 내놓지 않습니다. 앱이 문서
  내용을 bridge로 내보내는 경로가 아직 없으므로 XIX.2.5 판정(내용은 `ApprovedScope`를 거친 headless 경로로만)이 그대로입니다.
  권한 상한(모드·첫 연결 승인)은 앱 앞단이 판정합니다.
- bridge 쪽 link는 앱 연결을 읽는 스레드 하나가 frame을 받아 넘기고(`watched`), 앱이 연결을 닫으면 지금처럼 MCP 세션을
  끝냅니다(69 `unavailable`, XIX.1.4). 응답 대기 상한은 ADR-0085 `CALL_DEADLINE`(30 s)이고, 넘으면 `timeout`이며 link는 그
  뒤로 쓰지 않습니다(늦은 응답이 다음 요청과 섞이지 않게, fail closed).
- 결합 단위는 연결 하나 = 창 하나 = 편집 세션 하나입니다(기존 `ConnectionBinding`). 결합 창 밖 창의 history·문서는 바뀌지 않습니다.

### 5. tool 결과 범주는 Stellar 판정이고, 승인 대기 요청은 대기 상한에서 거부로 닫습니다 (XIX.9.5)

- 결과 범주는 `stellar_agent_edit::verdict::Verdict` 표 하나입니다. 각 값은 XIX.3(첫 연결·권한 확인) 또는 XIX.4(lease·제안·완료)
  판정 하나이고 결과 종류(`ResultKind`, ADR-0085)와 고정 code를 갖습니다. 거부 사유 문자열은 이 표에서만 옵니다. 표는 보고서와
  golden test에 있습니다.
- 사용자 승인이 필요한 호출은 판정이 날 때까지 기다립니다(MCP 명세의 오래 걸리는 요청).
  - `document.begin_agent_edit`: lease가 `Granted`면 `ok`/`lease-granted`, 사용자가 거부하면 `rejected`/`lease-denied`.
  - `document.propose_commands`: 제안이 모두 적용되면 `ok`/`applied`, 사용자가 거부하면 `rejected`/`proposal-rejected`, 적용
    batch가 거부되면 그 판정(`out-of-lease`, `command-rejected`, `library-read-only`).
  - 기다림은 문서 상태를 바꾸지 않는 상태 조회 요청과 프로세스 안 판정 신호(조건 변수, 에이전트 상태가 바뀐 job에서만 깨움)로
    합니다. 조회 job 자체는 신호를 깨우지 않습니다.
- 앱 쪽 대기 상한 `APPROVAL_WAIT`는 25 s입니다. bridge 호출 상한 `CALL_DEADLINE`(30 s)에서 frame 왕복·document thread job
  여유 5 s를 뺐습니다. 실측(보고서)으로 frame 왕복과 상태 조회 job은 ms 단위라 여유가 충분합니다. MCP 명세(2025-11-25 Basic
  "Timeouts")는 보낸 쪽이 요청마다 시간 상한을 두라고 하므로 bridge 상한보다 앱 대기가 먼저 끝나야 응답이 버려지지 않습니다.
- 상한까지 사용자 응답이 없으면 그 대기 요청을 거부로 닫습니다(lease 요청 해제, 제안 삭제) — `rejected`/`approval-expired`.
  상한 직전에 사용자가 승인했으면 승인 판정을 돌려줍니다(닫기는 아직 대기 중인 요청에만 함). 상한은 앞단이 frame을 받은 때부터
  잽니다. 상한에서 이미 승인되어 batch를 나눠 적용하는 중인 제안은 닫지 않으므로 거부로 답하지 않고 최대 2 s(`APPLY_GRACE`, 여유
  5 s 안) 더 기다려 그 판정으로 답합니다.
- gesture 때문에 기다리던 lease 요청을 다시 시도해 겹치면 사용자 승인 때의 겹침과 같이 `lease-conflict`로 닫습니다.
- 기다리는 동안 세션이 끝나면(사용자 중지, 외부 변경 겹침, 신뢰 철회 등) `rejected`/`session-ended`이고 남은 대기 요청은 종료
  절차가 이미 모두 닫았습니다(ADR-0100).
- 클라이언트 취소(`notifications/cancelled`): bridge는 연결 하나에서 요청 하나만 처리하고(ADR-0085 `MAX_IN_FLIGHT` 1) 기다리는
  동안 stdin을 읽지 않습니다. 취소 알림은 응답 뒤에 읽히고, MCP 명세(Cancellation: 이미 끝난 요청의 취소는 무시할 수 있음)에
  따라 무시합니다. 응답은 대기 상한 안에 반드시 옵니다.

### 6. 변경 불가 대상 inventory (XIX.9.7)

- MCP tool 목록(catalog 전체와 attached 편집 tool), IPC frame 종류, 앱 I/O 요청 종류를 test가 빠짐없이 나열하고(새 종류가 생기면
  match가 깨짐), 이를 처리하는 앱 쪽 제품 코드(`agent_io`, `agent_frame`, `agent_attached`)와 bridge 제품 코드에 신뢰·권한 응답·모드·
  앱 설정·terminal profile·출처 표시·되돌리기·명령줄 설치 상태를 쓰는 호출 표지가 0인지 봅니다. 사용자 UI 전용 동작을 여는
  `UserUiAction::from_user_interface`도 0이어야 합니다. 다른 세션의 lease는 frame에 lease·세션 id가 없고 앞단이 연결의 것만
  쓰므로 이름을 댈 수 없다는 것을 실제 두 연결로 확인합니다.

## Alternatives

- **승인 batch를 `ProjectWindowSession::apply`로 기록**: 사용자 command와 코드 경로가 완전히 같아지지만 batch마다 history 항목이
  생겨 결정 2(완료 때 항목 하나)와 충돌합니다. 사전 검사 함수만 공유합니다.
- **에이전트 전용 library 검사**: 같은 판정을 두 곳에 두는 이중 경로라 탈락.
- **tool 호출은 즉시 답하고 상태 조회 tool을 따로 둠**: 에이전트가 판정을 알려면 polling tool이 필요하고 catalog가 늘어납니다.
  ADR-0005 §3이 "오래 걸리는 호출은 MCP 명세를 따름"으로 정했으므로 호출 하나가 판정을 기다리는 쪽을 골랐습니다.
- **검증 실패도 실패 종료**: 앱이 없을 때와 구분해 실패시키면 오래된 registry 항목(앱 비정상 종료) 하나 때문에 읽기 세션도
  못 엽니다. headless는 앱과 무관한 L1 읽기 능력만 내므로 fallback해도 권한이 늘지 않습니다.
- **대기 요청을 시간 경과 job으로 정리(timer thread)**: 앱 쪽 대기 주체가 앞단 하나라 그 자리에서 닫는 편이 단순하고, timer가
  필요한 다른 대기 요청(권한 확인)은 세션 종료 절차가 이미 닫습니다.

## Consequences

- 에이전트는 `begin_agent_edit`·`propose_commands` 결과로 사용자 판정을 바로 압니다. 사용자가 25 s 안에 답하지 않으면 다시
  요청해야 합니다.
- 기다리는 동안 앱 앞단은 그 연결의 다음 frame을 읽지 않습니다. bridge가 그 사이 죽으면 대기 상한 뒤 응답 쓰기가 실패해 그때
  연결 종료 절차가 돌므로, 대기 요청이 최대 25 s 더 남습니다.
- 권한 확인 요청(XIX.3.4, Apply·Git·Terminal)을 tool 호출이 기다리는 경로는 아직 없습니다(해당 tool이 attached link에 없음).
  세션 종료 때 거부로 닫는 규칙은 기존 종료 절차가 지킵니다.
- 직접 파일 편집 경고는 상태 값만 있고 표시는 UI 재설계 때 합니다.
- 앱 listener 연결 event를 `ConnectionMonitor::serve`에 잇는 앱 수명 코드와 첫 연결 승인 창 선택 화면은 UI 재설계 뒤입니다.

## Compatibility

- frame 형식(local-ipc)은 바뀌지 않습니다. `Reply.message`의 고정 문장이 판정 code로 바뀝니다(`lease-requested` → `lease-granted`
  등). bridge와 앱은 같은 저장소에서 함께 빌드되므로 버전 호환 문제는 없습니다.
- `stellar-mcp` 인자에 `--project <절대 경로> [--instance <id>]`가 더해집니다. 기존 인자는 그대로입니다.
- 공개 포맷·FFI 변화 없음.

## Performance

- 승인 batch마다 library 사전 검사가 하나 늘지만 instance command가 없으면 지문도 보지 않습니다(ADR-0127, 비용 0에 가까움).
- 판정 신호는 에이전트 상태가 바뀐 job에서만 깨우고, 대기 중 조회는 신호가 바뀔 때만 job 하나를 넣습니다.
- 경고 상태는 외부 변경 반영 때 정수 하나를 더할 뿐입니다.

## Security

- backend fallback은 headless 읽기(신뢰된 고정 프로젝트, 쓰기 tool 0)로만 가고, 검증에 실패한 endpoint에는 byte를 보내지 않습니다.
- 앱이 시작한 bridge는 fallback하지 않습니다(결합 token을 다른 경로에 쓰지 않음).
- 대기 상한과 세션 종료가 대기 요청을 닫으므로 사용자가 보지 않은 승인 요청이 남지 않습니다.
- inventory test가 MCP·IPC 경로의 변경 불가 상태 쓰기 표지 0을 지킵니다(ADR-0005 §3).

## Migration

- 없음. 새 실행 방식은 선택이며 기존 client 등록 정보(`--headless --project`)는 그대로 동작합니다.

## 개정(2026-11-30, 에이전트 lease 교차 검토)

통합 뒤 교차 검토 결과입니다. 결정 3·5 본문은 그대로 두고 이 절이 우선합니다.

1. **직접 파일 편집 경고는 writer가 외부일 때만 셉니다(결정 3 수정).** 셈의 기준은 창 session의 stale 판정과 같은 writer
   결과(ADR-0142 결정 5의 generation 사슬과 원본 digest)입니다. 같은 프로세스의 다른 앱 창이 저장한 generation과 이 창
   자신의 저장은 lease 판정을 거친 사용자 편집이므로 세지 않습니다. 이전에는 `sync_external`의 clean 경로가 writer를 보지
   않고 셌고, 문서 밖 의미 비교도 이 창·다른 앱 창의 저장으로 바뀐 asset 기록까지 셌습니다.
2. **세는 곳은 반영하는 자리 하나입니다(결정 3 수정).** `sync_external` clean 경로와 reconciliation은 판정한 writer로
   `note_external`을, 문서 밖 의미 받기(`adopt_library_change`)는 새 원본 digest의 writer로 `note_write`를 부릅니다. 문서 밖
   의미 비교(`respond_library`)는 lease 전역 resource 겹침으로 세션을 끝내는 일만 하고 세지 않습니다. 그 비교는 writer를 알
   수 없기 때문입니다. 그래서 lease가 없는 세션도 문서 밖 의미 파일만 바뀐 외부 변경을 세고, 문서 원본과 문서 밖 의미가
   함께 바뀐 외부 변경은 하나로 셉니다.
3. **직접 편집 시험의 흉내를 바꿉니다.** `stellar apply`는 ADR-0146 결정 3으로 쓰기 전에 같은 조정자에서 lease를 읽어
   거부하므로 lease 우회 흉내가 아닙니다. 시험은 텍스트 원본 파일을 직접 고쳐 쓰는 writer(편집기·Git과 같은 경로)로 흉내
   내고, 창·에이전트·CLI가 같은 잠금 디렉터리를 씁니다. 같은 시험이 `stellar apply`의 lease 거부도 확인합니다. 외부 변경
   관찰 시험(XIX.7.2)에서 lease 안 node를 바꾸거나 조정자를 읽을 수 없을 때 쓰는 외부 writer도 같은 흉내로 바꿨습니다.
4. **상태 조회는 gesture 대기 lease 요청을 다시 시도합니다(결정 5 보완).** 다른 창·다른 프로세스에서 끝난 gesture 때문에
   기다리던 요청이 대기 상한에서 닫히지 않게, 상태 조회와 상한 닫기가 조정자를 다시 봅니다(ADR-0146 개정 4). 문서는 바뀌지
   않고, 상태 조회 job은 여전히 판정 신호를 깨우지 않습니다.
