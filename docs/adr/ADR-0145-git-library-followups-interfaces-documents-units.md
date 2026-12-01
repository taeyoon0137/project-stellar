# ADR-0145: 계산 token export, interface·추가 문서 원본 단위와 의미 병합, 변환 중 unstage, GC 잠금, 창 library 진단 index

## Status

Accepted (2026-11-24). engine lane `followups-git-library`의 결정입니다. ADR-0131 Consequences("semantic Git 원본 단위 분류는
`interfaces/`·`documents/`를 모름, merge driver 대상에도 없음")와 Decision 2("리터럴만 읽는 호출자(library export 서명 등)는
계산 token을 읽지 않음"), ADR-0137 Consequences("앱 진단 표시는 UI 재설계 때"), ADR-0138 결정 2(유휴 GC 저장 잠금)의 후속입니다.
ADR-0131·ADR-0137·ADR-0138 본문은 고치지 않습니다. 보호 경로(`crates/storage`·`crates/core-types`·`crates/ffi`·`schemas`·
`config/performance-budgets.yaml`)는 바꾸지 않습니다. 셸 FFI·Swift UI는 더하지 않습니다(사용자 방향 2026-11-23).

## Context

- ADR-0131이 텍스트 원본에 계산 token(`TokenSetSource::computed`), 컴포넌트 interface 원본(`design/interfaces/<이름>.stellar.yaml`),
  추가 root 문서(`design/documents.stellar.yaml`·`design/documents/<slug>/`)를 더했습니다. 이 형식을 모르는 경로가 남았습니다.
  - library export index(`library_exports::exports_of`)는 리터럴 token만 담아, 계산 token의 이름·타입·식을 바꿔도 export가 같았습니다.
    library 갱신 diff(XV.7.2)와 후보 검증(XV.7.3)이 그 변경을 보지 못합니다.
  - 선택 staging의 동반 단위 계산(`git/companion.rs`)도 리터럴 token id만 모았습니다.
  - semantic Git 원본 단위(`SourceUnit`)는 interface·추가 문서 경로를 generation 묶음으로 보았고, 변경 ID stage가 index 원본을 첫
    문서로 다시 쓸 때 인코딩 결과에 없는 추가 문서 파일을 지웠습니다. 후보 원본 의미 비교(`snapshot::source_semantic`)는 첫 문서만
    담아 cache generation(모든 root 문서)과 비교가 어긋났습니다.
  - merge driver pattern에 두 경로가 없어 Git 줄 병합이었고, 첫 문서 텍스트 원본 병합은 추가 문서 파일을 "다른 파일"로 보아
    실패했습니다. conflict 세션은 결과에 없는 추가 문서·interface 파일을 지우려 했습니다.
  - CLI `component-source`에는 정의를 지우는 명령이 없고, 정의 파일만 지우면 짝 없는 interface 때문에 프로젝트 원본 전체가 읽히지
    않습니다.
- 옛 배치 변환 표시가 있을 때(ADR-0131 결정 4) semantic Git unstage도 stage·commit처럼 바꾼 원본 전체를 `git add`했습니다.
- 유휴 GC(ADR-0138 결정 2)는 잠금 폴더를 설정으로 따로 받았고, 시험은 GC에만 임시 폴더를 주어 Save Now와 같은 잠금으로
  배제되는지 보이지 못했습니다.
- `library_open::read_manifest`와 `ManifestEdit::open`이 `stellar.yaml` 읽기를 각자 구현했습니다.
- 창 session은 문서 참조 진단(`WindowLibraries::document_diagnostics`)을 만들 수만 있고 진단 index에 넣는 경로가 없었습니다.

## Decision

### 1. library export index는 계산 token도 담는다

- token set export 목록은 리터럴·계산 token을 합친 id 오름차순입니다(`TokenSetSource::token_ids`와 같은 집합). 계산 token의 타입
  표기는 선언 타입(`type_signature`), 값 지문은 기본 식 canonical AST bytes입니다. 개수 상한은 두 종류를 함께 셉니다.
- 리터럴 token의 지문(`TypedValue::to_bytes`)은 그대로입니다.

### 2. interface는 컴포넌트 단위, 추가 root 문서는 문서 하나가 단위다

- `design/interfaces/<이름>.stellar.yaml`은 같은 이름의 컴포넌트 단위 `file:design/components/<이름>.stellar.yaml`에 속합니다
  (interface는 정의 없이 읽을 수 없음). interface 경로 자체는 단위 이름으로 받지 않습니다.
- 문서 폴더 `design/documents/<slug>/` 아래 파일 전체는 `file:design/documents/<slug>/document.stellar.yaml` 단위이고, 목록 파일
  `design/documents.stellar.yaml`은 따로 한 단위입니다. generation 묶음 선택은 지금처럼 텍스트 원본 파일 전체(추가 문서 포함)를
  덮습니다.
- 목록과 폴더가 어긋나는 선택은 필수 동반 단위로 막습니다(목록이 가리키는 폴더가 후보에 없거나 후보 폴더를 목록이 가리키지 않음).
  필요한 단위는 원천(stage: 작업 트리, unstage: HEAD) 쪽 상태로 정합니다. 기준 index에서 이미 어긋난 짝은 요구하지 않습니다. 이
  동반은 단위 이름이 이유라 `CompanionReason` 항목을 더하지 않습니다(그 형식은 컴포넌트·token 참조용).
- 변경 ID stage가 index 원본을 다시 쓸 때 첫 문서 인코딩 결과에 없는 추가 문서 파일을 지우지 않고, 후보 snapshot에 있는 추가
  문서는 그 레코드·Context로 문서 폴더를 다시 씁니다(`source_v4::documents::encode`). 컴포넌트 원본(정의·interface)은 원본 단위가
  다룹니다.
- 원본 의미(`snapshot::source_semantic`)는 추가 root 문서도 담습니다(cache generation과 같은 문서 집합).

### 3. 동반 단위 판정의 token id는 `TokenSetSource::token_ids`다

- token set 원본의 token id는 리터럴·계산 token 모두입니다. 계산 token을 참조하는 컴포넌트 정의도 그 token set을 동반으로 요구합니다.

### 4. merge driver가 interface와 추가 root 문서를 의미 병합한다

- `.gitattributes` 대상에 `design/interfaces/*.stellar.yaml`, `design/documents.stellar.yaml`, `design/documents/**/*.stellar.yaml`을
  더합니다(`git_merge_sources::ATTRIBUTE_PATTERNS`, 컴포넌트 줄은 여전히 마지막). driver는 `merge_source_file` 하나로 보냅니다.
- 문서 폴더 파일: 그 폴더만 원본 파일 집합으로 보고 텍스트 원본 병합(`merge_text_file`)을 그대로 씁니다. 첫 문서와 같은 codec이라
  문서 레코드·Context가 semantic snapshot 엔진으로 병합됩니다. 병합 경로를 하나 더 만들지 않습니다.
- 목록 파일: 문서 경로의 3-way입니다. 한쪽이 지운 문서는 빼고 한쪽이 더한 문서는 더하며, 한쪽만 순서를 바꿨으면 그 순서입니다. 두
  쪽이 서로 다르게 순서를 바꿨으면 병합하지 않습니다. 다른 쪽에만 있는 항목은 그쪽 앞 항목 뒤에 둡니다.
- interface 파일: Property·Slot·transition(선언 순서)과 action·상태 변수(id 순서)를 id별로 3-way합니다. 같은 id를 두 쪽이 다르게
  바꿨거나 선언 순서를 서로 다르게 바꿨으면 병합하지 않습니다. 결과는 작업 트리(ours) 정의와 함께 원본 reader(`project::decode`,
  library 검증)를 통과해야 하고, 원본 encoder(`interface::encode`)가 다시 쓴 canonical bytes가 결과입니다. 모든 member가 빠지면
  파일 삭제입니다.
- 세 쪽 중 두 쪽이 같으면 해석하지 않고 바뀐 쪽을 받습니다. 병합하지 못하면 오류이고 Git이 conflict로 남깁니다.
- 첫 문서 텍스트 원본 병합(`merge_text`)과 conflict 세션은 interface·추가 문서 파일을 병합 결과 밖으로 봅니다(`is_component_file`·
  `is_documents_path`): 결과에 넣지 않고, "다른 파일도 바꿔야 함"으로 보지 않고, 지우지 않습니다.

### 5. 변환 표시가 있을 때 unstage는 index를 원본으로 바꾸지 않는다

- unstage는 index에서 빼는 요청이라 바꾼 원본 전체를 `git add`하는 전환(ADR-0131 결정 4)과 맞지 않습니다. 원본 없이 옛 경로만 빼면
  Git 원본이 끊기므로 옛 경로도 그대로 둡니다(`GitSession::migrate_cache_for_unstage`). 변환 표시가 없으면 지금처럼 옛 경로를 뺍니다.
- 변환 표시가 있는 동안 변경 ID unstage는 `GitError::ConvertedSourceNotStaged`로 이유를 알립니다(index에는 옛 배치뿐). 원본 단위
  unstage(옛 배치 generation 묶음)도 index를 원본으로 바꾸지 않습니다. 다만 HEAD가 옛 배치면 후보 tree를 열 때 옛 배치 경로가 cache
  위치로 옮겨져(`cache::prepare_snapshot`) 후보를 만들 수 없으므로 이 unstage는 index를 바꾸지 않고 실패합니다(fail closed). 이는
  이 결정 전부터 있던 한계이고, 옛 배치 HEAD 후보 tree를 옮기지 않고 읽는 일은 후속입니다.
- 전환은 stage·commit·`stellar cache migrate`가 합니다(ADR-0131 결정 4 그대로).

### 6. `stellar.yaml` 읽기는 reader 하나다

- `library_resolve::read_manifest_file`(없으면 `Ok(None)`, 읽은 bytes 함께)을 편집(`ManifestEdit::open`)과 library 열기
  (`library_open::read_manifest`)가 같이 씁니다. 각 호출자는 결과·오류만 자기 형식으로 바꿉니다. 동작은 같습니다.

### 7. 유휴 GC는 그 프로젝트 창의 Save Now 잠금 폴더를 쓴다

- `IdleGcConfig::lock_dir`(와 `LockDirSource`)를 지우고, GC는 프로젝트 창의 저장 잠금 폴더(`ProjectWindowSession::lock_dir`)를
  씁니다. 창이 없으면 제품 기본 폴더입니다. 잠금 폴더를 두 곳에서 정하지 않으므로 정리와 Save Now가 구조적으로 같은 잠금입니다.
- 시험은 창의 Save Now 폴더만 임시 폴더로 바꾸고, 그 폴더의 잠금을 다른 writer가 쥐면 GC가 건너뛰고 Save Now가 실패하며, 풀리면
  Save Now가 저장한 뒤 GC가 정리하는지 확인합니다.

### 8. 창 session은 외부 library 진단을 진단 index에 넣는다

- `WindowLibraries::submit_to`(프로젝트 단위 열기 진단과 문서 하나의 참조 진단)와 `ProjectWindowSession::submit_library_diagnostics`
  를 둡니다. 둘 다 CLI·MCP 수집과 같은 함수(`ProductLibraries::submit_to`·`submit_document`)이고, 사용 프로젝트 component library는
  편집 사전 검사와 같은 것(`own_components`)입니다. 화면 표시는 UI 재설계 때 연결합니다.

### 9. `component-source delete`는 정의와 interface를 함께 지운다

- `stellar component-source delete <파일> <원본 hash>`: 프로젝트 컴포넌트 원본이면 같은 이름의 interface 원본도 같은 저장 journal
  거래로 함께 지웁니다(두 기대 hash 중 하나라도 다르면 아무것도 지우지 않음). 프로젝트 밖 폴더의 원본은 정의 파일만 지웁니다.
  그 컴포넌트를 가리키는 instance는 바꾸지 않습니다(`stellar validate`의 정의 없는 instance 경고).

## Alternatives

- **계산 token을 export에서 빼고 별도 목록으로 둠**: export 형식(`ExportedTokenSet`, dependencies crate)이 바뀌고 diff·검증 경로가
  두 목록을 따로 봐야 합니다. 같은 token 목록에 담으면 기존 비교가 그대로 변경을 봅니다. 탈락.
- **interface를 따로 한 단위로 둠**: 정의 없이 interface만 index에 들어가면 index 원본이 읽히지 않습니다. 동반 규칙을 하나 더 두는
  것보다 정의 단위로 묶는 편이 단순합니다(View 분할 Frame 파일과 같은 규칙). 탈락.
- **추가 문서 목록을 각 문서 단위에 포함**: 다른 문서의 목록 줄까지 한 단위가 덮게 되어 "단위 = 파일 집합" 규칙이 깨집니다. 목록을
  따로 한 단위로 두고 동반으로 잇습니다. 탈락.
- **interface 병합을 semantic snapshot 엔진으로**: 컴포넌트 snapshot 역투영(`semantic_diff::records::component_records`)이 interface를
  지원하지 않습니다(`UnsupportedInterface`). 역투영을 넓히는 일은 semantic-diff 범위라 이번에는 id별 3-way 뒤 원본 reader 검증으로
  했습니다. 같은 id의 서로 다른 변경은 conflict입니다. 탈락(후속 가능).
- **unstage에서도 전환**: 사용자가 빼려고 한 요청이 원본 전체를 더하는 결과가 됩니다. 탈락.
- **GC 설정에 잠금 폴더를 남기고 시험이 같은 값을 두 곳에 넣음**: 두 곳에서 정하는 이중 경로가 남습니다. 탈락.

## Consequences

- 계산 token을 바꾼 library 갱신이 diff·후보 검증에 나타납니다. 계산 token만 바꾼 release는 전에는 "변경 없음"이었습니다.
- interface 변경은 status에서 컴포넌트 단위로 보이고, 추가 root 문서는 문서마다 stage·unstage할 수 있습니다. 추가 문서가 있는
  프로젝트의 변경 ID stage가 동작합니다(전에는 재열기 불일치 또는 추가 문서 삭제).
- 추가 문서 slug는 문서 이름에서 나오고 이름이 같은 문서가 늘면 slug 접미사가 바뀝니다(ADR-0131 codec). 그 경우 문서 폴더 경로가
  바뀌어 단위도 바뀝니다.
- merge driver: interface 병합 결과는 ours 정의 문맥으로 검증하므로, theirs가 정의와 interface를 함께 바꿔(새 Slot host 등) ours 정의로
  읽히지 않으면 conflict로 남습니다. conflict 세션은 interface·추가 문서 conflict를 의미 병합하지 않고 unsupported로 둡니다(세션
  단위 확장은 후속).
- 변환 표시가 있는 동안 unstage는 index를 바꾸지 않습니다. 변경 ID unstage는 이유를 알리고, 옛 배치 HEAD의 generation 묶음 unstage는 후보를 만들지 못해 실패합니다(기존 한계).
- `IdleGcConfig`에서 `lock_dir` 필드가 사라졌습니다(runtime 공개 API). 자동 저장 writer는 여전히 기본 잠금 폴더를 직접 씁니다(창
  lock_dir를 쓰도록 맞추는 일은 autosave 범위 후속).
- 창 진단 index에는 외부 library 진단만 넣습니다. 문서 무결성 진단과 합친 창 index·UI 표시는 UI 재설계 때 연결합니다.

## Compatibility

- 파일 형식: 바뀌지 않습니다. `.gitattributes`에 merge driver 줄 세 개가 늘고(`stellar merge-driver install`), 이미 설치한 저장소는 다시
  설치하면 빠진 줄만 더합니다.
- 공개 Rust API: `stellar_ops::git::{INTERFACES_DIR, GitError::ConvertedSourceNotStaged, PrepareStageError::DocumentsSource,
  GitSession::migrate_cache_for_unstage}`, `stellar_ops::git_merge_sources::{ATTRIBUTE_PATTERNS, is_unit_source_path,
  merge_source_file}`, `stellar_ops::merge_text::is_component_file`, `stellar_ops::component_source::{delete, DeletedComponent}`,
  `stellar_project::library_resolve::read_manifest_file`, `stellar_runtime::library::WindowLibraries::submit_to`,
  `ProjectWindowSession::submit_library_diagnostics`. 제거: `stellar_runtime::app::gc::{IdleGcConfig::lock_dir, LockDirSource}`.
- CLI: `stellar component-source delete <파일> <원본 hash>`(출력 `id`, `deleted`). merge driver가 새 경로를 받습니다.
- C ABI·FFI 헤더·schemas·성능 예산 값·저장 bytes는 바꾸지 않습니다.

## Performance

- 원본 의미 비교·변경 ID stage는 추가 root 문서가 있을 때만 그 문서를 더 해석·인코딩합니다(문서 수에 선형). 없으면 목록 파일 확인
  하나입니다.
- 동반 계산은 목록 파일 하나와 문서 폴더 목록을 더 읽습니다.
- merge driver의 interface 병합은 작업 트리 원본 전체를 한 번 decode합니다(텍스트 원본 병합과 같은 크기).
- 기준 장비 실측은 하지 않았고 예산 값은 바꾸지 않습니다.

## Security

- 추가 문서 목록·폴더 읽기는 정규 파일만, loader 상한까지 읽고 symlink를 따르지 않습니다(fail closed).
- `component-source delete`는 기존 편집 명령과 같은 프로젝트 저장 잠금·폴더 잠금과 기대 hash(저장 journal CAS)로 지웁니다.
- merge driver는 파일을 쓰지 않고 결과 bytes만 돌려줍니다(기존 driver와 같음).

## Migration

- 데이터 migration은 없습니다. merge driver를 새 경로에 쓰려면 `stellar merge-driver install`을 다시 실행합니다.
- `IdleGcConfig { lock_dir, .. }`를 만들던 호출자는 그 필드를 지웁니다(잠금 폴더는 창 session의 것을 씀).

## 개정(2026-12-01, 줄 병합으로 물러서기)

ADR-0153 결정 1이 결정 4의 병합하지 않는 경우를 좁힙니다. interface 파일과 추가 root 문서 목록의 member·목록 병합이 병합하지
못하면(같은 id를 두 쪽이 다르게 바꿈, 선언 순서를 서로 다르게 바꿈, 작업 트리 정의와 함께 읽히지 않음) driver는 줄 단위 3-way
병합이 충돌 없고 두 쪽 변경을 각자 제자리에 담을 때(구조 확인, ADR-0153 개정 1) 그 결과(driver가 없을 때 Git이 쓰는 bytes)를
받습니다. 예를 들어 같은 Property의 이름 줄과 기본값 줄을 두
쪽이 하나씩 바꾸면 둘 다 받습니다. 같은 줄을 두 쪽이 다르게 바꾸면 지금처럼 병합하지 않습니다. 추가 root 문서 폴더 파일은
텍스트 원본 병합(ADR-0153 결정 1)을 그대로 씁니다.
