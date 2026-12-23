# ADR-0158: 재생 측정 범위 확장과 텍스트 원본 열기·저장 예산

## Status

Accepted

## Context

성능 회귀를 막으려면 측정이 실제 제품 경로와 문서 규모를 재야 합니다. 성능 점검이 다음 빈틈을 확인했습니다.

- **재생 범위**: core replay(`cargo xtask replay`, ADR-0084 결정 9·ADR-0096)의 fixture는 가시 node 20,000 문서
  하나뿐이었습니다. 활성 문서 200,000 node, 중첩 64(§5.3)를 재생할 수 없었습니다. §6.4 단일 속성 변경 시나리오가 없어
  layout 속성(width·height) 확정과 큰 컨테이너 편집이 통계에 거의 들어가지 않았습니다(Drag·Resize·Rotate의 확정은 sample
  1,002개 가운데 1개). render는 `CompileInput.visible: None`(숨김이 아닌 모든 node)이라 공간 인덱스 culling을 재지
  않았습니다. Text Edit·Token Propagation·Component Update는 엔진 경로가 이어지지 않아 sample이 0개입니다.
- **Variant Change 대상**: Variant 대상을 View root 직계를 10개 간격으로 골라, 401번째로 이미 숨김인 section
  (1,001 node)이 들어갔습니다. 단계마다 그 subtree 전체를 다시 변환해 측정값이 부풀었습니다.
- **단계 예산**: 결과 JSON에 T 구간별 p99는 남았지만 §6.2 단계 목표·상한과 비교하는 곳이 없어, 한 단계가 상한을
  넘어도 전체 지연 통과에 묻혔습니다.
- **열기·저장 예산**: ADR-0059는 열기·저장 예산을 실측해 확인한다고 했지만 `config/performance-budgets.yaml`에 항목이
  없었습니다. ADR-0072의 근거 시험(`measure_document_thread_occupancy`)은 View root 아래 평평한 Frame 2,000·20,000개
  문서를 썼는데, 이 모양은 텍스트 원본으로 옮길 수 없어(64 KiB 이상 하위 Frame이 없어 파일 하나가 1 MiB를 넘음) chunk 전용
  session을 쟀습니다. `cargo xtask bench-chunk-size`는 옛 chunk Git delta를 재고 저장소 문서
  (`docs/status/chunk-size-benchmark.md`)를 덮어썼습니다.

아키텍처 문서에는 열기·저장 시간 수치가 없습니다. 그래서 예산 값은 측정으로 정하고 근거를 이 ADR에 남깁니다.

## Decision

1. **재생 fixture 세 가지(`FixtureName`, 닫힌 목록).** 재생 파일의 `fixture <이름> <seed> <규모>` 줄이 고릅니다.
   - `visible-nodes`(규모 = 가시 node 목표, 기본 20,000): 지금 fixture 그대로입니다. 생성 코드를 정리했지만 내용과
     content hash는 같습니다(seed 1 hash를 시험으로 고정). 이미 기록한 재생 파일이 그대로 읽힙니다.
   - `large-document`(규모 = 활성 문서 node 목표, 기본 200,000): 같은 격자 구성(가시 card → 숨김 section → viewport 밖
     section)에서 viewport 밖 section의 card만 늘려 node 수를 정확히 맞춥니다. 가시 node는 목표의 10분의 1(최대
     20,000)입니다. 가시 node가 문서보다 훨씬 적을 때 경로가 문서 전체에 비례하는지 봅니다.
   - `deep-document`(규모 = 깊이, 기본 64): `deep_document`(View root 아래 Frame chain, 단마다 Shape·Text 형제)를 그대로
     씁니다. card는 chain의 첫 단 하나입니다. 재생의 클릭은 누른 node를 View root 직계(편집 범위)로 올리므로 chain의 다른
     Frame을 눌러도 같은 card가 선택됩니다. 그래서 이 fixture의 `select`는 같은 card를 반복해 누르는 측정입니다(hit test와
     이미 선택된 card의 다시 선택).
   - `--fixture`로 고르고, `--size`를 주지 않으면 fixture 기본 규모를 씁니다. 재생 파일은 줄 형식이 같아 v2 그대로입니다.
2. **편집 대상 card는 fixture가 알려 줍니다(`VisibleFixture::cards`).** 숨김 section과 viewport 밖 section은 card가
   아닙니다. Variant Change는 card 10개 중 1개만 숨기고, 첫 card 선택·card 클릭도 이 목록을 씁니다.
3. **단일 속성 변경 시나리오 `property-edit`(판정 밖 측정).** `commit n` 단계마다 확정 command transaction 하나를
   history에 기록합니다. `n % 4`가 0이면 첫 card에서 첫 Frame 자식을 따라 내려간 가장 깊은 Frame의 width·height, 1이면
   큰 컨테이너(View root 직계 표시 Frame 가운데 자손이 가장 많은 것)의 변환, 2면 첫 card의 배경색, 3이면 첫 card의
   변환입니다. 같은 종류의 짝수 번째는 바꾸고 홀수 번째는 되돌립니다.
   - §38.1 목록에 없어 required가 아닙니다. `LatencyScenario::ALL`은 §38.1 시나리오 13개 그대로이고, 새 시나리오는
     `LatencyScenario::MEASURE_ONLY`입니다. `record-suite`는 씁니다. release gate가 판정하는 시나리오와 기준(ADR-0084 결정
     11, ADR-0096)은 바뀌지 않습니다. §6.4는 단일 속성 변경 10ms 이하를 계약으로 적지만, 이것을 release gate 필수로 넣는
     일은 gate 기준을 바꾸는 별도 결정입니다.
4. **core replay render에 culling을 넣습니다.** frame마다 공간 인덱스로 viewport 가시 후보(`visible_candidates`)를
   고르고 `CompileInput.visible`로 넘깁니다. 가시 후보 계산은 T4 안입니다. 가시 후보가 지금 scene과 맞도록 preview를
   넣거나 지운 뒤에도 공간 인덱스를 갱신합니다(이전에는 확정 뒤에만 갱신). cold 측정 첫 event에서 scene과 인덱스를 처음부터
   만든 뒤 preview를 넣을 때도 같습니다. 진단 출력(표준 오류)에 가시 후보 계산 p99와 마지막 frame의 가시 후보 수를 적습니다.
   이 culling은 재생 runner에만 있습니다. 지금 앱의 그리기 경로는 culling을 하지 않습니다(Consequences).
5. **단계 예산 경고(판정 밖).** `span_budget_warnings`가 scenario마다 T 구간 p99를 §6.2 단계 목표 합·상한 합
   (`InteractionBudget::span_target_us`·`span_limit_us`)과 비교합니다. 상한 합을 넘으면 `limit`, 상한 합 안이지만 목표
   합을 넘으면 `target` 경고 하나입니다. `replay run`은 경고를 표준 오류(`단계 예산 경고(판정 밖)`)와 결과 JSON
   `span_warnings`에 남깁니다. release gate의 판정 기준 4개는 그대로이고 경고는 gate 결과를 바꾸지 않습니다. 결과
   schema는 `stellar.performance-result.v3`입니다(`span_warnings` 추가, fixture 이름 추가). release streaming gate의
   인터랙션 결과도 같은 writer라 v3이고 경고를 함께 남깁니다.
6. **텍스트 원본 열기·저장 예산 `text_source_io:`(회귀 상한, ms).** 합성 텍스트 원본 프로젝트(synthetic, View당 500
   node) 10,000·50,000 node의 차가운 열기(cache 없음), 따뜻한 열기(cache 사용), 편집 하나 저장입니다. reader는
   `stellar_diagnostics::budget::TextSourceIoBudget`이고 누락·중복·알 수 없는 key, 0, 따뜻한 열기 > 차가운 열기를
   거부합니다. 판정은 `stellar-bench-fixtures`의 `text_source_benchmark`(release, `--ignored`)가 반복 측정의 중앙값으로
   합니다. 차가운 열기·따뜻한 열기·저장은 5회, status는 3회 반복하고, 중앙값은 홀수 개의 가운데 값입니다(짝수 개면 가운데
   두 값의 평균). 이 bench는 synthetic 10,000·50,000과 한 View 문서(one-view, 묶음 40개 × 250 + root = 10,001 node)를
   앱 창 session으로 열고 저장하며, 의미 Git status 시간과 단계 뒤 RSS도 남깁니다. 문서마다 시험 binary를 새 프로세스로
   띄워 재므로 RSS는 앞 문서의 메모리를 담지 않은 그 문서만의 값이고, 측정 시작 RSS(`start`)도 함께 남깁니다. 모든 열기가
   텍스트 원본 경로인지(`chunk_only_reason() == None`, 계획 `FromText`·`Cache`) 확인합니다. 값과 근거는 Performance 절에
   적습니다.
7. **측정 근거 정리.**
   - ADR-0072의 점유 측정 시험은 View 하나에 Frame 500개씩 둔 여러 View 문서로 바꾸고, 열린 session이 chunk 전용이
     아닌지 확인합니다. 새 값은 ADR-0072 개정 절에 적습니다.
   - `cargo xtask bench-chunk-size`의 보고서 기본 위치를 Git 추적 밖 `target/chunk-size-benchmark.md`로 옮기고
     `--output <path>`를 둡니다. 보고서에 Git delta가 옛 배치(ADR-0122 이전)의 값이라는 줄을 넣습니다.

## Alternatives

- **property-edit를 바로 required로**: release gate 기준을 바꾸는 일이고, 지금 큰 컨테이너 편집이 상한을 크게 넘어
  gate가 이 한 시나리오로만 실패하게 됩니다. 필수 여부는 gate 기준과 함께 따로 정합니다 — 미선택.
- **components-50k를 재생 fixture로**: 이 fixture는 문서 레코드가 아니라 scene 표현(`NodeColumns`·`ScenePayloads`)이라
  문서 → scene 재생 경로에 넣을 수 없습니다. 컴포넌트 편집 경로가 이어질 때(Component Update) 함께 정합니다 — 미선택.
- **Variant 대상을 root 자식 중 card 크기 Frame으로 고르기**: fixture 구성(크기)에 기대는 추측입니다. fixture가 card
  목록을 내보내는 편이 깊이 문서에도 그대로 맞습니다 — 미선택.
- **재생 render를 앱처럼 `visible: None`으로 두기(culling 빼기)**: 재생 결과가 지금 앱의 그리기 경로와 같아지고 필수
  시나리오 판정도 이전과 같습니다. 하지만 아키텍처 §10.1의 Visibility Culling 단계와 화면 밖 node의 비용을 계속 재지
  못합니다(이 작업이 메우려는 빈틈 그대로). 판정이 실패로 바뀌더라도 그 비용을 드러내는 쪽을 택하고, 차이는 Consequences에
  적습니다 — 미선택.
- **가시 후보를 앞 frame과 같을 때 다시 쓰기(runner 안 cache)**: 제품 엔진에 없는 최적화를 runner에만 두면 측정이
  제품보다 낙관적입니다. 지금 엔진 API 그대로 frame마다 계산합니다 — 미선택.
- **단계 예산 초과를 gate 실패로**: ADR-0084 결정 11의 gate 기준을 바꾸는 일입니다. 경고로 드러내고 기준은 그대로 둡니다 —
  미선택.
- **열기·저장 예산을 node당 비율(µs/node)로**: 크기마다 비용 구성이 달라(분할 계획, 해시, cache) 비율 하나로 맞지
  않습니다. 고정 규모 두 개가 재현이 쉽습니다 — 미선택.
- **최대 RSS를 `getrusage`로**: 승인 의존성(`libc`) 없이 FFI를 직접 선언해야 합니다. 단계 뒤 `ps` RSS로 남깁니다 — 미선택.

## Consequences

- 재생이 문서 규모·중첩·속성 확정·큰 컨테이너 편집·culling 비용을 잽니다. 숨어 있던 비용이 측정값에 드러납니다
  (Performance). 같은 재생 파일이라도 culling과 Variant 대상 변경 때문에 결과가 이전과 다릅니다.
- culling을 넣은 뒤 가시 node 20,000 fixture(`visible-nodes`)의 warm 시나리오는 frame마다 가시 후보 계산(후보 약
  17,800개)과 가시 후보 목록을 받은 render graph compile이 더해져 p50이 4\~5.5 ms 올랐습니다. 그래서 **기준 build에서 gate
  위반이 없던 필수 시나리오 hover·select·drag가 위반(p50·p95·p99·통제 가능한 최댓값 가운데 일부)으로 바뀌고, pan은 p50
  위반이 새로 생깁니다**(Performance의 culling 표). 결정 3의 "release gate가 판정하는 시나리오와 기준은 바뀌지 않는다"는
  판정할 시나리오 목록과 기준 값에 대한 말이고, 시나리오별 판정 결과는 이렇게 바뀝니다.
- **지금 앱은 culling을 하지 않습니다.** 앱의 그리기 경로(`stellar-renderer-metal` `offscreen_target`의 `compile_frame`)는
  `visible: None`(숨김이 아닌 모든 node)이고 `visible_candidates`를 부르지 않습니다. 저장소에서 `visible_candidates`를 부르는
  곳은 재생 runner와 시험·benchmark뿐입니다. 그래서 재생 결과에 더해진 culling 몫은 앱이 지금 내는 비용이 아니라, 아키텍처 §10.1
  경로(Visibility Culling → Render Graph)를 지금 엔진 API로 이었을 때의 비용입니다.
- 재생 결과를 비교할 때 culling 전후를 섞지 않습니다. 이 ADR 이전 build의 결과와 비교하려면 같은 재생 파일을 두 build로
  번갈아 돌리고, culling 몫은 진단 줄(`가시 후보 계산 p99`, `render graph p99`)로 따로 봅니다. 가시 후보 계산이 hover
  p99에서 8\~12 ms라, 이 시나리오들의 hit test·render graph 회귀는 전체 지연만으로는 그 밑에 묻힐 수 있습니다.
- culling을 앱 그리기 경로에 잇는 일과 가시 후보 계산·문서 전체에 비례하는 render graph 순회·큰 컨테이너 편집 비용을
  줄이는 일은 엔진 묶음의 후속 과제입니다.
- Text Edit·Token Propagation·Component Update는 여전히 엔진 경로가 이어지지 않아 sample이 0개이고 release gate가
  실패합니다(ADR-0096 그대로).
- 열기·저장 회귀가 예산 절과 bench로 판정됩니다. 예산은 잠정 값이고 REF-MAC(M1 16GB)에서 다시 정합니다. 다른 작업이 함께
  도는 개발 기계에서는 같은 build의 중앙값이 부하에 따라 1.5\~3.6배 흔들려 bench가 자주 실패합니다(Performance). 그런
  실패는 회귀의 증거가 아니고, 판정은 부하가 낮은 기계에서 합니다.

## Compatibility

- 재생 파일: 형식 v2 그대로. 이미 기록한 `visible-nodes` 재생 파일은 fixture hash가 같아 그대로 실행됩니다.
- 결과 JSON: v2 → v3(`span_warnings` key와 fixture 이름 추가, 기존 key 유지). 결과를 읽는 도구는 저장소에 없습니다.
- `config/performance-budgets.yaml`: 새 절 `text_source_io:`. 다른 reader(storage·autosave·interaction)는 자기 절만 읽어
  영향이 없습니다(시험으로 확인).
- 문서 파일 포맷·공개 API·FFI 변경 없음. `stellar-bench-fixtures`의 `visible_nodes` 결과 타입에 `cards` field가 더해졌습니다.

## Performance

측정 기계: Apple M3 Max(Mac15,11), 메모리 36 GiB, macOS 27.2, release. 다른 작업 11개가 함께 build해 load average가 10\~46으로
크게 흔들렸습니다. REF-MAC 판정이 아닙니다. 변경 전은 기준 commit `f678705f` 소스의 build, 변경 후는 이 작업 소스의 build로
같은 재생 파일(`record-suite`, 기본 fixture)을 번갈아 두 번 돌렸습니다.

### Variant Change 대상

재평가 node 수는 시간과 달리 부하에 흔들리지 않는 결정적 값입니다.

| 값 | 변경 전 | 변경 후 |
|---|---:|---:|
| Variant 대상 | 401(마지막이 숨김 section) | 400(모두 card) |
| warm 측정 구간 cache miss(1,000단계) | 2,522,000 | 1,679,000 |
| cold 측정 구간 cache miss | 2,538,979 | 1,696,822 |
| 작은 fixture(가시 2,000) 단계당 다시 만든 node | 1,033 | 201 이하(시험 상한) |
| warm p50(두 번) | 40.8 / 40.3 ms | 35.0 / 39.0 ms |

### culling

같은 재생 파일(변경 후 xtask로 `record`한 warm 1,000 sample, 기본 fixture)을 변경 전 xtask(원래 checkout `main` =
`f678705f`의 release build. 결과 schema v2이고 가시 후보 진단이 없어 culling 전임을 확인)와 변경 후 xtask로 번갈아 두 번
돌렸습니다(load average 11.7\~13.3). gate 기준은 p50 5 ms, p95 7 ms, p99 9 ms, 통제 가능한 최댓값 10 ms입니다.

| 시나리오 | 변경 전 p50 / p99 | 변경 전 gate 위반 | 변경 후 p50 / p99 | 변경 후 gate 위반 |
|---|---|---|---|---|
| hover | 0.26·0.27 / 0.83·1.01 ms | 없음 | 4.04·4.92 / 10.81·14.53 ms | p99·max(두 번), p95(한 번) |
| pan | 1.31·1.34 / 3.24·11.55 ms | max(두 번), p99(한 번) | 5.39·5.30 / 7.16·12.44 ms | p50·max(두 번), p95·p99(한 번) |
| select | 0.27·0.27 / 1.02·1.08 ms | 없음 | 4.92·4.87 / 8.69·9.59 ms | max(두 번), p99(한 번) |
| drag | 0.84·0.74 / 2.13·1.52 ms | 없음 | 6.31·5.70 / 16.97·27.73 ms | p50·p95·p99·max(두 번) |

가시 후보 계산 하나의 p99는 4.7\~16.5 ms(hover 8.3·11.9 ms)였고, 마지막 frame의 가시 후보는 17,796개 가운데 16,953개(pan은
15,166개 가운데 14,443개)였습니다. 늘어난 시간은 대부분 이 계산과, 가시 후보 목록을 받은 render graph compile입니다. pan의
변경 전 최댓값 위반은 부하로 생긴 튀는 값이고, culling 뒤에는 p50 위반이 새로 생깁니다.

### 새 fixture와 property-edit

| 측정 | 값 |
|---|---|
| visible-nodes 20,000 property-edit warm / cold | p50 7.7 / 7.3 ms, p99 88.1 / 28.4 ms, T2→T3 p99 43.6 / 11.5 ms |
| deep-document 64, warm 시나리오 | pan·hover·select·drag·resize·rotate p99 0.17\~0.59 ms, undo p99 4.5 ms, variant-change p99 31.6 ms |
| deep-document 64 property-edit warm(가장 깊은 Frame 크기 포함) | p50 0.71 ms, p99 1.00 ms |
| large-document 200,000, warm | pan p50 18.8 ms, hover p50 7.0 ms, drag p50 10.0 ms |
| large-document 200,000 property-edit warm(200단계) | p50 18.2 ms, p95 3,235 ms(자손 약 179,000개 컨테이너 변환 단계), T2→T3 p99 3,066 ms |

### 열기·저장 예산

예산은 부하가 낮을 때 잰 값의 약 1.5배를 올림한 잠정 회귀 상한입니다. 값은 같은 열기·저장 경로(`ProjectWindowSession::load`,
이름 하나 바꾼 뒤 `save_now`)를 잰 것입니다.

- **처음 근거**: 부하가 가장 낮을 때(load average 약 11) 저장소 밖 scratch harness와 이 bench로 잰 값입니다. 차가운 열기 두
  값(1,234 ms, 6,164 ms)은 해시 변경(ADR-0157) 전 build를 한 번씩 잰 값이고, 따뜻한 열기와 저장은 변경 후 build의
  값입니다. 그때 bench는 차가운 열기를 2회 재고 짝수 개의 아래 값(두 값 가운데 작은 값)을 중앙값으로 썼습니다.
- **변경 후 build 확인**: 이 bench(문서마다 새 프로세스, cold·warm·저장 5회 반복의 중앙값)를 변경 후 build로 세 번
  돌렸습니다. 1회차 load average 15.7→31.6, 2회차 31.6→24.7, 3회차 24.7→15.1입니다. 항목마다 가장 낮은 중앙값은 모두
  예산 안이고, 차가운 열기의 가장 낮은 중앙값(1,187 ms, 5,587 ms)은 처음 근거보다 작습니다. 그래서 값은 바꾸지 않았습니다.

| 항목 | 처음 근거 | 변경 후 bench 중앙값(1·2·3회차) | 예산 | 기준 commit `f678705f` |
|---|---|---|---:|---|
| `cold_open_10k_ms` | 1,234 ms(변경 전 build, 1회) | 1,523 / 2,436 / 1,187 ms | 2,000 | 1,234 ms |
| `warm_open_10k_ms` | 31\~37 ms(변경 후) | 29.8 / 38.7 / 108.3 ms | 60 | 54\~108 ms |
| `save_edit_10k_ms` | 634\~658 ms(변경 후, scratch harness) | 694 / 1,648 / 687 ms | 1,000 | 753\~817 ms(부하 약 11) |
| `cold_open_50k_ms` | 6,164 ms(변경 전 build, 1회), 점검 기록 6,327\~6,667 ms | 7,421 / 8,219 / 5,587 ms | 9,000 | 6,164 ms |
| `warm_open_50k_ms` | 159\~170 ms(변경 후) | 359.0 / 210.5 / 219.6 ms | 250 | 262\~311 ms(넘음) |
| `save_edit_50k_ms` | 반복 중앙값 3,579\~3,955 ms(변경 후, 부하 12\~28) | 5,722 / 3,089 / 3,451 ms | 6,000 | 같은 부하 중앙값 5,011\~5,510 ms |

- 세 번 모두 한 항목 이상이 예산을 넘어 bench가 실패했습니다(1회차 `warm_open_50k_ms` 359 ms, 2회차 `cold_open_10k_ms`
  2,436 ms·`save_edit_10k_ms` 1,648 ms, 3회차 `warm_open_10k_ms` 108 ms). 같은 build의 같은 항목 중앙값이 회차마다 1.5\~3.6배
  달랐습니다. 판정은 부하가 낮은 기계(REF-MAC)에서 해야 합니다. 통과하도록 값을 늘리지 않았습니다(`warm_open_50k_ms`를
  늘리면 해시 변경 전 기준 commit도 통과합니다).
- 기준 commit은 따뜻한 열기 50,000(262\~311 ms)이 예산 250 ms를 넘습니다. 해시 변경 전 경로라 넘는 것이 맞습니다.
- 차가운 열기는 디스크 쓰기(cache 다시 만들기)가 커서 다른 작업과 디스크를 나눠 쓰면 크게 흔들렸습니다. 부하 12\~28에서
  변경 전·후를 번갈아 잰 차가운 열기는 10,000 node 2.6\~4.9 s, 50,000 node 14.1\~33.5 s였습니다.
- 변경 후 bench 세 번의 의미 Git status는 synthetic 10,000 1.0\~2.6 s, 50,000 3.7\~9.8 s, one-view 10,000 1.1\~2.6 s였습니다.
- RSS는 문서마다 새 프로세스에서 잰 그 문서만의 값입니다(측정 시작 약 6.2 MiB). synthetic 10,000은 차가운 열기 뒤
  104\~109 MiB, status 뒤 196\~199 MiB, 50,000은 차가운 열기 뒤 509\~606 MiB, 저장 뒤 671\~780 MiB, status 뒤
  1,006\~1,057 MiB, one-view 10,000은 차가운 열기 뒤 93\~95 MiB, status 뒤 153\~155 MiB였습니다. 이전 bench는 세 문서를
  한 프로세스에서 차례로 재어, one-view의 차가운 열기 뒤 RSS가 50,000 문서 뒤의 값을 이어받은 795 MiB였습니다.
  status·RSS는 기록만 하고 예산을 두지 않습니다.
- ADR-0072 점유 측정을 텍스트 원본 모양으로 다시 잰 값은 ADR-0072 개정 절에 있습니다(writer 쓰기 2,000 Frame 770\~1,046 ms,
  20,000 Frame 2,256\~3,790 ms. chunk 전용 값 37\~42 ms·376\~384 ms보다 큼).

## Security

- 결과 JSON·bench JSON에는 닫힌 이름과 숫자만 들어갑니다. 경로·문서 이름·내용을 담지 않습니다(결과 key privacy 시험).
- bench는 임시 폴더에 프로젝트를 만들고, 신뢰 등록은 cargo 시험 실행의 사용자 데이터 위치(ADR-0028 개정
  2026-11-30)에만 씁니다.

## Migration

- 재생 파일은 그대로 쓸 수 있습니다. 새 fixture·시나리오는 `record`·`record-suite`로 새로 기록합니다.
- 결과 JSON v2를 읽는 도구는 없으므로 옮길 데이터가 없습니다.

## 개정(2026-12-01, 교차 검토 보완: 합친 build의 값)

교차 검토가 통합본(374059e2) release로 다시 쟀습니다(Apple M3 Max 14코어, 5초마다 기록한 1분 load average 3.75\~9.25, 대부분
4\~7, REF-MAC 판정 아님). 위 표와 Consequences의 수치는 증분 저장(ADR-0150)·cache 검증(ADR-0152)·scene 증분(ADR-0155)을 합치기
전 build를 높은 부하(load 11\~31)에서 잰 값입니다.

### 열기·저장 예산을 합친 build 값으로 다시 정함

`text_source_io_stays_within_budget`를 세 번 돌린 중앙값(load 4.1\~8.1, 위반은 세 번 모두 없음)과 새 예산입니다. 같은 1.5배
원칙(가장 큰 회차 중앙값의 1.5배를 10 ms 단위로 올림)이고 최종 값은 REF-MAC에서 다시 정합니다. 옛 예산은 이 값의 1.4\~19배라
회귀를 거의 잡지 못했습니다.

| 항목 | 회차별 중앙값(ms) | 옛 예산 | 새 예산 |
|---|---|---:|---:|
| `cold_open_10k_ms` | 581.4 / 635.0 / 632.0 | 2,000 | 960 |
| `warm_open_10k_ms` | 34.5 / 35.3 / 37.2 | 60 | 60 |
| `save_edit_10k_ms` | 129.1 / 124.5 / 157.1 | 1,000 | 240 |
| `cold_open_50k_ms` | 2,865 / 2,988 / 3,072 | 9,000 | 4,610 |
| `warm_open_50k_ms` | 188.8 / 178.0 / 176.8 | 250 | 290 |
| `save_edit_50k_ms` | 311.4 / 322.5 / 307.7 | 6,000 | 490 |
| `first_save_10k_ms`(새 항목) | 344.8\~367.4(첫 저장 하나) | — | 560 |
| `first_save_50k_ms`(새 항목) | 1,433\~1,556(첫 저장 하나) | — | 2,340 |

- `warm_open_50k_ms`는 1.5배 원칙으로 250에서 290으로 올렸습니다(옛 값은 이 build에서 여유 1.3\~1.4배).
- **첫 저장을 따로 판정합니다.** bench의 저장 반복 5회 가운데 첫 저장만 따로 느립니다. cache 없는 열기(차가운 열기) 뒤에는 저장
  기록이 없어 첫 저장이 전체 인코딩이기 때문입니다(ADR-0150 교차 검토 개정). 중앙값은 이 저장을 보지 않으므로 새 항목
  `first_save_10k_ms`·`first_save_50k_ms`는 측정의 첫 저장 하나를 판정합니다(reader `TextSourceIoItem::FirstSave*`, 첫 저장 <
  편집 저장인 값은 거부). 20만 node의 첫 저장은 synthetic 5,844 ms, one-view 6,175 ms였고(나머지 4회 0.9\~1.1 s) 예산 항목은
  두지 않습니다.
- 이번 보완에서 bench를 다시 돌리지는 않았습니다(값은 교차 검토 측정). 예산 reader·판정 코드의 시험은 debug로 돌렸습니다.

### 상호작용 값

| 측정(warm) | 합친 build(가시 2만, 5번) | 위 표·Consequences |
|---|---|---|
| hover | p50 2.71\~2.90 ms, p99 4.25\~4.73 ms | gate 위반 |
| select | p50 2.62\~3.26 ms, p99 3.59\~5.12 ms | gate 위반 |
| drag | p50 3.23\~3.43 ms, p99 4.64\~5.22 ms | gate 위반 |
| pan | p50 3.27\~3.48 ms, p99 4.37\~5.54 ms | p50 위반 |
| property-edit | p50 3.55\~4.16 ms, p99 5.6\~8.4 ms | p50 7.7 ms, p99 88.1 ms |

- Consequences의 "hover·select·drag가 위반으로 바뀌고 pan은 p50 위반이 새로 생깁니다"는 그 build의 결과입니다. 합친 build에서는
  p50·p95·p99가 모두 gate 안이고, 넘는 것은 가끔 나오는 최댓값(resize 10.3 ms, undo 16.0 ms 각 1회)뿐입니다.
- 20만 node(large-document, `--samples 200`, 2번) warm: pan·hover·drag p50 2.9\~4.3 ms. property-edit은 p50 4.67\~5.65 ms, p95
  145.9\~147.5 ms, p99 152.3\~155.7 ms이고 200개 가운데 51개가 10 ms를 넘습니다(큰 컨테이너 변환 단계, T3→T4 p99 151\~155 ms, 그중
  scene build p99 69.6\~72.0 ms, render graph p99 24.6\~25.3 ms). 위 표의 p95 3,235 ms에서 크게 줄었지만 §6.4 "단일 속성 변경 10 ms
  이하"는 여전히 넘습니다(원래 있던 문제, 회귀 아님). 큰 컨테이너 변환의 scene build(공간 인덱스 포함으로 추정)와 render graph 비용은
  후속 과제의 기준값입니다.
- cold 첫 event(각 cold 시나리오의 최댓값): 가시 2만 통합본 83.1\~99.1 ms(235e2191 build는 181.5\~205.8 ms), 20만 node 857\~1,093 ms.
  ADR-0154의 89\~107 ms와 같은 수준이고 상한 10 ms를 넘습니다(원래 있던 문제).
- setup event가 없는 warm 재생은 첫 frame의 render graph compile을 측정 첫 sample에 넣어, 20만 node에서 그 sample 하나가 9.72\~11.18 ms
  였습니다(setup이 있는 undo·redo 최댓값 4.46\~5.74 ms). 결정: warm(XVI.2.6)은 그리기 경로도 데운 상태입니다. 재생 runner는 setup
  event가 없는 warm 시나리오에서 측정 전에 frame 하나를 그리고 그 단계 기록(render graph·가시 후보 계산)을 버립니다. large-document는
  gate 대상 fixture가 아니라 판정에는 영향이 없고, 가시 2만 warm 시나리오의 최댓값만 낮아질 수 있습니다. 이 변경 뒤 재생 값은 다시
  재지 않았습니다.
- 위 "열기·저장 예산" 마지막 항목의 ADR-0072 텍스트 원본 쓰기 값(770\~1,046 ms·2,256\~3,790 ms)은 합친 build에서 99\~111 ms·
  141\~163 ms입니다(ADR-0072 교차 검토 개정).

## 개정(2026-12-01, 판정 범위와 측정 정리)

### 결정 3을 바꿈: `property-edit`는 required

ADR-0170 결정 2에 따라 §6.4 단일 속성 변경(`property-edit`)은 판정 밖 측정이 아니라 계약 시나리오(`LatencyScenario::CONTRACT`)이고
release gate가 warm·cold를 판정합니다. Alternatives의 "property-edit를 바로 required로 — 미선택"의 이유(큰 컨테이너 편집이 상한을 크게
넘음)는 gate fixture가 아닌 20만 node 문서의 일이었습니다. gate fixture(가시 2만)의 통합본 값은 위 교차 검토 개정 표에서 p50·p99가
기준 안이었습니다. 이어지지 않은 세 시나리오는 이제 `no_samples`가 아니라 `not_connected`이고, 측정한 시나리오가 모두 기준 안이면
gate는 판정 보류(종료 코드 69, 통과 아님)입니다(ADR-0170 결정 1). cold 정의도 ADR-0170 결정 3으로 바뀌었습니다.

### Consequences 보완: 스트리밍 부하 gate에도 culling이 들어감

Consequences는 replay gate 판정이 바뀌는 점만 적었습니다. `cargo xtask release-streaming-gate`도 같은 runner(`run_replay`)를 기본
fixture(`visible-nodes` 20,000)로 돌리므로, 결정 4의 가시 후보 계산이 그 gate의 release gate 판정과 Hover·Select의 §6.4 상한
(`hover_limit_us` 8 ms) 판정에도 들어갑니다(ADR-0144 개정). `--scenario hover`를 세 build로 번갈아 두 번씩 돌렸습니다(부하 대역은 같은
실행 파일, `chat`·`raw` 두 모드, load average 18.7\~20.7).

| build | hover p50(µs, chat·raw) | hover 최댓값(µs, chat·raw) | 위반 수(인터랙션 계약 / §6.4 hover 상한 / UI 점유) |
|---|---|---|---|
| `f678705f`(culling 전) 1·2회 | 277·286, 274·270 | 2,897·2,555, 1,762·1,909 | 0/0/2, 0/0/2 |
| `58976e04`(통합본) 1·2회 | 4,528·4,366, 3,147·3,517 | 12,568·10,546, 5,466·16,900 | 2/2/2, 1/1/2 |
| 이 작업(ADR-0170) 1·2회 | 4,260·4,893, 3,530·3,347 | 6,479·21,193, 51,170·12,891 | 3/1/2, 4/2/2 |

- culling 전 build의 위반은 UI 스레드 단일 점유(2 ms)뿐이었고, culling 뒤에는 hover의 인터랙션 계약(최댓값·p95·p99)과 §6.4 hover
  상한 위반이 대부분의 측정에서 새로 생깁니다. hover p50이 0.27 ms에서 3.1\~4.9 ms로 오른 몫은 가시 후보 계산입니다. 이 작업과
  통합본의 차이는 부하 흔들림 범위입니다(이 작업은 hover warm 경로를 바꾸지 않았음).
- UI 스레드 단일 점유 위반은 세 build 모두 있고, ADR-0144 Consequences의 관찰과 같습니다.

### culling 표의 변경 전 build

위 "culling" 첫 문단의 "원래 checkout `main` = `f678705f`의 release build"는 build 기록으로 확인하지 못한 단정입니다. 그 실행
파일은 지워져 다시 확인할 수 없습니다. 확인한 사실은 결과 schema가 v2이고 가시 후보 진단이 없는 culling 전 build라는 점까지입니다.
그래서 `f678705f`를 깨끗한 소스(`git archive f678705f`)로 release build해, 통합본 xtask가 `record-suite`로 만든 같은 재생 파일(기본
fixture, warm 1,000 sample)을 통합본 build와 번갈아 두 번 돌렸습니다(load average 33\~39, 판정 근거 아님).

| 시나리오 | `f678705f` p50(ms, 두 번) | 통합본 `58976e04` p50(ms, 두 번) | 통합본 가시 후보 계산 p99(ms, 두 번) |
|---|---|---|---|
| hover | 0.28 · 0.28 | 3.64 · 8.10 | 13.2 · 50.0 |
| select | 0.29 · 0.28 | 7.89 · 5.12 | 75.8 · 46.1 |
| pan | 1.65 · 1.45 | 5.58 · 12.05 | 19.5 · 83.1 |
| drag | 1.14 · 0.93 | 5.66 · 12.46 | 44.4 · 67.0 |

- 확인한 `f678705f` build의 p50은 위 표의 "변경 전" p50(hover 0.26·0.27, select 0.27·0.27, pan 1.31·1.34, drag 0.84·0.74 ms)과
  가깝습니다(pan·drag는 이번 부하에서 조금 높음). 통합본은 culling 말고도 scene 증분·render graph 재사용이 함께 바뀐 build라, 이 표의 차이를 culling 몫만으로 읽지
  않습니다. culling 몫은 진단 줄의 가시 후보 계산 p99로 봅니다. 높은 부하에서 p99·최댓값은 몇 배씩 흔들려 적지 않습니다.

### 통합본 release로 다시 잰 값

- **warm 재생(`0adabe7d` 뒤, setup이 없는 warm은 측정 전 frame 하나를 그림).** 통합본으로 판정 sample 20개짜리 `hover`·`drag`·`undo`
  warm을 다섯 번 돌린 최댓값은 hover 3.8\~4.9 ms, drag 5.1\~7.1 ms, undo 4.3\~5.2 ms였습니다(load average 12.4\~16.4). 20만 node
  fixture와 1,000 sample 전체는 부하(24\~39) 때문에 다시 판정하지 않았습니다.
- **열기·저장 bench(`12672508`의 예산과 첫 저장 판정).** 통합본 release로 두 번 돌렸고(load average 23.2\~41.4) 두 번 모두 예산을
  넘었습니다(1회차 `cold_open_50k_ms` 4,636·`warm_open_50k_ms` 494·`save_edit_50k_ms` 1,249·`first_save_50k_ms` 6,489 ms, 2회차
  `warm_open_50k_ms` 699·`save_edit_50k_ms` 789·`first_save_10k_ms` 671·`first_save_50k_ms` 4,134 ms). 이 작업 build로 두 번 더 돌린 값은
  1회차(load 30.0\~38.1) 일곱 항목 초과, 2회차(load 27.8\~38.1) 위반 없음이었습니다. 같은 build의 같은 항목이 회차마다 1.5\~4배
  흔들려 예산 판정은 여전히 부하가 낮은 기계(REF-MAC) 몫입니다. 예산 값은 바꾸지 않았습니다.
- **의미 내용 문서(ADR-0170 결정 6).** 이 작업 build의 `semantic-10000`(원본 85개 파일, 7.44 MB)은 두 번의 중앙값이 차가운 열기
  760.2·759.3 ms, 따뜻한 열기 47.7·97.7 ms, 편집 저장 182.7·229.1 ms, 첫 저장 2,374·1,176 ms였습니다. 같은 실행의 `synthetic-10000`
  (83개 파일, 7.20 MB)은 926.9·775.2, 79.1·45.1, 692.9·170.8, 1,234·514 ms였습니다. 이 부하에서는 두 문서의 차이가 흔들림보다
  작아 식 문장 비용을 따로 말할 수 없습니다. 기록만 하고 판정하지 않습니다.
- **apply 반영(`1a4e2d58` 뒤, ADR-0072 교차 검토 개정이 debug로만 잰 값).** 통합본 release로
  `app::autosave::tests::measure_document_thread_occupancy`를 두 번 돌렸습니다(load average 31.0\~38.4). document thread의 apply(저장
  결과 반영)는 Frame 2,000에서 0.028\~0.082 ms, 20,000에서 0.023\~0.097 ms였습니다. 같은 측정의 capture는 20,000에서 4.40\~8.73 ms로
  2 ms 점유 예산을 넘습니다(원래 있던 문제, 교차 검토 항목 36). 이 값의 ADR-0072 반영은 그 ADR을 고치는 작업이 합니다.
