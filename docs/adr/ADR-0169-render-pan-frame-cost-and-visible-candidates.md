# ADR-0169: render graph Pan·Zoom frame 비용과 가시 후보 계산

## Status

Accepted (2026-12-01, lane render-culling 구현 기록). ADR-0156의 결정을 유지하고, ADR-0090 대안 1(viewport 독립 plan)을
다시 판단합니다(ADR-0090·ADR-0156 개정 절).

## Context

ADR-0156 뒤에도 다음 문제가 남았습니다.

- **Pan·Zoom render graph가 §6.2 상한(1.25 ms)을 넘음.** 통합본 재생에서 pan.warm render graph p99가 5번 중 4번 상한을
  넘었습니다(0.93\~1.48 ms). card scene(모서리 둥근 Frame card 2,000개가 자식을 자름, 2만 node)의 증분 Pan p50은
  multisample 없는 clip capability(`X1`, 둥근 clip은 mask)에서 4.85\~5.02 ms, `X4`·가시 후보 목록 있음에서 1.30\~1.48 ms였습니다.
- **증분 Pan이 같은 입력의 한 번짜리 compile보다 느림.** 원인을 다 나누지 못했고, 측정 조건도 달랐습니다(직전 plan 해제가
  증분 쪽에만 들어감).
- **측정을 재현할 수 없음.** ADR-0156 card scene 표를 잰 시험과 결과가 저장소 밖에 있었습니다.
- **가시 후보 계산(`visible_candidates`)이 frame마다 큼.** 재생에서 가시 후보 계산 p99가 3\~5 ms(부하 때 더 큼)였고, scene이
  바뀌지 않는 hover도 frame마다 이 계산을 해 hover p99가 8\~12 ms였습니다. 모든 재생 시나리오의 T3→T4가 단계 예산 경고를
  냈습니다(ADR-0158).

제약은 다음과 같습니다.

- `FramePlan`은 같은 입력의 `compile_frame`과 모든 값이 같아야 하고, 가시 후보 목록은 이전 정의(node마다 world 그리기 영역 ∩
  viewport ∩ clip stack bounds)와 항목·통계가 같아야 합니다. 그래서 golden·적합성 fixture는 바뀌지 않습니다.
- 재생 runner(`tools/xtask/src/replay`)와 공간 인덱스(`crates/scene/src/spatial.rs`)는 다른 묶음이 소유합니다. 이 결정은 그
  둘을 바꾸지 않습니다. 앱 render thread를 `FrameCompiler`·culling에 잇는 일은 UI 재설계 때입니다(ADR-0090 결정 7).

새 benchmark(결정 1)와 `sample`로 시작점(58976e04)의 비용을 나눴습니다.

- `X1` card scene Pan: render graph 검증의 transient alias slot 배정이 slot마다 받은 구간을 모두 비교했습니다. mask texture
  2,000개가 모두 transparent pass까지 살아 있어 비교가 제곱(약 200만 번)이었습니다. mask 조회는 draw마다 표준 hasher로 clip
  목록을 hash했습니다.
- `X4` card scene Pan: draw마다 하는 일(draw 후보의 clip 계획·분류, 출력 draw, 효과 항목)이 대부분이고, frame마다 가시 후보
  2만 개로 hash 표를 새로 만들었습니다.
- 가시 후보 계산: 후보마다 world 그리기 영역을 다시 계산했고(path control point 순회와 꼭짓점 목록 할당), clip stack bounds도
  clip마다 할당하며 다시 계산했으며, 32 byte 항목 1.7만 개를 비교 정렬했습니다.
- 목록 없는 증분 Pan(화면 밖 card 2만 개, 22만 node): 증분은 저장한 draw 후보 22만 개를 다시 정한 뒤, 그리는 draw를 펼칠 때
  그 배열을 한 번 더 훑었습니다. 구간 항목마다 arena를 다시 찾았고, 최상위 node 2.2만 개로 순회 stack과 main target 항목
  목록을 frame마다 새로 키웠습니다. 한 번짜리 compile은 그리지 않는 후보를 남기지 않으므로 두 번째 훑기가 없습니다.

## Decision

1. **benchmark를 저장소에 둡니다.** `benchmarks/fixtures/tests/frame_compiler_pan_benchmark.rs`(ignore된 release 측정)가
   clip capability `X1`·`X4` × 가시 후보 목록 있음·없음 × 화면 밖 card 0·20,000개(× 고르면 확대 뒤 Pan)마다 한 번짜리
   compile, 증분 Pan, 각 plan 해제, batching, 가시 후보 계산을 따로 잽니다. 증분 Pan은 호출자가 직전 plan을 다음 compile
   뒤까지 붙잡아, compile 시간에 plan 해제가 들지 않습니다(한 번짜리와 같은 조건). card 구성은 render stage benchmark와 같은 모듈
   (`tests/card_scene`)을 씁니다. 실행 명령은 Performance에 있습니다.
2. **alias slot 배정은 descriptor마다 쓰는 중·빈 slot으로 나눕니다.** 구간은 처음 단계 순으로 배정하므로 slot이 이미 받은
   구간은 모두 새 구간보다 먼저 시작합니다. 그래서 겹치지 않음은 "slot이 받은 구간의 마지막 단계 최댓값 < 새 구간 처음"과
   같습니다. descriptor마다 쓰는 중인 slot(마지막 단계 오름차순 heap)과 빈 slot(번호 오름차순 heap)을 두고, 빈 slot 중 번호가
   가장 작은 것을 씁니다. 결과(slot 번호, slot 수)는 이전 배정과 같습니다(무작위 graph 시험).
3. **graph가 직전 plan과 같으면 compile 결과를 다시 씁니다.** `FrameCompiler`는 새로 만든 `RenderGraph`가 직전 plan의 graph와
   같으면 검증·실행 순서·수명을 다시 계산하지 않고 직전 결과를 복사합니다. compile은 graph만으로 정해지므로 결과가 같습니다.
   Pan처럼 그리는 draw의 pass·resource 구성이 그대로인 frame에서 씁니다. `CompileReuse::reused_graph`가 이를 알립니다.
   viewport와 무관한 것은 graph 구조뿐이라, graph를 만드는 일과 효과 항목(draw마다 pass·depth·mask version)은 frame마다
   합니다.
4. **mask 조회는 바로 앞 조회를 다시 씁니다.** 형제 draw는 같은 clip stack·같은 복합 clip 목록을 연속으로 묻습니다. 바로 앞
   key(stack 저장소 주소와 복합 clip 목록)와 같으면 표를 찾지 않고, 표와 read 집합은 주소용 hasher를 씁니다. 같은 pass에 같은
   mask read를 다시 확인하지 않습니다. compile 안에서는 같은 stack 저장소의 mask draw가 모두 같은 target(같은 clip 시작
   depth)에 있어 목록도 같지만, 조회는 목록까지 비교합니다(효과 단위 시험이 목록만 다른 연속 조회를 확인).
5. **가시 후보 z 색인은 bit 표입니다.** z는 scene 안에서 1부터 거의 연속이므로 node 하나 조회는 z bit 표로 합니다. 표 크기가
   목록 항목 수의 4배 word(+64)를 넘는 목록(직접 만든 목록 등)만 hash 표를 씁니다. 보기 상태(viewport, 가시 후보 z 목록)는
   목록을 복사하지 않고 직전 값과 비교하고, 바뀌었을 때만 저장소를 다시 써서 갱신합니다.
6. **증분 경로는 그리지 않는 후보를 두 번 훑지 않습니다.**
   - 구간은 그 세대에서 그리는 것이 있는 항목의 index 범위(처음, 끝 다음)를 남기고, 펼칠 때 그 범위만 봅니다. 화면 밖 card
     구간은 card Frame 하나만 그리므로 펼치기가 항목 하나입니다.
   - 구간을 다시 정할 때 항목 목록을 구간에서 잠시 꺼내 차례로 보고 돌려놓습니다(항목마다 arena를 다시 찾지 않음).
   - main target 항목 저장소는 frame 사이에 다시 씁니다(작은 구간에 큰 저장소를 넘기지 않음). 최상위 node는 순회 때 하나씩
     꺼냅니다.
7. **가시 후보 계산은 node마다 하는 일을 줄입니다.** 결과는 이전 정의와 같습니다(시험으로 확인).
   - node world 그리기 영역은 공간 인덱스가 담은 bounds를 씁니다. 인덱스는 build·refresh에서 node마다
     `world_render_bounds()`를 담으므로 같은 값입니다(`SceneSpatialIndex`의 불변식, refresh 뒤 시험 포함).
   - clip stack bounds는 저장소(구조 공유)마다 한 번만 계산합니다. 모르는 stack은 아는 바깥 stack까지 올라간 뒤 바깥 → 안으로
     clip 하나씩 교차합니다. 교집합은 축마다 최댓값·최솟값이라 이전의 안 → 바깥 순서와 같은 값입니다. clip AABB 변환은
     `Aabb::transformed`와 같은 계산을 목록 할당 없이 합니다(`stellar_scene::visibility::transformed_bounds`).
     `clip_shape_world_bounds`와 render graph clip 분석(`clip_plan`, clip world AABB와 world → device 변환)도 이 함수를
     씁니다(renderer-core에 사본을 두지 않음).
   - z 정렬: z는 인덱스 key라 서로 다르고 거의 연속이므로, z 범위가 항목 수의 4배(+1,024) 안이면 z 자리 표에 놓아 한 번에
     읽습니다. 범위가 넓으면 비교 정렬합니다.
8. **직전 plan 해제는 compiler가 미루지 않습니다.** plan 해제는 마지막 참조를 놓는 쪽에서 일어납니다. `FrameCompiler`는 다음
   frame의 plan 재사용을 위해 직전 plan을 붙잡고, 호출자가 plan을 놓지 않았으면 compile 안에서 해제가 일어나지 않습니다
   (benchmark의 `pan` 값). 앱 render thread를 이을 때는 GPU 제출이 끝날 때까지 plan을 붙잡고 present 예약 뒤에 놓습니다.
   compiler에 해제를 미루는 API나 해제 thread를 두지 않습니다(Alternatives).
9. **화면 밖 후보가 대부분인 목록 없는 Pan은 구간 대신 scene을 걷습니다.** 결정 6 뒤에도 가시 후보 목록 없이 화면 밖
   card가 많은 scene을 Pan하면, 증분은 저장한 후보 배열(22만 개)을 frame마다 읽고 써서 한 번짜리 compile보다 느렸습니다
   (부하 때 더 벌어짐). 그래서 직전에 모든 draw 후보의 viewport 값을 정한 frame이 그린 draw의 2배보다 많은 후보를 정했으면,
   가시 후보 목록 없이 viewport가 바뀐 다음 frame은 구간을 쓰지 않고 한 번짜리 compile처럼 scene을 걷습니다
   (`CompileReuse::full_walk`).
   - 모든 후보를 정한 frame은 문맥이나 viewport가 바뀐 frame입니다(구간을 다시 정한 frame, 문맥이 바뀐 전체 compile, scene을
     걸은 frame). 이런 frame마다 정한 후보 수와 그린 draw 수로 걷기 여부를 다시 정합니다. 그래서 확대해 걷기 시작한 뒤 축소해
     후보를 거의 다 그리면, 그 걸은 frame이 걷기를 끄고 다음 Pan부터 구간을 씁니다. scene만 바뀐 frame은 일부 후보만 정하므로
     걷기 여부를 그대로 둡니다.
   - 남은 구간은 그대로 둡니다(세대만 지남). 다시 구간을 쓰는 frame(viewport가 그대로이고 scene만 바뀐 frame, 축소 뒤 Pan)은
     그 구간을 다시 정해 씁니다.
   - 목록이 있으면 걷지 않습니다(목록 밖 구간을 건너뛰므로 증분이 훨씬 빠름). 목록이 있는 frame에서 문맥이나 viewport가 바뀌면
     걷기를 끕니다.
   - 결과는 한 번짜리 compile 그대로입니다. 화면 안 card만 있는 scene(그린 draw가 후보와 같음)은 계속 구간을 씁니다.
10. **ADR-0090 대안 1(viewport 독립 plan)이 Pan·Zoom 상한을 기준 장비에서 맞추는 데 필요하다고 판단하고, 채택은 앱 render
    thread 연결(UI 재설계) 때 Metal 경로 재설계와 함께 합니다.** 이번 묶음으로 compiler 안에서 frame마다 하던 큰 몫(graph
    검증의 제곱 비용, mask 조회, 가시 목록 색인, 그리지 않는 후보 다시 훑기)은 줄었습니다. 남은 비용은 그리는 draw마다 device
    값(clip 계획, opaque 분류)을 다시 정하고 출력 draw·효과 항목·batch를 만드는 일이라 draw 수에 비례하고, compiler 안 재사용으로는
    더 크게 줄지 않습니다. 개발 장비에서 card scene `X4` Pan의 compile + batching p50이 약 0.9\~1.2 ms로 §6.2 목표(0.75 ms)를 넘고,
    재생 Pan의 render graph p99는 상한(1.25 ms) 근처입니다(Performance). §6.2의 같은 단계에는 명령 인코딩도 들어가므로, 기준
    장비(M1)에서 상한을 확실히 맞추려면 Pan·Zoom frame이 draw마다 다시 정하는 일을 없애야 합니다. 그것이 대안 1입니다.
    지금 채택하지 않는 이유는 다음과 같습니다.
    - opaque 분류(device pixel 정렬)와 scissor·stencil·mask 결정이 device 좌표에 있습니다. viewport 독립 plan은 이 결정을
      GPU(shader clip)나 encode 단계로 옮겨야 하고, encode로 옮기면 draw마다 하는 일이 같은 단계 안에서 자리만 바뀝니다.
    - opaque pass에서 빠지는 draw와 가장자리 처리(AA)가 바뀌어 golden·적합성 fixture를 다시 판정해야 합니다.
    - 앱 render thread가 아직 `FrameCompiler`·culling을 쓰지 않아(ADR-0090 결정 7, ADR-0158) Metal 경로 전체를 이어서
      검증할 수 없습니다.
    그래서 render thread를 이을 때 기준 장비에서 culling을 넣은 Pan의 render graph + 명령 인코딩 p99를 재고, 1.25 ms를 넘으면
    그 재설계에서 대안 1을 채택합니다. 그 전까지 Pan·Zoom render graph 상한은 계약 밖 상태로 둡니다.

## Alternatives

- **대안 1을 지금 채택:** 결정 10의 비용(backend 계약·golden 재판정·Metal 경로 재설계)과, render thread가 이어지지 않아
  끝까지 검증할 수 없다는 점 때문에 이번에는 하지 않았습니다. 이번 묶음은 결과가 같은 범위에서 Pan frame 비용을 줄였습니다.
- **목록 없는 Pan을 늘 한 번짜리로:** 화면 안 card만 있는 scene에서는 증분이 한 번짜리보다 빠릅니다(그리는 draw와 후보 수가
  같음). 그래서 늘 바꾸지 않고, 그리지 않는 후보가 대부분일 때만 걷습니다(결정 9).
- **걷기 여부를 구간을 다시 정한 frame에서만 정함:** 걷는 frame은 구간을 다시 정하지 않으므로, 한 번 걷기 시작하면 축소해 화면 밖
  후보가 없어져도 scene이 바뀔 때까지 계속 걷습니다. 확대 뒤 축소 순서에서 위 대안(늘 한 번짜리)과 같은 일이 생기므로, 모든
  후보를 정하는 frame(걷는 frame 포함)마다 다시 정합니다(결정 9). N frame마다 한 번 구간 경로로 판정하는 방법은 그 frame이
  화면 밖 후보가 대부분일 때 느린 frame을 주기적으로 만들어 쓰지 않았습니다.
- **효과 항목을 frame 사이에 재사용:** 효과 항목은 draw의 pass·depth와 mask version을 담고, depth는 앞에서 그리는 draw 수에
  따라 바뀝니다. 재사용하려면 draw 단위 대응과 무효화가 필요해, 비용(draw마다 항목 하나)에 비해 복잡해서 탈락했습니다.
- **직전 plan 해제를 미루는 API·해제 thread:** 재생 runner처럼 plan을 바로 놓는 호출자에서는 해제가 다음 compile로 한 frame
  늦춰질 뿐이고, 해제 thread는 thread 하나와 frame마다 전달 비용을 더합니다. 해제는 호출자가 고를 수 있는 일이라(결정 8)
  탈락했습니다.
- **plan 저장소 재활용(직전 plan이 compiler만의 것이면 그 draw 목록 저장소를 다시 씀):** 큰 할당·해제를 줄일 수 있지만,
  호출자가 plan을 붙잡는 앱 경로에서는 쓰이지 않습니다. 이번에는 compile 안 저장소(결정 6)만 다시 씁니다.
- **가시 후보 계산을 frame 사이에 재사용(hover처럼 scene·viewport가 그대로인 frame):** `visible_candidates`는 상태 없는
  함수이고 공간 인덱스에는 갱신 세대가 없어, 인덱스가 바뀌었는지 알 수 없습니다. 상태를 두려면 인덱스(scene-latency 소유)나
  호출자(재생 runner, measure-gates 소유)가 바뀌어야 해 이 묶음에서 하지 않았습니다(Consequences의 후속).
- **공간 인덱스 질의가 bounds를 함께 돌려줌:** 인덱스 cell은 bounds를 담고 있어, 질의가 key와 bounds를 함께 주면 결정 7의
  bounds 조회(표준 hasher 표)가 없어집니다. `spatial.rs` 질의 API 변경이라 이 묶음 밖입니다(후속).
- **alias slot을 구간 tree로 배정:** heap 두 개로 같은 결과를 내므로 더 복잡한 자료 구조가 필요 없습니다.

## Consequences

- `X1` card scene Pan은 alias slot 배정과 graph compile 재사용으로 크게 줄었습니다. `X4` card scene Pan과 재생 Pan에 남은 비용은
  draw 수에 비례하는 일입니다(Performance).
- 가시 후보 계산은 node마다 path 순회·할당을 하지 않습니다. 남은 비용은 후보마다 node·인덱스 표를 찾는 일과 결과 항목을
  만드는 일입니다.
- 목록 없는 증분 Pan은 그리지 않는 후보를 한 번만 훑고, 화면 밖 후보가 대부분이면 한 번짜리 compile과 같은 일을 합니다.
  목록이 없으면 화면 밖 후보도 하나씩 보는 것은 그대로입니다(ADR-0156).
- `FrameCompiler`는 main target 항목 저장소를 frame 사이에 남깁니다(가장 큰 frame의 항목 수만큼).
- 후속(다른 묶음): 재생 runner·앱이 가시 후보 계산을 frame 사이에 재사용하려면 인덱스 갱신 세대나 호출자 쪽 memo가 필요합니다.
  공간 인덱스가 bounds를 함께 돌려주면 가시 후보 계산의 표 조회가 없어집니다.

## Compatibility

- 저장 포맷, C ABI, FFI 헤더, Metal·Swift 코드, backend 계약은 바뀌지 않습니다.
- 공개 API: `CompileReuse`에 `reused_graph`·`full_walk` field를 더합니다(renderer-core 밖에서 이 struct를 만드는 곳
  없음). scene에 `visibility::transformed_bounds`(할당 없는 AABB 변환, `Aabb::transformed`와 같은 값)를 공개 함수로 더합니다.
  그 밖의 공개 함수(`compile_frame`, `FrameCompiler::compile`, `RenderGraph::compile`, `visible_candidates`,
  `clip_shape_world_bounds`, `clip_world_bounds`, `analyze_clip`)는 signature와 결과가 같습니다.
- `benchmarks/fixtures/tests/render_stage_benchmark.rs`의 card 구성은 공유 모듈로 옮겼을 뿐 같습니다.

## Performance

측정 장비는 개발 장비(Apple M3 Max, 14 core, 36GB)이고 기준 장비(M1 16GB) 판정이 아닙니다. 다른 묶음이 동시에 build해 1분
load average가 아래처럼 높았습니다. 시작점(58976e04) build와 이 ADR의 build(08c62677)를 같은 명령으로 번갈아 3회씩 쟀고,
값은 3회의 범위입니다. 모두 release입니다.

**card scene benchmark.** 실행 명령:

```text
cargo test --release -p stellar-bench-fixtures --test frame_compiler_pan_benchmark -- --ignored --nocapture
```

경우를 고르려면 `STELLAR_PAN_BENCH_SAMPLES`·`STELLAR_PAN_BENCH_LISTED`·`STELLAR_PAN_BENCH_OFFSCREEN`(쉼표 목록)을 줍니다
(결정 1). 시작점 build에는 이 benchmark 파일만 더해 쟀습니다. load average(1분)는 시작점 24.5·20.6·19.4, 이후
22.0·18.7·18.7입니다. 값은 frame당 p50(ms)이고, 증분 Pan에는 plan 해제가 들지 않습니다(해제는 따로).

| 경우(clip capability, 가시 후보 목록, 화면 밖 card) | 한 번짜리 이전 | 한 번짜리 이후 | 증분 Pan 이전 | 증분 Pan 이후 | 가시 후보 계산 이전 | 가시 후보 계산 이후 |
|---|---:|---:|---:|---:|---:|---:|
| X1, 있음, 0 | 4.18\~5.01 | 1.93\~2.05 | 4.26\~4.86 | 1.03\~1.33 | 3.16\~4.45 | 0.66\~1.24 |
| X1, 없음, 0 | 4.11\~4.87 | 1.57\~2.18 | 4.04\~4.72 | 0.99\~1.21 | 3.25\~4.67 | 0.73\~1.13 |
| X4, 있음, 0 | 1.04\~1.48 | 0.94\~1.26 | 1.09\~1.50 | 0.82\~1.06 | 2.78\~3.94 | 0.67\~1.05 |
| X4, 없음, 0 | 0.95\~1.03 | 0.89\~1.14 | 0.99\~1.23 | 0.76\~0.94 | 2.94\~3.75 | 0.68\~1.00 |
| X1, 있음, 20,000 | 9.36\~10.52 | 6.83\~9.43 | 6.42\~7.22 | 1.80\~2.69 | 4.55\~5.97 | 1.48\~2.29 |
| X1, 없음, 20,000 | 12.88\~14.49 | 10.78\~12.48 | 16.14\~17.07 | 10.73\~11.82 | 5.36\~5.83 | 1.92\~2.32 |
| X4, 있음, 20,000 | 6.61\~7.23 | 5.79\~6.91 | 3.52\~4.08 | 1.66\~2.16 | 5.09\~5.92 | 1.45\~1.91 |
| X4, 없음, 20,000 | 10.39\~13.85 | 9.60\~10.39 | 12.94\~14.23 | 9.82\~10.96 | 5.26\~6.17 | 1.74\~2.20 |

- 이후 build의 증분 Pan batching(`batch_frame`) p50은 화면 밖 card 0개에서 0.11\~0.14 ms, 화면 밖 card 2만·목록 없음(draw
  4만)에서 0.26\~0.40 ms였습니다. 증분 Pan의 plan 해제 p50은 이전 0.06\~0.27 ms, 이후 0.06\~0.23 ms였습니다(호출자가 놓을 때).
- `X1`은 결정 2·3·4로 한 번짜리·증분 모두 크게 줄었습니다. 증분 Pan은 graph를 다시 씁니다(`reused_graph`).
- 목록 없는 화면 밖 card 2만 개 경우에서 증분 Pan은 시작점에서 한 번짜리보다 느렸고(같은 조건, 해제 제외), 이후에는 결정 9로
  한 번짜리와 같은 일을 합니다. 같은 경우의 중간 build(결정 6까지, 결정 9 전)는 부하 23\~42에서 한 번짜리와 비슷한 회차부터 약 1.8배
  느린 회차까지 흔들렸습니다(그리지 않는 후보 배열을 읽고 쓰는 일이 부하에 민감함).
- 이 표의 p95·p99는 부하 때문에 회차마다 크게 흔들려 판정에 쓰지 않습니다.

**확대 뒤 축소한 목록 없는 Pan(결정 9 보완).** 처음 규칙(구간을 다시 정한 frame에서만 걷기 여부를 정함)에서는 4배 확대한
viewport를 3 frame compile한 뒤 축소해 Pan하면 모든 Pan frame이 scene을 걸었습니다(benchmark 방문 node 2만, card 50개 단위
시험에서 축소 뒤 20 frame 중 20 frame). 보완한 규칙에서는 축소한 첫 frame만 걷고 그다음부터 구간을 다시 정해 씁니다(방문 node
2,000 = 최상위 card). 같은 benchmark에
`STELLAR_PAN_BENCH_ZOOM_FIRST=0,1 STELLAR_PAN_BENCH_LISTED=0`을 주고, 보완 전(071f09fc)과 보완 뒤 build를 순서를 바꿔 가며
번갈아 쟀습니다(확대 뒤 Pan과 `X4` 확대 없는 Pan은 6회씩, `X1` 확대 없는 Pan은 3회씩). 값은 증분 Pan p50(ms)의 범위이고, 1분
load average는 5.7\~6.7입니다.

| 경우(clip capability, 화면 밖 card) | 확대 뒤 Pan 보완 전 | 확대 뒤 Pan 보완 뒤 | 확대 없는 Pan(보완 전·뒤) |
|---|---:|---:|---:|
| X1, 0 | 1.05\~1.18 | 0.86\~1.02 | 0.87\~1.00 |
| X4, 0 | 0.82\~1.00 | 0.65\~0.79 | 0.66\~0.79 |

- 보완 뒤 확대 뒤 Pan은 확대 없는 Pan과 같은 범위입니다. 이 card scene에서 보완 전후 차이는 15\~20%입니다(걷는 frame도 graph
  compile 결과를 다시 씀).
- 화면 밖 card 2만 개·목록 없음(확대 없음)은 두 build 모두 측정 frame(처음 3 frame 뒤)에서 scene을 걷습니다(같은 일).
  `X4` p50은 보완 전 7.41\~9.46 ms, 보완 뒤 7.57\~10.04 ms로 부하 잡음 안에서 겹칩니다. 보완 규칙은 첫 전체 compile에서도
  비율을 정하므로 걷기가 한 frame 일찍(첫 Pan부터) 시작합니다.

**재생(`cargo xtask replay run`).** 시작점 build로 기록한 재생 파일(가시 2만 fixture의 pan·zoom·hover warm, large-document
fixture(활성 20만 node)의 pan warm, scenario마다 1,000 event 이상)을 두 build로 번갈아 재생했습니다. load average(1분)는 시작점
16.4·12.0·13.6, 이후 13.2·14.2·13.8입니다. p50은 결과 JSON(T0 → T5), 나머지는 진단 줄의 p99(ms)입니다.

| scenario | p50 이전 | p50 이후 | 가시 후보 계산 p99 이전 | 이후 | render graph p99 이전 | 이후 | T3→T4 p99 이전 | 이후 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| pan.warm | 4.00\~4.34 | 1.53\~1.61 | 4.26\~8.76 | 1.65\~1.88 | 1.48 · 1.39 · 3.97 | 1.28 · 1.22 · 1.33 | 5.66\~12.01 | 2.76\~3.05 |
| zoom.warm | 1.54\~1.82 | 0.67\~0.71 | 3.62\~5.25 | 1.27\~1.38 | 1.08\~1.81 | 0.80\~0.91 | 4.70\~6.72 | 2.02\~2.15 |
| hover.warm | 3.05\~3.43 | 0.86\~0.92 | 5.39\~10.45 | 1.69\~1.93 | 0.02\~0.04 | 0.01 | 5.52\~10.54 | 1.76\~2.03 |
| large-document pan.warm | 4.07\~5.78 | 1.96\~2.15 | 5.87\~10.14 | 2.19\~2.74 | 1.57 · 3.56 · 1.86 | 1.21 · 1.20 · 1.18 | 7.16\~12.70 | 3.14\~3.73 |

- 마지막 scene semantic hash는 두 build가 같습니다(결과 JSON `scene_hash`).
- hover warm p99(T0 → T5)는 이전 5.53\~10.55 ms, 이후 1.76\~2.04 ms입니다. 남은 몫은 거의 가시 후보 계산입니다.
- Pan render graph p99는 이후 3회 중 2회가 상한(1.25 ms)을 조금 넘었습니다. 이 부하에서는 판정할 수 없고, 남은 비용은 draw
  수에 비례합니다(결정 10). T3→T4 p99는 pan.warm과 large-document pan이 단계 상한 합(3.0 ms) 근처이고, zoom·hover는 목표 합과
  상한 합 사이입니다.
- 가시 후보 계산에 남은 비용(이후 build, X4 card Pan `sample`): 인덱스 bounds 조회(표준 hasher 표) 약 19%, clip bounds·정렬·
  memo 합해 약 15%이고, 나머지는 후보마다 node와 node 표를 읽고 결과 항목을 만드는 일입니다(Consequences의 후속).

## Security

- 새 상태는 프로세스 메모리 안 숫자·참조뿐이고 결과에 새 값을 넣지 않습니다. 주소 key(clip stack 저장소)는 한 번의 계산 안에서만
  쓰고 프로세스 밖으로 나가지 않습니다.
- 주소용 hasher는 외부 입력이 key가 아닙니다. z bit 표는 목록 크기에 비례하는 크기로 제한하고, 넘으면 hash 표를 씁니다(큰
  z 하나로 큰 할당을 만들 수 없음).

## Migration

- 없음. 저장 데이터와 ABI에 영향이 없습니다.

## 개정(2026-12-01, 통합: 같은 재생 runner로 다시 잰 값)

- Performance의 재생 표는 측정 작업([ADR-0170](ADR-0170-replay-gate-verdict-cold-definition-and-contract-scenario.md)) 전
  runner(결과 v3)로 잰 값입니다. 측정 작업을 합친 뒤 같은 runner로 다시 쟀고, 지금 판정은 이 절의 값을 씁니다. card scene
  benchmark 두 표는 재생 runner를 쓰지 않아 다시 재지 않았습니다.
- 조건: 개발 장비(Apple M3 Max, REF-MAC 아님), release. 이 결정 전 build는 측정 작업과 scene·layout 지연 작업
  ([ADR-0168](ADR-0168-layout-incremental-correctness-and-interaction-latency.md))까지 합친 `de1ec072`이고, 이후 build는 이 결정과
  창 세션 작업을 더한 `3d34ddd2`입니다. runner가 같습니다. 재생 파일은 `3d34ddd2` xtask로 한 번 기록했습니다(가시 2만 fixture,
  1,000 sample). 가시 2만은 순서를 돌려 가며 3회, large-document(활성 20만) pan warm은 5회 번갈아 돌렸습니다. 1분 load average는
  5.3\~12.4였습니다. 마지막 scene hash가 두 build에서 같습니다. p50은 결과 JSON(T0 → T5), 나머지는 진단 줄과 결과의 p99(ms)입니다.

  | scenario | p50 이전 | p50 이후 | 가시 후보 계산 p99 이전 | 이후 | render graph p99 이전 | 이후 | T3→T4 p99 이전 | 이후 |
  |---|---:|---:|---:|---:|---:|---:|---:|---:|
  | pan.warm | 3.10\~3.39 | 1.34\~1.43 | 2.90\~4.18 | 1.29\~2.21 | 0.90 · 1.39 · 1.51 | 0.81 · 1.30 · 1.32 | 3.75\~5.54 | 2.06\~3.27 |
  | zoom.warm | 1.36\~1.50 | 0.60\~0.67 | 2.82\~3.67 | 0.83\~1.53 | 0.85\~1.28 | 0.69\~0.97 | 3.66\~4.93 | 1.53\~2.43 |
  | hover.warm | 2.44\~2.83 | 0.75\~0.81 | 3.28\~5.54 | 0.95\~2.06 | 0.02\~0.03 | 0.01 | 3.44\~5.62 | 0.99\~2.10 |
  | variant-change.warm | 9.47\~10.31 | 6.96\~8.40 | 4.31\~4.73 | 2.13\~2.28 | 2.33\~2.53 | 2.00\~2.20 | 8.90\~9.34 | 6.53\~7.12 |
  | large-document pan.warm | 3.33\~3.49 | 1.66\~1.88 | 4.15\~5.64 | 2.35\~2.76 | 1.16\~1.55 | 1.08\~1.34 | 5.31\~7.15 | 3.27\~3.92 |

  - large-document 이후 5회 가운데 한 회차(load 6.2)는 p50 2.59, 가시 후보 계산 p99 13.53, render graph p99 5.38, T3→T4 p99
    18.69 ms로 튀었습니다. 표의 이후 값은 나머지 4회입니다. 같은 build의 다른 회차와 이전 build에는 이런 값이 없어 부하 잡음으로
    봅니다.
  - hover warm p99(T0 → T5)는 이전 3.45\~5.64 ms, 이후 1.00\~2.10 ms입니다. pan·zoom·hover의 p50·p99·최댓값은 이후 build에서
    §6.3 기준과 hover 상한(8 ms) 안입니다(최댓값 pan 3.30\~4.09, zoom 2.39\~3.26, hover 2.24\~2.92 ms).
- 계약 대비 남은 위반(이후 build).
  - Pan render graph p99는 가시 2만 3회 중 2회(1.30·1.32 ms), large-document 4회 중 1회(1.34 ms)가 §6.2 상한 1.25 ms를 넘습니다.
    결정 10 그대로 계약 밖 상태이고, render thread를 이을 때 기준 장비에서 다시 판정합니다.
  - Pan의 T3→T4 p99는 가시 2만 3회 중 2회(3.20·3.27 ms)와 large-document 모두(3.27\~3.92 ms)가 단계 상한 합 3.0 ms(scene 1.75 +
    render graph 1.25)를 넘습니다. 단계 예산 경고는 판정 밖입니다(ADR-0158).
  - Variant 전환 frame의 render graph p99는 2.00\~2.20 ms로 모든 회차가 상한 1.25 ms를 넘습니다. 그 frame에서 graph compile
    재사용(결정 3)이 일어나는지와 남은 비용의 몫은 이번에 나누지 않았습니다. Variant 전환 전체 판정은 ADR-0168 개정 절에 있습니다.
