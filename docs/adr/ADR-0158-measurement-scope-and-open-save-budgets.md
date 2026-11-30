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
     씁니다.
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
   넣거나 지운 뒤에도 공간 인덱스를 갱신합니다(이전에는 확정 뒤에만 갱신). 진단 출력(표준 오류)에 가시 후보 계산 p99와
   마지막 frame의 가시 후보 수를 적습니다.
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
   합니다. 이 bench는 synthetic 10,000·50,000과 한 View 문서(one-view, 10,000 node)를 앱 창 session으로 열고 저장하며,
   의미 Git status 시간과 단계 뒤 RSS도 남깁니다. 모든 열기가 텍스트 원본 경로인지(`chunk_only_reason() == None`, 계획
   `FromText`·`Cache`) 확인합니다. 값과 근거는 Performance 절에 적습니다.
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
- culling을 넣은 뒤 가시 node 20,000 fixture의 warm 시나리오는 frame마다 가시 후보 계산(후보 약 17,800개)이 더해져
  p50이 크게 올랐습니다. 이는 runner의 결함이 아니라 지금 culling·render graph 경로의 비용입니다. 이 비용과 문서 전체에
  비례하는 render graph 순회, 큰 컨테이너 편집 비용은 엔진 쪽 과제로 남습니다.
- Text Edit·Token Propagation·Component Update는 여전히 엔진 경로가 이어지지 않아 sample이 0개이고 release gate가
  실패합니다(ADR-0096 그대로).
- 열기·저장 회귀가 예산 절과 bench로 판정됩니다. 예산은 잠정 값이고 REF-MAC(M1 16GB)에서 다시 정합니다.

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

| 시나리오(warm, 가시 20,000) | 변경 전 p50(두 번) | 변경 후 p50(두 번) |
|---|---:|---:|
| hover | 0.26 / 0.28 ms | 5.60 / 5.67 ms |
| pan | 1.33 / 1.46 ms | 5.42 / 5.84 ms |
| drag | 0.72 / 0.79 ms | 8.41 / 5.86 ms |
| select | 0.27 / 0.29 ms | 5.09 / 5.38 ms |

가시 후보 계산 하나의 p99는 4.3\~17.6 ms(후보 17,796개 가운데 가시 16,953개)였습니다. 늘어난 시간은 대부분 이 계산과,
가시 후보 목록을 받은 render graph compile입니다.

### 새 fixture와 property-edit

| 측정 | 값 |
|---|---|
| visible-nodes 20,000 property-edit warm / cold | p50 7.7 / 7.3 ms, p99 88.1 / 28.4 ms, T2→T3 p99 43.6 / 11.5 ms |
| deep-document 64, warm 시나리오 | pan·hover·select·drag·resize·rotate p99 0.17\~0.59 ms, undo p99 4.5 ms, variant-change p99 31.6 ms |
| deep-document 64 property-edit warm(가장 깊은 Frame 크기 포함) | p50 0.71 ms, p99 1.00 ms |
| large-document 200,000, warm | pan p50 18.8 ms, hover p50 7.0 ms, drag p50 10.0 ms |
| large-document 200,000 property-edit warm(200단계) | p50 18.2 ms, p95 3,235 ms(자손 약 179,000개 컨테이너 변환 단계), T2→T3 p99 3,066 ms |

### 열기·저장 예산

예산은 같은 기계에서 잰 값의 약 1.5배를 올림한 잠정 회귀 상한입니다. 값은 같은 열기·저장 경로(`ProjectWindowSession::load`,
이름 하나 바꾼 뒤 `save_now`)를 저장소 밖 scratch harness와 이 bench로 잰 것이고, 가능한 한 부하가 낮을 때(load average 약
11) 잰 값을 썼습니다. 해시 변경(ADR-0157)을 넣은 build가 기준입니다.

| 항목 | 근거로 쓴 값 | 예산 | 기준 commit `f678705f` |
|---|---|---:|---|
| `cold_open_10k_ms` | 1,234 ms(변경 전 build, 부하 약 11. 해시는 차가운 열기의 작은 몫) | 2,000 | 1,234 ms |
| `warm_open_10k_ms` | 31\~37 ms(변경 후, 부하 11\~30) | 60 | 54\~108 ms |
| `save_edit_10k_ms` | 634\~658 ms(변경 후, 부하 약 11) | 1,000 | 753\~817 ms(부하 약 11) |
| `cold_open_50k_ms` | 6,164 ms(변경 전 build, 부하 약 11), 점검 기록 6,327\~6,667 ms | 9,000 | 6,164 ms |
| `warm_open_50k_ms` | 159\~170 ms(변경 후, 부하 약 11) | 250 | 262\~311 ms(넘음) |
| `save_edit_50k_ms` | 반복 중앙값 3,579\~3,955 ms(변경 후, 부하 12\~28) | 6,000 | 같은 부하 중앙값 5,011\~5,510 ms |

- 기준 commit은 따뜻한 열기 50,000(262\~311 ms)이 예산 250 ms를 넘습니다. 해시 변경 전 경로라 넘는 것이 맞고, 통과하도록
  값을 늘리지 않았습니다.
- 차가운 열기는 디스크 쓰기(cache 다시 만들기)가 커서 다른 작업과 디스크를 나눠 쓰면 크게 흔들렸습니다. 부하 12\~28에서
  변경 전·후를 번갈아 잰 차가운 열기는 10,000 node 2.6\~4.9 s, 50,000 node 14.1\~33.5 s였습니다.
- 부하가 아주 높을 때(load average 30\~46) 이 bench(`--ignored`)를 돌리면 synthetic 10,000 저장 중앙값 1,730 ms, 50,000
  차가운 열기 20.5 s, 따뜻한 열기 507 ms가 예산을 넘어 실패했습니다. 판정은 부하가 낮은 기계(REF-MAC)에서 해야 합니다.
- 같은 고부하 실행의 의미 Git status는 10,000 node 2.0 s, 50,000 node 12.6\~14.1 s, one-view 10,000 node 2.5\~3.2 s였고,
  단계 뒤 RSS는 50,000 node 저장 뒤 약 900 MB였습니다. status·RSS는 기록만 하고 예산을 두지 않습니다.
- ADR-0072 점유 측정을 텍스트 원본 모양으로 다시 잰 값은 ADR-0072 개정 절에 있습니다(writer 쓰기 2,000 Frame 770\~1,046 ms,
  20,000 Frame 2,256\~3,790 ms. chunk 전용 값 37\~42 ms·376\~384 ms보다 큼).

## Security

- 결과 JSON·bench JSON에는 닫힌 이름과 숫자만 들어갑니다. 경로·문서 이름·내용을 담지 않습니다(결과 key privacy 시험).
- bench는 임시 폴더에 프로젝트를 만들고, 신뢰 등록은 cargo 시험 실행의 사용자 데이터 위치(ADR-0028 개정
  2026-11-30)에만 씁니다.

## Migration

- 재생 파일은 그대로 쓸 수 있습니다. 새 fixture·시나리오는 `record`·`record-suite`로 새로 기록합니다.
- 결과 JSON v2를 읽는 도구는 없으므로 옮길 데이터가 없습니다.
