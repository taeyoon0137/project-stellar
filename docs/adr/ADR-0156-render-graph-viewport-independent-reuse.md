# ADR-0156: render graph의 viewport 독립 재사용과 frame plan 재사용

## Status

Accepted (2026-12-01, lane render-reuse 구현 기록). ADR-0090 결정 2·4·5와 Consequences의 Pan·Zoom 미룸을 개정합니다
(ADR-0090 개정 절).

## Context

ADR-0090은 render graph를 증분으로 compile하게 했습니다. 다만 구간(segment)은 frame 문맥(viewport 크기, world → device
변환, 가시 후보 목록, 효과 경계 방식, clip capability)이 직전 frame과 bit 단위로 같을 때만 다시 썼습니다. Pan·Zoom은 frame마다
viewport가 바뀌므로 매 frame 전체 compile이었습니다. ADR-0090은 이 비용을 알았고, viewport에 독립인 draw 표현(ADR-0090
대안 1)을 Metal 경로 재설계로 미뤘습니다.

점검에서 확인한 문제는 세 가지입니다(2만 가시 node fixture, `cargo xtask replay` 재생 입력, release).

- **Pan·Zoom이 단계 상한을 넘음.** pan warm의 render graph 구간이 p50 1.21ms, p99 1.69\~1.93ms였습니다. 1,002 frame 중
  1,000 frame에서 문맥이 바뀌어 매번 19,501 node를 방문했습니다. 아키텍처 §6.2 Render Graph 상한은 1.25ms입니다.
- **기록 frame이 draw를 subtree마다 복사함.** 구간을 남길 때 자식 있는 subtree마다 자기 draw 구간을 따로 복사했습니다.
  Drag·Undo는 root가 매 frame 새 `Arc`라 root 구간(draw 약 1.6만 개)을 매 frame 복사했고, 다음 frame에서 쓰이지 않아
  버렸습니다. undo 프로파일에서 compile 표본의 약 12%였습니다.
- **scene과 문맥이 그대로인 frame도 다시 compile함.** Hover·선택처럼 scene이 바뀌지 않는 frame도 draw 1.6만 개의 순위
  매기기·정렬·효과·batching을 다시 했습니다(hover warm render p50 241µs).

제약은 다음과 같습니다.

- 결과(`FramePlan`)는 같은 입력의 한 번짜리 compile(`compile_frame`)과 모든 값이 같아야 합니다. 그래서 golden·적합성
  fixture는 바뀌지 않습니다.
- renderer backend 계약과 Metal·Swift 코드는 바꾸지 않습니다.

## Decision

1. **viewport 독립 표현은 compiler 안에 둡니다.** backend가 받는 plan은 지금처럼 device 값(clip 계획, opaque 분류)을 담습니다.
   compiler는 draw 후보(`Slot`)를 두 부분으로 나눠 기억합니다.
   - viewport와 무관한 값: node, target 안 접힌 opacity·blend, opaque 모양 조건(모서리 없는 사각형, 맨 위 불투명 fill,
     stroke·shadow·합성 효과·접힌 효과 없음).
   - 마지막으로 정한 viewport의 값: 가시 후보 포함 여부와 clip 계획, opaque 분류(device pixel 정렬과 scissor 정확 여부).
   지금 그리지 않는 후보(가시 후보 밖, clip이 `Culled`)도 구간에 남깁니다. viewport가 바뀌면 그릴 수 있기 때문입니다.
2. **문맥과 보기 상태를 나눕니다.**
   - 문맥: 효과 경계 방식, clip capability. 바뀌면 모든 재사용 상태를 버리고 전체 compile합니다.
   - 보기 상태: viewport 크기, world → device 변환, 가시 후보 목록. 바뀌면 세대(epoch)를 올립니다. 이전 세대에 정한 구간을
     재사용할 때 그 안 draw 후보의 viewport 값만 다시 정합니다. 처음 compile과 같은 함수(`resolve_slot`)를 씁니다.
   - 가시 후보 목록이 있으면, 이전 세대에 정한 구간 중 subtree z 범위(`z..=last_z`)에 가시 후보가 하나도 없는 구간은 그 안
     draw 후보를 하나씩 다시 정하지 않고 그리는 것 0으로 정합니다. subtree 안 node의 z는 모두 그 범위 안에 있으므로(scene
     z-order 불변식) `resolve_slot`을 하나씩 부른 결과와 같습니다. 건너뛴 구간 안 값은 이전 세대 그대로 남지만, 그리는 것이
     0인 구간은 펼치지 않고 다음 세대에는 다시 정하므로 읽히지 않습니다. 범위 조회는 z 오름차순 가시 후보 목록
     (`visible_candidates` 결과는 복사하지 않음)에서 앞 조회 위치부터 이어 찾습니다. 구간을 paint 순서로 묻기 때문입니다.
     건너뛴 draw 후보는 `refreshed_draws`에 세지 않습니다.
   - 효과 경계 결정(XI.4.4) 재사용은 viewport와 가시 후보에 기대므로 세대가 바뀌면 버립니다. 효과 node 경로는 지금처럼
     frame마다 node 단위로 걷습니다.
   - 한 번짜리 compile이 아니면 모든 frame에서 구간을 남깁니다. 문맥이 바뀐 뒤 첫 frame은 전체 compile이고, 두 번째 frame부터
     재사용합니다(ADR-0090은 세 번째 frame부터였음).
3. **구간은 복사 없이 남깁니다.** 구간(`Piece`)은 arena에 둡니다. subtree가 끝나면 그 subtree가 target에 쌓은 항목을 새
   구간으로 옮기고(복사 없음), 그 자리에 구간 하나를 둡니다. 바깥 구간은 안쪽 구간을 index로 가리킵니다. 그래서 draw 후보
   하나는 가장 안쪽 구간 하나에만 있고, 상태는 draw 후보 수에 비례합니다(subtree 깊이와 무관). key는 ADR-0090과 같은
   `(subtree root 주소, clip 시작 depth, 접은 opacity bit, blend)`입니다.
   - 정리: frame마다 이번 결과가 가리키는 구간(최상위 구간과 그 안쪽 구간)만 남깁니다. 새 구간이 없고 최상위 구간도 직전과
     같으면 정리를 건너뜁니다(남는 구간이 같음).
   - 바뀌지 않은 바깥 subtree를 재사용한 frame에도 안쪽 구간이 남으므로, 그 뒤 바깥 node가 바뀐 첫 frame도 안쪽 subtree를
     재사용합니다.
4. **출력.** compile 끝에 target마다 항목과 구간을 paint 순서로 펼쳐 순위(`depth`)를 매깁니다. main target은 opaque와
   transparent로 바로 나눠 받습니다. 둘 다 순위 오름차순으로 쌓이므로 opaque만 뒤집습니다. 순위가 모두 달라 전의 정렬과
   결과가 같습니다.
5. **frame plan 재사용.** scene 최상위 node(같은 `Arc`), 보기 상태, 문맥, surface format, clear 색이 모두 직전 compile과
   같으면 직전 plan을 그대로 돌려줍니다. 그래서 `FrameCompiler::compile`은 `Arc<FramePlan>`을 돌려줍니다. graph trace
   (`compile_frame_traced_with`)는 같은 plan·같은 surface의 batch도 다시 씁니다. trace의 개수 값은 그대로이고 CPU 시간만
   줄어듭니다.
6. **clip 분석을 frame마다 싸게 합니다(결과는 같음).** viewport가 바뀌면 clip stack마다 device 값을 다시 계산해야 하므로
   그 비용을 줄입니다.
   - 경로 memo: compile은 node를 paint 순서(pre-order)로 묻습니다. 가장 최근에 물은 stack의 바깥 → 안 prefix 분석을 경로로
     남기고, 새 stack은 같은 depth의 저장소 주소가 같은 가장 깊은 prefix 뒤의 clip만 더 분석합니다. 같은 depth의 저장소가
     같으면 그 바깥 prefix도 모두 같습니다(구조 공유 목록). 순서가 어긋난 조회는 공통 prefix가 짧아 더 분석할 뿐 결과는
     같습니다. clip 시작 depth마다 경로를 하나씩(최대 4개) 둡니다. 표 조회·삽입이 없습니다. stack 깊이 상한(32)은 그대로이고
     넘으면 바로 분석합니다.
   - 최근 결정 4개를 기억합니다(형제는 같은 stack을, 부모와 자식은 번갈아 두 stack을 묻습니다).
   - 복합 clip 목록(`ClipAnalysis::complex`)은 넷까지 할당 없이 담는 `ComplexClips`입니다.
   - 바로 앞 결정과 같은 복합 clip index 목록은 같은 `Arc<[usize]>`를 씁니다. 값이 같으므로 결정도 같습니다.
   - clip bounds 변환은 scene의 `Aabb::transformed`·`clip_shape_world_bounds`와 같은 계산(같은 꼭짓점 순서·변환·합집합)을
     목록 할당 없이 합니다. 같음은 시험으로 확인합니다.
7. **재사용 집계.** `CompileReuse`에 `refreshed_draws`(viewport 값을 다시 정한 draw 후보 수), `view_changed`, `reused_plan`을
   더합니다. `context_changed`는 이제 효과 경계 방식·clip capability가 바뀐 frame(또는 첫 frame)만 뜻합니다.

## Alternatives

- **ADR-0090 대안 1(draw를 world 좌표로 두고 viewport는 GPU uniform으로만 적용):** opaque 분류, scissor 결정, layer 접기의
  pixel 영역 판정이 device 좌표에서 정해지므로 plan의 의미와 backend 계약이 바뀝니다. golden·적합성 fixture를 다시
  판정해야 하고 Metal 경로를 다시 설계해야 합니다. 이번 결정은 backend 계약과 그리는 결과를 바꾸지 않는 범위로 정했으므로,
  대안 1은 이 비용 때문에 계속 미룹니다. 단계 상한을 맞춰서 필요 없어진 것이 아닙니다. compiler 안 재사용으로는 viewport가
  바뀐 frame마다 draw 수와 mask pass 수에 비례하는 일이 남고, 복합 clip이 많은 scene에서는 p50도 상한을 넘는 경우가
  있습니다(Performance). Pan·Zoom 상한을 맞추려면 이 대안을 다시 판단해야 합니다.
- **구간마다 world bounds를 남기고 viewport와 겹치지 않으면 건너뜀(검토 제안):** 가시 후보 목록이 없으면 compile은 화면
  밖 draw도 clip으로 잘리지 않는 한 plan에 넣습니다(GPU가 자름). bounds만으로 건너뛰면 한 번짜리 compile과 결과가 달라지므로,
  결과가 같음을 보일 수 있는 가시 후보 목록의 z 범위만 씁니다.
- **정수 pixel 이동이면 이전 결과를 평행 이동:** f32 계산이 평행 이동에 대해 bit 단위로 같지 않아 탈락했습니다(ADR-0090과
  같음).
- **frame draw 버퍼를 `Arc`로 공유하고 구간은 (버퍼, 범위)만 저장(점검 제안 1):** 재사용한 구간이 이전 frame 버퍼를 붙잡으므로
  frame마다 다른 subtree가 바뀌면 여러 세대의 버퍼가 함께 남습니다. 새 버퍼로 옮기려면 결국 복사해야 합니다. 구간끼리
  index로 가리키는 방식은 복사도, 세대 누적도 없어서 이쪽을 택했습니다.
- **연속으로 바뀐 경로는 저장하지 않음(점검 제안 2):** 추측 규칙이라 drag가 끝난 뒤에도 root를 다시 저장해야 하는 등 경계가
  생기고, 다른 frame의 깊이별 복사는 그대로 남아 탈락했습니다.
- **clip 분석 표(주소 → 분석)를 유지하고 크기만 미리 잡기:** 측정에서 표 조회·삽입과 항목 복제·할당이 clip 비용의 대부분이었습니다.
  경로 memo는 같은 결과를 표 없이 냅니다.

## Consequences

- Pan·Zoom frame은 node를 다시 걷지 않습니다(2만 node fixture에서 방문 node 1개, root 구간 재사용). 대신 draw 후보 약 1.6만
  개의 clip·분류와 clip stack 약 3,900개의 분석을 frame마다 다시 합니다.
- Drag·Undo frame은 바뀐 경로의 구간만 새로 만들고, root 구간이 draw를 복사하지 않습니다.
- Hover·선택처럼 scene과 입력이 같은 frame은 plan과 batch를 다시 쓰고 compile하지 않습니다.
- viewport가 바뀐 frame은 plan을 새로 만듭니다. 그래서 draw 수에 비례하는 일(draw 후보의 viewport 값 다시 정하기, 출력 draw
  만들기, 효과 항목, batching, 직전 plan 해제)과 mask pass 수에 비례하는 일(복합 clip의 mask pass와 render graph compile)이
  frame마다 남습니다. 복합 clip이 많은 scene에서는 이 일이 비용을 정하므로, 증분 Pan이 같은 입력의 한 번짜리 compile보다
  빠르지 않았습니다(Performance의 card scene).
- Pan·Zoom이 §6.2 Render Graph 상한을 넘는 문제는 이 결정으로 다 풀리지 않았습니다. 재생 고정 입력에서 p50은 목표 안이지만
  p99는 판정하지 못했고, 복합 clip이 많은 scene은 p50도 상한을 넘는 경우가 있습니다.
- 구간은 지금 그리지 않는 draw 후보(가시 후보 밖, clip `Culled`)도 담습니다. 상태는 숨김이 아닌 내용 node 수에 비례합니다.
  viewport가 바뀐 frame은 가시 후보와 z 범위가 겹치는 구간의 후보를 모두 다시 정하고, 겹치지 않는 구간은 건너뜁니다. 겹치는
  구간 안의 화면 밖 후보는 하나씩 봅니다. 가시 후보 목록이 없으면 겹침을 알 수 없으므로 재사용한 구간의 후보 전체를 다시
  정합니다(이전 전체 compile도 node 전체를 걸었음).
- 앱 render thread는 아직 `FrameCompiler`를 쓰지 않습니다(ADR-0090 결정 7, UI 재설계 때 연결). 이번 측정은 core replay입니다.

## Compatibility

- 저장 포맷, C ABI, FFI 헤더, Metal·Swift 코드는 바뀌지 않습니다.
- 공개 API(renderer-core):
  - `FrameCompiler::compile`이 `Arc<FramePlan>`을 돌려줍니다.
  - `graph_trace::CompiledFrame`의 `plan`은 `Arc<FramePlan>`, `batches`는 `Arc<[PassBatches]>`입니다.
  - `CompileReuse`에 `refreshed_draws`, `view_changed`, `reused_plan` field를 더합니다.
  - `ClipAnalysis::complex`의 타입이 `Vec<ComplexClip>`에서 `ComplexClips`(slice로 보는 목록)로 바뀝니다.
  - renderer-core 밖 사용처는 replay runner(`compile_frame_traced_with` 결과를 쓰지 않음)뿐이라 바꿀 코드가 없습니다.
- `compile_frame`, `compile_frame_traced`, `plan_clip`, `analyze_clip`, `decide_clip`의 결과는 바뀌지 않습니다.

## Performance

측정 장비는 개발 장비(Apple M3 Max, 14 core, 36GB)입니다. 다른 작업 11개가 동시에 build해 load average가 27\~44였습니다.
이전 build(f678705f)와 이번 build를 같은 명령으로 번갈아 3회씩 쟀습니다. fixture는 2만 가시 node(seed 1)이고, 재생 입력은
점검에서 만든 파일(scenario마다 1,000 event 이상)을 그대로 썼습니다. 기준 장비(M1 16GB) 판정이 아닙니다.

상호작용 지연(T0 → T5, `cargo xtask replay run`, release, 결과 JSON의 p50):

| scenario | 이전 p50(3회) | 이후 p50(3회) |
|---|---:|---:|
| Pan warm | 1.36 · 1.36 · 1.51ms | 0.60 · 0.58 · 0.63ms |
| Zoom warm | 1.37 · 1.30 · 1.38ms | 0.57 · 0.54 · 0.58ms |
| Pan cold | 1.62 · 1.49 · 1.43ms | 0.60 · 0.59 · 0.65ms |
| Zoom cold | 1.31 · 1.32 · 1.37ms | 0.55 · 0.54 · 0.59ms |
| Drag warm | 0.82 · 0.83 · 1.04ms | 0.52 · 0.56 · 0.66ms |
| Undo warm | 1.11 · 0.98 · 1.58ms | 0.73 · 0.65 · 0.77ms |
| Hover warm | 279 · 276 · 281µs | 2.0 · 2.3 · 2.0µs |

- 마지막 scene semantic hash는 이전·이후 모두 같습니다(Drag `9e5843cf…`, 나머지 `987bdd63…`).
- 결과 JSON의 p99(Hover 제외)는 이전 3.5\~75ms, 이후 3.7\~48ms로 회차마다 크게 흔들렸습니다. 이 부하에서는 선점이 p99를 정하므로
  판정에 쓰지 않습니다.

render graph 구간만(replay runner 사본에 compile·batching 앞뒤 시각을 더한 점검 도구, thread QoS user-interactive, thread
CPU 시간, frame당):

| scenario | 이전 p50 | 이후 p50 | 이전 p95 | 이후 p95 | 이전 p99 | 이후 p99 |
|---|---:|---:|---:|---:|---:|---:|
| Pan warm | 1.31\~1.38ms | 0.58\~0.63ms | 1.73\~3.20ms | 1.44\~1.76ms | 2.18\~3.70ms | 1.92\~2.22ms |
| Zoom warm | 1.26\~1.39ms | 0.54\~0.56ms | 1.74\~1.88ms | 1.10\~1.54ms | 2.03\~2.82ms | 1.44\~1.90ms |
| Drag warm | 0.44\~0.53ms | 0.27\~0.33ms | 0.73\~1.41ms | 0.93\~1.25ms | 1.12\~1.82ms | 1.43\~1.62ms |
| Undo warm | 0.52\~0.61ms | 0.31\~0.32ms | 1.46\~1.89ms | 0.97\~1.20ms | 2.01\~2.25ms | 1.20\~1.70ms |
| Hover warm | 0.26\~0.27ms | 0.2\~0.3µs | 0.72\~0.83ms | 0.2\~0.4µs | 1.05\~1.14ms | 0.6\~1.7µs |

- Pan은 frame마다 19,501 node를 방문하고 1,002 frame 중 1,000 frame이 전체 compile이었습니다. 이후에는 root 구간 하나를
  재사용합니다(방문 1, 문맥 변경 1/1,002).
- §6.2 Render Graph 목표(0.75ms)·상한(1.25ms)과 비교하면, 이 재생 고정 입력(2만 가시 node, 가시 후보 목록 없음, clip
  capability X4·stencil)에서 Pan·Zoom의 p50만 목표 안입니다. p99는 위 표의 이후 값도 1.44\~2.22ms로 상한을 넘었고, 아래
  다시 잰 값에서도 회차마다 크게 흔들렸습니다. thread CPU 시간으로도 p50의 2\~3배로 퍼져 부하 영향이 크다고 보지만, 이
  장비·부하에서는 p99 상한 판정을 하지 못했습니다. 조용한 장비와 기준 장비에서 다시 재야 합니다.
- 이 입력의 결과를 다른 scene으로 넓히지 않습니다. 복합 clip이 많은 scene은 아래처럼 p50도 상한을 넘는 경우가 있습니다.
- 이후 Pan frame의 표본 분포(`sample`): clip 계획·분류 다시 정하기 약 40%, 출력 draw 만들기와 graph 약 25%, 효과 항목 약 12%,
  batching 약 10%, 직전 plan 해제 약 5%입니다.
- 구간 저장: 깊이 24 group 사슬(draw 후보 25개)에서 이전 구조는 구간에 draw 324개를 복사해 두었고, 이번 구조는 25개입니다.

### 검토 뒤 다시 잰 값(2026-12-01)

같은 장비에서 다른 작업이 동시에 build하는 중에 쟀습니다(1분 load average 10\~16). '이전'은 가시 후보 밖 구간 건너뛰기를 넣기 전
build(0b07ebc9), '이후'는 이 ADR의 최종 build입니다. 모두 release이고 이전·이후를 번갈아 3회씩 쟀습니다.

**재생 고정 입력.** `cargo xtask replay run`으로 점검에서 만든 재생 파일(2만 가시 node fixture, scenario마다 1,000 event
이상)을 재생했습니다. replay runner는 가시 후보 목록을 넘기지 않으므로(clip capability X4·stencil) 가시 후보 밖 건너뛰기가
쓰이지 않습니다. p50은 결과 JSON(T0 → T5), render graph p99는 실행 출력 값이고, 회차 순서(1 · 2 · 3)입니다.

| scenario | 이전 p50 | 이후 p50 | 이전 render graph p99 | 이후 render graph p99 |
|---|---:|---:|---:|---:|
| Pan warm | 0.59 · 0.62 · 0.58ms | 0.59 · 0.59 · 0.59ms | 1.35 · 2.70 · 1.35ms | 1.76 · 2.32 · 1.27ms |
| Zoom warm | 0.53 · 0.54 · 0.53ms | 0.54 · 0.54 · 0.56ms | 1.16 · 1.17 · 1.25ms | 1.88 · 2.28 · 3.45ms |
| Drag warm | 0.45 · 0.59 · 0.49ms | 0.59 · 0.58 · 0.59ms | 0.92 · 1.28 · 1.13ms | 2.53 · 5.52 · 1.70ms |
| Undo warm | 0.75 · 0.77 · 0.68ms | 0.75 · 0.83 · 0.74ms | 0.79 · 0.81 · 1.09ms | 1.53 · 1.77 · 1.23ms |
| Hover warm | 2.1 · 2.6 · 1.8µs | 2.3 · 2.0 · 1.9µs | 0.1µs 이하 | 0.1µs 이하 |

- 마지막 scene semantic hash는 이전·이후 모두 같습니다(Drag `9e5843cf…`, 나머지 `987bdd63…`).
- Pan·Zoom render graph p99는 이전 6회 중 3회, 이후 6회 중 6회가 상한(1.25ms)을 넘었습니다. 이후 회차가 높은 것은 이번 변경이
  닿지 않는 값도 함께 높았기 때문에 부하로 봅니다. 목록이 없는 이 입력에서 바뀐 코드는 다시 정할 구간마다 목록이 있는지 한 번
  보는 것뿐이고, render graph 밖인 Drag의 scene build p99도 이전 0.54 · 0.86 · 0.79ms, 이후 1.78 · 3.23 · 1.17ms였습니다.
  어느 쪽이든 이 장비·부하에서 p99 상한을 판정할 수 없습니다.

**card scene(복합 clip이 많음).** render stage benchmark(`benchmarks/fixtures/tests/render_stage_benchmark.rs`)와 같은 card
구성입니다. 모서리 둥근 Frame card 2,000개가 자식을 자르고, 2만 node가 모두 보입니다(숨김·화면 밖 card 100개씩은 뺌). 저장소
밖 점검 시험으로 한 번짜리 `compile_frame`(25회)과 `FrameCompiler` Pan(0.5px씩 40 frame 이동한 뒤 처음 자리로 돌아가기를
되풀이, 120 frame, 처음 3 frame 제외)의 p50을 쟀습니다. compile만 재고 batching은 뺐습니다. 한 번짜리 compile 시간에는 plan
해제가 들어가지 않고, 증분 Pan 시간에는 직전 plan 해제가 들어갑니다.

| clip capability | 가시 후보 목록 | 한 번짜리 이전 | 한 번짜리 이후 | 증분 Pan 이전 | 증분 Pan 이후 |
|---|---|---:|---:|---:|---:|
| X1(그 benchmark와 같음, 복합 clip은 Mask) | 있음 | 4.25\~4.36ms | 4.33\~4.53ms | 4.50\~5.00ms | 4.85\~5.02ms |
| X1 | 없음 | 3.99\~4.34ms | 4.17\~4.24ms | 4.62\~4.75ms | 4.65\~4.84ms |
| X4·stencil | 있음 | 1.09\~1.17ms | 1.08\~1.23ms | 1.33\~1.47ms | 1.30\~1.48ms |
| X4·stencil | 없음 | 0.92\~1.01ms | 0.87\~0.92ms | 1.19\~1.20ms | 1.13\~1.19ms |

- 그 benchmark와 같은 X1에서는 증분 Pan의 p50부터 상한(1.25ms)을 넘습니다. X4·stencil에서도 목록이 있으면 넘고, 목록이
  없으면 상한 안이지만 목표(0.75ms)보다 느립니다. 어느 경우든 증분 Pan이 같은 입력의 한 번짜리 compile보다 빠르지 않습니다.
- 모든 card가 보이므로 가시 후보 밖 건너뛰기는 쓰이지 않습니다(다시 정한 draw 후보 2만 개로 이전과 같음). 이전·이후 차이는
  회차 사이 흔들림 안입니다.
- 건너뛰기를 넣은 build(범위 조회를 앞 위치부터 이어 찾게 하기 전)의 Pan frame 표본(`sample`, 가시 후보 목록 있음): X1은
  render graph compile(`RenderGraph::compile`) 약 49%(그중 liveness 약 38%), 효과 항목(`EffectBuilder::draws`) 약 20%, draw
  후보 다시 정하기(`resolve_slot`) 약 9%입니다. X4는 `resolve_slot` 약 22%, 직전 plan 해제 약 9%, 효과 항목 약 9%입니다.
  frame마다 하는 draw 수·mask pass 수 비례 일이 비용을 정합니다.

**화면 밖 node가 많은 문서.** 위 card 2,000개(화면 안)에 화면 밖 card 2만 개(20만 node)를 더한 scene, X1입니다. Pan은
frame마다 가시 후보 목록을 다시 계산해 넘깁니다(계산 시간은 측정 밖).

| 경우 | 이전 p50 | 이후 p50 |
|---|---:|---:|
| 증분 Pan, 가시 후보 목록 있음 | 10.33\~10.86ms | 6.22\~6.46ms |
| 증분 Pan, 목록 없음 | 13.95\~14.77ms | 14.39\~14.89ms |
| 한 번짜리 compile, 목록 있음 | 8.95\~10.43ms | 9.19\~9.50ms |
| 한 번짜리 compile, 목록 없음 | 12.33\~13.29ms | 12.06\~12.59ms |

- 목록이 있는 Pan frame에서 다시 정한 draw 후보가 22만 개에서 2만 개로 줄었습니다(방문 node는 둘 다 최상위 card 22,000개).
  남은 시간에는 화면 안 card의 일(위 card scene의 X1 Pan)과 최상위 card 방문이 들어 있어 상한 밖입니다.
- 목록이 없는 Pan은 바뀌지 않습니다. 화면 밖 draw도 clip으로 잘리지 않으면 plan에 넣으므로 건너뛸 수 없습니다.

## Security

- 재사용 상태는 프로세스 메모리 안 scene 참조와 숫자뿐입니다. trace·결과에 새 값을 넣지 않습니다.
- 구간 key와 clip 경로의 주소는 프로세스 밖으로 나가지 않습니다. 구간은 subtree `Arc`를, clip 경로는 compile 한 번 동안만
  쓰므로 주소가 다른 값에 다시 쓰이지 않습니다.

## Migration

- 없음. 저장 데이터와 ABI에 영향이 없습니다. `FrameCompiler::compile` 결과를 `FramePlan`으로 받던 코드는 `Arc<FramePlan>`을
  그대로 쓰거나(`&*plan`) 필요한 값만 꺼내면 됩니다.

## 개정(2026-12-01, 통합 확인: 재생 runner의 가시 후보)

- Performance의 "검토 뒤 다시 잰 값"은 재생 runner가 가시 후보 목록을 넘기지 않던 build에서 잰 값입니다. ADR-0158 결정 4와 합친
  뒤에는 재생 runner가 frame마다 공간 인덱스로 고른 가시 후보(`visible_candidates`)를 `CompileInput.visible`로 넘깁니다
  (`tools/xtask/src/replay/runner.rs`). 그래서 재생에서도 이 ADR의 가시 후보 밖 구간 건너뛰기가 쓰입니다.
- 위 표의 재생 값은 culling이 없는 재생이라, 합친 build의 재생 결과와 비교할 수 없습니다(ADR-0158 Consequences). 합친 build로
  다시 잰 값은 아직 없습니다. 앱 그리기 경로는 여전히 culling을 하지 않으므로(`visible: None`) 앱에서는 목록이 없는 경우의
  값이 그대로입니다.

## 개정(2026-12-01, 교차 검토 보완: 합친 build의 재생 값)

위 개정 절의 "합친 build로 다시 잰 값은 아직 없습니다"를 교차 검토 측정으로 채웁니다(통합본 374059e2, release, Apple M3 Max
14코어, 1분 load average 4.0\~6.9, REF-MAC 아님, 가시 2만 fixture 재생 5번, culling 포함).

| 항목 | 값 | 상한 |
|---|---|---|
| pan.warm render graph p99 | 1.43·1.33·1.48·0.93·1.46 ms(5번 중 4번이 상한 초과) | §6.2 1.25 ms |
| zoom.warm render graph p99 | 0.81\~1.17 ms | 1.25 ms |
| 20만 node pan.warm render graph p99 | 1.26·1.59 ms(2번) | 1.25 ms |
| 가시 후보 계산 p99 | pan 3.33\~4.23 ms, zoom 2.90\~3.42 ms, 다른 시나리오 3.0\~5.0 ms | — |
| T3→T4 p99 | pan.warm 4.37\~5.54 ms, zoom.warm 3.74\~4.40 ms(22개 시나리오 모두 단계 예산 경고) | 3.0 ms |

235e2191 build의 pan.warm render graph p99는 1.24·1.26 ms라 이번 병합으로 생긴 회귀는 아닙니다. Pan render graph p99가 §6.2 상한을
대부분 넘는 것과, frame마다 하는 가시 후보 계산(3\~5 ms)이 모든 시나리오의 T3→T4를 단계 상한 밖으로 미는 것은 계약 밖 상태로
후속 과제(render graph Pan·Zoom 비용과 가시 후보 계산 묶음)의 기준값으로 넘깁니다. culling은 재생 runner에만 있고 앱 그리기
경로는 `visible: None`입니다(ADR-0158). 이번 보완에서 이 값들을 다시 재지 않았습니다.

## 개정(2026-12-01, ADR-0169: 재현 가능한 측정, 목록 없는 Pan, Pan·Zoom 상한)

- **측정 재현.** Performance의 card scene 표와 "화면 밖 node가 많은 문서" 표는 저장소 밖 점검 시험으로 잰 값이었습니다. 같은
  구성의 측정을 저장소 benchmark(`benchmarks/fixtures/tests/frame_compiler_pan_benchmark.rs`)로 옮겼습니다. 경우는 clip
  capability `X1`·`X4` × 가시 후보 목록 있음·없음 × 화면 밖 card 0·20,000개입니다(ADR-0169 결정 1). 실행 명령:

  ```text
  cargo test --release -p stellar-bench-fixtures --test frame_compiler_pan_benchmark -- --ignored --nocapture
  ```

- **측정 조건.** 위 두 표의 증분 Pan 시간에는 직전 plan 해제가 들어가고 한 번짜리 compile 시간에는 들어가지 않았습니다. 새
  benchmark는 두 시간 모두 해제를 빼고, 해제를 따로 잽니다.
- **가시 후보 목록이 없을 때 증분 Pan이 한 번짜리 compile보다 느립니다(시작점 58976e04).** 같은 조건(해제 제외, 화면 밖 card
  2만 개, 목록 없음, 1분 load average 19\~25)에서 증분 Pan p50은 `X1` 16.14\~17.07 ms, 한 번짜리 12.88\~14.49 ms였고, `X4`는
  12.94\~14.23 ms 대 10.39\~13.85 ms였습니다. 원인은 결정 1의 "지금 그리지 않는 후보도 구간에 남긴다"입니다. 목록이 없으면 구간을
  건너뛸 수 없어, 증분은 구간에 남긴 그리지 않는 후보(화면 밖 card 자식 18만 개)까지 frame마다 다시 정하고, 그리는 draw를 펼칠
  때 그 배열을 한 번 더 훑었습니다. 구간 항목마다 arena를 다시 찾았고 main target 항목 목록을 frame마다 키웠습니다. 한 번짜리
  compile은 그리지 않는 후보를 남기지 않습니다. ADR-0169 결정 6·9가 펼칠 때 그리는 항목 범위만 보게 하고, 화면 밖 후보가
  대부분이면 목록 없는 Pan frame은 구간 대신 scene을 걷게 했습니다(이후 증분 10.73\~11.82 ms, 한 번짜리 10.78\~12.48 ms,
  `X1`).
- **Pan·Zoom 상한.** Consequences의 "이 결정으로 다 풀리지 않았다"와 Alternatives의 "대안 1을 다시 판단해야 한다"는 ADR-0169
  결정 10이 이어받습니다. card scene `X1` 증분 Pan p50은 4.26\~4.86 ms에서 1.03\~1.33 ms로, `X4`·목록 있음은 1.09\~1.50 ms에서
  0.82\~1.06 ms로 줄었고, 재생 pan.warm render graph p99는 1.48 · 1.39 · 3.97 ms에서 1.28 · 1.22 · 1.33 ms가 됐습니다(개발 장비,
  부하 있음). 남은 비용은 draw 수에 비례하며, 대안 1은 앱 render thread를 이을 때 기준 장비 측정으로 채택을 정합니다.
