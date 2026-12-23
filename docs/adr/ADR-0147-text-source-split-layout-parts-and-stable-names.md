# ADR-0147: 텍스트 원본 분할 배치를 View별·크기 임계값·묶음 파일로 바꾸고, 이름을 다 담지 못하는 파일에 처음부터 StableId 접미사를 붙인다

## Status

Accepted (2026-12-01). 저장 구조 점검(2026-12-01)에서 재현까지 마친 지적 S00·S05·I01·P03·P05·I07·S13·S04의
결정입니다. 결정 2의 묶음 이름(부모 접미사), 나뉜 Frame `$ref`를 묶음에 담는 규칙, 부모 몫이 경계를 넘을 때의 비용은 같은 날
구현 검토에서 나온 지적을 반영했습니다.
[ADR-0077](ADR-0077-text-source-full-semantics-and-migration-registry.md) 결정 1의 분할 규칙("직계 자식 2,000개 또는 파일
1 MiB, 큰 Frame부터")과 파일 이름 규칙 일부를 대체합니다. ADR-0077 본문은 고치지 않고 개정 절에 이 ADR을
가리킵니다. 크기 한도는 [ADR-0148](ADR-0148-text-source-size-limits-for-read-and-write.md)이 정합니다.

## Context

ADR-0077 결정 1의 다중 파일 원본은 View마다 파일 하나에 node를 쓰고, 다음 규칙으로 하위 파일을 나눴습니다.

- 직계 자식이 2,000개를 넘는 Frame은 항상 하위 파일입니다.
- 파일이 1 MiB를 넘으면 그 파일 안에서 하위 tree가 가장 큰 Frame(64 KiB 이상)부터 나눕니다. 그런 Frame이 없으면 쓰기를
  거부합니다.
- 페이지·View·분할 Frame·token set 파일 이름은 표시 이름의 ASCII slug이고, 비면 종류 이름, 같은 폴더에서 겹칠 때만
  겹친 항목 모두에 StableId 접미사를 붙입니다.

점검에서 다음 문제를 재현했습니다(이 ADR과 함께 넣은 `crates/project/tests/text_project_layout.rs`가 같은 모양을 시험합니다).

1. **View가 둘 이상이면 저장 전체가 실패(S00).** 처음 나눌 후보를 그 View가 아니라 문서 전체 node에서 골랐습니다.
   다른 View의 큰 Frame이 이 View 폴더에 하위 파일로 쓰였고, 그 파일을 가리키는 `$ref`가 없어 encode 끝의 검증 decode가
   "어디서도 참조하지 않은 파일: pages/page-1/view-2/grid.stellar.yaml"로 거부했습니다.
2. **잎 자식이 많은 부모는 저장할 수 없음(S05·I01·P03).** 나눌 수 있는 단위가 64 KiB 이상인 하위 Frame뿐이라, 한 부모 아래
   잎 node가 많아 파일이 1 MiB를 넘으면 거부했습니다. View root 아래 Rectangle 2,400개, 잎 Frame 1,150개, 하위 Frame 하나 아래
   잎 Frame 1,900개, 상호작용 성능 기준 fixture(`visible_nodes`, root 자식 4,002개)가 모두 저장되지 않았습니다. 앱의 자동
   저장도 계속 실패했습니다.
3. **분할 계획이 제곱 시간(P05·I07).** 분할 하나를 정할 때마다 모든 파일 root의 node를 DFS와 정렬로 다시 모으고 후보마다
   하위 크기를 다시 셌습니다. View 하나에 node를 몰아 넣은 문서의 encode가 12.5k 955 ms, 25k 2,129 ms, 50k 5,067 ms, 100k
   15,044 ms였습니다(아래 Performance).
4. **작은 편집이 분할 배치를 흔듦(S13).** 어느 Frame을 떼어 낼지가 bytes 크기 순위로 정해져서, 크기가 비슷한 Frame이 많으면
   이름 한 글자로 순위가 바뀌었습니다. Rectangle 이름 하나를 바꾸자 View 파일과 분할 파일 둘이 바뀌고 `group-00` 대신
   `group-12`가 분할 파일이 됐습니다. 다른 브랜치와 거의 항상 충돌합니다.
5. **ASCII가 아닌 이름이 같은 파일 이름으로 모임(S04).** 한국어 이름은 모두 `view`·`page`가 되었습니다. 두 브랜치가 각각
   한국어 View를 더하면 둘 다 `pages/<page>/view.stellar.yaml`이 되어 add/add 충돌이 나고, 문서 파일의 View 목록 줄은 양쪽이
   같아 Git이 한 줄로 합쳤습니다. `--ours`로 풀면 검증을 통과한 채 한쪽 View가 사라졌습니다. 같은 폴더에 두 번째 항목이
   생기면 기존 파일 이름도 `view-<hash>`로 바뀌었습니다. 분할 Frame 파일도 같은 규칙이라, 기본 이름("Frame")인 서로 다른
   Frame이 두 브랜치에서 각각 분할되면 같은 일이 생깁니다.

ADR-0077 결정 1의 "결과는 모델만의 함수" 원칙은 유지합니다. 같은 모델은 어느 기기·브랜치에서든 같은 파일 집합과 bytes가
되어야 합니다. 그래서 이전 배치를 기억하는 이력(hysteresis)은 쓰지 않습니다(Alternatives).

## Decision

### 1. View마다 그 View의 node만 나누고, 하위 tree가 64 KiB 이상인 Frame은 항상 자기 하위 파일이다

- 분할은 View root 아래 node만 봅니다. 다른 View의 node는 그 View가 나눕니다(지적 S00).
- node 크기는 그 node 하나만 담은 `nodes:` 목록을 canonical writer로 쓴 텍스트의 bytes입니다. 하위 tree 크기는 그 node와
  모든 자손의 node 크기 합입니다.
- 하위 tree 크기가 `SPLIT_FRAME_BYTES`(64 KiB) 이상인 Frame(View root 제외)은 자기 하위 파일
  `pages/<page>/<view>/<frame 이름>.stellar.yaml`(`format: stellar-frame`)입니다. 순위가 아니라 Frame마다 자기 크기로만
  정하므로, 한 Frame의 편집은 그 Frame과 조상들의 크기만 조금 바꿉니다. Frame 분할 여부가 바뀌는 것은 그중 하나가 64 KiB
  경계를 넘을 때뿐이고, 그때는 그 Frame 하나의 내용이 파일 사이를 옮깁니다(지적 S13). 배치가 크게 바뀌는 다른 경우는 한
  부모의 몫이 파일 한 개 크기 경계를 넘나들 때입니다(결정 2의 마지막 항목).
- 직계 자식 수 기준(2,000개)은 없앱니다. node 항목은 공통 키(id·parent·order_key·visible·locked·display_name·kind)만으로
  약 200 bytes이고(실측: Fragment 261 bytes, 이름 4자), 직계 자식이 2,001개인 Frame의 하위 tree는 약 400 KB 이상이라 위
  규칙으로 항상 나뉩니다.

### 2. 파일 하나에 다 들어가지 않는 형제 목록은 묶음(part) 파일로 나눈다

- 아래에서 위로 각 node가 들어갈 파일에서 차지할 몫을 셉니다: 자기 node 크기, 나뉜 Frame 자식마다 `$ref` 한 줄(256 bytes로
  어림), 나뉘지 않은 자식들의 몫. 몫이 파일 한 개에 쓸 수 있는 크기(1 MiB에서 머리 여유 1 KiB를 뺀 값, View root는 View
  파일 머리도 뺌)를 넘으면 그 node의 자식 목록 전체를 묶음 파일로 나눕니다. 나뉜 Frame 자식은 `$ref` 한 줄(몫 256 bytes)로
  묶음에 들어가므로, 그 node의 파일에는 묶음 `$ref`만 남고 그 node의 몫은 자기 크기와 묶음 `$ref` 줄들이 됩니다. 부모 종류는
  가리지 않습니다(Frame, View root, Fragment, Slot content를 가진 인스턴스).
  - 나뉜 Frame의 `$ref`도 묶음에 담는 이유: 처음 구현은 나뉜 Frame의 `$ref`를 부모 파일에 두고 나뉘지 않은 자식만
    묶었습니다. 그러면 하위 tree가 64 KiB 이상인 Frame 자식이 약 4,088개를 넘는 부모는 `$ref` 줄만으로 파일 상한을 넘어
    저장을 거부했습니다. 전체 한도(ADR-0148) 안의 문서이고(4,100 × 64 KiB는 약 268 MB), 실제 `$ref` 줄(약 114 bytes)은
    어림보다 짧은데도 그랬습니다(Performance의 `measure_many_split_frames_under_one_parent`).
- 묶음 경계: 자식을 StableId 오름차순으로 늘어놓고, 자식 `c`(몫 `b`)는
  `SHA-256("stellar/part-boundary/v1\0" + c의 StableId 16 bytes)`의 앞 8 bytes를 big-endian 수 `u`로 읽어
  `u / 2^64 < b / PART_TARGET_BYTES`(256 KiB)이면 새 묶음을 시작합니다. 첫 자식은 항상 첫 묶음을 시작합니다. 묶음이 파일
  한 개 크기를 넘게 되면 그 앞에서 한 번 더 자릅니다(다음 경계부터는 다시 같은 규칙). 경계 여부가 그 자식의 StableId와
  몫만으로 정해지므로, 묶음 안 node의 편집은 그 묶음 파일만 바꾸고, 자식 하나를 더하거나 지우면 많아야 이웃한 묶음 둘과
  부모 파일의 `$ref` 목록이 바뀝니다. 평균 묶음 크기는 약 256 KiB입니다.
- 묶음 파일 형식:

  ```yaml
  format: stellar-part
  schema_version: "4"
  parent: "<부모 StableId>"
  nodes: [...]          # 이 묶음의 자식과 그 아래, StableId 오름차순. 나뉜 Frame·묶음은 node 뒤에 $ref
  ```

  묶음의 root는 `parent`의 자식입니다. 이 묶음의 node이거나, 이 묶음이 `$ref`로 참조한 Frame 하위 파일의 root입니다.
  `parent` 자신은 그 묶음을 참조한 파일에 있어야 합니다. 그 밖의 node는 부모가 같은 파일에 있어야 합니다. 나뉜 Frame 자식만
  든 묶음은 node 없이 `$ref`만 있습니다.
- 묶음 파일은 그 View의 하위 파일 폴더에 둡니다. 첫 묶음은 `<부모 이름 slug>.part-<부모 접미사>.stellar.yaml`, 둘째 이후
  묶음은 `<부모 이름 slug>.part-<부모 접미사>-<시작 자식 접미사>.stellar.yaml`입니다. 접미사는 StableId SHA-256 앞
  12자리입니다.
  - 모든 묶음 이름에 부모 접미사가 있습니다. 부모 P2의 둘째 이후 묶음이 자식 P1로 시작하고 P1도 자기 묶음을 가지면, 접미사를
    하나만 쓰는 이름은 둘 다 P1의 접미사가 되어, 두 부모의 이름 slug가 같을 때(한국어 이름은 모두 `node`, 기본 이름 "Group"은
    둘 다 `group`) 경로가 같아집니다. 그러면 encode가 "두 파일의 경로가 같습니다"로 저장 전체를 거부합니다(검토에서 재현했고
    `part_files_of_nested_owners_with_the_same_slug_get_distinct_paths`가 같은 모양을 시험합니다). 부모 접미사를 함께 쓰면
    다른 부모의 묶음과 겹치지 않고, 같은 부모의 묶음끼리는 시작 자식이 서로 달라 겹치지 않습니다.
  - 첫 묶음 이름은 부모만으로 정해져, 첫 자식을 지우거나 더 작은 StableId의 자식이 들어와도 그대로입니다.
  - slug에는 `.`이 없어 묶음 이름은 Frame 하위 파일 이름(`<slug>-<접미사>`)과 겹치지 않습니다.
  - 가장 긴 이름은 둘째 이후 묶음의 108자(slug 64자)이고, View 파일의 `$ref` 경로는 View slug 최대 77자를 더해 186자입니다.
    `$ref` 한 줄 몫 256 bytes 안에 듭니다.
- 그래도 나눌 수 없으면(node 하나가 1 MiB보다 크거나, 묶음 `$ref` 줄만으로 넘거나, View 파일 머리가 넘음) 쓰기를
  거부합니다. 오류 문장에 View 파일 경로, 원인 node의 StableId·이름, 직계 자식 수, 어림 크기를 넣습니다(지적 I01·P03의 진단).
  묶음 `$ref` 줄만으로 넘으려면 한 부모의 묶음이 약 4,000개여야 해서, 평균 묶음 크기(256 KiB)로 어림하면 약 1 GiB 원본에서나
  생기고 전체 한도(512 MiB) 안에서는 생기지 않습니다.
- 부모 몫이 파일 한 개 크기 경계를 넘나드는 편집(경계 바로 아래에서 자식 하나를 더하거나 이름을 길게 바꿈, 또는 그 반대)은
  그 부모의 자식 목록 전체를 부모 파일에서 묶음 파일 여러 개로(또는 반대로) 한꺼번에 옮깁니다. 실측: View root 아래
  Rectangle 2,378개에서 2,379개로 늘리면 파일이 3개에서 9개가 되고 바뀐 파일은 7개, 새 묶음 파일 bytes 합은 1,030,677입니다
  (`measure_part_threshold_crossing`). 한 번 묶음으로 나뉜 뒤의 편집은 위 경계 규칙대로 묶음 한두 개만 바꿉니다. 묶음을 더
  일찍 시작하는 안은 Alternatives에 적었습니다.

### 3. 분할 계획은 선형 시간이다

- 계획은 View root에서 한 번 전위 순회해 자식 목록(StableId 순)을 만들고, 그 순서를 거꾸로 돌며 하위 tree 크기와 파일 몫을
  한 번씩 셉니다. 파일마다 node 목록은 그 파일에 속한 node만 한 번 돌아 모읍니다. 비용은 node 수에 선형이고 자식 정렬만
  `n log n`입니다(지적 P05·I07 (1)).
- 파일별 다시 읽기 검사, node를 크기용과 파일용으로 두 번 직렬화하는 일(지적 I07 (2)·(3))은 encode 진행 순서를 다루는 저장
  경로 작업에서 정합니다. 이 ADR은 분할 계획만 바꿉니다.

### 4. 이름을 다 담지 못하는 slug와 분할 Frame 파일은 처음부터 StableId 접미사를 붙인다

- 페이지·View·token set·추가 root 문서 폴더: slug가 비었거나 이름에 ASCII가 아닌 문자·숫자가 있으면(slug가 이름을 다 담지
  못함) 처음부터 `-<StableId SHA-256 앞 12자리>`를 붙입니다. 예: View "설정" → `view-<hash>`, "설정 1" → `1-<hash>`. 이런
  항목은 겹침 수에 넣지 않아, 한국어 이름 View를 더해도 다른 항목의 파일 이름이 바뀌지 않습니다. 나머지(ASCII 이름)는
  ADR-0077 결정 1대로 같은 폴더에서 겹칠 때만 겹친 항목 모두에 접미사를 붙입니다. 접미사 없는 이름이 다른 항목의
  `<slug>-<접미사>`와 글자까지 같으면 그 항목에도 접미사를 붙입니다.
- 분할 Frame 하위 파일: 항상 `<slug>-<StableId SHA-256 앞 12자리>`입니다. 분할은 크기로 생기는 파생 배치라 사람이 고른
  단위가 아니고, 기본 이름이 흔해 브랜치 사이 충돌이 쉽습니다.
- 결과: 두 브랜치가 한국어 이름 View를 하나씩 더하면 View 파일은 서로 다른 경로이고, 문서 파일의 View 목록이 Git 텍스트
  충돌로 남습니다. 그 충돌을 한쪽으로 풀면 다른 쪽 View 파일이 참조 없이 남아 원본 읽기가 거부합니다. 한 View가 소리 없이
  사라지지 않습니다(지적 S04).

### 5. 읽기

- reader는 `$ref` 대상의 `format`으로 Frame 하위 파일(`stellar-frame`, `frame` 키)과 묶음 파일(`stellar-part`, `parent`
  키)을 가립니다. 그 밖의 형식은 거부합니다.
- Frame 하위 파일 root의 부모는 그 파일을 참조한 파일의 node여야 합니다. 참조한 파일이 묶음 파일이면 그 묶음의 `parent`도
  됩니다(묶음에 든 나뉜 Frame 자식). 묶음 파일이 참조한 묶음 파일의 `parent`는 참조한 묶음 파일의 node여야 하므로, 같은
  부모의 묶음이 서로 참조하지 않습니다.
- 하위 파일 root(또는 묶음의 자식)는 참조한 파일 node의 자식이라, `$ref`를 한 번 따라갈 때마다 node 깊이가 하나 이상
  늘어납니다. 문서 깊이 상한(64)보다 깊게 `$ref`를 따라가야 하는 원본은 재귀하기 전에 거부합니다.
- reader는 배치 규칙(어느 Frame이 나뉘었는지, 묶음 경계)을 검사하지 않습니다. 참조 규칙만 맞으면 옛 배치(ADR-0077 결정 1의
  큰 Frame 우선 분할, 접미사 없는 이름)도 그대로 읽습니다.

## Alternatives

| 대안 | 판단 |
|---|---|
| 첫 후보만 View 아래로 좁히고 "큰 Frame부터" 규칙 유지(지적 S00의 제안) | S00은 고치지만 잎이 많은 부모(S05·P03)와 순위 흔들림(S13)이 남습니다. 미선택 |
| 이전 배치를 기억해 유지(hysteresis) | 결과가 모델만의 함수가 아니게 되어 같은 모델이 기기·브랜치마다 다른 파일이 되고, 병합한 결과의 배치가 어느 쪽 이력인지 정할 수 없습니다. 미선택 |
| 묶음 경계를 자식 수 고정 간격(예: 500개마다)으로 | 자식 하나를 앞에 더하면 뒤 묶음의 경계가 모두 밀려 모든 묶음 파일이 바뀝니다. 미선택 |
| 묶음 경계를 StableId만으로(몫 무시) | 몫이 큰 자식이 몰리면 강제 자르기가 잦아 편집이 이웃 묶음으로 번집니다. 몫에 비례한 경계 확률이 평균 묶음 크기를 일정하게 둡니다. 미선택 |
| 둘째 이후 묶음 이름의 접미사를 (부모, 시작 자식)을 함께 넣은 hash 하나로 | 겹치지 않는 것은 같지만, 한 부모의 묶음 파일이 이름에서 부모 접미사를 나눠 갖지 않아 정렬해도 모이지 않고 첫 묶음 이름과 이어 읽기 어렵습니다. 미선택 |
| 나뉜 Frame `$ref`는 부모 파일에 두고 `$ref` 한 줄을 실제 bytes로 셈(검토의 다른 제안) | 실제 줄은 어림보다 짧아(View 파일 `$ref` 4,080개에서 줄마다 약 114 bytes) 거부 경계가 늦춰질 뿐입니다. View slug와 Frame 이름이 가장 길면(`$ref` 경로 168자, 줄 약 187 bytes) 약 5,600개에서 여전히 거부하고, 그때 Frame마다 64 KiB면 약 367 MB로 전체 한도 안입니다. 미선택 |
| 묶음을 더 일찍 시작(부모 몫이 `PART_TARGET_BYTES` 이상이면 묶음) | 경계를 넘을 때 한꺼번에 옮기는 양은 약 1 MiB에서 약 256 KiB로 줄지만(어림, 재지 않음), 자식 목록 전체가 옮겨지는 성질은 같고 경계 위치만 바뀝니다. 대신 지금은 파일 하나인 몫 256 KiB\~1 MiB 부모가 모두 묶음 파일로 나뉘어 중간 크기 문서의 파일이 늘고, 이름으로 찾기 어려운 묶음 파일이 많아집니다. 한 부모가 경계를 넘는 일은 그 부모가 자라는 동안 드물고 그 뒤 편집은 묶음 한두 개만 바꾸므로 지금 기준을 둡니다. 미선택(Consequences의 단점) |
| 묶음을 order_key 순서로 | 순서만 바꾸는 편집(order_key 한 줄)이 node를 다른 묶음 파일로 옮깁니다. StableId 순이면 그 한 줄만 바뀝니다. 미선택 |
| Frame 분할 임계값을 256 KiB로 | 파일 수는 줄지만, 200 KiB짜리 Frame 여럿이 한 부모 아래 있으면 Frame 파일이 아닌 묶음 파일로 나뉘어 이름으로 찾기 어렵습니다. 64 KiB는 ADR-0077이 "따로 떼어 낼 가치가 있는 Frame"으로 이미 쓴 값입니다. 미선택 |
| 페이지·View 파일에도 항상 StableId 접미사 | 같은 ASCII 이름을 두 브랜치가 따로 더하는 경우까지 막지만, 모든 기존 프로젝트의 파일 이름이 바뀌고 ADR-0077이 읽기 쉬움을 이유로 고르지 않은 규칙입니다. 이름을 다 담지 못하는 경우만 붙입니다. 미선택(Consequences의 남은 위험) |
| 비ASCII를 punycode 등 ASCII로 옮겨 쓰기 | 읽기 어렵고, 같은 이름이면 여전히 같은 경로입니다. 미선택 |

## Consequences

- 장점: 어떤 모양의 문서든(View 여럿, 잎 자식 수천 개, 나뉜 Frame 자식 수천 개, 상호작용 기준 fixture) 파일 상한 안에서
  저장하고 다시 엽니다(전체 크기 한도는 ADR-0148). 이름 하나를 바꾼 저장은 그 node가 있는 파일 한 줄만 바꿉니다(부모 몫이
  경계를 넘나드는 경우는 아래 단점). 분할 계획 비용이 node 수에 선형입니다. 한국어 이름 View·페이지가 브랜치마다 다른 파일이
  됩니다.
- 단점: 하위 tree가 64 KiB 이상인 Frame은 문서 전체가 1 MiB보다 작아도 자기 파일이 되어, 중간 크기 문서도 파일이 여럿입니다.
  Frame 하나의 크기가 64 KiB 경계를 넘나들면 그 Frame 내용이 부모 파일과 자기 파일 사이를 옮깁니다. 한 부모의 몫이 파일 한
  개 크기 경계를 넘나드는 편집 하나는 그 부모의 자식 목록 전체(약 1 MiB)를 부모 파일과 묶음 파일 사이에서 옮깁니다. Git에는
  수만 줄 diff로 보이고 다른 브랜치의 같은 부모 편집과 충돌합니다(실측은 결정 2). 묶음 파일 이름은 StableId 접미사라
  사람이 내용으로 짐작하기 어렵습니다(부모 이름 slug는 앞에 둡니다).
- 남은 위험: 두 브랜치가 같은 페이지에 같은 ASCII 이름의 View를 따로 더하면 여전히 같은 파일 경로입니다. 이때는 그 View
  파일 자체가 add/add 충돌로 보입니다. 의미 병합은 merge driver가 다룹니다.

## Compatibility

- 파일 포맷: `schema_version`은 `"4"` 그대로입니다. 기존 파일 종류의 키·값 의미는 바뀌지 않았고, 새 파일 종류
  `stellar-part`(그 형식의 첫 버전 `"4"`)가 생겼습니다. 이 변경 전 reader(앞 commit의 앱·CLI)는 `$ref` 대상의 키 검사에서
  묶음 파일을 거부하므로(오독 없이 열기 실패), 묶음 파일이 있는 원본은 새 버전으로만 열립니다. 묶음 파일은 한 부모의
  나뉘지 않은 내용이 파일 한 개를 넘을 때만 생깁니다. 그런 문서는 이 변경 전에는 저장이 실패했고, 예외는 크기 어림 여유가
  달라진 좁은 범위(이전 어림은 머리 512 bytes·`$ref` 한 줄 128 bytes, 지금은 머리 1 KiB와 View 파일 머리 실측·`$ref` 한 줄
  256 bytes)뿐입니다.
- 묶음 파일에 나뉜 Frame `$ref`를 담는 규칙과 node 없이 `$ref`만 든 묶음은 `stellar-part` 첫 버전의 규칙입니다. 이 ADR의
  처음 구현 commit의 reader는 이런 묶음을 거부하지만(오독 없이 열기 실패), 그 구현만 담긴 기본 브랜치 버전은 없습니다.
  묶음이 생기지 않는 문서의 출력 bytes는 이 규칙과 상관없습니다(Performance).
- 옛 배치(ADR-0077의 큰 Frame 우선 분할, `view.stellar.yaml` 같은 접미사 없는 한국어 이름, 접미사 없는 분할 Frame 파일)는
  그대로 읽습니다. 다음 저장이 새 규칙으로 다시 써서 Git에는 파일 이름 바꾸기(rename)와 Frame 내용 이동으로 보입니다. 따로
  migration step은 없습니다(파일 이름·배치는 의미가 아니고 reader가 식별에 쓰지 않음).
- 공개 API: `SPLIT_CHILD_THRESHOLD`·`MIN_SPLIT_SUBTREE_BYTES`를 없애고 `SPLIT_FRAME_BYTES`·`PART_TARGET_BYTES`를 더했습니다.
  CLI·MCP 출력 형식은 바뀌지 않습니다.
- golden: 추가 root 문서 목록 golden(`documents-v4.stellar.yaml`)의 폴더 이름이 `documents/document/`에서
  `documents/document-<hash>/`로 바뀌었습니다(이름 없는 문서, 결정 4). 앱 창 session 고정 프로젝트
  `crates/runtime/tests/fixtures/window-session-project`는 페이지 "페이지"의 폴더가 `pages/page/`에서
  `pages/page-<hash>/`로 바뀌어 다시 만들었습니다.
- FFI·보호 경로(`crates/core-types`, `crates/storage`, `crates/ffi`, schemas, 성능 예산)는 바꾸지 않습니다.

## Performance

같은 기계(Apple M3 Max, 메모리 36 GB, 다른 빌드가 함께 돌아 부하 있음)에서 release로 같은 명령을 고치기 전과 후에 실행했습니다.

```text
cargo test -p stellar-project --release --test text_project_layout measure_encode_scaling -- --ignored --nocapture
```

View 하나, root 아래 Frame 묶음(묶음마다 Frame 249개)인 문서의 encode 시간(ms). 고치기 전과 후의 시험 binary를 만들어
두고 번갈아 두 번씩 실행했습니다. 기계 부하(load average 29\~41, 코어 14개)가 커서 절대값은 흔들리고, 고치기 전 첫 값은 부하가
낮을 때(load average 약 24) 따로 잰 값입니다. 파일 수·bytes는 고치기 전 49·99·199·399개, 고친 뒤 53·103·203·403개입니다
(64 KiB 이상 Frame마다 파일).

| node | 고치기 전(낮은 부하) | 고치기 전 1·2회 | 고친 뒤 1·2회 |
|---:|---:|---:|---:|
| 12,501 | 955 | 1,091 · 1,077 | 832 · 776 |
| 25,001 | 2,129 | 9,444 · 2,340 | 1,632 · 1,520 |
| 50,001 | 5,067 | 9,673 · 5,311 | 3,628 · 3,162 |
| 100,001 | 15,044 | 22,201 · 18,213 | 8,637 · 7,163 |

- node 수가 두 배가 될 때 고치기 전은 2.2\~3.4배, 고친 뒤는 약 2.0\~2.4배로 늡니다.
- 고친 뒤 encode를 단계별로 한 번 잰 값(임시 시간 출력, commit하지 않음): 100,001 node에서 레코드·node 크기 0.91 s, 분할 계획
  0.05 s, 파일 쓰기(파일마다 쓰고 다시 읽는 검사 포함) 2.8 s, 끝의 decode 검증 2.2 s입니다. 50,001 node의 분할 계획은 0.02 s
  입니다. 점검 기록의 표본에서 고치기 전 100k encode의 약 81%가 분할 계획이었습니다. 남은 시간은 결정 3의 둘째 항목입니다.
- `cargo test -p stellar-runtime --release --lib window_session::source_bench::measure_encode_parts -- --ignored --nocapture`
  (root 아래 Frame 묶음, 묶음마다 Frame 100·100·250개): 고치기 전 1,011 node 56.7 ms(파일 3개), 10,101 node 762.0 ms(93개),
  50,201 node 4,949.0 ms(199개). 고친 뒤 73.5 ms(13개), 692.6 ms(103개), 3,754.1 ms(203개). 고친 뒤 측정의 load average는
  34\~46이었습니다. 작은 문서는 64 KiB 이상 Frame마다 파일이 되어 파일 수가 늘고(파일마다 쓰고 다시 읽는 비용), 큰 문서는
  분할 계획 비용이 빠져 줄었습니다.
- 나뉜 Frame 자식이 많은 부모(Frame마다 약 75 KB, 이름 25,000자 셋)를 같은 기계에서 release로 쟀습니다.

  ```text
  cargo test -p stellar-project --release --test text_project_layout measure_many_split_frames_under_one_parent -- --ignored --nocapture
  ```

  | Frame 자식 | 나뉜 Frame `$ref`를 부모 파일에 둘 때 | 묶음에 담을 때 |
  |---:|---|---|
  | 4,080 | 파일 4,083개, 316,253,359 bytes, 가장 큰 파일 466,206 bytes | 같음(묶음 없음, bytes 같음) |
  | 4,100 | 거부("하위 파일 참조만으로 파일 상한을 넘습니다 … 몫이 약 1050520 bytes") | 파일 4,108개, 317,794,218 bytes, 가장 큰 파일 334,071 bytes, encode 4,125\~4,445 ms |
  | 6,850 | (재지 않음) | 파일 6,863개, 533,303,640 bytes(512 MiB의 99.3%), encode 6,962 ms |

  - 같은 바꿈 뒤 `measure_two_hundred_thousand_nodes`의 두 문서는 파일 803·403개, 194,919,609·99,095,209 bytes로 ADR-0148
    Performance 표와 같습니다(묶음이 생기지 않는 문서의 출력은 그대로).
  - 이 시험의 프로세스 최대 RSS는 약 4.3 GB였습니다(`/usr/bin/time -l`, 6,900개까지 잰 한 번).
- 결과 bytes는 배치 규칙이 바뀌어 고치기 전과 다릅니다(의도한 변경). 같은 모델을 두 번 encode하면 같은 bytes인지는 시험
  (`renaming_one_node_changes_one_line_of_one_file` 등)이 확인합니다.

## Security

- 묶음 파일도 같은 제한 YAML loader(파일당 1 MiB, 중첩 64)로 읽고, `$ref` 규칙(아래쪽 상대 경로, 두 번 참조·참조 없는 파일
  거부)도 같습니다. `$ref`를 따라가는 깊이를 문서 깊이 상한 + 1로 막아, 파일 수가 많은 원본이 재귀로 stack을 다 쓰지 않게
  합니다.
- 전체 크기·파일 수 한도는 ADR-0148입니다.

## Migration

- 기존 텍스트 원본은 그대로 열립니다. 다음 저장이 새 배치로 다시 씁니다(바뀐 파일만 저장 journal 한 거래). 사용자가 할 일은
  없습니다.
- 이 변경 전 저장이 실패하던 문서(View 여럿 + 큰 Frame, 잎 자식이 많은 부모)는 이제 저장됩니다.

## 개정(2026-12-01, 증분 인코딩 ADR-0150과 함께 적용)

- 결정 3의 둘째 항목(파일별 다시 읽기 검사, node를 두 번 직렬화하는 일)은 ADR-0150 결정 2로 정했습니다. encode 본체는
  `incremental::encode_files`이고 이 ADR의 분할 계획(`ViewLayout::plan`)과 파일 목록(`ViewPlan::files`)을 씁니다. 렌더링한
  파일마다 다시 읽어 의미를 비교하고, 끝의 전체 decode 대신 파일 사이 규칙(결정 2·5의 참조 규칙과 `$ref` 깊이 상한)을 따로
  확인합니다. 출력 bytes는 그대로입니다(ADR-0150 개정의 digest 비교). Performance 절의 encode 시간은 옛 끝 decode 검증을
  포함한 값이고, 합친 뒤 저장 시간은 ADR-0150 개정 절에 있습니다.
- 결정 1·3의 "분할 계획은 View tree(node 크기 포함)와 View 파일 머리 크기만의 함수"라는 성질을 증분 인코딩이 씁니다.
  바뀌지 않은 View는 계획을 다시 세우지 않고, 로컬 저장 기록에 남긴 배치(나뉜 Frame, 묶음 부모마다 묶음 첫 자식)를 그
  tree 위에 다시 세웁니다. 이 성질을 바꾸면 `incremental_tests::the_split_plan_of_a_view_depends_only_on_its_own_tree`가
  실패하고, 증분 인코딩의 비교 조건과 `ENCODER_REVISION`을 함께 고쳐야 합니다.
- 결정 5의 "`$ref`를 한 번 따라갈 때마다 node 깊이가 하나 이상 늘어납니다"는 묶음에 든 나뉜 Frame 자식에는 맞지
  않습니다. 그 Frame root의 부모는 묶음의 부모이므로, 묶음 파일과 그 Frame 파일을 차례로 따라가는 두 번에 node 깊이는
  하나만 늡니다. 그래서 문서 깊이 상한 안의 문서라도 묶음과 나뉜 Frame이 깊이마다 겹치면 `$ref` 깊이 상한(64 + 1)을 넘을
  수 있습니다(코드로 따진 결과이고 그런 문서를 만들어 실행하지는 않았습니다). encode는 이런 배치를 쓰기 전에
  `Unsupported`로 거부합니다(ADR-0150 개정의 파일 사이 확인). 통합 전에는 끝의 전체 decode가 같은 배치를 거부했습니다.

## 개정(2026-12-01, 교차 검토 보완)

- Consequences 장점의 "어떤 모양의 문서든 … 파일 상한 안에서 저장하고 다시 엽니다"에는 위 개정이 적은 예외가 있습니다.
  깊이마다 묶음과 나뉜 Frame이 겹치는 문서는 `$ref` 깊이 상한(64 + 1)에 닿아 encode가 저장을 거부합니다(코드로 따지면 node
  깊이 33 정도에서 단마다 1 MiB가 넘는 형제와 64 KiB 이상 Frame 자식이 있을 때, 전체 약 33 MiB로 전체 한도 안). 그런 문서를
  만들어 실행하지는 않았습니다. 거부는 저장 실패로 알려지고 원본은 바뀌지 않습니다.
- Consequences 단점에 더합니다: 이 분할 규칙은 편집 하나가 node를 다른 파일로 옮기게 합니다(Frame이 64 KiB를 넘거나 내려옴,
  파일이 1 MiB를 넘어 묶음이 생기거나 없어짐). 한 branch가 이런 편집을 하고 다른 branch가 옮겨진 node를 지우면, Git은 각
  파일을 따로 병합하므로 driver 없는 일반 Git은 충돌 없이 삭제를 잃습니다(옮긴 쪽의 새 파일이 지운 node를 다시 담음).
  의미 병합 driver는 이 꼴을 찾아 conflict로 남기고 conflict 세션이 세 쪽 commit 전체로 병합합니다(ADR-0153 개정 3). 그래서
  텍스트 원본 프로젝트는 `stellar merge-driver install`을 전제로 합니다.

## 개정(2026-12-01, 텍스트 원본 후속: `$ref` 깊이와 묶음 시작 경계)

- **`$ref` 깊이(결정 5).** 위 두 개정이 적은 예외를 닫습니다. reader와 encoder의 파일 사이 확인은 `$ref`를 문서 깊이 상한의
  두 배(128번)까지 따라갑니다([ADR-0164](ADR-0164-text-source-io-limits-and-merge-followups.md) 결정 4). 깊이를 늘리지 않는
  `$ref`는 묶음 파일이 참조한 Frame 하위 파일뿐이고(같은 parent의 묶음끼리는 참조하지 못하고 다른 묶음을 참조하면 깊이가
  늚), 그래서 `$ref` 두 번에 node 깊이가 하나 이상 늘므로 문서 깊이 상한 안의 모든 문서가 이 안에 듭니다. 분할 규칙과 출력
  bytes는 그대로입니다. 깊이 36까지 깊이마다 묶음과 나뉜 Frame이 겹치는 약 38 MB 문서(`$ref` 66번 넘게)를 만들어 저장·다시
  읽기를 확인했습니다(시험 `text_project_layout::deep_part_and_split_frame_chains_save`, 고치기 전에는 저장 거부). 결정 5의
  "`$ref`를 한 번 따라갈 때마다 node 깊이가 하나 이상"은 "두 번 따라갈 때마다"로 읽습니다.
- **묶음 시작 경계(결정 2).** 묶음을 `PART_TARGET_BYTES`(256 KiB)부터 시작하는 대안을 재고 고르지 않았습니다(ADR-0164 결정 3).
  경계 하나를 넘는 편집의 이동은 더한 줄 38,094 → 9,514로 줄지만, 경계가 256 KiB로 옮겨 Rectangle 약 600\~2,400개 목록처럼 더
  흔한 크기의 부모가 경계를 넘고 묶음 파일로 나뉘며(그런 부모 20개 문서에서 파일 23 → 120개), 기존 원본이 다음 저장에서 한 번씩
  다시 배치됩니다. 결정 2의 남은 비용(경계를 넘는 편집이 자식 목록 전체를 옮김)은 그대로입니다.
