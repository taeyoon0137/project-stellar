# ADR-0159: 에셋 줄 끝 보호, 첫 컴포넌트 폴더, QA 샘플, Target Profile 형식, 참조 없는 에셋 정리

## Status

Accepted (2026-12-01). 저장 결함 점검에서 확인된 작은 결함 다섯 가지(S06, S22, S23, S24, S20)를 고치면서 정한 결정입니다.
보호 경로(`crates/storage`·`crates/core-types`·`crates/ffi`·`schemas`·`config/performance-budgets.yaml`)는 바꾸지 않습니다.

## Context

- **S06.** 새 프로젝트의 `.gitattributes`는 `* text=auto eol=lf`이고 binary로 표시하는 것은 png·jpg·jpeg·gif·webp뿐이었습니다.
  import 정책(`config/asset-import.yaml`)은 SVG를 받고, 모르는 형식은 `.bin`으로 저장합니다. 에셋 파일 이름은 원본 bytes의
  content hash입니다(`assets/<xx>/sha256-<hex64>.<ext>`, 형식 명세 §2). Git이 텍스트로 본 에셋의 CRLF를 commit할 때 LF로
  바꾸면, clone한 쪽 파일이 자기 이름과 catalog의 hash와 달라집니다. 재현: CRLF SVG를 commit하고 clone하면 hash가
  `1c91254b…`에서 `3acf1fc4…`로 바뀝니다.
- **S22.** `stellar component-source create <폴더> …`는 먼저 대상 폴더를 읽습니다. 새 프로젝트에는 `design/components/`가
  없어서 첫 컴포넌트 만들기가 `text-source-io`(NotFound, 종료 코드 66)로 실패했습니다. 프로젝트 라이브러리 읽기
  (`read_project_library`)는 같은 폴더의 부재를 빈 집합으로 봅니다.

- **S23.** QA 샘플 생성 example(`crates/project/examples/qa_sample_project.rs`)은 텍스트 원본 없이 chunk 저장 파이프라인으로만
  문서를 썼습니다. ADR-0122 뒤 chunk는 Git이 무시하는 `.stellar/cache/`에 들어가므로 `git add -A` 뒤 commit할 것이 없어
  실패하고 만든 폴더를 지웠습니다. 이 example을 부르던 `scripts/macos/qa.sh`는 ADR-0098에서 지웠고, 지금 부르는 스크립트는
  없습니다.

- **S24.** `stellar.yaml`의 `target_profiles` 형식이 두 갈래였습니다. project crate는 `id`·`platform`·`minimum_os`·`baseline`
  자유 문자열만 받고 `default_target_profile`을 모르는 키로 거부했습니다. target-profile crate(IX.10.2·IX.10.3)는
  `profile_schema_version`·`registry_version`·종류별 키와 `default_target_profile`을 요구했습니다. 그래서 profile을 하나라도
  넣으면 둘 중 한 파서가 거부했고, 형식 명세 §14.5가 통합을 미결로 적고 있었습니다. 재현: 현재 형식 profile과
  `default_target_profile`을 담은 `stellar.yaml`을 `stellar inspect`가 `UnknownKey`(종료 코드 65)로 거부했습니다.

- **S20.** 이미지 node를 지워도 catalog의 이미지 record와 `assets/` 파일이 남고, 이를 알리거나 정리하는 제품 경로가
  없었습니다. 텍스트 원본 저장은 catalog에 `images`를 그대로 쓰고, 에셋 GC(`assets::gc::sweep_unreferenced_assets`)를 assets
  crate 밖에서 부르는 곳이 없었습니다(grep). 기존 프로젝트의 `.gitattributes`(S06)도 알릴 방법이 없었습니다.

## Decision

1. **에셋 폴더의 줄 끝 변환을 끈다(S06).**
   - 새 프로젝트 `.gitattributes`(`project::scaffold::DEFAULT_GITATTRIBUTES`)의 마지막 줄에 `assets/** -text`를 둡니다.
     `binary`가 아니라 `-text`인 것은 줄 끝 변환만 끄고 diff 표시는 Git 기본 판정에 맡기기 위해서입니다. Git은 같은
     속성에서 뒤의 줄이 앞의 줄을 덮으므로 `* text=auto eol=lf`보다 뒤에 있어야 합니다.
   - 이 줄이 없는 기존 프로젝트는 진단으로 알리고 명시 명령으로 고칩니다(결정 5).
2. **첫 컴포넌트 만들기가 폴더를 만든다(S22).**
   - `component_source::create`는 대상 폴더가 없으면 `ensure_library_dir`로 마지막 경로 요소 하나만 만들고 빈
     라이브러리로 시작합니다. 부모 폴더가 없으면 `NotFound`이고 중간 폴더를 지어내지 않습니다.
   - 그 자리에 어떤 항목이든(끊긴 symlink 포함) 있으면 만들지 않습니다. 끊긴 symlink의 대상을 만들지 않으므로 기존 읽기의
     symlink 규칙이 그대로 적용됩니다. 부모는 실제 경로로 해석해 그 안에 만듭니다(쓰기가 부모를 해석하는 위치와 같음).
   - CLI 경로(`stellar_ops::component_source::create`)는 폴더가 없으면 부모 폴더로 프로젝트를 찾아 저장 잠금과 chunk
     검사를 먼저 합니다. 폴더를 만든 뒤 단계가 실패하면 이번에 만든 빈 폴더를 지웁니다(시험
     `failed_create_in_missing_folder_leaves_no_empty_folder`).
   - 제품에서 컴포넌트 원본을 새로 만드는 경로는 이 CLI 경로(`stellar component-source create`) 하나입니다. 앱 runtime에서
     `component_source::create`를 부르는 곳은 시험 모듈뿐이고, FFI·MCP에는 생성 경로가 없습니다(grep).

3. **QA 샘플 example은 지우지 않고 제품 저장 순서로 고친다(S23).**
   - 문서를 `session::commit`으로 텍스트 원본(Git 원본)에 쓰고, `cache::rebuild_from_text`로 그 원본에서 cache와 짝 표시를
     만든 뒤 commit합니다. `--image`의 record는 이미지 node가 가리키는 asset id로 catalog에 넣습니다.
   - 부르는 스크립트는 없지만, `stellar` CLI에 프로젝트 생성 명령이 없어 내용이 채워진 샘플 프로젝트를 만드는 유일한
     도구이고 CLI 렌더·검증을 손으로 확인할 때 씁니다. 같은 생성 함수를 통합 시험(`tests/qa_sample_project.rs`)이 불러
     다시 깨지지 않게 합니다.

4. **Target Profile 저장 형식은 target-profile 절 모델 하나로 한다(S24).**
   - 형식: `target_profiles[i]`는 target-profile crate의 항목(`id`, `platform`, `profile_schema_version`, `registry_version`,
     종류별 키 두 개, 모두 필수)이고, 현재 형식 profile이 있으면 최상위 `default_target_profile`(현재 형식 profile의 id)이
     필수입니다. 키 이름과 필수 여부는 target-profile crate의 기존 정의를 그대로 씁니다. 그쪽이 종류별 값을 검사하고
     registry pin을 가지며, profile 해석(capability, override, upgrade)이 이미 그 형식을 씁니다.
   - 연결: project crate가 target-profile crate에 직접 의존합니다(crate graph edge project → target-profile). project는 두 키를
     형식 중립 트리로 바꿔 `ProjectTargetProfiles::from_root`로 읽고 `to_entries`로 씁니다. 의존성 절이 dependencies 모델을
     쓰는 방식(ADR-0021)과 같습니다. target-profile은 core-types에만 의존하므로 순환이 없습니다.
   - 옛 형식: 현재 형식에만 있는 키(`profile_schema_version`, `registry_version`, `apple_platform`, `api_level`,
     `ui_system_version`, `capability_set_version`)가 하나도 없는 항목은 옛 형식(`LegacyTargetProfile`)으로 읽고 값을
     바꾸지 않고 다시 씁니다. 두 형식 어디에도 없는 키(오타)는 판정에 쓰지 않으므로, 옛 항목의 오타는 ADR-0159 전처럼 그
     키의 `UnknownKey`입니다(시험 `legacy_entry_with_an_unknown_key_reports_that_key`,
     `unknown_key_in_a_legacy_entry_is_reported_as_that_key`). 종류별 필수 값(`apple_platform`, Web baseline 연도,
     capability 집합 버전)과 registry pin을 옛 값에서 알 수 없으므로 자동으로 바꾸지 않습니다(값을 지어내지 않음). 그래서 migration step이 없습니다. 옛 형식 항목은
     profile로 해석하지 않고 기본 profile이 될 수 없습니다. 옛 parser가 받던 파일이 계속 열리도록 옛 형식 항목끼리는 개수와
     id 중복을 검사하지 않습니다. 현재 형식 profile의 id는 유일하고 옛 형식 id와도 겹치지 않아야 합니다.
   - 오류: 누락·종류 불일치·모르는 키는 다른 절과 같은 `MissingField`·`WrongType`·`UnknownKey`, 값 규칙·중복·개수·기본
     profile 위반은 `ManifestError::TargetProfiles`입니다.
   - 조회 출력(CLI `inspect`, MCP `stellar://target-profiles`)은 기존 네 키(`id`, `platform`, `minimum_os`, `baseline`)를 그대로
     두고 `legacy`, `default`, `profile_schema_version`, `registry_version`, `apple_platform`, `api_level`, `ui_system_version`,
     `capability_set_version`을 더합니다.
   - 범위 밖: 내보내기(`web_frame`, `export_view`)가 저장 profile을 해석하는 일은 이 결정에 넣지 않습니다. 지금처럼 항목이
     하나라도 있으면 `unsupported-target-profile`·`RegistryUnavailable`입니다. profile을 만들고 바꾸는 명령도 아직 없습니다.

5. **참조 없는 에셋은 진단으로 알리고 명시 명령으로만 정리한다(S20, S06 기존 프로젝트).**
   - 자동 정리는 하지 않습니다. 이미지 node를 지워도 record와 파일을 남깁니다. 앱의 undo history가 지운 node를 되살릴 수
     있어야 하기 때문입니다(`assets::gc` 문서의 "undo가 되살릴 record도 mark" 규칙). 정리는 사용자가 부르는 명령뿐입니다.
   - 판정(`stellar_ops::asset_cleanup`): 첫 문서, 추가 root 문서, 컴포넌트 정의의 Image node가 가리키는 asset id가 참조입니다
     (문서 모델에서 asset을 가리키는 것은 Image node뿐). catalog의 이미지 record 가운데 참조 없는 것이 "참조 없는 record"이고,
     남는 이미지 record와 문서가 등록한 글꼴 asset record의 content hash가 살아 있는 content입니다. 살아 있는 hash가 아닌
     `assets/` content 파일이 "참조 없는 파일"입니다. 같은 content를 여러 record가 공유하면 하나만 남아도 지우지 않습니다.
   - 진단: `stellar diagnose`·MCP `document.diagnostics`에 종류 `unreferenced-asset`(정보)과 `asset-line-endings`(경고)를
     더합니다(ADR-0095 개정). 둘 다 프로젝트 단위이고 파일 경로 대신 asset StableId와 content hash를 씁니다. 진단은
     snapshot의 문서 읽기와 컴포넌트 원본, catalog 파일로 판정하고, 하나라도 읽지 못하면 내지 않습니다. `stellar validate`에는
     넣지 않습니다. validate는 문서별 검증 오류로 종료 코드를 정하는 명령이고, 이 둘은 문서 오류가 아니기 때문입니다.
   - 정리 명령 `stellar assets gc <프로젝트> [--dry-run]`: 저장 잠금 안에서 원본 전체를 해석해 판정하고, catalog 원본 파일
     하나만 다시 씁니다(기대 hash = 읽은 원본, 쓰기 전에 바뀐 파일 집합 전체를 다시 해석해 남는 record 확인). 그 뒤 cache를
     원본에서 다시 만들고, 참조 없는 파일을 저장 GC와 같은 유예 시간(`config/storage-gc.yaml` `grace_period_seconds`) 뒤
     지웁니다(`assets::gc`의 symlink·교체 경합 보호 그대로). `--dry-run`은 아무것도 쓰지 않고 같은 판정을 보고합니다
     (`assets::gc::preview_unreferenced_assets`). 텍스트 원본이 없는 프로젝트는 catalog가 없어 판정하지 않고 거부합니다.
   - 저장 전 가져오기 보호: 저장 잠금은 다른 프로세스가 저장하는 동안만 막습니다. 앱 창에서 가져왔지만 아직 자동
     저장하지 않은 이미지는 텍스트 원본에 record가 없으므로, 그 파일은 유예 시간이 보호합니다. 새로 복사한 파일은 막
     기록되었고, 같은 내용을 다시 가져오면(dedup) 재사용한 기존 파일의 수정 시각을 지금으로 바꿉니다(`assets::store`).
     수정 시각을 바꾸지 못하면 그 파일을 재사용하지 않고 새로 기록합니다. 유예 판정은 삭제 직전에 다시 읽은 수정
     시각으로 하므로, 남는 창은 그 읽기와 삭제 사이뿐입니다.
   - 줄 끝 보호: `.gitattributes` 문법 전체를 해석하지 않고 Stellar가 쓰는 줄의 상태만 봅니다. 프로젝트 root
     `.gitattributes`에 `assets/**`(또는 `/assets/**`) 패턴과 `-text`·`binary`를 가진 줄이 있고 그 뒤 줄에 `text`·`text=…`·
     `!text`가 없으면 보호된 것으로 봅니다. `stellar assets attributes <프로젝트>`가 끝에 `assets/** -text`를 더합니다(이미
     보호되면 그대로, 읽은 뒤 바뀌었으면 쓰지 않음). 열기·저장은 `.gitattributes`를 바꾸지 않습니다.
   - 이 줄은 앞으로 할 commit만 막습니다. 줄을 더하기 전에 줄 끝이 바뀐 채 commit된 텍스트형 에셋은 원본 bytes를 가진
     작업 트리에서 다시 commit해야 고쳐집니다. 그래서 `stellar assets attributes`는 줄을 더했을 때 정보 진단
     `asset-recommit`으로 이를 알리고, `asset-line-endings` 진단 설명에도 같은 내용을 넣습니다. 영향받은 파일 목록은 내지
     않습니다. 목록을 정확히 만들려면 Git index blob을 읽어야 하는데, 이 명령은 Git을 실행하지 않고(신뢰하지 않은
     프로젝트에서도 같은 결과) 그 파일은 줄을 더한 뒤 `git status`에 수정됨으로 보이기 때문입니다.

## Alternatives

- `assets/** binary`: diff도 끄므로 SVG 같은 텍스트 에셋의 `git diff`가 사라집니다. 에셋 파일은 이름이 내용 hash라 바뀌지
  않으므로 diff·merge 속성은 결과에 영향이 없고, 문제는 줄 끝 변환뿐이라 `-text`만 씁니다.
- 확장자별 binary 표시(`*.svg binary` 등): 모르는 형식(`.bin`)과 앞으로 받을 형식을 빠뜨립니다. 에셋 폴더 전체를 덮는 줄
  하나가 빠짐이 없습니다.
- 컴포넌트 폴더를 `create_dir_all`로 만들기: 부모가 없는 이상한 경로(오타)에서 중간 폴더를 지어냅니다. 새 프로젝트에는
  `design/`이 있으므로 한 단계로 충분합니다.
- QA 샘플 example 지우기: 부르는 곳은 없지만 위 이유로 남기고, 시험으로 고정합니다.
- project crate 형식(자유 문자열 네 키)을 기준으로 삼기: 종류별 값을 검사하지 않고 registry pin이 없어 capability 판정과
  upgrade(IX.10.4\~IX.10.10)가 쓸 수 없습니다.
- 형식 중립 노드만 project에 두고 ops가 target-profile로 해석하기: `stellar.yaml`을 여는 모든 경로(probe, 앱 열기)가
  profile 규칙을 검사하지 못해 잘못된 파일이 열린 뒤에야 실패합니다. 의존성 절과 같은 방식(열 때 검증)이 일관됩니다.
- 옛 형식 항목을 현재 형식으로 자동 변환: `platform: web`, `baseline: modern` 같은 값에서 연도·capability 버전·registry
  pin을 정할 근거가 없습니다.
- 이미지 node를 지울 때 record와 파일을 함께 지우기: undo가 node를 되살리면 가리킬 record·파일이 없습니다. undo history가
  끝날 때(창을 닫을 때) 지우는 방식은 다른 창·프로세스의 history를 알 수 없어 안전하게 정할 수 없습니다.
- 앱 창이 열려 있으면 `stellar assets gc`를 거부하기: 다른 프로세스에서 열린 창을 알아볼 표시가 없습니다(앱은 저장하는
  동안에만 저장 잠금을 잡고, 가져오는 중이라는 표시는 앱 프로세스 안에만 있음). 표시를 새로 만들면 비정상 종료 뒤 남은
  표시를 처리하는 규칙도 필요합니다. dedup import가 수정 시각을 바꾸면 새로 복사한 파일과 같은 유예 시간 보호를 받으므로
  이 방식을 씁니다.
- 진단을 `stellar validate`에 넣기: validate는 문서별 결과와 오류 수로 종료 코드를 정합니다. 정보·프로젝트 단위 진단을 넣으면
  출력 schema가 바뀌고 의미가 섞입니다. `diagnose`가 종류·심각도 필터를 이미 가집니다.
- `.gitattributes` 판정을 `git check-attr`로 하기: 신뢰하지 않은 프로젝트에서는 Git을 실행하지 않으므로 진단이 프로젝트
  신뢰에 따라 달라집니다. Stellar가 쓰는 줄의 상태만 보는 것으로 충분합니다(merge driver 등록과 같은 방식).
- 열기 때 기존 프로젝트의 `.gitattributes`를 자동으로 고치기: 열기는 사용자 파일을 바꾸지 않습니다. 명시 명령으로 고칩니다.

## Consequences

- 새 프로젝트에서 SVG·모르는 형식 에셋이 clone 뒤에도 원본 bytes 그대로입니다(시험
  `committed_text_like_asset_keeps_original_bytes_after_clone`).
- 새 프로젝트에서 `component-source create design/components …`가 바로 됩니다(시험
  `first_component_in_new_project_creates_the_component_folder`).
- QA 샘플이 최초 commit과 샘플 commit 두 개를 남기고 작업 트리가 깨끗합니다(시험
  `sample_is_committed_as_text_source_and_leaves_a_clean_tree`).
- 현재 형식 profile과 기본 profile을 `stellar.yaml`에 저장하고 다시 열 수 있습니다(시험
  `current_format_profiles_round_trip_through_stellar_yaml_text`,
  `current_format_profiles_and_default_are_readable_next_to_legacy_entries`). 옛 형식 파일은 같은 값으로 다시 써집니다(시험
  `old_format_text_still_reads_and_writes_back_the_same_values`).
- 현재 형식 항목이나 `default_target_profile`이 있는 파일은 ADR-0159 전 Stellar가 `UnknownKey`로 열지 못합니다(잘못 해석하지
  않고 거부).
- 지운 이미지의 record·파일과 record 없는 파일이 `diagnose`에 보이고 `stellar assets gc`로 정리됩니다(시험
  `diagnose_reports_unreferenced_record_and_files_and_gc_cleans_them`, `diagnose_and_assets_commands_find_and_fix_asset_problems`).
  컴포넌트 정의만 가리키는 record는 지우지 않습니다(시험 `records_referenced_only_by_component_definitions_are_kept`).
- 기존 프로젝트의 `.gitattributes`에 에셋 줄이 없으면 `diagnose`가 경고하고 `stellar assets attributes`가 줄을 더합니다(시험
  `line_ending_diagnostic_and_explicit_fix_for_existing_projects`). 이미 줄 끝이 바뀐 채 commit된 에셋은 줄만 더해서는
  고쳐지지 않고, 원본 bytes를 가진 작업 트리에서 다시 commit해야 합니다. 재현(시스템 Git, 전역 설정 없음): 옛
  `.gitattributes`로 CRLF SVG를 commit하고 줄을 더해 commit하면 원래 작업 트리의 `git status`에 그 SVG가 ` M`으로 보이고
  clone한 쪽 hash는 여전히 이름과 다릅니다. 그 작업 트리에서 다시 commit한 뒤 clone하면 hash가 이름과 같습니다.
- 앱 창에서 같은 이미지를 다시 가져온 뒤 저장 전에 `stellar assets gc`가 돌아도, 재사용한 파일은 유예 시간 안이라
  지우지 않습니다(시험 `gc_keeps_an_old_orphan_that_an_unsaved_import_just_reused`,
  `dedup_import_refreshes_modified_time_of_the_reused_file`, `dedup_import_puts_an_old_orphan_back_inside_grace`). 그래서
  dedup import가 기존 에셋 파일의 수정 시각을 바꿉니다. 내용은 그대로라 Git 상태에는 변경으로 보이지 않습니다.
- 앱 창에서 지운 이미지 node를 undo로 되살린 뒤 그 사이 `stellar assets gc`가 record와 파일을 지웠다면 node는 누락 asset이
  됩니다. 가져온 뒤 유예 시간(기본 24시간)이 지나도록 저장하지 않은 창도 같습니다. 정리는 사용자가 부르는 명령이라 이
  경우를 받아들입니다.

## Compatibility

- `.gitattributes` 기본 내용이 한 줄 늘었습니다. 기존 프로젝트 파일은 바꾸지 않습니다.
- 컴포넌트 원본 형식은 바뀌지 않습니다.
- `stellar.yaml`: 현재 형식 Target Profile 항목과 `default_target_profile`을 받습니다. 옛 형식 항목만 있는 파일은 이전과 같은
  bytes로 씁니다. `Manifest::target_profiles`의 타입이 `ProjectTargetProfiles`로 바뀌었습니다(공개 Rust API, FFI 아님).
- CLI `inspect`와 MCP `stellar://target-profiles`의 항목에 키가 늘었습니다(기존 키는 그대로).
- 진단 종류 숫자 값 11(`unreferenced-asset`)·12(`asset-line-endings`)를 끝에 더했습니다(진단 저장 schema v1의 기존 값은 그대로).
  MCP `document.diagnostics`의 `kinds` 목록에 두 이름을 더했습니다.
- 새 CLI 명령 `stellar assets`. 에셋 파일·catalog 형식은 바뀌지 않습니다. `attributes`는 줄을 더했을 때 정보 진단
  `asset-recommit` 하나를 냅니다(결과 객체의 키는 그대로).
- 같은 내용을 다시 가져오면(dedup import) 재사용한 에셋 파일의 수정 시각이 바뀝니다. 파일 bytes와 inode는 그대로입니다.

## Performance

- 결정 1\~4: 영향 없음.
- 결정 5: `diagnose_snapshot`이 문서 레코드를 한 번 더 읽고 `assets/`를 훑습니다. 같은 기계(다른 빌드가 함께 도는 상태),
  release 빌드, node 10,000개·이미지 node 200개·참조 없는 record 50개인 텍스트 원본 프로젝트(cache 열기 계획)에서 중앙값으로
  고치기 전 본문 21\~22ms, 고친 뒤 43\~48ms였고, 에셋 생산자만 22\~24ms였습니다(7회 중앙값, 3회 반복). 원본 전체를 다시
  해석하는 방식은 생산자만 73\~75ms라 진단에는 쓰지 않고 정리 명령에만 씁니다. 편집 응답 경로가 아닌 명시 읽기 명령이라
  `config/performance-budgets.yaml`은 바꾸지 않습니다.

## Security

- 컴포넌트 폴더는 한 단계만 만들고 끊긴 symlink를 따라가지 않습니다.
- `stellar assets gc`는 `assets/` content 이름 규칙에 맞는 파일과 writer 임시 파일만 지우고, `assets/`·shard가 symlink면
  아무것도 지우지 않습니다(`assets::gc`). 진단에는 파일 경로를 넣지 않습니다.
- `stellar assets attributes`는 `.gitattributes` 끝에 한 줄만 더하고 다른 줄은 읽은 bytes 그대로 둡니다(UTF-8이 아닌
  bytes 포함, 판정에만 손실 변환 문자열을 씀, 시험 `attributes_fix_keeps_other_bytes_even_when_not_utf8`). Git을 실행하지
  않습니다.

## Migration

- 기존 프로젝트의 `.gitattributes`는 자동으로 바꾸지 않습니다. `diagnose`가 알리고 `stellar assets attributes`가 줄을
  더합니다. 그 뒤 원본 bytes를 가진 작업 트리에서 `.gitattributes`와 함께 `git status`에 수정됨으로 보이는 `assets/`
  파일을 다시 commit합니다. 줄 끝이 바뀐 채 받은 사본(clone)에서는 원본 bytes가 없어 고칠 수 없습니다.
- 이미 쌓인 참조 없는 record·파일은 `stellar assets gc`로 정리합니다(형식 변경 없음).
- 옛 형식 Target Profile 항목은 그대로 읽고 씁니다. 현재 형식으로 바꿀 값을 알 수 없어 migration step을 두지 않습니다.

## 개정(2026-12-01, ADR-0163): 결정 4의 내보내기 Target Profile 해석

- 결정 4가 범위 밖으로 둔 "내보내기(`web_frame`, `export_view`)가 저장 profile을 해석하는 일"을 ADR-0163 결정 5가
  정합니다.
- 내보내기는 기본 profile(`default_target_profile`)을 내장 registry catalog로 해석하고, 그 profile 환경 값을 노드 최종
  값(Binding 평가)의 환경 입력으로 씁니다. 그래서 현재 형식 profile이 있는 프로젝트는 더 이상 `unsupported-target-profile`
  (web)이나 `RegistryUnavailable`(PNG·SVG 확인 필요)로 거부하지 않습니다.
  - PNG·SVG의 profile key는 기본 profile id입니다.
  - web은 정보 진단 `target-profile`을 냅니다.
- 옛 형식 항목만 있는 프로젝트는 이 결정대로 기본 profile이 없으므로 지금처럼 `unsupported-target-profile`(web)·검사하지
  못한 profile(PNG·SVG)입니다.
- pin한 registry release를 모르는 기본 profile은 web `target-profile-registry-unavailable`, PNG·SVG 검사하지 못한
  profile입니다.
- profile을 만들고 바꾸는 명령은 여전히 이 결정 밖입니다(편집 명령 쪽 후속).
