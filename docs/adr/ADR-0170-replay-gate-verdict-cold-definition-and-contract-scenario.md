# ADR-0170: 재생 release gate의 판정 보류·cold 정의·단일 속성 변경 계약 시나리오

## Status

Accepted (2026-12-01). 재생 gate 범위·cold 판정과 측정 도구를 다듬은 작업(measure-gates)의 결정입니다. ADR-0096 결정
3·5·6과 ADR-0158 결정 3을 바꾸고, 두 ADR과 ADR-0144에 개정 절을 더합니다. ADR-0084 결정 11의 gate 기준 네 가지(p50·p95·p99·통제
가능한 최댓값)와 `config/performance-budgets.yaml`의 값은 바꾸지 않습니다. ADR-0084 결정 11의 "sample이 없으면 실패"는 엔진 경로가
이어진 시나리오(`no_samples`)에 그대로 적용합니다. 이어지지 않은 required 시나리오는 실패가 아니라 판정 보류(`not_connected`, 통과
아님, 결정 1)로 나누므로, 이 점에서 결정 11을 좁힙니다. ADR-0084 본문의 개정 줄은 이 작업 범위 밖이라 통합 때 더합니다.

## Context

시작점 `58976e04`(통합본)에서 코드와 측정으로 확인한 사실입니다.

- **release gate가 어떤 build로도 통과할 수 없습니다.** `cargo xtask replay run --gate`는 §38.1 시나리오 13개의 warm·cold가
  모두 있어야 통과합니다(ADR-0096 결정 6). Text Edit·Token Propagation·Component Update는 엔진 경로가 core replay에 이어지지
  않아(`CoreReplay::NotConnected`) 재생 파일이 없고, 결과에 sample 0개로 들어가 `no_samples`가 됩니다. 그래서 `--gate`는 늘
  종료 코드 65이고, 측정한 시나리오의 회귀와 아직 잴 수 없는 상태가 같은 실패로 섞입니다. 측정 회귀를 보려면 위반 목록에서
  `no_samples`를 손으로 걸러야 했습니다.
- **세 시나리오의 연결 상태**(소스로 확인):
  - Text Edit: runtime에 Text 측정·그리기 hook(`stellar_runtime::canvas::layout_text::CanvasText`,
    `CanvasCache::with_layout_inputs`)이 있지만 `CanvasCache::new`와 글꼴 loader(`FaceLoader::inline`)가 `pub(crate)`라 runtime
    밖(xtask)에서 만들 수 없습니다. 본문 편집 command(`ReplaceText`)는 있습니다.
  - Token Propagation: Binding 평가 결과를 문서 node 최종 값과 scene에 쓰는 경로가 없습니다(노드 최종 값 함수는 다른 작업이
    만드는 중).
  - Component Update: 컴포넌트 정의 편집을 command change set으로 내는 command가 `crates/commands`에 없습니다.
- **단일 속성 변경에 gate가 없습니다.** §6.4는 "단일 속성, 토큰, 텍스트 변경: 10ms 이하"를 계약으로 적습니다. §38.1 목록은 토큰
  전파와 텍스트 편집은 담지만 단일 속성 변경은 따로 담지 않습니다. ADR-0158은 `property-edit`를 판정 밖 측정으로 두었고, 이유는
  큰 컨테이너 편집이 상한을 크게 넘는다는 것이었습니다. 그런데 통합본에서 gate fixture(가시 2만)의 `property-edit`는 p50
  3.55\~4.16 ms, p99 5.6\~8.4 ms입니다(ADR-0158 교차 검토 개정). 상한을 크게 넘는 것은 gate fixture가 아닌 20만 node 문서의 큰
  컨테이너 변환(p95 약 146 ms)입니다.
- **cold 첫 상호작용이 단일 상한 10 ms와 맞지 않습니다.** ADR-0096 결정 5는 cold를 "측정 첫 event에서 scene·공간 인덱스·layout
  결과를 버리고 처음부터 만든다"로 정하고, 그 비용을 단일 상한 10 ms로 판정한다고 적었습니다. 측정값은 가시 2만 83.1\~99.1 ms
  (통합본, ADR-0158 교차 검토 개정), 89\~107 ms(ADR-0154), 20만 node 857\~1,093 ms입니다. 이 첫 event의 비용은 runner 코드상
  layout 전체 계산(`rebuild_layout`), scene을 처음부터 build, 공간 인덱스 build와 그 event 자체의 일입니다. 앞 세 가지는 재생
  runner가 문서를 받을 때(`Pipeline::new`) 하는 일, 곧 문서를 화면에 처음 그리기 전에 끝나야 하는 열기와 같습니다. 이 정의로는
  열기가 10 ms를 넘는 모든 문서 규모에서 cold가 통과할 수 없습니다.
- **아키텍처 기준.** §38.1은 "Cold cache와 warm cache"를 gate 시나리오로 두고 §6.3 기준(p50·p95·p99, 10 ms 상한)을 모두 통과해야
  한다고 적습니다. §6.4는 "폰트·이미지·셰이더 캐시 미스: 저비용 대체 결과를 우선 표시하고 비동기 정교화"라고 적습니다. 곧 cold
  cache는 상호작용 경로가 나중에 채우는 cache가 비어 있는 상태이고, 그 상태에서도 상호작용은 10 ms 계약을 지켜야 합니다. 문서를
  여는 일(layout 전체 계산과 scene 구성)은 §6의 상호작용 단계(T0\~T5)가 아닙니다.
- **열기 비용을 재는 다른 곳이 없습니다.** 열기·저장 예산(`text_source_io`, ADR-0158 결정 6)은 앱 창 session
  열기(`ProjectWindowSession::load`)를 재는데, 이 함수는 scene·layout을 만들지 않습니다(`crates/runtime/src/window_session.rs`에
  `CanvasLayout`·`IncrementalScene` 호출이 없음을 확인).
- **측정 도구 출력의 작은 어긋남.** 표준 오류의 단계 예산 경고는 trace 종류 이름(`variant_change`)을, 진단 줄과 재생 파일 이름은
  시나리오 이름(`variant-change`)을 써서 grep으로 맞춰 볼 수 없습니다. `replay record`는 fixture 생성 실패를 원인과 무관하게
  사용법 오류(64)로 끝냈습니다.
- **텍스트 원본 bench에 식 문장이 없습니다.** 열기·저장 bench(`text_source_benchmark`)의 문서에는 token·Variant·식·Binding이 없어
  식 문장(ADR-0161)과 Variant override를 읽고 쓰는 비용을 재지 못했습니다.

## Decision

1. **엔진 경로가 이어지지 않은 시나리오는 `not_connected`이고, gate 판정은 셋입니다.**
   - 결과의 required (시나리오, cache) 가운데 엔진 경로가 이어지지 않은 것(`LatencyScenario::connected() == false`)은 통계로
     판정하지 않고 위반 지표 `not_connected` 하나로 남깁니다. 엔진 경로가 이어진 시나리오가 실행에서 빠졌으면 지금처럼
     `no_samples`입니다. 판정에서 빼지 않습니다(ADR-0096 대안 "누락 scenario를 gate에서 무시" 탈락 그대로).
   - 판정(`stellar_diagnostics::analyzer::GateVerdict`)은 셋입니다. **통과**(`pass`, 위반 없음), **실패**(`fail`, `not_connected`가
     아닌 위반이 하나 이상), **판정 보류**(`incomplete`, 측정한 시나리오에는 위반이 없고 `not_connected`만 남음). 판정 보류는 통과가
     아닙니다. 결과 JSON의 `gate.pass`는 통과일 때만 참이고, release는 통과일 때만 할 수 있습니다.
   - `cargo xtask replay run --gate`의 종료 코드는 통과 0, 실패 65, 판정 보류 69입니다. 69는 sysexits의 `EX_UNAVAILABLE`(판정에
     필요한 엔진 경로가 없음)입니다. 메시지는 위반이 가리키는 결과를 `<시나리오>.<cache>`로 적습니다.
   - 결과 schema를 `stellar.performance-result.v4`로 올리고 `gate.verdict`를 더합니다.
2. **§6.4 단일 속성 변경(`property-edit`)은 required입니다.**
   - `LatencyScenario::ALL`은 §38.1 시나리오 13개 그대로이고, §6.4 작업별 계약 가운데 §38.1 목록 밖의 시나리오를
     `LatencyScenario::CONTRACT`(`property-edit`)로 둡니다. release gate는 두 목록의 시나리오를 모두 required로 보고, 같은 기준
     네 가지(ADR-0084 결정 11)와 sample 수·cache setup으로 warm·cold를 판정합니다.
   - gate fixture는 그대로 `visible-nodes` 20,000입니다. `large-document`(20만 node)·`deep-document`는 gate fixture가 아니라 큰
     컨테이너 편집 비용은 재기만 하고 판정하지 않습니다. 그 비용을 줄이는 일은 엔진 후속 과제입니다.
   - 스트리밍 부하 gate(ADR-0144 결정 10)의 기본 시나리오에도 `property-edit`를 넣습니다(core replay가 실행할 수 있는 gate
     시나리오 전체).
3. **cold는 "문서를 연 직후, 그리기 경로가 빈 상태의 첫 상호작용"이고, 열기는 측정 밖입니다.**
   - **열기**는 문서에서 scene source를 만들며 layout을 처음부터 계산하는 일(`document_scene_source`), scene을 처음부터 build하는
     일, 공간 인덱스를 만드는 일입니다. sample이 아니고 상호작용 gate가 판정하지 않습니다. scenario 결과에 `open_ns`(세 단계 합)로
     남기고, `replay run`의 진단 줄은 세 단계를 따로 적습니다. 판정 밖 관찰값입니다.
   - core replay의 cache는 증분 scene build의 node 결과와 render graph compiler의 이전 frame 조각(그리기 경로, ADR-0090)입니다.
   - `warm`: 열기 뒤 setup event가 남긴 결과를 두고 잽니다. setup event가 없으면 측정 전에 frame 하나를 그립니다(ADR-0158 교차
     검토 개정 그대로). 그래서 측정 첫 frame의 render graph compile이 이전 frame 조각을 씁니다.
   - `cold`: setup event가 없으면 열기 직후 그대로 잽니다. 아직 그린 frame이 없어 측정 첫 frame이 render graph를 처음부터
     compile합니다. setup event가 있으면(undo·redo) setup 뒤 측정 직전에 지금 문서를 다시 열고(측정 밖) render graph compiler를
     비웁니다. 선택은 UI 상태라 남깁니다.
   - setup 판정(`check_cache_setup`): 공통으로 측정 구간에 처음부터 만든 scene build가 없어야 합니다. cold는 측정 구간 첫 render
     graph compile이 있고 처음부터 한 compile이며 이전 frame 조각을 쓰지 않았어야 합니다. warm은 측정 시작 scene build가 있으면 hit가
     1 이상이고, 첫 render graph compile이 처음부터 한 compile이 아니어야 합니다. 결과 JSON cache에 `first_compile_reused`·
     `first_compile_full`을 더합니다.
   - 단일 상한 10 ms(통제 가능한 최댓값)는 이 정의의 cold 첫 상호작용, 곧 그리기 경로가 빈 첫 frame을 판정합니다.
   - 열기 시간의 예산은 지금 정하지 않습니다. 기준 장비(REF-MAC) 값이 없고, 이 작업의 측정은 부하가 큰 개발 기계 값입니다.
     열기 비용을 줄이는 작업은 `open_ns`와 진단 줄의 세 단계로 전후를 비교합니다.
4. **이어지지 않은 세 시나리오의 연결 기준.** 연결은 제품 경로가 생긴 뒤 그 경로로 runner를 넓히는 방식입니다. core replay 전용
   경로를 따로 만들지 않습니다(ADR-0096 대안 그대로). 시나리오마다 다음이 갖춰지면 `core_replay()`를 `Supported`로 바꾸고
   `standard_replay`에 입력을 더합니다.
   - Text Edit: runtime 밖에서 Text 측정·그리기 hook을 만들 수 있는 공개 생성자(창 글꼴 cache 또는 hook과 글꼴 loader), 그 hook을
     `SceneSourceOptions::text`·`text_measure`로 넘긴 `scene_edits`. 입력은 fixture card 안 Text node의 caret에서 `text <scalar>`
     event이고 확정 단계마다 `ReplaceText` transaction 하나입니다. gate fixture card에 Text node가 있어야 합니다.
   - Token Propagation: Binding·token 값을 node 최종 값으로 바꾸는 공용 함수와, token 값 변경을 의존 node 무효화로 잇는
     `scene_invalidations`. fixture에는 token set과 화면 안 node의 Binding이 있어야 하고, 입력은 `commit n` 단계마다 token 값 하나를
     바꾸는 transaction입니다.
   - Component Update: 컴포넌트 정의 편집을 change set으로 내는 command와 그 change set을 인스턴스 다시 펼치기로 잇는 scene
     무효화. fixture는 문서 레코드여야 합니다(`components-50k`는 scene 표현이라 재생할 수 없음, ADR-0158 대안 그대로).
5. **측정 도구 출력.** 단계 예산 경고와 gate 메시지는 진단 줄·재생 파일과 같은 `<시나리오>.<cache>` 이름을 씁니다
   (`LatencyScenario::from_kind`). fixture를 만들지 못하면 원인에 따라 종료 코드를 나눕니다. 명세(규모·깊이)가 fixture 허용 범위를
   벗어나면 입력 오류 64, 명세는 맞는데 생성이 실패하면 내부 오류 70입니다(`record`·`record-suite`·`run`과 스트리밍 부하 gate
   `release-streaming-gate` 모두, `FixtureLoadError::exit_code` 하나). `record-suite`가 fixture 모양 때문에 시나리오 재생 파일을
   만들지 못하면 `record`와 같이 64입니다. 입력 오류 64·측정 위반 65·내부 오류 70은 xtask 공통 종료 코드
   (`xtask::commands`)를 그대로 쓰고, 판정 보류 69는 `replay run --gate`만 씁니다.
6. **텍스트 원본 bench에 의미 내용 문서(`semantic-<n>`)를 더합니다.** synthetic 문서에 token set 하나(리터럴 길이 token 64개,
   리터럴 token 둘을 쓰는 계산 token 256개), Frame 열 개마다 계산 token을 쓰는 너비 Binding 하나, View마다 Boolean 변수 하나와
   Variant 둘(Frame 여덟 개마다 하나를 숨기거나 보이게 하는 override)을 더합니다. 측정 실행(`--ignored`)은 `semantic-10000`도 재고
   결과 JSON에 남기지만 예산으로 판정하지 않습니다. 일반 시험은 이 문서가 텍스트 원본으로 저장되고 cache 없이(FromText) 다시 열려
   Binding·Variant가 같은지 확인합니다.

## Alternatives

- **미연결 시나리오를 그대로 `no_samples`로 두기**: 측정 회귀와 아직 잴 수 없는 상태가 같은 실패(65)라 gate가 회귀를 알리지
  못합니다. 탈락.
- **`--gate connected` 같은 따로 된 판정 모드**: gate 정의가 둘이 되어, 부분 판정을 release 판정으로 잘못 쓸 수 있습니다. 판정은
  하나로 두고 결과를 셋으로 나눕니다. 탈락.
- **판정 보류도 종료 코드 65로 두고 메시지만 다르게**: script가 둘을 구분할 수 없습니다. 탈락.
- **`property-edit`를 판정 밖으로 유지**: §6.4 계약에 gate가 없고, 탈락 이유였던 상한 초과는 gate fixture가 아닌 20만 node 문서의
  일입니다. 탈락.
- **`property-edit`를 최댓값(10 ms)으로만 판정**: §6.3 기준은 모든 상호작용에 p50·p95·p99와 상한을 함께 적용합니다. 탈락.
- **§38.1 목록 자체에 단일 속성 변경을 더하기**: 아키텍처 문서를 바꾸는 일이고, 이 ADR은 §6.4 계약을 gate로 잇는 범위입니다.
  목록은 그대로 두고 계약 시나리오를 따로 둡니다.
- **옛 cold 정의를 두고 첫 sample을 제외 코드로 빼기**: 제외 코드는 Stellar가 통제할 수 없는 지연(OS 선점 등) 전용입니다
  (ADR-0084 결정 11). 탈락.
- **옛 cold 정의를 두고 첫 event에 따로 예산**: 기준 장비 값 없이 예산 값을 새로 만들어야 하고, 그 비용은 상호작용이 아니라
  열기입니다. 탈락.
- **cold = 모든 sample 직전에 cache 비우기**: ADR-0096에서 탈락한 그대로입니다.
- **열기 예산을 지금 정하기**: 부하 load 20\~40에서 잰 값으로 예산을 정하면 근거가 약합니다(ADR-0158의 열기·저장 예산이 겪은
  일). 값은 남기고 예산은 REF-MAC 측정 뒤로 둡니다.
- **semantic 문서를 예산으로 판정**: 예산 값 재판정은 기준 장비가 필요해 이 작업 범위 밖입니다. 기록만 합니다.

## Consequences

- release gate는 세 시나리오가 이어지고 macOS full replay(XVI.2.3)가 생길 때까지 여전히 통과하지 않습니다. 다만 측정한 시나리오가
  모두 기준 안이면 판정 보류(69)로, 하나라도 넘으면 실패(65)로 나와 회귀를 바로 알 수 있습니다.
- `property-edit`가 기준을 넘으면 gate가 실패합니다. 지금 gate fixture에서는 통계 세 가지가 기준 안이고, 최댓값은 측정마다
  다릅니다(Performance).
- cold 결과의 뜻이 바뀝니다. 옛 결과(열기 포함, 가시 2만에서 첫 sample 83\~107 ms)와 새 결과(열기 밖, 그리기 경로가 빈 첫
  frame)를 섞어 비교하지 않습니다. 결과 schema가 v4로 바뀌어 섞이지 않습니다. runner가 바뀌었으므로 다른 작업의 재생 수치
  (scene 지연·render culling)는 같은 runner로 다시 잽니다.
- 열기 비용은 `open_ns`로 결과에 남아 사라지지 않습니다. 예산이 없어 회귀를 자동으로 막지는 못합니다.
- 진단 출력의 이름이 바뀝니다(`variant_change.warm` → `variant-change.warm`).

## Compatibility

- 결과 JSON: v3 → v4. 새 key `gate.verdict`, scenario `open_ns`, cache `first_compile_reused`·`first_compile_full`과 위반 지표 값
  `not_connected`가 더해집니다. 기존 key는 그대로입니다. 결과를 읽는 도구는 저장소에 없습니다. 허용 key 목록(privacy schema)에 새
  key를 더했습니다.
- 재생 파일: 형식 v2 그대로이고 이미 기록한 파일을 그대로 읽습니다. `cache cold` 파일의 측정 뜻이 결정 3으로 바뀝니다.
- `stellar-diagnostics` 공개 API: `LatencyScenario::MEASURE_ONLY` → `LatencyScenario::CONTRACT`, `LatencyScenario::from_kind`·
  `connected`, `CompileBuild`, `CacheObservation::first_compile`·`record_compile`, `CacheSetupMismatch`의 cold·warm 변형 교체
  (`ColdStartHit`·`ColdStartNotFull` → `ColdFullBuild`·`ColdDrawReused`·`ColdDrawNotFull`, `WarmDrawCold` 추가, cache 조회 없음
  `NoLookups` → render graph compile 없음 `NoCompile`), `GateMetric::NotConnected`,
  `GateVerdict`, `ScenarioResult::open_nanos`. 쓰는 곳은 xtask와 bench뿐입니다.
- xtask CLI: `replay run --gate`의 종료 코드 69가 새로 생깁니다. fixture 생성 실패의 종료 코드가 원인별(64·70)로 나뉩니다.
  `replay run`과 `release-streaming-gate`에서 fixture 명세 오류는 70에서 64로 바뀝니다.
- 파일 포맷·FFI·문서 저장 형식 변경 없음.

## Performance

예산 값은 바꾸지 않습니다. 측정 기계는 Apple M3 Max(Mac15,11), 메모리 36 GiB, macOS 27.2, release입니다. 다른 작업 여럿이 함께
build해 REF-MAC 판정이 아닙니다. 아래 값은 부하가 가장 낮았던 구간(1분 load average 12.4\~16.4)에서 잰 것입니다.

같은 재생 파일(가시 2만 기본 fixture, `hover`·`drag`·`undo` 각 warm·cold, 판정 sample 20개)을 통합본(`58976e04`, 옛 cold 정의)
xtask와 이 작업 xtask로 번갈아 다섯 번 돌렸습니다. cold의 최댓값은 측정 첫 상호작용입니다.

| 값(ms) | 옛 정의(통합본) | 새 정의(이 작업) |
|---|---|---|
| hover cold 최댓값 | 93.0 / 94.2 / 94.7 / 95.4 / 95.9 | 5.0 / 5.1 / 5.4 / 5.7 / 5.9 |
| drag cold 최댓값 | 96.9 / 97.5 / 97.8 / 98.8 / 104.2 | 5.2 / 5.7 / 5.7 / 6.0 / 7.7 |
| undo cold 최댓값(setup 뒤 다시 엶) | 92.0 / 92.2 / 93.6 / 94.6 / 95.5 | 6.0 / 6.2 / 6.4 / 6.5 / 7.1 |
| 같은 시나리오 warm 최댓값 | 3.8\~7.1 | 4.0\~12.2 |
| cold p50 | 3.12\~4.54 | 3.11\~5.35 |

- 옛 정의의 cold 첫 sample 92\~104 ms는 열기를 담은 값이고, 새 정의의 cold 첫 상호작용(그리기 경로가 빈 첫 frame, render graph를
  처음부터 compile)은 5.0\~7.7 ms로 단일 상한 10 ms 안입니다. cold p50은 두 정의가 같은 범위입니다.
- 열기(측정 밖, `open_ns`)는 102\~129 ms였고, 그 가운데 scene source 변환과 layout 전체 계산 91\~114 ms(약 89%), scene build
  7.4\~10.7 ms, 공간 인덱스 3.2\~4.0 ms입니다. 옛 cold 첫 sample과 거의 같은 크기라, 옛 정의가 잰 것이 열기였음을 확인합니다.
  이 값을 줄이는 일은 layout·scene 묶음의 몫이고 `open_ns`로 전후를 봅니다.
- 같은 기계에서 22개 재생 파일 전체(1,000 sample)도 두 xtask로 번갈아 두 번 돌렸지만 load average 24\~39에서 p99·최댓값이 몇 배씩
  흔들려 판정 근거로 쓰지 않습니다. 모든 결과의 cache setup은 일치했고(`cold`는 첫 compile이 처음부터, `warm`은 이전 frame 조각을
  씀), `--gate`는 측정 위반이 있어 65로 끝났습니다(미연결 6개는 `not_connected`).

## Security

- 새 결과 key는 숫자와 닫힌 이름만 담습니다. 경로·문서 이름·내용을 담지 않습니다(결과 key privacy 시험).
- semantic bench 문서는 임시 폴더에 만들고, 신뢰 등록은 cargo 시험 실행의 사용자 데이터 위치(ADR-0028 개정 2026-11-30)에만 씁니다.

## Migration

- 재생 파일을 다시 기록할 필요는 없습니다. 결과는 새 xtask로 다시 돌려 v4로 얻습니다. cold 값은 v4 결과끼리만 비교합니다.

## 개정(2026-12-01, 통합: 다른 작업을 합친 build의 cold 첫 상호작용과 열기)

- Performance 표는 이 결정만 더한 build의 값입니다. scene·layout 지연 작업([ADR-0168](ADR-0168-layout-incremental-correctness-and-interaction-latency.md))과
  render 가시 후보·render graph 작업([ADR-0169](ADR-0169-render-pan-frame-cost-and-visible-candidates.md))을 합친 build
  `3d34ddd2`와 이 결정까지만 합친 통합 build `c4cee26e`를 같은 runner로 다시 쟀습니다. 표본 50개 cold suite(시나리오 11개)를 두
  build에서 순서를 돌려 가며 3회씩 돌렸고, 1분 load average는 5.0\~8.5였습니다. 개발 장비(Apple M3 Max) release 값이며 REF-MAC
  판정이 아닙니다.
- cold 첫 상호작용(cold 시나리오마다 최댓값): `3d34ddd2`에서 variant-change를 뺀 10개는 2.20\~7.42 ms로 단일 상한 10 ms 안입니다.
  위 표의 hover·drag·undo는 2.32\~3.36, 2.33\~2.96, 2.69\~2.84 ms입니다. variant-change cold는 12.78 / 14.17 / 14.30 ms로 상한을
  넘습니다. 위 표가 고른 세 시나리오 밖이라 적지 않았던 값이고, `c4cee26e`에서도 17.10 / 17.46 / 22.57 ms로 넘었습니다. Variant
  전환은 warm에서도 계약을 넘습니다(ADR-0168 개정 절).
- 열기(`open_ns`, 측정 밖): 가시 2만에서 `c4cee26e`는 92.5\~109.5 ms(중앙값 97.9, 그 가운데 변환·layout 전체 계산 88.6),
  `3d34ddd2`는 74.8\~120.1 ms(중앙값 82.3, 변환·layout 전체 계산 71.5)였습니다(재생 파일마다 하나, 각 48개). large-document(활성
  20만) 열기는 `c4cee26e` 1,070\~1,151 ms, `3d34ddd2` 892\~983 ms(한 번 1,372 ms)입니다. 결정 3대로 예산은 아직 없습니다.
