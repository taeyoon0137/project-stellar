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

## Decision

1. **에셋 폴더의 줄 끝 변환을 끈다(S06).**
   - 새 프로젝트 `.gitattributes`(`project::scaffold::DEFAULT_GITATTRIBUTES`)의 마지막 줄에 `assets/** -text`를 둡니다.
     `binary`가 아니라 `-text`인 것은 줄 끝 변환만 끄고 diff 표시는 Git 기본 판정에 맡기기 위해서입니다. Git은 같은
     속성에서 뒤의 줄이 앞의 줄을 덮으므로 `* text=auto eol=lf`보다 뒤에 있어야 합니다.
2. **첫 컴포넌트 만들기가 폴더를 만든다(S22).**
   - `component_source::create`는 대상 폴더가 없으면 `ensure_library_dir`로 마지막 경로 요소 하나만 만들고 빈
     라이브러리로 시작합니다. 부모 폴더가 없으면 `NotFound`이고 중간 폴더를 지어내지 않습니다.
   - 그 자리에 어떤 항목이든(끊긴 symlink 포함) 있으면 만들지 않습니다. 끊긴 symlink의 대상을 만들지 않으므로 기존 읽기의
     symlink 규칙이 그대로 적용됩니다. 부모는 실제 경로로 해석해 그 안에 만듭니다(쓰기가 부모를 해석하는 위치와 같음).
   - CLI 경로(`stellar_ops::component_source::create`)는 폴더가 없으면 부모 폴더로 프로젝트를 찾아 저장 잠금과 chunk
     검사를 먼저 합니다. 폴더를 만든 뒤 단계가 실패하면 이번에 만든 빈 폴더를 지웁니다.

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
   - 옛 형식: 키가 모두 `id`·`platform`·`minimum_os`·`baseline` 안에 있는 항목은 옛 형식(`LegacyTargetProfile`)으로 읽고 값을
     바꾸지 않고 다시 씁니다. 종류별 필수 값(`apple_platform`, Web baseline 연도, capability 집합 버전)과 registry pin을
     옛 값에서 알 수 없으므로 자동으로 바꾸지 않습니다(값을 지어내지 않음). 그래서 migration step이 없습니다. 옛 형식 항목은
     profile로 해석하지 않고 기본 profile이 될 수 없습니다. 옛 parser가 받던 파일이 계속 열리도록 옛 형식 항목끼리는 개수와
     id 중복을 검사하지 않습니다. 현재 형식 profile의 id는 유일하고 옛 형식 id와도 겹치지 않아야 합니다.
   - 오류: 누락·종류 불일치·모르는 키는 다른 절과 같은 `MissingField`·`WrongType`·`UnknownKey`, 값 규칙·중복·개수·기본
     profile 위반은 `ManifestError::TargetProfiles`입니다.
   - 조회 출력(CLI `inspect`, MCP `stellar://target-profiles`)은 기존 네 키(`id`, `platform`, `minimum_os`, `baseline`)를 그대로
     두고 `legacy`, `default`, `profile_schema_version`, `registry_version`, `apple_platform`, `api_level`, `ui_system_version`,
     `capability_set_version`을 더합니다.
   - 범위 밖: 내보내기(`web_frame`, `export_view`)가 저장 profile을 해석하는 일은 이 결정에 넣지 않습니다. 지금처럼 항목이
     하나라도 있으면 `unsupported-target-profile`·`RegistryUnavailable`입니다. profile을 만들고 바꾸는 명령도 아직 없습니다.

## Alternatives

- `assets/** binary`: diff도 끄므로 SVG 같은 텍스트 에셋의 `git diff`가 사라집니다. 에셋 파일은 이름이 내용 hash라 바뀌지
  않으므로 diff·merge 속성은 결과에 영향이 없고, 문제는 줄 끝 변환뿐이라 `-text`만 씁니다.
- 확장자별 binary 표시(`*.svg binary` 등): 모르는 형식(`.bin`)과 앞으로 받을 형식을 빠뜨립니다. 에셋 폴더 전체를 덮는 줄
  하나가 빠짐이 없습니다.
- 컴포넌트 폴더를 `create_dir_all`로 만들기: 부모가 없는 이상한 경로(오타)에서 중간 폴더를 지어냅니다. 새 프로젝트에는
  `design/`이 있으므로 한 단계로 충분합니다.
- QA 샘플 example 지우기: 부르는 곳은 없지만 위 이유로 남기고, 시험으로 고정합니다.
- project crate 형식(자유 문자열 네 키)을 기준으로 삼기: 종류별 값을 검사하지 않고 registry pin이 없어 capability 판정과
  upgrade(IX.10.4~IX.10.10)가 쓸 수 없습니다.
- 형식 중립 노드만 project에 두고 ops가 target-profile로 해석하기: `stellar.yaml`을 여는 모든 경로(probe, 앱 열기)가
  profile 규칙을 검사하지 못해 잘못된 파일이 열린 뒤에야 실패합니다. 의존성 절과 같은 방식(열 때 검증)이 일관됩니다.
- 옛 형식 항목을 현재 형식으로 자동 변환: `platform: web`, `baseline: modern` 같은 값에서 연도·capability 버전·registry
  pin을 정할 근거가 없습니다.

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

## Compatibility

- `.gitattributes` 기본 내용이 한 줄 늘었습니다. 기존 프로젝트 파일은 바꾸지 않습니다.
- 컴포넌트 원본 형식은 바뀌지 않습니다.
- `stellar.yaml`: 현재 형식 Target Profile 항목과 `default_target_profile`을 받습니다. 옛 형식 항목만 있는 파일은 이전과 같은
  bytes로 씁니다. `Manifest::target_profiles`의 타입이 `ProjectTargetProfiles`로 바뀌었습니다(공개 Rust API, FFI 아님).
- CLI `inspect`와 MCP `stellar://target-profiles`의 항목에 키가 늘었습니다(기존 키는 그대로).

## Performance

영향 없음.

## Security

- 컴포넌트 폴더는 한 단계만 만들고 끊긴 symlink를 따라가지 않습니다.

## Migration

- 기존 프로젝트의 `.gitattributes`는 자동으로 바꾸지 않습니다.
- 옛 형식 Target Profile 항목은 그대로 읽고 씁니다. 현재 형식으로 바꿀 값을 알 수 없어 migration step을 두지 않습니다.
