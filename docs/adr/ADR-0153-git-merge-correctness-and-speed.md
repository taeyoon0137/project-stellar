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

### 1. driver는 줄 단위 3-way 병합을 먼저 하고, 구조 확인을 통과한 결과만 받는다

- 줄 단위 3-way 병합(diff3)을 `stellar_semantic_merge::line_merge::merge_lines`로 Rust에 둡니다. driver는 지금처럼 Git을
  실행하지 않습니다(ADR-0081 결정 8). 차이 계산은 `git merge`(ort)의 기본값인 histogram과 같은 절차입니다(개정 1에 확인한
  근거).
  - 세 bytes를 줄(끝 `\n` 포함)로 나누고, base↔ours·base↔theirs 차이를 histogram 방식으로 구합니다. 영역 안에서 나온 횟수가
    가장 적은 줄(원본에서는 id 줄처럼 한 번만 나오는 줄)을 기준으로 이어지는 같은 줄 묶음을 찾고 앞뒤를 다시 나눕니다. 영역의
    공통 줄이 모두 64번보다 많이 나오면 그 영역은 Myers 차이로 구합니다.
  - 바뀐 묶음의 자리를 Git의 `xdl_change_compact`와 같게 정리합니다(indent heuristic 없음). 두 파일 쪽에서 묶음을 위로 끝까지,
    다시 아래로 끝까지 밀며 이웃 묶음과 합치고, 다른 파일의 바뀐 묶음과 맞닿는 가장 아래 자리로 돌아옵니다. 묶음이 움직였고
    다른 파일 쪽 묶음이 비어 있지 않으면 두 묶음을 Myers 차이로 다시 나눕니다.
  - 두 차이 모두에서 바뀌지 않은 base 줄이 안정 줄이고, 안정 줄 사이가 불안정 영역입니다. 영역마다 ours가 base와 같으면 theirs,
    theirs가 base와 같으면 ours, 두 쪽이 같으면 그 값을 받고, 아니면 충돌입니다. 사이에 안정 줄이 없는 두 변경(바로 이웃한
    줄, 같은 자리 삽입)은 한 영역이라 충돌입니다.
  - 작업량 상한 2억(비교한 줄 수와 탐색 단계 수의 합)과 Myers 탐색 반경 상한 2만(앞쪽·뒤쪽 탐색이 각각 이 반경까지 가므로
    찾을 수 있는 편집 거리는 그 두 배 가까이)을 넘으면 계산을 멈추고 충돌로 답합니다.
  - `git merge-file --diff-algorithm=histogram`(Git 2.54)과 비교해 충돌 여부와 충돌 없는 결과 bytes가 모두 같았습니다(개정
    1의 수치). Myers 부분은 Git의 근사 탐색 규칙(비용 상한, 짝 없는 줄 미리 버리기)을 옮기지 않았으므로 공통 줄이 아주 많이
    반복되는 큰 입력에서는 다를 수 있습니다.
- **구조 확인.** 줄 병합은 의미를 모르고, 원본은 node·modifier·token 항목마다 같은 줄이 반복됩니다. 그래서 충돌 없는 결과도
  한쪽이 지운 항목 안의 다른 쪽 변경을 이웃 항목에 붙였을 수 있습니다(Git도 같음). 결과를 받기 전에
  `stellar_ops::merge_lines_check::keeps_changes_in_place`가 base·ours·theirs·결과 네 파일을 제한 YAML 값 트리로 읽어 확인합니다.
  - 값 하나(없음도 값)는 3-way입니다: 두 쪽이 같으면 그 값, 한쪽만 바뀌었으면 그쪽이어야 합니다. 두 쪽이 다르게 바꾼 값은 셋 다
    매핑이면 키별로, 셋 다 목록이면 항목별로 다시 봅니다. 그 밖(같은 scalar를 다르게 바꿈, 한쪽이 지운 값을 다른 쪽이 바꿈)은
    맞지 않음입니다.
  - 목록 항목의 정체성은 매핑 항목의 `id`·`$ref`·`file-hash`·`document` 키 가운데 처음 있는 것의 값이고, scalar 항목은 그
    값입니다. 모든 항목이 정체성을 가지고 겹치지 않을 때만 항목별로 봅니다. 결과 순서는 ours·theirs 각자의 순서를 지켜야 하고,
    두 쪽이 따로 더한 항목이 결과의 같은 자리(사이에 base 항목이 없음)에 함께 있으면 앞뒤를 정할 수 없어 맞지 않음입니다.
    정체성이 없는 항목이 있는 목록(`faces`, 위치 번호를 쓰는 문단·run)은 두 쪽이 모두 바꾸면 맞지 않음입니다.
  - 이 확인은 파일 하나의 구조만 봅니다. 다른 파일과의 참조(View 목록, 부모, Text style)는 원본 읽기(`decode`)가 확인합니다.
- `merge_text_file`(driver 한 경로):
  1. 줄 병합이 충돌 없이 끝나고 구조 확인을 통과하면(`merge_text::checked_line_merge`), 그 결과를 넣은 작업 트리 원본 집합을 한
     번 읽습니다(`decode`). 읽히면 그 결과를 받습니다. 의미 병합(세 쪽 해석·병합·인코딩)은 하지 않습니다.
  2. 아니면 지금처럼 작업 트리 문맥으로 의미 병합합니다.
  3. 의미 병합이 한쪽을 문맥과 함께 읽지 못했거나(`Decode`) 결과가 그 경로 밖 원본도 바꿔야 하면(`OtherFiles`), 1번의 줄 병합
     결과(충돌 없고 구조 확인 통과)가 있을 때 그것을 받습니다. 그 bytes는 driver가 없을 때 Git이 쓰는 bytes와 같습니다(같은 차이
     절차, 위 비교).
  4. 그 밖(받을 줄 병합 결과가 없고 의미 병합도 실패, 의미 conflict)은 지금처럼 `%A`를 바꾸지 않고 nonzero로 끝납니다.
- interface 파일(`design/interfaces/`)과 추가 root 문서 목록(`design/documents.stellar.yaml`)의 member·목록 병합(ADR-0145
  결정 4)이 병합하지 못하면(같은 member의 서로 다른 줄을 두 쪽이 바꿈, 작업 트리 문맥과 맞지 않음 등) 충돌 없고 구조 확인을
  통과한 줄 병합 결과가 있을 때 그것을 받습니다. 추가 root 문서 폴더 파일은 텍스트 원본 병합(위)을 그대로 씁니다. 컴포넌트 정의
  파일(`design/components/`)의 병합은 그대로입니다(그 파일 하나로 해석되는 병합이라 문맥 불일치가 없음).
- 그래서 driver를 설치해도, 일반 Git이 깨끗이 합치고 그 결과가 두 쪽 변경을 제자리에 담는 병합(새 View와 다른 쪽 문서 변경
  등)은 깨끗이 끝납니다. 예외는 둘입니다.
  - 줄 병합 결과가 원본으로 읽히지 않고(예: 한쪽이 지운 부모 아래 다른 쪽이 자식을 더함) 의미 병합이 실제 conflict를 찾으면
    conflict로 남깁니다. 일반 Git은 이때 읽을 수 없는 원본을 commit하게 둡니다.
  - 줄 병합 결과가 구조 확인을 통과하지 못하고 의미 병합도 못 하면 conflict로 남깁니다. 일반 Git은 이때 한쪽 변경이 다른 항목에
    붙었거나 앞뒤가 정해지지 않은 결과를 씁니다. 구조 확인이 맞는 결과를 거르는 경우(정체성 없는 목록을 두 쪽이 바꿈 등)도
    여기에 들어갑니다.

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
- 표의 세 쪽은 Git이 실제로 쓴 세 쪽과 다를 수 있습니다: merge commit을 `-m 2`로 cherry-pick·revert함(Git은 고른 부모를 씀),
  merge base가 여럿임(Git은 base들을 합친 가상 base를 씀), rename. 또 병합이 멈춘 뒤 사용자가 `design/` 원본을 손으로 해결·수정·
  stage·삭제했으면 세 쪽 commit에서 다시 계산한 결과가 그 손작업을 덮어씁니다. 그래서 index가 세 쪽 commit으로 설명될 때만 세
  쪽 commit을 쓰고, 아니면 작업 트리 문맥으로 물러섭니다(손작업이 세 쪽 공통 문맥이 됨). 확인은 다음 넷이고 하나라도 어긋나면
  물러섭니다(개정 2).
  1. resolve-undo 기록(`git ls-files --resolve-undo`): unmerged였다가 손으로 해결(`git add`·`git rm`)한 원본이 있음.
  2. 작업 트리가 index와 다름(`git diff --name-status`, unmerged 경로 제외): stage하지 않은 손 편집. `git diff`는 stat 정보만
     바뀐 파일을 내용으로 다시 확인하므로 내용이 같은 파일은 고친 것으로 보지 않습니다.
  3. unmerged 경로의 stage 1·2·3 blob(`git ls-files --stage`)이 base·ours·theirs commit의 같은 경로 blob과 다름(없음도 값).
  4. unmerged가 아닌 경로의 stage 0 blob(없음도 값)이 세 쪽 blob의 파일 단위 3-way 결과(두 쪽이 같으면 그 값, 한쪽만
     바뀌었으면 그쪽)와 다름. 두 쪽이 모두 바꿨는데 unmerged가 아닌 경로(Git이 내용을 병합함)는 index 내용이 세 쪽 blob의 줄
     병합 결과(driver 없는 Git과 구조 확인을 통과한 driver가 쓰는 bytes)와 같아야 합니다. driver가 의미 병합으로 쓴 결과도
     여기서 달라 물러섭니다.
- 물러선 작업 트리 문맥으로도 읽을 수 없으면(예: `-m 2` cherry-pick에서 stage 1 문서가 작업 트리에 없는 View 파일을 참조) 그
  단위는 이유와 함께 `unsupported`이고 아무것도 쓰지 않습니다.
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

- **새 프로젝트의 driver 기본 등록.** (개정 2026-12-01 통합 확인: 아래 계획과 달리 넣지 않았고, 넣지 않기로 정했습니다.
  끝의 개정 절) 새 프로젝트 `.gitattributes`(`crates/project/src/scaffold.rs`)는 small-fixes lane이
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
| 줄 병합 결과를 검증 없이 받음(가장 빠름) | 부모 삭제 대 자식 추가처럼 줄로는 겹치지 않지만 원본으로 읽히지 않는 결과와, 한쪽 변경이 다른 항목에 붙은 결과를 그대로 받습니다. 검증은 그 파일의 YAML 읽기 네 번과 프로젝트 해석 한 번입니다. 미선택 |
| 줄 차이를 Myers(최소 편집 거리)로 둠(처음 결정) | 같은 줄이 반복되는 node 항목 사이에서 Git(histogram)과 다른 자리를 골라, Git이 충돌로 남기는 삭제 대 수정을 이웃 node로 옮겨 깨끗이 합쳤습니다(개정 1). 미선택 |
| histogram만 쓰고 구조 확인 없음 | Git(histogram)도 원본 꼴 입력에서 의미상 틀린 clean 결과를 냅니다(개정 1 수치). driver를 설치한 사용자가 옛 의미 병합 driver보다 나빠집니다. 미선택 |
| 구조 확인을 "두 쪽 변경 묶음이 같은 node 블록(id 줄로 구분)에 걸치는지"로 함 | 원본 파일 종류마다 블록 경계 규칙을 따로 둬야 하고, 한 항목 안의 중첩 목록(modifier, token, Text style 표)을 다루지 못합니다. 제한 YAML 값 트리는 모든 원본 파일에 같은 규칙으로 적용됩니다. 미선택 |
| conflict 세션이 Git 자동 병합 결과를 `git merge-tree --write-tree`로 다시 얻어 index와 비교 | Git 병합을 한 번 더 실행하고, 그 실행의 attribute·merge driver 처리를 이번에 확인하지 않았습니다. 세 쪽 blob으로 파일 단위 3-way 결과를 직접 계산하면 같은 확인을 Git 병합 없이 합니다. 미선택 |
| conflict 세션의 쓰기를 unmerged 경로와 Git이 새로 놓은 경로로 한정 | unmerged 경로의 결과도 손 편집을 모르는 세 쪽에서 계산되므로, 다른 파일의 손 편집과 참조가 어긋난 원본을 쓸 수 있습니다. 미선택 |
| cherry-pick·revert의 부모 번호(`-m`)를 Git 상태에서 읽어 base를 정함 | Git이 그 값을 남기는 위치와 형식을 이번에 확인하지 않았습니다. stage blob 비교로 어긋남을 찾아 물러서면 잘못 쓰지 않습니다. 미선택 |
| conflict 세션이 commit tree 위에 stage blob을 덮어씀 | rename 감지나 가상 merge base에서는 stage 경로·내용이 그 commit tree와 맞지 않아 오히려 세 쪽이 어긋납니다. 세 쪽 모두 commit tree 그대로 씁니다. 미선택 |
| token set 통째 병합 유지(ADR-0113) | 디자인 시스템에서 가장 흔한 동시 작업(같은 set에 token 추가)이 어떤 경로로도 병합되지 않습니다. 미선택 |
| semantic snapshot을 프로세스 메모리에만 보관 | CLI·MCP는 호출마다 새 프로세스라 효과가 없습니다. 미선택 |
| key를 Git blob id로 | 작업 트리에는 blob id가 없습니다. 원본 bytes의 digest는 HEAD·index·작업 트리에 같게 적용됩니다. 미선택 |

## Consequences

- driver를 설치해도 일반 Git이 깨끗이 합치고 그 결과가 두 쪽 변경을 제자리에 담는 병합(새 View와 다른 쪽 문서 변경 등)은
  깨끗이 끝납니다. 두 branch가 View를 하나씩 더한 병합은 driver가 conflict로 남기고 `merge-driver resolve --apply`가 unmerged
  0으로 풉니다. MCP 읽기 전용 conflict 보기도 같은 세 쪽을 씁니다.
- 한쪽이 지운 node 안을 다른 쪽이 고친 병합은 driver도 conflict로 남깁니다(일반 Git, 옛 의미 병합 driver와 같음). 일반 Git이
  한쪽 변경을 다른 항목에 붙여 깨끗이 합치는 병합도 driver는 받지 않습니다(의미 병합으로 풀거나 conflict).
- conflict 세션은 사용자가 병합 중 손으로 고친 원본(stage 여부와 관계없이)을 덮어쓰지 않습니다. 그때와 `-m 2` cherry-pick·가상
  merge base에서는 작업 트리 문맥으로 물러서므로, 새 원본 파일이 생기는 병합은 `unsupported`로 남을 수 있습니다(이 결정 전과
  같음).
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
- 개정 1·2로 더한 공개 Rust API: `stellar_ops::merge_lines_check::keeps_changes_in_place`, `merge_text::checked_line_merge`,
  시험 지원 `test_support::{edited_first_leaf, replaced_first_leaf}`.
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

- 5만 node 병합은 driver 호출 셋(파일마다 원본 읽기와 해석 한 번)입니다. 개정 1(histogram 차이와 구조 확인) 뒤 같은 병합을
  다시 쟀습니다(개정 1의 수치). 구조 확인은 호출마다 그 group 파일(약 216 KB)의 YAML 읽기 네 번입니다.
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

## 개정(2026-12-01, 반박 검토 1차)

반박 검토가 찾은 정확성 결함 셋을 고치며 결정 1·2를 위와 같이 바꿨습니다. 아래는 바꾼 이유와 근거입니다.

### 개정 1: 줄 병합을 Git과 같은 histogram 차이로 바꾸고, 받기 전에 구조를 확인한다

- **결함.** 처음 결정은 줄 차이를 Myers(최소 편집 거리)로 구했습니다. node 항목은 id·순서 키 줄만 다르고 나머지 줄이 반복되므로,
  한쪽이 node 하나를 지우고 새 node를 더하면 최소 편집 거리 대응은 지운 항목을 이웃 항목이 한 칸씩 당겨진 것으로 맞춥니다.
  다른 쪽이 지운 node에 한 변경은 이웃 node로 옮겨 붙고, 결과는 원본으로도 읽혀 driver가 받았습니다(검토 재현: rectangle 3개 중
  첫 node 삭제와 새 node 추가 대 첫 node 너비 변경 → driver 없는 Git은 CONFLICT, 이 결정 전 driver는 삭제 대 수정 conflict,
  처음 결정의 driver는 깨끗이 병합하고 다음 node 너비가 바뀜). 처음 결정의 "driver가 없을 때 Git이 쓰는 bytes와 같다"는
  문장은 `git merge-file`의 기본값(Myers)과만 비교한 것이라 틀렸습니다.
- **확인한 근거.** `man git-merge`(Git 2.54)의 `diff-algorithm` 항목: ort는 histogram을 기본으로 씁니다. `man git-merge-file`:
  `merge-file`의 기본은 myers입니다. Git 소스(GitHub `git/git` master)의 `xdiff/xhistogram.c`(`scanA`·`try_lcs`·`find_lcs`·
  `histogram_diff`), `xdiff/xprepare.c`(histogram은 앞뒤 같은 줄 잘라내기와 짝 없는 줄 버리기를 하지 않음),
  `xdiff/xdiffi.c`의 `xdl_change_compact`(묶음 밀기, 다른 파일 묶음에 맞추기, histogram일 때 움직인 묶음 다시 나누기),
  `xdiff/xutils.c`의 `xdl_fall_back_diff`(그 구간을 Myers로 다시 차이)를 읽고 옮겼습니다. `xdiff/xmerge.c`는 hunk가 겹치지
  않는 조건 한 줄과 흐름 요약만 확인했습니다. 읽은 소스는 master이고 비교한 실행 파일은 이 기계의 Git 2.54이므로, 충돌 판정과
  결과가 같다는 것은 아래 비교로 확인했습니다.
- **비교(같은 기계, `git merge-file -p --diff-algorithm=histogram`, Git 2.54).** 작은 줄 집합(2\~9가지 줄)으로 만든 임의 입력에서
  충돌 여부와 충돌 없는 결과 bytes를 비교했습니다(비교 도구는 저장소 밖 임시 도구이고, 저장소 시험은 아래).

| 입력 | 처음 결정(Myers) | 개정 1(histogram) |
|---|---|---|
| 길이 30 미만, 3,000쌍 × 3 seed | 다름 45·33·33쌍(Git만 충돌 없음 20·13·14, 이 구현만 충돌 없음 24·18·17, 결과 다름 1·2·2) | 다름 0·0·0쌍 |
| 길이 200 미만 2,000쌍, 길이 300 미만 1,500쌍, 길이 600 미만 1,000쌍(공통 줄이 64번 넘게 나와 Myers로 물러서는 영역 포함) | 재지 않음 | 다름 0쌍 |
| 검토의 원본 꼴 node 목록 입력(rectangle 1\~5개, 두 쪽 편집) 1,500쌍 × 3 seed | 검토 측정: Git과 다른 의미상 틀린 clean 결과 8·9·9쌍 | Git과 모두 같음(Git 자신이 의미상 틀린 clean 결과 13·13·13쌍) |

- 시험 `crates/semantic-merge/tests/line_merge_git.rs`가 같은 비교 400쌍을 매번 돌립니다.
- **구조 확인.** Git(histogram)도 원본 꼴 입력에서 의미상 틀린 clean 결과를 내므로(위 표), 줄 병합 결과는 결정 1의 구조 확인을
  통과해야 받습니다. 원본 꼴 node 목록 임의 입력 1,500쌍(시험 `accepted_line_merges_always_match_the_field_level_merge`)에서
  줄 병합이 충돌 없이 끝난 1,069쌍 가운데 1,031쌍이 확인을 통과했고 모두 id·필드별 3-way 정답과 같았습니다. 거른 38쌍 가운데
  28쌍은 정답과 다른 결과(변경이 옮겨 붙음, 두 쪽이 더한 node의 앞뒤가 정해지지 않음)였고 10쌍은 정답과 같은데도 거른
  경우였습니다(보수적 판정, driver는 이때 의미 병합으로 넘어감).
- **재현 확인(release build).** 검토의 재현 저장소에서 driver를 바꿔 같은 `git merge`를 실행했습니다: 이 결정 전 driver는
  conflict, 처음 결정의 driver는 깨끗이 병합하고 다음 node(`…7d01`) 너비가 14px, 개정 1의 driver는 conflict(Git과 같음, `%A`
  그대로).
- **속도.** 결정 1의 5만 node 병합(driver 설치)을 번갈아 다섯 번씩 다시 쟀습니다: 처음 결정 1.71\~2.39초, 개정 1 1.73\~3.50초
  (첫 회 3.50초는 같은 시각 driver 없는 대조도 0.44초로 느렸음, 나머지 1.73\~1.76초), 이 결정 전 16.94초. 결과 tree는 모두
  `7c1dae47…`로 driver 없는 병합과 같았습니다.

### 개정 2: conflict 세션은 index가 세 쪽 commit으로 설명될 때만 세 쪽 commit에서 원본을 읽는다

- **결함.** 처음 결정은 손작업을 resolve-undo 기록과 작업 트리 ↔ index 차이로만 찾았습니다. 병합이 멈춘 뒤 사용자가 충돌 없던
  원본을 고쳐 `git add`하거나 `git rm`하면 둘 다 보이지 않아, 세 쪽 commit에서 다시 계산한 결과가 그 편집을 되돌리고 다시
  stage했습니다(검토 재현: 문서 이름 손 편집이 `Document`로 돌아감). 또 cherry-pick·revert의 base를 첫 부모로 고정해, merge
  commit을 `-m 2`로 cherry-pick하면 반대쪽 부모의 변경을 들이고 Git이 놓은 새 View 파일을 지웠습니다.
- **바꾼 것.** 결정 2의 확인 3·4(stage blob 대 세 쪽 commit, stage 0 대 파일 단위 3-way)를 더했습니다. 두 쪽이 모두 바꿨는데
  unmerged가 아닌 경로는 index blob을 함께 읽어 줄 병합 결과와 비교합니다(읽기 상한 합계를 `MAX_PROJECT_BYTES`의 4배로).
- **재현 확인(release build, 검토 재현 저장소 복사본).** 문서 이름 손 편집 뒤 `merge-driver resolve . --apply`: 처음 결정은
  `document.stellar.yaml`을 다시 써서 이름이 `Document`로 돌아감, 개정 2는 unmerged View 파일만 쓰고 `Hand Renamed`가 남음.
  `-m 2` cherry-pick: 처음 결정은 Alpha 대신 Beta를 들이고 `alpha.stellar.yaml`을 지움, 개정 2는 쓰지 않고 `unsupported`(stage 1
  문서가 작업 트리에 없는 Beta View를 참조)이며 `alpha.stellar.yaml`이 남음.
- 시험: `a_staged_hand_edit_of_a_clean_source_survives_the_session`, `a_mainline_two_cherry_pick_does_not_use_the_first_parent_as_base`,
  `a_virtual_merge_base_falls_back_to_the_working_tree_context`, `hand_resolved_or_edited_sources_keep_the_working_tree_context`
  (stage한 편집과 `git rm` 추가). 네 시험 모두 처음 결정의 코드에서는 실패합니다.

## 개정(2026-12-01, 통합 확인: 새 프로젝트 기본 `.gitattributes`)

- **사실.** 결정 5는 새 프로젝트 기본 `.gitattributes`에 `merge=stellar` 줄을 small-fixes lane이 넣는다고 적었지만, 두 lane
  어디에서도 넣지 않았습니다. small-fixes(ADR-0159)는 `assets/** -text` 줄만 더했고, 지금 기본 내용
  (`scaffold::DEFAULT_GITATTRIBUTES`)에는 `merge=` 줄이 없습니다.
- **결정.** 넣지 않습니다. driver 줄은 지금처럼 신뢰한 프로젝트에서 사용자가 부른 `stellar merge-driver install`만 더합니다
  (ADR-0081 결정 9). 이유는 셋입니다.
  - driver는 저장소 로컬 Git 설정(`merge.stellar.driver`)이 있어야 돌고, 이 설정은 commit되지 않습니다(`.git/config`). 기본
    줄만으로는 clone한 누구에게도 driver가 돌지 않아 얻는 것이 없습니다.
  - 설정이 반쯤 있는 저장소에서는 줄이 해가 됩니다. 아래 실험 3처럼 `merge.stellar.name`만 있고 driver 명령이 없으면 Git이 그
    파일이 걸린 병합을 아예 멈춥니다. 기본 줄이 있으면 사용자가 driver를 등록하지 않았거나 지운 저장소도 이 상태에 걸릴 수
    있습니다.
  - driver를 쓸지 정하고 설치를 안내하고 설치 여부를 확인하는 일은 앱(셸)의 몫입니다. 지금 앱에는 그 화면이 없고 등록 경로는
    `stellar merge-driver install` 하나입니다(`git grep install_driver` 결과 `crates/ops/src/candidate/install.rs`와
    `tools/stellar-cli/src/merge_driver.rs`뿐).
- **실험(Git 2.54.0, Apple Git-157, 전역·시스템 설정을 끈 새 저장소).** `.gitattributes`에 `*.txt merge=stellar`를 두고 한
  파일의 줄을 두 branch에서 바꿔 `git merge`했습니다. `git check-attr merge f.txt`는 네 경우 모두 `stellar`입니다.

| 저장소 로컬 설정 | 겹치지 않는 줄 변경 | 같은 줄 변경 |
|---|---|---|
| 1·2. `merge.stellar.*` 없음 | 내장 텍스트 병합, 깨끗이 합침(exit 0) | 내장 텍스트 병합, 충돌 표시와 unmerged stage 3개(exit 1) |
| 3. `merge.stellar.name`만 있음 | `fatal: custom merge driver stellar lacks command line.`(exit 128), 병합 안 함 | 같음(exit 128), HEAD 그대로 |
| 4·5. `merge.stellar.driver` 있음(호출을 기록하고 1로 끝나는 명령) | driver 호출, 충돌(exit 1) | driver 호출, 충돌(exit 1), 충돌 표시 없음(`%A` 그대로) |

  - gitattributes 문서(`git help gitattributes`, merge 속성의 String 항목)는 "지정한 custom merge driver로 병합한다"고만 하고
    driver가 정의되지 않았을 때를 적지 않습니다. 위 실험이 근거입니다.
- **함께 고친 것.** `install_driver`는 `merge.stellar.name`을 쓰고 `merge.stellar.driver`를 썼습니다. 두 번째 쓰기가
  실패하면 실험 3의 상태(이름만 있음)가 남아, 이미 `merge=stellar` 줄이 있는 저장소(다른 사람이 등록해 commit한 줄 포함)의
  병합이 모두 멈췄습니다. 이제 driver 명령을 먼저 씁니다. driver만 남은 상태는 실험 4·5처럼 driver가 돕니다. 다시 실행하면
  이름을 마저 씁니다(시험 `a_failed_install_never_leaves_a_name_without_the_driver`).

## 개정(2026-12-01, 통합 확인: semantic status 보관 경로의 저장 복구)

- 결정 4의 보관 경로(`git::cached_semantic_of`)는 작업 트리 원본을 바로 읽어 digest를 냈습니다. 그래서 중단된 여러 파일 저장
  거래가 남은 작업 트리에서 `stellar git status`가 섞인 원본(새 View 파일과 앞 문서 파일)을 해석하고 그 digest로 보관했습니다.
  ADR-0152 결정 5(읽기 전에 복구)를 건너뛴 것입니다. 이제 원본을 읽기 전에 `recover_interrupted_saves`로 복구합니다(보관하지
  않는 `semantic_of`와 같음). materialize한 Git tree에는 journal이 없어 아무것도 하지 않습니다.
- 시험: `git::tests::cached_semantic_recovers_an_interrupted_save_before_reading`, CLI
  `git::status_recovers_an_interrupted_save_before_reading_the_working_tree`(거래를 남긴 작업 트리의 status가 복구한 뒤 결과와
  같음). 두 시험 모두 복구 호출을 뺀 코드에서 실패합니다.

## 개정(2026-12-01, 교차 검토 보완)

### 개정 3: 파일 경계 이동, 물러섬 결과 검증, 차이 계산 상한, binding·token 항목

통합 build의 교차 검토가 driver 빠른 길과 물러섬에서 네 가지를 찾았습니다. 모두 재현한 뒤 고쳤습니다.

- **파일 경계를 넘는 이동과 삭제.** 한쪽이 Frame 아래 이름 하나를 키워 그 Frame을 64 KiB 경계 너머 하위 파일로 옮기고
  (ADR-0147) 다른 쪽이 그 Frame을 지우면, View 파일에서는 두 쪽이 같은 node 항목을 뺀 것으로 보여 줄 병합도 구조 확인도
  깨끗했습니다. 옮긴 쪽의 새 하위 파일은 Git이 그대로 더하므로 지운 Frame이 충돌 없이 되살아났습니다. 반대 경계(하위
  파일을 부모 파일로 되돌림 대 나뉜 Frame 삭제)와 묶음 경계(자식들을 묶음 파일로 옮김 대 그 자식 삭제)도 같았습니다.
  driver 설정 없는 일반 Git도 같은 결과입니다. 이제 driver는 base와 비교해 어느 쪽이든 그 파일의 `$ref` 목록을 바꿨고(하위
  파일·묶음이 생기거나 없어짐) 두 쪽이 그 파일에서 같은 node 항목이나 같은 `$ref` 항목을 뺐으면
  (`merge_lines_check::may_move_across_files`) 줄 병합 결과를 빠른 길에서도 물러섬에서도 받지 않습니다. 의미 병합은 그
  경우 한쪽을 작업 트리 문맥과 함께 읽지 못하므로 nonzero로 끝나고, conflict 세션이 세 쪽 commit 전체로 병합해
  delete-vs-move 등의 conflict를 냅니다. 두 쪽이 같은 Frame을 따로 지운 병합처럼 실제로는 깨끗한 경우도 세션으로 넘어갑니다
  (세션이 세 쪽 commit으로 다시 병합함, 이 경우를 따로 시험하지는 않았습니다).
- **물러섬 결과 자체의 오류.** 의미 병합이 한쪽을 문맥과 함께 읽지 못하거나(`Decode`) 결과가 다른 파일도 바꿔야
  하면(`OtherFiles`) 결정 1의 3번은 줄 병합 결과를 읽기 실패 이유와 관계없이 받았습니다. 그래서 한쪽이 같은 View를 분할하면서
  같은 속성에 binding을 하나씩 더한 병합이 충돌 없이 끝나고, 결과는 "같은 속성에 binding 둘"로 열리지 않았습니다. 이제
  물러섬은 결과를 문맥에 넣어 문맥에 없는 참조 대상만 빼고 읽어 보고(`source_v4::project::decode_lenient`: 없는 View·하위
  파일·묶음은 건너뛰고, 어디서도 참조하지 않은 파일과 컴포넌트 정의가 집합에 없는 interface는 거부하지 않음), 읽히면 받습니다.
  결과 자체의 오류(같은 속성 binding 중복 같은 문서 검증 실패, schema 4·5 표기 섞임, 문법·키·순서·부모)가 있으면 받지 않고
  nonzero로 끝내 세션에 넘깁니다. interface 파일의 받기 조건도 같은 기준입니다(`git_merge_sources`).
- **차이 계산 상한.** 묶음 경계를 넘는 편집은 View 파일 약 4만 줄을 묶음 파일로 옮기고 몇 줄만 남깁니다. histogram 차이가
  반복 줄 영역을 Myers로 넘기면 편집 거리가 탐색 반경 상한(`MAX_EDIT_DISTANCE` 20,000, 찾을 수 있는 거리 약 4만)을 넘어 줄
  병합이 충돌로 답했고, 그 파일의 다른 줄(root 이름)을 바꾼 쪽과의 병합을 driver만 conflict로 남겼습니다(일반 Git은 깨끗).
  이제 반경 상한에 닿은 영역(또는 두 쪽 줄 수 차이만으로 닿을 것이 분명한 영역)은 충돌 대신 영역 전체를 바뀐 줄로 봅니다
  (`line_merge` 모듈 문서). 거친 차이는 불안정 영역을 넓히기만 하므로 충돌이 늘 수는 있어도, 충돌 없이 끝난 결과의 bytes는
  더 고운 차이의 결과와 같습니다. 작업량 상한(`WORK_BUDGET`)은 그대로 충돌입니다. 반경 상한에 걸리는 Myers는 몇 초가 걸릴 수
  있었으나(debug 약 8초), 줄 수 차이로 분명한 경우는 탐색하지 않습니다.
- **binding·token 항목.** 구조 확인은 두 쪽이 다르게 바꾼 매핑을 키별로 다시 봐서, 한쪽은 binding의 속성을, 다른 쪽은 같은
  binding의 값을 바꾼 병합이 어느 쪽도 쓰지 않은 조합으로 깨끗이 끝났습니다. 의미 병합은 같은 binding을 두 쪽이 다르게
  바꾸면 conflict입니다(ADR-0162 결정 5). token도 같습니다(결정 3). 이제 node 항목의 `bindings`와 token set 파일의 `tokens`는
  항목을 통째 한 값으로 3-way합니다(필드 단위 병합은 의도하지 않음).

결정 1의 3번 문장은 "1번의 줄 병합 결과가 있고, 그 결과가 문맥에 없는 참조 대상만 빼고 읽히며, 파일 경계 이동과 삭제가 겹친
꼴이 아닐 때 그것을 받습니다"로 읽습니다. 위 "예외는 둘" 목록에 셋째를 더합니다: 한쪽이 Frame이나 자식을 파일 경계 너머로
옮기고 다른 쪽이 그 node를 지운 병합은 driver가 conflict로 남깁니다(일반 Git은 이때 삭제를 잃습니다). Consequences 둘째 항목
"한쪽이 지운 node 안을 다른 쪽이 고친 병합은 driver도 conflict로 남깁니다"는 이제 그 node가 다른 파일로 옮겨진 경우에도
맞습니다.

시험:

- `tools/stellar-cli/tests/text_source_git.rs`: Frame 64 KiB 경계 대 그 Frame 삭제(양방향, 반대 경계 포함), 묶음 경계 대 자식
  삭제(양방향)는 driver가 conflict로 남기고 세션이 conflict를 냅니다. 고치기 전 코드로는 네 방향 모두 exit 0이었습니다. 묶음
  경계 편집 대 root 이름 변경은 driver가 깨끗이 병합합니다(고치기 전 줄 병합은 exit 65).
- `merge_text_tests`: 분할한 쪽과 binding을 더한 쪽의 물러섬(결과 자체가 틀림)을 받지 않고, 문맥에 없는 하위 파일만 다른
  결과는 받습니다. 같은 binding·token의 다른 줄을 두 쪽이 바꾼 병합은 줄 병합을 받지 않습니다.
- `line_merge_tests`: 반경 상한을 넘는 영역과 그 밖 한 줄 변경이 병합되고, 영역 안 변경은 충돌입니다(고치기 전 충돌, 8초).

## 개정(2026-12-01, 텍스트 원본 후속: 세션의 index 판정과 driver 판정)

[ADR-0164](ADR-0164-text-source-io-limits-and-merge-followups.md) 결정 6·8·9·10·12입니다.

### 개정 4: driver가 의미 병합으로 쓴 index도 세 쪽 commit으로 설명한다

- **결함.** 결정 2의 확인 4는 두 쪽이 모두 바꿨는데 unmerged가 아닌 경로의 index blob을 세 쪽 blob의 줄 병합 결과와만
  비교했습니다. 그래서 driver가 그 경로를 의미 병합으로 써 두면 세션은 index를 설명하지 못해 작업 트리 문맥으로 물러섰습니다.
  두 branch가 View를 하나씩 더하면서 같은 View에 node도 하나씩 더하면(같은 자리 추가라 그 View 파일의 줄 병합은 충돌, driver
  의미 병합은 성공) 문서 원본만 unmerged로 남는데, 작업 트리 문맥에서는 base 문서가 두 새 View 파일을 참조하지 않아 세션이
  `unsupported`였습니다. Consequences 첫 항목("두 branch가 View를 하나씩 더한 병합은 … unmerged 0으로 풉니다")이 이 조합에서
  틀렸습니다.
- **바꾼 것.** 확인 4는 index blob이 줄 병합 결과와 같거나, 세 쪽 commit으로 다시 계산한 driver 결과와 같으면 설명된 것으로
  봅니다. driver 결과는 driver와 같은 함수(`git_merge_sources::merge_source_file`, 컴포넌트 정의는
  `file_merge::merge_semantic_file`)로 계산하고 문맥은 ours commit의 원본(driver가 불릴 때의 작업 트리, 결정 1)입니다. 줄
  병합으로 설명되지 않는 경로가 있을 때만 계산합니다. 병합 전 작업 트리에 commit하지 않은 원본 편집이 있었으면 driver 문맥이
  달라 지금처럼 물러섭니다.
- **비용.** 다시 계산은 driver가 그 경로에 쓴 함수 그대로라 의미 병합 경로마다 `git merge`의 driver 한 번과 같은 시간이 세션에
  더해집니다(51.8 MB 원본에서 경로 하나에 약 3.2초, 49개면 세션 156\~160초로 `git merge` 160.8초와 비슷, 최대 RSS 약 1.3\~1.6 GB
  증가). 줄이는 일(driver 결과 기록)은 후속입니다([ADR-0164](ADR-0164-text-source-io-limits-and-merge-followups.md) 결정 6).
- 시험 `text_source_git::a_view_file_merged_by_the_driver_still_lets_the_session_use_the_side_commits`(driver 설치, 같은 View에
  두 쪽 node 추가와 두 쪽 View 추가 → `resolve --apply` 뒤 unmerged 0·`validate` ok·두 node 모두 있음). 고치기 전 코드에서는
  `unsupported`로 실패합니다.

### 결정 1의 차이 범위와 판정 문장

- 결정 1의 "Myers 부분은 … 공통 줄이 아주 많이 반복되는 큰 입력에서는 다를 수 있습니다"는 실제보다 좁았습니다. Myers가 도는
  영역(64번 넘게 나오는 영역, compaction 재분할)에서는 Git과 다른 짝을 고를 수 있고, 반복이 15번 정도인 node 목록의 블록
  교체(node 여러 개를 새 node로 바꿈)에서도 다른 예가 있습니다(검토 비교: node 20\~100개 목록 3,000쌍 중 2쌍, 길이 150\~750
  반복 입력 1,200쌍 중 4쌍). 결정 1의 3번 "그 bytes는 driver가 없을 때 Git이 쓰는 bytes와 같습니다"는 "대부분 같고, 다를 때도
  구조 확인과 읽기를 통과한 결과만 받습니다"로 읽습니다. 검토 사례(Rust만 충돌 없음, ours가 지운 node에 theirs가 한 변경을
  잃음)는 구조 확인이 거릅니다(시험 `merge_lines_check::tests::a_block_replacement_line_merge_that_differs_from_git_is_refused`).
- 빠른 길의 엔진 규칙: 줄 병합 결과를 받기 전의 `decode`는 문서 모델을 만들 때 엔진 검증(`validate_document`: 형제 순서 키 유일
  등)을 합니다. 한쪽이 node를 부모 P 아래 순서 키 k로 옮기고 다른 쪽이 P 아래 순서 키 k인 새 node를 더한 병합은 줄 병합과
  구조 확인을 통과하지만 driver가 받지 않습니다(시험 `merge_text::tests::a_line_merge_with_duplicate_sibling_order_keys_is_not_accepted`).
  검사를 더하지 않습니다.
- 구조 확인이 맞는 결과를 거르는 경우(개정 1의 1,069쌍 중 10쌍)에 의미 병합도 문맥 때문에 못 하면 driver는 conflict로 남기고,
  세션이 세 쪽 commit 전체로 병합합니다. 개정 4로 driver가 다른 경로를 의미 병합해 둔 병합에서도 세션이 세 쪽 commit을 씁니다.

### interface 물러섬 판정 비용

- interface 줄 병합 물러섬 판정(개정 3, ADR-0161 개정)은 결과와 세 쪽을 bytes마다 프로젝트 전체로 읽어 해석을 최대 다섯 번
  했습니다. `decode`의 library 밖 단계는 interface 파일에 기대지 않으므로, 이제 interface 파일을 모두 뺀 문맥을 한 번 해석하고
  bytes마다 library 파일(컴포넌트 정의·interface·token set)만 다시 읽습니다(같은 판정). node 45,000개 문맥에서 판정 전체 중앙값
  1.2\~1.4초, 고치기 전과 같은 해석은 2.7\~3.3초였습니다(release, load 38\~41). 세 쪽 가운데 하나가 문맥과 함께 읽히지 않을 때
  줄 병합 결과를 받는 분기에 전용 시험을 더했습니다(`git_merge_sources::tests::an_interface_unreadable_in_the_working_tree_takes_the_clean_line_merge`).

### 이름만 남은 driver 설정

- 결정 5 개정이 남긴 항목("이미 이름만 남은 설정은 고치지 않음"): `install_driver`는 설정 key마다 지금 값과 비교해 쓰므로 다시
  설치하면 빠진 driver 명령을 씁니다. 별도 상태 명령은 두지 않습니다(시험 `text_source_git::reinstalling_fixes_a_name_only_driver_config`).
