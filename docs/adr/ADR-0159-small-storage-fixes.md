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

## Alternatives

- `assets/** binary`: diff도 끄므로 SVG 같은 텍스트 에셋의 `git diff`가 사라집니다. 에셋 파일은 이름이 내용 hash라 바뀌지
  않으므로 diff·merge 속성은 결과에 영향이 없고, 문제는 줄 끝 변환뿐이라 `-text`만 씁니다.
- 확장자별 binary 표시(`*.svg binary` 등): 모르는 형식(`.bin`)과 앞으로 받을 형식을 빠뜨립니다. 에셋 폴더 전체를 덮는 줄
  하나가 빠짐이 없습니다.
- 컴포넌트 폴더를 `create_dir_all`로 만들기: 부모가 없는 이상한 경로(오타)에서 중간 폴더를 지어냅니다. 새 프로젝트에는
  `design/`이 있으므로 한 단계로 충분합니다.

## Consequences

- 새 프로젝트에서 SVG·모르는 형식 에셋이 clone 뒤에도 원본 bytes 그대로입니다(시험
  `committed_text_like_asset_keeps_original_bytes_after_clone`).
- 새 프로젝트에서 `component-source create design/components …`가 바로 됩니다(시험
  `first_component_in_new_project_creates_the_component_folder`).

## Compatibility

- `.gitattributes` 기본 내용이 한 줄 늘었습니다. 기존 프로젝트 파일은 바꾸지 않습니다.
- 컴포넌트 원본 형식은 바뀌지 않습니다.

## Performance

영향 없음.

## Security

- 컴포넌트 폴더는 한 단계만 만들고 끊긴 symlink를 따라가지 않습니다.

## Migration

- 기존 프로젝트의 `.gitattributes`는 자동으로 바꾸지 않습니다.
