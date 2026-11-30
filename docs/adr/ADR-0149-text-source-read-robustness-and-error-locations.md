# ADR-0149: 손으로 고친 텍스트 원본을 정확히 읽고, 읽기 오류에 파일·줄·열을 붙인다

## Status

Accepted (2026-12-01). engine lane `read-robust`(텍스트 원본 읽기 견고성과 오류 위치)의 결정입니다. 형식 명세
§14.1·§14.2, [`text-source-v4.md`](../spec/text-source-v4.md), golden corpus 기대값을 함께 고칩니다.

## Context

텍스트 원본(`design/**/*.stellar.yaml`)은 Git이 원본이라 사람·에이전트가 직접 고치고 `git merge`가 합칩니다. 엔진은
그런 파일을 정확히 읽고, 잘못된 곳은 고칠 수 있는 위치와 함께 알려야 합니다. 이번에 재현한 문제는 다음과 같습니다.

- 편집기가 붙인 UTF-8 BOM(U+FEFF)이 첫 키의 일부가 되어, 화면에서는 보이지 않는 `알 수 없는 키: format`으로 거부되었습니다
  (exit 69). 형식 명세 §14.1은 이를 "현재 구현"으로, 보안 명세 R4는 "동작 기록"으로 적어 두었습니다.
- 제한 loader 오류의 열 기준이 섞여 있었습니다. `LoaderError`와 `SourceDiagnostic` 문서는 1부터라고 하지만, parser 단계
  오류(중복 키, anchor, tag, parse 등)는 `yaml-rust2` marker 열(0부터)을 그대로 썼습니다. `non-printable`만 1부터였습니다.
  편집기에서 줄:열로 이동하면 한 칸 앞을 가리켰습니다.
- node 줄 범위(`stellar query <design> --source-span`)는 canonical writer 모양만 아는 줄 스캐너였습니다. reader가 받아들이는
  손 편집(따옴표 없는 id, `- id:` 압축 표기, node 안 빈 줄)에서 node를 찾지 못하거나(exit 66) 범위를 잘랐습니다. ADR-0077
  결정 6은 손 편집 파일도 그 파일 기준 줄이라고 했지만 맞지 않았습니다.
- node 공통 키, Frame payload, View mapping은 키 순서를 바꿔도 받아들였지만, 문서 node의 `layout` mapping만 longhand 번호
  순서가 아니면 거부했습니다(exit 65). ADR-0086 결정 6은 쓰기 순서만 정했고 읽기 거부는 정하지 않았습니다.

## Decision

1. **맨 앞 BOM 하나는 인코딩 표시로 건너뜁니다.** `load_restricted`는 크기 상한을 BOM을 포함한 입력 bytes로 검사한 뒤,
   맨 앞 U+FEFF 하나를 떼고 문자 집합 검사와 parse를 합니다. 두 번째 BOM과 중간의 BOM은 지금처럼 `c-printable` 내용
   문자입니다. writer는 BOM을 쓰지 않으므로 그 파일을 다시 쓰면 BOM이 사라집니다. 근거: `yaml-rust2` 0.11.0의 bytes 입력
   경로(`YamlDecoder`)는 `encoding_rs`의 `new_decoder()`(BOM sniffing, 맨 앞 BOM 제거)로 문자열을 만듭니다. 문자열 입력인
   `Parser`만 BOM을 내용으로 남깁니다(scanner의 `TODO(chenyh) BOM`). 같은 파일을 bytes로 읽느냐 문자열로 읽느냐에 따라
   의미가 달라지지 않게 문자열 경로도 BOM을 떼었습니다.
2. **loader 오류의 줄과 열은 모두 1부터 셉니다.** parser 단계 오류와 scanner 오류는 marker 열에 1을 더합니다. 열은 BOM 다음
   문자부터 센 문자 수입니다. 위치가 없는 오류(`input-too-large`, `empty-document`)는 지금처럼 `(0, 0)`입니다. golden corpus의
   `restricted-yaml` 오류 기대값 여섯 개와 corpus README §8 관찰 기록을 1-기반으로 고쳤습니다.
3. **loader가 위치 tree를 내고, 디스크 원본의 node 줄 범위는 그것으로 찾습니다.** `load_restricted_located`는
   `load_restricted`와 같은 규칙으로 읽으면서 값 tree와 같은 모양의 위치 tree(스칼라 시작, 컨테이너 시작·끝 event,
   mapping 키 위치)를 함께 냅니다. `load_restricted`는 위치를 기록하지 않아 비용이 그대로입니다. node 줄 범위는 최상위
   `nodes` 항목마다 항목 표시 `-`의 줄(없는 flow 항목은 첫 내용 줄)부터, 다음 항목이나 목록 다음 token 앞의 마지막
   내용 줄(빈 줄·주석만 있는 줄 제외)까지입니다. id는 reader와 같은 값 tree에서 읽으므로 따옴표·키 순서와 무관합니다.
   writer가 방금 쓴 canonical 텍스트의 표(`encode`)는 같은 결과를 내는 빠른 줄 스캔을 씁니다(writer 출력에서 두 방법이
   같다는 시험을 둠). ADR-0077 결정 6에 개정 절을 더했습니다.
4. **mapping 키 순서는 읽을 때 따지지 않습니다.** `layout` mapping도 다른 mapping처럼 순서와 무관하게 읽고, 같은
   longhand를 두 번 쓴 경우만 거부합니다(같은 mapping의 같은 키는 loader가 먼저 `duplicate-key`로 거부합니다). 쓰기는
   지금처럼 longhand 번호 순서입니다. ADR-0086 결정 6에 개정 절을 더했습니다.

## Alternatives

| 대안 | 판단 |
|---|---|
| BOM을 받지 않고 `bom` 전용 오류로 줄 1·열 1을 알림 | 원인은 알기 쉬워지지만 편집기 설정 하나로 원본 전체가 열리지 않습니다. BOM은 내용이 아니라 인코딩 표시이고 같은 parser의 bytes 경로도 떼므로 받아들이는 쪽을 골랐습니다 |
| node 줄 스캐너만 넓힘(빈 줄·주석 건너뛰기, `-` 들여쓰기로 항목 찾기, 항목 안 어디서든 id 키 찾기, 따옴표 없는 id) | 작지만 flow 표기, 따옴표 키, 여러 줄 스칼라를 다시 흉내 내야 하고 reader와 다르게 읽을 여지가 남습니다. 오류 위치 찾기(결정 5)도 같은 위치 정보가 필요해 loader에서 한 번 만들었습니다 |
| `layout` 순서 거부를 유지하고 명세·오류 메시지에 기대 순서를 적음 | 같은 파일 안에서 mapping마다 손 편집 규칙이 달라 예측하기 어렵습니다. 순서는 값이 아니라 쓰기 bytes의 문제이고 다음 저장이 정규 순서로 다시 씁니다 |
| 열 기준을 0부터로 문서를 고침 | `LoaderError`·`SourceDiagnostic` 문서와 `non-printable`·`lookahead-too-large`가 이미 1부터이고, 줄도 1부터입니다. 문서를 따르는 쪽으로 맞췄습니다 |

## Consequences

- 선행 BOM이 있는 `stellar.yaml`·텍스트 원본·잠금 파일을 받아들입니다. golden corpus `stellar-yaml-bom`은 거부에서
  받아들임(canonical 아님)으로 바뀌었습니다.
- 다른 구현이 corpus로 판정받을 때 BOM을 받아들여야 합니다. 오류 이름의 `@줄:열`은 형식 계약이 아니라 영향이 없습니다.

## Compatibility

- 읽기만 넓혔습니다. 예전에 받던 입력은 모두 같은 값으로 읽습니다. 쓰기 bytes는 바뀌지 않습니다. 형식 버전을 올리지 않습니다.
- `LoaderError.col` 값이 parser 단계 오류에서 1 커졌습니다. 이 값을 그대로 보여 주는 CLI 문구(`stellar.yaml` 문법 오류의
  "N행 M열")도 함께 바뀝니다.

## Performance

- BOM 확인은 첫 문자 비교 한 번입니다. 열 보정은 오류 경로에서만 합니다.
- 위치 tree는 `load_restricted_located`를 부를 때만 만듭니다. 열기·저장의 `decode`는 그대로 `load_restricted`입니다.
  디스크 node 줄 범위(`open_dir`, `--source-span`)는 View·Frame·컴포넌트 파일을 한 번 더 읽습니다. 저장(`encode`)의
  표는 예전 줄 스캔이라 저장 비용이 늘지 않습니다.

## Security

- 크기 상한은 BOM을 포함한 bytes로 셉니다. BOM을 하나만 떼므로 BOM을 여러 개 붙여 검사를 우회할 수 없습니다.
- NUL 같은 제어 문자 거부(Git이 보는 내용과 Stellar가 읽는 내용을 같게 하는 규칙)는 그대로입니다. 떼는 것은 맨 앞
  BOM 하나뿐이고 그 뒤 내용은 bytes 그대로 읽습니다. 외부 변경 감지는 파일 bytes hash로 하므로 BOM을 더하거나 빼는
  편집도 변경으로 봅니다.

## Migration

- 없습니다. 기존 파일은 그대로 읽고, BOM이 있는 파일은 다음 저장 때 BOM 없이 쓰입니다.
