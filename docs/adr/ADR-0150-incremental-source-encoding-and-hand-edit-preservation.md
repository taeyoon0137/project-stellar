# ADR-0150: 원본 저장을 증분 인코딩하고 의미가 바뀐 파일만 쓴다

## Status

Accepted (2026-12-01). 작업 묶음 "저장 경로 증분화와 손 편집 보존"의 결정입니다. ADR-0088 Performance가 뒤로 미룬
증분 인코딩을 하고, 텍스트 원본 v4(ADR-0077) 쓰기에 "의미가 바뀐 파일만 쓴다"는 저장 규칙을 더합니다. 원본 → cache →
stamp 순서(ADR-0088 결정 3, ADR-0113 결정 3)와 Git이 담는 원본 형식은 그대로입니다.

## Context

- 이름 하나를 바꾼 저장도 프로젝트 전체를 다시 인코딩했습니다. 그 안에서 node를 크기 추정용과 파일 본문용으로 두 번
  직렬화했고, 파일마다 checked writer가 출력을 다시 해석했고, 끝에서 전체 파일 집합을 다시 decode해 의미를 비교했습니다.
  같은 텍스트를 두 번 해석한 셈입니다. 원본 파일 집합 hash도 저장 한 번에 다섯 번 계산했습니다. 점검 측정(DEV-MAC)은
  5만 node 이름 하나 저장 약 3.3초(CLI), runtime 50,201 node encode 약 4.7초(decode 약 1.0초)였습니다.
- cache로 연 창의 첫 저장은 컴포넌트·token·이미지만 얻으려고 디스크 원본 전체를 decode했습니다.
- 저장은 인코딩 결과가 디스크 bytes와 다른 파일을 모두 썼습니다. reader는 주석과 비정규 표기(따옴표 유무, 들여쓰기)를
  받으므로, 사용자가 손으로 주석을 단 다른 View·catalog·컴포넌트 파일이 관계없는 저장에서 정규형으로 다시 쓰이고 주석이
  사라졌습니다. 원본에서 연 창의 맞춤 쓰기도 손 편집 파일을 다시 썼습니다. ADR-0088 결정 5의 "창 저장은
  `components/`·`tokens/` 파일을 바꾸지 않음"과 ADR-0061 결정 4의 "무변경 요청은 기존 bytes를 보존"이 손 편집된 파일에서
  깨졌습니다.
- 분할 계획 함수(`ViewLayout::splits` 등)와 파일 한도 검사는 다른 작업 묶음(분할 규칙과 쓰기 한도) 몫입니다. 이 ADR은
  인코딩 진행 순서·확인·저장 판정만 정합니다.

## Decision

### 1. 인코딩은 파일 단위이고, 기준이 있으면 증분이다

`source_v4::incremental::encode_files`가 인코딩 본체입니다. `source_v4::project::encode`는 기준 없이 이 함수를 부르는 형태로
남습니다(출력 bytes 같음).

- 기준(`EncodeBase`)은 직전 인코딩의 문서 레코드와 그 인코딩의 기록(`LayoutRecord`: View마다 하위 파일로 나눈 Frame,
  node마다 크기 추정값)입니다. 두 값은 같은 인코딩에서 나온 짝이어야 합니다.
- node 입력(레코드·modifier stack·layout·가이드)이 기준과 같으면 그대로인 node입니다. 크기 추정은 기준 값을 씁니다.
- View 머리(이름·root·변수·Variant·파일 경로)가 같고 그 View tree 안에 바뀌거나 지운 node가 없으면 View 전체가
  그대로입니다. 분할 계획을 다시 세우지 않고 그 파일들은 렌더링하지 않습니다(`FileOutput::Unchanged`).
- 바뀐 View는 분할 계획을 새로 세운 뒤 파일마다 기준 계획과 비교합니다. 경로·담은 node 집합·`$ref` 목록·머리가 같고
  담은 node가 모두 그대로이면 그 파일은 렌더링하지 않습니다.
- 위 두 비교는 View의 분할 계획이 그 View tree만으로 정해질 때만 맞습니다. 그런데 지금 분할 계획 함수
  (`ViewLayout::splits`)는 직계 자식이 한도(`SPLIT_CHILD_THRESHOLD`)를 넘는 Frame을 문서 전체에서 골라 출발합니다.
  그래서 그런 Frame이 View tree 밖에 하나라도 있으면 그 View의 계획은 다른 View의 편집에 따라 달라집니다. 그런 View는
  기록과 비교하지 않고 전체 인코딩과 같이 계획을 새로 세워 모든 파일을 렌더링합니다. 그 계획은 tree 밖 Frame의 파일을
  담으므로 결정 2의 파일 사이 확인이 거부합니다. 넓은 Frame은 저장마다 한 번 셉니다(node 수에 비례).
- 문서 파일·catalog·Context 파일은 작아서 매번 렌더링합니다.
- 렌더링한 파일의 bytes는 기준 없는 전체 인코딩과 같고, 렌더링하지 않은 파일은 기준 인코딩의 bytes와 같습니다(같은 입력의
  같은 함수). 그대로 둔 View·파일의 구성도 전체 인코딩의 구성과 같으므로 결정 2의 확인도 같은 판정을 냅니다. 그래서 같은
  입력이면 증분 결과는 전체 인코딩과 판정(성공·거부와 그 이유)이 같고, 성공하면 byte 단위로 같습니다. 저장 기록이 있든
  없든, 어느 View를 편집했든 같습니다. 조건은 둘입니다. 기준 레코드와 기록이 같은 인코더 판의 같은 인코딩에서 나온
  짝이어야 하고(결정 3), View의 분할 계획이 그 View tree와 위 출발 집합만으로 정해져야 합니다. 분할 계획 함수가 다른
  입력을 보게 바뀌면(분할 규칙 묶음) 위 비교 조건도 함께 고칩니다. 지금 규칙은
  `incremental_tests::the_split_plan_seeds_from_the_whole_document`가 고정하므로, 규칙이 바뀌면 이 시험이 실패해 그때를
  알립니다.
- 무작위 편집을 이어 가며 증분 결과와 전체 결과를 비교하는 시험(`incremental_tests`)이 이를 확인합니다. 한 View 편집만으로
  다른 View 쪽 Frame이 한도를 넘게 넓어지는 경우와, 그렇게 넓어진 뒤 어느 View를 편집하는 경우도 증분·전체 판정을
  비교합니다(`widening_a_frame_by_an_edit_in_another_view_is_judged_like_the_full_encoding`,
  `a_wide_frame_in_another_view_is_rejected_or_written_so_that_it_reads_back`).

### 2. 손실 확인은 렌더링한 파일마다 한 번 한다

- node는 한 번만 렌더링합니다. 크기 추정은 `nodes:` 아래 항목 하나짜리 문서의 길이이고, 같은 항목 텍스트를 파일 본문에
  이어 붙입니다(`yaml::writer::write_canonical_pairs`·`write_canonical_item`, 이어 붙인 결과가 `write_canonical`과 같음을
  시험이 확인).
- 파일별 checked writer의 다시 읽기와 끝의 전체 decode를 없애고, 렌더링한 파일마다 제한 loader로 한 번 읽어 그 파일이 담은
  의미(머리, node마다 레코드·stack·layout·가이드, `$ref` 목록)가 입력과 같은지 비교합니다. 문서 파일·catalog·Context·
  컴포넌트·token 파일도 decode와 같은 함수로 읽어 비교합니다. 다르면 지금과 같이 "다중 파일 원본으로 정확히 복원할 수 없는
  의미"로 거부합니다. 해석 오류는 그대로 돌려줍니다(checked writer의 `NotReloadable`·`RoundTripMismatch` 대신 loader 오류나
  위 문장).
- 파일 하나씩의 비교로는 파일 사이 규칙을 볼 수 없으므로, 인코딩 끝에서 따로 확인합니다(`verify_file_graph`, node 수에
  비례). View마다 View 파일에서 `$ref`로 닿는 파일 집합이 그 View의 결과 파일 집합(렌더링한 파일과 그대로 둔 파일)과
  같고 파일마다 한 번씩만 닿아야 합니다. 모든 node는 정확히 한 파일에 있어야 합니다. 파일 root가 아닌 node의 부모는 같은
  파일에, 하위 파일 root의 부모는 그 파일을 참조한 파일에, View root의 부모는 없어야 합니다. 두 파일이 한 경로를 다투면
  안 됩니다. 그대로 둔 파일의 구성은 기준 레코드와 기준 기록으로 셉니다(디스크에 남는 것이 기준 인코딩의 파일이므로).
  어기면 reader가 거부할 배치이므로 "정확히 복원할 수 없는 의미"(`Unsupported`)로 거부하고 아무것도 쓰지 않습니다.
- 처음에는 이 규칙을 분할 계획의 구성(`members`)과 `validate_document`가 보장한다고 보고 확인을 두지 않았습니다. 그런데
  분할 계획 함수(`ViewLayout::splits`)는 직계 자식이 한도를 넘는 Frame을 문서 전체에서 고르므로, View가 둘 이상이고 그런
  Frame이 하나라도 있으면 다른 View 폴더에 참조 없는 파일을 만들고 같은 node를 두 파일에 넣었습니다. 옛 끝 decode는 이를
  거부했는데, 확인이 없으면 다시 읽을 수 없는 원본을 쓰고 성공을 보고합니다. 그래서 위 확인을 둡니다. 분할 계획 함수
  자체의 수정은 분할 규칙 묶음 몫입니다. 그 수정 전에는 그런 문서(View가 둘 이상이고 직계 자식이 한도를 넘는 Frame이
  있는 문서)의 저장이 저장 기록 유무와 편집한 View에 관계없이 고치기 전과 같이 거부됩니다.
- 위 확인만으로는 부족했습니다. 처음 구현은 결정 1의 "View 전체가 그대로" 판정이 다른 View tree의 넓은 Frame을 보지
  않았습니다. 그래서 넓은 Frame이 든 View만 편집해 그 Frame이 한도를 넘게 되면, 넓은 Frame이 없는 View를 "그대로"로
  두어 확인을 통과하고 저장에 성공했습니다. 전체 인코딩이었다면 거부했을 원본입니다. 그 뒤에는 그 View를 편집하거나
  기록이 없을 때에야 거부했습니다. 같은 입력의 판정이 저장 이력과 로컬 cache에 따라 달라진 것입니다(쓴 원본은 다시
  읽히므로 데이터 손실은 아님). 결정 1의 "tree 밖 넓은 Frame" 조건이 이를 막습니다.

### 3. 인코딩 기록을 원본 상태 하나에 묶어 로컬에 남긴다

- 원본을 쓴 writer는 저장 뒤 원본을 설명하는 기록(`session::SourceLayout`)을 `.stellar/cache/text-source.layout`에 남깁니다.
  내용은 설명하는 원본 파일 집합 digest, 디스크 bytes가 정규 텍스트와 다르지만 의미가 같은 파일의 정규 hash(결정 4),
  `LayoutRecord`입니다. 첫 줄 `stellar-text-source-layout 2`, 다음에 기록을 만든 인코더 지문, 끝에 앞 bytes 전체의
  SHA-256을 둡니다.
- 기록은 digest가 지금 원본과 같고 기록을 만든 인코더 지문(Compatibility)이 지금 인코더와 같을 때만 씁니다. 없거나
  깨졌거나 다른 원본·다른 인코더의 기록이면 기준 없이(전체) 인코딩하고 새 기록을 남깁니다. 기록이 어느 View의 분할로 그
  View tree 밖의 Frame을 적고 있거나 그 View tree 밖에 넓은 Frame이 있으면(결정 1) 그 View는 기록을 쓰지 않고 분할
  계획을 새로 세웁니다. 기준이 있는 인코딩이
  거부하면(옛 크기 추정 때문에 파일 상한을 넘는 경우 등) 한 번 기준 없이 다시 인코딩하고, 그것도 거부하면 저장이
  실패합니다. 기록은 지워져도 되는 cache라 fsync하지 않습니다(잘린 파일은 끝 hash로 걸러짐). temp 파일은 `create_new`로
  만들어 이미 있는 이름·symlink를 열지 않습니다.
- 기준 레코드는 그 원본과 같은 의미로 읽은 문서여야 합니다. 앱 창은 원본·cache가 짝인 열기(Cache)나 원본에서 읽은 열기
  (FromText), 저장, 외부 변경 반영 때의 문서 레코드를 기준으로 쥡니다(`ProjectWindowSession::saved_source`). 문서 밖 의미
  파일만 바뀐 반영은 기록의 digest만 고칩니다(`SourceLayout::rebased`). CLI·MCP 쓰기는 바꾼 문서와 그 문서를 연 때의
  레코드를 받습니다(`snapshot::save::save_edited_document`, `stellar apply`가 씀). cache가 원본보다 앞선 snapshot(Forward)은
  기준을 쓰지 않습니다.

### 4. 의미가 바뀐 파일만 쓴다

`session::plan_source_save`가 앱 창·CLI·MCP·엔진 session(`session::commit`)의 공통 판정입니다.

- 렌더링한 텍스트가 디스크 bytes와 같으면 쓰지 않습니다.
- 다르면 디스크 파일을 제한 loader로 읽은 값이 새 텍스트의 값과 같은지 봅니다(주석·따옴표·들여쓰기·흐름 표기만 다른
  경우). 같으면 쓰지 않고 디스크 bytes를 둡니다. 컴포넌트 원본은 디스크 파일을 읽어 다시 쓴 정규 텍스트가 같아도 같은
  의미입니다(읽기 전용 v1\~v3 문법 포함). 이 판정은 기록에 남겨 다음 저장이 다시 읽지 않습니다. 디스크 bytes가 base
  hash와 다르면 같은 의미로 보지 않고 정규 텍스트로 씁니다(저장 journal의 기대 hash가 외부 변경을 거부함).
- 컴포넌트·interface·token set 파일은 원본이 처음 생길 때(문서 파일이 아직 없을 때)만 렌더링합니다. 원본이 있으면 디스크
  것을 그대로 둡니다. 앱 창·CLI·MCP 저장은 문서 밖 의미를 바꾸지 않기 때문입니다. 그래서 cache로 연 창의 writer는 원본
  전체를 decode하지 않고 catalog(이미지 record)만 읽습니다. 엔진 session의 저장(`session::commit`)은 문서 밖 의미까지
  다루므로 그 파일도 렌더링하되 같은 판정을 받습니다.
- 지울 파일은 이 저장이 다루는 경로(문서 파일, catalog, Context, `pages/`, 렌더링했으면 문서 밖 의미 파일) 가운데 결과에
  없는 것입니다.
- 한계: 의미가 바뀐 파일은 정규 텍스트로 쓰므로 그 파일의 주석은 사라집니다. 키 순서를 바꾼 파일은 값이 달라 다시 씁니다.
  손으로 바꾼 파일 이름은 그 경로를 참조하는 파일이 다시 쓰일 때 정규 이름으로 돌아갑니다(경로는 분할·이름 규칙이 정함).

### 5. 창 writer는 원본 전체를 읽지 않는다

캡처 뒤 다른 writer가 문서 밖 의미 파일만 바꿨어도 창 저장은 그 파일을 건드리지 않으므로 그대로 성공합니다. 창의 원본 base는
그 파일의 옛 hash를 가진 채로 남고, 감시가 보내는 외부 변경 반영(ADR-0088 결정 5·6)이 그 변화를 받아 base와 기록을
맞춥니다. 저장 뒤 base·stamp는 "저장 전 base + 이번 변경"이므로(ADR-0151 결정 1) 그 사이 다른 파일이 바뀌었으면 다음 열기가
원본에서 cache를 다시 만듭니다(데이터 손실 없음).

## Alternatives

- **CLI는 매번 전체 인코딩, 앱만 메모리 기준으로 증분**: CLI·MCP가 같은 원본을 편집하는 것이 핵심 사용 방식이라 CLI 저장이
  문서 크기에 비례하면 목표에 맞지 않습니다. 기록을 로컬에 남겨 CLI도 증분합니다.
- **transaction ChangeSet으로 바뀐 node를 추적**: undo·redo·외부 변경 반영·reconciliation이 얽혀 누락 위험이 큽니다. 기준
  레코드와 node 입력을 비교하는 것은 O(문서)이지만 직렬화보다 훨씬 싸고 어떤 경로의 변경이든 잡습니다.
- **View 단위로만 증분**: 점검의 대표 사례(5만 node 한 View)는 하나도 줄지 않습니다. 파일 단위까지 비교합니다.
- **정규 텍스트 전체를 기록에 보관**: 원본 크기만큼 메모리·디스크를 더 씁니다. 크기 추정·분할 집합만 두고, 그대로인 파일은
  "기준과 같은 bytes"로 표시합니다.
- **reader가 주석·비정규 표기를 거부**: 사람이 원본을 손으로 고치고 Git 도구로 병합하는 사용을 막습니다.
- **손으로 정한 파일 이름을 StableId로 짝지어 보존**: 파일 경로를 정하는 분할·이름 규칙(다른 작업 묶음)과 함께 정할
  형식 결정이라 이번에 하지 않았습니다(한계로 적음).
- **기록 파일을 fsync**: 저장마다 fsync가 하나 늘어납니다. 기록은 없거나 깨져도 전체 인코딩으로 돌아가는 cache입니다.

## Consequences

- 이름 하나 바꾼 저장에서 렌더링·해석하는 파일은 그 node가 든 파일과 문서 파일·catalog(·Context)입니다. 남는 O(문서)
  작업은 레코드 비교·`validate_document`·cache chunk 직렬화·(바뀐 View의) 분할 계획 계산입니다. 분할 계획의 선형화는
  분할 규칙 묶음 몫입니다.
- 관계없는 저장과 원본에서 연 창의 맞춤 쓰기가 손 편집 파일(주석·표기)을 다시 쓰지 않습니다. 컴포넌트·token 파일은 앱
  창·CLI·MCP 저장이 쓰지 않습니다.
- `.stellar/cache/`에 로컬 파일 하나가 더 생깁니다(5만 node 약 1 MiB).
- 기록을 쓰지 못해도 저장은 성공입니다. 그 이유는 `SourceCommit::layout_error`로 돌려줍니다. 앱 창은 로그로 남기고,
  CLI·MCP 쓰기는 `cache_stale`(로컬 cache를 맞추지 못함, 다음 쓰기가 맞춤)로 알립니다. 엔진 session 저장은 무시합니다.
- 앱 창은 증분 기준으로 열기·저장·외부 변경 반영 때의 문서 레코드 사본을 하나 더 쥡니다(`saved_source`). 저장 직후에는
  저장 snapshot과 공유하지만 다음 편집부터 저장 전까지는 따로 남습니다. 실측(DEV-MAC, release, 모든 node가 Frame인 한
  View 문서, `cargo test -p stellar-runtime --release --test saved_source_memory -- --ignored --nocapture`)으로 node당 약
  290\~360 bytes입니다: 10,101 node 3.5 MiB(문서 모델 5.9 MiB), 50,201 node 13.9 MiB(26.9 MiB), 200,401 node
  55.7 MiB(106.9 MiB). node마다 입력 지문만 쥐어 줄이는 방식은 비교 규칙을 바꾸는 일이라 후속으로 남깁니다.
- cache로 연 창은 원본 전체를 해석하지 않으므로, 첫 저장 뒤에도 외부 변경 반영이 문서 밖 의미를 받기 전까지 창의 문서 밖
  의미(`SourceMode::Text`의 `library`)를 모릅니다. 고치기 전에는 첫 저장이 원본 전체를 해석해 이 값을 채웠습니다. 그래서
  그 사이 다른 writer가 컴포넌트·token·asset 파일을 바꾸면 에이전트 lease 판정(`agent_observe::library_change`)이
  바뀐 resource를 세지 못하고, 외부 resource lease를 쥔 이 창의 에이전트 세션을 모두 끝냅니다(fail closed, 모듈 문서의
  "기억한 의미가 없던 창" 규칙). 세션을 덜 끝내려고 저장마다 원본 전체를 해석하는 비용(5만 node 약 1초)을 되살리지
  않습니다. 결과는 세션이 더 많이 끝나는 쪽이고 lease를 어긴 편집을 놓치지는 않습니다.

## Compatibility

- Git이 담는 원본 형식과 인코딩 bytes는 그대로입니다(golden·freeze 시험과 무작위 비교 시험 통과). 원본 형식 버전은 바꾸지
  않습니다.
- 새 로컬 cache 파일 `.stellar/cache/text-source.layout`(버전 2). 첫 줄 다음에 기록을 만든 인코더 지문
  (`incremental::encoder_fingerprint`: 원본 쓰기 버전, `incremental::ENCODER_REVISION`, 분할 상수
  `SPLIT_CHILD_THRESHOLD`·`SPLIT_FILE_BYTES`·`MIN_SPLIT_SUBTREE_BYTES`)을 둡니다. 없거나 깨졌거나 버전·지문이 다르면
  기록 없음으로 봅니다(오류 아님). 이 묶음의 첫 빌드가 남긴 버전 1 기록도 기록 없음입니다.
- 기록의 분할 집합과 node 크기 추정은 인코더 판의 함수입니다. 그래서 같은 입력의 인코딩 결과(파일 배치·이름·bytes)나
  크기 추정 방식을 바꾸는 변경(분할 규칙, node·파일 writer 출력, 파일 이름 규칙)은 `ENCODER_REVISION`을 하나 올립니다.
  분할 상수는 지문에 직접 들어가므로 따로 올리지 않아도 됩니다. 출력이 바뀌면
  `incremental_tests::the_encoder_revision_names_its_output`(고정 문서 묶음의 전체 인코딩 digest와 판을 짝으로 고정)이
  실패해 올릴 때를 알려 줍니다. 판이 다른 기록은 버리므로 옛 기록 때문에 증분 결과가 전체 인코딩과 달라지지 않습니다.
- 그 묶음은 분할 문서, 두 View 문서, 무작위 문서 넷, 그리고 고정 문서 하나(`incremental_tests::rich_document`)입니다.
  무작위 문서는 컴포넌트 instance·layout record(auto layout)·가이드·View 변수와 Variant를 만들지 않으므로, 처음 묶음은 그
  node·View 머리 writer 출력이 바뀌어도 digest가 그대로였습니다(그 출력을 담은 파일이 묶음에 하나도 없음을 확인). 고정
  문서는 컴포넌트 instance·modifier·도형·글·경로·이미지 node에 auto layout·가이드와 그리드·View 변수와 Variant를 더한
  것입니다. 고정 문서를 더해 digest 값만 바뀌었고 인코더 출력은 그대로이므로(더하기 전 묶음이 옛 digest와 같음을
  확인) 판은 1 그대로입니다.
- 공개 Rust API 추가: `document_io::source_v4::incremental`(`encode_files`·`ProjectInput`·`LibraryInput`·`EncodeBase`·
  `LayoutRecord`·`ViewSplits`·`EncodedFiles`·`FileOutput`·`is_library_file`·`ENCODER_REVISION`·`encoder_fingerprint`),
  `document_io::session::SourceCommit::layout_error`, `document_io::session`(`SourceLayout`·
  `read_layout`·`write_layout`·`LAYOUT_PATH`·`DocumentSave`·`SourceTexts`·`SourcePlan`·`plan_source_save`·
  `commit_source_plan`·`source_primary`·`source_images`·`SourceBase::applied`), `yaml::writer::{write_canonical_pairs,
  write_canonical_item}`, `ops::snapshot::save::save_edited_document`.
- 인코딩 거부 문장: 파일별 checked writer 오류 대신 loader 오류 또는 "정확히 복원할 수 없는 의미" 문장입니다. 오류 종류
  (`Invalid`·`Unsupported`)는 같습니다. 다만 파일 사이 규칙을 어긴 배치(참조 없는 파일 등)는 옛 끝 decode의 `Invalid`
  대신 `Unsupported`이고, "정확히 복원할 수 없는 의미" 문장 뒤에 같은 이유(예: "어디서도 참조하지 않은 파일: 경로")를
  붙입니다.

## Performance

DEV-MAC(Apple Silicon, release). 다른 작업 묶음이 동시에 빌드·시험해 load average가 10\~38이었으므로 고치기 전·후
바이너리를 같은 시간대에 번갈아 실행했고(앱 경로 세 번, CLI 두 번) 범위를 적습니다. 저장 전체 시간은 fsync 대기가 부하에
따라 크게 흔들려, CPU 구간(writer의 직렬화·원본 인코딩)과 CLI의 user+sys CPU 시간을 함께 적습니다.

앱 창 저장(`cargo test -p stellar-runtime --release --lib window_session::source_bench -- --ignored --nocapture
--test-threads=1`, `measure_multi_view_save_and_sync`, 저장마다 다른 View의 이름 하나):

| 문서 | 항목 | 고치기 전 | 고친 뒤 |
|---|---|---:|---:|
| View 20개·10,220 node | writer 직렬화+인코딩 p50 | 623\~726 ms | 57\~64 ms |
| View 50개·51,050 node | writer 직렬화+인코딩 p50 | 3,278\~5,020 ms | 210\~258 ms |
| View 50개·51,050 node | cache로 연 뒤 첫 저장의 직렬화+인코딩 | 4,710\~5,638 ms | 204\~472 ms |
| View 50개·51,050 node | 저장 전체 p50 | 4,313\~6,767 ms | 503\~1,997 ms |
| View 20개·10,220 node | 자기 저장 뒤 반영(Unchanged) p50 | 61\~87 ms | 32\~36 ms, event 목록 8\~13 ms |
| View 50개·51,050 node | 자기 저장 뒤 반영(Unchanged) p50 | 295\~575 ms | 167\~235 ms, event 목록 16\~20 ms |

"event 목록"은 감시가 자기 저장이 쓴 파일만 알린 반영입니다(ADR-0151 결정 4). 고친 뒤 저장 전체는 journal·cache·stamp의
fsync가 대부분입니다(표본 수집에서 writer CPU 구간은 저장 전체의 약 1/10).

한 View에 50,201 node(`measure_text_source_open_and_save`): 저장의 직렬화+인코딩 p50이 5,508\~5,922 ms에서 2,785\~3,586 ms가
되었습니다. 남은 시간은 바뀐 View의 분할 계획 계산(`ViewLayout::splits`, 분할 규칙 묶음 몫)이 대부분입니다. 기준 없는 전체
인코딩(`measure_encode_parts`, 세 번의 중앙값)은 10,101 node 945 → 634 ms, 50,201 node 6,685 → 4,657 ms입니다.

CLI(`/usr/bin/time -p stellar apply <프로젝트> <입력>`, 이름 하나, 같은 사본에 세 번):

| 프로젝트 | 고치기 전 CPU(real) | 고친 뒤 첫 쓰기(기록 없음) | 고친 뒤 다음 쓰기 |
|---|---:|---:|---:|
| 50,000 node 한 View(분할 파일 96개) | 3.37\~3.46 s(3.5\~4.2 s) | 1.97\~2.02 s | 1.24\~1.29 s(1.8\~2.0 s) |
| 50,000 node 여러 View(파일 102개) | 4.49\~4.76 s(4.7\~6.4 s) | 2.21\~2.31 s | 0.80\~1.00 s(0.9\~1.9 s) |

두 경우 모두 바뀐 원본 파일은 하나입니다. 결과 bytes는 고치기 전과 같습니다(golden·freeze 시험, 무작위 증분·전체 비교 시험).

파일 사이 규칙 확인(결정 2)과 인코더 지문(결정 3)을 더하기 전·후 release 바이너리를 같은 기계에서 번갈아 세 번 쟀습니다
(load average 11\~19, 같은 명령). 차이는 같은 바이너리를 되풀이한 흔들림 범위 안입니다.

| 경로 | 더하기 전 | 더한 뒤 |
|---|---:|---:|
| CLI 다음 쓰기 CPU, 50,000 node 한 View(분할 파일 96개) | 1.24\~1.34 s | 1.26\~1.35 s |
| CLI 다음 쓰기 CPU, 50,000 node 여러 View(파일 102개) | 0.79\~0.95 s | 0.80\~0.90 s |
| CLI 첫 쓰기(기록 없음) CPU, 한 View / 여러 View | 1.96\~2.22 s / 2.18\~2.42 s | 2.13\~2.17 s / 2.17\~2.22 s |
| 앱 창 writer 직렬화+인코딩 p50, View 20개·10,220 node | 54.6\~56.3 ms | 53.2\~58.0 ms |
| 앱 창 writer 직렬화+인코딩 p50, View 50개·51,050 node | 181.9\~237.5 ms | 205.9\~416.4 ms |
| 한 View 50,201 node 저장의 직렬화+인코딩 p50(두 번) | 2,455\~2,608 ms | 2,318\~2,908 ms |
| 기준 없는 전체 인코딩, 50,201 node | 3,532\~4,080 ms | 3,731\~4,118 ms |

View 50개의 416.4 ms는 셋째 바퀴 값이고, 같은 바퀴의 전체 인코딩(10,101 node)도 다른 바퀴(480\~509 ms)의 두 배인
1,058 ms라 부하가 몰린 때였습니다. 나머지 두 바퀴는 205.9·258.1 ms(더하기 전 237.5·181.9 ms)입니다. 명령: CLI는
`/usr/bin/time -p stellar apply <새 사본> <이름 변경 입력>` 세 번, 앱 창은 `window_session::source_bench`의
`measure_multi_view_save_and_sync`·`measure_text_source_open_and_save`·`measure_encode_parts`(release 시험 binary,
`--ignored --nocapture --test-threads=1`)입니다.

결정 1의 "tree 밖 넓은 Frame" 조건을 더하기 전·후 release 바이너리도 같은 기계에서 번갈아 쟀습니다(load average
4.8\~14.2, 위와 같은 명령, 앞 표는 세 바퀴, 전체 인코딩은 네 바퀴를 더해 일곱 바퀴).

| 경로 | 더하기 전 | 더한 뒤 |
|---|---:|---:|
| CLI 다음 쓰기 CPU, 50,000 node 한 View(분할 파일 96개) | 1.22\~1.34 s | 1.21\~1.31 s |
| CLI 다음 쓰기 CPU, 50,000 node 여러 View(파일 102개) | 0.75\~0.89 s | 0.77\~0.85 s |
| CLI 첫 쓰기(기록 없음) CPU, 한 View / 여러 View | 1.89\~2.05 s / 2.07\~2.29 s | 1.91\~2.03 s / 2.03\~2.23 s |
| 앱 창 writer 직렬화+인코딩 p50, View 20개·10,220 node | 55.5\~57.9 ms | 54.9\~56.3 ms |
| 앱 창 writer 직렬화+인코딩 p50, View 50개·51,050 node | 193.7\~213.0 ms | 188.2\~201.4 ms |
| 기준 없는 전체 인코딩, 10,101 node(중앙값) | 458\~570 ms(466 ms) | 465\~492 ms(479 ms) |
| 기준 없는 전체 인코딩, 50,201 node(중앙값) | 3,362\~4,191 ms(3,422 ms) | 3,398\~3,584 ms(3,522 ms) |

전체 인코딩의 중앙값 차이(약 3%)는 같은 바이너리를 되풀이한 범위가 겹치는 흔들림입니다. 더한 계산(넓은 Frame 세기)만
시간을 재는 임시 빌드로 따로 재면 10,101·50,201 node 전체 인코딩에서 3 µs, View 50개·51,050 node 저장에서 6\~9 µs,
프로세스의 첫 호출(1,011 node) 35 µs였습니다(이 측정 코드는 남기지 않음).

성능 예산(`config/performance-budgets.yaml`)은 바꾸지 않았습니다. 열기·저장 예산은 기준 장비(REF-MAC) 실측과 분할 계획
선형화 뒤에 정합니다. 그 전까지 한 node 이름 변경이 렌더링하는 파일 수를 세는 시험(`a_rename_inside_one_split_file_renders_only_that_file`,
`a_cli_write_over_a_recorded_source_renders_only_the_changed_files`)이 증분 성질의 회귀를 막습니다.

## Security

- 기록 파일은 프로젝트 안 로컬 cache입니다. 읽기는 64 MiB 상한과 끝 hash로 검사하고, 그 안의 경로 문자열은 비교 key로만
  쓰고 파일 경로로 합치지 않습니다. 쓰기는 `create_new` temp(symlink·기존 이름을 열지 않음) → rename입니다.
- 손 편집 판정은 base에 있는 경로만 `design/` 아래에서 읽고(읽은 bytes가 base hash와 같을 때만 씀), 1 MiB 읽기 상한과
  제한 loader를 그대로 씁니다.

## Migration

없습니다. 이 버전으로 처음 저장할 때 기록이 없으므로 한 번 전체 인코딩하고 기록을 남깁니다. 손 편집 파일이 있는 프로젝트는
그 파일이 그대로 남습니다.

## 개정(2026-12-01, 분할 규칙 ADR-0147·Binding ADR-0162·View schema 5 ADR-0161과 함께 적용)

선병합 묶음을 합치면서 이 ADR의 증분 인코딩을 ADR-0147의 분할 계획 위에 다시 맞췄습니다. 결정 1의 `foreign_split` 조건과
`SPLIT_CHILD_THRESHOLD`·`ViewLayout::splits` 설명, Compatibility의 기록 버전 2·지문 설명은 아래로 바뀝니다. 나머지 결정은
그대로입니다.

- **결정 1, 분할 계획의 입력.** 분할 계획(`ViewLayout::plan`)은 View마다 그 View tree(node 크기 추정 포함)와 View 파일 머리
  크기만 봅니다(ADR-0147 결정 1·3). 그래서 "View tree 밖 넓은 Frame" 조건(`foreign_split`)과 옛 규칙을 고정하던
  `incremental_tests::the_split_plan_seeds_from_the_whole_document`를 지웠습니다. 반대 성질(다른 View가 아무리 커도 이
  View의 계획은 그대로이고, 다른 View의 node가 이 View의 계획에 나오지 않음)은
  `the_split_plan_of_a_view_depends_only_on_its_own_tree`가 고정합니다. 옛 규칙으로 돌아가면 이 시험이 실패합니다.
- **결정 1, 파일 단위 비교.** 파일은 View 파일, 나뉜 Frame 하위 파일(`stellar-frame`), 묶음 파일(`stellar-part`)입니다.
  바뀐 View는 새 계획의 파일마다 기준 배치에서 같은 경로의 파일과 비교합니다. 파일 root(View·Frame root 또는 묶음의
  부모)·담은 node·`$ref` 대상이 같고, View 파일이면 머리도 같고, 담은 node가 모두 그대로일 때만 렌더링하지 않습니다. 묶음
  파일 머리는 형식·버전·`parent`뿐이라 파일 root가 같으면 머리도 같습니다.
- **결정 1, 그대로인 View.** 기록한 배치(나뉜 Frame, 묶음 부모마다 묶음 첫 자식)를 기준 레코드의 tree 위에 다시
  세우고(`ViewPlan::rebuild`) 그 파일 구성으로 파일 사이 확인을 합니다. 기록이 그 tree와 맞지 않으면(tree 밖 node, View
  root를 나눔, 묶음 첫 자식이 그 부모의 자식 순서와 맞지 않음) 그 View는 기록을 쓰지 않고 계획을 새로 세웁니다
  (`a_record_that_does_not_match_the_tree_never_leaves_an_unreferenced_file`).
- **결정 1, node 입력.** node 입력 비교에 Binding(ADR-0162)을 넣었습니다. Binding도 node 항목(`bindings`)에 쓰므로, 넣지
  않으면 Binding만 바꾼 편집에서 그 node의 파일이 "그대로"로 남아 원본에 쓰이지 않습니다. 렌더링한 파일의 확인도 node마다
  Binding을 비교합니다. View 파일 머리는 Variant override 목록·새 값 문장이 있으면 schema 5입니다(ADR-0161 결정 4,
  `view_data::view_version`).
- **결정 2, 파일 사이 확인.** 두 규칙을 더했습니다. 하나는 묶음 파일의 참조 규칙입니다(ADR-0147 결정 2·5). 묶음의 부모는
  묶음을 참조한 파일에 있어야 하고, 묶음 node의 부모는 묶음의 부모이거나 같은 파일에 있어야 하며, 묶음에 든 나뉜 Frame
  root의 부모는 묶음의 부모입니다. 다른 하나는 `$ref`를 따라가는 깊이 상한(문서 깊이 상한 + 1, reader의 재귀 상한)입니다.
  통합 전 분할 규칙 쪽 encode는 끝에서 전체 원본을 decode해 이런 배치를 거부했습니다. 파일별 확인으로 바꾼 뒤에도 reader가
  거부할 원본을 쓰지 않게 하려고 둡니다. 렌더링한 파일의 확인은 decode와 같은 읽기 함수(`parse_document_head`·
  `parse_page_head`·`parse_view_ref`·`parse_view_head`·`parse_sub_head`·`decode_library`)를 씁니다. 이 함수들은 decode에서
  오류 위치(ADR-0149 결정 5)도 붙입니다.
- **결정 3·Compatibility, 기록 형식.** `.stellar/cache/text-source.layout`은 버전 3입니다(`stellar-text-source-layout 3`).
  View마다 root, 나뉜 Frame, 묶음 부모마다 묶음 첫 자식(StableId 순)을 담습니다. 묶음은 그 부모의 자식(StableId 순)을 첫
  자식들에서 자른 것이라 경계만 적습니다. 인코더 지문은 원본 쓰기 버전, `ENCODER_REVISION`, 분할 상수
  `SPLIT_FILE_BYTES`·머리 여유(`FILE_MARGIN`)·`$ref` 한 줄 어림(`REF_BYTES`)·`SPLIT_FRAME_BYTES`·`PART_TARGET_BYTES`입니다
  (`v4 r2 split-file 1048576 file-margin 1024 ref 256 split-frame 65536 part-target 262144`). 분할 규칙·Binding·schema 5로
  출력이 바뀌어 `ENCODER_REVISION`은 2입니다. 버전 1·2 기록과 판 1 기록은 기록 없음으로 읽혀, 이 버전의 첫 저장이 한 번
  전체 인코딩하고 새 기록을 남깁니다.
- **같은 bytes의 근거.** 판 2의 digest 묶음(분할 문서, 두 View 문서 둘(하나는 묶음 파일을 가짐), 무작위 문서 넷,
  `rich_document`, `mixed_document`)을 통합 전 분할 규칙 묶음의 commit(235e2191)에서 `project::encode`로 인코딩한 digest와
  이 인코더의 digest가 같습니다(`sha256:9b08831943b3502b45a157283cfb897ba3ab9b7ba606c2d4199ab918fc86d3c5`). 그 commit에 같은
  문서 묶음을 인코딩하는 임시 시험을 넣어 확인했고 그 시험은 남기지 않았습니다. 그 전체 인코더는 옛 끝 decode 검증을
  포함합니다.
- **증분과 전체가 같은지 보는 시험.** `incremental_encoding_of_a_mixed_document_equals_the_full_encoding_after_each_kind_of_edit`는
  묶음 파일·64 KiB 이상 Frame·한국어 이름·Binding·schema 5 View·여러 View가 든 문서에서 편집 열 가지(나뉜 Frame 안 이름,
  묶음 안 이름, 순서만 바꾸기, 다른 View로 옮기기, 묶음 안 잎 지우기, Binding 더하기·지우기, View 이름 바꾸기, Variant
  지우기, 나뉜 Frame 지우기)와 무작위 편집 뒤 매번 증분 결과가 전체 인코딩과 bytes·기록까지 같은지 봅니다.
  `crossing_the_split_thresholds_by_an_edit_equals_the_full_encoding`는 Frame 분할 임계값과 묶음 경계를 넘나드는 편집을,
  `a_binding_only_edit_rewrites_the_file_of_that_node`와 `saving_a_binding_only_edit_writes_that_view_file`은 Binding만 바꾼
  편집이 그 node의 파일 하나를 다시 쓰는지를 봅니다.
- **쓰기 한도.** `commit_source_plan`(앱 창 자동 저장·CLI·MCP·`session::commit`)도 쓰기 전에 ADR-0148 결정 2의 한도를
  검사합니다(ADR-0148 개정).
- **공개 API.** `ViewSplits`의 필드가 `splits`에서 `frames`·`parts`로 바뀌었습니다. `source_v4::project::check_write_sizes`를
  더했습니다.
- **성능.** DEV-MAC(Apple M3 Max, release)에서 선병합 묶음 commit(530d5502, 옛 분할 규칙 위 증분 인코딩)과 합친 결과의
  `stellar-runtime` 시험 binary를 같은 시간대에 번갈아 두 바퀴 실행했습니다(load average 5\~18). 명령은
  `window_session::source_bench::measure_multi_view_save_and_sync`·`measure_text_source_open_and_save`
  (`--ignored --nocapture --test-threads=1`)입니다. 한 View 실측은 두 쪽 모두 group Frame 대신 첫 group의 잎 Frame
  이름을 바꾸게 고친 뒤 쟀습니다. group Frame이 자기 하위 파일이면 그 이름 바꾸기는 파일 이름도 바꿔 파일 셋을 쓰기
  때문입니다(ADR-0147 결정 4). 합친 쪽에는 다른 작업 묶음(SHA-256 하드웨어 명령 ADR-0157 등)도 들어 있어 저장 전체·쓰기
  시간 차이는 그 영향을 포함합니다.

  | 문서 | 항목 | 합치기 전 | 합친 뒤 |
  |---|---|---:|---:|
  | View 20개·10,220 node | writer 직렬화+인코딩 p50 | 58.0\~58.1 ms | 54.2\~54.5 ms |
  | View 50개·51,050 node | writer 직렬화+인코딩 p50 | 193.1\~194.9 ms | 189.6\~190.8 ms |
  | View 50개·51,050 node | 저장 전체 p50 | 309.6\~315.8 ms | 277.0\~283.2 ms |
  | 한 View 10,101 node(파일 93·103개) | 저장 직렬화+인코딩 p50 | 280.2\~285.4 ms | 31.5\~35.9 ms |
  | 한 View 50,201 node(파일 199·203개) | 저장 직렬화+인코딩 p50 | 2,263.5\~2,298.6 ms | 160.1\~162.8 ms |
  | 한 View 50,201 node | 저장 전체 p50 | 2,426.9\~2,462.9 ms | 259.5\~260.1 ms |

  여러 View 문서는 View마다 파일 하나라 증분 경로가 그대로이고 차이는 흔들림 범위입니다. 한 View 문서는 바뀐 View의 분할
  계획을 다시 세우는 비용(옛 `ViewLayout::splits`)이 선형 계획으로 바뀌어 줄었습니다. 측정 뒤 release 산출물은 지웠습니다.

## 개정(2026-12-01, 교차 검토 보완)

- **결정 3: 문서 밖 의미 파일만 바뀐 원본의 기록(기록 버전 4).** 기록은 원본 파일 집합 전체 digest로 묶여, 컴포넌트·token
  파일만 바뀌어도(CLI `component-source add-frame` 등) 디스크 기록이 원본을 설명하지 않았습니다. 그래서 다음 CLI·MCP 저장이
  한 번 모든 문서 파일을 렌더링했고(교차 검토 실측: 5,300여 node 문서, 원본 14개 파일에서 기록이 맞으면 3/14·280 ms, 컴포넌트
  쓰기 직후 첫 저장 12/14·584 ms), 앱은 문서 밖 의미만 받은 뒤 메모리 기록만 옮겨 문서 변경 없는 저장에서는 디스크 기록이
  옛 원본을 설명한 채 남았습니다. 이제 기록은 원본 전체 digest와 함께 문서 파일(문서 밖 의미 파일 `components/`·`tokens/`를
  뺀 것)만의 digest를 담습니다(`SourceLayout::documents`, `SourceBase::document_digest`). 저장은 기록이 원본을 설명하지 않아도
  문서 파일 digest가 같으면 그 기록을 지금 원본으로 옮겨 씁니다(`SourceLayout::usable_for`). 이때 문서 밖 의미 파일의 손 편집
  판정(결정 4의 정규 hash)은 어느 파일이 바뀌었는지 모르므로 버리고, 다음 저장이 그 파일만 다시 읽어 판정합니다. 기록 첫 줄은
  `stellar-text-source-layout 4`이고, 버전 3 기록은 기록 없음으로 읽어 한 번 전체 인코딩합니다(지금까지의 형식 변경과 같음).
  쓰기 경로(앱·CLI·컴포넌트 쓰기)에 기록을 옮기는 코드를 더하지 않아도 되므로 그 경로의 I/O가 늘지 않습니다. 시험은
  `incremental_tests::a_save_after_a_library_only_change_still_uses_the_disk_record`(컴포넌트 파일만 바뀐 원본의 저장이 기록이
  맞을 때와 같은 수만 렌더링)와 `session::tests::a_layout_rebases_over_library_only_changes`입니다.
- **저장 실패 일관성: journal 오류 뒤 다시 보기.** 저장 journal은 marker를 기록한 뒤의 오류(marker를 쓰고 지우기도 실패한 경우
  등)를 새 세대로 확정된 채 돌려줄 수 있고, 호출자가 실제 파일을 다시 읽어야 합니다(journal 모듈 문서, ADR-0078). conflict 세션
  적용은 그렇게 했지만 `commit_source_plan`·`commit_files`는 그대로 `SourceCommitError::Journal`을 돌려, 앱은 확정된 저장을
  실패로 알리고 기본값 세트 `stellar.yaml`을 되돌렸으며 base가 옛것이라 다음 저장이 Stale이 됐습니다(코드 근거, I/O 실패가 두 번
  겹쳐야 하는 경우라 재현하지 않음). 이제 journal 오류(`Stale` 제외) 뒤 변경 대상 파일을 다시 보고, 모두 새 상태(쓴 파일은 새
  bytes, 지운 파일은 없음)면 저장 성공으로 보고 기록·base를 갱신합니다(`session::landed`). marker 단계 실패 주입은 storage의
  Observer가 crate 밖에 없어 하지 못했고, 판정 함수를 직접 시험합니다(`session::tests::a_journal_error_after_the_files_landed_counts_as_a_commit`).
- **Consequences의 `cache_stale`.** "CLI·MCP 쓰기는 `cache_stale`로 알립니다"는 Rust 결과(`SaveOutcome`·`ApplyOutcome`)에만 맞았고
  CLI JSON에는 그 필드가 없었습니다(ADR-0113부터 이어진 상태). 이제 `stellar apply`와 `stellar css paste` 결과에 `cache_stale`
  (bool)을 싣습니다(golden `apply-write.json`·`apply-dry-run.json` 갱신). headless MCP는 원본을 쓰지 않으므로 해당이 없고, 앱에 붙은
  MCP 쓰기는 앱 저장 경로라 앱 로그로 남습니다.
- **cache 없는 열기 뒤 첫 저장.** 저장 기록은 원본을 쓴 writer(`commit_source_plan`)만 남깁니다. cache 없는 열기(clone 직후,
  FromText)는 원본을 읽기만 하므로 기록이 없고, 그 뒤 첫 저장은 전체 인코딩입니다(교차 검토 실측, release, 합성 10k 345\~367 ms,
  50k 1,433\~1,556 ms, 20만 node 약 5.8\~6.2 s, 이후 저장은 증분). 열기에서 기록을 만들려면 열기 때 문서를 한 번 인코딩해야 해서
  비용을 열기로 옮길 뿐이라 그대로 둡니다. 대신 이 첫 저장을 따로 예산 항목으로 판정합니다(ADR-0158 교차 검토 보완).

## 개정(2026-12-01, 텍스트 원본 후속: journal 오류 뒤 확정 판정)

- **저장 실패 일관성(교차 검토 보완 개정).** 그 개정의 "journal 오류(`Stale` 제외) 뒤 변경 대상 파일을 다시 보고, 모두 새
  상태면 저장 성공"은 marker 없이 남은 거래를 놓쳤습니다. 거래가 대상 파일을 반영한 뒤 marker를 쓰기 전에 멈추고 되돌리기도
  끝내지 못하면(프로세스 중단, 되돌리기 실패), 대상 파일은 새 bytes지만 다음 복구가 marker가 없으므로 앞 세대로 되돌립니다.
  고치기 전 판정은 이 저장을 성공으로 보고했습니다(시험으로 재현: marker 쓰기 직전 멈춤이 `Ok`로 보고됨). 이제
  `commit_files`·`commit_source_plan`은 journal 오류 뒤 먼저 `journal::recover`로 남은 거래를 끝내고(marker가 있으면 새 세대로
  확정, 없으면 앞 세대로 되돌림) 그다음 대상 파일을 봅니다(`session::landed`). 복구가 잠금 때문에 잠깐 `Busy`면 5 ms씩
  20번까지 다시 시도하고, 그래도 복구하지 못하면 저장 실패입니다([ADR-0164](ADR-0164-text-source-io-limits-and-merge-followups.md)
  결정 5).
- **marker 단계 실패 주입.** 그 개정의 "marker 단계 실패 주입은 storage의 Observer가 crate 밖에 없어 하지 못했고"는 이제
  맞지 않습니다. `stellar-storage`의 시험 전용 기능 `test-support`의 `journal::fault::inject_next_commit`이 그 thread의 다음
  `journal::commit` 한 번에 거래 단계(`SyncTargets`·`WriteMarker`·`Cleanup`) 직전 실패나 멈춤을 넣습니다(제품 build에는 없음,
  project는 `[dev-dependencies]`에서만 켬). 시험 `text_project_layout::journal_errors_around_the_commit_marker_report_the_real_generation`은
  `commit_files` 다섯 가지와 `commit_source_plan` 두 가지 주입에서 저장 보고가 다음 복구 뒤의 실제 원본과 같은지 봅니다. 판정
  함수 단위 시험(`session::tests::a_journal_error_after_the_files_landed_counts_as_a_commit`)도 그대로 둡니다.
