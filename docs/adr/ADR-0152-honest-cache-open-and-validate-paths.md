# ADR-0152: cache가 없거나 깨져도 원본으로 열고, 원본이 깨졌으면 성공으로 보고하지 않는다

## Status

Accepted (2026-12-01). cache·열기·검증 경로를 점검한 결과를 고치면서 정했습니다. ADR-0059 결정 3("cache는 언제든 지우고
텍스트에서 다시 만들 수 있다", Security "cache 손상은 다시 만드는 것으로 복구")을 실제 동작으로 맞춥니다. ADR-0088
결정 4, ADR-0113 결정 1, ADR-0122 결정 4에 개정 절을 더합니다. 보호 경로 `crates/storage`의 저장 journal(남은 거래 목록·
보존 거래 정리)을 바꿉니다.

## Context

점검 결과는 다음과 같습니다. 고치기 전 코드(f678705f)에서 고정 프로젝트 `crates/runtime/tests/fixtures/window-session-project`
사본과 CLI·시험으로 다시 확인했습니다. 중단된 저장의 섞인 읽기는 점검의 재현(저장 중 프로세스 종료)과 코드 판독이 근거입니다.

- 원본이 멀쩡한데 로컬 cache 하나가 깨지면 열기가 막혔습니다. current pointer에 쓰레기 값, chunk 파일 하나 삭제,
  manifest 끝에 1 byte 추가는 `stellar query`·`stellar validate`가 exit 65였고, chunk 가운데 byte 하나를 뒤집으면 문서
  읽기가 실패했습니다. `stellar cache rebuild`는 pointer 손상에서 오류로 끝나고, 나머지에서는 stamp만 보고 "fresh"라며
  아무것도 하지 않았습니다. stamp를 지워 다시 만들게 해도 새 generation이 손상 chunk를 검증 없이 그대로 가리켰고, cache를
  지우고 다시 만들면 같은 hash 자리의 손상 파일 때문에 "불변성 위반"으로 실패했습니다. 사용자는 `.stellar/cache`를 손으로
  지워야만 다시 열 수 있었습니다.
- `.stellar/cache`는 Git 밖이라 clone 직후와 CI에는 cache가 없습니다. 이때 원본이 깨져 있으면(값 오류, 64 MiB 초과)
  `open_snapshot`은 문서 목록이 빈 채로 성공했고, `validate`·`ci`는 통과, `diagnose`·`query project`·`inspect --structure`는
  문서 0개를 진단 없이 냈습니다. `semantic-diff`·`semantic-merge`·`diff-summary`는 깨진 쪽을 빈 프로젝트로 읽어 문서 전체
  삭제를 깨끗한 결과로 냈습니다.
- `design/document.stellar.yaml`만 사라지면 남은 `pages/` 등 원본을 읽지 않고 원본 없는 프로젝트로 보았습니다. cache가
  있으면 낡은 cache를 원본처럼 읽었습니다.
- `text-source check-project`와 `query --source-span`은 열기와 다른 원본 집합을 읽어, 기본값 세트 파일
  (`design/style-defaults/`)이 있으면 "모르는 파일"로 실패했고 추가 root 문서는 검사하지 않았습니다.
- 저장 journal 복구는 앱 창 열기와 다음 저장 시작에서만 일어났습니다. CLI·MCP·semantic Git 읽기는 중단된 여러 파일 저장의
  섞인 원본을 정상 revision으로 읽었고, 다음 쓰기는 그 사이 복구 때문에 엉뚱한 `concurrent-write`로 한 번 실패했습니다.
  복구가 판정하지 못해 보존한 거래(`quarantine-<id>`)는 아무도 알리지 않았고 정리하는 길도 없었습니다.
- cache 없는 앱 창 열기는 방금 읽은 원본을 저장 경로 전체(원본 인코딩·검증 decode·journal 비교)로 다시 썼습니다. 고치기
  전 측정에서 50k node 원본의 cache 없는 열기가 7\~18초였고(Performance), 손으로 쓴 원본의 같은 뜻 다른 표기
  (`visible: true`)를 열기만 해도 `visible: "true"`로 바꿔 썼습니다.

## Decision

### 1. 원본이 있는 프로젝트의 cache 손상은 cache가 없는 것으로 다룬다

- 관찰(`document_io::session::observe`)은 원본이 있으면 읽을 수 없는 current pointer를 오류로 올리지 않고 cache가 없는
  것으로 봅니다(계획 `FromText`, 이유는 `DiskSource::cache_damage`). 원본이 없는 chunk 프로젝트는 cache가 유일한 원본이라
  지금처럼 오류입니다.
- `open_snapshot`은 원본이 있으면(읽을 수 없어도) generation·manifest·DocumentManifest chunk를 열지 못할 때 cache 없이
  원본에서 읽습니다. 문서를 읽다가 chunk 손상을 만나면 열 때 메모리로 읽은 원본을 해석해 그 문서를 돌려줍니다(같은
  snapshot 안에서 섞이지 않음). 둘 다 `cache-damaged` 경고를 남깁니다(`ProjectSnapshot::issues`).
- 앱 창 열기(`ReadMode::Open`)도 Cache·Forward 계획에서 cache를 읽을 수 없으면 원본에서 읽고, 열기 맞춤 쓰기(결정 6)가
  cache를 새로 씁니다(`ProjectWindowSession::cache_damage`). Forward 계획의 cache에만 있던 편집은 읽을 수 없으므로 잃습니다.
- 다시 불러오기·외부 변경 반영(`ReadMode::Reload`)은 맞춤 쓰기를 다음 저장에 미루므로(ADR-0088 결정 4) 저장 base로 삼을
  cache가 필요합니다. 그래서 cache를 읽을 수 없으면 지금처럼 반영하지 않습니다(UX.4.4). 다시 열면 고쳐집니다.

### 2. cache 다시 만들기는 손상 chunk를 검증 없이 이어 쓰지 않고, 손상 파일은 격리한다

- `stellar cache rebuild`는 stamp가 짝이어도 current generation의 모든 chunk를 읽어 검증한 뒤에만 "fresh"라고 답합니다
  (`stellar_project::cache::verify_current_cache`). 검증이 실패하면 원본에서 다시 만듭니다.
- 원본에서 cache를 만들 때(`plan_text_cache`·`write_text_cache`, rebuild·앱 창 열기·Git snapshot 공용) 옛 generation의 chunk를
  재사용 판단에 쓰지 않고 모든 chunk를 쓰기 계획에 둡니다. 이미 있는 object는 chunk store가 bytes를 비교해 재사용하므로,
  손상 object를 가리키는 새 generation은 생기지 않습니다. 옛 current pointer가 읽히면 쓰기 직전 base 확인에 쓰고, 그
  manifest가 읽히면 다음 번호를 씁니다. 그 manifest가 이미 같은 chunk 집합·root 문서·schema이면 새 generation을 쓰지 않고
  chunk 파일만 검증·복구한 뒤 stamp를 맞춥니다(generation 번호가 의미 변화 없이 늘지 않음).
- 같은 hash 자리에 손상 파일(주소와 내용이 맞지 않는 chunk·manifest, 읽을 수 없는 current pointer)이 있으면 덮어쓰지 않고
  `.stellar/cache/quarantine/`으로 옮긴 뒤 씁니다(기술 아키텍처 §22.4 손상 데이터 보존). 같은 payload의 다른 kind chunk처럼
  그 파일이 온전하면 격리하지 않고 오류입니다. chunk store의 `write_chunk`는 지금처럼 기존 파일을 고치지 않습니다(격리는
  cache를 다시 만드는 경로만 합니다).
- 격리 파일 이름은 원래 cache 상대 경로와 격리 시각이고, `stellar cache gc`가 보존 정책의 유예 시간(`grace_period_seconds`)이
  지난 것을 지웁니다. `stellar cache status`가 격리 파일 수를 보고합니다.

### 3. 원본을 읽을 수 없는 snapshot을 "문서 0개"로 보고하지 않는다

`ProjectSnapshot::issues`는 프로젝트를 연 일의 진단입니다.

| code | 심각도 | 뜻 |
|---|---|---|
| `source-unreadable` | 오류 | 원본을 읽거나 해석할 수 없음(파일·줄·열이 있으면 함께) |
| `cache-damaged` | 경고 | cache를 읽을 수 없어 원본에서 읽음 |
| `save-quarantined` | 경고 | 중단된 저장 복구가 판정하지 못한 대상을 남기고 거래를 보존함 |
| `save-recovered` | 정보 | 중단된 저장을 정해진 방향으로 맞춤 |

- `validate`는 오류 진단을 오류 수에 넣어 실패하고, 결과에 `issues`를 싣습니다. `ci`의 validation 검사도 실패합니다.
- `diagnose`·`query project`·`inspect --structure`와 MCP 검증·진단·프로젝트 구조는 결과에 같은 `issues`를 싣습니다(명령
  자체는 성공). MCP 검증의 `valid`도 오류 진단이 있으면 `false`입니다.
- `semantic-diff`·`semantic-merge`·`diff-summary`는 원본을 읽을 수 없는 입력을 `source-unreadable` 오류(exit 65)로 끝냅니다.

### 4. 문서 파일 없이 문서 원본 파일이 있으면 오류다

`read_source`는 `design/document.stellar.yaml`이 없을 때 컴포넌트·token 원본(`components/`·`tokens/`)과 기본값 세트 파일이
아닌 `.stellar.yaml`(`pages/`, `assets/catalog.stellar.yaml`, Context 파일, 추가 root 문서 등)이 있으면 오류입니다. 이 오류는
관찰을 거쳐 `source-unreadable`이 됩니다. 컴포넌트 원본만 있는 chunk 프로젝트는 지금처럼 원본 없는 프로젝트입니다.

### 5. 읽기는 중단된 저장을 먼저 복구하고 그 결과를 알린다

- 관찰은 원본을 읽기 전에 `.stellar/journal`에 남은 거래(`tx-<id>`)가 있으면 복구합니다(`stellar_storage::journal::has_pending`
  으로 잠금 없이 확인한 뒤 `recover`). 다른 저장이 journal을 잡고 있으면 최대 5초 기다리고, 그래도 끝나지 않거나 복구가
  실패하면 반쯤 쓴 원본을 읽지 않고 오류입니다(CLI `save-in-progress` exit 69, `save-recovery` exit 65).
- 복구 결과는 `DiskSource::recovered`로 돌려주고, snapshot `issues`(위 표)와 앱 창 `recovered_saves`, `stellar cache status`의
  `recovered`가 알립니다. 복구 뒤 원본을 읽을 수 없어도 그 복구 결과를 버리지 않습니다(`session::observe_reporting`이 오류와
  함께 돌려주고 snapshot `issues`가 `source-unreadable`과 함께 싣습니다). 앱 창 열기의 별도 복구 호출은 없앴습니다(관찰이 함).
- 보존한 거래는 `stellar cache status`의 `journal_quarantine`이 보이고, `stellar cache clean-journal <프로젝트>`가 목록을 보이며
  `<거래 ID>...`나 `--all`을 주면 지웁니다(`journal::quarantined`·`journal::remove_quarantined`, journal 잠금 안). 원본과 cache는
  바꾸지 않습니다.

### 6. 원본에서 읽은 앱 창 열기는 원본을 다시 쓰지 않고 cache만 만든다

- 열기(`ReadMode::Open`)가 원본에서 읽으면 옛 cache 문서를 읽지 않습니다. 열기 맞춤 쓰기는 저장 경로 대신 결정 2의
  `plan_text_cache`·`write_text_cache`로 작업 문서(아직 편집 전)와 원본의 추가 root 문서·이미지 record에서 cache generation과
  stamp만 씁니다. 원본은 방금 읽은 bytes 그대로라 인코딩·journal 비교를 하지 않고, 손으로 쓴 같은 뜻의 다른 표기도 바꾸지
  않습니다.
- 공용 저장 잠금 안에서 current pointer가 읽을 때와 같을 때만 씁니다(그 사이 다른 writer가 쓴 cache를 덮지 않음). 앱 창
  writer 기록(ADR-0083 결정 2)은 pointer를 바꾸기 전에 남깁니다. 실패하면 읽을 수 있는 옛 cache를 base로 읽어 두고 다음
  저장이 저장 경로로 맞춥니다.
- 추가 root 문서도 원본에서 cache에 담으므로, 원본이 앞선 열기 뒤 cache의 추가 문서가 낡은 채 stamp만 맞춰지는 일이
  없습니다.

### 7. 원본 검사 명령은 열기와 같은 원본 집합을 읽는다

`text-source check-project`와 `query <design> --source-span`은 `session::read_source_dir`(기본값 세트 파일 제외)와
`session::decode_source`(추가 root 문서 검사 포함)를 씁니다.

## Alternatives

| 대안 | 판단 |
|---|---|
| 열 때마다 cache의 모든 chunk를 검증 | 부분 로딩(V.6.6)을 없애 큰 문서 열기 예산을 넘습니다. 손상은 읽을 때 만나면 원본으로 대신 읽는 것으로 충분합니다. 미선택 |
| `write_chunk`가 손상 기존 파일을 항상 격리하고 다시 씀 | 저장소의 불변성 규칙(V.2.4, 기존 파일을 고치지 않음)과 그 시험을 바꾸고, 원본 없는 chunk 프로젝트 저장에도 영향이 갑니다. cache를 원본에서 다시 만드는 경로만 격리합니다. 미선택 |
| 손상 파일을 지움 | §22.4 손상 데이터 보존과 어긋나고 원인 조사 자료가 사라집니다. 미선택 |
| 다시 불러오기·외부 변경 반영도 원본으로 대신 읽고 즉시 cache를 다시 만듦 | document thread에서 쓰지 않는다는 원칙(기술 아키텍처 §6.4, ADR-0088 결정 4)과 깨진 외부 변경은 반영하지 않는다는 UX.4.4와 어긋납니다. 다시 열기가 고칩니다. 미선택 |
| journal이 잡혀 있으면 기다리지 않고 바로 읽기 | 진행 중 저장의 반쯤 쓴 파일을 읽습니다. 짧게 기다린 뒤 오류로 알립니다. 미선택 |
| 원본 진단을 문서 진단(`document-load`)에 섞음 | 문서 목록이 빈 경우(cache 없음) 담을 곳이 없습니다. 프로젝트 수준 `issues`로 둡니다. 미선택 |

## Consequences

- 장점
  - cache는 실제로 언제 지워지거나 깨져도 되는 사본이 됩니다. 사용자가 `.stellar/cache`를 손으로 지울 일이 없습니다.
  - cache가 있든 없든 같은 원본에 같은 판정을 냅니다. clone 직후 CI가 깨진 원본을 통과시키지 않습니다.
  - 중단된 저장 뒤 CLI·MCP 읽기가 섞인 원본을 보지 않고, 보존한 거래를 알리고 정리할 수 있습니다.
  - cache 없는 앱 창 열기가 원본을 다시 쓰지 않아 빨라지고, 손으로 쓴 원본을 바꾸지 않습니다.
- 단점
  - `stellar cache rebuild`의 "fresh" 판정은 cache 전체를 읽습니다(측정은 Performance).
  - 원본에서 cache를 만들 때 이미 있는 chunk도 bytes를 비교하므로, cache가 이미 있는 원본 앞섬 열기(Git pull 뒤)는 그 chunk를
    한 번 더 읽습니다.
  - CLI·MCP 쓰기(`ops::snapshot::save`)는 base chunk를 검증하지 않습니다. 손상 chunk와 같은 hash로 다시 직렬화된 chunk는 계속
    그 object를 가리킬 수 있습니다. 읽기는 원본으로 대신 읽고 `stellar cache rebuild`나 다음 앱 창 열기가 고칩니다.
  - 읽을 수 없는 current pointer 위의 CLI·MCP 쓰기는 지금처럼 거부됩니다(쓰기 경로는 이 결정 밖). `stellar cache rebuild`가
    pointer를 격리하고 고칩니다.

## Compatibility

- 저장 형식(원본·chunk·manifest·stamp·journal manifest)은 바꾸지 않습니다. 새 로컬 폴더 `.stellar/cache/quarantine/`은 Git 밖
  cache 안이고(`.stellar/cache/.gitignore`), 옛 버전은 이 폴더를 모릅니다(읽지 않음).
- CLI 결과에 필드가 더해집니다: `validate`·`diagnose`·`query project`·`inspect --structure`의 `issues`, `cache status`의
  `cache_damage`·`cache_quarantine`·`journal_quarantine`·`recovered`, `cache gc`의 `quarantine_deleted`. 새 명령
  `cache clean-journal`. 새 오류 code `source-unreadable`·`save-in-progress`·`save-recovery`. MCP 검증·진단 page header와
  프로젝트 구조에 `issues`가 더해집니다.
- 공개 Rust API: `ObserveError::Journal`, `DiskSource::{cache_damage, recovered}`, `OpenError::Journal`,
  `CompareError::Source`, `ValidationReport::issues`, `ProjectStructure::issues`, `SnapshotDiagnostics::issues`,
  `GcReport::quarantine_deleted`, `WindowSessionLoadError::Journal`가 더해집니다.

## Performance

같은 기계에서 release로 고치기 전(f678705f)과 후를 번갈아 쟀습니다. 다른 작업 11개가 동시에 빌드하던 때라 흔들림이 큽니다.
그래서 여러 번 잰 p50 값을 모두 적습니다(ms).

| 측정 | node 수 | 고치기 전 | 고친 뒤 |
|---|---|---|---|
| cache 없는 앱 창 열기(`measure_open_without_cache`, 4회 각 p50) | 1,011 | 565, 1086, 989, 367 | 788, 494, 141, 96 |
| 같음 | 10,101 | 5025, 1962, 1495, 2863 | 833, 819, 1181, 886 |
| 같음 | 50,201 | 18017, 8801, 7340, 15563 | 2281, 2185, 4652, 4803 |
| cache가 있고 원본이 앞선 열기(`measure_text_source_open_and_save`의 from_text_open) | 10,101 | 2494 | 664 |
| 같음 | 50,201 | 21378 | 4201 |
| 짝인 cache의 `rebuild_from_text`(fresh 판정, 4회 각 p50) | 50,201 | 252, 175, 152, 466 | 195, 192, 630, 652 |

- cache 없는 열기와 원본이 앞선 열기는 원본 인코딩·검증 decode·journal 비교와 옛 cache 문서 읽기가 빠져 4\~5배 빨라졌습니다.
- `stellar cache rebuild`의 fresh 판정은 이제 모든 chunk를 읽어 검증하므로 50k node cache에서 수백 ms가 더 듭니다(명시적인
  복구 명령이라 받아들입니다).
- 원본 진단 확인과 남은 거래 확인(`journal::has_pending`, 폴더 하나 읽기)은 읽기 경로에 거의 비용을 더하지 않습니다. 짝인
  cache의 열기(Cache 계획)는 바뀌지 않았습니다.

명령:

```text
cargo test -p stellar-runtime --release --lib window_session::source_bench::measure_open_without_cache -- --ignored --nocapture
cargo test -p stellar-runtime --release --lib window_session::source_bench::measure_text_source_open_and_save -- --ignored --nocapture
```

## Security

- 격리는 cache 폴더 안 파일만 옮기고(`.stellar/cache` 밖 경로는 거부), symlink는 따르지 않고 링크 자체를 옮깁니다. 격리
  폴더가 디렉터리가 아니면 거부합니다.
- 보존 거래 정리는 거래 ID 형식(`[0-9a-f-]`)만 받고 journal 잠금 안에서 `quarantine-<id>` 디렉터리만 지웁니다.

## Migration

기존 데이터 이전은 없습니다. 이미 손상된 cache는 다음 열기나 `stellar cache rebuild`가 고칩니다.
