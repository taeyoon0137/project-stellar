# ADR-0141: 프로토타입 프리뷰를 presentation 단위로 열고, 입력을 프로젝트 밖에 기록·재생하고, 인터랙션 예산을 잰다

## Status

Accepted (2026-11-24). engine lane `preview-core`의 결정입니다. 대상 행은 XXX.4.2, XXX.4.3, XXX.6.1, XXX.6.2의 엔진
부분입니다. ADR-0094 결정 6(프리뷰 평가)과 ADR-0099·ADR-0114(Component Context), ADR-0126(View 변수), IX.10.7(Target
Profile override)을 잇습니다. ADR-0094 본문은 고치지 않습니다. 보호 경로(`crates/core-types`·`crates/storage`·
`crates/ffi`·`schemas`·`config/performance-budgets.yaml`)는 바꾸지 않습니다. 셸 UI·FFI는 범위 밖입니다(2026-11-23 사용자
방향: 엔진·기능 먼저).

## Context

- ADR-0094의 `PreviewSession`은 컴포넌트 정의 하나를 Property default로 열고, 환경은 `reduced_motion` 하나만 binding
  source로 넣었습니다. Context(ADR-0099)를 읽는 binding은 프리뷰에서 해석되지 않았고, nested instance는 호출자가 직접
  더해야 했습니다.
- XXX.4.3은 프리뷰를 View presentation(IX.7.9 `ViewPresentation`: 정의를 공유하는 캔버스 배치) 단위로 열고 View 변수
  assignment와 Target Profile 환경을 고정하라고 합니다. Target Profile override와 View Variant override의 우선순위는
  `stellar_target_profile::overrides::resolve_for_profile`(IX.10.7)이 정하고, provision 값에 넣는 일은
  `stellar_ops::context::resolve_context_overrides`(ADR-0099 결정 9)가 합니다. `stellar-prototype`은 crate graph상
  target-profile·ops에 의존할 수 없습니다.
- XXX.4.2는 프리뷰 입력을 입력 재생 파일 형식(XVI.2.1)으로 기록·재생하고, 기록 파일은 프로젝트 밖 사용자 위치에만 두라고
  합니다. XVI.2.1 형식(`stellar-replay v2`, `tools/xtask/src/replay/file.rs`)은 성능 게이트용이라 synthetic fixture 명세와
  view px `InputEvent`·ManualClock ns를 담고, xtask 안에 있어 제품 crate가 쓸 수 없습니다. 프리뷰 입력은 사용자 문서의
  컴포넌트 인스턴스와 이벤트 원천 node를 가리키고 tick 단위입니다.
- `stellar-prototype`은 파일·시각·네트워크에 접근하지 않습니다(XXX.6.3 inventory). 기록 파일 쓰기는 다른 crate가 해야
  합니다. `stellar-runtime`은 crate graph상 `stellar-prototype`에 의존할 수 없습니다(허용 표 `tools/xtask/src/crate_graph.rs`).
- 그래프 진단(`graph_diagnostics`)의 참조 타입(`OwnerTypes`)이 환경 입력과 Context 읽기를 몰라, 환경·Context를 읽는 컴포넌트
  binding이 `expression-type` 오류로 나왔습니다. Context validator(`validate_context`)도 컴포넌트 binding의 상태·Property
  참조 타입을 물을 입력이 제품 경로에 없었습니다(`NoInputs`만 있음). XXX.6.1의 "validator 0 오류"를 판정할 수 없었습니다.
- XXX.6.2는 활성 motion 수 기준을 착수 시 측정으로 정하고, 예산 파일을 바꾸려면 ADR이 필요하다고 합니다.

## Decision

### 1. 입력 기록 형식과 위치 (XXX.4.2)

1. **형식 `stellar-preview-replay v1`.** XVI.2.1 입력 재생 파일과 같은 규칙을 따르는 별도 종류입니다: UTF-8 줄 단위,
   첫 줄 version, 빈 줄·`#` 주석 무시, 대상 content hash로 다른 문서 재생 거부, 같은 값은 같은 텍스트(다시 쓴 의미 줄이
   입력과 다르면 거부), 포인터 이름(`down`·`move`·`up`)과 수 표기(f32 왕복 최단 10진, `-0`은 `0`, 문서 CSS 수 formatter
   `css::value::format_number`). XVI.2.1 파일과 달리 대상은 synthetic fixture가 아니라 `subject component <id>` 또는
   `subject view <id>`(+ View 변수별 유효 값 `assign`)이고, 시각은 ns가 아니라 프리뷰 tick(120 tick/s, ADR-0094 결정 6.1)이며,
   입력은 이벤트 원천 node와 인스턴스 key(scene 인스턴스부터 `/`로 이은 chain)를 가리킵니다. 셸이 view px 입력을 원천 node로
   바꾸는 일(XXX.4.1)은 UI 재설계 때 합니다.
2. 줄: `profile <id>`(있을 때), `environment <key 이름> <TypedValue hex>`(명시 값, key 번호 순), `max-dispatch-depth`,
   `subject-hash <SHA-256 hex>`, `ticks <n>`, `input <tick> <인스턴스> pointer|event|nested-action …`, 그 뒤
   `reduced-motion <tick> <인스턴스> on|off`(세션 중 변경, tick `t`를 처리한 뒤 적용). 형식은
   `crates/prototype/src/recording.rs` module 문서가 정합니다.
3. **대상 hash.** `recording::subject_bytes`(library, binding id 순, MotionSpec, 토큰 scope·id 순, View 대상이면 View subtree
   node record·Context·View 변수 model)의 SHA-256입니다. 계산은 저장소 content hash와 같은 함수
   (`stellar_storage::hash::ContentHash`)를 쓰는 `stellar_runtime::preview_recording::subject_hash`가 합니다. Target
   Profile override Context를 넘긴 프리뷰는 문서 Context 대신 그 set을 hash에 넣습니다(`subject_bytes`의 `context` 인자).
   profile id만 기록하므로, profile override가 바뀐 뒤 같은 id로 다시 만든 Context로 재생하면 trace가 달라질 수 있기
   때문입니다. 이때 hash가 달라 재생을 거부합니다.
4. **재생.** `replay_view`·`replay_component`는 hash가 같을 때만 기록과 같은 tick 수를 돌립니다. 평가가 tick의 순수
   함수이므로(ADR-0094 결정 6) 값 trace가 byte 단위로 같습니다. Target Profile override를 넣은 Context는 재생하는 쪽이
   기록의 `profile`로 다시 만들어 넘깁니다.
5. **위치(`stellar_runtime::preview_recording`).** 기본 위치는 OS 사용자 데이터 영역(`os_user_data_base`) 아래
   `xyz.taeyoon.stellar/preview-recordings/<이름>.stellar-preview-replay`입니다. 사용자가 고른 위치도 받지만 `..` 없는 절대
   경로여야 하고, 이미 있는 가장 가까운 조상을 실제 경로로 풀어(symlink 해석) 프로젝트 root 안이면 거부합니다. 이미 있는
   대상 파일은 그 실제 경로로 다시 검사합니다. 기본 폴더는 위치 검사 뒤에만 만듭니다(프로젝트 안에 폴더를 만들지 않음).
   쓰기는 `write_file_atomic`, 읽기는 일반 파일·64 MiB 이하·UTF-8만 받습니다. 저장·읽기는 명시 동작에서만 부릅니다(§6.4:
   저장은 인터랙션 동기 경로 금지).
6. `stellar-prototype`은 계속 파일·시각에 접근하지 않습니다(`presentation.rs`·`recording.rs`도 inventory 대상·평가 경로).
   runtime은 기록 텍스트를 만들거나 해석하지 않습니다. 둘을 잇는 앱 호스트(프리뷰 세션 소유)는 UI 재설계 때 runtime →
   prototype 허용 edge와 함께 만듭니다.

### 2. 세션 열기와 presentation 프리뷰 (XXX.4.3)

1. **`PreviewSession::open(…, SessionSubject, SessionOptions)`.** 대상은 컴포넌트·루트 인스턴스 key·유효 Property 값
   (`SessionSubject::component`는 default, `scene_instance`는 payload override)입니다. `PreviewSession::new`는 그 간단형이며
   동작이 같습니다.
2. **환경 고정.** 등록된 환경 key 11개 전부를 세션을 여는 순간의 `EvaluationEnvironment` 값(명시 값 또는 VIII.7.2 기본값)으로
   binding source에 넣습니다. 세션 중 바꿀 수 있는 key는 `reduced_motion`(XXX.3.5)뿐이고, 그 변경은 세션 로그
   (`motion_preference_log`)에 남아 기록에 들어갑니다. Target Profile 환경은 호출자가 `ProfileEnvironment` 값(key 번호가 같음,
   `constant_copies.rs`가 대조)으로 만든 환경을 넘깁니다.
3. **Context.** `ContextResolver`를 주면 루트 정의 binding 가운데 Context를 읽는 것을 그 인스턴스 chain site로 해석해
   binding graph에 잇습니다(`crate::context::binding_consumers`·`context_graph`, ADR-0114 결정 5와 같은 함수). provision
   producer는 scene node의 것과 이 인스턴스 chain 안의 것만 둡니다.
4. **nested instance.** 루트 정의 tree의 ComponentInstance node를 StableId 순으로 재귀 펼쳐 상태를 초기화합니다(payload
   override 반영, 깊이 상한 64). 안쪽 인스턴스 입력은 `TickInput::InstancePointer`·`InstanceEvent`로 보냅니다. 값 trace는
   루트 상태 뒤에 nested 인스턴스 상태를 key 순으로 잇습니다. binding 평가는 여전히 루트 정의 binding만입니다(ADR-0094
   Consequences).
5. **`PresentationPreview`.** View 하나를 presentation(공유 정의 + assignment) 단위로 엽니다.
   - View subtree의 scene ComponentInstance마다 세션 하나. presentation 둘은 서로 다른 값이라 상태 store·motion·입력 로그·
     trace를 공유하지 않습니다. 모든 세션이 같은 tick으로 나아갑니다.
   - assignment는 열 때 View 변수로 검사하고 `resolve_variants`로 한 번 적용합니다. provision 값 경로의 Variant 값은
     Context에, 그 밖의 속성 patch는 scene 값에, `Delete` 구조 patch는 그 subtree 인스턴스를 세션에서 빼는 데 씁니다.
     Variant `Add`·`Move` 구조 patch로 생기는 인스턴스는 아직 세션을 만들지 않습니다.
   - `FixedEnvironment { profile, environment, context }`: `context`를 주면(Target Profile이 있을 때 `resolve_context_overrides`
     결과) 그대로 쓰고, 없으면 문서 Context에 이 assignment의 Variant 값만 문서 함수 `with_overrides(variant_values)`로 넣습니다.
     profile override가 없을 때 두 경로의 결과가 같음을 시험이 확인합니다.
   - View subtree scene node를 대상으로 하는 binding은 고정 환경·Context로 열 때 한 번 평가합니다(상태가 없음). binding이
     있는 속성은 binding 결과, 없는 속성은 Variant patch 값이 scene 값입니다.
   - 문서는 공유 참조로만 읽습니다.

### 3. 통합 fixture (XXX.6.1)

`tests/integration/tests/prototype_common`: motion 토글 버튼(환경 `platform`으로 knob 폭이 바뀜), drag sheet(DragY payload로
`offset`, DragEndY에서 `dragging`이 `false`가 되는 순간 spring으로 복귀), Context 테마 전환 카드(View root provision 두 key,
상태에 따라 읽는 key가 바뀌고 MotionSpec으로 보간, View 변수 `alt`의 Variant가 provision 값을 바꿈), 10단계 nested
component(L10의 Activate와 root 배경을 포트 공개 plan으로 공개 Event·Property로 내보내고, L9\~L1이 안쪽 공개 Event를 받아
자기 공개 Event로 다시 내보냄, L9가 L10 공개 Property를 override). validator는 그래프 진단(expression·포트·상태 머신·
MotionSpec), Context validator, View Variant model 진단입니다.

### 4. 진단 입력 보정

- `OwnerTypes`(컴포넌트 소유 binding 참조 타입)는 환경 입력을 registry 타입(`EnvironmentTypes`)으로, Context 읽기를 key 선언
  타입으로 답합니다. 프리뷰 세션이 같은 값을 binding source와 Context graph로 넣으므로 진단과 평가가 같은 타입을 씁니다.
- `crate::context::OwnerContextInputs`: Context validator의 `ContextInputs` 구현입니다. 정의 tree site면 그 node를 가진
  컴포넌트의 `OwnerTypes`, scene site면 환경 registry 타입을 답합니다. 값은 주지 않습니다(validator는 타입만 봄).

### 5. 인터랙션 측정과 활성 motion 기준 (XXX.6.2)

1. headless 측정(`tests/integration/tests/prototype_interaction_budget.rs`, release ignored test): projection node 1,000개
   이상(1,289개) 컴포넌트의 그래프 편집 하나(plan → 원자 적용 → projection), 활성 motion 프리뷰 tick, 프리뷰 tick과 같은
   frame의 캔버스 hover·클릭 선택(scene Frame 2,000개). 판정 값은 `config/performance-budgets.yaml` `interaction` 절을
   `stellar_diagnostics::budget`으로 읽습니다: 그래프 편집은 §6.4 단일 속성 변경(통제 가능한 단일 인터랙션 상한 10ms),
   프리뷰 tick은 §6.2 Binding 재평가 상한(1ms), 프리뷰 중 hover·선택은 §6.4 hover 상한(8ms)이고, 모두 §6.3 p50·p95·p99
   기준도 봅니다. 시나리오마다 `scenario_min_samples`(1,000)개입니다.
2. **활성 motion 기준 256.** 개발 장비 release 측정(2026-11-24, 다른 작업과 함께 실행 중)에서 tick 비용은 활성 motion 수에
   거의 비례했습니다.

   | 활성 motion | 프리뷰 tick p50 | p99 | 그래프 편집 p99(같은 fixture) |
   |---:|---:|---:|---:|
   | 64 | 74 µs | 117 µs | 556 µs |
   | 256 | 208 µs | 233 µs | 631 µs |
   | 512 | 421 µs | 458 µs | 1,580 µs |
   | 1,024 | 842 µs | 1,184 µs | 3,733 µs |

   1,024는 Binding 상한(1ms)을 넘고 512는 목표(0.6ms) 안입니다. 기준 장비(M1 16GB)가 더 느릴 수 있어 목표의 절반 아래인
   256을 기준으로 둡니다. 기준 장비 결과(XVI.4.6)가 나오면 이 값을 다시 정합니다.
3. 성능 예산 파일은 바꾸지 않습니다. 새 예산 항목이 필요 없고, 프리뷰 tick을 §6.2 Binding 단계로 봅니다.

## Alternatives

- **XVI.2.1 `stellar-replay` 파일을 그대로 쓰기.** 사용자 문서를 가리키지 않는 synthetic fixture 명세가 필수이고 ns
  timeline·view px 입력이라, 원천 node와 tick을 담으려면 그 형식의 의미를 바꿔야 합니다. 형식 parser가 xtask에만 있어 제품
  crate가 쓸 수도 없습니다. 같은 규칙의 별도 종류로 둡니다.
- **기록 파일 쓰기를 `stellar-prototype`에 두기.** XXX.6.3 inventory(파일 접근 0)를 깨므로 택하지 않았습니다.
- **runtime → prototype edge를 지금 더하기.** 그 edge를 쓰는 호스트(앱 프리뷰 세션 소유)가 UI 재설계 전이라 없습니다. 쓰는
  곳 없는 edge를 미리 열지 않습니다.
- **presentation 하나에 세션 하나(모든 인스턴스를 한 상태 store에).** 상태 경로(`state_value_path`)가 변수 id만으로 정해져
  같은 컴포넌트 인스턴스 둘의 binding 평가가 섞입니다. 인스턴스마다 평가기를 둡니다.
- **Target Profile override를 prototype이 직접 계산.** 우선순위 resolver가 target-profile·ops에 있어 같은 판정이 두 곳에
  생깁니다. 호출자가 ops 경로 결과를 넘깁니다.

## Consequences

- 긍정: 프리뷰를 UI 없이 presentation 단위로 열고, 같은 입력을 프로젝트 밖 파일로 기록해 byte 단위로 재생합니다. Context·
  환경·nested 인스턴스를 읽는 컴포넌트가 프리뷰와 진단에서 같은 타입·값으로 동작합니다.
- 부정: 셸 입력(view px → 원천 node, XXX.4.1)과 앱 호스트 연결은 UI 재설계 뒤입니다. nested 인스턴스 정의의 binding은
  평가하지 않고(상태만), Variant `Add`·`Move`로 생기는 인스턴스는 세션이 없습니다. 기록은 문서 hash가 다르면 재생하지
  않습니다(편집 뒤 기록 재사용 불가). 기준 장비 판정(`[REF-MAC]`)은 남았습니다.
- `RECORDING_EXTENSION` 상수가 prototype과 runtime에 따로 있고 통합 시험이 같은지 대조합니다.

## Compatibility

- 새 파일 형식(`stellar-preview-replay v1`)이며 프로젝트 파일이 아닙니다. 프로젝트 저장 형식·Git 원본은 바뀌지 않습니다.
- 공개 API 추가: `PreviewSession::open`, `SessionSubject`, `SessionOptions`, `TickInput::InstancePointer`·`InstanceEvent`,
  `SessionError` variant 셋, `presentation`·`recording` module, `context::OwnerContextInputs`,
  `stellar_runtime::preview_recording`. `PreviewSession::new` 동작은 같습니다. 값 trace bytes는 nested 인스턴스 상태 구간이
  더해졌습니다(trace는 세션 메모리 값이라 저장 형식이 아님).
- FFI·`stellar_ffi.h`는 바뀌지 않습니다.

## Performance

- 결정 5의 측정. 프리뷰 tick 비용은 활성 motion 수에 비례하고(256개에서 약 0.21ms), 상태 변화가 없는 tick은 binding을
  평가하지 않습니다(ADR-0094). 그래프 편집은 transaction의 문서 snapshot 복제 때문에 문서 크기에 따라 늘어납니다(1,289
  node에서 p99 0.63ms).
- 기록 저장·재생은 명시 동작이며 인터랙션 경로에 들어가지 않습니다.

## Security

- 기록 파일은 프로젝트 안·symlink로 프로젝트를 가리키는 위치에 쓰지 않습니다. 읽기는 크기 상한·UTF-8·일반 파일 검사를
  하고, parser는 모르는 줄·정규형이 아닌 값·줄어드는 tick·범위 밖 tick·상한(입력 100만 줄, tick 100만)을 거부합니다.
- 기록에는 문서 내용이 없고 id·hash·입력 좌표만 있습니다.

## Migration

- 없습니다. 새 API와 새 파일 형식은 추가만 합니다.
