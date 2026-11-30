# ADR-0148: 텍스트 원본 전체 크기·파일 수 한도를 성능 계약 규모에 맞추고, 쓰기도 읽기와 같은 한도로 검사한다

## Status

Accepted (2026-12-01). 저장 구조 점검(2026-12-01)에서 재현까지 마친 지적 S01·P00의 결정입니다.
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
  넘으면 그 합계와 상한을 알립니다. 넘는 폴더는 내용을 읽지 않습니다. 오류는 지금처럼 I/O 오류(`FileTooLarge`)입니다.
  - 문장 예는 Performance 절에 있습니다.
- 목록을 만든 뒤 파일이 커진 경우는 저장소 파일 읽기 함수가 남은 예산으로 다시 막습니다(그때 문장은 저장소의 것).

## Alternatives

| 대안 | 판단 |
|---|---|
| 한도를 64 MiB로 두고 쓰기만 검사 | 다시 열 수 없는 원본은 막지만 성능 계약 규모(200,000 node)의 문서를 저장할 수 없습니다. 미선택 |
| 전체 한도 없애기(파일당 1 MiB만) | 신뢰할 수 없는 저장소가 파일 수로 메모리를 무한히 쓰게 할 수 있습니다. 미선택 |
| 프로젝트 전체 노드 1,000,000(§5.3)에 맞춰 1 GiB 이상 | §5.3의 프로젝트 전체 규모는 동시에 열린 여러 문서에 걸친 값이고, 텍스트 원본은 열 때 전부 메모리에 읽습니다. 활성 문서 규모에 맞춥니다. 미선택 |
| encode 끝에서 encode 출력만 검사 | 기본값 세트·추가 root 문서처럼 encode가 만들지 않지만 읽기가 세는 파일을 빠뜨립니다. 저장 직전 디스크와 합쳐 셉니다. 미선택 |
| 한도 초과를 새 오류 변형(`SourceCommitError::TooLarge`)으로 | 호출자(앱 창 session, 엔진 session, CLI 저장, 옛 배치 변환)가 모두 변형을 나눠 처리해야 합니다. 오류 문장이 원인을 말하므로 기존 `Encode`로 둡니다. 미선택 |

## Consequences

- 장점: 저장이 성공한 원본은 같은 한도로 다시 읽힙니다. 200,000 node 문서를 저장하고 다시 엽니다. 한도 초과 오류가 어느
  한도인지(파일 하나·파일 수·전체 크기)와 실제 값을 말합니다.
- 단점: 신뢰할 수 없는 저장소의 텍스트 원본이 읽기에서 최대 512 MiB를 메모리에 올릴 수 있습니다(파일당 parser 비용은 1 MiB
  상한 그대로). 저장마다 `design/` 폴더 목록과 metadata를 한 번 더 봅니다(내용은 읽지 않음).

## Compatibility

- 파일 포맷은 바뀌지 않습니다. 이전 한도로 읽히던 원본은 모두 읽힙니다.
- 이전 버전 앱·CLI는 64 MiB·4,096개를 넘는 원본(이 결정으로 저장할 수 있게 된 문서)을 읽지 못합니다.
- 공개 API: `MAX_PROJECT_BYTES`·`MAX_PROJECT_FILES` 값이 바뀌고 `SourceSize`·`check_write`를 더했습니다. CLI·MCP 출력 형식은
  바뀌지 않습니다(오류 문장만 바뀜).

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

- 보안 명세(`docs/spec/stellar-format-security.md`)의 텍스트 원본 한도 절에 값과 판정을 적었습니다. 파일 하나 1 MiB, 중첩
  64, `$ref` 규칙은 그대로입니다. 읽기는 내용을 읽기 전에 목록 단계에서 한도를 판정하므로, 한도를 넘는 폴더에서 512 MiB를
  다 읽은 뒤 실패하지 않습니다. 목록은 파일 수 상한을 넘는 순간 멈춥니다.

## Migration

- 필요 없습니다. 이미 디스크에 64 MiB·4,096개를 넘게 써서 열 수 없던 원본은 512 MiB·32,768개 안이면 이제 열립니다.
