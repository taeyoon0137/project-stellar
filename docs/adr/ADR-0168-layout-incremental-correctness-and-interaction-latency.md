# ADR-0168: 증분 layout 정확성과 Variant 전환·처음 layout 계산 비용

## Status

Accepted (2026-12-01, scene·layout 상호작용 지연 작업 기록)

ADR-0155(scene 증분 갱신 비용)의 Consequences가 넘긴 증분 layout 불일치와 남은 비용을 다룹니다. ADR-0084 결정 1(inset이 정해진
absolute node의 빠른 경로)을 넓힙니다. ADR-0084와 ADR-0155에 개정 절을 더했습니다. ADR-0084 결정 5(Variant 교체는 Subtree
무효화)는 바꾸지 않습니다(결정 2의 마지막 항목).

ADR-0154 결정 5가 "따로 정한다"고 남긴 layout 입력 hash 합성 방식은 이 ADR의 결정 3이 정합니다. ADR-0154의 결정(check 값의
Mersenne 축약, 배치 판정 함수 하나)은 바꾸지 않으므로 ADR-0154에는 개정 절을 더하지 않았습니다. ADR-0154와 맞닿는 문장은
Compatibility에 적습니다.

## Context

- 여러 command를 한 transaction에 넣는 scene 무작위 시험을 넓은 seed로 돌리면 증분 layout이 relayout root를 찾지 못해 전체
  layout으로 대신하고 debug build에서 X.7.6 panic이 났습니다(seed 2683·3692·3793·3805·4301·5074·5314). ADR-0155의 겹침 검증
  개정(`f8593bf2`)이 이미 고쳤습니다. 시작점(`58976e04`)에서 일곱 seed를 하나씩 돌려 모두 통과하는 것을 확인했습니다. 다만
  기본 seed에는 들어 있지 않았습니다.
- 같은 시험은 증분 layout 상자가 전체 계산과 달라도 실패로 보지 않고 알리기만 했습니다. 시작점의 기본 seed에서 상자가 다른
  (단계, node)가 522건 나왔고, 모두 overflow bounds만 다른 경우였습니다. 증분 세션(`IncrementalLayout`) 자신의 상자는 전체 계산과 같았고,
  `DocumentLayout`이 보관한 상자만 이전 값이었습니다. layout crate는 자손을 다시 배치한 뒤 조상의 overflow만 다시 합치는데,
  `DocumentLayout`은 다시 배치한 node와 그 자식만 다시 읽었습니다.
- Fragment를 Frame으로 바꾼 뒤의 차이(ADR-0155 Consequences, `random_edits` seed 0 step 10)는 시작점에서 다시 나지 않았습니다.
  ADR-0155 교차 검토 개정(`5dbb3e2b`, layout 부모가 바뀐 상자를 다시 만듦)이 고쳤습니다. 시험은 여전히 이 범주를 "남은 차이"로
  빼고 있었습니다.
- 두 차이를 실패로 바꾸고 seed를 넓히자(여러 command 시험 css 0\~8,999 등) 되돌리기에서 상자가 전체 계산과 다른 경우가 두 종류
  더 나왔습니다.
  - 숨긴 Frame 아래로 옮겼다가 되돌린 subtree: 옮긴 node는 새 부모가 숨겨져 배치되지 않아 옛 최종 배치가 남습니다. 되돌리면
    subtree 입력이 처음과 같아 layout cache가 처음 배치(같은 `Arc`)를 돌려주고, `write_subtree`가 이전 최종 배치와 같다고 보고
    내려가지 않았습니다. 그 사이 지웠다 다시 넣은 자손의 최종 배치가 없었습니다(여러 command 시험 seed 1830·2297·3386·
    3671·4217, 배치 입력 시험 seed 936).
  - 경계 아래 자손만 다시 배치한 뒤 되돌린 경우: relayout root나 absolute 빠른 경로가 자손을 다시 배치해도 그 위 배치 경계의
    최종 배치(`Arc`)는 그대로입니다. 입력이 되돌아오면 cache가 경계의 처음 배치를 돌려주는데, 그 값이 경계의 최종 배치와 같아
    내려가지 않았습니다. 그 사이의 자손 배치·overflow가 남았습니다(여러 command 시험 seed 741·2335·4442·6127·8235·8723).
- 재생 gate 위반이 둘 남았습니다(최종 통합 교차 검토, 통합본, load 4\~7).
  - View Variant 전환: 가시 2만 warm p50 16.27\~17.70 ms, p99 21\~22.6 ms. 계약은 p50 5 ms·통제 가능 상한 10 ms입니다.
  - 처음 편집(cold 첫 event): 가시 2만 83\~99 ms. ADR-0096 결정 5의 단일 상한은 10 ms입니다.
- 시작점 build를 재생 중 표본 수집(`sample`)으로 나눴습니다.
  - Variant 전환 event에서 `scene_edits`가 약 58%, 그 안 문서 → layout 갱신이 82%였습니다. 재생 fixture의 card 4,000개는 View
    root 직계 자식이고, Variant는 그중 400개를 숨기거나 보입니다.
    - card 표시가 바뀌면 `DocumentLayout`이 부모(View root)의 자식 목록 4,002개를 다시 펼치고 비교했습니다.
    - layout crate는 표시가 바뀐 card마다 부모 View root를 다시 배치했습니다(card는 저장 transform으로 그리는 inset absolute
      상자). 판정에 쓰는 "부모 배치에 자리가 있는지"도 card마다 형제 4,002개를 훑었습니다.
    - 증분 scene build는 바뀐 자식마다 이전 자식 목록을 처음부터 건너뛰었습니다(`copy_path`).
  - cold 첫 event에서는 문서 → layout 전체 계산(`DocumentLayout::build`)이 엔진 비용의 대부분이었습니다. scene build와 공간
    인덱스는 작았습니다. layout 전체 계산 안에서 node 입력 hash(`node_hash`)가 약 38%였습니다. bytes를 바이트마다 두 hash에
    섞기 때문입니다. 다음은 view 구성(약 33%, 배치 판정과 SipHash 표)이었고, 배치 계산 자체는 약 10%였습니다.
- 제약
  - 결과는 바뀌면 안 됩니다. 증분 결과는 전체 계산과 같아야 하고, 재생 scene hash가 그대로여야 합니다.
  - cold의 정의와 판정(측정 첫 event에서 전부 만듦, 단일 상한)은 측정 묶음의 몫입니다. 재생 runner(`tools/xtask/src/replay`)는
    측정 도구로만 씁니다.
  - 공간 인덱스 밖의 가시 후보 계산(`scene/visibility.rs`)과 render graph compile은 다른 묶음의 몫입니다.

## Decision

1. **증분 layout 상자는 전체 계산과 같아야 하고, 시험이 이를 실패로 확인합니다.**
   - 다른 부모로 옮긴 node는 subtree 최종 배치를 지웁니다(`IncrementalLayout::commit`). 새 부모(숨겨졌으면 그 위 이전 배치가 있는
     가장 가까운 조상)가 처음 배치하듯 씁니다. 비용은 옮긴 subtree 크기에 비례합니다.
   - relayout root나 inset absolute 빠른 경로가 자손을 따로 다시 배치하면 그 위 조상의 최종 배치에 `rewritten_below`를
     표시합니다. 표시된 최종 배치는 cache 배치가 같은 `Arc`여도 재사용하지 않고 내려가 다시 씁니다. 다시 쓰면 표시가
     지워집니다. 표시는 이미 표시된 조상에서 멈춥니다. 표시된 node의 조상은 모두 표시되어 있기 때문입니다.
   - layout crate는 다시 배치하지 않고 overflow만 다시 합쳐 값이 바뀐 조상을 알립니다(`IncrementalLayout::last_overflow_changed`).
     `DocumentLayout`은 다시 배치한 node와 그 자식에 더해 이 node의 상자도 다시 읽습니다. reorder preview도 같습니다.
   - scene 무작위 시험 네 개는 단계마다 증분 layout 상자(위치·크기·content·baseline·overflow)를 새로 만든 변환과 비교합니다.
     다르면 실패입니다. Fragment→Frame 변환 뒤의 scene 차이도 실패입니다. 두 차이를 모두 알린 뒤 실패합니다.
   - 넓은 seed에서 실패했던 seed를 기본 seed에 넣습니다. 여러 command 시험은 X.7.6 일곱 개, 위 되돌리기 두 결함의 열한 개,
     결정 2를 만드는 중 찾은 하나(8002)입니다. 배치 입력 시험은 936입니다.
2. **Variant 전환의 문서 → layout 갱신과 scene build는 표시가 바뀐 node 수에 비례합니다.** 형제 수에 비례하는 일은 부모 subtree
   hash 합성, 부모 overflow 다시 합치기, 보이게 한 자리 정렬 같은 정수·hash 연산만 남습니다.
   - 상자 node의 표시만 바뀌면(문서 `visible`, View Variant 표시 patch) `DocumentLayout`은 그 node의 layout 입력(`display`)만
     다시 만듭니다. 부모의 펼친 자식 목록은 다시 펼치지 않습니다. 문서 부모가 상자 부모인 node만 그렇습니다. Fragment 아래
     node는 Fragment 표시가 함께 정하므로 전처럼 부모 목록을 다시 펼칩니다. change set에 기록이 없는 Variant patch 변화도 표시
     변경으로 봅니다.
   - inset이 정해진 absolute node(두 축 모두 시작·끝 inset 하나 이상, ADR-0084 결정 1)의 `display: none`을 켜고 끄면 부모를
     다시 배치하지 않습니다(ADR-0084 결정 1 개정). 부모 배치는 absolute 자식의 크기·baseline을 읽지 않으므로 부모 최종 배치의
     자리만 넣거나 뺍니다.
     - 숨기면 그 자리를 빼고 subtree 최종 배치를 지웁니다.
     - 보이면 부모 border-box 크기로 자리를 구해 넣습니다. 자리 순서는 배치 함수(block·flex·grid)와 같이 표시되는 자식의 tree
       순서입니다.
     - 같은 batch에서 다른 부모로 옮긴 node는 이 경로를 쓰지 않습니다. 부모가 같은 batch에서 다시 배치되었으면 그 배치를
       따릅니다.
   - inset absolute 빠른 경로는 부모마다 최종 배치를 한 번만 복제해 자리를 바꾸고 overflow를 한 번 다시 합칩니다. 전에는 node마다
     부모 배치 전체를 복제했습니다.
   - "부모의 이전 배치에 자리가 있는지" 판정은 부모마다 자리 집합을 한 번 만들어 씁니다.
   - 증분 scene build(`copy_path`)는 이전 자식 목록을 iterator 하나로 한 번만 지나갑니다.
   - ADR-0084 결정 5(Variant 교체는 Subtree 무효화)는 그대로 둡니다. 적용하는 Variant patch는 표시 patch뿐입니다. 숨김은 scene
     builder scope로 자손에 전파되므로, node 하나만 무효화해도 숨기고 보일 때 자손은 scope가 달라 다시 평가됩니다. Subtree 무효화를
     node 무효화로 낮춰도 다시 평가하는 node 수가 같습니다. 재생에서 scene build는 Variant event의 일부(Performance)라 이 결정이
     10 ms 판정을 가르지 않습니다.
3. **layout 전체 계산은 입력 hash와 표 조회 비용을 줄입니다.**
   - node 입력 hash(`node_hash`)와 subtree hash(`combine_subtree`)는 입력을 8바이트 단어 단위로 섞습니다
     (`LayoutInputHasher::write_word`·`write_bytes_by_word`·`write_hash_words`).
     - primary는 `x = s ⊕ word`를 홀수 상수 곱과 `x ← x ⊕ (x >> 32)`로 번갈아 섞습니다: `x·A`, xor shift, `·B`, xor shift,
       `·A`(`A = ⌊2^64 / φ⌋`, `B`는 1인 bit가 36개인 홀수). 연산이 모두 전단사라 한 단어만 다른 두 입력은 primary가 같아지지
       않습니다.
     - 단어 차이가 만든 primary 상태 차이는 앞 상태에 따라 달라야 합니다. 앞 상태와 무관한 차이가 있으면 다음 단어가 꼭
       그만큼 다른 두 입력은 primary가 언제나 같아집니다. 시험이 이를 확인합니다. 단어 하나의 한 bit(64가지), 두 f32의 부호,
       위 f32의 지수, 위 바이트, 위 절반, 전체를 바꿔 앞 상태 4,096개에서 상태 차이를 모읍니다. 같은 상태 차이는 두 번을
       넘지 않아야 합니다.
     - check는 단어를 32비트 두 조각으로 나눠 바이트 단계와 같은 다항식(법 `2^61 − 1`, Mersenne 축약)을 두 번 밟습니다. 조각마다는
       단사입니다. 그러나 64비트 단어를 법 안으로 보내므로 단어 전체로는 단사가 아닙니다. 앞 상태와 무관하게 같은 check를
       내는 단어 쌍이 있습니다(시험의 예: `0x8000_0000_8000_0000`과 `0x648c_8158_ba1d_e6eb`, `(lo − lo')·B + (hi − hi') ≡ 0`).
       그런 차이는 전단사인 primary가 가립니다.
     - 가변 길이 bytes는 길이를 먼저 섞고 마지막 단어를 0으로 채웁니다.
     - 바이트 단위 API(`write_u8`·`write_bytes`·`write_hash` 등)와 그 고정 값 시험은 그대로입니다. 가상 node id
       (`virtual_layout_id`)는 바이트 단위 API를 써서 바뀌지 않습니다.
   - `DocumentLayout`의 상자·부모·Fragment 숨김 표와 layout view 구성 표(`view.rs`)는 SipHash 대신 crate 안 Fx 계열 hasher를
     씁니다. scene 변환은 node마다 상자를 조회합니다.
   - 문서 → layout 입력의 배치 판정은 컨테이너의 자식 배치 문맥(`container_context`)을 컨테이너마다 한 번만 풉니다. 판정 구성은
     공용 판정 `commands::arrange::align::placement`와 같습니다(node 자신의 값 `PlacementInput::of`와 컨테이너 문맥으로
     `classify`). debug build는 node마다 공용 판정과 같은지 확인합니다.
4. **흐름 부모에서 위치만 바뀐 자식을 상자만 고치는 경로는 이번에 두지 않습니다.** 흐름 Frame에 자식 하나를 넣거나 빼면 뒤
   형제의 상자가 모두 움직여 다시 변환합니다. 측정(Performance)에서 다시 변환은 `scene_edits`의 약 절반이고 나머지 절반은 같은
   change set의 layout 갱신입니다(흐름 배치는 형제 전체를 다시 배치). 상자만 고치는 경로가 있으면 자식 4천 개에서 약 절반으로
   줄지만, 자식 2만 개에서는 layout만으로 약 46 ms라 단일 상한(10 ms)에 들지 못합니다. 그 경로는 node 변환 함수의 배치
   합성(layout 상자 원점 뒤 저장 transform을 CSS `translate`·`transform`처럼 합성)을 다시 써야 합니다. node 변환 함수는 최종
   값 작업이 함께 고치고 있어, 합친 뒤 "배치만 바꾼 source node" 함수를 변환 쪽에 두고 `scene_edits`가 부르는 방식으로 정합니다.
   측정 시험 `flow_parent_insert_and_delete_cost`(`#[ignore]`)를 남깁니다.

## Alternatives

- **되돌리기 결함을 cache에서 막기(입력 hash가 같아도 세대 번호가 다르면 miss):** cache 재사용 자체가 줄어 일반 편집도
  느려집니다. 문제는 cache 값이 아니라 "같은 `Arc`면 자손 최종 배치도 맞다"는 가정이므로 그 가정이 깨지는 곳(옮김, 자손만 다시
  배치)을 표시합니다.
- **조상 표시 대신 조상을 함께 다시 배치:** 배치 경계가 막아 주던 비용(형제 수에 비례)이 돌아옵니다.
- **overflow를 `DocumentLayout`이 조상 길을 올라가며 다시 읽기:** layout crate가 이미 바뀐 node를 알고 있어 따로 찾을 필요가
  없습니다.
- **`DocumentLayout`이 상자를 보관하지 않고 세션에서 매번 읽기:** 세션 조회는 content box를 다시 계산합니다. 보관 표와의 차이
  (`replace`의 moved 계산 등)를 함께 바꿔야 해 이번 범위를 넘습니다.
- **Fragment 아래 node도 표시만 바뀌면 다시 펼치지 않기:** `fragment_hidden`이 전체 계산 때 자기 표시가 꺼진 node를 담지 않아
  틀립니다(seed 8002). 정확히 만들려면 view 구성에서 Fragment 숨김을 따로 받아야 합니다.
- **hash 알고리즘을 바꾸지 않고 bytes 만들기만 없애기:** bytes 만들기(encode)는 `node_hash`의 약 4분의 1이고 나머지는 바이트
  단위 섞기였습니다.
- **primary 단어 단계를 곱 한 번으로 두기(`s ← (s ⊕ word)·P` 뒤 `s ← s ⊕ (s >> 32)`, 처음 구현):** 곱은 차이를 위 bit로만
  옮기고 xor shift는 선형입니다. bit 63 차이는 앞 상태와 무관하게 상태 차이 `2^63 ⊕ 2^31`이 되고, 다른 bit 차이도 같은 상태
  차이를 자주 냅니다(앞 상태 4,096개에서 bit 0 차이는 같은 상태 차이가 127번, bit 62 차이는 약 절반). 다음 단어가 그만큼 다르면
  primary가 같아 check 하나로만 구분했습니다. 예로 f32 열 `[10, 20, 30, 40, 5, 6]`과 `[10, -20, -30, -40, 5, 6]`(맞물린 f32
  세 개의 부호 반전)은 primary가 같았습니다. 교차 검토가 찾았습니다.
- **128비트 곱의 상·하위를 xor로 접는 단계:** 곱 한 번이라 비용은 같습니다. 그러나 전단사가 아니어서 한 단어만 다른 두 입력의
  primary가 같을 수 있습니다. 앞에 적은 대로 check는 그런 단어 쌍을 언제나 가리지 못하므로, 전단사인 단계를 고릅니다.
- **곱 두 번(가운데 xor shift):** 전단사지만 bit 63 차이가 (앞 상태, 단어) 40만 쌍 중 110번 같은 상태 차이를 냈습니다. 고른 곱
  세 번 단계는 같은 시험의 어느 차이에서도 같은 상태 차이가 두 번 나오지 않았습니다. 곱 한 번 단계는 bit 63에서 40만 번
  모두 같았습니다.
- **ADR-0084 결정 5를 node 무효화로 낮추기:** 결정 2의 이유로 다시 평가하는 node 수가 같습니다.
- **배치 판정을 commands crate에서 memo:** 판정 함수는 모델과 node만 받으므로 호출 사이 memo를 둘 곳이 없고, commands는 이 작업의
  범위 밖입니다. 공개된 구성 요소(`PlacementInput::of`, `container_context`, `classify`)로 같은 판정을 만듭니다.

## Consequences

- 무작위 시험 네 개가 증분 layout 상자와 Fragment→Frame 뒤 scene까지 엄격히 비교합니다. ADR-0155가 "남은 차이"로 둔 두 범주
  (Fragment→Frame, overflow만 다름)는 이제 실패입니다. 최종 코드로 넓은 seed를 release(debug assertion 켬)로 돌렸고 실패가
  없었습니다. 여러 command 시험 css 0\~8,999, 배치 입력 여러 command 시험 세 세트 각 0\~999, command 하나 시험 css 0\~2,999,
  배치 입력 command 하나 시험 세 세트 각 0\~999입니다.
- Variant 전환에서 문서 → layout 갱신과 증분 scene build가 형제 수에 비례하지 않습니다(결정 2의 정수·hash 연산 제외).
- 처음 layout 계산의 hash 비용이 줄어 문서를 열 때와 cold 측정이 함께 빨라집니다.
- 재생 gate는 여전히 넘습니다(Performance). Variant 전환의 남은 시간은 scene 갱신 밖(가시 후보 계산·render graph)이 큰 몫입니다.
  cold 첫 event는 측정 정의대로 문서 → layout 전체 계산을 처음부터 다시 하므로, 엔진을 더 줄여도 가시 2만 node에서 단일 상한
  10 ms에 닿기 어렵습니다. 가시 후보 계산·render graph와 cold 정의는 이 작업의 소유 밖입니다.
- 20만 node 문서의 큰 컨테이너 속성 편집(최종 통합 교차 검토의 warm p95 약 146 ms)은 이번에 다루지 않았습니다. 컨테이너 변환이
  자손 전체의 scene scope를 바꿔 증분 scene build가 subtree 전체를 다시 평가하는 비용입니다.
- layout 입력 hash 값이 바뀝니다. 저장하지 않는 런타임 key라 데이터 영향은 없습니다.
- Variant가 표시 밖의 property patch(크기·layout longhand 등)를 적용하게 되면 결정 2의 표시 빠른 경로를 타지 않습니다. 그때
  Variant 전환 비용과 ADR-0084 결정 5를 다시 잽니다(최종 값 작업과 합친 뒤 확인 항목).
- 증분 경로가 컴포넌트 정의 집합 변경을 release에서 스스로 알아채지 못하는 것은 그대로입니다(ADR-0155 교차 검토 개정의 계약과
  debug 확인). 편집마다 정의 집합을 비교하지 않고 알아채려면 정의 집합 쪽에 바뀔 때 오르는 세대 번호가 있어야 합니다. 그
  자료형은 이 작업의 범위 밖이라 최종 값 작업과 함께 정합니다.

## Compatibility

- 저장 형식, C ABI, FFI 헤더는 바뀌지 않습니다.
- 공개 API에 더한 것: `IncrementalLayout::last_overflow_changed`, `LayoutInputHasher::{write_word, write_hash_words,
  write_bytes_by_word}`.
- layout 입력 hash 값(node·subtree)이 바뀝니다. 저장하지 않습니다. 가상 node id는 그대로입니다.
- ADR-0154 결정 5의 "결과는 이전 `%`와 bit 단위로 같다"는 축약 함수(`reduce`)에 대한 문장으로 그대로 맞습니다. 바이트 단위
  API의 고정 값 시험도 그대로입니다(결정 3). 단어 단위 API의 primary 고정 값은 새 시험(`write_word(0)`, `"foobar"`)이 정합니다.
- 결과(상자, scene semantic hash)는 바뀌지 않습니다. 증분 결과가 전체 계산과 달랐던 경우만 전체 계산과 같아집니다.

## Performance

같은 기계(Apple M3 Max 14코어, REF-MAC 아님)에서 시작점(`58976e04`)과 고친 build(`5adb0a84`)를 release로 번갈아 쟀습니다. 다른
작업이 함께 빌드해 1분 load average가 회차마다 달랐습니다(1회 19\~23, 2회 13\~18, 3회 9\~12). 절대값은 load가 4\~7이던 교차 검토
값과 직접 비교하지 않고, 같은 회차에 번갈아 잰 두 build의 비교로만 읽습니다.

- 재생: `xtask replay record-suite`(시작점 xtask, 가시 2만)로 만든 파일을 두 build의 `xtask replay run`으로 3회씩 번갈아 돌렸습니다.
  cold 첫 상호작용은 표본 50개짜리 suite(`--samples 50`)의 cold 시나리오 11개 최댓값입니다. 모든 실행의 scene hash가 시작점과
  같습니다(`56e00282…`).

  | 측정(ms) | 시작점(1회 / 2회 / 3회) | 고친 뒤(1회 / 2회 / 3회) |
  |---|---|---|
  | Variant 전환 warm p50 | 24.9 / 20.1 / 18.2 | 14.4 / 13.3 / 10.7 |
  | Variant 전환 warm p99 | 112.1 / 25.7 / 22.1 | 25.1 / 17.9 / 15.1 |
  | Variant 전환 cold p50 | 21.3 / 21.6 / 18.4 | 14.2 / 12.5 / 9.6 |
  | Variant 전환 T2→T3(layout) p99, warm | 67.1 / 15.2 / 12.5 | 10.4 / 7.1 / 6.2 |
  | cold 첫 상호작용, 11개 시나리오 범위 | 96.1\~133.4 / 90.6\~118.3 / 88.0\~95.5 | 73.5\~84.1 / 66.4\~77.4 / 64.6\~74.0 |

  - p99와 최댓값은 load 급등에 흔들립니다. 같은 날 앞서 고친 뒤 build(상자 확인 목록 정렬 전)로 3회 잰 실행에서는 코드가 바뀌지
    않은 단계(가시 후보 계산 p99 6 ms → 36 ms)도 함께 늘어난 회차가 있었습니다. 그 실행의 p50은 위 표와 같은 방향(warm 20.8 →
    16.7 ms, cold 22.8 → 14.1 ms, 3회 중앙값)이었습니다.
  - load가 가장 낮은 3회에서도 warm p50 10.7 ms·cold p50 9.6 ms로 gate(p50 5 ms)를 넘습니다.
- 표본 수집(`sample`, 같은 재생 파일)으로 Variant 전환 event 안의 비율을 render 단계(코드가 같음) 대비로 쟀습니다. `scene_edits`는
  render의 1.95배에서 0.90배로, 그 안 문서 → layout 갱신은 1.60배에서 0.62배로 줄었습니다. 증분 scene build(`commit`)는 0.31배에서
  0.28배입니다. 남은 event 시간의 가장 큰 몫은 가시 후보 계산과 render graph compile(render 단계, 다른 묶음의 몫)입니다.
- cold 첫 상호작용에서 엔진 비용의 대부분은 측정 정의대로 처음부터 다시 하는 문서 → layout 전체 계산입니다. 고친 뒤에도 단일 상한
  10 ms보다 큽니다. cold 정의와 판정 관계는 측정 묶음이 정합니다.
- 흐름 부모 자식 삽입·삭제(`flow_parent_insert_and_delete_cost`, release, 20회 p50, µs). 같은 시험을 시작점 사본에서도 돌렸습니다.
  load 15\~18.

  | 경우 | 시작점 scene_edits / layout만 | 고친 뒤 scene_edits / layout만 | 다시 변환 |
  |---|---|---|---|
  | 자식 4천, 넘침, 삽입 | 15,205 / 8,100 | 14,220 / 6,947 | 4,007 |
  | 자식 4천, 넘침, 삭제 | 14,983 / 8,187 | 14,100 / 6,891 | 4,006 |
  | 자식 4천, 넘침 없음, 삽입 | 15,855 / 8,261 | 15,647 / 7,312 | 4,007 |
  | 자식 4천, 넘침 없음, 삭제 | 15,935 / 8,057 | 15,863 / 7,196 | 4,006 |
  | 자식 2만, 넘침, 삽입 | 81,505 / 47,473 | 84,013 / 45,601 | 20,007 |
  | 자식 2만, 넘침, 삭제 | 80,478 / 46,894 | 85,783 / 46,381 | 20,006 |
  | 자식 2만, 넘침 없음, 삽입 | 92,585 / 48,793 | 94,727 / 47,798 | 20,007 |
  | 자식 2만, 넘침 없음, 삭제 | 91,643 / 48,402 | 94,722 / 45,476 | 20,006 |

  다시 변환이 `scene_edits`의 약 절반입니다(결정 4). 이 경우는 이번 변경의 대상이 아니라 두 build가 흔들림 안에서 같습니다.
- primary 단어 단계(결정 3, 곱 세 번). 교차 검토 뒤 단계를 바꿨고, 바꾸기 전 build(`e9d3d82c`, 곱 한 번)와 release로 번갈아
  쟀습니다(load 5\~7).
  - 평균 259바이트 입력 2만 개를 `write_bytes_by_word`로 섞는 임시 시험(30회 중 최솟값, 5회): 4.20\~4.29 ms에서 4.26\~4.34 ms로
    약 1.5% 늘었습니다. 단어마다 두 번 밟는 check의 Mersenne 단계가 더 길어 primary 곱이 늘어난 몫은 대부분 가려집니다.
  - 2만 node 흐름 문서의 처음 변환(`flow_document_edit_performance_with_20000_nodes`, 4회): 62.6\~67.0 ms와 63.6\~68.8 ms로
    흔들림 안에서 같습니다.

## Security

- 새 `unsafe`가 없습니다.
- 빠른 hasher는 문서가 고른 StableId로 충돌을 노린 입력에 약합니다. 영향은 열기 상한(node 수) 안에서 조회가 느려지는 것뿐이고
  결과는 바뀌지 않습니다. ADR-0155 결정 5와 같은 판단입니다.
- 단어 단위 입력 hash도 cache key이며 primary·check가 모두 같아야 재사용합니다. 저장하지 않습니다.
- 두 값이 모든 입력 차이를 각자 따로 가리는 것은 아닙니다. check는 단어 하나로는 단사가 아니어서 앞 상태와 무관하게 같은 check를 내는
  단어 쌍이 있고, 그 차이는 전단사인 primary 단계가 가립니다. primary는 단어 차이가 만든 상태 차이가 앞 상태에 따라 달라,
  두 단어에 걸친 구조적인 차이(맞물린 f32 부호 반전 등)로 언제나 같아지지 않습니다(결정 3의 시험). 우연히 두 값이 함께 같을
  가능성만 남습니다.

## Migration

없음. 저장 데이터와 ABI에 영향이 없습니다.

## 개정(2026-12-01, 통합: 같은 재생 runner로 다시 잰 값)

- Performance의 재생 표는 측정 작업([ADR-0170](ADR-0170-replay-gate-verdict-cold-definition-and-contract-scenario.md)) 전
  runner(결과 v3, 옛 cold 정의)로 잰 값입니다. 측정 작업을 합친 뒤 같은 runner로 다시 쟀습니다. 원래 표는 그 runner의 기록으로
  남기고, 지금 판정은 이 절의 값을 씁니다. 흐름 부모 삽입·삭제 표와 hash 단계 측정은 재생 runner를 쓰지 않아 다시 재지
  않았습니다.
- 조건: 개발 장비(Apple M3 Max, REF-MAC 아님), release. runner가 같은 세 build를 순서를 돌려 가며 3회 번갈아 돌렸습니다.
  `c4cee26e`는 측정 작업까지 합친 통합 build(이 결정 전), `de1ec072`는 이 결정을 더한 build, `3d34ddd2`는 그 위에 render 가시
  후보·render graph 작업([ADR-0169](ADR-0169-render-pan-frame-cost-and-visible-candidates.md))과 창 세션 작업을 더한 build입니다.
  재생 파일은 `3d34ddd2` xtask로 한 번 기록해 세 build가 같은 파일을 씁니다(`replay record-suite`, 가시 2만, 1,000 sample. cold 첫
  상호작용은 `--samples 50` suite). 1분 load average는 5.0\~12.4였습니다. 모든 실행의 scene hash가 같고(`56e00282…`), cache
  setup이 모두 일치했습니다.

  | 측정(ms, 3회 작은 순) | `c4cee26e` | `de1ec072`(이 결정) | `3d34ddd2`(ADR-0169까지) |
  |---|---|---|---|
  | Variant 전환 warm p50 | 15.84 / 17.24 / 17.33 | 9.47 / 10.06 / 10.31 | 6.96 / 7.30 / 8.40 |
  | Variant 전환 warm p95 | 20.11 / 21.54 / 21.90 | 12.94 / 13.43 / 13.92 | 10.15 / 10.83 / 11.50 |
  | Variant 전환 warm p99 | 21.33 / 23.95 / 24.30 | 14.45 / 14.90 / 15.13 | 11.83 / 12.07 / 12.95 |
  | Variant 전환 warm 최댓값 | 22.85 / 37.09 / 45.89 | 16.16 / 16.52 / 16.97 | 13.38 / 13.64 / 14.46 |
  | Variant 전환 cold p50 | 15.79 / 16.95 / 17.62 | 9.35 / 9.69 / 10.37 | 6.71 / 6.86 / 8.25 |
  | Variant 전환 T2→T3(layout) p99, warm | 12.49 / 13.88 / 14.01 | 6.20 / 6.41 / 6.50 | 6.15 / 6.15 / 6.29 |
  | Variant 전환 T3→T4 p99, warm | 9.68 / 10.61 / 10.66 | 8.90 / 9.14 / 9.34 | 6.53 / 6.72 / 7.12 |
  | Variant 전환 cold 첫 상호작용(표본 50개 cold 최댓값) | 17.10 / 17.46 / 22.57 | 14.42 / 15.84 / 72.89 | 12.78 / 14.17 / 14.30 |
  | 열기 `open_ns`, 가시 2만(재생 파일마다 하나, 48개, 범위와 중앙값) | 92.5\~109.5, 97.9 | 75.1\~89.8, 80.8 | 74.8\~120.1, 82.3 |
  | 그 가운데 변환·layout 전체 계산 | 83.0\~98.4, 88.6 | 65.8\~77.9, 70.8 | 65.9\~108.4, 71.5 |
  | 열기 `open_ns`, large-document(활성 20만, 5회) | 1,070\~1,151 | 870\~960 | 892\~983(한 번 1,372) |

  - `de1ec072`의 72.89 ms는 load 11.7인 회차의 한 값이고 나머지 두 회차는 14.42·15.84 ms입니다. `3d34ddd2`의 열기 120.1 ms도 한
    값이고 나머지는 95.8 ms 이하입니다.
  - 이 결정은 같은 runner에서 Variant 전환 warm p50 중앙값을 17.24 ms에서 10.06 ms로, T2→T3 p99를 약 절반으로, 열기의 변환·layout
    전체 계산 중앙값을 88.6 ms에서 70.8 ms로 줄였습니다. 그 뒤 ADR-0169가 render 단계를 줄여 T3→T4 p99가 9.14 ms에서 6.72 ms로
    내려갔습니다.
- 계약 대비 남은 위반(`3d34ddd2`, gate fixture 가시 2만). 기준은 §6.3의 p50 5 ms, p95 7 ms, p99 9 ms, 통제 가능한 최댓값
  10 ms입니다(`config/performance-budgets.yaml`).
  - Variant 전환은 warm·cold 모두 네 기준을 넘습니다(warm p50 6.96\~8.40 ms, 최댓값 13.38\~14.46 ms).
  - 새 cold 정의(ADR-0170 결정 3)의 첫 상호작용은 Variant 전환만 단일 상한 10 ms를 넘습니다(12.78\~14.30 ms). 다른 cold
    시나리오 10개의 첫 상호작용은 2.20\~7.42 ms입니다.
  - Variant 전환에 남은 단계 비용은 T2→T3 p99 약 6.2 ms(layout 단계 상한 1.75 ms)와 T3→T4 p99 약 6.7 ms(scene·render graph 단계
    상한 합 3.0 ms)입니다. 그 안에서 render graph p99가 2.00\~2.20 ms로 단계 상한 1.25 ms를 넘습니다(ADR-0169 개정 절).
  - 열기는 측정 밖이고 예산이 없습니다(ADR-0170 결정 3).
- 최종 값 작업을 합치면 Variant 경로가 바뀌므로(Consequences) 그 build에서 같은 파일로 한 번 더 잽니다.
