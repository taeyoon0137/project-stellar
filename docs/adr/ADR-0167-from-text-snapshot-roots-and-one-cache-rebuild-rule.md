# ADR-0167: cache 없는 열기는 모든 root 문서를 올리고, 원본에서 cache를 만드는 쓰기는 한 규칙을 쓴다

## Status

Accepted (2026-12-01). cache 복구 판정과 cache 없는 열기의 정직성 후속 점검에서 확인된 결함을 고치면서 정했습니다.
[ADR-0152](ADR-0152-honest-cache-open-and-validate-paths.md)에 개정 절을 더합니다. 보호 경로 `crates/storage`의 저장 계획
(`storage::save::plan`)에 함수 하나를 더합니다(형식은 바꾸지 않음).

## Context

시작점 58976e04에서 시험으로 다시 확인한 결함입니다. 시험은 고치기 전 코드에서 실패하는 것을 확인했습니다.

- **cache 없는 열기가 첫 root 문서만 올림.** 원본에서 읽은 snapshot(`OpenPlan::FromText`, clone 직후·CI처럼 cache가 없거나
  뒤처지거나 손상됨)이 `documents`에 첫 root 문서(`document.stellar.yaml`)만 올렸습니다. 같은 원본이 cache 유무에 따라
  다르게 판정됐습니다. root 문서가 둘인 프로젝트에서 `.stellar`를 지우면 `stellar validate`의 문서는 1개였고, `cache rebuild`
  뒤에는 2개였습니다. 같은 원인으로, 추가 root 문서에서만 쓰는 이미지 record와 파일을 진단(`stellar diagnose`)은
  `unreferenced-asset`으로 알렸지만, 원본 전체를 해석하는 정리 명령(`stellar assets gc`)은 참조된 것으로 보았습니다.
- **원본에서 cache를 만드는 쓰기가 손상 chunk를 다시 가리킴.** 원본에서 읽은 snapshot 위의 CLI·MCP 쓰기
  (`ops::snapshot::save`의 재구성 분기)는 뒤처진 cache를 base로 두었습니다. 저장 계획(`build_save_plan`)은 base pointer와
  payload hash가 같은 chunk를 쓰지 않으므로, 편집하지 않은 손상 chunk를 새 generation이 같은 hash로 이어 가리켰습니다
  (새 current가 손상). cache가 없으면 같은 hash 자리의 손상 파일 때문에 chunk 쓰기가 `CorruptExisting`으로 실패해
  `cache_stale`이 됐습니다. 앱 창도 같았습니다. 열기 맞춤 쓰기가 실패해 손상을 아는 짝 manifest를 base로 둔 뒤의 첫 저장이,
  편집하지 않은 손상 chunk를 같은 hash로 다시 가리켰습니다.
- **컴포넌트 정의 안 이미지가 cache에 없음.** cache 재구성(`cache::plan_text_cache`)과 앱·CLI 저장은 문서 레코드의 Image
  node만 참조로 세었습니다. 정의에 Image node가 있고 문서에는 그 인스턴스만 있으면 asset metadata chunk가 빠졌습니다.
  chunk로 record를 찾는 View 내보내기(`export_view`의 `GenerationAssets`)는 cache로 열면 그 이미지를 그리지 못해, cache가
  없을 때(원본 catalog로 찾음)와 다른 PNG를 냈습니다.
- **diagnose가 문서를 두 번 읽음.** 에셋 진단 생산자가 문서별 진단과 따로 모든 문서 레코드를 다시 읽어, node 1만 개에서
  `diagnose_snapshot`이 약 두 배가 됐습니다.
- **current였던 적 없는 manifest를 되살림.** current pointer를 읽을 수 없고 원본이 stamp와 같을 때, stamp보다 번호만 큰
  manifest를 cache에만 있는 편집으로 보았습니다. 다른 계보(텍스트 원본과 함께 있던 옛 배치를 cache로 옮긴 manifest 등)도
  `cache rebuild`가 current로 되돌렸고(`restored_current`), 앱 열기는 그 내용을 원본에 옮길 수 있었습니다. 첫 수정(parent
  사슬 판정)은 사슬이 끊기거나 stamp 번호를 건너뛰는 다른 계보만 가렸습니다. 반박 검토가 재현한 대로, stamp와 같은 번호에서
  갈라진 다른 계보(번호 1 → 2 → 3, stamp도 번호 1)는 사슬이 stamp 번호를 지나므로 여전히 이어진 것으로 보아 되돌렸습니다.
  그 판정을 고친 뒤에도 GC는 정상 세대만 남겨, stamp 번호의 다른 계보 manifest나 cache에만 편집을 이어 쓴 사슬의 사이
  manifest가 chunk 하나만 빠져도 지웠습니다(2차 반박 검토). 그러면 같은 번호의 판정이 풀리거나 사슬이 끊겼습니다.
- **render 결과에 cache 진단이 없음.** `render`·`export png|svg`는 cache 손상을 원본으로 대신 읽어도 결과 진단이 비어
  있었습니다(ADR-0152 개정의 남은 부분).
- **앱 창 열기가 document thread를 막음.** 앞선 cache(Forward)의 손상을 고치기 전 저장 잠금 대기(최대 2초, 20 ms sleep)가
  document thread에서 돌아, 그동안 다른 창·문서 요청이 멈췄습니다. 잠금이 2초 넘게 잡혀 있으면(50k node 저장 예산
  6,000 ms) 열기가 `CacheRepair{busy}`로 실패했습니다. 3초 잠금 시험에서 다른 프로젝트의 창 열기가 2.1초 뒤에 끝났고, 고칠
  창은 2.0초에 실패했습니다.
- **generation을 열 수 없는 snapshot 위 쓰기가 `cache_stale`로 끝남.** 원본에서 읽은 snapshot 위의 CLI·MCP 쓰기는 current
  manifest가 손상되거나 chunk 파일이 없어 generation을 열지 못했으면 base 확인 값을 비워 둔 채 썼습니다. 디스크 pointer는
  읽히므로 base 확인이 실패했고, 원본은 이미 썼으므로 저장은 `cache_stale`로 끝나 손상 current가 남았습니다(반박 검토 재현,
  58976e04에도 있던 경로). 원본에서 연 앱 창의 저장도 같았습니다. current manifest가 손상된 채 열기 맞춤 쓰기가 실패하면
  (다른 writer가 저장 잠금을 쥠) 창에 base generation이 없고, 그 뒤 저장은 base 확인 값을 비워 둔 채 써서, 다른 writer가 쓴
  것이 없는데도 `StaleBase { expected: None, .. }`로 창을 다시 열 때까지 막혔습니다(2차 반박 검토 재현).
- **cache 유무에 따라 문서 목록 순서가 다름.** cache로 읽은 `documents`는 DocumentManifest chunk id 순서였고 원본에서 읽은
  목록은 원본 순서라, 같은 집합이라도 `validate`·`query project`·`diagnose` 결과의 문서 순서가 달랐습니다.
- **앱 열기 맞춤 쓰기가 덮은 cache 편집을 알리지 않음.** CLI는 `cache-edits-superseded`로 알리지만 앱 창은 알리지 않았습니다
  (ADR-0152 개정의 남은 부분).

## Decision

### 1. 원본에서 읽은 snapshot은 원본의 모든 root 문서를 올린다

- `open_snapshot`의 FromText 상태는 원본 해석 한 번(`session::decode_source_with_extras`)으로 첫 문서와 추가 root 문서를 함께
  올립니다. `ProjectSnapshot::documents`는 원본 순서(첫 문서, 추가 root 문서)이고, `document_model`·`document_records`는
  어느 root 문서든 읽습니다. 그래서 `validate`·`ci`·`diagnose`·`query project`·`inspect`·에셋 진단이 cache 유무와 관계없이
  같은 문서 집합을 봅니다.
- cache로 읽은 `ProjectSnapshot::documents`도 generation의 root 문서 순서(`root_document_ids`, root 목록에 없는 문서는 그 뒤에
  chunk id 순서)로 둡니다. 원본의 추가 root 문서 목록은 generation root 순서와 같으므로, 같은 원본이면 cache 유무와 관계없이
  문서 목록이 집합과 순서까지 같습니다.
- 원본에서 읽은 snapshot 위의 저장(`ops::snapshot::save`)도 호출자가 모든 root 문서를 넘깁니다(`root_order`가 그 순서).
  저장은 원본의 추가 문서를 따로 다시 해석해 덧붙이지 않고, 무엇을 바꿨는지 모르면(병합 적용 등) cache로 연 snapshot과
  같이 추가 문서를 원본과 의미로 비교합니다.
- 원본 전체를 해석하는 곳(cache 대신 읽기, semantic snapshot, 에셋 정리)은 `decode_source` 뒤 `decode_extra_documents`로
  추가 문서를 다시 해석하지 않고 `decode_source_with_extras` 하나를 씁니다. `decode_extra_documents`는 추가 문서 파일만 읽은
  부분 집합(앱 저장의 추가 문서 다시 읽기, 원본 전환 검증 등)에 씁니다.

### 2. 원본에서 cache를 새로 만드는 쓰기는 한 규칙을 쓴다

원본에서 cache를 만드는 쓰기는 `stellar cache rebuild`·앱 창 열기 맞춤 쓰기(`cache::plan_text_cache`·`write_text_cache`),
원본에서 연 앱 창의 첫 저장(ADR-0151 결정 3, `TextCapture::rebuild_cache`), 원본에서 읽은 snapshot 위의 CLI·MCP 쓰기입니다.
이 쓰기들은 다음 규칙을 함께 씁니다.

- **chunk 상태**: 모든 root 문서를 Dirty로 직렬화하고, 문서와 컴포넌트 정의가 참조하는 이미지를 asset metadata chunk로
  더합니다(`cache::source_cache_states`, 결정 3). 앱 창 저장은 이미 직렬화한 작업 문서를 다시 직렬화하지 않고 같은 이미지
  판정(`cache::referenced_images`)을 씁니다.
- **base object를 잇지 않음**: base generation이 있어도 base pointer와 hash가 같은 chunk를 쓰기 계획에 둡니다
  (`storage::save::plan::build_save_plan_without_reuse`). base generation이 있으면 번호·parent·base 확인 값은 보통 계획과
  같습니다(없을 때는 아래 base 확인 값). 실행 단계의 chunk store가 이미 있는 object의 bytes를 비교해 같으면 다시 쓰지
  않으므로, 온전한 object는 그대로 쓰이고 손상 object는 쓰기 단계가 드러냅니다.
- **손상 파일 격리**: 같은 hash 자리의 손상 파일(chunk·manifest)은 `.stellar/cache/quarantine/`으로 옮긴 뒤 처음부터 다시
  씁니다(`cache::run_save_isolating`, ADR-0152 결정 2와 같은 판정). `write_text_cache`도 이 함수를 씁니다.
- **base 확인 값**: base generation 없이 쓰면(current pointer 없음, manifest 손상, 쓰기에 따라 chunk 누락) parent는 없고
  번호는 이 프로젝트의 읽을 수 있는 manifest 가운데 가장 큰 번호 다음입니다(`number_after_leftovers`, 없으면 1). 이때도
  current pointer가 읽히면 쓰기 직전 base 확인은 그 pointer로 합니다. 그 pointer는 쓰기가 디스크를 읽은 때의 값입니다.
  `plan_text_cache`는 계획할 때, CLI·MCP 쓰기는 snapshot을 열 때, 원본에서 연 앱 창의 저장은 원본에서 읽을 때(열기 맞춤
  쓰기가 실패해 남은 `CacheRebuild::current`, `TextCapture::read_pointer`) 본 값입니다. 그사이 다른 writer가 pointer를
  바꿨으면 쓰지 않습니다. 읽을 수 없는 pointer 위에는 CLI·MCP 쓰기와 앱 창 저장이 쓰지 않고(base 확인 오류),
  `write_text_cache`(`stellar cache rebuild`·앱 열기 맞춤 쓰기)는 그 pointer를 격리한 뒤 pointer가 없는 것으로 씁니다. 명세
  `docs/spec/stellar-format.md` §13.1의 예외 항목이 같은 규칙입니다.
- CLI·MCP 쓰기는 snapshot이 원본에서 읽었거나(FromText), 문서를 읽다가 cache 손상을 만나 원본(앞선 cache면 원본에서 같은
  주소로 만든 chunk)으로 대신 읽었으면(`ProjectSnapshot::read_over_cache_damage`) 이 규칙으로 씁니다. 손상을 아는 base의
  chunk를 잇지 않기 위함입니다. 그 밖의 쓰기(손상을 모르는 짝 cache 위의 저장)는 지금처럼 base pointer를 잇습니다.
- CLI·MCP의 FromText 분기는 `write_text_cache`를 그대로 부르지 않습니다. 이 분기는 원본을 먼저 쓰고, 그 뒤 cache와 stamp를
  쓰며, cache 쓰기가 실패하면 저장은 성공이고 `cache_stale`입니다(ADR-0113 결정 3). 그 순서와 결과 revision 규칙을 지키려고
  같은 chunk 상태·계획·격리 쓰기만 공유합니다. 앱 창 저장도 같은 이유로 writer 기록·원본 commit 순서를 그대로 둡니다.

### 3. cache의 asset metadata chunk는 문서와 컴포넌트 정의가 참조하는 이미지다

- `cache::referenced_images`가 판정 하나입니다: 문서 레코드의 Image node와 컴포넌트 정의 tree의 Image node가 가리키는
  asset id. 원본에서 cache를 만드는 쓰기(결정 2)와 앱 창의 보통 저장이 이 판정을 씁니다. 앱 창의 보통 저장은 컴포넌트
  정의를 아는 창(원본에서 읽었거나 원본으로 옮긴 창)이면 base에 없는 정의 안 이미지의 chunk도 더합니다. cache로 연 창은
  정의를 읽지 않으므로 문서만 봅니다. 에셋 정리(ADR-0159 결정 5)의 참조 판정은 글꼴 asset까지 함께 보므로 따로 두되 이미지
  규칙은 같습니다.
- `stellar cache rebuild`는 Cache 계획(stamp 짝)에서 모든 chunk가 온전해도, 원본에서 만들 generation과 chunk 집합·root 문서·
  schema가 같을 때만 "fresh"라고 답합니다(`plan_text_cache`의 같은 generation 판정). 다르면 새 generation으로 맞춥니다. 정의
  안 이미지의 chunk가 빠진 옛 cache를 이 명령이 채웁니다.

### 4. diagnose는 문서 레코드를 한 번만 읽는다

`integrity::diagnose_snapshot`이 문서별 진단에서 읽은 레코드를 에셋 진단(`asset_cleanup::submit_snapshot`)에 넘깁니다. 문서
하나라도 읽지 못하면 지금처럼 참조 없는 에셋 판정을 하지 않습니다.

### 5. 손상된 current pointer는 stamp에서 이어진 generation으로만 되돌린다

- `cache::stamp_lineage`가 stamp가 가리키는 generation보다 번호가 큰 이 프로젝트의 manifest를 parent generation 사슬로
  나눕니다. 사슬이 stamp의 generation 번호에 닿으면 이어진 것(`descendants`), 사슬 중간 번호의 manifest가 없으면 판단할 수
  없는 것(`undetermined`), stamp 번호를 지나지 않고 그 아래로 내려가거나 첫 generation에서 끝나면 다른 계보(`unrelated`)입니다.
- manifest의 parent는 번호뿐입니다. 그래서 stamp 번호에 stamp의 manifest 말고 다른 manifest도 있으면(같은 번호에서 갈라진
  계보, 멈춘 쓰기) 그 번호에 닿는 사슬은 어느 manifest에서 이어졌는지 알 수 없어 판단할 수 없는 것으로 봅니다. stamp 번호보다
  큰 같은 번호 manifest가 여럿이면 하나라도 닿으면 닿는 것으로 봅니다.
- 관찰(`session::observe`)은 원본이 stamp와 같고 pointer를 읽을 수 없을 때, 이어진 manifest가 있을 때만 앞선 cache(Forward)로
  봅니다. 판단할 수 없는 것만 남았으면 원본에서 읽고 `cache_edits_unknown`(cache에만 있을 수 있는 편집을 rebuild·앱 열기가
  버릴 수 있다는 경고, ADR-0152 개정)을 세웁니다. 다른 계보만 남았으면 원본에서 읽습니다. 고치기(`restore_current`)는 이어진
  manifest 가운데 가장 새 것으로만 되돌립니다(`cache::generations_after_stamp`).
- GC(`cache::collect_garbage`)는 stamp가 가리키는 정상 세대와 번호가 같거나 큰 정상 세대를 모두 남기고, 번호가 같거나 큰
  manifest 파일은 정상 세대가 아니어도(chunk 누락) 남깁니다(그 chunk는 표시하지 않음). 위 판정은 chunk를 보지 않고 읽히는
  manifest를 모두 셉니다. 그래서 cache에만 편집을 이어 쓴 사슬(stamp → 2 → 3 → 4)의 사이 manifest를 지우면 판정이 "판단할 수
  없음"이 되고, stamp와 같은 번호의 다른 계보 manifest를 지우면 그 계보의 다음 manifest가 stamp에서 이어진 것처럼 보입니다.
  정상 세대가 아닌 manifest는 되돌릴 대상이 되어도 고치기가 그 chunk를 검사해 원본에서 같게 만들 수 있을 때만 되돌립니다
  (`restore_current`, ADR-0152 결정 1). stamp를 맞추는 다음 쓰기가 번호를 넘기면 보존에서 빠집니다.
- 이 판정이 가리지 못하는 것(manifest에 parent의 hash가 없어 번호 밖의 근거가 없음):
  - 다른 계보 manifest가 가리키는 parent 번호에 그 계보의 manifest가 없고(이 결정 전 GC가 지웠거나 사용자가 지움), 그
    번호에 stamp의 manifest나 stamp에서 이어진 manifest가 있으면 이어진 것으로 보고 되돌립니다.
  - stamp보다 큰 번호에 이어진 manifest와 다른 계보 manifest가 함께 있으면, 그 번호를 parent로 가리키는 다른 계보
    manifest도 하나라도 닿으면 닿는 것으로 보아(위 둘째 항목) 되돌립니다.

### 6. render·export png·svg도 snapshot 진단을 싣는다

CLI `render`·`export png|svg`는 결과를 만든 뒤 snapshot `issues`를 envelope 진단에 옮깁니다(다른 조회·내보내기와 같음).

### 7. 앱 창 열기는 앞선 cache 고치기를 document thread 밖에서 기다린다

- document thread의 열기(`ProjectWindowSession::load_deferring_repair`)는 앞선 cache를 고쳐야 하면 고치지 않고
  `WindowLoad::NeedsRepair`로 돌아옵니다. 앱 runtime(`WindowOpenJob`)이 별도 thread(`stellar-cache-repair`)에서 저장 잠금을
  최대 10초(`OPEN_REPAIR_WAIT`) 기다려 고친 뒤(`repair_ahead_cache`) 같은 요청으로 다시 엽니다. 그동안 document thread는 다른
  창·문서 요청을 처리합니다. 고친 뒤에도 고쳐야 한다고 하면 고칠 수 없는 것으로 보고 `CacheAhead` 문장으로 실패합니다.
- 10초는 다른 창의 자동 저장·CLI·에이전트 쓰기와 큰 문서 저장(50k node 저장 예산 6,000 ms)을 넘기는 값입니다. 그래도 잠금을
  못 잡으면 지금처럼 `CacheRepair{busy}`로 실패하고 다시 열라고 안내합니다.
- 고친 뒤 다시 여는 요청을 document thread가 받지 못하면, 처리 대기 요청이 가득 찬 경우(`QueueFull`)는 다시 열라고 안내하고
  runtime이 멈춘 경우와 문장을 나눕니다. 실패 code는 같은 `WindowSessionLoadFailed`입니다.
- `ProjectWindowSession::load`(앱 runtime 밖 호출자)는 지금처럼 2초 대기와 고치기를 그 자리에서 합니다.

### 8. 앱 창 열기 맞춤 쓰기가 덮은 cache 편집을 알린다

원본에서 읽은 열기 맞춤 쓰기(`rebuild_cache`)는 쓰기 전에 원본과 cache가 함께 움직였는지(stamp와 원본이 다르고 current가 stamp의
manifest가 아니며 번호가 더 큼, `cache::superseded_generation`) 보고, 덮은 generation 번호를
`ProjectWindowSession::superseded_generation`으로 알리고 로그를 남깁니다. CLI의 `cache-edits-superseded` 진단과 같은 판정입니다.
디스크 상태를 다시 반영하면(다시 읽기·외부 변경 반영) 이 값을 지우고, 그 뒤 맞춤 쓰기가 다시 판정합니다.

## Alternatives

| 대안 | 판단 |
|---|---|
| FromText snapshot은 첫 문서만 두고 검증·조회 명령이 원본의 추가 문서를 따로 읽음 | 명령마다 추가 문서를 다시 해석하고, 문서 읽기(`document_model`)·저장 경로와 목록이 갈립니다. snapshot이 한 번 올립니다. 미선택 |
| 손상을 아는 base의 손상 chunk만 골라 Dirty로 둠 | 어느 chunk가 손상인지 알려면 모든 chunk를 먼저 읽어야 합니다. 계획은 모두 쓰기로 두고 실행 단계의 bytes 비교에 맡기는 편이 같은 비용으로 단순합니다. 미선택 |
| CLI·MCP FromText 분기가 `write_text_cache`를 그대로 부름 | stamp를 원본 commit 전에 계획하고, cache 실패를 저장 실패로 만들며, 같은 의미면 새 generation을 쓰지 않아 결과 revision 규칙이 달라집니다. 상태·계획·격리 쓰기만 공유합니다. 미선택 |
| 원본이 있는 프로젝트의 모든 저장이 base chunk를 검증 | 큰 문서 저장마다 모든 chunk를 읽어 저장 예산을 넘깁니다. 손상을 알 때만 잇지 않습니다(ADR-0152 Consequences의 "검증하지 않음"은 손상을 모를 때 그대로). 미선택 |
| 컴포넌트 정의 이미지는 cache에 넣지 않고 내보내기가 원본 catalog를 읽음 | cache로 연 snapshot은 원본을 해석하지 않는 것이 열기 예산의 근거입니다(V.6.6). 앱 캔버스도 generation의 asset chunk로 찾습니다. 미선택 |
| 되돌릴 후보를 앱 창 writer 기록(`record_app_window_save`)으로 확인 | 그 기록은 프로세스 메모리에만 있어 다른 프로세스의 `stellar cache rebuild`와 앱 재시작 뒤에는 비어 있습니다. pointer를 바꾸기 전에 남기므로 멈춘 쓰기의 hash도 들어 있습니다. 미선택 |
| 사슬이 끊긴 manifest도 이어진 것으로 봄(이전 동작) | 옛 배치처럼 보존 정책이 사이를 지운 다른 계보를 current로 되살리고, 앱 열기가 그 내용을 원본에 옮깁니다. 원본은 Git으로만 되돌릴 수 있고 커밋하지 않은 변경은 잃습니다. 판단할 수 없으면 원본에서 읽고 그 위험을 알립니다. 미선택 |
| stamp 번호에 다른 manifest가 있어도 parent가 그 번호이면 이어진 것으로 봄(첫 수정) | 같은 번호에서 갈라진 다른 계보를 current로 되살리고 앱 열기가 그 내용을 원본에 옮깁니다. 같은 번호에 멈춘 쓰기가 남은 진짜 앞선 cache는 판단할 수 없음으로 보아 경고 뒤 원본에서 읽지만, 원본에 남의 내용을 옮기는 쪽보다 낫습니다. 미선택 |
| 앱 창 저장이 base generation 없이 쓸 때 쓰기 직전(저장 잠금 안)에 읽은 pointer를 base 확인 값으로 둠 | 확인이 늘 통과해, 원본에서 읽은 뒤 다른 writer가 쓴 cache를 덮습니다. 원본에서 읽을 때 본 pointer(`CacheRebuild::current`)를 씁니다. 미선택 |
| 앱 창 저장의 base 확인 값은 그대로 두고 결정 2의 범위를 CLI·MCP 쓰기로 좁힘(2차 반박 검토의 차선) | 열기 맞춤 쓰기가 실패한 창은 current manifest가 손상된 동안 창을 다시 열 때까지 저장이 막히고, 오류 문장("다른 저장이 먼저 끝남")도 사실과 다릅니다. 고치는 범위가 저장 snapshot의 값 하나라 고칩니다. 미선택 |
| GC가 stamp와 같은 번호의 manifest 파일만 정상 여부와 관계없이 남김(2차 반박 검토 제안) | 같은 번호의 판정은 지키지만, cache에만 편집을 이어 쓴 사슬의 사이 manifest가 chunk 하나만 빠져도 지워져 사슬이 끊깁니다(그 뒤 pointer 손상 때 경고 뒤 편집을 버림). manifest 파일은 작고 stamp가 번호를 넘기면 보존에서 빠지므로 같거나 큰 번호를 남깁니다. 미선택 |
| stamp보다 큰 같은 번호 manifest의 판정이 갈리면 판단할 수 없음으로 봄 | stamp 번호와 같은 규칙이라 겹친 번호를 가리키는 다른 계보도 막지만(결정 5의 가리지 못하는 것 둘째), 그 번호를 지나는 진짜 앞선 cache도 경고 뒤 원본에서 읽게 됩니다. 이번 보완에서는 바꾸지 않고 지금 동작을 시험(`a_foreign_manifest_naming_a_number_shared_with_the_stamp_chain_is_still_restored`)으로 고정합니다. 보류 |
| Cache 계획의 fresh 판정을 정의 안 이미지의 asset metadata chunk가 있는지만 보는 것으로 줄임 | 원본의 컴포넌트 정의·catalog만 해석하면(정의는 원본에만 있음) 문서 해석·직렬화를 덜 수 있습니다. 그러나 오늘 알려진 규칙 차이 하나만 보므로 chunk 규칙이 다시 바뀌면 옛 cache를 "fresh"로 잘못 답합니다. 명시적인 복구 명령이라 원본에서 만들 generation 전체와 비교합니다(Performance). 미선택 |
| stamp에 cache 생성 규칙 판(rule version)을 적고 Cache 계획의 fresh를 "모든 chunk 검증과 판 일치"로 봄(2차 반박 검토 제안) | fresh 판정을 chunk 검증만 하던 때의 비용(50k node 약 43 ms)으로 지킬 수 있습니다. 그러나 stamp 형식(첫 줄 `stellar-text-source-stamp 1`)에 판을 더해야 하고, stamp를 쓰는 모든 writer(CLI·MCP 쓰기, 앱 창, cache rebuild)가 같은 판을 써야 합니다. 판은 사람이 올리는 값이라, 규칙을 바꾸거나 이 ADR의 정의 안 이미지 누락처럼 writer 코드가 규칙과 다르게 쓴 결함을 고치면서 판을 올리지 않으면 옛 cache를 "fresh"로 잘못 답합니다. 지금 비교는 원본에서 만들 generation 자체와 견주므로 그런 누락이 없습니다. 판정이 도는 곳은 사용자가 직접 부르는 관리 명령뿐이라 지금 비용을 받아들입니다(Performance). 미선택 |
| 문서 목록을 cache·원본 모두 chunk id 순서로 둠 | 원본에서 읽은 snapshot 위 저장이 root 순서를 문서 목록에서 얻으므로(`root_order`) root 순서가 원본 목록 순서와 달라지고, 다음 `cache rebuild`가 같은 의미의 cache를 다시 씁니다. root 순서로 맞춥니다. 미선택 |
| 앱 창 열기의 대기를 늘리되 document thread에서 기다림 | 대기하는 동안 모든 창·문서 요청이 멈춥니다. 미선택 |
| 잠금이 잡혀 있으면 바로 실패하고 셸이 다시 시도 | 요청 실패 code가 하나(`WindowSessionLoadFailed`)라 셸이 다시 시도할 실패를 가릴 수 없고, 같은 판단을 셸마다 다시 만들어야 합니다. runtime이 기다립니다. 미선택 |

## Consequences

- 장점
  - 같은 원본이면 cache 유무와 관계없이 검증·조회·진단이 같은 문서 집합을 봅니다. clone 직후 CI가 추가 root 문서의 문서
    진단을 건너뛰지 않고, 추가 문서에서만 쓰는 에셋을 참조 없는 것으로 잘못 알리지 않습니다.
  - 원본에서 cache를 만드는 쓰기가 손상 chunk를 새 generation에 남기지 않고, 같은 자리의 손상 파일 때문에 `cache_stale`로
    끝나지 않습니다.
  - cache로 연 View 내보내기가 인스턴스 안 이미지를 cache가 없을 때와 같게 그립니다.
  - 사슬이 끊기거나 stamp 번호를 건너뛰는 다른 계보와, stamp와 같은 번호의 자기 manifest가 남은 다른 계보(같은 번호에서
    갈라진 옛 배치 등)를 current로 되살려 원본에 옮기지 않습니다. GC가 stamp 번호 이상의 manifest 파일을 정상 여부와 관계없이
    남기므로 이 판정과 앞선 cache 사슬이 GC 뒤에도 유지됩니다.
  - current manifest가 손상되거나 chunk 파일이 없는 snapshot 위의 CLI·MCP 쓰기가 `cache_stale`로 끝나지 않고 cache를 새로
    만듭니다. 원본에서 연 앱 창도 열기 맞춤 쓰기가 실패한 뒤 저장이 stale로 막히지 않고 cache를 새로 만듭니다. 그사이 다른
    writer가 pointer를 바꿨으면 둘 다 여전히 쓰지 않습니다.
  - cache가 있든 없든 같은 원본이면 문서 목록 순서가 같습니다.
  - 앞선 cache를 고치는 열기가 다른 창·문서 요청을 막지 않고, 큰 문서 저장이 끝날 때까지 기다려 엽니다.
- 단점과 남는 위험
  - 원본에서 읽은 snapshot 위의 CLI·MCP 쓰기와 원본에서 연 앱 창의 첫 저장은 이미 있는 chunk object를 모두 읽어
    비교합니다(한 번, 그 뒤 stamp가 짝이 되어 Cache 계획). 이 비용은 재지 않았습니다.
  - Cache 계획의 `stellar cache rebuild`(와 그것을 부르는 `stellar cache migrate`)는 chunk 검증에 더해 원본을 해석·직렬화해
    비교하므로, 짝인 cache의 "fresh" 판정이 chunk 검증만 하던 때보다 약 15\~28배 느립니다(50k node 약 43 ms에서 약 1.1\~1.2초,
    Performance). 명시적인 복구·관리 명령이라 받아들입니다. 앱 창 열기·저장과 CLI 조회·쓰기는 이 판정을 하지 않습니다.
  - 그 쓰기 결과의 `written_chunks`는 계획한 chunk 수입니다(이미 있는 같은 object는 실행이 비교 뒤 다시 쓰지 않음).
  - 다른 계보 manifest가 자기 계보 manifest 없는 번호(stamp 번호 등)를 parent로 가리키거나, stamp 위에서 이어진 manifest와
    겹친 번호를 parent로 가리키면 이어진 것과 구별할 수 없어, current pointer가 손상되면 그 manifest로 되돌리고 앱 열기는 그
    내용을 원본에 옮길 수 있습니다(결정 5의 가리지 못하는 것). 시험
    `a_foreign_manifest_naming_the_stamp_number_without_its_own_is_still_restored`와
    `a_foreign_manifest_naming_a_number_shared_with_the_stamp_chain_is_still_restored`가 이 동작을 고정합니다.
  - stamp 번호에 멈춘 쓰기의 manifest가 남아 있으면, 그 번호에서 이어 쓴 진짜 앞선 cache도 판단할 수 없음으로 보아 pointer
    손상 때 원본에서 읽고 `cache_edits_unknown`으로 경고합니다(그 뒤 rebuild·앱 열기는 cache에만 있던 편집을 버림). GC는 그런
    manifest도 stamp가 번호를 넘길 때까지 남깁니다.
  - 멈춘 쓰기가 stamp에서 이어진 번호로 남긴 manifest(parent가 그때의 current)는 여전히 이어진 것으로 보여, current pointer가
    손상되면 되돌릴 수 있습니다. 지금 코드에서 원본이 stamp와 같은 채 그런 manifest를 남기는 쓰기는 원본 전환에 실패한 앱 창의
    chunk 전용 저장(내용이 사용자가 저장하려던 편집)과 원본이 바뀌지 않은 저장·재구성(원본과 같은 의미)뿐입니다. pointer 전환
    뒤에 남는 기록이 없어 더 가릴 근거가 없습니다.
  - 이 결정 전 GC가 이미 사이 generation을 지운 앞선 cache 사슬은 "판단할 수 없음"이 되어, pointer 손상 때 원본에서 읽고
    경고합니다(그 뒤 rebuild·앱 열기는 cache에만 있던 편집을 버림).
  - GC는 앞선 cache 상태(Forward)가 이어지는 동안 stamp보다 새 generation과 그 chunk를 모두 남기고, 정상 세대가 아닌 stamp
    번호 이상의 manifest 파일도 남깁니다(그 chunk는 표시하지 않음).
  - 원본에서 연 앱 창의 저장은 current pointer를 읽을 수 없으면 여전히 base 확인 오류로 쓰지 않습니다(열기 맞춤 쓰기나
    `stellar cache rebuild`가 pointer를 격리해 고침). 이 경로의 오류 문장은 이 결정에서 바꾸지 않았습니다.
  - MCP `document.export_png` 결과에는 snapshot 진단을 아직 싣지 않습니다.

## Compatibility

- 저장 형식(원본·chunk·manifest·stamp·journal)은 바꾸지 않습니다. 같은 모델은 같은 bytes입니다(직렬화 함수는 그대로).
- CLI 결과: 원본에서 읽은 snapshot의 `validate`·`query project`·`inspect --structure`·`diagnose`가 추가 root 문서를 포함합니다.
  cache로 읽은 snapshot의 문서 목록은 chunk id 순서에서 generation root 순서로 바뀝니다(root 문서가 하나면 같음).
  `render`·`export png|svg`의 envelope `diagnostics`에 snapshot 진단(`cache-damaged` 등)이 실립니다. 원본에서 읽은 snapshot 위
  쓰기의 `written_chunks`는 계획한 chunk 수입니다. `cache rebuild`는 Cache 계획에서도 원본에서 만들 chunk 집합과 다른
  cache를 다시 만들고 `rebuild` 결과가 `"fresh"` 대신 새 generation입니다. 명령 schema와 MCP 출력 형식은 바뀌지
  않습니다(MCP 결과의 문서 순서는 CLI와 같이 root 순서).
- GC 보존: stamp가 가리키는 정상 세대와 번호가 같거나 큰 정상 세대를 남기고, 번호가 같거나 큰 manifest 파일은 정상 세대가
  아니어도 남깁니다(결정 5). `GcReport::retained`는 지금처럼 정상 세대만 셉니다. 보존 정책 설정 파일
  (`config/storage-gc.yaml`)의 값은 그대로입니다.
- 공개 Rust API 추가: `storage::save::plan::build_save_plan_without_reuse`, `project::cache::{SourceCacheStates,
  source_cache_states, referenced_images, image_states, run_save_isolating, IsolatedSaveError, StampLineage, stamp_lineage}`,
  `ops::snapshot::ProjectSnapshot::read_over_cache_damage`, `runtime::window_session::ProjectWindowSession::superseded_generation`.
- 공개 Rust API 변경: `project::cache::plan_text_cache`에 `components` 인자, `ops::asset_cleanup::submit_snapshot`에 읽은 문서
  레코드 인자가 더해집니다. `project::cache::generations_after_stamp`는 stamp에서 이어진 manifest만 돌려줍니다.
- 앱 runtime: `AppRuntime::open_window_session`의 완료 event는 같고, 앞선 cache를 고칠 때 완료가 늦어질 수 있습니다(최대 약 10초).

## Performance

같은 기계에서 release로 고치기 전과 후 시험 바이너리를 번갈아 다섯 번씩 쟀습니다. 다른 작업 여러 개가 동시에 빌드하던 때라
load average가 30 안팎이었습니다. 값은 한 번 데운 뒤 7회 잰 중앙값입니다(ms).

| 측정 | 고치기 전 | 고친 뒤 |
|---|---|---|
| `diagnose_snapshot`, node 1만 개 텍스트 원본(cache 짝) | 36.0, 34.6, 46.8, 49.6, 39.2 | 21.6, 21.7, 30.3, 22.7, 20.5 |

명령:

```text
cargo test -p stellar-ops --release --lib asset_cleanup::tests::measure_diagnose_snapshot -- --ignored --nocapture
```

- 앱 창 열기(debug 시험 `an_app_open_waiting_for_a_cache_repair_does_not_block_other_requests`, 3초 잠금): 다른 프로젝트 창
  열기 완료가 2.1초에서 86 ms가 됐고, 고칠 창은 2.0초에 실패하던 것이 잠금이 풀린 뒤 3.1초에 열렸습니다. debug 한 번 값이라
  성능 계약의 근거로 쓰지 않습니다.
- 결정 5의 계보 판정은 current pointer를 읽을 수 없을 때만 manifest 파일을 읽습니다(chunk는 읽지 않음). GC는 stamp 번호
  이상의 manifest를 고르려고 manifest 파일을 한 번 더 읽습니다(chunk는 읽지 않음). 이 비용은 재지 않았습니다.
- 결정 2의 비교 비용은 위 Consequences와 같이 재지 않았습니다.

결정 3의 Cache 계획 "fresh" 판정(짝인 cache의 `rebuild_from_text`)은 반박 검토 뒤 따로 쟀습니다. 고치기 전 판(모든 chunk가
온전하면 원본을 해석하지 않고 곧바로 "fresh")과 고친 뒤 판의 release 시험 바이너리를 번갈아 세 번씩 실행했습니다. load
average 1분값은 실행마다 23.9, 16.7, 13.9, 10.7, 9.4, 8.2였습니다. 값은 실행마다 5회 잰 p50입니다(ms). 같은 실행의 cache
없는 앱 창 열기 p50을 함께 적습니다.

| 측정 | node 수 | 고치기 전 | 고친 뒤 |
|---|---|---|---|
| 짝인 cache의 `rebuild_from_text`(fresh 판정) | 1,011 | 1.4, 1.3, 1.6 | 23.8, 26.7, 24.0 |
| 같음 | 10,101 | 10.0, 9.6, 11.3 | 228.6, 227.7, 227.3 |
| 같음 | 50,201 | 46.9, 42.8, 43.0 | 1192.4, 1143.0, 1138.6 |
| cache 없는 앱 창 열기(같은 실행) | 50,201 | 1202.1, 1535.5, 1714.9 | 1579.8, 1231.4, 1266.8 |

- 고친 뒤 판정은 원본 해석·직렬화가 더해져 약 15\~28배 느리고, 50k node에서 약 1.1\~1.2초로 같은 실행의 cache 없는 열기
  (1.2\~1.7초)보다 조금 짧습니다.
  이 판정을 하는 것은 `stellar cache rebuild`·`stellar cache migrate`처럼 짝인 cache에 사용자가 직접 부르는 관리 명령뿐입니다
  (앱 창 열기·저장, CLI 조회·쓰기, 에셋 정리 뒤 재구성, Git snapshot 준비는 이 판정을 지나지 않음). 저장·열기 예산
  (`config/performance-budgets.yaml`)에 들지 않는 명시적 복구 명령이라 받아들입니다. 더 싸게 하려면 원본에서 컴포넌트
  정의와 catalog만 해석해 정의 안 이미지의 chunk만 비교해야 하는데, 그러면 chunk 규칙이 다시 바뀔 때 옛 cache를 "fresh"로
  잘못 답합니다(Alternatives).

명령(고치기 전 판은 `rebuild_observed`의 Cache 계획에서 `inspect_current_cache`가 통과하면 곧바로 `Rebuild::Fresh`를 돌려주게
임시로 되돌려 만든 바이너리):

```text
cargo test -p stellar-runtime --release --lib --no-run
<바이너리> window_session::source_bench::measure_open_without_cache --ignored --nocapture --exact
```

## Security

- 격리는 ADR-0152 결정 2와 같은 함수(`cache::quarantine_cache_file`)로 cache 폴더 안 파일만 옮깁니다.
- 고치기 thread는 저장 잠금 안에서만 cache를 씁니다. 원본은 쓰지 않습니다.

## Migration

기존 데이터 이전은 없습니다. 정의 안 이미지의 asset metadata chunk가 빠진 cache는 `stellar cache rebuild`(결정 3)나 원본이
바뀐 뒤의 열기·쓰기(원본에서 cache를 새로 만듦)가 채웁니다. 원본이 그대로인 짝 cache를 앱 창이 cache로 열기만 하면 채우지
않습니다.
