# ADR-0153: Git 의미 병합이 일반 Git보다 나빠지지 않게 하고, 줄 병합과 snapshot 보관으로 빠르게 한다

## Status

Accepted (2026-12-01). storage lane `merge`의 결정입니다. ADR-0113 결정 5(텍스트 원본 병합 단위, driver 문맥)와 결정 7(driver의
텍스트 줄 merge fallback을 하지 않음), ADR-0081 대안표의 "driver가 Git 텍스트 merge로 대체" 판단, ADR-0145 결정 4(interface·문서 목록
병합이 거부하는 경우), ADR-0138 결정 1(snapshot cache key 종류)을 고칩니다. 네 ADR에는 이 결정을 가리키는 개정 절을
더했습니다. 보호 경로(`crates/storage`·`crates/core-types`·
`crates/ffi`·`schemas`·`config/performance-budgets.yaml`)와 원본 파일 형식은 바꾸지 않습니다.

## Context

점검에서 재현한 결함입니다(재현 명령과 수치는 아래 Performance와 lane 보고).

- **새 원본 파일이 생기는 병합.** driver(`merge_text_file`)와 conflict 세션(`ConflictSession::text_source`)은 base·ours·theirs
  세 쪽 모두에 작업 트리의 원본 파일 집합을 공통 문맥으로 붙였습니다. 한쪽이 View 파일을 더하면 다른 쪽 문서 파일과 문맥이
  맞지 않아 "참조한 파일이 없습니다"(theirs) 또는 "어디서도 참조하지 않은 파일"(base·ours)로 그쪽을 읽지 못했습니다.
  - A가 View를 더하고 B가 문서 이름을 바꾼 병합: driver 없이 Git은 깨끗이 합치는데, driver를 설치하면 conflict가 남았습니다.
  - A·B가 View를 하나씩 더한 병합: driver도 conflict 세션(`merge-driver resolve`)도 `unsupported`였습니다. ADR-0113 결정 5의
    "driver가 실패하면 conflict 세션이 세 stage 전체로 다시 병합"이 지켜지지 않았습니다.
- **줄 단위로 겹치지 않는 병합도 느림.** driver는 파일마다 따로 불리고, 매번 프로젝트 전체를 세 번 해석·병합·인코딩했습니다.
  5만 node에서 세 파일의 다른 줄을 바꾼 병합이 driver 있이 14.85초, 없이 0.04초였습니다(결과 tree는 같음).
- **같은 token set에 서로 다른 token 추가.** ADR-0113 결정 5는 token set을 set 하나 통째로 3-way했습니다. 새 token은 id 순서상
  목록 끝에 붙어 Git도 충돌하고, 의미 병합도 "두 쪽이 다르게 바꿨습니다"로 거부했습니다.
- **동시 추가.** node·이미지·token 목록은 StableId 순서이고 새 id는 현재 시각이라 늘 목록 끝에 들어갑니다. driver가 이를
  풀지만 View 추가 병합은 위 결함으로 풀리지 않았습니다.
- **semantic Git status가 같은 원본을 세 번 해석.** HEAD·index·작업 트리를 따로 materialize하고 셋 다 원본 전체를 해석했습니다.
  index가 HEAD와 같아도, 지난 호출과 원본이 같아도 다시 해석했습니다.
- 확인한 Git 동작(Git 2.54, Apple Git-157): `git merge`가 driver를 부르는 동안에는 `.git/MERGE_HEAD`가 아직 없고 병합이 멈춘
  뒤에 생깁니다. `.gitattributes`에 `merge=stellar`가 있어도 `merge.stellar.driver` 설정이 없으면 Git은 일반 텍스트 병합을
  합니다.

## Decision

### 1. driver는 줄 단위 3-way 병합을 먼저 하고, 문맥으로 읽을 수 없으면 그 결과로 물러선다

- 줄 단위 3-way 병합(diff3)을 `stellar_semantic_merge::line_merge::merge_lines`로 Rust에 둡니다. driver는 지금처럼 Git을
  실행하지 않습니다(ADR-0081 결정 8).
  - 세 bytes를 줄(끝 `\n` 포함)로 나누고 base↔ours, base↔theirs의 최장 공통 부분열을 Myers 차이(선형 공간 가운데 snake
    분할)로 구합니다. 바뀐 묶음은 같은 줄이 이어지는 한 아래로 밀어 자리를 정규화합니다. 그래서 같은 변경이 두 차이에서 같은
    자리에 놓이고, 반복되는 줄 사이에서 한 변경이 두 번 들어가지 않습니다.
  - 두 대응 모두에 짝이 있는 base 줄이 안정 줄이고, 안정 줄 사이가 불안정 영역입니다. 영역마다 ours가 base와 같으면 theirs,
    theirs가 base와 같으면 ours, 두 쪽이 같으면 그 값을 받고, 아니면 충돌입니다. 사이에 안정 줄이 없는 두 변경(바로 이웃한
    줄, 같은 자리 삽입)은 한 영역이라 충돌입니다.
  - 편집 거리 상한 2만, 작업량 상한 2억(대각선 방문과 snake 길이의 합)을 넘으면 계산을 멈추고 충돌로 답합니다.
  - Git과 같은 알고리즘은 아닙니다. 같은 줄이 많이 반복되는 입력에서는 최장 공통 부분열을 고르는 자리가 달라 결과가 다를
    수 있습니다. 작은 줄 집합으로 만든 임의 입력 3,000쌍을 `git merge-file`(2.54)과 비교했을 때 둘 다 충돌 없고 같은 bytes가
    2,335쌍, Git만 충돌 없음 2쌍, 이 구현만 충돌 없음 1쌍, 결과가 다름 1쌍(base가 같은 줄 11개뿐인 입력)이었습니다. 원본 파일은
    줄마다 id·이름이 달라 이런 모호함이 적습니다. 충돌 없는 결과는 작업 트리 문맥과 함께 원본으로 읽힐 때 바로 받고, 읽히지
    않으면 의미 병합으로 넘어갑니다(아래).
- `merge_text_file`(driver 한 경로):
  1. 줄 병합이 충돌 없이 끝나면 그 결과를 넣은 작업 트리 원본 집합을 한 번 읽습니다(`decode`). 읽히면 그 결과를 받습니다.
     의미 병합(세 쪽 해석·병합·인코딩)은 하지 않습니다.
  2. 아니면 지금처럼 작업 트리 문맥으로 의미 병합합니다.
  3. 의미 병합이 한쪽을 문맥과 함께 읽지 못했거나(`Decode`) 결과가 그 경로 밖 원본도 바꿔야 하면(`OtherFiles`), 줄 병합이
     충돌 없이 끝났을 때 그 결과를 받습니다. driver가 없을 때 Git이 쓰는 bytes와 같습니다.
  4. 그 밖(줄 충돌이고 의미 병합도 실패, 의미 conflict)은 지금처럼 `%A`를 바꾸지 않고 nonzero로 끝납니다.
- interface 파일(`design/interfaces/`)과 추가 root 문서 목록(`design/documents.stellar.yaml`)의 member·목록 병합(ADR-0145
  결정 4)이 병합하지 못하면(같은 member의 서로 다른 줄을 두 쪽이 바꿈, 작업 트리 문맥과 맞지 않음 등) 줄 병합이 충돌 없을 때
  그 결과를 받습니다. 추가 root 문서 폴더 파일은 텍스트 원본 병합(위)을 그대로 씁니다. 컴포넌트 정의 파일(`design/components/`)의
  병합은 그대로입니다(그 파일 하나로 해석되는 병합이라 문맥 불일치가 없음).
- 그래서 driver를 설치해도 일반 Git이 깨끗이 합치는 병합은 깨끗이 끝납니다. 예외는 하나입니다: 줄 병합 결과가 원본으로
  읽히지 않고(예: 한쪽이 지운 부모 아래 다른 쪽이 자식을 더함) 의미 병합이 실제 conflict를 찾으면 conflict로 남깁니다. 일반
  Git은 이때 읽을 수 없는 원본을 commit하게 둡니다.

### 2. conflict 세션은 진행 중인 작업의 세 쪽 commit에서 원본을 읽는다

- `MergeGit::side_files(worktree, operation)`가 세 쪽 commit의 `design/` 텍스트 원본 파일을 읽습니다. 기본 구현은 `None`이고,
  제품 구현(`GatedMergeGit`, MCP 읽기 전용 `ReadOnlyMergeGit`)은 `candidate::session::read_side_files`를 부릅니다.

| 작업 | base | ours | theirs |
|---|---|---|---|
| merge | `git merge-base HEAD MERGE_HEAD`(공통 조상이 없으면 빈 tree) | HEAD | MERGE_HEAD |
| cherry-pick | `CHERRY_PICK_HEAD^`(root commit이면 빈 tree) | HEAD | `CHERRY_PICK_HEAD` |
| rebase | `REBASE_HEAD^` | HEAD | `REBASE_HEAD` |
| revert | `REVERT_HEAD` | HEAD | `REVERT_HEAD^` |

- 읽기: 프로젝트 root에서 `git ls-tree -r -z <commit> -- design/`(경로는 프로젝트 root 기준), `.stellar.yaml`만, 기본값 세트
  제외(작업 트리 원본 읽기와 같은 집합). 일반 파일이 아닌 항목(symlink·submodule)은 원본으로 읽지 않고 그 단위를 이유와 함께
  `unsupported`로 둡니다. 상한은 작업 트리 원본 읽기와 같습니다: 한쪽 파일 수 `MAX_PROJECT_FILES`, 파일 하나
  `MAX_INPUT_BYTES`, 한쪽 합계 `MAX_PROJECT_BYTES`. 내용은 `cat-file --batch`로 한 번에 읽습니다.
- 세 쪽 commit을 정할 수 없으면(진행 중 작업 없음, stash 적용, `REBASE_HEAD`가 없는 작업) 지금처럼 작업 트리 문맥에 stage
  blob을 더합니다.
- 병합이 멈춘 뒤 사용자가 `design/` 원본을 손으로 해결했거나(`git add`·`git rm`: index의 resolve-undo 기록,
  `git ls-files --resolve-undo`) 고쳤으면(unmerged가 아닌 원본의 작업 트리가 index와 다름, `git diff --name-status`) 세 쪽
  commit에서 다시 계산한 결과가 그 손작업을 덮어쓸 수 있습니다. 그때도 작업 트리 문맥으로 물러섭니다(손작업이 세 쪽 공통
  문맥이 됨, 지금과 같음). `git diff`는 stat 정보만 바뀐 파일을 내용으로 다시 확인하므로 내용이 같은 파일은 고친 것으로 보지
  않습니다.
- merge base가 여럿이면 `git merge-base`가 고른 하나를 씁니다. Git은 이때 base들을 합친 가상 base로 병합하므로 stage 1과 다를
  수 있습니다. 고른 base의 원본을 읽을 수 없으면 그 단위는 이유와 함께 `unsupported`입니다.
- 쓰기 계획: 결과 파일 가운데 작업 트리와 다른 것을 씁니다(지금과 같음). 결과에 없는 파일은 ours 원본과, 세 쪽 commit 중 한
  곳에 있던 원본(Git이 깨끗이 합쳐 놓은 다른 쪽 새 파일 포함)만 지웁니다. 어느 commit에도 없는 작업 트리 파일(추적하지 않는
  사용자 파일)은 지우지 않습니다.

### 3. token set은 set 이름과 token id별로 병합한다(ADR-0113 결정 5 개정)

- set id별로 먼저 3-way합니다: 한쪽만 바꿨으면 그쪽, 같으면 그 값.
- 두 쪽이 같은 set을 다르게 바꿨으면 set 이름을 3-way하고, token(리터럴·계산을 한 key 공간으로)을 id별로 3-way합니다. 결과
  token 목록은 id 오름차순입니다. 결과 set은 원본 encoder 검증(id 순서, set 안 이름 유일)을 통과해야 합니다.
- 병합하지 않는 경우(오류 단위 이름): 같은 token을 다르게 바꿈·서로 다른 token에 같은 이름(`token`), set 이름을 다르게 바꿈·
  한쪽이 지운 set을 다른 쪽이 바꿈(`token-set`).
- 이미지 record는 지금처럼 id별, Component Context는 문서 병합(ADR-0123 결정 2)입니다.

### 4. semantic Git status는 같은 원본의 해석 결과를 다시 쓴다(ADR-0138 결정 1 개정)

- index 항목(경로·mode·object)이 HEAD tree와 모두 같으면 index를 materialize하지 않고 HEAD 결과를 그대로 씁니다.
- 텍스트 원본의 semantic snapshot을 `stellar_ops::snapshot_store::SemanticStore`에 보관합니다.
  - 위치: ADR-0138 snapshot cache 폴더(`SnapshotStore::user`, 비공개·소유자 검사 통과) 아래 `semantic/`(`0700`, symlink가 아님).
  - key: `stellar-semantic-snapshot-key/1`, build 식별자(실행 파일 경로·크기·수정 시각의 hash, ADR-0138과 같은 방법),
    `PRODUCT_SCHEMA_VERSION`, 원본 파일 집합 digest(`SourceBase::digest`)를 이은 bytes의 hash. build 식별자를 얻지 못하면
    보관하지 않습니다.
  - 항목: `<key hex>.semantic` 파일 하나. 형식 이름 줄, key, 본문 hash, 본문(semantic-diff canonical bytes `put_snapshot`).
    같은 폴더 임시 이름으로 쓴 뒤 rename합니다. fsync하지 않습니다(덜 쓰인 항목은 본문 hash로 걸러짐).
  - 꺼내기: 형식 이름·key·본문 hash가 맞고 본문을 끝까지 canonical 순서로 읽어야 씁니다. 아니면 원본에서 다시 만듭니다.
  - 수명: 최근 사용 8개만 남기고, 보존 정책 유예 시간(`grace_period_seconds`)보다 오래 쓰지 않은 항목과 남은 임시 파일을
    지웁니다. 공개할 때 정리합니다.
- digest는 해석하는 bytes 그대로 냅니다(`snapshot::source_semantic_of`로 한 번 읽은 파일 집합을 해석). 해석 중 작업 트리
  파일이 바뀌어도 key와 내용이 어긋나지 않습니다.
- 텍스트 원본이 없는 옛 chunk 프로젝트는 지금처럼 generation을 엽니다(보관하지 않음).

### 5. 이번에 하지 않은 것

- **새 프로젝트의 driver 기본 등록.** 새 프로젝트 `.gitattributes`(`crates/project/src/scaffold.rs`)는 small-fixes lane이
  고칩니다. 위 Context의 확인대로 driver 설정이 없는 저장소에서도 `merge=stellar` 줄은 일반 텍스트 병합으로 동작하므로, 기본
  내용에 `merge-driver install`이 더하는 줄(`candidate::install::attributes_lines`)을 넣어도 driver 없는 사용자가 나빠지지
  않습니다. Git 설정(`merge.stellar.driver`)은 commit되지 않는 저장소 로컬 값이라 지금처럼 신뢰한 프로젝트의 명시적 `install`로만
  씁니다.
- **목록 정렬 순서.** node·token·이미지 목록의 StableId 순서(명세)는 바꾸지 않습니다. 동시 추가의 줄 충돌은 driver와 conflict
  세션이 의미 단위로 풉니다.
- **파일 단위 semantic 조각 보관.** 편집 뒤 작업 트리는 여전히 원본 전체를 한 번 해석합니다.

## Alternatives

| 대안 | 판단 |
|---|---|
| driver가 Git으로 다른 쪽 tree를 읽어 세 쪽 문맥을 만듦 | `git merge` 중 driver가 불릴 때 `MERGE_HEAD`가 아직 없고(위 확인), rebase·cherry-pick은 기준 commit이 다릅니다. 확실히 정할 방법이 없고 driver가 Git을 실행하지 않는 규칙(ADR-0081 결정 8)도 깹니다. 미선택 |
| 줄 병합을 `git merge-file` 프로세스로 | 같은 규칙을 깨고 파일마다 프로세스가 늡니다. 미선택 |
| 줄 병합 결과를 검증 없이 받음(가장 빠름) | 부모 삭제 대 자식 추가처럼 줄로는 겹치지 않지만 원본으로 읽히지 않는 결과를 의미 엔진에 보낼 기회를 잃습니다. 검증은 프로젝트 해석 한 번입니다. 미선택 |
| conflict 세션이 commit tree 위에 stage blob을 덮어씀 | rename 감지나 가상 merge base에서는 stage 경로·내용이 그 commit tree와 맞지 않아 오히려 세 쪽이 어긋납니다. 세 쪽 모두 commit tree 그대로 씁니다. 미선택 |
| token set 통째 병합 유지(ADR-0113) | 디자인 시스템에서 가장 흔한 동시 작업(같은 set에 token 추가)이 어떤 경로로도 병합되지 않습니다. 미선택 |
| semantic snapshot을 프로세스 메모리에만 보관 | CLI·MCP는 호출마다 새 프로세스라 효과가 없습니다. 미선택 |
| key를 Git blob id로 | 작업 트리에는 blob id가 없습니다. 원본 bytes의 digest는 HEAD·index·작업 트리에 같게 적용됩니다. 미선택 |

## Consequences

- driver를 설치해도 일반 Git이 깨끗이 합치는 병합(새 View와 다른 쪽 문서 변경 등)은 깨끗이 끝납니다. 두 branch가 View를 하나씩
  더한 병합은 driver가 conflict로 남기고 `merge-driver resolve --apply`가 unmerged 0으로 풉니다. MCP 읽기 전용 conflict 보기도
  같은 세 쪽을 씁니다.
- 같은 token set에 두 쪽이 token을 하나씩 더하면 driver가 바로 병합합니다.
- 줄 단위로 겹치지 않는 병합은 driver 호출마다 원본 읽기와 프로젝트 해석 한 번입니다.
- semantic Git status는 편집 하나 뒤 작업 트리만 해석하고, 바뀐 것이 없으면 해석하지 않습니다. 사용자 임시 폴더에 항목이
  최대 8개(1만 node 문서에서 하나 약 4 MB) 남습니다.
- driver의 오류 메시지에 `token` 단위가 생깁니다(`문서 밖 의미(token)를 두 쪽이 다르게 바꿨습니다`). 결과 JSON 형식은 같습니다.

## Compatibility

- 원본 파일 형식·generation·journal·stamp·C ABI·CLI 결과 schema를 바꾸지 않습니다. 보관 항목은 사용자 임시 폴더의 cache이며
  프로젝트 파일이 아닙니다.
- 공개 Rust API 추가: `stellar_semantic_merge::line_merge::{merge_lines, LineMerge, MAX_EDIT_DISTANCE, WORK_BUDGET}`,
  `candidate::git_port::{SideFiles, MergeGit::side_files}`(기본 구현 있음), `candidate::session::read_side_files`,
  `stellar_ops::snapshot_store::{SemanticStore, SemanticKey, SEMANTIC_DIR, MAX_ENTRIES}`, `snapshot::source_semantic_of`, 시험
  지원 `test_support::{with_view, renamed_document}`.
- `MergeGit`의 다른 구현은 기본 구현(`None`)으로 지금처럼 작업 트리 문맥을 씁니다.

## Performance

같은 기계(Apple M3 Max)에서 같은 명령, release build로 쟀습니다. 결과는 같습니다(같은 tree hash, 같은 semantic 변경 JSON).
다른 작업의 build가 함께 돌아 시각마다 부하가 달랐으므로, 전·후를 번갈아 실행한 두 묶음을 모두 적습니다.

| 시나리오 | 전 | 후 |
|---|---|---|
| 5만 node(group 100×500), 세 group 파일의 11번째 줄과 8027번째 줄을 두 branch가 바꾼 `git merge`(driver 설치) | 14.85·16.32초 / 24.66·21.44·22.86초 | 1.85·1.70초 / 2.87·2.42·2.38초 |
| 같은 병합, driver 없음(대조) | 0.04·0.06초 / 0.78·0.07·0.11초 | 0.05·0.05초 / 0.11·0.07·0.08초 |
| 1만 node(group 20×500), 이름 한 줄을 바꾼 뒤 `stellar git status` | 0.80\~1.00초 / 0.80\~1.21초, 최대 RSS 103\~109 MB | 0.56\~0.62초 / 0.56\~1.04초, 104\~109 MB |
| 같은 상태에서 다시 `stellar git status` | 0.79\~0.82초 / 0.79\~0.93초 | 0.44\~0.45초 / 0.45\~0.67초, 77\~79 MB |
| 작은 프로젝트(View 하나) `stellar git status`(Git 실행 등 바닥값) | 0.39\~0.46초 / 0.37\~0.43초 | 0.39\~0.51초 / 0.33초 |

- 5만 node 병합은 driver 호출 셋(파일마다 원본 읽기와 해석 한 번)입니다.
- status의 남은 시간 대부분은 Git 프로세스 실행 등 해석 밖의 바닥값입니다(마지막 줄).
- 성능 예산 값은 바꾸지 않았습니다.

## Security

- 세 쪽 commit 읽기는 신뢰한 프로젝트에서만 gate를 거친 실행기로 합니다. 고정 argv, `core.fsmonitor=false`, pathspec 앞 `--`
  입니다. 읽은 blob은 비신뢰 입력이라 작업 트리 원본과 같은 상한과 같은 codec 검증을 거칩니다. symlink·submodule 항목은 읽지
  않습니다.
- semantic 보관 폴더는 ADR-0138 store의 비공개·소유자 검사를 통과한 폴더 아래 `0700` 폴더이고, 항목은 `0600`으로 만듭니다.
  다른 사용자가 항목을 바꿀 수 없고, 손상된 항목은 본문 hash로 거릅니다.
- driver는 여전히 Git을 실행하지 않고 작업 트리 원본만 읽습니다.

## Migration

- 바꿀 것이 없습니다. 이미 등록한 driver(같은 명령)는 새 동작을 그대로 씁니다. 보관 폴더는 처음 쓸 때 만들어집니다.
