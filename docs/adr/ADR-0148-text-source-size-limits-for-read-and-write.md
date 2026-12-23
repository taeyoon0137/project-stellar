# ADR-0148: 텍스트 원본 전체 크기·파일 수 한도를 성능 계약 규모에 맞추고, 쓰기도 읽기와 같은 한도로 검사한다

## Status

Accepted (2026-12-01). 저장 구조 점검(2026-12-01)에서 재현까지 마친 지적 S01·P00의 결정입니다. 결정 4(컴포넌트 원본 몫)는
같은 날 구현 검토에서 나온 지적(전체 한도만 올리면 컴포넌트만 읽는 경로가 실패하는 원본을 저장함)의 결정입니다.
[ADR-0077](ADR-0077-text-source-full-semantics-and-migration-registry.md) Security의 "다중 파일 원본 전체 읽기는 64 MiB, 파일
4,096개"를 대체합니다. ADR-0077 본문은 고치지 않고 개정 절에 이 ADR을 가리킵니다. 분할 배치는
[ADR-0147](ADR-0147-text-source-split-layout-parts-and-stable-names.md)입니다.

## Context

- 다중 파일 원본 읽기(`source_v4::project::read_dir`)는 `design/` 아래 모든 `.stellar.yaml`(기본값 세트 `style-defaults/`,
  추가 root 문서 `documents/` 포함)을 세어 전체 64 MiB, 파일 4,096개까지만 읽었습니다. 쓰기(encode, 원본 저장
  `session::commit_files`, export `write_new`)는 이 한도를 보지 않았습니다.
- 그래서 편집으로 원본이 한도를 넘어도 저장은 성공하고, 그 뒤 원본을 읽는 모든 경로(앱 열기, cache 다시 만들기, validate,
  clone 뒤 열기)가 실패했습니다. 점검에서 20만 node 문서를 저장하면 83 MB·파일 399개가 쓰이고 `cache rebuild`·`validate`가
  실패했고, 9만 2천 node 문서에 Frame 3,000개를 더해 저장하면 68,702,493 bytes가 되어 다시 열 수 없었습니다.
- 오류 문장은 남은 전체 예산을 파일 하나의 상한처럼 보여 줬습니다("파일 크기가 상한 278164 bytes를 넘습니다"). 저장소의
  파일 읽기 함수(`stellar_storage::source_file::read`)에 남은 예산을 상한으로 넘겼기 때문입니다.
- 아키텍처 §5.3은 활성 문서 노드 200,000개를 성능 보장 규모로 둡니다. 64 MiB는 기본 Frame(실측 약 961 bytes) 기준 약 7만
  node에서 닿아 이 규모와 맞지 않았습니다.
- 한도는 신뢰할 수 없는 저장소 입력에 대한 방어이기도 합니다(ADR-0077 Security, 보안 명세 §4). 파일 하나 1 MiB(parser 비용
  상한)는 그대로 둡니다.

## Decision

### 1. 한도 값

- 전체 크기 `MAX_PROJECT_BYTES` = 512 MiB(536,870,912 bytes), 파일 수 `MAX_PROJECT_FILES` = 32,768개. 둘 다 `design/` 아래
  모든 `.stellar.yaml`을 셉니다(읽기가 세는 범위 그대로). 파일 하나는 지금처럼 1 MiB(`MAX_INPUT_BYTES`)입니다.
- 근거(실측, 아래 Performance): 기본 node 크기는 Frame 약 961 bytes, Rectangle 약 450 bytes, 빈 Text 약 323 bytes, Fragment 약
  261 bytes입니다(이름 4자, 잰 네 종류). 그중 가장 큰 Frame만으로 만든 200,001 node 문서가 194,919,609 bytes(512 MiB의
  36.3%)·파일 803개였습니다. 남는 몫은 modifier·Text 내용·컴포넌트·기본값 세트·추가 root 문서 몫입니다. 파일 수는 ADR-0147
  배치(64 KiB 이상 Frame마다 파일, 묶음 평균 256 KiB)에서 이 문서가 803개이고, 문서 깊이 상한 64 안의 깊은 중첩이 작은 Frame
  파일을 많이 만드는 경우를 위해 40배 넘게 여유를 둡니다.

### 2. 쓰기는 읽기와 같은 한도를 쓰기 전에 검사한다

- `source_v4::project::check_write(design, files, removed)`가 쓰기 뒤 `read_dir`가 볼 원본을 셉니다: 새로 쓸 파일 전부와,
  디스크의 `.stellar.yaml` 가운데 이번에 쓰거나 지우지 않는 파일(기본값 세트, 첫 문서만 다루는 저장이 건드리지 않는 추가
  root 문서 등). 파일 수·전체 크기 한도를 넘거나 새 파일 하나가 1 MiB를 넘으면 오류이고 아무것도 쓰지 않습니다. symlink는
  읽기가 어차피 거부하므로 세지 않습니다.
- 원본 저장 `session::commit_files`(앱 창 저장, 엔진 session 저장, CLI·MCP 저장, 옛 배치 변환)는 저장 journal을 쓰기 전에,
  export `write_new`는 폴더를 만들기 전에 부릅니다. 저장 오류는 `SourceCommitError::Encode`이고 편집은 메모리와 복구본에
  남습니다. 새 오류 변형은 만들지 않았습니다(호출자의 기존 처리를 그대로 씀).

### 3. 읽기는 내용을 읽기 전에 한도를 검사하고 어느 한도인지 알린다

- `read_dir`는 먼저 파일 목록과 metadata 크기만 모아, 파일 하나가 1 MiB를 넘으면 그 경로와 크기를, 파일 수나 전체 크기가
  넘으면 그 합계와 상한을 알립니다. 넘는 폴더는 내용을 읽지 않습니다. 오류는 읽기 오류 위치 결정(ADR-0149 결정 5)에
  맞춰 `file-too-large` code의 Invalid이고, 그 파일(합계 한도면 목록 순서로 처음 넘긴 파일) 위치를 붙입니다. 목록은
  폴더마다 이름순이고 하위 폴더는 그 이름 자리에서 먼저 훑습니다(`x/` 안 파일이 `x.stellar.yaml`보다 앞). 두 결정을
  함께 통합하며 I/O 오류(`FileTooLarge`)에서 바꿨습니다. 쓰기 검사(`check_write`)도 같은 Invalid이고 합계 한도에는 위치가
  없습니다.
  - 문장 예는 Performance 절에 있습니다.
- 목록을 만든 뒤 파일이 커진 경우는 저장소 파일 읽기 함수가 남은 예산으로 다시 막습니다(그때도 그 파일의 `file-too-large`).

### 4. 컴포넌트 원본 몫은 컴포넌트만 읽는 경로의 한도를 그대로 쓴다

- `design/components/` 바로 아래 `.stellar.yaml`(컴포넌트 정의 파일)은 4,096개(`MAX_COMPONENT_FILES`), 합계 64 MiB
  (67,108,864 bytes, `MAX_COMPONENT_BYTES`)까지입니다. 전체 한도(결정 1) 안의 몫입니다. 정확히 상한이면 허용합니다.
- 이유: 컴포넌트 정의만 따로 읽는 함수가 있습니다. `component_source::read_project_library`·`project_source_index`와 HEAD
  컴포넌트 라이브러리 읽기(`saved_project::head`)입니다. 병합 적용(`ops::merge_apply`), 원본 비교(`ops::compare`), 원본 없는
  변환(`cache_convert`)과 원본 없는 저장 기준(`session`) 등이 이 함수들을 부릅니다. 이 함수들은 `components/` 바로 아래 파일만
  보고 `component_source`의 상수(4,096개, 64 MiB)로 막습니다. 전체 한도만 512 MiB로 올리면 전체 원본 읽기는 되지만 이 경로들은
  실패하는 원본을 저장할 수 있습니다.
- 그래서 `source_v4::project`의 `MAX_COMPONENT_FILES`·`MAX_COMPONENT_BYTES`는 `component_source`의 상수를 그대로 다시
  내보냅니다(값을 따로 두지 않음). `SourceSize`가 `components/` 바로 아래 파일의 수와 bytes를 따로 세고(`component_files`·
  `component_bytes`), `check`가 결정 1의 두 한도와 이 두 한도를 함께 봅니다. `read_dir`(내용을 읽기 전 목록 단계)와
  `check_write`(쓰기 전)가 같은 `SourceSize`를 씁니다. `components/` 아래 폴더 안의 파일은 컴포넌트 함수가 보지 않으므로 이
  몫에 넣지 않고 전체 몫에만 셉니다.
- 오류 문장 예: "컴포넌트 원본(components/) 크기 68157440 bytes가 컴포넌트 상한 67108864 bytes(64 MiB)를 넘습니다"(시험
  `component_sources_past_the_component_reader_limit_are_refused`).

## Alternatives

| 대안 | 판단 |
|---|---|
| 한도를 64 MiB로 두고 쓰기만 검사 | 다시 열 수 없는 원본은 막지만 성능 계약 규모(200,000 node)의 문서를 저장할 수 없습니다. 미선택 |
| 전체 한도 없애기(파일당 1 MiB만) | 신뢰할 수 없는 저장소가 파일 수로 메모리를 무한히 쓰게 할 수 있습니다. 미선택 |
| 프로젝트 전체 노드 1,000,000(§5.3)에 맞춰 1 GiB 이상 | §5.3 표는 "프로젝트 전체 노드 1,000,000"과 "활성 문서 노드 200,000"을 따로 둘 뿐, 두 값의 관계(예: 여러 문서에 나뉜 값인지)는 정하지 않습니다. 텍스트 원본은 열 때 `design/` 전체(추가 root 문서 포함)를 메모리에 읽는데, 이번에는 1,000,000 node 원본을 재지 않았습니다. 잰 규모(활성 문서 200,000 node)에 맞추고, 1,000,000 node 규모는 남은 위험(Consequences)으로 둡니다. 미선택 |
| encode 끝에서 encode 출력만 검사 | 기본값 세트·추가 root 문서처럼 encode가 만들지 않지만 읽기가 세는 파일을 빠뜨립니다. 저장 직전 디스크와 합쳐 셉니다. 미선택 |
| 한도 초과를 새 오류 변형(`SourceCommitError::TooLarge`)으로 | 호출자(앱 창 session, 엔진 session, CLI 저장, 옛 배치 변환)가 모두 변형을 나눠 처리해야 합니다. 오류 문장이 원인을 말하므로 기존 `Encode`로 둡니다. 미선택 |
| 컴포넌트만 읽는 경로의 한도(4,096개·64 MiB)를 전체 한도(512 MiB)까지 올리고 컴포넌트 몫은 따로 세지 않음(결정 4) | 그 상수는 병합 적용·원본 비교·HEAD 읽기·컴포넌트 CLI가 함께 쓰는 값이라, 올리면 그 경로들의 메모리 상한이 함께 8배가 됩니다. §5.3은 컴포넌트 정의의 수나 크기를 정하지 않고(표의 "활성 문서의 컴포넌트 인스턴스 50,000"은 문서 파일에 쓰는 인스턴스 node), 200,000 node 문서는 컴포넌트 몫과 상관없이 저장됩니다. 저장한 원본을 모든 경로가 다시 읽게 하는 목적은 같은 값을 쓰기에서 검사해 이룹니다. 미선택 |

## Consequences

- 장점: 저장이 성공한 원본은 같은 한도로 다시 읽힙니다. 전체 원본 읽기뿐 아니라 컴포넌트 정의만 읽는 경로(결정 4)도
  같습니다. 200,000 node 문서를 저장하고 다시 엽니다. 한도 초과 오류가 어느 한도인지(파일 하나·파일 수·전체 크기·컴포넌트
  몫)와 실제 값을 말합니다.
- 단점: 신뢰할 수 없는 저장소의 텍스트 원본이 읽기에서 최대 512 MiB를 메모리에 올릴 수 있습니다(파일당 parser 비용은 1 MiB
  상한 그대로). 저장마다 `design/` 폴더 목록과 metadata를 한 번 더 봅니다(내용은 읽지 않음). 컴포넌트 정의가 4,096개나
  64 MiB를 넘는 프로젝트는 전체가 512 MiB 안이어도 저장하지 못합니다.
- 남은 위험:
  - 프로젝트 전체 1,000,000 node(§5.3) 규모: 읽기는 추가 root 문서(`documents/`)까지 `design/` 전체를 한 번에 셉니다. 잰
    node 크기(Rectangle 문서 약 495 bytes/node, Frame 문서 약 975 bytes/node, Performance 표의 bytes ÷ node)로 어림하면 여러
    root 문서에 걸쳐 1,000,000 node에 가까운 프로젝트는 약 495\~975 MB라 512 MiB(약 537 MB)를 넘을 수 있고, 그러면 저장을
    거부합니다(편집은 메모리와 복구본에 남음). 이 규모는 재지 않았습니다.
  - 컴포넌트 원본을 직접 쓰는 경로(`component_source::create`·`add_frame`·`resize`·`edit_root`, CLI `component-source`)는
    `check_write`를 부르지 않습니다. `create`는 파일 수(4,096개)만 보고 bytes 합은 보지 않습니다. 그래서 이 경로로 컴포넌트
    몫이나 전체 한도를 넘게 쓰면 쓰기는 성공하고 그 뒤 원본 열기가 거부합니다. 이 결정 전에도 64 MiB 전체 한도와 컴포넌트
    한도로 같은 일이 있었습니다(회귀 아님). 컴포넌트 원본 쓰기 경로를 맡은 작업에서 같은 검사를 더합니다.

## Compatibility

- 파일 포맷은 바뀌지 않습니다. 이전 한도로 읽히던 원본은 모두 읽힙니다.
- 이전 버전 앱·CLI는 64 MiB·4,096개를 넘는 원본(이 결정으로 저장할 수 있게 된 문서)을 읽지 못합니다.
- 컴포넌트 몫(결정 4)도 이전 버전이 읽던 원본을 거부하지 않습니다. 이전 전체 한도(64 MiB·4,096개)가 컴포넌트 몫(64 MiB·
  4,096개)보다 크지 않아, 이전 전체 한도 안의 원본은 컴포넌트 몫 안입니다. 컴포넌트만 읽는 경로는 이전부터 같은 값으로
  막았습니다.
- 공개 API: `MAX_PROJECT_BYTES`·`MAX_PROJECT_FILES` 값이 바뀌었습니다. `SourceSize`(필드 `files`·`bytes`·`component_files`·
  `component_bytes`), `check_write`, 상수 `MAX_COMPONENT_FILES`·`MAX_COMPONENT_BYTES`(`component_source`의 crate 안 상수를 다시
  내보냄)를 더했습니다. CLI·MCP 출력 형식은 바뀌지 않습니다(오류 문장만 바뀜).

## Performance

같은 기계(Apple M3 Max, 메모리 36 GB, 다른 빌드가 함께 돌아 부하 있음)에서 release로 실행했습니다. 아래 표는 이
명령의 출력입니다.

```text
cargo test -p stellar-project --release --test text_project_layout measure_two_hundred_thousand_nodes -- --ignored --nocapture
```

View 하나, root 아래 묶음(Frame) 아래 잎 node인 200,001 node 문서 두 개를 encode해 디스크에 쓰고(`write_new`) 다시
읽었습니다(load average 30\~38, 코어 14개라 시간은 흔들림).

| 문서 | 파일 | 전체 bytes(512 MiB 대비) | encode | `read_dir` | decode |
|---|---:|---:|---:|---:|---:|
| Frame만(묶음 800개 × Frame 249개) | 803 | 194,919,609(36.3%) | 39,878 ms | 120 ms | 10,452 ms |
| Rectangle(묶음 400개 × Rectangle 499개) | 403 | 99,095,209(18.5%) | 21,025 ms | 36 ms | 8,086 ms |

- 프로세스 전체 최대 RSS는 약 1.41 GB였습니다(`/usr/bin/time -l`).
- 같은 시험을 고치기 전 binary로 실행하면 Frame 문서의 `read_dir`가 `Io(Custom { kind: FileTooLarge, error: TooLarge { limit:
  135220 } })`로 실패합니다. 저장은 되지만 다시 읽지 못하고, 숫자는 남은 예산입니다(지적 S01·P00 재현).
- 고친 뒤 오류 문장(시험에서 확인): "텍스트 원본 전체 크기 537919488 bytes가 전체 상한 536870912 bytes(512 MiB)를
  넘습니다", "pages/home/main.stellar.yaml: 파일 크기 1048577 bytes가 파일 하나의 상한 1048576 bytes(1 MiB)를 넘습니다".

## Security

- 보안 명세(`docs/spec/stellar-format-security.md`)의 텍스트 원본 한도 절에 값과 판정을 적었습니다(컴포넌트 몫 포함). 파일
  하나 1 MiB, 중첩 64, `$ref` 규칙은 그대로입니다. 읽기는 내용을 읽기 전에 목록 단계에서 한도를 판정하므로, 한도를 넘는
  폴더에서 512 MiB를 다 읽은 뒤 실패하지 않습니다. 목록은 파일 수 상한을 넘는 순간 멈춥니다.

## Migration

- 필요 없습니다. 이미 디스크에 64 MiB·4,096개를 넘게 써서 열 수 없던 원본은 512 MiB·32,768개 안이면 이제 열립니다.

## 개정(2026-12-01, 원본 저장 계획 경로의 쓰기 한도)

- 결정 2의 "원본 저장 `session::commit_files`(앱 창 저장, 엔진 session 저장, CLI·MCP 저장, 옛 배치 변환)": ADR-0150 뒤 앱 창
  자동 저장·CLI·MCP 쓰기·엔진 session 저장(`session::commit`)은 `plan_source_save` → `commit_source_plan`으로 씁니다.
  `commit_source_plan`도 저장 journal을 쓰기 전에 같은 한도를 검사합니다. 세는 파일은 저장 journal 변경의 쓰기(새 bytes
  크기)·지우기와 디스크에 남는 나머지 `.stellar.yaml`입니다(`project::check_write_sizes`). 의미가 같아 쓰지 않는 파일(손 편집
  보존, ADR-0150 결정 4)과 이 저장이 다루지 않는 컴포넌트·token 파일은 디스크 크기로 셉니다. `commit_files`는 옛 배치 변환,
  `text-source adopt`, asset 정리가 쓰고 같은 검사를 합니다.
- 결정 2의 "저장 오류는 `SourceCommitError::Encode`": 한도를 넘으면 그대로 `Encode`입니다. 디스크 목록을 읽지 못한 I/O
  오류(권한 등)는 원본으로 쓸 수 없는 의미가 아니라 쓰기 실패이므로 `SourceCommitError::Journal`의 `JournalError::Io`(그
  폴더 경로)로 분류합니다. CLI·MCP는 `SaveError::Write`, 엔진 session은 `TextSessionError::Journal`로 받습니다. 새 오류
  변형은 만들지 않았습니다.
- 시험: `text_project_layout::source_saves_past_the_read_limits_are_refused_before_writing`(전체 크기·파일 수·컴포넌트 몫을
  각각 넘김, 한도 안이면 씀, 목록 I/O 오류). `commit_source_plan`의 검사를 뺀 코드에서 이 시험이 실패함을 확인했습니다.

## 개정(2026-12-01, 통합 확인: conflict 세션의 세 쪽 읽기 상한)

- conflict 세션이 진행 중인 작업의 세 쪽 commit에서 원본을 읽는 경로(`candidate::session::read_side_files`, ADR-0153 결정 2)는
  한 쪽마다 `MAX_PROJECT_BYTES`, 전체(세 쪽과 줄 병합을 확인할 index blob, 같은 blob은 한 번)는 그 4배를 상한으로 씁니다. 이
  결정으로 `MAX_PROJECT_BYTES`가 512 MiB가 되어 전체 상한은 2 GiB입니다. 의도한 값으로 둡니다. 열 수 있는 원본(한 쪽 512 MiB
  까지)은 병합 세션도 열 수 있어야 하기 때문입니다. 이 경로는 세 쪽 원본을 한꺼번에 메모리에 두므로 한 쪽이 한도에 가까운
  프로젝트의 병합은 원본 bytes만 1.5 GiB 넘게 씁니다(blob 읽기 결과와 쪽별 사본이 따로 있어 최악은 그 두 배 가까이). 그런
  크기의 실제 병합은 재지 않았습니다.
- 같은 함수가 `cat-file --batch` 한 번의 출력 상한(`max_batch_bytes`)에도 `MAX_PROJECT_BYTES`를 써서, 한도가 오르며 batch 하나가
  512 MiB buffer와 그 복사본을 함께 잡을 수 있었습니다. batch 상한은 원본 한도와 관계가 없으므로 `BlobLimits::IN_MEMORY`와 같은
  64 MiB로 따로 둡니다. 읽을 수 있는 원본 범위는 그대로입니다.

## 개정(2026-12-01, 교차 검토 보완)

- **컴포넌트 원본 직접 쓰기(남은 위험 둘째 항목을 닫음).** `component_source::create`(새 파일)와 `add_frame`·`resize`·
  `edit_root`(같은 파일 다시 쓰기)는 이제 쓰기 전에 한도를 검사합니다(`check_write_limit`). 폴더가 프로젝트의
  `design/components`이면(그 위 프로젝트 root에 `stellar.yaml`, 컴포넌트 삭제와 같은 판정) 원본 저장과 같은
  `project::check_write_sizes`로 `design/` 전체(512 MiB·32,768개)와 컴포넌트 몫(64 MiB·4,096개)을, 프로젝트 밖 폴더면 컴포넌트
  몫만 셉니다. 같은 이름의 옛 파일은 새 크기로 셉니다. 넘으면 아무것도 쓰지 않고 `file-too-large` code의 Invalid(그
  `components/<파일>` 위치)입니다. 삭제는 크기를 줄이기만 하므로 검사하지 않습니다. 교차 검토 재현(합계가 상한보다 600 bytes
  작은 폴더에서 CLI `component-source create`가 성공하고 그 뒤 `validate`·`query`가 거부)은 이제 쓰기에서 거부됩니다. 시험은
  `component_source::tests::direct_component_writes_respect_the_project_read_limits`(전체 한도에 100 bytes 못 미친 프로젝트에서
  create·add_frame 거부와 파일 불변, 프로젝트 밖 폴더의 컴포넌트 몫)입니다. 디스크를 채우는 다른 원본은 sparse 파일이라
  시험이 빠릅니다.
- **컴포넌트만 읽는 경로의 한도 오류 분류.** 결정 4는 그 경로가 같은 값으로 막는다고만 적었고, 분류와 문장은 달랐습니다:
  1 MiB를 넘는 컴포넌트 파일은 `component-source check`·`query components`에서 I/O(`FileTooLarge`, exit 74, 경로·크기 없음)였고,
  합계 64 MiB를 넘는 폴더는 `query components`에서 같은 I/O, `component-source check`(`read_library`)에서는 합계 예산이 없어
  통과했습니다. 이제 `project_library`·`project_source_index`·`read_library`·`open` 모두 파일 하나 1 MiB 초과는 다중 파일
  reader와 같은 `file-too-large` Invalid(경로·크기·상한)이고, 합계 예산(64 MiB)에 걸리면 처음 넘긴 파일 위치와 합계·상한을 담은
  같은 code의 Invalid입니다. `read_library`도 64 MiB 합계를 적용합니다(프로젝트 읽기와 같은 컴포넌트 몫). 합계 판정은 읽는
  순서대로 넘긴 파일에서 합니다. 앞 파일의 ID 충돌이 뒤 파일의 크기 오류보다 먼저 보고되는 규칙(그 시험)은 그대로입니다.
- **conflict 세션 적용.** `merge-driver resolve --apply`의 쓰기(`candidate::apply::write_plan`)는 저장 journal을 바로 불러 한도를
  보지 않았습니다. 이제 쓰기 전에 대상 가운데 `design/` 아래 `.stellar.yaml`의 쓰기·지우기로 `check_write_sizes`를 부르고, 넘으면
  아무것도 쓰지 않고 `PlanError::Encode`(conflict는 unresolved 그대로)입니다. 일반 Git 병합 결과가 한도를 넘는 원본을 만드는
  경우는 막을 수 없고, 그 원본은 열기가 거부합니다(보안 명세 §4.1).
- **결정 3의 파일 수 문장.** 읽기 목록은 파일 수 상한을 넘는 순간 멈추므로 전체 개수를 모릅니다. 문장은 "텍스트 원본 파일
  수가 32769개 이상으로 상한 32768개를 넘습니다"이고 위치는 넘은 첫 파일입니다. 결정 3의 "그 합계와 상한"은 파일 수 한도에서는
  "넘은 첫 파일과 '상한+1개 이상'"으로 읽습니다. 쓰기 검사(`SourceSize::check`)는 전체를 세므로 실제 개수를 냅니다.

## 개정(2026-12-01, 텍스트 원본 후속: 1,000,000 node 규모와 목록 오류 분류)

- **전체 크기 한도(결정 1).** 512 MiB를 1 GiB(1,073,741,824 bytes)로 올립니다([ADR-0164](ADR-0164-text-source-io-limits-and-merge-followups.md)
  결정 2). 남은 위험 첫째 항목(프로젝트 전체 1,000,000 node 규모를 재지 않음)을 쟀습니다: §5.3의 프로젝트 규모 fixture(XVI.3.1
  `project-1m`, 문서 9개·1,000,000 node)는 텍스트 원본 716,096,461 bytes·파일 8,117개로 512 MiB 한도의 쓰기 검사가 저장을
  거부했습니다. 1 GiB에서는 66.7%이고, 그 한도에서 실제로 저장(`commit_files` 42.4초)하고 새 프로세스에서 다시 열어(18.9\~20.0초,
  최대 RSS 2.29\~2.32 GB) 아홉 문서의 의미가 같음을 확인했습니다(ADR-0164 결정 2). Alternatives의 "1 GiB 이상" 행은 측정이 없어
  고르지 않았던 것이고, 이 개정으로 바뀝니다. 파일 수(32,768개)·파일 하나(1 MiB)·컴포넌트 몫(64 MiB·4,096개)은 그대로입니다. 개정(conflict 세션의 세 쪽 읽기
  상한)의 한 쪽 상한·전체 4배도 함께 1 GiB·4 GiB가 됩니다. 그 세션의 최대 메모리는 세 쪽 해석이 정하고(원본 bytes의 약 16배,
  48.7 MB 원본에서 738\~809 MB), 한 쪽이 한도에 가까운 병합은 재지 않았습니다(ADR-0164 결정 7).
- **목록 오류 분류(개정 "원본 저장 계획 경로의 쓰기 한도").** 디스크 목록의 UTF-8이 아닌 파일 이름도 쓰기 실패
  (`SourceCommitError::Journal`, `JournalError::Io` `InvalidData`)로 분류합니다(ADR-0164 결정 1). 읽기의 같은 이름은 그대로
  원본 오류(Invalid)입니다. macOS APFS는 그런 이름을 만들지 않아 그 시험은 이름을 만들 수 있는 파일 시스템에서만 확인합니다.
