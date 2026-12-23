# ADR-0155: scene 증분 갱신 비용을 편집 범위에 맞춤

## Status

Accepted (2026-12-01, scene 증분 갱신 작업 기록)

ADR-0084 결정 3(subtree 단위 재변환)과 결정 5(가상 key skip 기록 정리)를 고칩니다. ADR-0084에 개정 절을 더했습니다.

## Context

아키텍처 §3.2는 편집 하나의 비용이 바뀐 범위에 비례해야 한다고 정합니다. 점검에서 scene 갱신이 이 원칙을 어기는 곳을
재현했습니다.

- ComponentInstance가 있는 문서에서 인스턴스 하나를 옮기면 scene 변환이 인스턴스마다 문서 전체를 다시 색인하고
  모든 node payload를 bytes로 다시 encode했습니다. 1만 node 문서에서 약 6 ms, 4만 node에서 약 26 ms였습니다.
- `scene_edits`는 바뀐 node의 subtree 전체를 다시 변환하고 이전 source와 하나씩 비교했습니다. 2만 가시 fixture에서
  View root의 transform 하나를 바꾸면 약 70 ms, 화면 밖 section(자손 1,705개)은 약 6 ms였습니다. ADR-0084
  Consequences의 "단일 property 편집은 scene node 1개 평가"와 달랐습니다.
- View Variant 전환(p50 약 25\~29 ms)은 숨긴 node의 자손을 모두 다시 변환했습니다. 그 자손은 layout 상자가
  사라졌지만, 상자를 읽지 않는 자유 배치 node라 입력은 그대로였습니다.
- 증분 scene build는 자손 하나만 바뀐 조상 Frame에서도 형제를 모두 방문하고 자식 목록을 새로 만들었습니다(카드
  1천·2천·4천 개에서 47.8·94·189.5 µs).
- `scene_edits`는 편집마다 skip 기록 전체(가시 2만 fixture에서 3,501개)와 Boolean operand 조상 표 전체를 다시
  훑었습니다.
- 깊이 33 이상 문서는 layout 갱신마다 16 MiB stack thread를 새로 만들었습니다(약 35 µs).
- 가시 2만 fixture의 Image 3,501개 중 crop·Nearest sampling을 가진 1,913개가 scene에서 빠졌습니다. scene에는
  `ImageCrop`·`ImageSampling`이 이미 있고 renderer도 그 값을 읽습니다.

제약은 다음과 같습니다.

- 결과는 바뀌면 안 됩니다. 증분 결과는 전체 변환과 같아야 하고, 재생 결과의 scene semantic hash가 그대로여야 합니다.
  Image 결정(결정 7)만 그리는 결과를 일부러 바꿉니다.
- 인스턴스 override·Variant·Binding의 최종 값 규칙은 다음 작업에서 통일합니다. 이번에는 성능만 바꿉니다.
- 배치 규칙 함수(`flow_parent`), layout 입력 hash, 문서 → layout 갱신(`scene/document/layout.rs`)은 다른 작업이
  고칩니다. 이 결정은 그 파일을 바꾸지 않습니다.

## Decision

1. **인스턴스 펼침은 문서 모델을 그대로 읽습니다.** `SceneIndex::from_model`은 `DocumentModel`이 이미 가진 색인
   (StableId ↔ 핸들, OrderKey 순 자식)과 해석한 payload를 읽습니다. 만드는 비용이 없고 payload를 encode하지 않습니다.
   scene 변환은 변환 한 번에 이 index 하나를 씁니다.
   - 소유 slot node는 `ExpandedNode::payload_value`로 모델 값을 빌려 읽습니다. 정의 node는 저장 bytes를 해석합니다.
   - 인스턴스 payload는 모델의 해석한 값을 복제합니다. bytes를 다시 해석하지 않습니다.
   - 저장 record·slot 명령처럼 모델이 없는 경로는 지금처럼 `SceneIndex::build`(bytes)를 씁니다. 두 index가 같은 펼침
     결과를 내는지 시험합니다.
   - `SceneIndex::children`은 두 index 모두에서 쓸 수 있게 `Cow<[StableId]>`를 돌려줍니다.
2. **`scene_edits`는 입력이 바뀔 수 있는 node를 하나씩 다시 변환합니다(ADR-0084 결정 3 개정).** 자손의 scene 입력은
   조상 입력을 읽지 않습니다. 위치·크기는 자기 layout 결과와 배치 규칙에서, 숨김·잠금·world 값은 scene builder의
   scope에서 옵니다. 그래서 컨테이너의 속성 하나를 바꿔도 자손을 다시 변환하지 않습니다. 다시 변환하는 node는
   다음과 같습니다.
   - 바뀐 node(삽입 포함)와 View Variant 표시 patch가 바뀐 node. Variant patch 변화는 호출자가 change set에 넣지
     않아도 이전 patch와 비교해 찾습니다.
   - Boolean 참조가 바뀐 operand와, operand나 host 자신·조상이 바뀌거나 layout으로 움직인 host.
   - 배치 규칙이 바뀐 자식. 자식의 배치 규칙은 자식 자신의 `position`과 컨테이너 판정(`flow_parent`)으로 정해집니다.
     컨테이너 판정은 Fragment를 건너뛴 첫 상자 조상에서 다음 값만 읽습니다.
     - Frame인지
     - 옛 `layout_mode`가 있는지
     - layout record의 `display`·`flex-direction`·`flex-wrap`

     source에 넣은 컨테이너(Frame·Fragment)마다 마지막 변환 때의 이 값(자식 배치 문맥)을 보관합니다. 바뀐 node의
     문맥이 보관한 값과 다를 때만 그 자식을 다시 변환합니다. Fragment는 상자가 없으므로 그 아래 자식까지 봅니다.
     기록 종류와 무관하게 값을 비교합니다. 그래서 modifier 편집(경로 root가 modifier id)이나 자식 삽입·삭제·이동
     (부모에 경로 없는 구조 기록)은 다른 자식을 다시 변환하지 않습니다. 외부 변경 반영처럼 layout record나 종류를
     경로 없이 바꾼 경우도 값으로 판정합니다. 기본값 세트가 바뀌면 source 전체를 다시 변환하므로 명시 값만 봅니다.
     leaf가 컨테이너가 되면(보관한 값 없음) 자식을 넣습니다.
   - layout 결과 상자가 바뀐 node 중 상자를 읽는 node(결정 3).
   - 인스턴스 소유 node(slot 투영)가 바뀌면 가장 바깥 인스턴스의 가상 subtree 전체. 소유 node는 인스턴스 펼침으로만
     그려지기 때문입니다. 전에는 문서 node로 따로 변환해 전체 변환과 결과가 달랐습니다.

   처리는 깊이 순입니다. source에 새로 들어가는 node는 subtree 전체를 변환합니다. 빠지는 node는 이전 source
   subtree를 지웁니다. 지울 key는 새 source가 다 정해진 뒤 고릅니다. 같은 change set에서 그 subtree 밖으로 옮겨
   source에 남는 node(다시 넣은 node, 다시 만든 목록의 자식)와 그 자손은 지우지 않습니다. 옮긴 컨테이너는 이전 자식
   목록을 그대로 쓰기 때문입니다. View root가 빠지거나 다시 들어오면 root 목록도 바꿉니다. 자식 목록은 다음 경우에만
   다시 만들고, 나머지는 이전 목록을 그대로 씁니다.
   - 자식이 삽입·삭제·이동됨. 부모·순서 경로가 있거나, 경로 없는 구조 기록인데 이전 source의 부모·이웃과 문서
     자리가 다른 경우입니다. 외부 변경 반영은 옮긴 node를 떼었다 다시 넣으며 경로 없이 기록합니다. 이웃만 비교하므로
     자리가 그대로인 기록(modifier 변경 등)은 형제 수와 무관합니다.
   - 자식의 포함 여부가 바뀜

   View 소속은 pre-order 색인 대신 소속 집합으로 둡니다. 삽입·삭제·부모 변경 node만 고칩니다. View 밖으로 옮긴
   node는 source에서 지웁니다. 전에는 orphan이 되어 편집이 실패했습니다. Boolean operand 순서는 root까지의
   `(OrderKey, StableId)` 경로를 사전식으로 비교해 정합니다. pre-order와 같은 순서이고, 이동 뒤에도 따로 색인을 고칠
   필요가 없습니다. layout이 전체를 다시 계산했으면(기본값 세트·측정 hook 변경, 증분 실패 복구) 배치 규칙이 모두 바뀔
   수 있으므로 source 전체를 다시 변환해 비교합니다.
3. **layout 상자만 바뀐 node 중 상자를 읽지 않는 node는 다시 변환하지 않습니다.** 변환할 때 node가 배치 규칙
   Layout(흐름 자식·`position` 명시)이 아니어서 layout 상자를 읽지 않으면 그 사실을 기록합니다. 상자가 없으면(숨김)
   배치 규칙을 따로 확인합니다. 이 기록은 배치 규칙이 바뀌는 편집(결정 2의 자식 대상)이나 node 자신의 변경으로만
   달라집니다. 숨긴 자유 배치 컨테이너의 자손은 상자가 사라져도 다시 변환하지 않습니다.
4. **skip 기록과 operand 표는 바뀐 부분만 고칩니다(ADR-0084 결정 5 개정).**
   - skip 기록 key마다 그 key에 기록을 쓴 변환의 node와 이유를 모두 남깁니다. 기록을 쓰는 node는 자신, 펼친
     인스턴스, operand를 읽은 host입니다. 한 operand를 여러 host가 읽으면 host마다 기록을 씁니다.
   - 그 node를 다시 변환하거나 source에서 뺄 때 그 node의 기록만 빼고, 남은 기록으로 key의 이유를 다시 정합니다.
     쓴 node가 여럿이면 문서 pre-order(root까지의 `(OrderKey, StableId)` 경로)에서 마지막 node의 기록이 이깁니다.
     전체 변환이 node를 pre-order로 변환하며 나중 기록으로 덮어쓰기 때문입니다.
   - View 밖으로 나간 node는 source에 없던 node(skip된 node)도 기록을 뺍니다. 그 node가 Boolean host면 operand에
     쓴 기록도 빠집니다. 외부 변경 반영은 node를 떼었다 다시 넣으며 경로 없는 구조 기록만 남기므로 이 경로로 View
     밖에 나갈 수 있습니다.
   - 같은 change set에서 source를 빠지거나 새로 들어오는 subtree 안으로 옮겨 온 바뀐 node는 그 subtree의 처리가
     결과를 정합니다. 그 node도 이전 기록과 배치 기록(layout 상자 의존 여부, 자식 배치 문맥)을 뺍니다. 새 subtree
     변환이 그 node를 평가하면 새 기록이 들어갑니다. 평가하지 않으면(빠진 subtree, skip된 node 아래) 기록이 남지
     않습니다. 전체 변환이 그 node를 보지 않는 것과 같습니다.
   - `BooleanHostSkipped`는 operand에만 붙으므로 이전·현재 operand의 기록만 봅니다.
   - operand 조상 표는 operand 표나 tree 구조가 바뀐 편집에서만 다시 만듭니다.
   - operand → host 목록은 host StableId 순입니다. 증분과 전체 변환이 같은 순서를 냅니다.
5. **증분 scene build는 바뀐 자식만 끼웁니다(path copying).**
   - 자신은 깨끗하고 자손만 바뀐 Frame은 이전 node의 자식 목록(`PersistentVec`)을 공유합니다. dirty 길에 있는 자식만
     다시 만들어 그 위치에 `with_child_replaced`로 끼우고, 그 사이 형제는 방문하지 않고 z-order만 건너뜁니다.
   - 다시 만든 자식의 node 수나 개수가 달라지면 그 앞 자식은 그대로 두고 그 뒤 자식부터 일반 경로로 이어 만듭니다.
     결과(semantic hash)와 집계는 일반 경로와 같습니다.
   - 자식 위치는 scene source가 부모 색인과 함께 둡니다. 자식 목록이 그대로인 편집은 부모 색인을 건드리지 않습니다.
   - 공간 인덱스 갱신은 같은 z-order의 이전 node와 공유하지 않는 자식 chunk만 봅니다. z-order는 1부터 연속이므로
     최대값이 줄지 않았으면 지울 항목을 찾지 않습니다.
   - scene key map(source·증분 build·공간 인덱스)은 layout crate와 같은 Fx 계열 hasher를 씁니다.
6. **깊은 문서의 layout 계산 thread는 다시 배치하는 subtree 높이로 정합니다.** 재귀 깊이는 relayout root subtree의
   높이(`tree 깊이 − root 깊이`)를 넘지 않습니다. 그 높이가 호출 thread 한도(`INLINE_LAYOUT_DEPTH`, 32) 안인 root는
   호출 thread에서 계산합니다. 한도를 넘는 root를 만나면 남은 일만 전용 stack thread로 넘깁니다. 세션 metric
   `deep_stack_runs`가 그 횟수를 셉니다. 증분 세션 색인과 계산 중 집합도 빠른 hasher를 씁니다.
7. **Image의 crop과 sampling은 scene 입력으로 넘깁니다.** `image_input`은 문서 crop을 `ImageCrop`으로, sampling을
   `ImageSampling`으로 옮깁니다.
   - 색공간 override는 renderer가 아직 읽지 않으므로 지금처럼 뺍니다. Transform 밖 modifier(Fill 등)도 그렇습니다.
   - 캔버스 행은 crop·sampling을 담지 못합니다(셸은 fit만 그림). 그래서 그 값이 있는 Image는 지금처럼 행으로 내지
     않습니다.
   - 가시 2만 fixture에서 빠지는 Image는 Fill modifier를 가진 1,588개만 남습니다.

## Alternatives

- **변환 결과(SceneIndex)를 `DocumentSceneSource`에 보관하고 구조 변경 때만 고치기:** index가 문서 column을 빌리므로
  보관하려면 소유 사본과 갱신 규칙이 하나 더 생깁니다. 문서 모델이 이미 같은 색인을 유지하므로 그것을 읽습니다.
- **slot에 투영된 소유 node payload만 encode하기:** 인스턴스 node를 찾으려면 문서 전체를 훑어야 해서 문서 크기에
  비례하는 비용이 남습니다.
- **subtree 재변환은 두고 node당 변환 비용만 줄이기:** 배치 규칙 함수가 빨라져도 비용은 자손 수에 비례합니다.
- **이동 때 pre-order 색인을 다시 만들기:** 구조 편집마다 문서 크기에 비례합니다. 경로 비교는 operand 몇 개만 봅니다.
- **깊은 stack 전용 worker thread를 프로세스 수명 동안 두고 작업을 넘기기:** 계산 closure가 세션 상태와 측정기
  (`&dyn ContentMeasurer`, 수명이 짧은 참조)를 빌립니다. thread에 넘기려면 수명을 지우는 `unsafe`가 필요합니다. 엔진
  crate는 `unsafe`를 쓰지 않습니다. 재현한 경우(leaf 근처 편집)는 얕은 재귀만 필요하므로 판정만 바꿉니다.
- **경로 없는 기록을 기록 종류로 가려내기(modifier id를 node의 modifier stack과 맞춤):** 지운 modifier의 id는 stack에
  없어 맞출 수 없습니다. 자식 삽입·삭제가 부모에 남기는 기록과 외부 변경 반영의 layout record·종류 변경도 기록만으로는
  구분되지 않습니다. 자식 배치 문맥 값을 비교하면 기록 종류와 무관합니다.
- **자식 배치 문맥으로 기본값 세트를 적용해 푼 값을 보관하기:** 컨테이너마다 longhand 40개를 모두 푸는 해석을 불러야
  합니다. 기본값 세트가 바뀌면 source 전체를 다시 변환하므로 명시 값만 비교해도 충분합니다.
- **operand 기록을 지우게 되는 host를 다시 변환할 때 같은 operand의 다른 host도 함께 다시 변환하기:** host 수만큼
  변환이 늡니다. 인스턴스 펼침과 host가 같은 key(slot 투영 node)에 쓰는 경우는 다른 host만 다시 변환해서는 기록이
  돌아오지 않습니다. 기록마다 쓴 node를 모두 남기면 두 경우 모두 다시 변환 없이 정해집니다.
- **path copying 시도가 맞지 않으면 처음부터 일반 경로로 다시 하기:** 시도 중 자식 build 기록이 이미 바뀌어 집계가
  일반 경로와 달라집니다. 바뀐 자리부터 이어 만드는 방식은 결과와 집계가 같습니다.

## Consequences

- 컨테이너의 속성 하나 변경은 그 node 하나만 다시 변환합니다(자손 수와 무관). modifier 편집(opacity·shadow·blur·
  blend 등)도 같습니다. 자유 배치 부모에서 자식 하나 삽입·삭제·이동은 그 node와 부모만 다시 변환합니다. 흐름 부모
  (flex·grid·옛 `layout_mode`)에서는 형제의 layout 상자가 움직일 수 있습니다. 상자가 움직인 형제는 상자를 읽으므로
  함께 다시 변환합니다(결정 3). 자식 목록은 다시 만들므로 목록 길이에 비례하는 비용이 남습니다. 자식 배치
  문맥(`display`·`flex-direction`·`flex-wrap`·옛 `layout_mode`·종류)이 바뀌면 자식을 모두 다시 변환합니다. 이 경우는 자식의 배치 규칙이 실제로 바뀔 수 있습니다. 인스턴스 편집은
  문서 크기에 비례하는 색인·encode를 하지 않습니다.
- 증분 결과는 전체 변환과 같습니다. 무작위 시험 두 개가 이를 확인합니다. seed마다 160단계를 돌립니다.
  - command 하나짜리 change set 시험은 seed 48개를 돌립니다. 편집 종류는 transform·크기·표시·잠금·layout
    longhand·이동·삽입·삭제·Boolean·modifier·인스턴스·Variant·Fragment → Frame 변환입니다. Boolean operand는 아무
    node나 고르므로 여러 host가 한 operand를 읽거나 geometry가 없는 operand(Frame 등)도 나옵니다.
  - 여러 command change set 시험은 한 transaction에 command 1\~3개를 넣습니다. 넷 중 한 번 꼴로 직전 transaction을
    되돌립니다. 흐름 줄바꿈(`flex-wrap`)과 역방향(`row-reverse`·`column-reverse`)도 넣습니다. 기본 seed는 29개입니다
    (0\~23과 아래 실패 seed 5개). `SCENE_EDIT_SEEDS=lo..hi`로 범위를 바꿀 수 있습니다.
  - 비교 기준은 같은 layout 결과로 변환한 source·skip·operand·소속·semantic hash입니다.
  - seed 12개였던 첫 판을 `f678705f` 코드에 맞춰 돌리면 operand skip 기록이 전체 변환과 달라 실패합니다. slot node
    편집 시험과 경로 없는 구조 기록 이동 시험도 실패합니다.
  - 반박 검토가 찾은 세 경우도 시험으로 고정했습니다. 반박 검토 전 코드(`ed2edce6`)에서는 모두 실패합니다.
    - 두 host가 함께 읽는 Frame operand에서 한 host의 Boolean을 지운 경우
    - 경로 없는 구조 기록으로 skip된 node를 View 밖으로 옮긴 경우
    - 자식 300개 컨테이너의 modifier 편집과 자식 하나 삽입·이동·삭제. 다시 변환한 node가 1\~2개여야 합니다.

    넓힌 무작위 시험도 그 코드에서 seed 42로 실패합니다(공유 operand 기록). 그래서 seed를 48개로 늘렸습니다.
  - 두 번째 반박 검토가 찾은 두 결함도 시험으로 고정했습니다. 둘 다 옮김과 부모 이탈이 한 change set에 함께 있을
    때만 납니다. command 하나짜리 시험으로는 만들 수 없습니다. 고치기 전 코드(`95b4f9a4`)의 결과는 다음과 같습니다.
    - 자식 있는 컨테이너를 source에서 빠지는 부모 밖으로 옮김(Frame 자식·Fragment 자식·이전 부모가 operand가 됨 등
      5경우): 모두 `MissingNode`로 실패합니다. 빠지는 부모의 이전 subtree를 지울 때 옮긴 컨테이너의 자손까지
      지웠습니다.
    - skip된 node를 같은 change set에서 source를 드나드는 subtree 아래로 옮김(3경우): 조상이 operand가 되어 빠지는
      경우와 조상이 다시 들어오는 경우가 실패합니다. 그 node의 skip 기록이 남았습니다. source에 있던 새 부모가 함께
      빠지는 경우는 대조로 두었고, 고치기 전에도 맞습니다.
    - 여러 command 시험의 seed 481·780·1367·1396·1467: 모두 실패합니다(`MissingNode` 4, skip 기록 1).
  - 고친 코드로 여러 command 시험을 seed 0\~5999에서 돌렸습니다. scene 결과가 전체 변환과 다른 경우는 없었습니다.
    seed 0\~1999는 검토용 사본(같은 command 순서)으로 돌렸습니다. 아래 layout 대체로 멈춘 seed 7개는 멈춘 단계
    앞까지만 확인했습니다.
- 남는 비용과 다른 작업의 몫은 다음과 같습니다.
  - 이 결정 때는 문서 → layout 갱신(`scene/document/layout.rs`)이 Variant 전환과 인스턴스 편집 비용의 대부분이었습니다.
    - box 입력 재해석이 원인이었습니다. 함께 적었던 배치 규칙 함수의 할당과 layout 입력 hash의 u128 나머지 연산은 ADR-0154
      결정 4·5가 고쳤습니다(끝의 통합 확인 개정 절). Variant 전환이 표시를 바꾼 node의 부모 자식 목록을 다시 펼치고 부모를
      다시 배치하던 비용은 ADR-0168 결정 2가 고쳤습니다.
    - 경로 key가 없는 modifier 변경(인스턴스 Transform 등)은 부모 자식 전체를 다시 펼칩니다(그대로).
  - 그래서 Variant 전환 p50은 이 결정만으로 10 ms 안에 들지 않습니다. ADR-0168 뒤의 값은 그 ADR의 Performance에 있습니다.
  - 재생 시나리오가 숨김 section까지 바꾸는 문제는 재생 측정 범위 작업의 몫입니다.
- 무작위 시험에서 증분 layout이 전체 계산과 다른 경우를 찾았습니다. 이 결정 때는 모두 문서 → layout 갱신 작업에 넘겼고, scene
  시험은 같은 layout 결과로 비교해 이 차이와 무관하게 scene 변환을 검증했습니다. 아래 셋은 모두 고쳤습니다. 첫째는 겹침 검증
  개정(`530d5502`), 둘째는 교차 검토 개정(`5dbb3e2b`), 셋째는 겹침 검증 개정(`f8593bf2`)이 고쳤습니다. 이제 무작위 시험은 증분
  layout 상자도 새로 만든 변환과 비교해 다르면 실패입니다(ADR-0168 결정 1).
  - 숨긴 부모 아래로 node를 옮기면 그 node의 이전 상자가 `DocumentLayout`에 남습니다.
  - Fragment를 Frame으로 바꾸면(경로 없는 구조 기록) 증분 layout이 그 자식의 layout 입력을 다시 만들지 않습니다.
    `world` fixture의 Fragment 13을 바꾸면 자식 36이 증분 결과에서 y 15 px(흐름 배치), 전체 계산에서 y 0 px(자유
    배치)입니다. 전에는 Fragment였던 node라 layout session에 그 node의 자식 목록이 없어서입니다.
  - 여러 command 시험을 넓은 seed로 돌리면 증분 layout이 relayout root를 찾지 못해 전체 layout으로 대신하는 경우가
    있습니다(seed 2683·3692·3793·3805·4301·5074·5314). debug 빌드는 이 대체를 panic으로 알립니다(X.7.6). release는
    전체 layout을 다시 계산합니다. layout crate를 `f678705f` 것으로 바꿔도 같은 seed에서 같은 panic이 납니다.
    그래서 이 결정이 만든 문제가 아닙니다. 원인은 겹침 검증 개정 절에 적었고, 일곱 seed는 ADR-0168이 기본 seed에 넣었습니다.
- `operand_hosts`의 host 순서가 StableId 순으로 바뀝니다. 순서를 의미로 쓰는 곳은 없습니다.

## Compatibility

- 저장 형식, C ABI, FFI 헤더는 바뀌지 않습니다.
- 공개 API 변경은 다음과 같습니다.
  - `SceneIndex::children`이 `Cow<[StableId]>`를 돌려줍니다. workspace 호출자는 고쳤습니다.
  - 더한 것:
    - `SceneIndex::{from_model, kind, payload_value}`, `ExpandedNode::payload_value`
    - `NodeColumns::{kind, flags, order_key}`
    - `DocumentSceneSource::last_edit_stats`·`SceneEditStats`, `SceneSource::position`
    - `PersistentVec::for_each_unshared`, `LayoutMetrics::deep_stack_runs`
- 그리는 결과: crop·Nearest sampling Image가 scene에 들어옵니다. 그래서 그런 Image가 있는 문서의 scene semantic
  hash가 바뀝니다. 다른 결정은 결과를 바꾸지 않습니다. 재생 20개 파일의 scene hash가 결정 7 전과 같았습니다.

## Performance

같은 기계(개발 장비)에서 같은 명령으로 고치기 전 코드(`f678705f`)와 고친 코드를 release로 번갈아 쟀습니다. 다른 작업
11개가 함께 빌드해 부하가 컸으므로 값의 흔들림이 큽니다. 기준 장비 판정이 아닙니다.

- 편집 한 번의 비용은 다음과 같습니다. 단위는 µs이고 p50입니다. 2회 잰 값이며, scratch probe로 xtask 재생 runner
  사본에 구간 계측을 더했습니다.

  | 경우 | 고치기 전 | 고친 뒤 |
  |---|---:|---:|
  | 카드 transform(자손 4개), scene 편집+layout | 70.9 / 72.2 | 11.2 / 11.1 |
  | 화면 밖 section transform(자손 1,705개) | 6,321 / 9,711 | 23.7 / 27.4 |
  | View root transform(2만 node) | 72,577 / 84,091 | 142.6 / 143.4 |
  | 깊이 32 문서 크기 변경, 편집+layout | 67.3 / 67.0 | 65.1 / 64.6 |
  | 깊이 33 | 98.1 / 107.6 | 66.3 / 66.9 |
  | 깊이 64 | 149.7 / 156.1 | 115.0 / 115.0 |
  | Drag 확정 scene build, 카드 1천개 | 51.7 / 51.2 | 3.8 / 3.8 |
  | 카드 2천개 | 103.6 / 100.3 | 6.2 / 6.1 |
  | 카드 4천개(가시 2만) | 281.0 / 208.2 | 16.3 / 14.1 |
  | Undo scene 편집(skip 기록 3,501개 문서) | 82.0 / 74.8 | 19.6 / 15.8 |
  | Variant 전환 scene 편집+layout | 27,285 / 26,877 | 18,035 / 18,181 |
  | Variant 전환 전체 | 34,056 / 33,495 | 25,848 / 26,312 |

  - 인스턴스 10개가 있는 문서에서 인스턴스 하나의 Transform을 바꾼 `scene_edits`는 다음과 같습니다. 200회
    p50입니다.
    - 1천 node: 0.573 → 0.161 ms
    - 1만 node: 9.47 → 1.75 ms
    - 4만 node: 81.5 → 14.5 ms

    남은 비용은 문서 → layout 갱신이 부모 자식 전체를 다시 펼치는 데서 옵니다(Consequences).
  - 가시 2만 fixture를 처음부터 변환하면 빠진 node가 3,501 → 1,588(Fill modifier Image)이 됩니다. source node는
    19,501 → 21,414입니다. 같은 snapshot의 공간 인덱스 갱신은 12.7 → 0.0 µs입니다(지울 항목 찾기 생략).
- `cargo xtask replay run`(release)으로 20개 재생 파일을 고치기 전·후 번갈아 2회 돌렸습니다. p50, ms입니다.
  - Variant 전환 warm: 37.0 / 33.5 → 22.7 / 26.6
  - cold: 35.2 / 36.7 → 22.1 / 26.7
  - Undo warm: 0.99 / 0.96 → 0.75 / 0.79
  - Drag warm: 0.73 / 0.80 → 0.62 / 0.60

  결정 7로 Image 1,913개를 더 그리므로 render가 무거운 Pan·Zoom·Hover·Select는 p50이 늡니다.
  - Pan warm: 1.34 / 1.41 → 2.04 / 1.68
  - Hover warm: 0.27 / 0.27 → 0.42 / 0.34
- 결정 7 전 빌드로 같은 재생을 돌리면 20개 파일의 scene semantic hash가 고치기 전과 모두 같습니다. 그때 p50은
  다음과 같습니다.
  - Pan warm 1.35 ms, Hover warm 0.26 ms(고치기 전과 같은 수준)
  - Drag warm 0.47 ms, Variant warm 23.7 ms
- Variant 전환은 계약(p50 5 ms, 단일 10 ms) 밖입니다. scene 변환은 줄었지만 문서 → layout 갱신이 scene 편집 시간의
  약 78%입니다(표본 수집 3,852/4,937). 그 안에서 layout 입력 hash의 u128 나머지 연산이 약 960, 배치 규칙 함수가 약 840입니다.
- 반박 검토 뒤 바꾼 자식 배치 문맥 비교(결정 2)를 따로 쟀습니다.
  - 고치기 전은 `ed2edce6`, 고친 뒤는 이 결정의 최종 코드입니다. release로 번갈아 2회 쟀습니다.
  - 명령: `cargo test --release -p stellar-scene --features document --lib -- timing_container --ignored`. 측정 시험은
    `edit_tests`에 잠시 더했고 커밋하지 않았습니다.
  - 문서는 `world` fixture의 자유 배치 Frame 11에 Rectangle 자식 n개를 더한 것입니다.
  - 값은 `scene_edits` p50(µs)입니다. 표본은 opacity 30회, 삽입·삭제 각 20회입니다. "layout만"은 같은 change set으로
    layout 사본만 갱신한 시간입니다(문서 → layout 갱신, 다른 작업 몫). 네 번 잰 범위입니다.

  | 경우 | 고치기 전 | 고친 뒤 | layout만 | 다시 변환한 node |
  |---|---:|---:|---:|---:|
  | 자식 4천 개, Frame 11 opacity 값 변경 | 23,525 / 24,052 | 11,483 / 12,756 | 11,402\~13,058 | 4,004 → 1 |
  | 자식 4천 개, 자식 하나 삽입 | 29,062 / 30,311 | 17,044 / 18,723 | 16,076\~17,710 | 4,005 → 2 |
  | 자식 4천 개, 자식 하나 삭제 | 28,799 / 30,285 | 16,803 / 18,619 | 16,029\~17,940 | 4,004 → 1 |
  | 자식 2만 개, opacity 값 변경 | 124,790 / 131,373 | 62,383 / 64,674 | 60,933\~65,082 | 20,004 → 1 |
  | 자식 2만 개, 자식 하나 삽입 | 153,416 / 169,005 | 93,334 / 90,350 | 86,557\~96,172 | 20,005 → 2 |
  | 자식 2만 개, 자식 하나 삭제 | 153,226 / 166,406 | 94,496 / 91,529 | 86,530\~95,441 | 20,004 → 1 |

  - 고친 뒤 `scene_edits`는 layout만 잰 시간과 같은 수준입니다. 남은 시간은 문서 → layout 갱신입니다.
  - 대조로 잰 경우는 흔들림 안에서 그대로입니다.
    - Frame 11 transform: 자식 4천 개 110.2 / 135.8 → 105.8 / 110.0, 2만 개 499.1 / 545.3 → 529.5 / 510.1
    - 인스턴스 15 Transform modifier: 4천 개 15.6 / 29.0 → 16.2 / 20.1, 2만 개 26.6 / 58.5 → 52.3 / 43.8
  - 처음부터 변환(`document_scene_source`, 5회 p50, ms)도 그대로입니다. 4천 개는 38.0 / 39.7 → 37.8 / 41.8, 2만 개는
    193.6 / 201.7 → 196.3 / 212.4입니다. 다만 이 fixture는 컨테이너가 적습니다. 컨테이너마다 자식 배치 문맥을 남기는
    비용은 컨테이너가 많은 문서에서 따로 재지 않았습니다. 그 비용은 컨테이너마다 payload·layout record 조회와 값 3개
    복제입니다.
- 두 번째 반박 검토 뒤 바꾼 부분(지울 key를 마지막에 고름, 덮인 subtree로 옮겨 온 node의 기록 정리)을 따로
  쟀습니다. 고치기 전은 `95b4f9a4`, 고친 뒤는 이 결정의 최종 코드입니다. release로 번갈아 2회 쟀습니다. 기계 부하
  평균은 15\~20이었습니다.
  - `cargo xtask replay run`(20개 재생 파일): 모든 시나리오의 scene hash가 4회 모두 같고, 위 재생 측정의 고친 뒤
    결과와도 같습니다. p50은 흔들림 안입니다(ms).
    - Drag warm 0.636 / 0.578 → 0.596 / 0.580
    - Undo warm 0.655 / 0.668 → 0.582 / 0.614
    - Variant 전환 warm 22.3 / 23.3 → 21.1 / 20.7
    - Pan warm 1.76 / 1.71 → 1.72 / 1.70
  - 흐름 Frame 12(자식 n개)를 빼고 다시 넣는 `scene_edits` p50(µs, 20회)입니다. 측정 시험은 `edit_tests`에 잠시
    더했고 커밋하지 않았습니다. 다시 변환한 node 수는 고치기 전과 같습니다. 빠질 때 1개, 다시 들어올 때는
    subtree 전체라 자식 수보다 7개(Transform)·8개(operand, host 포함) 많습니다.

    | 경우 | 고치기 전 | 고친 뒤 |
    |---|---:|---:|
    | 자식 4천 개, Boolean operand가 됨 | 3,272 / 2,870 | 2,798 / 2,958 |
    | 자식 4천 개, operand에서 돌아옴 | 28,058 / 26,367 | 26,588 / 27,240 |
    | 자식 2만 개, Boolean operand가 됨 | 17,912 / 17,376 | 17,475 / 17,226 |
    | 자식 2만 개, operand에서 돌아옴 | 146,638 / 137,265 | 139,265 / 134,579 |
    | 자식 2만 개, Transform modifier로 빠짐 | 148,267 / 142,661 | 146,611 / 148,137 |
    | 자식 2만 개, Transform modifier를 뺌 | 272,959 / 264,588 | 266,224 / 271,701 |

## Security

- 새 `unsafe`가 없습니다.
- 빠른 hasher는 문서가 고른 StableId로 충돌을 노린 입력에 약합니다. 영향은 열기 상한(node 수) 안에서 조회가
  느려지는 것뿐이고 결과는 바뀌지 않습니다. layout crate가 이미 같은 판단을 했습니다.

## Migration

없음. 저장 데이터와 ABI에 영향이 없습니다.

## 개정(2026-12-01, 겹침 검증 반영)

함께 적용한 배치 규칙(ADR-0154)·저장 작업과 겹쳐 검증하면서 찾은 문서 → layout 갱신과 layout 증분의 결함을 고쳤습니다.
Consequences의 "무작위 시험에서 증분 layout이 전체 계산과 다른 경우" 목록 가운데 아래 셋을 고쳤습니다.

- Boolean operand가 되거나 operand에서 벗어난 흐름 자식: 바뀐 node가 host뿐이라 `DocumentLayout`이 operand 변화를 dirty로
  보지 않아, operand의 옛 상자와 뒤 형제의 옛 위치가 남았습니다(`world` fixture에서 Rectangle 30에 흐름 Frame 12의 자식
  34를 operand로 넣으면 형제 35·36과 인스턴스 16의 상자가 전체 계산과 다름). `DocumentLayout`이 직전 operand 집합을 보관하고
  그 대칭차를 dirty로 더합니다.
- 숨긴 부모 아래로 옮긴 node의 이전 상자: node 입력은 그대로라 다시 만든 box에 없어 상자를 확인하지 않았습니다. layout 부모가
  바뀐 box는 그 subtree 상자를 다시 확인합니다(옮김 비용은 이미 subtree에 비례).
- relayout root를 찾지 못해 전체 layout으로 대신하던 경우(X.7.6, debug는 panic). 원인은 layout crate 증분의 두 불변식
  위반이었습니다.
  - 숨긴 subtree로 옮긴 node는 배치하지 않으므로 옛 최종 배치가 남습니다. 그 node가 inset이 정해진 absolute이고 다른
    부모로 옮겨지면, 빠른 경로(부모 안 자리만 다시 구함)가 새 부모의 이전 배치에서 자리를 찾지 못했습니다. 이제 표시되는
    node가 부모의 이전 배치에 자리가 없으면(새로 넣거나 옮겨 옴) 빠른 경로를 쓰지 않고 부모부터 다시 배치합니다.
  - 한 번도 배치되지 않은 node(숨긴 subtree 안에서 만들거나 Fragment에서 바꾼 Frame)를 옮기면서 자식 제약만 바꾸면 그
    node에서 시작해 이전 배치가 없었습니다. 이전 배치가 있는 가장 가까운 조상부터 시작합니다.
  - 함께 찾은 결함: inset이 정해진 absolute node의 inset과 그 흐름 자식 크기를 한 batch에서 바꾸면, 자식 변경이 그 node를
    relayout root로 이전 자리에 다시 배치하고 빠른 경로는 "이미 씀"으로 건너뛰어 새 inset이 빠졌습니다(전체 계산과 다름,
    panic 없음). relayout root였던 node는 자리를 다시 구합니다.
  - 위 Consequences에 적은 여러 command 시험 seed 2683·3692·3793·3805·4301·5074·5314가 모두 통과합니다. 고치기 전 layout
    crate로는 2683·4301·5074·5314에서 panic을 다시 확인했습니다. 겹침 검증이 position 기본이 `absolute`인 사용자 세트에서
    본 panic(검토용 임시 생성기의 seed 91·175)은 그 생성기가 남아 있지 않아 같은 seed로는 다시 돌리지 못했습니다. 같은
    종류의 입력을 섞는 임시 생성기로 같은 panic을 다시 만들고(seed 1056) 줄여 고정 시험으로 남겼습니다.
- 시험
  - layout crate: 숨긴 subtree를 거쳐 다른 absolute 부모로 옮긴 absolute leaf(edit 순서 두 가지), 한 번도 배치되지 않은
    node를 숨긴 subtree 밖으로 옮김, absolute node inset과 자식 크기를 한 batch에서 바꿈. 셋 다 고치기 전 코드에서 실패합니다.
  - scene: 흐름 자식을 operand로 만들고 되돌림(source·상자 비교, 고치기 전 source가 다름). 숨긴 Frame 밖으로 옮긴 node 두
    경우(사용자 세트의 바꾼 Fragment, css의 인스턴스): layout crate를 고치기 전에는 panic하고, 상자 확인을 고치기 전에는
    숨긴 Frame으로 옮긴 인스턴스의 옛 상자가 남아 실패합니다.
  - 무작위 시험은 증분 layout 상자가 전체 계산과 다른 첫 단계를 seed마다 command 범주별로 모아 알립니다(실패로 보지 않음).
    전에는 전체 seed에서 첫 차이 하나만 알려 범주가 가려졌습니다.
  - 배치 판정 입력을 섞는 무작위 시험 두 개를 더했습니다(command 하나·여러 command와 되돌리기). 시작 세트는 css,
    react-native, position 기본이 `absolute`인 사용자 세트(react-native를 이음) 셋이고, 세트마다 seed 16개입니다. 기본값 세트
    전환과 그 되돌리기, `position` relative·static·absolute 명시, inset 명시, Fragment를 자식으로 둔 컨테이너의 `display`를
    섞습니다. 세트가 바뀐 단계는 전체 다시 변환(`SceneEditStats::full`)을 탔는지 확인합니다. 기존 두 무작위 시험은 난수
    순서가 그대로입니다.
  - 고친 코드로 여러 command 시험(css)을 seed 0\~5999로, 여러 command 배치 입력 시험을 세 세트에서 seed 0\~999로
    돌렸습니다. scene 결과가 다르거나 panic한 경우는 없었습니다.
- 남은 차이(실패로 보지 않음, 문서 → layout 갱신과 layout crate 증분의 몫)
  - Fragment를 Frame으로 바꾸는 경로 없는 구조 기록(위 Consequences 그대로).
  - 상자 위치·크기·content는 같고 overflow만 다른 경우: 무작위 시험에서 root 10 등의 overflow가 전체 계산과 다릅니다(예:
    배치 입력 시험 css seed 1 step 86, root overflow y 0 대 -1,408). scene은 overflow를 읽지 않아 결과는 같습니다. 증분
    갱신이 조상 overflow를 전체 계산처럼 다시 합치는지는 따로 봐야 합니다. baseline만 다른 경우는 이번 실행에서 따로 보지
    않았습니다.

## 개정(2026-12-01, 통합 확인: 남는 비용)

- Consequences "남는 비용"의 원인 목록에서 배치 규칙 함수의 할당과 layout 입력 hash의 u128 나머지 연산을 뺐습니다. 같은 날
  합친 ADR-0154 결정 4(longhand 하나를 할당 없이 `Cow`로 풂)와 결정 5(check 값을 Mersenne 축약으로 계산,
  `crates/layout/src/cache.rs`의 `reduce`)가 둘을 고쳤습니다. Performance의 표본 수(u128 나머지 약 960, 배치 규칙 함수 약 840)는
  그 전 build에서 잰 값이라 그대로 둡니다. 합친 build로 Variant 전환 p50을 다시 재지 않았으므로 "10 ms 안에 들지 않음"은 그
  전 build 기준입니다.

## 개정(2026-12-01, 교차 검토 보완)

### 증분 layout: 옮긴 Fragment 아래 상자

교차 검토가 같은 layout 결과로 다시 변환한 결과가 아니라 새로 만든 `document_scene_source`(layout 포함)와 비교해 두 경우를
찾았습니다. 둘 다 기준 커밋(f678705f)에도 같은 값으로 있었습니다.

- Fragment를 숨긴 Frame 아래로 옮기면(react-native 세트, `world` fixture에서 Frame 35 아래 Rectangle 40 삽입 → Rectangle 30에
  operand 40인 Boolean → Fragment 13을 숨긴 Frame 14로 이동) 그 아래 상자 자식(Frame 35·Rectangle 36)의 옛 상자가 남아, 그 안
  operand를 읽는 보이는 host 30의 operand transform이 전체 변환과 달랐습니다((390,35) 대 (390,0)). 위 개정의 "숨긴 부모 아래로
  옮긴 node의 이전 상자"는 상자 node를 직접 옮긴 경우만 고쳤고, Fragment는 상자가 없어 부모 표에 없으므로 그 아래 상자의 옛
  host를 다시 펼치지 않았습니다.
- 중첩 Fragment 안의 Fragment를 grid root로 옮기면(css, Frame 33 아래 Fragment 1005 삽입 → Fragment 13을 1005 아래로 → root 10
  `display: grid` → Fragment 13을 root로) 옮겨진 상자(35·36)의 layout node가 옛 부모 문맥으로 만든 그대로라 root grid 배치를 받지
  못했고, 보이는 node 12·15·35·36 위치가 전체 변환과 달랐습니다(node 12 y 456.67 대 410, node 35 (0,0) 대 (0,460)).

고친 것(`DocumentLayout::update_incremental`):

- dirty node가 Fragment이면 새 상자 host와 함께, 그 Fragment 아래 첫 상자 자손(중첩 Fragment는 그 아래까지)의 옛 상자 host도
  다시 펼칩니다. 옛 host 자식 목록에서 그 상자가 빠집니다.
- 펼친 자식 가운데 layout 부모가 바뀐 상자는 다시 만들고(배치 입력이 부모 문맥에 따라 다름) 그 subtree 상자를 다시 확인합니다.
  옮긴 상자 node만 보던 확인을 Fragment가 옮겨 함께 옮겨진 상자까지 넓혔습니다.

위 개정 절 "숨긴 부모 아래로 옮긴 node의 이전 상자"의 범위는 이제 Fragment를 거쳐 옮겨진 상자까지입니다. 두 경우는 고정 시험
`a_fragment_moved_under_a_hidden_frame_drops_the_boxes_below_it`·`a_fragment_moved_out_of_a_nested_fragment_into_a_grid_root_is_laid_out_like_a_full_conversion`
(세 세트 모두, 새 변환과 source 비교)으로 남겼고, 고치기 전 코드에서 react-native step 2와 css step 3에서 실패합니다.

### 무작위 시험의 비교 기준

위 개정 절 "고친 코드로 … scene 결과가 다르거나 panic한 경우는 없었습니다"는 같은 layout 결과로 다시 변환한 결과와 비교한
것이라 증분 layout의 차이를 실패로 보지 않았습니다(교차 검토 실측: 엄격 비교로 12,000회 중 Fragment→Frame 변환을 뺀 61회가 달랐고
네 시험 모두 통과). 그 문장은 "같은 layout 결과로 다시 변환한 결과와 같았습니다"로 좁혀 읽습니다. 이제 네 무작위 시험은 단계마다
새 `document_scene_source`와도 source를 비교하고(`Session::edit`), seed마다 처음 달라진 단계를 셉니다. 그 seed에서 Fragment를
Frame으로 바꾸는 command를 이미 적용했으면 남은 차이로 따로 알리고(Consequences 그대로), 그 밖의 차이는 실패입니다. command 하나
시험 두 개도 `SCENE_EDIT_SEEDS`로 범위를 받습니다. 고친 코드로 네 시험을 seed 0\~799(배치 입력 시험은 세 세트 각각)로 돌렸고
실패한 seed는 없었습니다(debug, 약 12분). "남은 차이"는 위 개정 절의 둘(Fragment→Frame 경로 없는 구조 기록, overflow만 다름)
그대로이고, 이번 범위에서 다른 범주는 보지 못했습니다.

### 컴포넌트 정의 집합이 바뀐 경우

증분 경로(`scene_edits`, `DocumentLayout::update`, 앱 `CanvasLayout::apply_with`)는 change set만 보고 컴포넌트 정의 집합이
바뀐 것을 보지 않습니다. 정의 root 크기만 바꾼 정의 집합으로 빈 change set을 넘기면 인스턴스 상자가 그대로였습니다(교차 검토
실측). 지금 제품 호출자는 정의 집합이 바뀌면 처음부터 만듭니다(앱 `CanvasCache::replace_library`, render·export·query는 매번
읽음). 정의 집합 비교를 편집마다 하면 정의 node 수에 비례하는 비용이 들어, 처음부터 변환하는 것을 계약으로 정합니다:
`scene_edits`·`apply_with` 문서에 적고, debug build는 처음 변환에 쓴 정의 집합 사본을 쥐어 다른 정의 집합으로 부르면
멈춥니다(`incremental_edits_with_another_component_library_are_refused_in_debug`). release는 확인하지 않습니다. ADR-0134 결정 1의
apply 경로를 UI에 연결할 때 이 계약을 지켜야 합니다.

### 합친 build의 Variant 전환 값

위 개정 절은 합친 build로 Variant 전환을 다시 재지 않았다고 적었습니다. 교차 검토가 통합본(374059e2) release로 쟀습니다(Apple
M3 Max 14코어, 1분 load average 대부분 4\~7, REF-MAC 아님, `xtask replay record-suite --dir replay20k` 뒤 `xtask replay run`
5번, culling 포함).

| 항목 | 가시 2만 fixture | 20만 node(large-document, 200 sample, 2번) |
|---|---|---|
| warm p50 | 16.27\~17.70 ms(중앙값 16.76) | 18.96\~20.38 ms |
| warm p99 | 21.06\~22.63 ms | 21.4\~25.5 ms |
| cold p50 / p99 | 16.14\~17.65 / 21.54\~22.27 ms | — |
| 10 ms 넘은 sample | 1,000개 모두 | — |
| T2→T3(layout) p99 | 12.4\~12.7 ms | — |
| T3→T4 p99 | 9.9\~10.6 ms | — |

같은 재생 파일로 235e2191 build와 번갈아 재면 p50이 25.7\~26.9 ms에서 16.3\~17.4 ms로 줄어 회귀는 아닙니다. 그러나 예산(p50 5 ms,
p95 7 ms, p99 9 ms, 통제 가능한 상한 10 ms, layout 단계 1.75 ms)과 이 작업의 목표(p50 10 ms 안)에 들지 못하는 계약 밖 상태입니다.
남은 비용의 주 원인은 Variant 전환이 표시를 바꾼 subtree의 layout(T2→T3 약 12.5 ms)입니다. 후속 과제로 남깁니다(scene 지연 묶음).
이번 보완(옮긴 Fragment 아래 상자)은 Fragment를 옮기는 change set에서만 일을 더하므로 이 값에 영향이 없다고 보고 다시 재지
않았습니다.

## 개정(2026-12-01, ADR-0168: 남은 차이와 Variant 전환 비용)

- 겹침 검증·교차 검토 개정 절의 "남은 차이(실패로 보지 않음)" 둘은 이제 남은 차이가 아닙니다.
  - Fragment를 Frame으로 바꾸는 경로 없는 구조 기록: 교차 검토 개정(`5dbb3e2b`) 뒤 다시 나지 않습니다. 넓은 seed의 command 하나
    시험(css 0\~2,999)과 배치 입력 시험(세 세트 0\~999)에서 Fragment→Frame 뒤 scene 차이가 없었습니다.
  - overflow만 다른 경우: 증분 세션의 상자는 전체 계산과 같았고 `DocumentLayout`이 보관한 조상 상자만 이전 값이었습니다.
    layout crate가 overflow만 다시 합친 조상을 알리고 `DocumentLayout`이 그 상자도 다시 읽습니다(ADR-0168 결정 1).
- 엄격 비교로 넓힌 seed에서 되돌리기의 두 결함을 더 찾아 고쳤습니다(숨긴 Frame 아래로 옮겼다 되돌린 subtree, 경계 아래 자손만
  다시 배치한 뒤 되돌림). ADR-0168 결정 1에 적었습니다.
- 위 "무작위 시험의 비교 기준" 절의 범주 나눔(Fragment→Frame이면 남은 차이로 알림)은 없앴습니다. 차이는 모두 실패입니다.
- "합친 build의 Variant 전환 값" 절이 후속으로 남긴 비용(표시를 바꾼 subtree의 layout)은 ADR-0168 결정 2가 줄였습니다.
