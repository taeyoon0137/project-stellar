# ADR-0164: 텍스트 원본 읽기 위치·쓰기 한도·Git 병합의 남은 판정을 고친다

## Status

Accepted (2026-12-01). 저장 구조 후속 정리(2026-12-01)에서 텍스트 원본 읽기·쓰기와 Git 병합에 남은 항목의 결정입니다.
[ADR-0147](ADR-0147-text-source-split-layout-parts-and-stable-names.md) 결정 5(`$ref` 깊이),
[ADR-0148](ADR-0148-text-source-size-limits-for-read-and-write.md)(쓰기 한도 오류 분류, 1,000,000 node 규모),
[ADR-0149](ADR-0149-text-source-read-robustness-and-error-locations.md)(오류 위치·`--source-span`),
[ADR-0150](ADR-0150-incremental-source-encoding-and-hand-edit-preservation.md) 개정(journal 오류 뒤 확정 판정),
[ADR-0153](ADR-0153-git-merge-correctness-and-speed.md)(conflict 세션 index 판정, driver 판정)의 개정 절이 이 ADR을
가리킵니다. 보호 경로 `crates/storage`(시험 전용 기능 하나)를 바꿉니다.

## Context

ADR-0147\~0153을 함께 통합한 뒤 남은 항목은 넷으로 묶입니다.

- 쓰기 한도와 규모: 쓰기 한도 검사의 목록 오류 가운데 UTF-8이 아닌 파일 이름은 여전히 "원본으로 쓸 수 없는 의미"
  (`SourceCommitError::Encode`)로 갔습니다. 아키텍처 §5.3의 프로젝트 전체 1,000,000 node 규모는 잰 적이 없었습니다(ADR-0148
  남은 위험). 부모 몫이 1 MiB를 넘나드는 편집은 자식 목록 전체를 묶음 파일로 옮기는데(ADR-0147 결정 2), 묶음을 더 일찍
  시작하는 대안은 재지 않았습니다. 묶음 안의 나뉜 Frame은 `$ref` 두 번에 node 깊이가 하나만 늘어, 깊이 상한 안의 문서도
  `$ref` 깊이 상한(65)에 걸려 저장되지 않았습니다(ADR-0147 개정). 기록이 있는 View는 바뀌지 않아도 저장마다 기준 배치를 다시
  세우는데(`ViewPlan::rebuild`·`files`) 200,000 node 규모는 재지 않았습니다.
- 저장 journal: 원본 저장은 journal 오류 뒤 대상 파일을 다시 보고 모두 새 bytes면 저장 성공으로 봅니다(ADR-0150 교차 검토
  개정). 그런데 marker 없이 남은 거래(반영 뒤 되돌리기가 끝나지 않음)는 대상이 새 bytes여도 다음 복구가 앞 세대로
  되돌립니다. marker 단계 오류를 주입하는 시험은 storage의 관찰자가 crate 밖에 없어 할 수 없었습니다.
- 읽기 오류 위치와 `--source-span`: catalog·token·interface·Context 파일의 최상위 모르는 키는 안쪽에 같은 이름의 정상 키가
  있으면 줄 없이 파일만 냈습니다. View 머리의 id 값 오류는 `view` 줄, modifier 값 오류는 modifier 항목 줄을 가리켰습니다.
  block scalar 끝 줄은 부모보다 더 들여쓴 줄을 모두 내용으로 봐, 내용보다 덜 들여쓴 `#` 주석까지 node 범위에 넣었고 따옴표
  문자열 안의 `#` 이어진 줄은 뺐습니다. `--source-span`은 모든 파일을 위치 tree로 읽어(View 50개·node 45,000개에서 약
  0.8\~1 s) 한 번에 약 1.85 s가 걸렸습니다.
- Git 병합: 두 쪽이 모두 바꿨는데 driver가 의미 병합으로 써 둔(unmerged 아님) 경로가 있으면 conflict 세션이 index를 세 쪽
  commit으로 설명하지 못해 작업 트리 문맥으로 물러섰고, 두 쪽이 View를 하나씩 더하면서 같은 View에 node도 하나씩 더한 병합은
  `unsupported`였습니다. interface 줄 병합 물러섬 판정은 프로젝트 해석을 최대 다섯 번 했습니다. 세션의 세 쪽 읽기는 blob을
  쪽마다 복사했습니다. 이름만 남은 merge driver 설정을 고치는 방법과, driver 빠른 길이 엔진 규칙(형제 순서 키)을 보는지도
  정하지 않았습니다. 줄 병합이 Git과 다를 수 있는 범위를 적은 문장은 실제보다 좁았습니다.

## Decision

### 1. 쓰기 한도 검사의 목록 오류는 모두 쓰기 실패다

- 쓰기 한도 검사(`project::check_write_sizes`)가 디스크 목록에서 UTF-8이 아닌 파일 이름을 만나면 I/O 오류(`InvalidData`,
  그 경로)를 냅니다. 원본 저장은 목록 I/O 오류를 `SourceCommitError::Journal`(`JournalError::Io`)로 분류하므로(ADR-0148
  개정), CLI·MCP는 `SaveError::Write`, 엔진 session은 `TextSessionError::Journal`로 받습니다. 읽기(`read_dir`)는 그대로 원본
  오류(Invalid, 그 경로)입니다.
- 권한 같은 목록 I/O 오류는 이미 같은 분류였습니다(0ae8d79e, 시험 `source_saves_past_the_read_limits_are_refused_before_writing`).
- 새 오류 변형은 만들지 않습니다.

### 2. 전체 크기 한도를 1 GiB로 올려 프로젝트 전체 1,000,000 node 규모를 담는다

- `MAX_PROJECT_BYTES`를 512 MiB에서 1 GiB(1,073,741,824 bytes)로 올립니다. 읽기(`read_dir`)와 쓰기(`check_write_sizes`)가 같은
  값을 씁니다(ADR-0148 결정 2). 파일 수 32,768개, 파일 하나 1 MiB, 컴포넌트 몫(64 MiB·4,096개)은 그대로입니다.
- 근거(실측, Performance): 아키텍처 §5.3 성능 계약의 프로젝트 규모 fixture(XVI.3.1 `project-1m`: 문서 9개, 200,000 + 100,000 ×
  8 = 1,000,000 node, 1만 tier와 같은 생성 규칙으로 여러 node 종류·modifier·참조를 담음)를 텍스트 원본으로 인코딩하면
  716,096,461 bytes(512 MiB의 133.4%)·파일 8,117개이고, 512 MiB 한도의 쓰기 검사가 저장을 거부합니다. 1 GiB면 66.7%입니다. 가장
  큰 기본 node(Frame, 200,001 node 문서에서 974.6 bytes/node, ADR-0148 Performance)로만 된 1,000,000 node 프로젝트는 어림
  975 MB(90.8%)입니다.
- 1 GiB 한도에서 실제로 저장하고 다시 열었습니다(교차 검토 보완, Performance): `project-1m`을 `session::commit_files`로 빈 폴더에
  쓰면(파일 8,117개를 journal 거래 하나로) 42.4초, 새 프로세스에서 `read_source` + `decode_source_with_extras`로 다시 열면
  18.9\~20.0초·최대 RSS 2.29\~2.32 GB이고, 다시 연 아홉 문서의 의미(`documents::semantic`)가 생성한 문서와 같습니다.
- 512 MiB를 두고 계약 범위를 좁히는 안(1,000,000 node를 평균 537 bytes/node 이하 프로젝트로 한정)은 고르지 않습니다(§5.3의
  기준 fixture가 들어가지 않음). root 문서별 예산은 읽기가 `design/` 전체를 한 번에 읽는 구조를 바꿔야 해 이번에 하지 않습니다
  (Alternatives).

### 3. 묶음은 지금처럼 부모 몫이 파일 상한을 넘을 때 시작한다

- 분할 규칙(ADR-0147 결정 2)을 바꾸지 않습니다. 묶음을 `PART_TARGET_BYTES`(256 KiB)부터 시작하는 대안을 같은 문서로 재서
  비교했습니다(Performance).
  - 한 번의 경계 넘나들기 이동량은 줄어듭니다: View root 아래 Rectangle을 하나씩 늘릴 때 지금 규칙은 2,378 → 2,379개에서 파일
    3 → 9개, 더한 줄 38,094·지운 줄 38,042이고, 대안은 593 → 594개에서 파일 3 → 5개, 더한 줄 9,514·지운 줄 9,486입니다(약 4분의
    1). 300개에서 3,000개까지 늘리는 동안 더한 줄 합은 81,286 대 52,730입니다.
  - 그러나 경계는 없어지지 않고 자리만 256 KiB로 옮깁니다. 자식 몫이 256 KiB\~1 MiB인 부모(Rectangle 약 600\~2,400개)는 지금
    규칙에서는 경계를 한 번도 넘지 않지만 대안에서는 넘으며, 이 범위의 목록이 그보다 큰 목록보다 흔합니다. 그런 부모는 묶음
    파일로 나뉘어 파일이 늘어납니다(group 20개 × Rectangle 1,499개 문서: 파일 23 → 120개, 그 가운데 묶음 97개).
  - 대안은 같은 의미의 출력 배치를 바꾸므로 인코더 판을 올려야 하고, 기존 원본은 다음 저장에서 그 범위의 부모마다 한 번
    수천 줄짜리 diff를 냅니다. 줄이려는 비용을 모든 기존 프로젝트에 한 번씩 내게 합니다.
- ADR-0147 결정 2의 "경계를 넘는 편집이 자식 목록 전체를 옮김"은 남은 비용으로 그대로 둡니다(개정 절에 위 수치).

### 4. `$ref` 깊이 상한은 문서 깊이 상한의 두 배다

- reader와 encoder의 파일 사이 확인은 View 파일에서 `$ref`를 `MAX_REF_DEPTH` = 2 × 64 = 128번까지 따라갑니다(이전 65).
- 근거: 하위 파일 root(또는 묶음의 자식)는 참조한 파일 node의 자식이라 `$ref` 한 번에 node 깊이가 하나 이상 늡니다. 예외는
  묶음 파일이 참조한 Frame 하위 파일뿐이고, 그 root는 묶음 `parent`의 자식이라 묶음 자식과 같은 깊이입니다(ADR-0147 결정
  2·5). 같은 parent의 묶음끼리는 참조하지 못하고(묶음 `$ref`는 그 파일의 node만 `parent`로 받음), 다른 묶음을 참조하면
  깊이가 하나 이상 늡니다. 그래서 깊이를 늘리지 않는 단계는 묶음 → Frame 하위 파일뿐이고 그 다음 단계는 깊이를 늘리므로,
  `$ref` 두 번에 node 깊이가 하나 이상 늡니다(k번째로 따라간 파일의 최소 node 깊이를 f(k)라 하면 f(2j-1) = f(2j) = j). 깊이
  64(View root 0)의 Frame을 묶음 다음 하위 파일로 나눈 경우가 가장 깊고 128번입니다. 그 Frame은 자식이 없어 더 따라갈 `$ref`가
  없습니다.
- 분할 규칙(ADR-0147)은 바꾸지 않습니다. 이전 상한으로 저장되던 문서의 파일 배치와 bytes는 그대로이고, 이전 상한에 걸려
  저장되지 않던 문서(깊이마다 묶음과 나뉜 Frame이 겹침)가 저장됩니다.
- 그보다 깊은 참조는 지금처럼 재귀하기 전에 거부합니다. 재귀 깊이는 최대 129입니다.

### 5. journal 오류 뒤 확정 판정은 남은 거래를 복구한 뒤에 한다

- `commit_files`·`commit_source_plan`은 journal 오류(Stale 제외) 뒤 먼저 `journal::recover`로 남은 거래를 맞춥니다. marker가
  있으면 새 세대로 끝내고, 없으면 앞 세대로 되돌립니다. 그다음 대상 파일이 모두 새 상태인지 봅니다. 복구가 다른 저장의
  잠금 때문에 잠깐 `Busy`면(같은 프로세스의 자식 생성이 잠금 fd를 잠깐 쥠, ADR-0072 개정) 5 ms씩 20번까지 다시 시도하고,
  복구하지 못하면 저장 실패입니다.
- 시험 전용 중단 주입: `stellar-storage`에 `test-support` 기능을 두고, 켜면 `journal::fault::inject_next_commit(단계, 중단)`이
  그 thread의 다음 `journal::commit` 한 번에 거래 단계(`SyncTargets`·`WriteMarker`·`Cleanup`) 직전 실패(`Fail`, journal의
  되돌림이 실행됨)나 멈춤(`Crash`, 정리 없이 오류로 끝나 거래 디렉터리가 남음)을 넣습니다. 제품 build에는 없고, 다른 crate는
  `[dev-dependencies]`에서만 켭니다(project).

### 6. conflict 세션은 driver가 쓴 index도 세 쪽 commit으로 설명한다

- 두 쪽이 모두 바꿨는데 unmerged가 아닌 경로의 index blob은 세 쪽 blob의 줄 병합 결과와 같거나, 세 쪽 commit으로 다시 계산한
  driver 결과와 같으면 설명된 것입니다(ADR-0153 결정 2의 확인 4 개정). driver 결과는 driver와 같은 함수
  (`git_merge_sources::merge_source_file`, 컴포넌트 정의는 `file_merge::merge_semantic_file`)로 계산하고, 문맥은 ours commit의
  원본(driver가 불릴 때의 작업 트리, ADR-0153 결정 1)입니다. 둘 다 아니면 지금처럼 작업 트리 문맥으로 물러섭니다.
- driver 결과 계산은 줄 병합으로 설명되지 않는 경로가 있을 때만 하고, ours 문맥은 그때 한 번 만듭니다.
- 비용(교차 검토 보완 실측, Performance): 다시 계산은 driver가 그 경로를 병합할 때와 같은 함수(세 쪽을 문맥과 함께 프로젝트
  전체로 해석하고 병합 결과를 인코딩)라, driver가 의미 병합한 경로마다 `git merge`의 driver 한 번과 같은 시간이 세션에 더해집니다.
  원본 51,825,435 bytes(파일 56개, node 45,000개, View 50개)에서 경로 10개면 세션 2.1\~2.3초 → 33.2\~34.3초, 49개면
  156\~160초이고 최대 RSS는 1.03\~1.11 GB → 2.3\~2.6 GB입니다. 같은 병합의 `git merge` 자체도 경로 10개 32.5초, 49개 160.8초라
  세션은 병합 시간을 한 번 더 씁니다. 정확한 판정(손으로 stage한 내용을 세 쪽 commit으로 덮지 않음)을 위해 그대로 두고, 줄이는
  일(driver가 입력 세 bytes의 hash와 결과 hash를 `.git` 아래에 남기고 세션은 그 기록과 index blob을 비교하는 안)은 driver 쪽
  새 기록 형식이라 후속으로 둡니다(Alternatives).

### 7. conflict 세션의 최대 메모리는 세 쪽 해석이 정한다(쪽별 blob 복사는 그대로)

- 실측(Performance): 원본 48,711,346 bytes(파일 52개, node 45,000개, root 문서 하나)인 프로젝트에서 View 파일 하나가 충돌한
  병합의 `merge-driver resolve`는 최대 RSS가 738\~809 MB(원본 bytes의 약 16배), 3.5\~4.0초였습니다. blob 읽기 결과를 마지막
  쪽에서 옮겨 쪽별 사본 하나를 줄인 build로 같은 병합을 번갈아 재도 777\~782 MB로 차이가 없었습니다. 최대값은 blob을 읽는
  단계가 아니라 그 뒤 세 쪽을 각각 해석해 snapshot을 만드는 단계에서 나오고, 그때는 blob 읽기 결과가 이미 없습니다. 그래서
  쪽별 복사는 바꾸지 않습니다(코드가 단순한 쪽).
- 한 쪽이 한도(결정 2의 1 GiB)에 가까운 프로젝트의 세션 메모리는 재지 않았습니다. 세션은 첫 root 문서만 해석하므로(추가 root
  문서는 병합 밖, `merge_text` 모듈 문서 3번) project-1m 꼴이면 첫 문서(200,000 node, 143,303,671 bytes) 해석 세 번과 세 쪽 원본 문자열
  (716 MB × 3)이 들어 어림 4\~5 GB입니다. 이 어림은 위 비율로 낸 값이며 실제로 재지 않았습니다.

### 8. driver 빠른 길은 엔진 규칙을 이미 본다

- 줄 병합 결과를 받기 전의 읽기(`decode`)는 문서 모델을 만들 때 엔진 검증(`validate_document`: 형제 순서 키 유일, 부모,
  깊이, binding 등)을 합니다(`DocumentModel::from_records`). 그래서 점검의 재현(ours는 X를 P 아래 순서 키 k로 옮기고 theirs는
  P 아래 순서 키 k인 새 node Y를 더함)에서 줄 병합은 깨끗하고 구조 확인도 통과하지만 driver는 받지 않습니다. 검사를 더하지
  않고 시험으로 고정합니다.
- 구조 확인이 맞는 결과를 거르는 비율(원본 꼴 임의 입력에서 깨끗한 줄 병합 1,069쌍 중 10쌍, ADR-0153 개정 1)은 그대로입니다.
  그 경우 driver는 의미 병합으로 넘어가고, 의미 병합도 문맥 때문에 못 하면 conflict로 남깁니다. 이제 conflict 세션이 driver가
  다른 경로를 의미 병합으로 써 둔 경우에도 세 쪽 commit으로 병합하므로(결정 6) 그 conflict는 세션이 풉니다.

### 9. interface 물러섬 판정은 프로젝트 해석을 한 번만 한다

- `decode`의 library 밖 단계(문서·View·catalog·Context·참조 규칙)는 interface 파일에 기대지 않습니다. 그래서 interface 파일
  하나만 다른 원본 집합은 "interface 파일을 모두 뺀 집합이 읽힘"과 "library 파일(컴포넌트 정의·interface·token set)이 읽힘"이
  함께 참일 때만 읽힙니다. 물러섬 판정(결과·세 쪽, 최대 네 bytes)은 앞의 것을 한 번 해석하고 bytes마다 뒤의 것만 다시
  읽습니다(`project::decode_library_files`, ops `merge_text::library_reads_with`). 결과가 문맥에 없는 대상만 빼고 읽히는지
  (`decode_lenient`)는 지금처럼 필요할 때 한 번입니다.

### 10. 줄 병합이 Git과 다를 수 있는 범위를 바로 적는다

- `line_merge`의 Myers 부분(64번 넘게 나오는 영역, compaction 재분할)은 Git의 근사 탐색 규칙을 옮기지 않았으므로 Myers가
  도는 영역에서 Git과 다른 짝을 고를 수 있습니다. 반복이 15번 정도인 node 목록의 블록 교체에서도 다른 예가 있습니다(검토 비교:
  node 20\~100개 목록 3,000쌍 중 2쌍, 길이 150\~750 반복 입력 1,200쌍 중 4쌍). 물러선 결과의 bytes는 "대부분 Git과 같고, 다를
  때도 구조 확인과 읽기를 통과한 결과만 받음"입니다. 검토 사례(Rust만 충돌 없음, 지운 node의 다른 쪽 변경을 잃음)는 구조
  확인이 거릅니다(시험).

### 11. 기준 배치 재구성은 그대로 둔다

- 기록이 있는 View는 바뀌지 않아도 저장마다 `ViewPlan::rebuild`·`files`로 기준 배치를 다시 세웁니다(View 크기에 n log n).
  200,000 node View(그룹 Frame 400개 × 자식 Frame 499개, 그룹마다 하위 파일, 파일 401개)와 작은 View 하나인 문서에서 작은 View의
  이름 하나를 바꾼 증분 인코딩은 중앙값 835\~960 ms였고, 그 가운데 큰 View의 rebuild·files는 중앙값 61\~63 ms(최소 28 ms)로
  약 7%입니다(Performance). 큰 View의 파일은 다시 쓰지 않았습니다. 나머지는 문서 전체 검증·색인 같은 View와 관계없는 단계라,
  rebuild만 줄여도 저장 시간은 크게 줄지 않습니다. 바꾸지 않고 실측 시험
  (`incremental_tests::measure_unchanged_view_plan_rebuild_at_two_hundred_thousand_nodes`, ignored)을 남깁니다.

### 12. 이름만 남은 merge driver 설정은 다시 설치로 고친다

- `install_driver`는 설정 key마다 지금 값과 비교해 다르면 씁니다. 그래서 옛 판이 남긴 `merge.stellar.name`만 있는 저장소에서
  `stellar merge-driver install`을 다시 실행하면 빠진 `merge.stellar.driver`를 쓰고 병합이 driver를 거칩니다(시험). 상태를
  알리는 별도 명령은 두지 않습니다. 그 상태에서 Git은 병합을 멈추고 "custom merge driver stellar lacks command line"을 내므로
  사용자가 원인을 알 수 있고, 설치 여부 확인과 안내는 앱 몫입니다(ADR-0153 개정).

### 13. `--source-span`은 node id가 든 파일부터 읽는다

- `project::node_span(files, node)`은 node StableId의 정규 표기(소문자)가 든 파일만 먼저 위치 tree로 읽고, 거기서 그 node
  항목을 찾지 못하면 나머지 파일을 모두 읽습니다(escape 같은 다른 표기의 손 편집, 없는 node). node가 한 파일에만 있는
  원본에서는 모든 파일의 위치 표(`spans`)와 같습니다(시험). `ops::text_source::source_span`(CLI `--source-span`, MCP
  `document.source_span`)이 씁니다.

### 14. 읽기 오류 위치의 남은 한계

- catalog·token·interface·Context 파일은 모듈마다 최상위 허용 키를 상수(`FILE_KEYS`)로 두고, 읽기 검사와 오류 위치 찾기가 같은
  상수를 씁니다. 모르는 최상위 키는 안쪽에 같은 이름의 정상 키가 있어도 그 줄입니다. 컴포넌트 정의 파일 몫은 컴포넌트 원본
  작업이 맡습니다.
- View 머리의 `id`·`root_frame`·`display_name` 값 오류는 그 키 줄입니다. modifier 값 오류는 그 값 줄입니다: 값 해석 오류
  문장에 낱말로 나오는 값을 가진 키가 그 modifier 항목에 하나뿐이면 그 키이고, 아니면 지금처럼 항목 줄입니다.
- node 범위의 끝 줄: 마지막 값이 block scalar면 내용 들여쓰기는 위치 tree가 주는 첫 내용 줄의 열입니다. 표시가 없으면 첫 내용
  줄의 들여쓰기, 명시 표시 `|N`이면 부모 + N입니다(scanner가 그 열에서 내용을 시작함). 그보다 덜 들여쓴 `#` 줄은 주석이라
  넣지 않습니다. 표시 줄은 키 줄부터 첫 내용 줄 앞까지에서 주석을 뗀 마지막 공백 아닌 줄입니다(표시가 키 다음 줄에 올 수
  있음). 마지막 값이 여러 줄 따옴표 문자열이면 닫는 따옴표 줄까지 넣습니다(그 안의 `#` 줄도 내용).

## Alternatives

| 대안 | 판단 |
|---|---|
| 전체 크기 512 MiB를 두고 성능 계약 범위를 좁힘(결정 2) | §5.3의 프로젝트 규모 기준 fixture(`project-1m`, 716 MB)가 들어가지 않습니다. 계약을 지키는 쪽을 고릅니다. 미선택 |
| root 문서별 512 MiB 예산(결정 2) | 읽기가 `design/` 전체(추가 root 문서 포함)를 한 번에 메모리에 올리는 구조라 문서별 예산만으로는 읽기 메모리가 문서 수만큼 커집니다(상한 없음과 비슷). 문서별로 따로 읽게 하는 일은 열기·저장 경로 전체를 바꿉니다. 미선택 |
| 2 GiB 이상(결정 2) | 1 GiB가 기준 fixture의 1.5배, 가장 큰 기본 node만으로 된 1,000,000 node 어림의 1.1배를 담습니다. 더 올리면 신뢰할 수 없는 저장소가 열기에서 쓰게 할 수 있는 메모리 상한만 커집니다. 미선택 |
| 묶음을 `PART_TARGET_BYTES`부터 시작(결정 3) | 경계 하나의 이동량은 약 4분의 1이지만 경계가 256 KiB로 옮겨 더 흔한 크기의 목록이 경계를 넘고, 그 범위의 부모가 묶음 파일로 나뉘며, 기존 원본이 한 번씩 다시 배치됩니다. 미선택 |
| conflict 세션 blob 읽기 결과를 마지막 쪽에서 옮김(결정 7) | 최대 메모리가 줄지 않았습니다(실측). 미선택 |
| 쓰기 한도의 목록 오류에 새 `SourceCommitError` 변형 | 호출자 넷(앱 창, 엔진 session, CLI·MCP, 옛 배치 변환)이 모두 나눠 처리해야 합니다. 목록 오류는 쓰기 실패와 같은 처리(편집 보존, 다시 시도)라 기존 `Journal`(I/O)로 둡니다. 미선택 |
| `$ref` 깊이를 넘는 배치를 분할 규칙이 피함(그 깊이에서는 묶음 안 Frame을 나누지 않음) | 나누지 않은 Frame은 부모 묶음에 그대로 들어가므로 하위 tree가 1 MiB에 가까우면 묶음 파일 상한을 넘어 결국 저장하지 못합니다. 이미 저장된 문서의 배치는 같지만 규칙이 깊이에 따라 달라져 인코더 판을 올려야 합니다. 상한을 실제 최대 깊이에 맞추면 배치를 바꾸지 않고 모든 올바른 문서를 씁니다. 미선택 |
| journal 오류 뒤 marker를 직접 확인 | marker는 journal 내부 배치라 crate 밖에서 보지 않습니다. 복구는 marker 판정과 되돌림·확정을 한 번에 하는 공개 함수입니다. 미선택 |
| 시험 전용 관찰자를 `pub`으로 열고 원본 저장 함수가 관찰자를 받게 함 | 제품 함수 서명에 시험 인자가 생깁니다. 기능으로 켜는 thread 하나의 다음 commit 주입은 제품 코드 경로를 바꾸지 않습니다. 미선택 |
| conflict 세션이 index를 세 쪽 commit의 의미 병합 결과(세션이 쓸 결과)와 비교 | 세션 결과는 conflict 해결에 따라 달라집니다. driver는 한 경로의 세 bytes와 작업 트리 문맥으로 계산했으므로 같은 함수와 같은 문맥으로 다시 계산하면 그대로 비교할 수 있습니다. 미선택 |
| driver 빠른 길에 `validate_document`를 따로 더함 | `decode`가 이미 같은 검증을 합니다(결정 8). 미선택 |
| interface 판정의 해석 결과를 bytes별로 cache | bytes 넷이 모두 다르므로 cache가 맞지 않습니다. library 밖 단계를 한 번만 하는 분리가 같은 판정을 냅니다. 미선택 |
| `--source-span`이 위치 tree 대신 옛 줄 스캔 | 손 편집 원본(들여쓰기, 압축 표기, flow)에서 줄이 틀립니다(ADR-0149 결정 3). 미선택 |
| merge driver 설정 상태를 알리는 `merge-driver status` | 새 CLI 명령과 golden이 생기지만, 고치는 동작은 install과 같습니다. 미선택 |
| driver가 입력 세 bytes의 hash와 결과 hash를 `.git` 아래에 남기고 conflict 세션은 그 기록으로 index를 확인(결정 6) | 경로마다 다시 병합하지 않아 세션 비용이 줄지만, driver 쪽에 새 기록 형식(위치, 오래된 기록 정리, 기록 없는 옛 판 driver)이 생깁니다. 이번에는 정확한 다시 계산을 두고 후속으로 넘깁니다 |
| 세션의 driver 다시 계산 개수에 상한을 두고 넘으면 작업 트리 문맥으로 물러섬(결정 6) | 상한을 넘는 병합은 다시 `unsupported`가 되어 사용자가 손으로 풀어야 합니다. 시간은 `git merge` 자체와 같은 크기라 상한을 두지 않습니다. 미선택 |

## Consequences

- 장점: 쓰기 한도 검사의 디스크 목록 문제가 문서 내용 문제로 보이지 않습니다. 깊이마다 묶음과 나뉜 Frame이 겹친 문서가
  저장됩니다. journal 오류 뒤 저장 보고가 다음 복구 뒤의 실제 세대와 같습니다. `--source-span`이 해석 시간에 위치 tree 한
  파일 시간만 더합니다. 두 쪽이 View와 같은 View의 node를 함께 더한 병합을 세션이 풉니다. 손 편집 원본의 오류 위치가 더
  정확합니다.
- 단점: 신뢰할 수 없는 저장소의 텍스트 원본이 열기에서 최대 1 GiB를 메모리에 올릴 수 있습니다(이전 512 MiB). 512 MiB를 넘는
  원본과 `$ref`를 65번 넘게 따라가는 원본(둘 다 이 결정 전에는 저장되지 않던 문서)은 이 결정 전 판이 읽지 못합니다. driver가
  의미 병합한 경로가 있는 세션은 그 경로마다 driver 병합을 한 번 더 해, 세션 시간이 그만큼(51.8 MB 원본에서 경로 하나에 약
  3.2초) 늘고 최대 RSS가 그 병합 하나만큼(같은 원본에서 경로 수와 관계없이 약 1.3\~1.6 GB) 늡니다(결정 6). modifier 값 오류
  위치는 오류 문장이 값을 담을 때만 값 줄입니다. 경계를 넘는 묶음 편집의 큰 diff는 남습니다(결정 3).
- 남은 위험: 한쪽이 1 GiB에 가까운 프로젝트의 conflict 세션 메모리는 재지 않았습니다(결정 7의 어림). driver가 의미 병합한 경로가
  많은 큰 병합은 세션이 `git merge`만큼 다시 걸립니다(결정 6, 줄이는 일은 후속). 1,000,000 node 프로젝트는 저장(`commit_files`)과
  다시 열기(해석)만 쟀고, 앱 창의 열기(cache 만들기 포함)와 증분 저장은 이 결정에서 재지 않았습니다.

## Compatibility

- 원본 형식: 쓰기 배치와 bytes는 바뀌지 않습니다(인코더 판 2 그대로). reader는 전체 1 GiB까지 읽고 `$ref`를 128번까지
  따라가므로 이전 판이 읽던 원본은 모두 읽습니다. 128번 넘게 따라가야 하는 원본은 문서 깊이 상한을 넘는 문서라 지금처럼
  거부합니다.
- 이전 판(전체 512 MiB, `$ref` 65번)은 이 결정으로 저장할 수 있게 된 원본(512 MiB 초과, 깊이마다 묶음과 나뉜 Frame이 겹친 문서)을
  한도 오류로 거부합니다(열기 실패, 오독 없음). 그런 원본은 이 결정 전에는 저장 자체가 거부되던 문서입니다.
- 공개 Rust API 추가: `source_v4::project::node_span`, `source_v4::project::decode_library_files`, `stellar_storage`의
  `test-support` 기능과 `journal::fault::{inject_next_commit, CommitStep, Fault}`(그 기능에서만). crate 안 상수
  `token::FILE_KEYS`·`catalog::FILE_KEYS`·`context::FILE_KEYS`·`interface::FILE_KEYS`.
- 공개 상수 값: `MAX_PROJECT_BYTES` 536,870,912 → 1,073,741,824. 크기 한도 오류 문장의 "(512 MiB)"가 "(1 GiB)"가 됩니다.
- CLI·MCP 결과 schema는 바뀌지 않습니다. 오류 위치(줄·열)와 일부 저장 오류의 분류(UTF-8이 아닌 이름: Encode → Write)가
  바뀝니다.

## Performance

같은 기계(Apple M3 Max, 메모리 36 GB)에서 release로 쟀습니다. 다른 작업의 build가 함께 돌아 load average를 함께 적습니다.
측정용 harness는 저장소 밖 임시 코드(project-1m 인코딩 bin, 묶음 대안 전환, `--source-span` fixture·단계 시간, 메모리 측정
저장소, interface 판정 시간, 교차 검토 보완의 project-1m 저장·다시 열기 bin과 driver 의미 병합 세션 저장소)이고, 측정 뒤
지웠습니다. 결정 11의 실측 시험만 남깁니다.

| 측정 | 값 |
|---|---|
| project-1m(seed 1) 텍스트 원본 인코딩, load 33\~38 | 문서 9개, node 1,000,000, 파일 8,117개, 716,096,461 bytes(716.1 bytes/node, 문서별 714.3\~716.9), 가장 큰 파일 371,392 bytes, 문서 인코딩 3.2\~6.7초(200,000 node 문서 6.4초), 전체 59.6초, 최대 RSS 1.73 GB. 512 MiB 한도의 `check_write_sizes`: "텍스트 원본 전체 크기 716096461 bytes가 전체 상한 536870912 bytes(512 MiB)를 넘습니다" |
| project-1m 저장·다시 열기(1 GiB 한도, 교차 검토 보완), load 6\~9 | 생성 8.1초, 인코딩 50.0초, 파일 8,117개·716,096,542 bytes(위 행과 81 bytes 차이: 위 행의 harness는 지워 원인은 확인하지 못함), `commit_files`(빈 폴더, journal 거래 하나) 42.4초, 쓰기 프로세스 최대 RSS 4.43 GB(생성한 모델과 인코딩 결과를 함께 쥠). 새 프로세스의 다시 열기(`read_source` 0.8초 + `decode_source_with_extras` 18.0\~19.1초) 세 번 18.9·19.7·20.0초, 최대 RSS 2.32·2.29·2.31 GB, 문서 9개·node 1,000,000. 다시 연 문서 아홉의 의미가 생성한 문서와 같음 |
| 묶음 경계 넘나들기(View root 아래 Rectangle을 300개에서 3,000개까지 하나씩), 지금 규칙 | 2,378 → 2,379개에서 파일 3 → 9개, 바뀐 파일 7개, 더한 줄 38,094·지운 줄 38,042. 그 뒤 묶음이 하나씩 느는 편집은 더한 줄 22. 더한 줄 합 81,286, 마지막 파일 13개 |
| 같은 문서, 대안(묶음을 256 KiB부터) | 593 → 594개에서 파일 3 → 5개, 바뀐 파일 3개, 더한 줄 9,514·지운 줄 9,486. 그 뒤 22줄짜리 8번. 더한 줄 합 52,730, 마지막 파일 13개 |
| 파일 수(지금 → 대안) | Frame 200,001 node 문서 803 → 803개, Rectangle 200,001 node 문서 403 → 403개(그룹 몫이 256 KiB 아래), group 20개 × Rectangle 1,499개 문서 23 → 120개(묶음 0 → 97개) |
| `--source-span` CLI(View 50개 × node 900개, 파일 52개, 48,711,346 bytes), 전·후 binary를 번갈아 여섯 번, load 36\~38 | 마지막 View의 node: 2,835 → 1,638 ms(중앙값), 첫 View의 node: 3,728 → 1,669 ms, 없는 node(나머지 파일까지 읽음): 3,170 → 3,491 ms. 결과 JSON은 모두 같음 |
| 같은 원본의 단계 시간(한 프로세스, 11번, 모든 파일 위치 표와 새 함수를 번갈아), load 20\~29 | `read_dir` 9.9·10.1 ms, `decode` 984.7·990.3 ms, 모든 파일 위치 표(`spans`) 816.8·850.3 ms, `node_span` 23.1·23.5 ms(중앙값, 찾는 node 두 개) |
| conflict 세션 최대 RSS(원본 48,711,346 bytes, View 파일 하나 충돌, `merge-driver resolve .`), 번갈아 세 번, load 12\~15 | 쪽별 복사(지금): 738·809·787 MB, 3.5\~4.0초. 마지막 쪽에서 옮긴 build: 781·777·782 MB(차이 없음, 결정 7) |
| driver가 의미 병합한 경로가 있는 conflict 세션(원본 51,825,435 bytes·파일 56개·View 50개, 두 쪽이 View를 하나씩 더해 문서 파일이 충돌, 두 쪽이 같은 View root 끝에 잎을 하나씩 더해 driver가 그 View 파일을 의미 병합), `merge-driver resolve .` 세 바퀴 번갈아, load 5\~9 | 의미 병합 경로 0개(한쪽만 49개 View에 잎을 더함): 2.14·2.12·2.30초, 최대 RSS 1.03·1.03·1.11 GB. 10개: 33.19·33.19·34.29초, 2.33·2.36·2.32 GB. 49개: 156.07·159.59·160.09초, 2.54·2.55·2.60 GB. 결과는 모두 conflict·unsupported 없음 |
| 같은 병합의 `git merge`(driver 설치), 한 번씩, load 7\~8 | 0개 0.59초, 10개 32.49초, 49개 160.78초(프로세스 tree 최대 RSS 1.47\~1.48 GB) |
| 기준 배치 재구성(200,007 node 문서, 작은 View 이름 하나 바꾼 증분 인코딩, 7번), 두 번 실행, load 35\~36 | 증분 인코딩 중앙값 834.7·960.2 ms, 큰 View rebuild·files 중앙값 60.5·63.4 ms(최소 28.4·28.9, 최대 126.8·102.7) |
| interface 물러섬 판정(node 45,000개 문서와 컴포넌트 하나, 문맥 10,846,213 bytes·파일 95개, schema 4·5가 섞인 결과를 거르는 경우), 7번 번갈아, 두 번 실행, load 38\~41 | 새 판정(`merge_source_file` 전체) 중앙값 1,379·1,197 ms. 고치기 전 판정과 같은 해석(member 병합 + 결과·세 쪽을 bytes마다 프로젝트 전체로 읽음) 중앙값 3,334·2,710 ms |

- `--source-span`의 남은 시간은 프로젝트 열기와 같은 읽기 검증(`decode`)이고, 위치 찾기는 그 node가 든 파일 하나만 읽습니다.
  없는 node(또는 정규 표기가 없는 손 편집)는 나머지 파일을 모두 읽어 이전과 같습니다.
- 성능 예산 값(`config/performance-budgets.yaml`)은 바꾸지 않았습니다.

## Security

- 텍스트 원본 읽기가 메모리에 올리는 양의 상한이 1 GiB로 올랐습니다(보안 명세 §4.1). 파일 하나 1 MiB(parser 비용 상한)와
  내용을 읽기 전 목록 단계의 한도 판정은 그대로라, 한도를 넘는 폴더는 읽지 않고 거부합니다. conflict 세션의 세 쪽 읽기
  상한(한 쪽 `MAX_PROJECT_BYTES`, 전체 그 4배)도 함께 오릅니다(ADR-0148 개정).
- `$ref` 깊이 상한이 129 재귀로 올랐습니다. 재귀 한 번은 파일 하나이고 파일 수 상한(32,768)과 같은 파일 두 번 참조 거부는
  그대로라, 신뢰할 수 없는 원본이 쓸 수 있는 stack은 이 깊이로 막힙니다.
- 시험 전용 중단 주입은 `test-support` 기능에서만 build됩니다.

## Migration

- 필요 없습니다.
