# 작업 보고서: V.10.4 전체 영속 의미의 텍스트화와 다중 파일 배치

## WBS

- WBS: V.10.4
- 작업명: 모든 node·modifier·component·token·resource를 텍스트화하고 문서·페이지·View·큰 Frame 파일 참조와 이름/StableId 규칙 완성
- 상태: 완료 (`[x]`, 이 행의 구현 기준) — 2026-11-24 `legacy-convert` lane이 남은 범위(컴포넌트 Property·Slot·상태 머신, 리터럴이 아닌 token, 공개 포맷 동결 전 검증)를 끝냈습니다(아래 "후속: 컴포넌트 interface·계산 token·추가 root 문서"). 원장 판정은 통합 때 정합니다. 이전 기록: 부분 완료 (`[~]`) — 2026-11-23 plan-revision 계획서 판정: 남은 범위가 있음(아래 본문). 2026-11-24 `text-source-everywhere` lane이 headless MCP 읽기 비교(원본 값과 MCP 값)를 더했습니다(아래 후속). 컴포넌트 Property·Slot·상태 머신과 표현식 token 쓰기 거부, 공개 포맷 동결 전 검증이 남습니다. 보고 당시 기록: 부분 완료 (`[~]`) — 텍스트화·배치·거부 규칙·Git 병합·CLI 검증은 통과했습니다.
- 구현 커밋: `58709614`(v4 node·modifier 문법), `df80100f`(catalog), `ae935137`(다중 파일 원본·generation 변환), `07f81702`(전환 준비 corpus). 결정: [ADR-0077](../adr/ADR-0077-text-source-full-semantics-and-migration-registry.md). 명세: [`text-source-v4.md`](../spec/text-source-v4.md).

## 필수 실행 환경

- `DEV-MAC`.

## 변경 파일

- `crates/project/src/document_io/source_v4/{project,slug,token}.rs`(신규), `component_source.rs`(모든 node 종류의 정의 tree, `from_entry`).
- `crates/ops/src/text_source.rs`: `export_project`, `check_project`. `tools/stellar-cli/src/text_source.rs`: `text-source export-project|check-project`.
- 테스트: `crates/project/tests/{text_project,text_switch_corpus}.rs`(신규), `tools/stellar-cli/tests/text_project.rs`(신규).

## 구현 요약

- 배치: `design/document.stellar.yaml`, `pages/<page>/<view>.stellar.yaml`, 큰 Frame `pages/<page>/<view>/<frame>.stellar.yaml`(`$ref`), `components/`, `tokens/`, `assets/catalog.stellar.yaml`. 이름은 ASCII slug(겹치면 StableId 접미사), 정체성은 파일 안의 StableId입니다.
- 분할: 직계 자식 2,000개 초과 Frame은 항상, 파일 1 MiB 초과면 하위 tree가 가장 큰 Frame(64 KiB 이상)부터 나눕니다.
- 읽기: 참조하지 않은 파일·두 번 참조·모르는 경로·symlink·부모가 다른 파일에 있는 node를 거부합니다.
- 손실 저장 없음: 다시 읽은 의미(정렬한 문서 레코드·library bytes·token·image record)가 같을 때만 씁니다. generation 변환은 chunk pointer 전체를 소비해야 합니다.
- 거부: 컴포넌트 Property·Slot·상태 머신, 리터럴이 아닌 token 표현식, 리터럴로 쓰지 않는 값 타입, root 문서 둘 이상, 알 수 없는 chunk.
- token: `stellar-bindings`에 crate 정책상 의존할 수 없어 core 값 기반 `TokenSetSource`로 파일 의미를 정의했습니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-project --test text_project` | 8 passed: random 120개·golden 12개·rich 3개 문서(+컴포넌트·token·이미지·Text style 표) 전체 왕복과 semantic snapshot 동일, 같은 bytes 재생성, 2,000 자식·1 MiB 분할, 분할 불가 1 MiB 초과 거부, 미참조·중복·모르는 파일·field·버전 거부, 미지원 의미 쓰기 거부, 디스크 쓰기·symlink 거부, 시스템 git merge(같은 Frame의 width와 background) 충돌 없음 |
| `cargo test -p stellar-project --test text_switch_corpus` | 2 passed: 저장 generation 72개와 커밋된 창 session fixture를 텍스트로 옮겼다가 다시 읽어 semantic snapshot 동일 |
| `cargo test -p stellar-cli --test text_project` | 2 passed: export-project→check-project 같은 hash, 재export 같은 bytes, 기존 폴더·프로젝트 안 출력 거부, 원본 프로젝트 digest 불변, `stellar query` 값 = 텍스트 값 |
| `cargo test --workspace --locked --no-fail-fast` | 4,168 passed, 1 failed(`stellar-local-ipc` 타이밍 테스트, 단독 통과, 변경과 무관) |

## 차이

- headless MCP 읽기 비교: MCP headless는 신뢰 등록된 프로젝트의 ops snapshot을 읽습니다(`crates/mcp-core`). 텍스트 원본과 MCP 값을 비교하는 통합 테스트는 만들지 않았습니다(MCP 테스트 crate가 CLI·ops를 직접 쓰지 않고 신뢰 저장소 준비가 필요). CLI `query`와의 비교로 대신했습니다.
- 컴포넌트 Property·Slot·상태 머신과 표현식 token은 표현식 텍스트 문법이 정해진 뒤 씁니다. 지금은 거부합니다.
- 여러 파일 저장의 원자성(journal)은 V.10.5입니다. `write_new`는 새 폴더에만 파일별 원자 쓰기를 합니다.

## 테스트

- 이 행의 테스트는 모두 통과했습니다. workspace 전체에서는 변경과 무관한 `stellar-local-ipc` 타이밍 테스트 1건이 병렬 실행에서 실패했습니다(단독 통과). 남은 경고 수: clippy `-D warnings` 0.

## 성능

- 측정하지 않았습니다. 열기·저장 예산 판정은 기본 저장 전환(V.10.7)에서 실측합니다.

## 남은 위험

- registry 이름이 공개 포맷 동결 전에 바뀌면 v4 파일 키도 바뀝니다. 그 사이의 v4 파일은 다시 export합니다.
- registry 순서에서 이웃한 줄을 두 브랜치가 바꾸면 Git 텍스트 충돌입니다(merge driver XXIV.2.1 이후 해결).
- 큰 문서의 export·check 성능은 측정하지 않았습니다(V.10.7에서 실측).

## 후속: headless MCP 읽기 비교 (2026-11-24, ADR-0113)

- MCP headless가 텍스트 원본 프로젝트를 원본 기준으로 읽습니다. `crates/mcp-core/src/headless/operations.rs`의 `reads_follow_a_source_only_edit_and_source_span_points_into_the_view_file`이 원본만 바꾼 값을 MCP 문서 page가 그대로 돌려주는지 확인합니다(`cargo test -p stellar-mcp-core --locked --lib headless::operations::tests`: 0, 1 passed).
- 남은 범위: 컴포넌트 Property·Slot·상태 머신, 리터럴이 아닌 token 표현식 쓰기(표현식 텍스트 문법 결정 뒤), 공개 포맷 동결 전 검증.

## 후속: 컴포넌트 interface·계산 token·추가 root 문서 (2026-11-24, ADR-0131)

- 결정: [ADR-0131](../adr/ADR-0131-legacy-chunk-projects-to-text-source.md) 결정 1·2·3·5.
- 변경 파일: `crates/project/src/document_io/source_v4/{interface,documents,freeze_tests}.rs`(신규), `source_v4/{project,token,context,mod}.rs`, `source_v4/golden/{interface,tokens,documents}-v4.stellar.yaml`(신규), `crates/project/src/document_io/session.rs`(`decode_source`·`decode_extra_documents`·`plan_changes`·`convert_saved`).
- 컴포넌트 Property·Slot·상태 머신: 정의 파일 옆 `design/interfaces/<이름>-<hash12>.stellar.yaml`에 씁니다. 식은 Context 원본과 같은 "리터럴 또는 canonical AST hex" 문법입니다. 읽은 library는 `ComponentLibrary::decode` 검증을 그대로 통과해야 합니다.
- 리터럴이 아닌 token: `TokenSetSource::computed`(선언 값 타입·기본 식 AST). 같은 `tokens` 목록에 `value_type`·`ast`로 씁니다. 리터럴 하나인 식은 리터럴 token으로만 씁니다.
- root 문서 둘 이상: `design/documents.stellar.yaml`과 `design/documents/<slug>/`(첫 문서와 같은 codec). 첫 문서만 다루는 저장은 추가 문서 파일을 지우지 않습니다. generation 변환 `from_saved_documents`가 root 문서 전부·library·이미지 chunk를 소비합니다.
- 공개 포맷 동결 전 검증: 모든 파일 종류를 담은 프로젝트의 새 형식 golden bytes, 같은 bytes 재생성·재쓰기, 한 줄 삭제 전수 검사(거부·의미 변경, 또는 기본값으로 읽는 줄이면 다시 쓴 결과가 원래 bytes).

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-project --lib source_v4` | 통과(freeze_tests 4, token 2 포함) |
| `cargo test -p stellar-project --lib cache_tests` | 5 passed: 두 root 문서와 interface를 가진 옛 배치의 변환·재열기·원본에서 다시 만들기·Git 한 commit 전환 |
| `cargo test -p stellar-project -p stellar-storage --no-fail-fast` | 826 passed, 0 failed |

- 남은 범위·위험: semantic Git 원본 단위 분류와 merge driver pattern은 `interfaces/`·`documents/`를 아직 모릅니다(문서 전체 묶음으로 stage, Git 줄 병합). 식 텍스트 문법은 canonical AST hex라 사람이 읽기 어렵습니다(expressions crate가 텍스트 문법을 정하면 schema를 올려 바꿈). 명세 `docs/spec/text-source-v4.md`는 이 lane 소유 밖이라 새 형식을 더하지 않았습니다(ADR-0131에 형식을 적음).

## 후속: interface·추가 root 문서의 Git 단위·merge driver·삭제 (2026-11-24, ADR-0145)

- 결정: [ADR-0145](../adr/ADR-0145-git-library-followups-interfaces-documents-units.md) 결정 2·4·9. lane `followups-git-library`. 위 절 "남은 범위·위험"의 semantic Git 원본 단위·merge driver pattern 항목을 처리했습니다.
- 원본 단위: `design/interfaces/<이름>.stellar.yaml`은 같은 이름의 컴포넌트 단위에, `design/documents/<slug>/` 아래 파일은 그 문서의 `document.stellar.yaml` 단위에 속하고 목록 파일은 따로 한 단위입니다. 목록과 폴더가 어긋나는 선택은 필수 동반 단위입니다.
- 변경 ID stage가 index 원본을 다시 쓸 때 추가 문서 파일을 지우던 결함을 고치고, 추가 문서 안 변경은 그 문서 폴더로 다시 씁니다. 원본 의미 비교(`snapshot::source_semantic`)가 추가 문서도 담습니다.
- merge driver: 세 경로를 `.gitattributes` 대상에 더했습니다. 문서 폴더 파일은 그 폴더만으로 텍스트 원본 병합, 목록은 문서 경로 3-way, interface는 member id별 3-way 뒤 원본 reader 검증·canonical 재인코딩입니다. 첫 문서 병합과 conflict 세션은 두 경로를 결과 밖으로 봅니다.
- `stellar component-source delete <파일> <원본 hash>`: 정의와 같은 이름의 interface를 한 journal 거래로 지웁니다.
- 변경 파일: `crates/ops/src/git.rs`, `crates/ops/src/git/companion.rs`, `crates/ops/src/git_source_unit_tests.rs`(신규), `crates/ops/src/git_merge_sources.rs`·`git_merge_sources_tests.rs`(신규), `crates/ops/src/snapshot.rs`, `crates/ops/src/merge_text.rs`, `crates/ops/src/candidate/{install,session}.rs`, `crates/ops/src/lib.rs`, `crates/ops/src/component_source.rs`, `crates/ops/src/library_fixture.rs`, `tools/stellar-cli/src/{merge_driver,component_source,cli}.rs`, `tools/stellar-cli/tests/fixtures/help.txt`.

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-ops --lib git::source_unit_tests` | 4 passed: 경로 분류, interface가 컴포넌트 단위로 stage, 새 문서 폴더만 고르면 목록 동반 요구(index 불변)·승인 뒤 둘 다, 기존 문서 폴더만 바꾸면 목록 요구 없음, 추가 문서 unstage 동반, 첫 문서 변경 stage가 추가 문서를 남김, 추가 문서 안 변경 stage가 그 폴더만 바꿈 |
| `cargo test -p stellar-ops --lib git::companion` | 5 passed(목록·폴더 짝: 추가·삭제·마지막 문서·이미 어긋난 짝) |
| `cargo test -p stellar-ops --lib git_merge_sources` | 4 passed: pattern, 목록 추가·삭제 합침·서로 다른 순서 거부, 문서 폴더 파일의 서로 다른 node 변경 병합, 첫 문서 병합이 추가 문서를 다른 파일로 보지 않음, interface member 병합·같은 Property 충돌·검증 실패·전부 삭제 |
| `cargo test -p stellar-cli --lib component_source` | 1 passed: 정의와 interface를 함께 지움, 다른 hash는 아무것도 지우지 않음, 남은 원본이 읽힘 |
| `cargo test -p stellar-cli --test merge_driver --test text_source_git` | 7 passed, 3 passed |
| `cargo test -p stellar-ops --lib` | 208 passed, 0 failed, 2 ignored |

- 남은 위험: interface 병합 결과는 ours 정의 문맥으로 검증하므로 theirs가 정의와 interface를 함께 바꿔 ours 정의로 읽히지 않으면 conflict로 남습니다. conflict 세션은 interface·추가 문서 conflict를 의미 병합하지 않고 unsupported로 둡니다. 같은 이름의 추가 문서가 늘면 slug 접미사가 바뀌어 문서 단위 경로가 바뀝니다(codec 규칙). 창 session의 문서 밖 파일 판정(`session::is_library_path`)은 아직 `interfaces/`를 컴포넌트 쪽으로 보지 않습니다(project crate, 이 lane 소유 밖). merge driver의 새 경로를 실제 Git merge로 끝까지 도는 CLI 통합 시험은 없습니다(함수 단위 시험만).
