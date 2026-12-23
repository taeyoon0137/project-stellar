# ADR-0149: 손으로 고친 텍스트 원본을 정확히 읽고, 읽기 오류에 파일·줄·열을 붙인다

## Status

Accepted (2026-12-01). engine lane `read-robust`(텍스트 원본 읽기 견고성과 오류 위치)의 결정입니다. 형식 명세
§14.1·§14.2, [`text-source-v4.md`](../spec/text-source-v4.md), golden corpus 기대값을 함께 고칩니다. 보호 경로
`crates/storage`(`atomic_file`, `journal`, `source_file`)를 결정 7·8 때문에 바꿉니다. 저장 형식은 바꾸지 않습니다.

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
- 다중 파일 원본 읽기 오류는 문법 오류만 파일·줄·열이 있었습니다. 모르는 키(`알 수 없는 키: colour`), 빠진 키, 값 정규형
  위반, node 종류 오타, 순서 위반, validator 위반(파일 사이 id 중복: `node …(#3): … (#2)와 중복`), 1 MiB 초과(`FileTooLarge`,
  exit 74), UTF-8 아님은 경로도 줄도 없었습니다. 값 tree(`YamlValue`)에 위치가 없고 해석 함수가 문맥을 붙이지 않았기
  때문입니다. 진단(`external_change::source::diagnose`)은 메시지 속 경로나 "바뀐 파일이 하나"일 때만 경로를 냈는데,
  열기 경로(`ops::snapshot`, `TextSourceSession::open`)는 모든 파일을 바뀐 파일로 넘겨 그 추정이 사실상 쓰이지 않았습니다.
- merge driver 없이 `git merge`가 남긴 충돌 표시(`<<<<<<<` 등)는 표시 다음 줄의 `simple key expect ':'` 문법 오류로
  보였고 충돌이라는 안내가 없었습니다. 텍스트 원본은 Git 병합이 주 경로라 가장 자주 만날 깨짐입니다.
- 16 MB exFAT 디스크 이미지(`hdiutil create -fs ExFAT`)에 프로젝트를 `cp -R`하면 macOS가 파일·폴더마다 AppleDouble 파일
  (`._<이름>`, 머리 `00 05 16 07`)을 만들었고(이번 재현에서 72개), 원본 목록이 `._*.stellar.yaml`을 원본으로 읽어 문서 읽기
  전체가 `UTF-8이 아닌 텍스트 원본`으로 실패했습니다. 컴포넌트 원본 폴더 목록도 같았습니다.
- 같은 볼륨에서 `ln`은 `Operation not supported`(macOS `ENOTSUP`, os error 45, `<sys/errno.h>`의 45, `link(2)` 문서의
  "The underlying file system does not support this call")로 실패합니다. 저장 journal과 `source_file::write_checked`는 새
  파일을 hard link로 게시하므로 새 원본 파일을 만드는 저장(View 추가, 컴포넌트 만들기, journal의 ignore 규칙)이 실패했습니다.
  Rust의 `ErrorKind`는 이 오류를 `Uncategorized`로 분류합니다(같은 볼륨에서 `std::fs::hard_link`로 확인).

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
   내용 줄(빈 줄·주석만 있는 줄 제외)까지입니다. flow 항목(`{…}`)은 닫는 괄호가 혼자 한 줄에 있어도 그 줄까지이고,
   항목의 마지막 값이 block scalar(`|`, `>`)면 부모보다 더 들여쓴 내용 줄은 `#`로 시작해도 주석이 아니라 내용으로
   넣습니다. id는 reader와 같은 값 tree에서 읽으므로 따옴표·키 순서와 무관합니다.
   writer가 방금 쓴 canonical 텍스트의 표(`encode`)는 같은 결과를 내는 빠른 줄 스캔을 씁니다(writer 출력에서 두 방법이
   같다는 시험을 둠). ADR-0077 결정 6에 개정 절을 더했습니다.
4. **mapping 키 순서는 읽을 때 따지지 않습니다.** `layout` mapping도 다른 mapping처럼 순서와 무관하게 읽고, 같은
   longhand를 두 번 쓴 경우만 거부합니다(같은 mapping의 같은 키는 loader가 먼저 `duplicate-key`로 거부합니다). 쓰기는
   지금처럼 longhand 번호 순서입니다. ADR-0086 결정 6에 개정 절을 더했습니다.
5. **읽기 오류는 위치를 싣습니다.** `TextSourceError`에 `Located` 변형(경로, 1-기반 줄·열, 선택 진단 code, 위치 없는
   원인)을 더합니다. 종류는 원인(`cause()`)이 정하므로 분류(Invalid·Unsupported·Io와 CLI 종료 코드)는 그대로입니다.
   - 다중 파일 reader(`source_v4::project::decode`)가 파일마다 오류를 감쌉니다. `nodes` 항목의 오류는 그 항목 `-` 위치와
     `node <id>`(id를 못 읽으면 항목 번호) 문맥, View·문서 파일의 오류는 해당 키 위치입니다. 키 위치를 모르는 파일 단위
     오류(catalog·Context·컴포넌트·token·interface 파일의 해석 오류, 최상위 키가 빠짐 등)는 줄 없이 파일만 붙입니다.
     줄 하나로 가리킬 수 없는 파일 전체에 `1:1`을 만들어 내지 않으려는 것입니다. 문법 오류는 loader 위치와
     `yaml-syntax` code입니다. 위치 계산은 그 파일을 위치 tree로 다시 읽는 일이라 오류 경로에서만 합니다.
   - 모르는 키 오류에는 키 이름만 있고 그 키가 속한 mapping은 없습니다. 그래서 오류를 낸 값(node 항목, View·문서 mapping,
     파일 최상위)과 그 값의 직접 키로 허용된 이름(예: 문서 node는 `node::DOCUMENT_NODE_KEYS`, `$ref` 항목은 `$ref`)을
     함께 넘겨 이렇게 고릅니다. 직접 키가 그 이름이고 허용되지 않은 이름이면 그 키입니다. 직접 키가 허용된 이름이거나 없으면,
     더 안쪽에서 그 이름이 정확히 한 번 나올 때 그 키입니다. 허용 이름을 모르는 파일(catalog·컴포넌트·token·interface·
     Context)은 직접 키와 안쪽 키가 함께 있으면 고르지 않습니다. 고르지 못하면 오류를 낸 값의 위치(node 항목의 `-`)나
     파일만입니다. 어떤 경우에도 같은 이름의 정상 키 줄을 오류 위치로 내지 않습니다(payload 안의 잘못된 `display_name`이
     node의 정상 `display_name` 줄을 가리키던 문제).
   - validator 위반은 첫 위반의 보고 위치(`ViolationLocation`)를 원본으로 옮깁니다. reader가 `records.nodes` 순서대로
     원본 위치(node StableId, 파일, 항목 번호)를 기록하므로 node index로 정확히 짚고, StableId로 보고하는 위반(modifier·
     속성·layout 기록·가이드)은 기록한 id로 찾습니다. 문서 모델을 만들 때 records를 넘겨주므로 records에서 찾지 않습니다.
     Binding 위반은 binding id만 알려 주므로 reader가 `bindings` 항목 위치도 기록해 그 항목의 해당 키(`id`·`owner`·
     `property`)를 가리킵니다. View·페이지·문서 위반은 그 정의 위치입니다. id 중복이면 먼저 나온 곳도 메시지에 적습니다.
   - 식 문장(ADR-0161) 오류 메시지의 문장 안 위치는 파일 줄·열처럼 1부터 센 문자 열(`식 문장 N번째 문자`)입니다. 식 문법
     모듈의 0부터 센 byte offset을 원본 reader가 바꿉니다.
   - 디스크 읽기(`read_dir`)의 실패(권한 등 I/O 포함)는 그 파일 경로를 붙입니다. 파일 하나 1 MiB 초과와 원본 전체 상한 초과는
     `file-too-large` code의 Invalid(dataerr, exit 65)이고, UTF-8이 아니면 첫 잘못된 byte의 줄·열입니다(열은 결정 2처럼
     맨 앞 BOM 다음 문자부터).
   - `diagnose`는 위치가 있으면 그대로 진단으로 옮깁니다. 그래서 열기·외부 변경·`stellar query`·앱이 같은 위치를
     보여 주고, "바뀐 파일" 추정에 기대지 않습니다. 위치가 없는 오류(다른 읽기 경로)만 예전 규칙을 씁니다.
   - `stellar text-source check-project`는 같은 위치를 오류 메시지 앞 `경로:줄:열`로 냅니다(`TextSourceOperationError`
     변환). 원인이 I/O면 `TextSourceOperationError::SourceIo`(경로와 `ErrorKind`)로 옮겨 경로를 남기고, 종료 코드와
     `text-source-io` code는 `Io`와 같습니다. 추가 root 문서 폴더의 오류는 `documents/<slug>/` 기준 경로로 옮깁니다.
6. **남은 Git 병합 충돌 표시를 먼저 알립니다.** 다중 파일 원본을 읽지 못했을 때 어떤 파일에 줄 맨 앞 `<<<<<<<`·
   `|||||||`·`>>>>>>>`(뒤가 줄 끝이나 공백)나 줄 전체 `=======`가 있으면, 다른 원인 대신 그 파일의 첫 표시 줄(열 1)을
   `merge-conflict` code로 알리고 "`stellar merge-driver resolve`로 해결하거나 표시를 지우세요"라고 안내합니다. 위치 없는
   오류의 `diagnose`도 같은 검사를 먼저 합니다. 검사는 읽기에 실패했을 때만 하므로 정상 열기 비용이 없고, 제한 YAML
   loader 공용 규칙이 아니라 텍스트 원본 경로의 규칙입니다(`stellar.yaml` 등 다른 입력은 그대로 loader 규칙만 따름).
7. **AppleDouble 파일은 원본이 아닙니다.** 이름이 `._`로 시작하고 내용이 AppleDouble 머리 `00 05 16 07`로 시작하는 정규
   파일(`stellar_storage::source_file::is_apple_double`)은 다중 파일 원본 목록(`read_dir`)과 컴포넌트 원본 폴더 목록에서
   건너뜁니다. 원본 집합·digest·외부 변경 감지·저장의 base에 들어가지 않으므로 저장이 지우지도 않습니다. 이름만 `._`인
   보통 텍스트는 원본으로 읽습니다(정상 원본은 NUL로 시작할 수 없으므로 두 경우가 겹치지 않음). 그래서 `._`로 시작하는
   이름의 컴포넌트 파일도 잃지 않습니다.
8. **hard link가 없는 볼륨에서는 확인 뒤 rename으로 새 파일을 게시합니다.** 새 파일 게시(`atomic_file::publish_new`:
   `source_file::write_checked`의 새 원본, journal의 새 대상·ignore 규칙)는 hard link를 먼저 시도하고, link가 macOS `ENOTSUP`
   (45)이나 `ErrorKind::Unsupported`로 실패하면 대상이 없음을 다시 확인한 뒤 rename합니다. 대상이 있으면 지금처럼
   `AlreadyExists`입니다. journal 복구의 새 파일 설치는 journal 파일을 남겨야 하므로(다시 중단돼도 같은 판정), 같은 경우
   같은 권한의 사본을 temp로 쓰고 fsync한 뒤 같은 방식으로 게시합니다. 이 볼륨에서는 확인과 rename 사이에 비협조적 외부
   writer가 만든 대상을 교체하는 짧은 창이 남습니다. 기존 파일 교체의 남은 창(ADR-0078 Consequences 단점의 "마지막 확인과
   rename 사이")과 같은 종류입니다. ADR-0078 결정 3·4에 개정 절을 더했습니다.

## Alternatives

| 대안 | 판단 |
|---|---|
| BOM을 받지 않고 `bom` 전용 오류로 줄 1·열 1을 알림 | 원인은 알기 쉬워지지만 편집기 설정 하나로 원본 전체가 열리지 않습니다. BOM은 내용이 아니라 인코딩 표시이고 같은 parser의 bytes 경로도 떼므로 받아들이는 쪽을 골랐습니다 |
| node 줄 스캐너만 넓힘(빈 줄·주석 건너뛰기, `-` 들여쓰기로 항목 찾기, 항목 안 어디서든 id 키 찾기, 따옴표 없는 id) | 작지만 flow 표기, 따옴표 키, 여러 줄 스칼라를 다시 흉내 내야 하고 reader와 다르게 읽을 여지가 남습니다. 오류 위치 찾기(결정 5)도 같은 위치 정보가 필요해 loader에서 한 번 만들었습니다 |
| `layout` 순서 거부를 유지하고 명세·오류 메시지에 기대 순서를 적음 | 같은 파일 안에서 mapping마다 손 편집 규칙이 달라 예측하기 어렵습니다. 순서는 값이 아니라 쓰기 bytes의 문제이고 다음 저장이 정규 순서로 다시 씁니다 |
| 모르는 키 오류에 그 키가 속한 mapping 경로를 싣기(`fields`·`known_fields` 호출부가 경로를 넘김) | 가장 정확하지만 키 검사 호출부(`source_v4`와 컴포넌트 원본에서 grep으로 51곳)와 그 사이의 하위 해석 함수를 모두 바꿔야 하고, `TextSourceError::Unsupported(String)`에 실을 자리가 없어 오류 타입도 바뀝니다. 허용 이름 목록으로 직접 키가 실제로 잘못됐는지 판정하면 정상 키를 가리키지 않는다는 보장은 같고, 못 고르는 경우는 항목 위치로 남습니다 |
| 같은 이름 키가 직접 키와 안쪽 키로 둘 이상이면 늘 안쪽 키를 고름 | node 자리의 잘못된 `width`가 payload 안 정상 `width`를 가리키는 반대 경우가 생깁니다. 허용 이름 목록으로 직접 키를 판정했습니다 |
| `YamlValue`에 위치를 넣음 | 모든 YAML 입력의 값 tree가 커지고 비교(`PartialEq`)·생성 코드가 모두 바뀝니다. 위치는 오류 경로에서만 필요해 그때 다시 읽는 쪽을 골랐습니다 |
| 오류 메시지 문자열에 `경로:줄:열`만 붙임 | 진단·CLI가 위치를 다시 문자열에서 떼어 내야 합니다. 구조로 실었습니다 |
| `ops` 열기 경로가 `diagnose`에 넘기는 "바뀐 파일"을 base와 다른 파일로 좁힘 | 열기에는 파일별 base hash가 없고(stamp는 전체 digest), 위치를 오류에 싣자 추정이 필요 없어졌습니다. 열기 경로 구조는 바꾸지 않았습니다 |
| 충돌 표시 검사를 `load_restricted`에 넣음 | `stellar.yaml`·잠금 파일 등 다른 제한 YAML 입력에서 같은 모양의 줄이 오탐이 되는지 확인하지 못했습니다. 텍스트 원본에서는 이런 줄이 최상위 키 자리라 정상 원본에 나올 수 없고, 실패한 읽기에서만 보므로 오탐이 결과를 바꾸지 않습니다 |
| `._`로 시작하는 이름을 모두 건너뜀 | 사용자가 그런 이름의 컴포넌트를 만들면 그 원본이 조용히 사라집니다. 머리까지 봐서 AppleDouble만 뺐습니다 |
| hard link 오류면 저장을 거부하고 안내만 함 | USB 드라이브로 프로젝트를 옮기는 흔한 경우에 새 View·컴포넌트를 만들 수 없습니다. 남는 창은 기존 파일 교체와 같은 종류라 받아들였습니다 |
| macOS `renamex_np(RENAME_EXCL)`로 대상이 없을 때만 rename | `man 2 renamex_np`는 `RENAME_EXCL`이 그 기능을 지원하는 파일 시스템(`VOL_CAP_INT_RENAME_EXCL`)에서만 된다고 적고, exFAT의 지원 여부는 확인하지 못했습니다. storage crate는 외부 의존성 없이 std만 씁니다 |
| 열 기준을 0부터로 문서를 고침 | `LoaderError`·`SourceDiagnostic` 문서와 `non-printable`·`lookahead-too-large`가 이미 1부터이고, 줄도 1부터입니다. 문서를 따르는 쪽으로 맞췄습니다 |

## Consequences

- 선행 BOM이 있는 `stellar.yaml`·텍스트 원본·잠금 파일을 받아들입니다. golden corpus `stellar-yaml-bom`은 거부에서
  받아들임(canonical 아님)으로 바뀌었습니다.
- 다른 구현이 corpus로 판정받을 때 BOM을 받아들여야 합니다. 오류 이름의 `@줄:열`은 형식 계약이 아니라 영향이 없습니다.
- `TextSourceError`를 변형 단위로 `match`하는 코드는 `Located`를 다뤄야 합니다. `library_exports`는 `cause()`로 종류만
  보고, `ops::text_source`(CLI 오류)와 `external_change::source::diagnose`(진단)는 위치를 옮깁니다.
  `TextSourceOperationError`를 변형 단위로 `match`하는 코드는 `SourceIo`도 다뤄야 합니다(CLI `operation_error`).
- 허용 이름을 모르는 파일(catalog·컴포넌트·token·interface·Context)에서 같은 이름이 직접 키와 안쪽 키로 함께 있거나 안쪽에
  여러 번 있으면, 모르는 키 오류는 줄 없이 파일만 가리킵니다.
- 1 MiB 초과 원본은 Io(exit 74)에서 Invalid(exit 65, `file-too-large`)로 바뀌었습니다. library export 읽기에서는 `Io`
  대신 `Corrupt`입니다.
- exFAT 볼륨에 옮긴 프로젝트를 열고 새 원본 파일을 만드는 저장을 할 수 있습니다. 그 볼륨에서 새 파일 게시의 경쟁
  보호는 확인 뒤 rename으로 약해집니다.
- Linux의 FAT 계열 볼륨이 hard link 실패를 어떤 errno로 내는지는 확인하지 못했습니다. `ErrorKind::Unsupported`가 아니면
  그 볼륨에서는 지금처럼 오류입니다.

## Compatibility

- 읽기만 넓혔습니다. 예전에 받던 입력은 모두 같은 값으로 읽습니다. 쓰기 bytes는 바뀌지 않습니다. 형식 버전을 올리지 않습니다.
- `LoaderError.col` 값이 parser 단계 오류에서 1 커졌습니다. 이 값을 그대로 보여 주는 CLI 문구(`stellar.yaml` 문법 오류의
  "N행 M열")도 함께 바뀝니다.

## Performance

- BOM 확인은 첫 문자 비교 한 번입니다. 열 보정은 오류 경로에서만 합니다.
- AppleDouble 판정은 이름이 `._`로 시작하는 `.stellar.yaml` 파일에서만 머리 4 bytes를 읽습니다.
- 오류 위치와 충돌 표시는 읽기에 실패했을 때만 찾습니다. 성공한 열기·외부 변경 반영의 비용은 그대로입니다.
- 위치 tree는 `load_restricted_located`를 부를 때만 만듭니다. 열기·저장의 `decode`는 그대로 `load_restricted`입니다.
  디스크 node 줄 범위(`open_dir`, `--source-span`)는 View·Frame·컴포넌트 파일을 한 번 더 읽습니다. 저장(`encode`)의
  표는 예전 줄 스캔이라 저장 비용이 늘지 않습니다.
- 성공한 `decode`에 더한 일은 node마다 (파일 번호, 항목 번호) 하나를 기록하는 것뿐입니다. 같은 기계에서 release로
  node 45,031개·파일 32개·19,091,467 bytes 원본을 21번 읽은 중앙값은 고치기 전 958·605·1,268 ms, 고친 뒤 647·675·980 ms
  (번갈아 세 번)였습니다. 다른 빌드가 함께 돌던 기계라 흔들림이 차이보다 커서 늘었다고 볼 근거는 없습니다.

## Security

- 새 파일 게시의 대체 경로는 hard link가 실패했다는 오류 종류(macOS `ENOTSUP`, `Unsupported`)에서만 탑니다. 권한·공간 등
  다른 오류는 그대로 오류입니다. 대체 경로도 symlink를 따라가지 않는 `symlink_metadata`로 대상이 없음을 확인합니다.
- AppleDouble 판정은 symlink를 따라가지 않고(정규 파일만), 머리 4 bytes만 읽습니다.
- 크기 상한은 BOM을 포함한 bytes로 셉니다. BOM을 하나만 떼므로 BOM을 여러 개 붙여 검사를 우회할 수 없습니다.
- NUL 같은 제어 문자 거부(Git이 보는 내용과 Stellar가 읽는 내용을 같게 하는 규칙)는 그대로입니다. 떼는 것은 맨 앞
  BOM 하나뿐이고 그 뒤 내용은 bytes 그대로 읽습니다. 외부 변경 감지는 파일 bytes hash로 하므로 BOM을 더하거나 빼는
  편집도 변경으로 봅니다.

## Migration

- 없습니다. 기존 파일은 그대로 읽고, BOM이 있는 파일은 다음 저장 때 BOM 없이 쓰입니다.

## 개정(2026-12-01, 교차 검토 보완)

- **결정 5: 컴포넌트 원본만 읽는 경로의 위치.** `component-source check`, `query components`, `query component <id>`(컴포넌트
  정의만 읽음, `component_source::read_library`·`project_library`)는 해석 오류에 파일·줄을 붙이지 않아 정상인 정의를 조회해도
  "알 수 없는 키: colour"만 냈습니다. 이제 `decode_named`가 다중 파일 reader와 같은 규칙으로 `components/<파일 이름>` 경로를
  붙입니다(`source_v4::project::locate_file_error`): 문법 오류(중복 키 등)는 그 줄·열과 `yaml-syntax` code, 모르는 키는 그 키
  이름이 파일에 한 번만 있으면 그 줄·열, UTF-8이 아닌 bytes는 첫 잘못된 byte 위치입니다. 다중 파일 reader의 컴포넌트 파일
  문법 오류도 같은 함수로 줄·열을 붙입니다. 시험은 `component_source::tests::component_only_reads_locate_errors_like_the_project_reader`.
- **결정 5: modifier·layout 안 오류.** node 항목 안 `modifiers`·`layout`에서 난 오류는 node 항목(`nodes`의 그 항목 줄)만
  가리켰고, modifier의 `kind` 오타(`knd`)는 node의 "필수 키 누락: kind"로 보고되어 그 node에 `kind: frame` 줄이 있는 사용자를
  헷갈리게 했습니다. 이제
  - 오류가 어느 modifier 항목·`layout`에서 났는지 그 부분만 다시 읽어 같은 오류인지로 정하고(`node::inner_place`, 오류 경로에서만),
    위치를 그 modifier 항목(`modifiers`의 i번째 `-` 줄)이나 그 longhand 키 줄로 옮기며 `modifier <번호>(<id>)`·`layout` 문맥을 붙입니다.
  - modifier에 `kind` 키가 없으면 모든 modifier 종류 키의 합집합에 없는 키를 먼저 모르는 키로 알립니다(`knd` 줄을 가리킴). 없으면
    `kind` 누락입니다.
  - 모르는 layout longhand(`row-gapp`)는 모르는 키 오류라 그 키 줄을 가리킵니다(전에는 "layout longhand가 아닙니다" 문장으로
    항목 줄).
  - 값 오류(`opacity: "abc"`, `enabled: "yes"`)는 그 modifier 항목 줄과 문맥입니다(값 줄까지는 정하지 않음). View 머리의 id 값
    오류가 `view` 키 줄을 가리키는 경우는 그대로입니다.
  시험은 `text_source_errors::modifier_and_layout_errors_point_inside_the_node_item`.
- **결정 1: 둘째 BOM.** 맨 앞 BOM은 하나만 건너뛰므로 BOM이 둘이면 첫 키가 "U+FEFF format"이 되어 보이지 않는 문자가 섞인 모르는
  키로만 보였습니다. 이제 모르는 키 이름이 U+FEFF로 시작하면 메시지에 "키 앞에 보이지 않는 BOM(U+FEFF)이 더 있습니다"를
  덧붙입니다(동작은 그대로 거부).
- **결정 6의 범위.** 충돌 표시 우선 알림은 목록·크기·UTF-8 단계를 통과해 내용을 읽은 파일에서만 합니다. 그 단계에서 읽기가
  실패하면(예: 큰 파일의 두 쪽이 같은 구간을 바꾼 병합으로 1 MiB를 넘음) 충돌 표시 검사 전에 그 오류(`file-too-large` 등)를
  냅니다. 큰 파일의 앞부분을 따로 읽어 표시를 찾는 일은 하지 않습니다(읽기 상한을 지키는 것이 우선). 결정 6의 "다른 원인
  대신"은 "내용을 읽은 뒤의 다른 원인 대신"으로 읽습니다. 명세 오류 표에도 같은 문장을 적었습니다.
- **Consequences의 `file-too-large` 범위.** "1 MiB 초과 원본은 Io(exit 74)에서 Invalid(exit 65)로 바뀌었습니다"는 처음에는 다중
  파일 reader에만 맞았습니다. 컴포넌트만 읽는 경로도 이제 같은 Invalid입니다(ADR-0148 교차 검토 보완). library export 읽기의
  `Corrupt`는 그대로입니다.
- **결정 7: Git에서 읽는 원본.** conflict 세션이 세 쪽 commit에서 읽는 원본 집합(`candidate::session::tree_sides`)과 HEAD 컴포넌트
  라이브러리(`saved_project::head`)는 blob만 있어 파일 경로를 받는 판정을 쓰지 않았습니다. exFAT에서 `git add -A`로 AppleDouble
  파일이 commit에 들어가면 작업 트리 읽기는 건너뛰고 이 두 경로는 UTF-8·해석 오류로 갈렸습니다(ADR-0153 결정 2의 "작업 트리 원본
  읽기와 같은 집합"과 다름, 코드로 확인). 이제 이름의 마지막 요소와 bytes로 같은 판정을 하는
  `source_file::is_apple_double_bytes`로 두 경로에서도 뺍니다. 새 프로젝트 기본 `.gitignore`에 `._*`를 더해 그런 파일이 commit에
  들어가지 않게 합니다(이미 있는 프로젝트의 `.gitignore`는 바꾸지 않음).

## 개정(2026-12-01, 텍스트 원본 후속: 오류 위치의 남은 한계와 `--source-span` 비용)

[ADR-0164](ADR-0164-text-source-io-limits-and-merge-followups.md) 결정 13·14입니다.

- **결정 5: library 파일의 최상위 키.** catalog·token·interface·Context 파일은 모듈마다 최상위 허용 키를 상수(`FILE_KEYS`)로
  두고, 읽기 검사(`fields`)와 오류 위치 찾기(`locate_error`의 허용 키)가 같은 상수를 씁니다. 그래서 최상위의 모르는 키가 안쪽
  정상 키와 이름이 같아도(token set 최상위 `name`과 `set.name`) 그 줄입니다. 고치기 전에는 허용 키를 넘기지 않아 줄 없이
  파일만 냈습니다. 시험 `text_source_errors::unknown_top_level_keys_in_library_files_point_at_the_key`(token·catalog). 컴포넌트
  정의 파일 몫은 컴포넌트 원본 작업이 맡습니다.
- **결정 5: 값 오류의 줄.** 앞 개정이 남긴 두 경우를 고칩니다. View 머리의 `id`·`root_frame`·`display_name` 값 오류는 `view` 줄이
  아니라 그 키 줄입니다(시험 `view_head_value_errors_point_at_the_key`). modifier 값 오류(`opacity: "abc"`, `enabled: "yes"`)는
  항목 줄이 아니라 그 값 줄입니다: 값 해석 오류 문장은 그 값을 담으므로, 문장에 낱말로 나오는 값을 가진 키가 그 modifier
  항목에 하나뿐이면 그 키입니다. 문장에 값이 없거나(hex 오류 등) 같은 낱말이 둘 이상이면 지금처럼 항목 줄입니다(시험
  `modifier_and_layout_errors_point_inside_the_node_item`의 값 오류 부분을 값 줄 기대로 바꿈).
- **결정 3: node 범위의 끝 줄.** 마지막 값이 block scalar면 내용 들여쓰기를 위치 tree가 주는 첫 내용 줄의 열로 정합니다. 표시가
  없으면 첫 내용 줄의 들여쓰기이고, 명시 들여쓰기 표시(`|2` 등)면 부모 + N입니다(scanner가 그 열에서 내용을 시작함). 그보다 덜
  들여쓴 `#` 줄은 주석이라 넣지 않습니다. 고치기 전에는 부모보다 더 들여쓴 줄을 모두 내용으로 봐 그런 주석 줄까지 범위에
  넣었습니다(점검 재현 8\~41, 기대 8\~40). 마지막 값이 여러 줄 따옴표 문자열이면 닫는 따옴표 줄까지 넣습니다(그 안의 `#`로
  시작하는 이어진 줄은 주석이 아니라 내용). block scalar 표시(`|`, `>`)는 키 줄이나 그 다음 줄에 올 수 있어, 키 줄부터 첫 내용
  줄 앞까지에서 주석을 뗀 마지막 공백 아닌 줄을 표시 줄로 봅니다(교차 검토가 찾은 회귀: 키 줄만 보면 다음 줄 표시를 놓쳐 내용
  안 `#` 줄을 뺐음). 시험 `span::tests::multi_line_scalars_end_at_their_last_content_line`. 명세 문장
  (`text-source-v4.md`의 node 범위 절) 정정은 명세 정합 작업이 맡습니다.
- **Performance: `--source-span`.** 디스크 node 줄 범위를 모든 파일의 위치 tree로 만들던 `--source-span`(CLI, MCP
  `document.source_span`)은 이제 node StableId의 정규 표기가 든 파일부터 읽습니다(`project::node_span`, 못 찾으면 나머지 파일).
  release 실측(View 50개·node 45,000개·48,711,346 bytes): 위치 찾기 단계가 816.8\~850.3 ms에서 23.1\~23.5 ms(중앙값)가 되고, CLI
  한 번이 2.8\~3.7초에서 1.6\~1.7초(load 36\~38, 번갈아 여섯 번)가 됩니다. 남은 시간은 열기와 같은 읽기 검증(`decode`, 약 1초)입니다.
  없는 node는 모든 파일을 읽어 이전과 같습니다. 모든 파일의 위치 표(`project::spans`)는 `open_dir`(제품 경로에서는 부르지
  않고 시험만 씀)가 그대로 만듭니다.
