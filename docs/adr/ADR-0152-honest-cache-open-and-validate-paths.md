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
  것으로 봅니다(계획 `FromText`, 이유는 `DiskSource::cache_damage`). 다만 cache가 원본보다 앞섰으면 그렇게 보지 않습니다
  (아래 "읽을 수 없는 current pointer" 항목). 원본이 없는 chunk 프로젝트는 cache가 유일한 원본이라 지금처럼 오류입니다.
- `open_snapshot`은 원본이 있으면(읽을 수 없어도) generation·manifest·DocumentManifest chunk를 열지 못할 때 cache 없이
  원본에서 읽습니다. cache와 원본이 짝인(Cache 계획) snapshot이 문서를 읽다가 chunk 손상을 만나면 열 때 메모리로 읽은
  원본을 해석해 그 문서를 돌려줍니다(같은 의미라 같은 snapshot 안에서 섞이지 않음). 둘 다 `cache-damaged` 경고를 남깁니다
  (`ProjectSnapshot::issues`).
- cache가 원본보다 앞서면(Forward 계획: 원본을 쓰지 않은 저장으로 원본에 없는 편집이 cache에만 있음. 원본 전환에 실패한
  앱 창의 chunk 전용 저장이나 이전 판이 남긴 cache, 끝의 통합 확인 개정 절) 원본은 최신 상태가 아니므로 원본으로 대신 읽지 않습니다. 원본으로 대신 읽으면 그 편집이 결과에서 빠지고, 그 snapshot 위의 쓰기가
  편집을 지우며, 손상 문서만 원본으로 읽으면 같은 snapshot 안에서 cache revision과 원본의 옛 내용이 섞이기 때문입니다.
  - generation·manifest·DocumentManifest chunk를 열 수 없으면 열기가 `cache-ahead` 오류(exit 65)입니다
    (`OpenError::CacheAhead`).
  - 문서를 읽다가 chunk 손상을 만나면 손상되거나 없는 chunk만, 원본을 cache와 같은 방법으로 직렬화해 같은 주소(payload
    hash·kind)로 나오는 chunk로 대신 읽습니다(`stellar_project::cache::load_document_with_source_chunks`). chunk는
    content-addressed라 같은 주소의 bytes는 손상 전 cache chunk와 같고, 결과는 cache revision 그대로입니다(`cache-damaged`
    경고). 같은 주소가 원본에 없으면(cache에만 있는 편집을 담은 chunk) 그 문서 읽기는 오류입니다.
- 앱 창 열기(`ReadMode::Open`)도 Cache 계획에서 cache를 읽을 수 없으면 원본에서 읽고, 열기 맞춤 쓰기(결정 6)가 cache를
  새로 씁니다(`ProjectWindowSession::cache_damage`). Forward 계획이면 원본으로 대신 열지 않고, 저장 잠금 안에서
  `stellar cache rebuild`와 같은 고치기(결정 2)를 한 뒤 다시 읽습니다. 잠금은 다른 writer(다른 창의 자동 저장, CLI·에이전트
  쓰기)가 끝나기를 최대 2초 기다립니다.
  - 원본에서 똑같이 만들 수 없다고 확인되면 열지 않습니다(`WindowSessionLoadError::CacheAhead`). 이때만 원본에서 다시 만들어
    cache에만 있는 편집을 버리는 길(`stellar cache rebuild --discard-cache-edits`)을 한 번 안내하고, 그 선택은 사용자가
    합니다.
  - 그 사이에도 잠금을 잡지 못하거나 고치는 일 자체가 실패하면(잠금 폴더·cache 쓰기 오류) 고칠 수 없다고 확인한 것이
    아니므로 `WindowSessionLoadError::CacheRepair`입니다. 편집은 그대로이고, 원인이 풀린 뒤 다시 열거나 `stellar cache
    rebuild`를 하라고 안내합니다. 편집을 버리는 길은 안내하지 않습니다.
- 읽을 수 없는 current pointer: 원본이 stamp의 원본 digest와 같고, stamp가 가리키는 manifest보다 generation 번호가 큰 이
  프로젝트의 manifest가 cache에 남아 있으면 cache가 원본보다 앞선 것입니다(`stellar_project::cache::generations_after_stamp`).
  원본이 stamp와 같다는 것은 그 뒤 원본이 바뀌지 않았다는 뜻이고, stamp를 함께 맞추는 쓰기(원본에서 cache를 만드는
  쓰기, CLI·MCP 쓰기, 앱 창 저장)는 base generation 없이 쓸 때도 남은 manifest보다 큰 번호를 쓰므로(결정 2,
  `stellar_project::cache::number_after_leftovers`) stamp보다 번호가 큰 manifest는 stamp를 맞추지 않는 cache 전용
  쓰기(원본 전환에 실패한 앱 창의 chunk 전용 저장, ADR-0151 이전 판 CLI·MCP)가 남긴 것이기 때문입니다. 이때 관찰은 current 없는 `Forward` 계획을 고르고(`DiskSource::cache_damage`에 판단 근거), 읽는 쪽은
  위 Forward 규칙대로 원본으로 대신 읽지 않습니다(`open_snapshot`은 `cache-ahead`). 고치기(결정 2)가 pointer를 그 편집을
  담은 generation으로 되돌립니다.
  - 원본이 stamp와 다르거나(원본이 앞섬), stamp보다 새 manifest가 없으면(cache가 원본과 짝) 지금처럼 원본에서 읽고
    고치기는 원본에서 cache를 만듭니다. 잃는 편집이 없습니다.
  - stamp가 가리키는 manifest도 읽을 수 없으면 번호를 비교할 수 없어 원본에서 읽습니다(`cache_damage`에 "판단할 수
    없습니다"를 적음). pointer와 그 manifest가 함께 손상된 경우입니다.
  - stamp가 없으면 지금처럼 원본에서 읽습니다. stamp는 원본과 generation의 짝을 남기는 유일한 기록이라, 없으면 남은
    manifest가 원본보다 새 편집인지 옛 상태인지 가릴 수 없습니다. 예를 들어 Git으로 옛 commit을 checkout한 뒤에는 cache의
    번호 큰 manifest가 원본보다 옛 것이 아니라 다른 commit의 것입니다. 이 경우를 앞선 cache로 보면 정상 열기를 막습니다.
- 다시 불러오기·외부 변경 반영(`ReadMode::Reload`)은 맞춤 쓰기를 다음 저장에 미루므로(ADR-0088 결정 4) 저장 base로 삼을
  cache가 필요합니다. 그래서 cache를 읽을 수 없으면 지금처럼 반영하지 않습니다(UX.4.4). 다시 열면 고쳐집니다.

### 2. cache 다시 만들기는 손상 chunk를 검증 없이 이어 쓰지 않고, 손상 파일은 격리한다

- `stellar cache rebuild`는 stamp가 짝이어도 current generation의 모든 chunk를 읽어 검증한 뒤에만 "fresh"라고 답합니다
  (`stellar_project::cache::inspect_current_cache`). 검증이 실패하면 계획에 따라 다릅니다.
  - Cache 계획(원본과 짝): 원본에서 다시 만듭니다. cache와 원본이 같은 의미라 잃는 것이 없습니다.
  - Forward 계획(cache가 앞섬): 원본으로 덮지 않습니다. 손상되거나 없는 chunk가 모두 원본 직렬화에 같은 주소(payload
    hash·kind)로 있으면 그 파일만 그 bytes로 다시 쓰고(같은 자리의 손상 파일은 아래처럼 격리) current generation·stamp는
    그대로 둡니다(`Rebuild::Repaired`, CLI 결과의 `repaired_chunks`). cache에만 있는 편집과 Forward 상태가 남습니다. 하나라도
    원본에 없거나 manifest를 읽을 수 없으면 `cache-ahead` 오류(exit 65, `CacheError::CacheAhead`)입니다. 이 판단은 쓰기 전에
    하므로 그때는 아무것도 쓰지 않습니다. 다시 쓴 뒤 검증이 또 실패하면(그 사이 다른 손상) 쓴 chunk는 남기고 같은 오류입니다.
  - current pointer를 읽을 수 없는 Forward 계획(결정 1): stamp보다 번호가 큰 manifest 가운데 가장 새 번호의 manifest가 하나뿐이고,
    그 generation의 모든 chunk가 온전하거나 손상 chunk를 위와 같이 원본에서 만들 수 있으면, 손상 chunk를 다시 쓰고 읽을 수
    없는 pointer를 격리한 뒤 pointer를 그 generation으로 되돌립니다(`Rebuild::Restored`, CLI 결과의 `restored_current`). stamp는
    그대로라 다음 열기는 Forward입니다. 가장 새 번호의 manifest가 여럿이면(어느 것이 current였는지 정할 수 없음) 고르지 않고,
    고칠 수 없으면 아무것도 쓰지 않고 `cache-ahead` 오류입니다.
    `stellar cache rebuild --discard-cache-edits`(`CacheEdits::Discard`)를 줄 때만 원본에서 다시 만들고, 그때 cache에만 있던
    편집을 잃습니다.
- 원본에서 cache를 만들 때(`plan_text_cache`·`write_text_cache`, rebuild·앱 창 열기·Git snapshot 공용) 옛 generation의 chunk를
  재사용 판단에 쓰지 않고 모든 chunk를 쓰기 계획에 둡니다. 이미 있는 object는 chunk store가 bytes를 비교해 재사용하므로,
  손상 object를 가리키는 새 generation은 생기지 않습니다. 옛 current pointer가 읽히면 쓰기 직전 base 확인에 쓰고, 그
  manifest가 읽히면 다음 번호를 씁니다. pointer나 그 manifest를 읽을 수 없으면 cache에 남은 이 프로젝트의 manifest 가운데
  가장 큰 번호의 다음 번호를 씁니다(번호 1로 쓰면 버린 편집의 manifest가 새 stamp보다 번호가 커서, 다음 pointer 손상 때
  앞선 cache로 잘못 보임). 같은 이유로 Git snapshot 보관소(ADR-0138 결정 1)는 manifest가 남은 snapshot에 쓰지 않습니다. 그 manifest가 이미 같은 chunk 집합·root 문서·schema이면 새 generation을 쓰지 않고
  chunk 파일만 검증·복구한 뒤 stamp를 맞춥니다(generation 번호가 의미 변화 없이 늘지 않음).
- 같은 hash 자리에 손상 파일(주소와 내용이 맞지 않는 chunk·manifest, 읽을 수 없는 current pointer)이 있으면 덮어쓰지 않고
  `.stellar/cache/quarantine/`으로 옮긴 뒤 씁니다(기술 아키텍처 §22.4 손상 데이터 보존). chunk header의 kind 필드는 payload
  hash가 덮지 않으므로, kind byte 하나가 뒤집힌 손상 파일도 "같은 payload의 다른 kind인 온전한 chunk"처럼 읽힙니다. 그래서
  기대와 다른 kind의 파일은 그 kind로 다시 읽어 온전하고 cache의 어느 manifest가 그 (hash, kind)를 가리킬 때만 진짜 충돌로
  보고 격리하지 않고 오류입니다(격리하면 그 세대가 깨지므로). 가리키는 manifest가 없으면 손상(또는 아무도 쓰지 않는
  파일)이라 격리합니다. chunk store의 `write_chunk`는 지금처럼 기존 파일을 고치지 않습니다(격리는 cache를 다시 만들거나
  고치는 경로만 합니다).
- 격리 파일 이름은 원래 cache 상대 경로와 격리 시각이고, `stellar cache gc`가 보존 정책의 유예 시간(`grace_period_seconds`)이
  지난 것을 지웁니다. `stellar cache status`가 격리 파일 수를 보고합니다.

### 3. 원본을 읽을 수 없는 snapshot을 "문서 0개"로 보고하지 않는다

`ProjectSnapshot::issues`는 프로젝트를 연 일의 진단입니다.

| code | 심각도 | 뜻 |
|---|---|---|
| `source-unreadable` | 오류 | 원본을 읽거나 해석할 수 없음(파일·줄·열이 있으면 함께) |
| `cache-damaged` | 경고 | cache를 읽을 수 없어 원본에서 읽음(cache가 앞서면 손상 chunk만 원본의 같은 주소 chunk로 대신 읽음) |
| `save-quarantined` | 경고 | 중단된 저장 복구가 판정하지 못한 대상을 남기고 거래를 보존함 |
| `save-recovered` | 정보 | 중단된 저장을 정해진 방향으로 맞춤 |

- `validate`는 오류 진단을 오류 수에 넣어 실패하고, 결과에 `issues`를 싣습니다. `ci`의 validation 검사도 실패합니다.
- `diagnose`·`query project`·`inspect --structure`와 MCP 검증·진단·프로젝트 구조는 결과에 같은 `issues`를 싣습니다(명령
  자체는 성공). MCP 검증의 `valid`도 오류 진단이 있으면 `false`입니다.
- `semantic-diff`·`semantic-merge`·`diff-summary`는 원본을 읽을 수 없는 입력을 `source-unreadable` 오류(exit 65)로 끝냅니다.
- `cache-damaged` 경고는 실제로 cache를 고치는 길만 적습니다(`stellar cache rebuild`나 앱에서 프로젝트 열기). 이 경고는
  원본에서 다시 만들어도 잃는 편집이 없을 때만 나옵니다. cache가 원본보다 앞섰으면(읽을 수 없는 pointer 포함) 경고가
  아니라 `cache-ahead` 오류입니다. CLI·MCP 쓰기는
  손상된 cache를 고치지 않기 때문입니다(manifest 손상 위의 쓰기는 원본만 쓰고, 읽을 수 없는 current pointer 위의 쓰기는
  거부하며 `stellar cache rebuild`를 안내함). `stellar cache status`의 `cache_damage`는 읽을 수 없는 current pointer와, 열기와
  같은 범위(manifest·DocumentManifest chunk)의 검사 실패를 보고합니다. 문서 내용 chunk까지 검증하는 것은
  `stellar cache rebuild`입니다.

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
  저장이 저장 경로로 맞춥니다. 옛 cache의 이 문서도 손상으로 읽을 수 없지만 cache가 원본과 짝이면(stamp가 이 원본 digest와
  current를 가리킴) current manifest를 base로 둡니다. base가 없으면 다음 저장이 디스크의 current와 달라 거부되어, 편집은
  되는데 저장이 안 되는 상태가 되기 때문입니다.
  - 이때 작업 문서가 그 generation에서 차지한 chunk는 작업 문서(원본에서 읽은 그대로)를 cache와 같은 방법으로 직렬화한
    chunk id로 둡니다. cache가 이 원본과 짝이라 그 generation의 이 문서 chunk와 같습니다. 비워 두면 다음 저장이 이 문서의
    chunk를 다른 문서 것으로 보고 이어 써서, 지운 View·subtree의 chunk가 새 generation에 남고 그 generation은 원본으로 옮길
    수 없습니다(반박 검토가 재현).
  - 다음 저장은 편집한 chunk만 새로 쓰고 같은 hash의 chunk는 이어 가리킵니다(저장 경로는 이 결정 밖). 그래서 편집하지 않은
    손상 chunk는 그 저장 뒤에도 같은 hash로 남고, 다음 열기가 원본에서 읽은 뒤 결정 2대로 고칩니다.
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
| cache가 앞선(Forward) 손상도 원본에서 다시 만듦 | cache에만 쓴 저장(원본 전환에 실패한 앱 창의 chunk 전용 저장, ADR-0151 이전 판 CLI·MCP의 root 문서가 둘 이상인 프로젝트 쓰기)이 있으면, 다른 문서의 chunk 하나만 손상돼도 읽을 수 있는 cache 전용 편집까지 조용히 지웁니다(반박 검토가 재현). 미선택 |
| cache가 앞선 snapshot의 손상 문서를 원본의 그 문서로 읽음 | 같은 snapshot 안에서 cache revision과 원본의 옛 내용이 섞이고, 그 위의 쓰기가 옛 내용을 cache에 씁니다. 미선택 |
| cache가 앞선 손상은 언제나 멈추고 명시적 선택을 요구 | 원본에서 똑같이 만들 수 있는 손상(편집하지 않은 문서의 chunk)까지 사용자에게 편집을 버릴지 묻게 됩니다. chunk는 content-addressed라 같은 주소의 원본 chunk는 bytes가 같으므로 고칩니다. 그대로 만들 수 없을 때만 멈춥니다. 미선택 |
| 읽을 수 없는 current pointer는 언제나 cache가 없는 것으로 봄(이전 안) | stamp는 온전해 원본이 바뀌지 않았음을 알 수 있고, stamp보다 번호가 큰 manifest가 남아 있어 cache에만 있는 편집이 있음을 알 수 있습니다. 그런데도 원본의 옛 내용을 최신처럼 읽고 고치기가 그 편집을 지웠습니다(반박 검토가 재현). 미선택 |
| stamp가 없을 때도 남은 manifest 번호로 앞선 cache를 판단 | 비교할 기준 generation이 없습니다. Git checkout 뒤처럼 번호 큰 manifest가 다른 원본의 것인 정상 상태를 앞선 cache로 보아 열기를 막습니다. stamp가 없으면 지금처럼 원본에서 읽습니다. 미선택 |
| 읽을 수 없는 pointer를 되돌리지 않고 언제나 사용자에게 고르게 함 | stamp보다 새 generation이 하나뿐이고 검증되면 고를 것이 없습니다. 원본에서 똑같이 만들 수 있는 chunk 손상을 고치는 것과 같은 수준으로 판단하고, 되돌린 것을 결과(`restored_current`)로 알리며 옛 pointer는 격리해 둡니다. 미선택 |
| 가장 새 번호의 manifest가 여럿이면 하나를 고름 | 어느 것이 current였는지 근거가 없습니다(중단된 쓰기가 남긴 manifest일 수 있음). 고르지 않고 `cache-ahead`로 멈춥니다. 미선택 |
| 앱 열기가 잠금을 잡지 못한 것도 `cache-ahead`로 알림(이전 안) | 잠시 뒤 다시 열면 편집을 지킨 채 고쳐지는데, 안내가 편집을 지우는 `--discard-cache-edits`뿐이었습니다(반박 검토가 재현). 잠금을 잠시 기다리고, 그래도 못 잡으면 `CacheRepair`로 다시 열라고만 알립니다. 미선택 |
| kind가 다른 기존 chunk는 언제나 진짜 충돌로 봄(이전 안) | kind 필드는 payload hash가 덮지 않아, byte 하나 손상에도 rebuild가 매번 "불변성 위반"으로 실패하고 사용자가 cache를 손으로 지워야 합니다. manifest가 가리킬 때만 충돌로 봅니다. 미선택 |

## Consequences

- 장점
  - cache는 실제로 언제 지워지거나 깨져도 되는 사본이 됩니다. 원본과 짝이거나 원본이 앞선 cache의 손상(chunk header의 kind
    필드 손상 포함)은 열기나 `stellar cache rebuild`가 고치므로 사용자가 `.stellar/cache`를 손으로 지울 일이 없습니다.
  - cache에만 있는 편집(원본 전환에 실패한 앱 창의 chunk 전용 저장, 이전 판이 남긴 cache)을 손상 복구가 조용히 지우지 않습니다. 원본에서 똑같이 만들 수 있는
    손상은 그 편집을 지킨 채 고치고, 아니면 사용자가 `--discard-cache-edits`로 정합니다.
  - cache가 있든 없든 같은 원본에 같은 판정을 냅니다. clone 직후 CI가 깨진 원본을 통과시키지 않습니다.
  - 중단된 저장 뒤 CLI·MCP 읽기가 섞인 원본을 보지 않고, 보존한 거래를 알리고 정리할 수 있습니다.
  - cache 없는 앱 창 열기가 원본을 다시 쓰지 않아 빨라지고, 손으로 쓴 원본을 바꾸지 않습니다.
- 단점
  - `stellar cache rebuild`의 "fresh" 판정은 cache 전체를 읽습니다(측정은 Performance).
  - 원본에서 cache를 만들 때 이미 있는 chunk도 bytes를 비교하므로, cache가 이미 있는 원본 앞섬 열기(Git pull 뒤)는 그 chunk를
    한 번 더 읽습니다.
  - CLI·MCP 쓰기(`ops::snapshot::save`)는 base chunk를 검증하지 않습니다. 손상 chunk와 같은 hash로 다시 직렬화된 chunk는 계속
    그 object를 가리킬 수 있습니다. 읽기는 원본으로 대신 읽고 `stellar cache rebuild`나 다음 앱 창 열기가 고칩니다.
  - 읽을 수 없는 current pointer 위의 CLI·MCP 쓰기는 지금처럼 거부됩니다(쓰기 경로는 이 결정 밖). 오류 문장이
    `stellar cache rebuild`를 안내하고, rebuild가 pointer를 격리하고 고칩니다.
  - cache가 원본보다 앞서고 손상을 원본에서 똑같이 만들 수 없으면, CLI·MCP·앱은 그 cache를 열지 않거나(manifest·
    DocumentManifest 손상) 그 문서를 읽지 않습니다. `stellar cache rebuild --discard-cache-edits`로 편집을 버리기 전까지
    그 프로젝트(또는 문서)를 쓸 수 없습니다. 원본의 옛 상태를 최신처럼 보이는 것보다 낫다고 판단했습니다.
  - current pointer가 손상되면 stamp보다 번호가 큰 manifest를 cache에만 있는 편집으로 봅니다(결정 1). 그런 manifest가 cache
    전용 쓰기 말고 다른 데서 왔을 수도 있습니다: pointer를 바꾸기 직전에 멈춘 쓰기가 남긴 manifest, 텍스트 원본과 함께 있던
    옛 배치를 cache로 옮긴 manifest(ADR-0131 결정 4)입니다. 이때 고치기가 그 generation으로 pointer를 되돌리면 그 내용이
    current가 되고, 앱 열기는 Forward 맞춤 쓰기로 그 내용을 원본에 옮깁니다. 셋이 겹쳐야(그런 manifest, 원본이 stamp와
    같음, pointer 손상) 생기는 일이라 받아들입니다. 결과가 되돌린 generation을 알리고(`restored_current`) 옛 pointer를
    격리하며, 원본은 Git에 있으므로 되돌릴 수 있습니다.
  - stamp가 없거나 stamp가 가리키는 manifest도 읽을 수 없으면서 pointer가 손상되면 cache가 앞섰는지 판단할 근거가 없어
    원본에서 읽고, 고치기가 원본에서 cache를 만듭니다. 그때 cache에만 있던 편집은 Stellar가 되살리지 않습니다(격리한
    pointer와 옛 파일은 GC 유예 동안 남음).
  - 앱 창 열기 맞춤 쓰기가 실패하고(잠금·I/O 등), 이 문서를 읽을 수 없고, cache가 원본과 짝도 아니면(stamp 없음 등)
    base가 없어 다음 저장이 거부될 수 있습니다. 쓰기 경로(저장 함수)가 손상 cache를 격리하고 새로 쓰는 일은 이 결정
    밖입니다.

## Compatibility

- 저장 형식(원본·chunk·manifest·stamp·journal manifest)은 바꾸지 않습니다. 새 로컬 폴더 `.stellar/cache/quarantine/`은 Git 밖
  cache 안이고(`.stellar/cache/.gitignore`), 옛 버전은 이 폴더를 모릅니다(읽지 않음).
- CLI 결과에 필드가 더해집니다: `validate`·`diagnose`·`query project`·`inspect --structure`의 `issues`, `cache status`의
  `cache_damage`·`cache_quarantine`·`journal_quarantine`·`recovered`, `cache gc`의 `quarantine_deleted`, `cache rebuild` 결과
  객체의 `repaired_chunks`(current를 그대로 두고 고쳤을 때만). 새 명령 `cache clean-journal`, `cache rebuild`의 새 선택
  `--discard-cache-edits`. 새 오류 code `source-unreadable`·`save-in-progress`·`save-recovery`·`cache-ahead`(exit 65). MCP
  검증·진단 page header와 프로젝트 구조에 `issues`가 더해집니다.
- 공개 Rust API: `ObserveError::Journal`, `DiskSource::{cache_damage, recovered}`, `session::observe_reporting`,
  `OpenError::{Journal, CacheAhead}`, `CompareError::Source`, `ValidationReport::issues`, `ProjectStructure::issues`,
  `SnapshotDiagnostics::issues`, `GcReport::quarantine_deleted`, `WindowSessionLoadError::{Journal, CacheAhead}`,
  `cache::{CacheError::CacheAhead, Rebuild::Repaired, Rebuild::Restored, CacheEdits, rebuild_from_text_with,
  inspect_current_cache, CacheDamage, SourceChunks, load_document_with_source_chunks, generations_after_stamp}`,
  `WindowSessionLoadError::CacheRepair`, `git_cache::rebuild_with`가 더해집니다. `DiskSource::plan`은 current pointer를 읽을
  수 없는데 cache가 앞섰으면 `current`가 `None`인 `Forward`일 수 있습니다.
- `cache rebuild` 결과 객체에 `restored_current`(읽을 수 없던 current pointer를 되돌렸을 때만, `true`)가 더해집니다.
- current pointer를 읽을 수 없거나 그 manifest를 읽을 수 없을 때 원본에서 만드는 cache generation 번호가 1이 아니라 남은
  manifest의 가장 큰 번호 다음입니다(manifest 형식은 그대로).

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
- 앞선 cache 판단(`generations_after_stamp`)은 current pointer를 읽을 수 없을 때만, 남은 manifest 번호 확인은 원본에서 cache를
  만들 때 current manifest를 읽을 수 없고 manifest가 남았을 때만 `generations/`의 manifest 파일을 읽습니다. 위 측정의 경로
  (cache 없음, 읽을 수 있는 current)는 이 읽기를 하지 않습니다.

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

## 개정(2026-12-01, ADR-0151과 함께 적용)

- 결정 1과 Context·Alternatives·Consequences가 앞선 cache(Forward)의 예로 든 "CLI·MCP의 chunk 전용 쓰기"는 ADR-0151
  결정 2 뒤에는 생기지 않습니다. 원본이 있으면 CLI·MCP는 root 문서 수와 관계없이 원본에 씁니다. 앞선 cache는 원본을 쓰지
  않은 writer가 남긴 상태(예: ADR-0151 이전 판의 CLI·MCP가 root 문서가 둘 이상인 원본 프로젝트에 쓴 cache)이고, 판정과
  고치기 규칙은 그대로입니다. 시험은 이 상태를 cache 쓰기로 직접 만듭니다.
- 결정 6과 ADR-0151 결정 3은 같은 결과(cache를 원본의 모든 root 문서로 새로 만듦)를 두 경로로 냅니다. 앱 창 열기의 맞춤
  쓰기는 결정 6의 경로(`plan_text_cache`·`write_text_cache`, 저장 경로 밖)가 합니다. ADR-0151 결정 3의 저장 경로 다시
  만들기는 원본에서 읽은 다시 불러오기·외부 변경 반영 뒤의 첫 저장과, 열기 맞춤 쓰기가 실패해 다음 저장이 맞출 때
  씁니다. 이때 다음 저장은 옛 cache chunk를 잇지 않습니다.
- 두 경로는 generation 번호 규칙도 같습니다. 저장 경로(CLI·MCP 쓰기 `ops::snapshot::save`, 앱 창 저장)도 base generation
  없이 쓰면(current pointer가 없음 등) 결정 2처럼 이 프로젝트의 읽을 수 있는 manifest 가운데 가장 큰 번호의 다음 번호를
  씁니다(`stellar_project::cache::number_after_leftovers`, `plan_text_cache`와 공용). 이전에는 저장 경로가 번호 1을 써서,
  남은 옛 manifest가 새 stamp보다 번호가 컸습니다. 그 뒤 current pointer가 손상되면 결정 1이 그 옛 manifest를 cache에만
  있는 편집으로 보고 고치기가 pointer를 그리로 되돌려, 원본에 저장한 편집이 다음 열기나 쓰기에서 되돌려졌습니다(겹침 검증이
  CLI와 앱 창에서 재현). 남은 manifest 확인은 base 없이 쓸 때만 `generations/`의 manifest 파일을 읽습니다.
- 두 경로의 차이: 저장 경로는 같은 hash 자리의 손상 파일을 격리하지 않습니다. 그때 cache 쓰기가 실패하면 원본만 쓰고
  cache가 뒤처진 상태(`cache_stale`)로 남기며, 다음 열기나 `stellar cache rebuild`가 결정 2로 고칩니다.
- 원본에서 읽은 snapshot(FromText: cache 없음, cache 손상, cache가 원본보다 뒤처짐)의 내보내기도 원본의 문서를 내보냅니다.
  대상은 `export-web`·`export-styles`·`render`·`export png|svg`와 같은 함수를 쓰는 MCP `document.export_web_frame`입니다.
  지원하지 않는 record 판정은 원본을 cache와 같은 방법으로 직렬화한 chunk 종류로 합니다
  (`ProjectSnapshot::read_chunk_kinds`, `stellar cache rebuild`가 만들 generation과 같음). 이미지 record는 원본 catalog에서
  읽고, cache generation의 schema·pointer 판정은 하지 않습니다(원본은 현재 schema로 해석됨). 이전에는 cache가 없거나
  손상되면 원본이 있는데도 "저장된 generation이 없습니다"(exit 66)로 실패했고, cache가 뒤처졌으면 원본의 문서를 뒤처진
  cache의 chunk 종류·이미지 record로 판정했습니다. 같은 원본이면 cache가 있을 때와 결과가 같고 revision만 원본
  revision입니다. 그 오류는 원본도 저장된 generation도 없을 때만 냅니다. 원본 직렬화와 chunk 종류 계산은 원본에서 읽은
  snapshot을 내보낼 때만 합니다(snapshot 안에서 한 번).

## 개정(2026-12-01, 통합 확인: 앞선 cache를 만드는 writer)

- 결정 1·Alternatives·Consequences의 "CLI·MCP의 chunk 전용 쓰기" 예를 지금 코드에서 실제로 앞선 cache(stamp의 원본은 지금
  원본과 같고 current manifest만 stamp와 다름)를 남기는 저장으로 고쳤습니다. 코드로 확인한 경로는 셋입니다.
  - 원본 전환에 실패한 앱 창의 chunk 전용 저장: Forward 계획으로 연 창이 generation 문서를 원본으로 옮기지 못하면
    (`window_session/source.rs` `read_disk_state`의 `convert` 실패) `SourceMode::ChunkOnly`가 되고, 그 창의 저장은 원본과 stamp를
    쓰지 않고 generation만 씁니다(`text_capture`가 `None`). 원본이 있는 프로젝트에서 이 상태는 Forward를 이어 갑니다.
  - 이전 판이 남긴 cache: ADR-0151 이전 판의 CLI·MCP가 root 문서가 둘 이상인 원본 프로젝트에 쓴 chunk 전용 generation.
  - 원본이 바뀌지 않은 저장에서 generation은 썼지만 stamp를 쓰지 못한 경우(`cache_stale`): 앞선 cache로 판정되지만 cache와
    원본의 의미가 같아 잃는 편집이 없습니다. 앱 창 저장은 쓸 원본과 generation이 그대로여도 stamp가 다르면 stamp만 다시
    씁니다(`window_session.rs`의 "원본과 cache가 이미 짝인데 stamp가 다르면" 분기).
- CLI·MCP 쓰기(`ops::snapshot::save`)가 chunk 전용으로 쓰는 경우는 원본이 없는 chunk 프로젝트(Migrate)뿐이라 stamp 짝이 없고
  앞선 cache를 만들지 않습니다. 판정·고치기 규칙과 시험은 바꾸지 않았습니다.

## 개정(2026-12-01, 통합 확인: 문서 파일 없는 원본 판정과 AppleDouble)

- 결정 4의 "문서 파일 없이 문서 원본 파일이 있으면 오류" 판정(`session::read_source`의 `document_source_without_document`)은 이름만
  보아, exFAT 같은 볼륨에 남은 AppleDouble 파일(`._<이름>.stellar.yaml`) 하나로 원본 없는 프로젝트의 열기를 거부했습니다. 원본
  목록은 이 파일을 원본으로 보지 않으므로(ADR-0149 결정 7) 판정도 같은 `source_file::is_apple_double`로 뺍니다. 이름만 `._`로
  시작하는 보통 텍스트는 지금처럼 문서 원본입니다. 시험: `snapshot::honesty_tests::source_files_without_the_document_file_are_an_error`.

## 개정(2026-12-01, 교차 검토 보완)

- **결정 1의 "잃는 편집이 없습니다"를 고침: 원본과 cache가 함께 움직인 경우.** stamp가 짝지은 generation보다 새 cache
  generation(원본에 아직 쓰지 않은 편집)이 current인데 원본도 stamp와 달라지면(cache에만 편집이 있는 상태에서 `git pull`·
  `checkout`·손 편집) 계획은 FromText이고 원본이 이깁니다(ADR-0088 결정의 "원본이 이깁니다"는 그대로). 그 generation에만 있던
  편집은 결과에 없고, 고치기 전에는 아무 진단도 없었습니다(교차 검토 재현: `css paste`로 만든 generation 2의 `width: 37px`이 다른
  node 이름 하나를 바꾼 원본에서 `width: 0px`로 읽히고 `cache rebuild`가 generation 3으로 덮음). 결정 1의 "원본이 stamp와
  다르거나(원본이 앞섬) … 잃는 편집이 없습니다"는 "원본이 stamp와 다르고 current가 stamp의 generation이거나 그보다 오래면"으로
  좁힙니다. 이제 관찰이 이 경우를 찾아(stamp가 있고, 원본 ≠ stamp 원본, current ≠ stamp manifest, current generation 번호 >
  stamp generation 번호, stamp manifest를 읽을 수 없으면 알리는 쪽) 그 번호를 `DiskSource::superseded_generation`에 담고,
  snapshot `issues`에 `cache-edits-superseded` 경고(덮인 generation 번호와 되살리는 길: 원본 변경을 잠시 되돌려 cache에서 읽고
  저장한 뒤 다시 적용)를, `stellar cache status`·`cache rebuild` 결과에 `superseded_generation`을 싣습니다. 그 generation은
  보존 정책(`config/storage-gc.yaml`: current와 직전 generation, unreferenced 파일 유예 24시간)이 바로 지우지 않으므로 GC 규칙은
  바꾸지 않았습니다. 다음 저장 두 번이 지나면 보존 범위를 벗어납니다. 앱 창 열기 맞춤 쓰기의 결과 보고는 이번에 더하지 않았습니다
  (앱 UI가 없어 보일 곳이 없음, 열기 경로는 같은 관찰 함수라 값은 있음). 시험은
  `honesty_tests::source_and_cache_moving_together_report_the_superseded_generation`.
- **결정 3의 "잃는 편집이 없을 때만"을 고침: 판단할 수 없는 경우.** current pointer를 읽을 수 없고 stamp가 없거나 stamp의
  manifest를 읽을 수 없으면 cache에만 있는 편집이 있는지 판단할 수 없습니다. 그래도 `cache-damaged` 경고는 "`stellar cache
  rebuild`나 앱에서 프로젝트를 열면 cache를 새로 만듭니다"라고만 했고, 그 rebuild는 남은 generation의 편집을 버렸습니다. 이제
  관찰이 그 경우(읽을 수 있는 generation이 남았을 때) `DiskSource::cache_edits_unknown`을 세우고, 경고 문장은 "stamp와 짝지을 수
  없는 generation이 남아 원본에 없는 편집이 cache에만 있을 수 있습니다. rebuild나 앱 열기는 그런 편집을 버립니다. 먼저
  `stellar cache status`로 확인하세요"입니다. `cache status`·`cache rebuild` 결과에 `cache_edits_unknown`을 싣습니다. 결정 3의
  문장은 "이 경고는 원본에서 다시 만들어도 잃는 편집이 없거나, 있는지 판단할 수 없을 때 나오고, 판단할 수 없으면 그렇다고
  적습니다"로 읽습니다. 시험은 `honesty_tests::an_unreadable_pointer_without_a_stamp_warns_that_cache_only_edits_may_be_lost`.
- **결정 3: 원본에서 읽은 snapshot의 chunk 개수.** `query project`의 `chunks`와 `query tokens`·`components`의 `chunk_count`는
  원본에서 읽은 snapshot에서도 cache generation의 값(원본보다 뒤처졌거나 cache가 없으면 비어 있음)을 원본 revision과 함께
  냈습니다. 이제 원본에서 읽으면 원본을 cache와 같은 방법으로 직렬화한 개수(`ProjectSnapshot::read_chunk_kinds`, 내보내기가
  쓰는 것과 같음, `stellar cache rebuild`가 만들 generation과 같음)이고, 원본을 읽을 수 없으면 비어 있습니다. 시험은
  `honesty_tests::chunk_counts_of_a_snapshot_read_from_the_source_come_from_the_source`.
- **결정 3: 깨진 원본과 낡은 cache.** 원본을 읽을 수 없으면 snapshot의 문서 목록은 문서 읽기가 원본 진단으로 거부되도록 cache의
  것으로 둡니다(그대로). 다만 `query project`·`inspect --structure`의 개요는 그 목록(원본보다 뒤처질 수 있음)을 원본 revision과
  함께 내지 않고 비우며, `validate`·`ci`는 같은 원본 오류를 감싼 `document-load`를 문서마다 더 세지 않습니다. 그래서 cache가
  있든 없든 같은 깨진 원본에 오류 1건(`source-unreadable`)과 빈 개요입니다(Consequences의 "같은 원본에 같은 판정"이 내용까지
  같음). 시험은 `honesty_tests::a_broken_source_with_a_cache_counts_and_outlines_like_no_cache`.
- **결정 3: `diagnose` 요약 수치.** `diagnose`는 원본을 읽을 수 없어도 `summary.by_severity.error`·`filter.matching`이 0이었습니다
  (오류는 `issues`에만). exit 0은 그대로이고, 이제 `summary.total`·`summary.by_severity`와 `filter.matching`에 프로젝트 진단
  (`issues`)도 셉니다. `summary.issues`와 `filter.matching_issues`가 그중 프로젝트 진단 수입니다. page `items`는 엔진 진단만
  넘기고(프로젝트 진단은 `issues`에 모두 있음), 종류(`--kind`)·source 조건이 있거나 특정 문서만 보면 프로젝트 진단은 조건에
  맞지 않습니다. `query project`·`inspect --structure`의 `ok: true`와 `documents: []`는 결정대로입니다(오류는 `issues`와 진단).
- **결정 1: 조회·내보내기의 cache 진단.** 결정 1은 cache 손상을 원본으로 대신 읽으면 `cache-damaged` 경고를 남긴다고 했지만
  `query tree`·`query node`·`query tokens`·`query components`·`query component`와 `export web`(HTML, `--out-dir`)·`export styles`·
  native 내보내기는 `issues`를 출력하지 않았습니다. 이제 이 명령들은 결과를 만든 뒤 snapshot `issues`를 envelope 진단에
  옮깁니다(읽은 뒤에 모아 대신 읽은 경고가 들어감). `export png`·`export svg`(`stellar render`)는 ops 함수가 snapshot을 안에서
  열어 진단을 돌려주지 않으므로 이번에 하지 않았습니다.
- **cache 없는 열기 뒤 첫 저장.** 결정 6의 원본에서 읽은 열기는 원본을 쓰지 않으므로 저장 기록(ADR-0150 결정 3)을 남기지 않고,
  그 뒤 첫 저장은 전체 인코딩입니다(ADR-0150 교차 검토 개정). 이 결정은 그대로 둡니다.

## 개정(2026-12-01, cache 없는 열기와 복구 판정 후속, ADR-0167)

[ADR-0167](ADR-0167-from-text-snapshot-roots-and-one-cache-rebuild-rule.md)이 다음 문장을 고칩니다.

- **결정 1·3과 Consequences의 "cache가 있든 없든 같은 원본에 같은 판정".** 원본에서 읽은 snapshot은 첫 root 문서만
  `documents`에 올려, 추가 root 문서가 있는 원본에서는 같은 판정이 아니었습니다. 이제 원본의 모든 root 문서를 올립니다
  (ADR-0167 결정 1).
- **결정 1의 읽을 수 없는 current pointer.** "stamp보다 번호가 큰 manifest가 남아 있으면 cache가 원본보다 앞선 것"을
  "stamp보다 번호가 크고 parent generation 사슬이 stamp의 generation에 닿는 manifest가 남아 있으면"으로 좁힙니다. 사슬이 끊기거나
  stamp 번호에 stamp의 manifest 말고 다른 manifest도 있어 판단할 수 없으면 원본에서 읽고 `cache_edits_unknown`을 세우며, 다른
  계보만 남았으면 원본에서 읽습니다. 결정 2의 pointer 되돌리기도 그 사슬의 가장 새 manifest만 고릅니다. GC는 stamp가 가리키는
  정상 세대와 번호가 같거나 큰 정상 세대를 남기고, 번호가 같거나 큰 manifest 파일은 정상 세대가 아니어도 남깁니다(ADR-0167
  결정 5). Consequences의 "셋이 겹쳐야 생기는 일이라 받아들입니다"는 사슬이 끊기거나 stamp 번호를 건너뛰는 다른 계보와 stamp
  번호의 자기 manifest가 남은 다른 계보에는 더 이상 해당하지 않습니다. 다른 계보 manifest가 자기 계보 manifest 없는 번호
  (stamp 번호 등)나 stamp 위에서 이어진 manifest와 겹친 번호를 parent로 가리키는 경우와, stamp에서 이어진 번호로 남은 멈춘
  쓰기의 manifest에는 그대로 남습니다(ADR-0167 결정 5·Consequences).
- **결정 1의 "잠금은 … 최대 2초 기다립니다".** 앱 runtime의 창 열기는 이 대기를 document thread에서 하지 않고 별도 thread에서
  최대 10초 기다린 뒤 같은 요청으로 엽니다(ADR-0167 결정 7). `ProjectWindowSession::load`를 직접 부르는 경로는 그대로 2초입니다.
- **결정 6의 "다음 저장은 … 같은 hash의 chunk는 이어 가리킵니다. 그래서 편집하지 않은 손상 chunk는 그 저장 뒤에도 같은
  hash로 남고".** 열기 맞춤 쓰기가 실패해 짝 manifest를 base로 둔 뒤의 첫 저장은 원본에서 cache를 새로 만드는 쓰기라, 이제
  base object를 hash만 보고 잇지 않고 같은 hash 자리의 손상 파일을 격리한 뒤 씁니다(ADR-0167 결정 2). 손상 chunk를 다시
  가리키지 않습니다.
- **Consequences의 "CLI·MCP 쓰기(`ops::snapshot::save`)는 base chunk를 검증하지 않습니다".** 원본에서 읽은 snapshot과 문서를
  읽다가 cache 손상을 만난 snapshot 위의 쓰기는 base chunk를 잇지 않고 손상 파일을 격리합니다(ADR-0167 결정 2). 손상을 모르는
  짝 cache 위의 쓰기는 그대로입니다. ADR-0151과 함께 적용한 개정 절의 "저장 경로는 같은 hash 자리의 손상 파일을 격리하지
  않습니다"도 원본에서 cache를 새로 만드는 저장에는 해당하지 않습니다.
- **결정 2의 Cache 계획 "fresh" 판정.** 모든 chunk 검증에 더해 원본에서 만들 generation과 chunk 집합·root 문서·schema가 같아야
  "fresh"입니다. cache에 담는 이미지는 문서와 컴포넌트 정의가 참조하는 것입니다(ADR-0167 결정 3). 그래서 Performance 표의
  "짝인 cache의 `rebuild_from_text`(fresh 판정)" 값은 옛 값입니다. 원본 해석·직렬화가 더해진 값은 ADR-0167 Performance에
  적습니다.
- **Consequences의 원본에서 읽은 snapshot 위 쓰기.** current manifest가 손상되거나 chunk 파일이 없어 generation을 열지 못한
  snapshot 위의 쓰기는 열 때 읽은 current pointer를 base 확인 값으로 두어, `cache_stale`로 끝나지 않고 cache를 새로 만듭니다
  (ADR-0167 결정 2).
- **결정 6의 "base가 없으면 다음 저장이 디스크의 current와 달라 거부되어"와 Consequences의 "앱 창 열기 맞춤 쓰기가 실패하고
  … base가 없어 다음 저장이 거부될 수 있습니다".** current pointer가 읽히면 더 이상 해당하지 않습니다. 원본에서 cache를 새로
  만드는 앱 창 저장은 base generation이 없으면 원본에서 읽을 때 본 current pointer로 base를 확인합니다(ADR-0167 결정 2).
  current manifest가 손상돼 짝 manifest도 base로 둘 수 없던 창이 그 예입니다. 짝 manifest를 base로 두는 처리는 그대로이고 다음
  저장이 base 다음 번호와 parent를 씁니다. current pointer를 읽을 수 없으면 그대로 거부됩니다.
- **교차 검토 보완 개정 절의 남은 부분.** 앱 창 열기 맞춤 쓰기는 덮은 cache 편집의 generation을
  `ProjectWindowSession::superseded_generation`으로 알립니다(ADR-0167 결정 8). `export png`·`export svg`(`stellar render`)도 결과를
  만든 뒤 snapshot `issues`를 envelope 진단에 옮깁니다(ADR-0167 결정 6). MCP `document.export_png`는 아직 옮기지 않습니다.
- **에셋 진단 비용.** `diagnose`는 문서 레코드를 한 번만 읽어 에셋 참조 판정에도 씁니다. node 1만 개 `diagnose_snapshot`의
  release 7회 중앙값(5번 번갈아 잼)이 34.6\~49.6 ms에서 20.5\~30.3 ms입니다(ADR-0167 Performance, 결정 4).
