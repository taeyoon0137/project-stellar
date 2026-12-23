# ADR-0166: Binding 편집 command, 식 문장 입출력, canonical 식 확인, Target Profile 쓰기 명령

## Status

Proposed (2026-12-01). ADR-0162 결정 7이 후속으로 남긴 "binding 편집 command·CLI·MCP 입력"을 정합니다. ADR-0161 Consequences의
"CLI·MCP Context 편집 입력과 조회 출력은 그대로 `ast <hex>`", "command canonical bytes를 그대로 넣는 입력(`canonical` 필드)은
확인하지 않습니다"는 이 ADR의 결정 2·3으로 바뀝니다. ADR-0159 결정 4의 "Target Profile 절 편집 API를 부르는 곳이 없음"은 결정
4로 닫습니다. 세 ADR은 다른 작업 묶음이 고치는 중이라 본문을 고치지 않고 이 ADR이 가리킵니다. ADR-0085 결정 2의 canonical
입력 종류에서 외부 변경 반영을 빼는 결정(결정 3)은 ADR-0085에 개정 절을 더했습니다. 보호 경로 `schemas/`
(`command-transaction.schema.json`)를 바꿉니다.

## Context

- 문서 node 속성 Binding(ADR-0162)은 텍스트 원본·chunk·의미 diff·merge·외부 반영까지 연결되었지만, binding을 바꾸는 경로는
  외부 원본 반영(`apply-external-snapshot` tag 11)과 의미 병합뿐이었습니다. 앱·CLI·MCP에서 binding을 만들고 바꾸고 지우는
  command가 없었습니다(`crates/commands`에 binding command 없음, `stellar_ops::apply::FIELD_KINDS`에 binding 종류 없음).
- binding 검증 규칙(구조 → target → cycle → type)은 bindings crate의 `BindingCommand`(VIII.6.6, `binding_commands.rs`)에
  있습니다. crate graph상 commands는 bindings에 의존하지 않고(`tools/xtask/src/crate_graph.rs`의 `stellar-commands`:
  document·core-types), 이 묶음은 새 crate 의존을 더하지 않습니다.
- token은 프로젝트 단위 원본(`design/tokens/`)이라 문서 모델(`DocumentModel`)에 없습니다. 문서 command의 `validate(model)`만으로는
  token 참조의 타입을 알 수 없습니다.
- CLI·MCP Context 편집 입력(`stellar_ops::mcp_command_input`)과 조회 출력(`stellar_ops::context`, `stellar context`·MCP
  `document.context`)은 리터럴·key 읽기가 아닌 식을 `ast <canonical AST hex>`로 받고 썼습니다. 텍스트 원본은 ADR-0161로 식
  문장을 쓰므로 원본과 CLI 표기가 달랐습니다.
- `ast <hex>` 입력은 식 문장으로 쓸 수 있는지(AST 깊이 64단계) 확인했지만, `kind` + `canonical`로 넣는 command는 확인하지
  않았습니다. 시험으로 65단계 부호 반전 AST를 담은 `edit-context` canonical 입력이 입력 단계를 지나는 것을 확인했습니다
  (`canonical_input_must_be_writable_as_a_formula`, 고치기 전 실패). 받으면 다음 저장 전체가 `Unsupported`로 실패합니다.
- `stellar.yaml` Target Profile 절의 편집 API(`ProjectTargetProfiles::replace_profile`·`set_default`·`write_into_root`)는
  있었지만 부르는 명령이 없어 사용자가 파일을 손으로 고쳐야 했습니다. 옛 형식 항목은 값을 지어낼 수 없어 자동 변환하지
  않습니다(ADR-0159 결정 4).

## Decision

### 1. 문서 command `edit-binding`(`0x00C0`, codec version 11)

- `stellar_commands::binding_edit::EditBinding { edit: BindingEdit }`. 연산은 만들기(tag 1, record 전체), 바꾸기(tag 2,
  binding id·선언 타입·식, target·owner 유지), 지우기(tag 3, binding id), 되돌리기(tag 4, record 전체)입니다. 만들기의 역은
  지우기, 바꾸기·지우기의 역은 바꾸기·지우기 전 record의 되돌리기입니다. payload는 기존 canonical 배치(binding record bytes,
  `type_spec_bytes`, canonical AST bytes)를 그대로 씁니다.
- 만들기·바꾸기는 `BindingCommand`와 같은 규칙을 같은 순서로 문서 모델 위에서 검사합니다(commands crate 안에 다시 씀).
  1. **구조**: id는 NIL이 아니고 문서의 다른 영속 id(View 변수·Variant 포함)·binding id와 겹치지 않음(지운 node에 가려진
     binding 포함, 아래),
     target root는 살아 있는 node, node owner는 target root 자신(ADR-0162 결정 1), 같은 target 속성에 binding 하나.
     컴포넌트 owner binding은 ADR-0162 결정 7의 컴포넌트 정의 경로 몫이라 이 command가 만들지 않습니다(`binding-owner`).
  2. **target**: 묶음 key는 `bundle-key-reference`(ADR-0075 결정 1)로 거부하고, target은 node 속성 하나(key 하나, 끝
     index·문자열 key 없음)여야 하며 그 node 종류의 속성 포트(`prototype::socket::property_port`)가 선언 타입을 받아야
     합니다(`binding-target`, 포트 진단 코드, `binding-target-type`). `BindingCommand`는 호출자가 넘긴 target 검사(문서
     쪽은 묶음 key)만 보고, 프로토타입 편집의 `OwnerTargets`는 속성 하나와 포트가 있는지만 봅니다. 포트가 선언 타입을
     받는지(`binding-target-type`)는 이 command가 더 보는 규칙입니다.
  3. **cycle**: 새 식이 binding 참조 graph에 cycle을 만들면 거부합니다(자기 참조 포함, `binding-cycle`, 경로
     `[target, …, target]`). 간선은 "속성 → 그 속성 binding 식이 읽는 속성"이고 BFS 순서는 bindings graph view
     (`first_cycle_path`)와 같습니다. 문서 모델에는 token 정의가 없으므로 token 정의를 거쳐 속성으로 돌아오는 cycle은 보지
     않습니다(아래 Consequences).
  4. **type**: `type_check` 결과가 선언 타입에 대입 가능해야 합니다(`assignable`, `binding-type`). 참조 타입은 binding이 있는
     속성은 그 binding의 선언 타입, binding 없는 속성은 포트 타입(하나일 때), Context는 key 선언 타입, 환경 입력은 registry
     타입입니다. Component Property는 문서 node binding이 읽을 수 없어 모르는 참조입니다.
- 두 구현이 같은 판정을 내는지는 두 crate에 모두 의존하는 integrity의 시험(`crates/integrity/tests/binding_rule_parity.rs`)이
  비교합니다. 같은 문서·binding·token에서 `EditBinding::check`(`TokenScope::Complete`)와 `BindingCommand::validate`가 받음,
  구조 거부, 묶음 key 거부, cycle(경로까지), type 거부에서 같아야 합니다. `BindingCommand`는 binding 없는 속성·Context의
  타입을 호출자 제공자로 받으므로 시험이 위 4의 문서 쪽 규칙을 넘깁니다. `EditBinding`만 보는 target 규칙으로 거부한 사례는
  비교에서 뺍니다. 고정 seed의 무작위 사례 2,880개 가운데 `EditBinding`만 보는 규칙으로 거부한 373개를 빼고 2,507개를
  비교합니다(cycle 250개, 경로 간선 6개까지). `assignable` 인자 순서, cycle BFS의 시작 순서나 간선 순서를 바꾸면 이 시험이 실패하는 것을 확인했습니다.
- **token 타입**: `EditBinding::check(model, TokenScope)`가 아는 token 타입을 받습니다. command 자신의 검증
  (`Command::validate`)은 `TokenScope::Unknown`이라 token 참조 자리(`UnknownReference(Token)`)의 타입만 미루고 나머지 오류는
  모두 거부합니다. `stellar_ops::apply`를 거치는 경로(CLI `stellar apply`, headless MCP `document.propose_commands` dry-run,
  plugin host)는 결과를 쓰기 전에(dry-run 포함) 원본 token set의 타입으로 같은 `check`를 다시 부릅니다
  (`mcp_command_input::check_binding_tokens`).
  token 타입은 원본에서 문서를 읽었으면(FromText) 그때 해석한 token set에서, cache에서 읽었으면(원본과 cache가 짝인 평소
  상태) 열 때 읽은 원본 파일 가운데 `design/tokens/` 파일만 해석해서 얻습니다. 처음 구현은 FromText에서만 token 타입을 얻어,
  저장 직후처럼 원본과 cache가 짝인 프로젝트에서는 boolean token을 length 속성에 묶는 binding을 받았습니다(CLI 시험
  `bindings_are_written_to_the_text_source_and_checked_against_its_tokens`, 고치기 전 실패). 외부 library 의존성이 없고 모든
  token set 파일을 해석했으면 `Complete`(모르는 token 거부, `BindingCommand`와 같음), 아니면 `Partial`(아는 token만 검사)입니다.
  검사 대상은 거래를 적용한 결과 문서입니다. token을 읽는 만들기·바꾸기 command마다 그 binding이 결과 문서에 같은 선언 타입·식으로
  남아 있으면 결과 문서에서 `check`를 부르고, 거부 위치는 처음 걸린 command입니다. 뒤 command가 지우거나 다른 식으로 바꾼
  binding은 저장되지 않으므로 보지 않습니다(`apply_checks_binding_tokens_against_the_project_token_sets`). 처음 구현은 앞
  command까지 적용한 문서 사본에서 검사했는데, 사본을 만드는 모델 적재가 binding 수의 제곱이라(아래 Performance) 바꿨습니다.
  앱 세션(attached MCP `document.propose_commands`·`document.apply_commands`를 포함)은 `stellar_ops::apply`를 거치지 않으므로
  이 재검사가 없습니다(아래 Consequences).
- **되돌리기**는 문서 모델의 구조 규칙(살아 있는 target node, node owner는 target 자신, target 유일)만 봅니다. 저장된
  binding은 원본에서 읽을 때 type 검사를 거치지 않으므로(ADR-0162 결정 1) 의미 검사를 다시 하면 undo가 실패할 수 있기
  때문입니다. 원본에서 읽은 컴포넌트 owner binding도 그대로 돌려놓습니다
  (`undo_restores_a_stored_binding_that_no_longer_type_checks`, `undo_restores_a_component_owned_binding_read_from_the_source`).
- 변경 집합은 target 속성 경로와 배치·도형·그리기 무효화(Context 편집과 같음)입니다. scene이 binding 변경을 의존 node
  무효화로 잇는 일과 최종 값 계산은 다른 묶음(final-values)의 몫입니다.
- **가려진 binding의 id**: node를 지우면 그 node의 binding은 모델에 가려져 남고, 지우기의 undo가 node와 함께 다시 보이게
  합니다(ADR-0162 결정 1). 그 id로 새 binding을 만들면(만들기, 없는 id의 되돌리기) `DuplicateId`로 거부합니다. 처음 구현은
  문서 validator처럼 빈 id로 보고 덮었는데, 그러면 (가) 만들기의 역(지우기)이 그 id를 아예 지워 node 지우기를 undo해도 원래
  binding이 돌아오지 않고, (나) 덮은 뒤 같은 거래가 실패하면 가려진 record를 target node 없이 `set_binding`으로 되돌릴 수 없어
  `RollbackFailed`로 끝나며 새 binding이 문서에 남았습니다(`a_hidden_binding_id_stays_taken_so_undo_brings_the_binding_back`,
  `a_failed_transaction_with_a_hidden_binding_id_changes_nothing`, 고치기 전 실패). 가려진 record를 보려고 읽기 전용
  `DocumentModel::stored_binding`을 더했습니다. 가려진 binding은 영속 레코드에 없으므로 저장 뒤 다시 열면 그 id는 다시 비고,
  이 제한은 한 세션 안에서만 생깁니다.
- **View 변수·Variant id**: 문서 validator(`check_bindings`)와 ADR-0162 결정 1은 binding id가 View 변수·Variant id와도 겹치지
  않아야 한다고 정합니다. 처음 구현의 id 검사(`contains_persistent_id`)는 그 id를 담지 않아, 그런 id로 만든 binding이 검증을
  지나고 저장(문서 검증)에서 실패했습니다. headless `document.propose_commands` dry-run은 받는다고 답하고 `stellar apply` 쓰기는
  실패했으며, 앱 세션에서는 undo할 때까지 그 문서 저장이 실패합니다. 가이드 command(`EditViewVariants`)와 같은 판정
  (`has_view_variant_item`)을 더했습니다(`a_view_variable_or_variant_id_is_taken`, 고치기 전 실패).
- **검사 비용**: 문서 모델에는 binding의 target 색인이 없어 target으로 찾으려면 살아 있는 binding을 훑어야 합니다. 검사는
  구조 검사의 target 중복 확인에서 한 번 훑고, 식이 속성을 읽을 때만 cycle BFS 한 단계마다 그 단계 target을 모아 한 번 더
  훑습니다(type 검사는 BFS가 찾아 둔 결과를 씀). BFS를 4번(`LEVEL_SCANS`) 넘게 훑어야 하는 깊은 사슬은 그때 전체 색인을 한 번
  만듭니다. 한 단계씩 처리하는 BFS는 FIFO queue BFS와 방문·부모 순서가 같아 판정과 보고 경로가 바뀌지 않습니다(판정 대조 시험,
  `a_cycle_deeper_than_the_level_scans_is_found_with_its_path`). 역 만들기(`invert`)는 바꾸기·지우기 대상이 있는지만 봅니다.
  실행기가 같은 문서에서 바로 앞뒤로 부르는 `validate`·`apply`가 모든 검사를 하므로, 처음 구현처럼 세 번 검사하지 않습니다.
  수치는 아래 Performance입니다.
- **잠긴 node**: `stellar apply`의 잠금 판정(`locked_change`)은 binding record의 변경을 target root node의 편집
  (`EditIntent::Edit`)으로 봅니다. binding은 그 속성의 최종 값을 바꾸므로 잠긴 node의 이름·속성 변경처럼 거부합니다
  (`locked_nodes_reject_edits_but_accept_their_own_lock_change`, 고치기 전 실패). layout record 변경이 잠금 판정에 들지 않는
  기존 빈틈은 이 묶음에서 바꾸지 않았습니다.
- **거래 되돌리기 순서**: 시험 중 sequence fuzz가 거부된 외부 반영이 binding을 잃는 원자성 위반을 찾았습니다(binding을
  지운 뒤 target node를 지웠다 다시 넣는 거래가 실패하면, 역순 재생에서 binding 차례에 node가 아직 없어
  `set_binding`이 실패). `EditContext::rollback`은 target node가 아직 없는 binding 되돌리기를 나머지 되돌리기 뒤로 미루고,
  같은 id의 더 앞선 기록이 나오면 미룬 것을 버립니다(`rollback_puts_back_a_binding_after_its_node_returns`, 고치기 전 실패).
  sequence fuzz의 비교 상태에 binding record를 더했습니다.

### 2. CLI·MCP 식 입력과 조회 출력은 식 문장

- 입력 필드 종류: `create-binding`(`binding`, `node`, `property`, `value_type`, `expression`), `replace-binding`(`binding`,
  `value_type`, `expression`), `delete-binding`(`binding`). 결과는 `edit-binding` canonical 입력입니다. `property`·`value_type`은
  텍스트 원본 node 항목 `bindings`의 `property`(경로 문장 `0x0104`, 끝 `[index]`·`["key"]`)와 같은 타입 이름입니다.
- 식 필드(Context `default`·`value`, Binding `expression`)는 `<타입> <리터럴>`, `context <key>`, `formula <식 문장>`, 옛
  `ast <hex>` 가운데 하나입니다. `formula`는 텍스트 원본과 같은 정규 식 문장(ADR-0161 결정 1, `parse_canonical`)이라 원본 줄과
  `stellar context` 출력을 그대로 붙여 넣을 수 있습니다. root node id는 그 식을 가진 key·provision·binding의 StableId이고
  child id는 그 root에서 유도합니다(ADR-0161 결정 2). `ast <hex>`는 옛 입력이라 계속 받습니다.
- 조회 출력(`stellar_ops::context::expression_input_text`)은 리터럴이면 `<타입> <리터럴>`, key 읽기면 `context <key>`, 그 밖은
  `formula <식 문장>`입니다. 식 문장으로 쓸 수 없는 이전 버전의 깊은 식(AST 깊이 64단계 초과)만 옛 `ast <hex>`입니다.
- command schema는 식 필드를 새 값 형식 `expression`(`$defs/expression`, 설명 포함)으로 생성합니다(`FieldType::Expression`).

### 3. canonical 입력이 새로 들이는 식도 식 문장으로 쓸 수 있어야 하고, 검사를 건너뛰는 command는 입력이 아니다

- `kind` + `canonical` 입력은 bytes를 command로 풀 수 있으면, 그 command가 새로 들이는 식이 식 문장으로 쓰이는지 입력 단계에서
  확인합니다(`mcp_command_input::canonical_input`): Context 편집의 key default·provision 값·key 되돌리기, Binding 편집의 식.
  이미 문서에 있는 옛 깊은 식(바뀌지 않는 식)은 확인하지 않으므로 그런 원본은 지금처럼 열립니다. bytes를 풀 수 없으면 판정하지
  않고 적용 단계가 거부합니다.
- 같은 입력 경계에서 Binding 되돌리기(tag 4)를 받지 않습니다. 되돌리기는 undo 전용이라 구조 규칙만 보므로, 입력으로 받으면
  묶음 key·포트·cycle·type 검사를 건너뛴 binding을 만들 수 있었습니다(`canonical_binding_restore_is_undo_only`, 고치기 전
  실패).
- 외부 변경 반영(`apply-external-snapshot`)도 입력으로 받지 않습니다(`invalid-transaction`, 종료 코드 65). 이 command는 앱·runtime이
  디스크 원본(텍스트 편집·Git checkout)과 문서의 차이로 만드는 System 출처 command이고(ADR-0079 결정 2), 레코드를 그대로 바꾸며
  결과 문서 validator만 봅니다. 처음 구현은 이 command의 새 binding(tag 11)도 식 깊이만 확인해, `edit-binding` 만들기가
  `bundle-key-reference`로 거부하는 record(묶음 key target, 자기 target을 읽는 Boolean)를 입력과 `stellar apply` 쓰기가 모두
  받았습니다(`canonical_external_snapshot_is_not_an_input`, 고치기 전 실패). binding 밖의 레코드(node·modifier stack·layout 등)도
  각 편집 command의 검사 없이 바뀝니다. command schema의 canonical 종류에서도 뺍니다(ADR-0085 개정). 창의 외부 변경 반영과
  history undo·redo는 이 경계를 거치지 않으므로 영향이 없습니다.
- 이 경계는 CLI `stellar apply`, MCP 제안(headless·attached 모두 `mcp-core` proposal 해석), plugin host가 함께 씁니다. 앱이 bridge에서
  받은 제안(`agent-edit` `decode_proposal`)은 이 확인을 다시 하지 않고 bridge의 확인에 기댑니다.

### 4. Target Profile 쓰기 명령

- 절 모델(`stellar_target_profile::manifest::ProjectTargetProfiles`)에 `add_profile`·`recreate_legacy`·`remove`·`is_legacy`를
  더했습니다. 모든 편집은 사본에 바꾸고 절 규칙(id 유일, 상한, 기본 profile)을 다시 검사해, 실패하면 절을 그대로 둡니다.
  새 오류 `UnknownProfile`·`LegacyEntry`·`DefaultInUse`는 입력 값을 담지 않습니다.
- 만들기는 앱 내장 최신 registry의 새 profile 기본값으로 만들고 그 버전으로 pin합니다(`RegistryCatalog::new_profile`).
  값은 그 종류의 파일 키로 바꿉니다(Apple은 `apple_platform` 필요). 바꾸기는 종류별 키만 받고 종류·registry pin은 바꾸지
  않습니다(pin 변경은 registry upgrade 흐름, IX.10.9). 첫 현재 형식 profile은 기본 profile을 암시적으로 고르지 않으므로
  기본으로 정해야 하고(ADR-0159 결정 4), 다른 현재 형식 profile이 남는 동안 기본 profile은 지울 수 없습니다.
- 옛 형식 항목은 값을 바꾸거나 기본으로 정하지 않습니다(`legacy-target-profile`). 사용자가 같은 id로 값을 모두 정해 다시
  만들 때(`--recreate-legacy`)만 그 자리(저장 순서)를 현재 형식 profile로 바꿉니다. 목록 출력은 옛 형식 항목마다 다시 만들기
  안내 진단을 냅니다.
- CLI `stellar target-profile list|add|set|remove|default`(`tools/stellar-cli/src/target_profiles.rs`)는
  `stellar_ops::target_profiles`가 프로젝트 저장 잠금을 잡고 `stellar.yaml`을 다시 읽어 편집한 뒤 읽은 bytes hash가 그대로일
  때만 씁니다(`style_defaults` 선택 쓰기와 같은 방식, `Manifest::write` canonical 텍스트). `--dry-run`은 쓰지 않습니다.
- 편집 명령도 `list`처럼 먼저 Stellar 프로젝트 root(`stellar.yaml`과 `.git`)인지 봅니다(`stellar_ops::snapshot::probe`). 처음
  구현은 `.git` 없는 폴더에서 `list`는 `not-a-stellar-project`였지만 `add`는 종료 0으로 `stellar.yaml`을 다시 썼습니다
  (`edits_need_a_stellar_project_root_like_list`, 고치기 전 실패).
- 바뀌었는지(`changed`, 쓰기 여부)는 매니페스트의 뜻으로 판정합니다(`plan_manifest`: 편집 뒤 매니페스트 == 편집 전). 뜻이
  같은 편집은 원본 텍스트가 canonical 표기가 아니어도 쓰지 않습니다. 처음 구현은 CLI만 원문과 canonical 텍스트를 비교해, 따옴표
  같은 비정규 표기가 있는 파일에서 뜻이 같은 편집이 `changed: true`였고 쓰기 모드면 파일 전체를 다시 썼습니다. MCP는 매니페스트를
  비교해 같은 편집에 `changed: false`였습니다(`an_edit_that_keeps_the_meaning_changes_nothing`, 고치기 전 실패).
- MCP는 같은 편집 함수의 dry-run `document.propose_target_platforms`(Propose 권한)를 headless 세션에만 둡니다. attached 세션의
  `tools/list`·`tools/call`은 attached backend가 편집 도구 세 개(`document.begin_agent_edit`·`document.propose_commands`·
  `document.complete_agent_edit`)만 내고 받으므로 이 도구가 없습니다(`mcp-core` `attached_tools`, 다른 headless 도구와 같음).
  headless backend는 상태를 바꾸지 않으므로(ADR-0005 §3) 쓰기는 CLI 몫입니다. 도구 이름에 `profile`을 쓰지 않는 것은 MCP
  도구 표 시험(`no_mcp_tool_writes_an_immutable_target`)이 terminal profile 같은 설정 변경 도구를 이름으로 막기 때문입니다. 처음 이름
  `document.propose_targets`는 `document.begin_agent_edit`의 lease 대상 인자 `targets`와 헷갈릴 수 있어 플랫폼 Target
  Profile임을 드러내는 이름으로 바꾸고, 도구 설명 첫 문장에 lease 대상과 무관하다고 적었습니다.

## Alternatives

- **commands → bindings 의존을 더해 `BindingCommand`를 그대로 부름**: 규칙이 한 곳에 있지만 crate graph를 바꾸고(의존 표는
  다른 묶음 소유), `BindingSet`·`TokenRegistry`를 문서 command마다 만들어야 합니다. 이 묶음은 규칙을 문서 모델 위에 다시 쓰고,
  의존 결정은 통합 때 final-values 묶음의 최종 값 crate 결정과 함께 다시 봅니다.
- **token 참조를 문서 command에서 거부**: token binding을 만들 수 없게 됩니다. 미루고 프로젝트 token을 아는 적용 경로가 다시
  검사합니다.
- **token 타입을 command payload에 실음**: 입력이 주장하는 타입을 믿게 됩니다. 탈락.
- **식 입력에 접두 없이 식 문장을 받음**: `number 8`(리터럴 입력)과 식 문장이 겹칠 수 있어 해석이 모호합니다. `formula`
  접두를 둡니다.
- **조회 출력에 root id를 함께 씀**: 리터럴 입력·출력이 이미 root id를 쓰지 않고(소유자 id가 root), 출력을 그대로 다시
  입력하는 용도에 맞춥니다. 앱이 임의 root id로 만든 식은 다시 입력하면 node id가 바뀝니다(값은 같음).
- **MCP 쓰기 도구(`document.set_target_profiles`)를 attached 전용으로 정의**: 앱 쪽 구현이 아직 없어 이름만 생깁니다.
  dry-run 도구만 둡니다.
- **외부 변경 반영 입력의 binding을 `EditBinding` 규칙으로 검사**: binding 문 하나만 닫힙니다. 같은 command가 node·modifier
  stack·layout 레코드도 각 편집 command의 검사 없이 바꾸고, 입력으로 이 command를 보낼 정당한 쓰임이 저장소 안에 없습니다
  (CLI·MCP·plugin host 시험과 안내 모두 쓰지 않음). 입력 종류에서 뺍니다.
- **token 재검사를 문서 사본 대신 앞 command의 binding 효과만 반영해 검사**: binding 말고도 node 종류(포트 타입)·Context key
  타입이 앞 command로 바뀔 수 있어 반영할 효과를 따로 모아야 합니다. 저장되는 것은 결과 문서이므로 결과 문서에서 검사합니다.
- **binding target 색인을 검사마다 한 번 만듦(처음 구현)**: 리터럴 식도 binding 수에 비례하는 색인을 만들고, 실행기가 세 번
  불러 binding 5,000개에서 command 단계 상한을 넘었습니다. 색인을 순서 없는 표(`HashMap`)로 바꾸고 검사를 두 번으로 줄인 중간
  구현도 쟀는데, binding 5,000개에서 속성을 읽는 만들기가 1.28\~1.30ms에서 1.51\~1.52ms로 오히려 느려졌습니다(표 만들기 비용).
  단계별 훑기를 씁니다.
- **문서 모델에 target 색인을 둠**: 구조 검사·조회·`set_binding`이 모두 O(log B)가 되는 근본 해결이지만 모델은 다른 묶음
  소유라 통합 확인 항목으로 남깁니다.

## Consequences

- 앱·CLI·MCP가 같은 command 경로로 binding을 만들고 바꾸고 지우며 undo할 수 있습니다. 화면·내보내기 값 반영은 최종 값
  계산(final-values 묶음) 뒤입니다.
- 문서 command 자신은 token 타입을 모르므로, `stellar_ops::apply`를 거치지 않는 호출자(앱 세션)는 적용 전에
  `EditBinding::check`를 token 타입과 함께 불러야 같은 규칙이 됩니다. attached MCP의 `document.propose_commands`·
  `document.apply_commands`도 앱 I/O 스레드에서 `agent-edit` `decode_proposal`을 거쳐 문서 거래로 실행되므로 지금은 이 재검사가
  없습니다. 같은 MCP 도구라도 headless dry-run은 프로젝트 token 타입으로 거부하는 binding을 attached는 받을 수 있습니다. 앱
  binding 편집 UI는 아직 없습니다. 텍스트 원본이 없는 프로젝트(cache만 있음)는 token 원본이 없으므로 token 자리를 미룹니다.
- bindings graph view는 token 정의의 참조도 간선으로 따릅니다. token 정의가 속성을 읽어 binding으로 돌아오는 cycle은 문서
  command와 적용 경로의 token 재검사(타입만 봄)가 보지 않습니다. 프로젝트 token 원본에 속성을 읽는 식이 있는지와 그 type 검사
  규칙은 이 묶음에서 확인하지 않았습니다.
- 지운 node에 가려진 binding의 id는 그 세션에서 새 binding이 쓸 수 없습니다(결정 1). 저장 뒤 다시 열면 가려진 binding은
  없으므로 다시 쓸 수 있습니다. 외부 반영(`apply-external-snapshot`)이 가려진 id의 binding을 바꾸는 경우는 이 묶음이 바꾸지
  않았습니다.
- binding id 검사는 한 방향입니다. binding을 만들 때 View 변수·Variant·node 등 다른 영속 id를 보지만, 반대로 View 변수·
  Variant(가이드 command)·node·modifier 등을 만드는 command는 살아 있는 binding id를 보지 않습니다(`contains_persistent_id`에
  binding id가 없음). 그런 id로 만든 대상은 저장의 문서 검증에서 실패합니다. 다른 묶음 소유 command라 통합 확인 항목입니다.
- `apply-external-snapshot`을 canonical 입력으로 보내던 호출자는 `invalid-transaction`을 받습니다(저장소 안에는 없음). 원본을
  바꾸려면 편집 command를 쓰거나 텍스트 원본 파일을 고칩니다. 열린 창은 고친 파일을 외부 변경 반영으로 읽습니다.
- 적용 경로의 token 재검사는 결과 문서를 봅니다. 한 거래에서 token 타입이 맞지 않는 binding을 만든 뒤 뒤 command가 고치면
  받습니다(앱 command는 token 자리를 미루므로 같은 결과).
- `stellar apply`는 잠긴 node 속성의 binding 만들기·바꾸기·지우기를 거부합니다(결정 1). 잠긴 node의 binding을 바꾸려면 먼저
  잠금을 풉니다.
- `stellar context`·MCP `document.context`의 `default`·`value`가 `ast <hex>` 대신 `formula <식 문장>`입니다. 출력을 파싱하던
  호출자는 새 표기를 읽어야 합니다(입력은 두 표기를 모두 받음).
- `formula` 입력은 정규형만 받습니다(값 하나 = 표기 하나). 정규형이 아니면 위치와 함께 거부합니다.
- `stellar target-profile`은 뜻이 바뀌는 편집일 때 `stellar.yaml` 전체를 canonical 텍스트로 다시 씁니다(사용자가 손으로 쓴
  비정규 공백·따옴표는 정규화). 뜻이 같은 편집은 파일을 쓰지 않습니다. 편집 명령은 Stellar 프로젝트 root에서만 동작합니다.
- MCP `document.propose_target_platforms`는 headless 세션에만 있습니다. attached 세션에서 쓰게 하려면 attached backend 도구 목록과
  앱 쪽 처리를 더해야 합니다(통합 확인 항목).

## Compatibility

- command codec version 11. 종류 `edit-binding`(`0x00C0`)이 처음 들어간 버전입니다. 그 종류가 없는 command의 bytes는 version
  10과 같습니다. history journal header는 codec 11을 기록하므로 이전 Stellar는 이 버전 journal의 복원만 포기합니다(ADR-0079).
  같은 command는 같은 bytes입니다(결정적 canonical).
- `schemas/command-transaction.schema.json`(생성 산출물): 필드 종류 `create-binding`·`replace-binding`·`delete-binding`, canonical
  종류 `edit-binding`, 값 형식 `expression`. Context 식 필드가 `$defs/text`에서 `$defs/expression`으로 바뀌었습니다(같은
  문자열 입력에 형식 설명이 붙음). canonical 종류에서 `apply-external-snapshot`이 빠졌습니다(결정 3).
- 텍스트 원본·chunk·`stellar.yaml` 형식은 바뀌지 않습니다(binding 원본 형식은 ADR-0162, Target Profile 절은 ADR-0159).
- 공개 Rust API: `stellar_commands::binding_edit`(`EditBinding`, `BindingEdit`, `BindingRejection`, `TokenScope`, 진단 코드 상수),
  `Command::EditBinding`, `CommandKind::EditBinding`, `CommandError::Binding`, `COMMAND_CODEC_VERSION = 11`;
  `DocumentModel::stored_binding`(읽기 전용);
  `stellar_ops::mcp_command_input::{FieldType::Expression, BINDING_FIELD_KINDS, canonical_input, check_binding_tokens}`
  (`check_binding_tokens`는 거래를 적용한 결과 문서를 받음),
  `stellar_ops::apply::FIELD_KINDS`(28개), `stellar_ops::context::expression_input_text`, `stellar_ops::target_profiles`
  (`plan_manifest(manifest, edit)`는 원본 텍스트를 받지 않음);
  `ProjectTargetProfiles::{add_profile, recreate_legacy, remove, is_legacy}`, `SectionError::{UnknownProfile, LegacyEntry,
  DefaultInUse}`; agent-protocol `PROPOSE_TARGET_PROFILES`(`document.propose_target_platforms`).
- CLI: 새 명령 `target-profile`, `stellar context` 출력 표기(위 Consequences). MCP: 새 도구 `document.propose_target_platforms`.

## Performance

- 성능 예산 값은 바꾸지 않았습니다. 아래는 개발 장비 실측입니다(기준 장비 아님).
- 측정: commands crate 임시 release 시험(커밋하지 않음). `sample_world`의 Frame 아래 Frame N개에 리터럴 binding을 하나씩 둔
  문서에서, `state.execute`로 binding 만들기(리터럴 식, 다른 Frame 속성 하나를 읽는 식)·바꾸기(리터럴)를 21번씩 실행한 중앙값입니다.
  바꾸기 전 코드(`ff3759ec`)와 바꾼 코드를 같은 시험으로 세 번씩 번갈아 쟀습니다(load average 4.8\~8.6, 측정 뒤
  `target/release` 삭제). 모델 바닥은 `DocumentModel::set_binding`+`remove_binding` 한 쌍입니다(모델은 이 묶음 밖).

  | binding 수 | 만들기(리터럴) | 만들기(속성 읽기) | 바꾸기(리터럴) | 모델 바닥 |
  |---:|---:|---:|---:|---:|
  | 1,000 | 0.161\~0.164 → 0.052\~0.054ms | 0.161\~0.165 → 0.095\~0.098ms | 0.094\~0.097 → 0.019\~0.020ms | 0.016\~0.017ms |
  | 5,000 | 1.26\~1.35 → 0.41\~0.43ms | 1.27\~1.33 → 0.80\~0.84ms | 0.70\~0.77 → 0.15ms | 0.13\~0.16ms |
  | 20,000 | 6.5\~7.9 → 2.27\~2.41ms | 6.6\~8.3 → 4.0\~4.2ms | 3.6\~4.3 → 0.75\~0.85ms | 0.73\~0.88ms |

- 기준 문서 §6.2 "Command 생성 및 문서 변경"(목표 0.50ms, 상한 1.00ms)은 살아 있는 binding 5,000개까지 지킵니다(속성을 읽는
  만들기 0.80\~0.84ms). 바꾸기는 모델 바닥과 같습니다. 그보다 많으면 모델의 `set_binding`(target 중복 확인)과 구조 검사가
  binding을 훑는 비용이 상한을 넘습니다. §5.3은 binding 수 상한을 정하지 않으므로 이 ADR은 활성 문서의 살아 있는 binding
  5,000개를 command 단계 예산의 가정으로 둡니다. 넘는 규모는 모델 target 색인(통합 확인 항목)이 필요합니다.
- 비용 구조: 검사 한 번은 구조 검사의 binding 훑기 한 번에, 속성을 읽는 식이면 cycle BFS 단계마다 한 번(최대 4번, 넘으면 전체
  색인 한 번)을 더합니다. 실행기는 `validate`·`apply`에서 두 번 검사합니다(`invert`는 대상이 있는지만 봄).
- `stellar_ops::apply`의 token 재검사는 문서 사본을 만들지 않고 결과 문서에서 검사 하나씩(binding 훑기 한 번, 속성을 읽는 식이면
  더)입니다. token만 읽는 식의 검사는 binding 5,000개에서 0.17\~0.19ms → 0.001ms였습니다. 없앤 문서 사본(`to_records` →
  `from_records`)은 binding 1,000개 9.6\~10.5ms, 5,000개 301\~313ms, 20,000개 6.9\~7.9s였습니다. `from_records`가 binding마다
  `set_binding`으로 전체를 훑는 O(B²) 적재이기 때문이고, 같은 적재가 `stellar apply`가 문서를 여는 단계(`document_model`)에도
  있습니다(모델 소유 묶음의 통합 확인 항목). cache로 연 snapshot이면 열 때 읽어 둔 원본 파일 가운데 token set 파일만
  해석합니다(token 수에 선형, 파일을 다시 읽지 않음).
- 잠금 판정은 적용 전후 영속 레코드의 binding을 id로 한 번 비교합니다(binding 수 B에 대해 O(B log B)).
- canonical 입력 확인은 canonical bytes를 한 번 더 풀고 새로 들이는 식만 식 문장으로 씁니다(식 node 수에 선형).

## Security

- 새 decoder 분기(tag 1\~4)는 기존 canonical 배치 decoder(`BindingRecord::decode`, `type_spec_from_bytes`,
  `ExpressionAst::from_canonical_bytes`)를 그대로 쓰고 모르는 tag를 거부합니다. command fuzz(`adr_0079_kinds_survive_mutation_fuzz`,
  codec 2 이상 종류 19개)와 sequence fuzz가 새 종류를 생성·변조합니다.
- `formula` 입력은 ADR-0161 parser의 AST 깊이 64·문법 중첩 128 상한을 그대로 따릅니다. canonical 입력은 결정 3으로 같은
  상한을 확인합니다.
- canonical 입력은 undo 전용 Binding 되돌리기와 외부 변경 반영을 받지 않습니다(결정 3). commands crate에서 binding을 쓰는
  command는 `edit-binding`과 외부 반영 둘뿐이므로(`set_binding`·`remove_binding` 호출처), 입력 경계(`command_input`)를 지나는
  경로에서는 binding 검사를 건너뛴 binding을 만들 수 없습니다. 앱이 bridge에서 받은 제안을 다시 확인하지 않는 점은 결정 3에
  적었습니다.
- MCP `document.propose_target_platforms`의 실패 응답은 고정 문구와 진단 코드만 싣고, 매니페스트 오류 문구(프로젝트 내용)는 싣지
  않습니다(XIX.9.6). 절 규칙·입력 오류의 이유 문구는 고정 문구와 요청 인자입니다.
- `stellar target-profile` 쓰기는 symlink가 아닌 정규 `stellar.yaml`만 읽고, 저장 잠금 안에서 읽은 bytes hash가 같을 때만
  씁니다.

## Migration

없습니다. 옛 `ast <hex>` 입력은 계속 받습니다. 옛 형식 Target Profile 항목은 그대로 읽고 다시 쓰며, 사용자가 필요할 때
`stellar target-profile add … --recreate-legacy`로 다시 만듭니다.
