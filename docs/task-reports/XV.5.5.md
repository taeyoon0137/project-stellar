# 작업 보고서: XV.5.5 missing cache·offline library 부분 열기

- WBS: XV.5.5
- 작업명: missing cache/offline entry는 library resource unavailable diagnostic을 만들고 project 기본 데이터는 읽기 가능
- 상태: 완료 (`[x]`) 후보 — 2026-11-24 library-wire, 아래 "작업 (2026-11-24, library-wire)" 절: 창 session·CLI·MCP 열기 경로가 `open_project_libraries`를 부르고 진단을 진단 index에 싣습니다. 원장 판정은 통합 때 정합니다. 이전 기록: 부분 완료 (`[~]`) — 2026-11-24 library-finish 비판 검토, 아래 "검토 (2026-11-24, library-finish 비판 검토)" 절: `open_project_libraries`는 생겼지만 제품 열기 경로(창 session·CLI·MCP)가 아직 부르지 않아 재판정 finding이 남았습니다. 이전 기록: 완료 (`[x]`) — 2026-11-23 library-finish, 아래 "작업 (2026-11-23, library-finish)" 절. 이전 기록: `[~]` 유지 — 남은 범위·결함 있음(2026-11-23 재판정, 아래 "재판정" 절). 이전 기록: 부분 완료 (`[~]`) — library 부분 로드와 진단은 완료했지만 프로젝트 열기 경로에 연결하지 않았습니다(9A 리뷰 P2).
- 선행: XV.3.3(`[x]`), III.2.4(`[x]`)

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, 로컬 검증). 실제 Git fixture 테스트는 시스템 `git`을 씁니다.

## 변경 파일 목록

- `crates/dependencies/src/library_load.rs`(신규) — `load_locked_libraries`, `LoadedLibraries`,
  `LibraryUnavailableDiagnostic`, `UnavailableReason`, `ResourceUnavailable`, `ResourceResolution`,
  `PartialClosure`, `unresolved_external`.
- `crates/dependencies/src/lib.rs` — 모듈 등록.
- `docs/task-reports/XV.5.5.md`(신규), 계획서(XV.5.5 `[ ]`→`[x]`).

## 구현 요약

- **lock 기준 로드**: lock의 node마다 entry를 순서대로 시도해 `load_cached_snapshot`(XV.5.1)으로 읽습니다.
  `open_entry`만 쓰므로 Git·network를 실행하지 않습니다. 기대 content hash는 lock 값입니다.
- **부분 열기**: 실패한 node는 오류가 아니라 `LibraryUnavailableDiagnostic`(node, 도달 경로, 이유)으로
  남깁니다. 이유는 `MissingCacheEntry`(offline·미 다운로드·정리), `ContentHashMismatch`(손상, 다른 commit
  자동 선택 없음), `CacheFailure`, `ExportUnreadable`, `InvalidExports`입니다. 함수가 실패하는 경우는
  lock 구조(부모 경로) 오류뿐이라 나머지 library와 프로젝트 기본 데이터는 그대로 열립니다.
- **library resource unavailable**: 사용할 수 없는 node를 가리키는 참조는
  `ResourceResolution::Unavailable(ResourceUnavailable)`입니다. 미선언 이름 같은 해석 실패
  (`Unresolved`)와 구분합니다. `unresolved_at`·`unresolved_external`은 원래 StableId·기대 타입·발견
  위치를 보존한 `UnresolvedRef`(III.2.4)를 만듭니다.
- **부분 전이 해석**: `resolve_transitive_partial`은 사용할 수 없는 library를 만나도 멈추지 않고, 해석된
  resource·unavailable 참조·해석 실패를 나눠 돌려줍니다.
- 진단 문자열에는 repository URL을 넣지 않습니다(XV.1.4).

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo fmt -p stellar-dependencies` | 종료 코드 0 |
| `cargo test -p stellar-dependencies` | 84 passed, 0 failed; doctest 1 passed |
| `cargo clippy -p stellar-dependencies --all-targets -- -D warnings` | 경고 0 |
| `cargo fmt -p stellar-dependencies -- --check` | 통과 |

| 검사 | 결과 |
|---|---|
| offline missing fixture(실제 Git, a·b만 cache, a→c의 c 없음): 로드 성공·Git 호출 0, c 진단 1건(경로 `a > c`, URL 원문 없음), b component·token 해석, a card 해석 + c chip·ink 참조 unavailable 2건, `UnresolvedRef` 보존, c 직접 참조는 미선언 오류(`offline_missing_library_opens_partially_with_unavailable_diagnostic`) | 통과 |
| lock content hash 변조 → b `ContentHashMismatch`(export 미호출), export 읽기 실패 → b만 unavailable, a 계속 로드(`corrupted_or_unreadable_entries_become_diagnostics_not_errors`) | 통과 |
| `unresolved_external`이 StableId·기대 타입·위치 보존(`unresolved_external_preserves_reference_identity`) | 통과 |

## 차이(작업 지시와 다른 점)

- "project 기본 데이터 읽기"는 library 로드가 프로젝트 열기를 실패시키지 않는 계약(부분 결과 반환)으로
  검증했습니다. 실제 프로젝트 열기 경로(project·runtime crate)에 이 로드를 연결하는 일은 이 lane 범위 밖입니다.

## 남은 위험 / 한계

- 진단 집계(XXV.2.1 DiagnosticIndex)와 UI 표시는 후속 작업입니다.
- cache entry 손상 판정은 cache index의 content hash 비교입니다. entry 파일 내용 재계산 검사는
  XV.4.4 `verify_lock_against_cache`를 따로 호출해야 합니다.

## 리뷰 수정(9A 리뷰 P1, 2026-11-14)

- 문제: `unresolved_external`·`ResourceUnavailable::unresolved_at`이 외부 참조를 core-types `UnresolvedRef`로
  바꿔 의존성 선언 이름과 LibraryId를 잃었습니다. 모듈 문서는 이 값을 문서에 남겨도 된다고 안내했으므로,
  offline으로 열고 저장하면 cache가 돌아온 뒤 어느 의존성의 참조였는지 알 수 없어 다시 연결할 수 없었습니다.
- 재현: `unresolved_external_keeps_dependency_name_and_library` — 선언 이름 또는 LibraryId만 다른 두 참조의
  미해결 형태가 같아져 실패했습니다(수정 전 `assertion left != right failed`).
- 수정: 참조 전체(선언 이름·LibraryId·종류·StableId)와 위치를 보존하는 `UnresolvedExternalRef`를 추가하고
  `unresolved_external`·`unresolved_at`이 이 타입을 돌려줍니다. core-types 변환은 `diagnostic_ref()`(진단
  집계용 손실 변환)로만 남겼습니다. 모듈 문서와 ADR-0027 결정 7을 함께 고쳤습니다.
- 검증: 위 재현 테스트 통과, canonical 참조 텍스트 + 위치로 다시 만든 값이 같음
  (`unresolved_external_preserves_reference_identity`), offline fixture의 미해결 참조가 선언 이름 `c`·
  library 3·StableId를 보존(`offline_missing_library_opens_partially_with_unavailable_diagnostic`).

## 리뷰 수정(9A 리뷰 P5, 2026-11-14)

- 문제: `load_locked_libraries`는 node별 lock entry 중 cache에서 찾은 첫 entry를 쓰고, 같은 node의 다른
  entry가 content hash·schema version을 다르게 기록해도 확인하지 않았습니다. 변조되었거나 서로 맞지 않는
  entry가 entry 순서에 따라 조용히 무시되었습니다.
- 재현: `inconsistent_entries_for_one_node_make_it_unavailable` — node a에 두 번째 경로(`b > a`) entry를
  추가하고 content hash·schema version·전이 의존성 중 하나만 바꾼 lock에서 수정 전에는 a가 로드되어
  실패했습니다.
- 수정: 같은 node의 entry는 content hash·schema version·전이 의존성이 모두 같아야 합니다. 다르면 어느
  entry도 시도하지 않고 `UnavailableReason::InconsistentLockEntries` 진단(두 경로 포함)으로 남깁니다.
  repository 표기와 선택자는 선언한 부모마다 다를 수 있어 비교하지 않습니다.
- 검증: 위 테스트 통과(세 변조 모두 a unavailable·b 정상, 일치하는 두 번째 경로는 정상 로드).
- 한계: 같은 검사를 lock validator(XV.4.2 `LockDocument::from_node`)에 넣는 일은 이 수정 범위 밖입니다.

## 상태 정정(9A 리뷰 P2, 2026-11-14)

- `[x]` → `[~]`: 작업 행의 "project 기본 데이터는 읽을 수 있게"와 검증 열 "offline missing fixture partial
  open"은 library 집합 수준에서만 검증했습니다. `load_locked_libraries`가 실패 node를 진단으로 남기고 나머지를
  돌려주는 것까지입니다. 실제 프로젝트 열기 경로(project crate의 `stellar.lock.yaml` 읽기)는 이 함수를
  호출하지 않으므로, offline에서 **프로젝트**가 부분적으로 열리고 기본 데이터를 읽는 것은 확인하지 않았습니다.
  또 운영 export 공급자가 없어 snapshot은 테스트 공급자로만 채워집니다(XV.5.1 차이).
- 남은 일: 프로젝트 열기 경로에 이 로드를 연결하고, offline missing fixture로 프로젝트 기본 데이터가 열리고
  누락 library가 진단으로 남는 것을 확인하면 `[x]`로 올립니다.
- unavailable 진단 생성, 미해결 외부 참조 보존(P1), 같은 node entry 불일치 진단(P5)은 이 crate에서
  완료했습니다.

## 재판정 (2026-11-23, ledger-verification)

- 판정: `[~]` 유지 — 남은 범위·결함 있음.
- 근거: library 부분 로드와 unavailable 진단은 있지만 프로젝트 열기 경로가 `load_locked_libraries`를 부르지 않아 `[~]`를 유지합니다.
- 판정 기준: 행 지시·검증 열의 불변식을 구현 코드에서 확인했고, 테스트 통과는 보조 근거로만 썼습니다. 계획서 §1.2 규칙 4(선행이 모두 `[x]`여야 완료)를 적용했습니다. 기준 커밋은 `main` `ce60bb92`입니다.

### 확인한 코드 위치

- `crates/dependencies/src/library_load.rs`: 실패 node를 진단으로 남기고 나머지를 반환. project·runtime·ops에서 부르는 곳이 없습니다.

### 실행한 검증

| 명령 | 결과 |
|---|---|
| `cargo test --workspace`(DEV-MAC, 샌드박스 해제) | 테스트 binary 142개 모두 ok, 4136 passed, 0 failed |
| `cargo test -p stellar-dependencies` | 96 passed |

### 남은 조건과 finding

- 결함 finding(소유 lane 없음 → backlog): 프로젝트 열기 경로에 연결하고 offline missing fixture로 프로젝트 기본 데이터가 열리고 누락 library가 진단으로 남는지 확인합니다.

## 작업 (2026-11-23, library-finish): 프로젝트 library 열기 함수와 offline fixture

### 한 일

- `crates/project/src/library_open.rs`(신규): `open_project_libraries`가 `stellar.lock.yaml`을 loader 상한까지 읽어 제품 lock parser로
  검증하고, 제품 검증기·export 공급자로 `load_locked_libraries`를 부릅니다. 실패하지 않습니다: lock 없음은 의존성 없는 프로젝트,
  lock 문제는 `LibraryOpenProblem`, node 문제는 unavailable 진단입니다(ADR-0119 결정 6).

### 실행한 검증

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-dependencies` | 101 passed, 0 failed; doctest 1 passed |
| `cargo test -p stellar-project --lib library_` | library_entry·library_git 단위 시험 통과, 0 failed |
| `cargo clippy -p stellar-dependencies -p stellar-project -p stellar-assets -p stellar-integration-tests --all-targets -- -D warnings` | 경고 0 |
| `cargo xtask validate-adr --base 0c226a06` | 종료 코드 0 |
| `cargo test -p stellar-integration-tests --test library_partial_open` | 1 passed |

| 검사 | 결과 |
|---|---|
| **offline missing fixture partial open**: 사용 프로젝트가 a·b를 lock, offline cache에 a만 있음, library 저장소를 지운 뒤(Git·network 불가) 열기 → b만 `MissingCacheEntry` 진단(URL 원문 없음), a resource는 해석, b resource는 `ResourceResolution::Unavailable` | 통과 |
| 프로젝트 기본 데이터(텍스트 원본 문서)는 같은 상태에서 제품 원본 reader로 열리고 semantic snapshot이 같음 | 통과 |
| lock 손상 → `LockInvalid`만 남고 문서는 열림, lock 없음 → 빈 library | 통과 |

### 남은 위험

- 창 session·CLI·MCP 열기는 아직 이 함수를 부르지 않습니다. 문서가 외부 참조를 저장하지 않아 그 결과를 쓸 소비자가 없기 때문입니다.
  외부 참조 저장과 함께 그 열기 경로에서 부르게 해야 합니다.

## 검토 (2026-11-24, library-finish 비판 검토)

- 판정: `[~]` — 구현자 보고의 `[x]`를 받지 않습니다.
- 근거: 재판정 finding은 "프로젝트 열기 경로에 연결"이었습니다. `crates/project/src/library_open.rs`의 `open_project_libraries`는
  lock 기준 로드·부분 열기 진단을 제품 검증기·공급자로 하는 진입점이지만, `crates/runtime`(창 session 열기)·`crates/ops`·
  `tools/stellar-cli`·`tools/stellar-mcp` 어디에서도 부르지 않습니다(`grep -rn open_project_libraries crates tools`). 그래서 실제로
  프로젝트를 열 때 누락 library 진단은 만들어지지 않습니다.
- 확인한 것: offline missing fixture(`tests/integration/tests/library_partial_open.rs`)는 이 함수와 제품 원본 reader를 따로 불러
  부분 열기 계약을 확인합니다. 계약 자체는 맞습니다.
- 남은 조건: 창 session(`stellar-runtime`)과 CLI·MCP 열기 경로가 문서를 연 뒤 `open_project_libraries`를 부르고, 그 진단을 열기 결과
  (진단 index, XXV.2.1)에 싣습니다. 소유 경로(runtime·ops·tools)는 이 lane 밖입니다.

## 작업 (2026-11-24, library-wire): 창 session·CLI·MCP 열기 경로 연결과 진단 index

- 결정: [ADR-0127](../adr/ADR-0127-library-product-paths-token-companion.md) 결정 1·2·6.
- 제품 cache·keyer: `crates/ops/src/library.rs`의 `LibraryCache::os_default`가 OS 사용자 데이터 `xyz.taeyoon.stellar/library-cache`를
  제품 keyer(`ProductKeyer`: cache root 비밀 key 파일의 HMAC-SHA256, 소유자 전용 `0600`)로 엽니다. 읽기 열기는 파일을 만들지 않습니다.
- 열기: `open_libraries`·`open_libraries_default`는 lock을 먼저 읽고(없으면 cache를 건드리지 않음) `open_project_libraries`를
  부릅니다. 실패하지 않습니다. `ProductLibraries::contribution`이 사용할 수 없는 library node(`sources::libraries`)와 lock·cache 문제를
  진단 index 기여 하나(origin `libraries`, `MissingLibrary`)로 바꿉니다.
- CLI `stellar diagnose`·MCP `document.diagnostics`: 둘이 같이 쓰는 `stellar_ops::integrity::diagnose_snapshot`이 문서 진단 뒤
  `open_libraries_default(snapshot.root()).submit_to(engine)`을 부릅니다(`crates/ops/src/lib.rs` 한 줄).
- 창 session: `ProjectWindowSession::load`가 문서를 연 뒤 `reload_libraries`로 `stellar_runtime::library::WindowLibraries`를 만들고
  `libraries()`로 냅니다(`crates/runtime/src/library.rs`, `window_session.rs` 필드·열기 한 줄·접근자). `WindowLibraries::diagnostics`는
  CLI·MCP와 같은 기여입니다.
- crate graph: `stellar-ops` 허용 의존에 `stellar-dependencies`를 더했습니다(`tools/xtask/src/crate_graph.rs`,
  `docs/architecture/crate-dependency-graph.md`).

### 변경 파일

- `crates/ops/src/library.rs`(신규), `crates/ops/src/lib.rs`, `crates/ops/Cargo.toml`, `Cargo.lock`
- `crates/runtime/src/library.rs`(신규), `crates/runtime/src/lib.rs`, `crates/runtime/src/window_session.rs`
- `tools/xtask/src/crate_graph.rs`, `docs/architecture/crate-dependency-graph.md`
- `tests/integration/tests/library_common/product.rs`(신규), `tests/integration/tests/library_common/mod.rs`,
  `tests/integration/tests/library_product_open.rs`(신규)

### 검증

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-ops --lib library::` | 0 — 5 passed(HMAC RFC 4231 벡터 2개, key 생성·재사용·`0600`·손상 거부, 읽기 열기가 파일을 만들지 않음, lock 없음 = 진단 0, 손상 lock = `library-lock/invalid` 오류 1건) |
| `cargo test -p stellar-integration-tests --test library_product_open` | 0 — 1 passed |
| `cargo xtask validate-crate-graph` | 0 |

| 검사 | 결과 |
|---|---|
| offline 기기(lock: ds·chips, 제품 기본 cache: ds만): `diagnose_snapshot` 문서 1개 검사·읽기 실패 0, `MissingLibrary` 1건(`library-unavailable/missing-cache-entry`, 경고, 프로젝트 단위, origin `libraries`, subject에 chips id, URL 원문 없음), index 집계 1 | 통과 |
| 창 session 열기: 문서 열림, ds snapshot 1개, chips `MissingCacheEntry` 1건, `diagnostics()`가 CLI·MCP 진단과 같음 | 통과 |
| lock 손상: 두 경로 모두 문서는 열리고 library 0개, 진단은 `library-lock/invalid` 하나 | 통과 |

### 남은 위험 / 한계

- 앱 진단 index·UI 표시 연결은 UI 재설계 때 합니다. 열린 창은 lock·cache 변경을 자동으로 다시 로드하지 않습니다(`reload_libraries`).
- 문서가 외부 참조를 저장하지 않아(XV.5.2 차이) 사용할 수 없는 library의 resource를 가리키는 문서 참조 진단(`sources::library_refs`)은
  만들지 않습니다. 프로젝트 단위 node 진단만 있습니다.
- 제품 materialize 명령(lock 쓰기·cache 받기)은 아직 없습니다. 시험은 제품 keyer로 entry store를 직접 materialize합니다.

## 작업 (2026-11-24, library-materialize): 문서 참조 단위 library 진단

- 결정: [ADR-0137](../adr/ADR-0137-library-stored-refs-and-materialize-commands.md) 결정 2. "남은 위험"의 문서 참조 진단과 자동
  재로드(결정 6, XV.7.4 보고서)를 처리했습니다.
- `stellar_project::library_refs::document_ref_issues`가 문서 instance마다 출처(저장된 참조 우선)와 해석(`LoadedLibraries::resolve`)을
  보고, 해석된 instance의 override는 후보 검증과 같은 `check_candidate_usages`로 현재 snapshot에 대어 봅니다. 사용할 수 없는 library의
  참조는 integrity 생산자 `sources::library_refs`(code `library-resource-unavailable`)가 바꾸고, 나머지(`library-ref/not-locked`·
  `unresolved`·`undeclared`·`ambiguous`·`orphan-override`)는 `stellar_ops::library::document_ref_contribution`이 같은 origin
  `library-refs`·footprint 규칙으로 더합니다.
- 호출자: `diagnose_snapshot`(CLI `stellar diagnose`·MCP `document.diagnostics`, `stellar_ops::library::submit_snapshot`)과 창 session
  (`WindowLibraries::document_diagnostics`).

### 변경 파일

- `crates/project/src/library_refs.rs`(`DocumentRefIssue`·`document_ref_issues`), `crates/ops/src/library.rs`(`document_contribution`·
  `submit_document`·`document_ref_contribution`·`submit_snapshot`·`loaded`), `crates/ops/src/lib.rs`(`diagnose_snapshot`이
  `submit_snapshot`을 부름)

### 검증

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-ops --lib library_materialize::tests::stored_refs_decide_external_components_and_document_diagnostics` | 0 — 1 passed(제품 명령 커밋 이후) |
| `cargo test -p stellar-cli --test library` | 0 — 1 passed(CLI 커밋 이후, `stellar diagnose` 출력) |

| 검사 | 결과 |
|---|---|
| **offline missing fixture partial open**: 빈 cache 기기에서 저장된 Card 참조는 `library-resource-unavailable`(instance가 source), 저장되지 않은 Badge는 snapshot이 없어 library 진단 아님, 문서는 그대로 열림 | 통과 |
| lock 없음 = `library-ref/not-locked`, 저장 참조가 library에 없는 component = `library-ref/unresolved`, 저장되지 않은 참조 = `library-ref/undeclared` | 통과 |
| CLI `stellar diagnose`: add 직후 `library-ref/undeclared`, import 뒤 0, update(Card 삭제) 승인 뒤 `library-ref/unresolved` | 통과 |

### 남은 위험 / 한계

- 앱 진단 index·UI 표시 연결은 UI 재설계 때 합니다.
- 외부 token 참조는 문서에 저장 위치가 없어 문서 참조 진단에 들어가지 않습니다.

## 작업 (2026-11-24, followups-git-library): 창 session 진단 index 연결

- 결정: [ADR-0145](../adr/ADR-0145-git-library-followups-interfaces-documents-units.md) 결정 8.
- `WindowLibraries::submit_to`와 `ProjectWindowSession::submit_library_diagnostics`가 열기 진단(origin `libraries`)과 작업 문서의 외부 component 참조 진단(origin `library-refs`)을 CLI·MCP와 같은 함수로 `IntegrityEngine`에 넣습니다. 사용 프로젝트 component library는 편집 사전 검사와 같은 것(`own_components`)입니다.
- 변경 파일: `crates/runtime/src/library.rs`, `crates/runtime/src/library_tests.rs`, `crates/runtime/src/window_session.rs`(`own_components`로 사전 검사와 공유).

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-runtime --lib library::tests` | 2 passed: 받지 않은 기기에서 프로젝트 단위·문서 단위(`library-resource-unavailable`) 진단이 index에 함께 들어가고, 같은 library 상태로 ops 함수가 만든 index와 같음, 다시 넣으면 index 불변 |

- 남은 위험: 창 index에는 외부 library 진단만 넣습니다. 문서 무결성 진단과 합친 창 index와 화면 표시는 UI 재설계 때 연결합니다.
