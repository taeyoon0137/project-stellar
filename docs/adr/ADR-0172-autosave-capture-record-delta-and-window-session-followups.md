# ADR-0172: 자동 저장 캡처의 레코드 증분과 앱 창 세션 후속

## Status

Accepted (2026-12-01)

## Context

- 자동 저장 캡처(`ProjectWindowSession::capture_save` → `snapshot_of`)는 document thread에서
  `DocumentModel::to_records`로 문서 레코드 전체를 복사했습니다. 비용이 문서 크기에 비례해, 20,000 Frame 문서에서 4.5\~9.9 ms였고
  (아래 Performance) 기술 아키텍처 §6.3의 "UI 또는 문서 스레드의 단일 점유 구간 최대 2ms"를 넘었습니다. 앞 점검(P14)은 10k에서
  2.9\~4.6 ms, 50k에서 16.7\~24.0 ms를 쟀고, ADR-0072 Performance 표는 이 값을 2 ms가 아니라 10 ms 계약과 비교했습니다.
  복구 체크포인트도 같은 snapshot을 씁니다(XIII.8.2).
- 같은 창 세션 묶음에 남은 후속이 있었습니다.
  - 감시기가 없을 때 쓰는 대체 경로의 원본 지문(`source_fingerprint`)은 `design/` 아래 항목 16,384개만 봤습니다. 원본 파일 수
    한도는 32,768개(ADR-0148)라 그 뒤에 정렬되는 파일의 변화를 놓쳤습니다.
  - 외부 변경 감시 thread는 열린 프로젝트마다 감시기를 차례로 시작했습니다. 부하에서 `FSEventStreamStart`가 12.7초 걸린
    기록이 있고(최종 통합 실측), 그동안 다른 프로젝트의 poll도 멈췄습니다.
  - 원본을 여는 document thread는 `thread::Builder`에 stack 크기를 주지 않았습니다. 식 문장 최악 입력은 debug build에서 약
    1,056 KiB를 씁니다(ADR-0161 Security). 이 전제를 고정하는 코드·시험이 없었습니다.
  - 같은 프로세스의 다른 thread가 자식 프로세스를 만드는 순간에는 저장 잠금(`flock`)이 잠깐 더 남아, 자동 저장 직후의 Save
    Now가 드물게 `Lock(Busy)`를 받습니다(ADR-0072 개정 "같은 프로세스의 잠금 풀림 지연"). 잠금 대기를 writer thread로 옮길지가
    후속이었습니다.

## Decision

1. **자동 저장 캡처는 직전 snapshot 뒤에 바뀐 레코드 단위만 복사합니다.**
   - `DocumentModel`에 영속 레코드 변경 기록을 둡니다. 기록은 켠 모델에서만 동작합니다(`track_record_changes`). 앱 창은 문서를
     열거나 다시 불러올 때(`adopt`)와 복구본을 복원할 때 켜고, CLI·MCP·병합처럼 켜지 않은 모델은 비용을 내지 않습니다.
   - 변경 단위는 node 하나(그 node의 레코드·modifier stack·layout record·가이드와, 그 node가 target root인 Binding이 나오는지),
     Binding 하나, View 변수·Variant 전체, 문서 정의입니다. 모델의 영속 레코드를 바꾸는 메서드마다 그 단위를 단조 시점과 함께
     남깁니다(단위마다 항목 하나). node를 지우거나 되돌리면 그 node가 target root인 Binding이 레코드에 나오는지가 바뀌므로, 모델은
     (target root, binding) 색인을 들어 그 Binding을 node 수와 무관하게 찾습니다.
   - 유지 규칙: 영속 레코드에 닿는 필드를 바꾸는 `DocumentModel`의 `&mut self` 메서드는 바꾼 단위를 표시합니다(구조체 문서). 표시가
     빠진 메서드가 생기면 자동 저장이 그 편집을 조용히 잃으므로 두 장치로 지킵니다. document 시험
     `model::tests::mutating_methods_are_pinned_with_their_record_marks`가 `model.rs`의 `&mut self` 메서드 목록을 표시하는 것과 영속
     레코드 밖인 것으로 나눠 고정하고(표시하는 쪽은 본문에 표시 호출이 있어야 함), 메서드를 더하거나 이름을 바꾸면 실패합니다.
     debug build의 앱 창 캡처(`snapshot_of`)는 증분으로 만든 snapshot마다 기준 레코드에 증분을 합친 값을 `to_records`와 대조하고
     다르면 멈춥니다. release 캡처 비용에는 들지 않습니다.
   - `DocumentModel::record_delta_since(시점)`은 그 시점 뒤에 바뀐 단위의 지금 값(`RecordDelta`)만 모읍니다.
     `DocumentRecords::with_delta`가 그 시점의 레코드에 합치면 지금의 `to_records`와 같은 레코드(canonical 순서)가 됩니다. 기록
     시점은 기록마다 새로 주는 값(lineage)과 단조 시계라, 다른 모델이나 다시 켠 기록의 시점으로는 증분을 세지 않습니다.
   - 공유 snapshot(`SharedSnapshot`)은 레코드 전체 대신 (기준 레코드, 그 시점, 그 뒤 증분)을 담습니다. 기준은 직전 snapshot의 합친
     레코드이고, 직전 snapshot을 아직 합치지 않았으면 그 기준입니다(기다리지 않음). 레코드를 합치는 일은 snapshot을 처음 읽는
     thread(자동 저장 writer, 복구 worker, Save Now)가 한 번만 하고, 합친 뒤 기준 레코드를 놓습니다.
   - 첫 기준은 열 때의 레코드입니다. 원본에서 읽은 레코드(증분 인코딩 기준 `SavedSource`, ADR-0150)가 있으면 같은 값을 쓰고, 없으면
     (chunk 전용 session 등) 열 때 한 번 만듭니다. 복구본을 복원할 때는 복구본을 읽어 모델을 만드는 worker가 그 모델의 레코드도
     만들고, document thread의 복원 job은 그것을 첫 기준으로 둡니다(`ProjectWindowSession::seed_record_snapshot`). 그래서 복원 뒤
     첫 캡처도 바뀐 단위만 복사합니다.
   - 저장한 snapshot의 합친 레코드는 이전처럼 다음 증분 인코딩의 기준(`SavedSource`)이 됩니다. Save Now를 document thread에서
     하는 것(ADR-0072 결정 3)은 바꾸지 않습니다.
2. **감시기 없는 대체 경로는 원본 파일 수 한도까지의 원본을 봅니다.** 지문의 항목 예산은 `MAX_PROJECT_FILES`(32,768)의 두
   배입니다. 원본 파일 수 한도만큼의 원본 파일과 같은 수의 폴더·다른 파일 몫입니다. 원본 읽기의 한도는 `.stellar.yaml` 파일
   수만 세고 폴더·다른 파일 수는 세지 않으므로, 읽을 수 있는 원본의 파일이 모두 지문에 드는 것은 `design/` 아래 원본이 아닌
   항목(폴더 포함)이 32,768개 이하일 때입니다. 그보다 많으면 이름순으로 뒤에 오는 원본의 변화를 놓칠 수 있습니다(남는 한계,
   Consequences). 예산은 남겨 둡니다(`design/` 아래에 원본이 아닌 항목이 아무리 많아도 poll 하나의 비용이 묶임).
3. **외부 변경 감시기는 프로젝트마다 따로 시작합니다.** 감시 thread는 새 프로젝트를 보면 시작 thread
   (`stellar-external-watch-start`)를 띄우고, 끝난 감시만 channel로 받아 씁니다. 그래서 한 프로젝트의 느린 시작이 다른 프로젝트의
   poll을 멈추지 않습니다. 시작하는 동안 닫힌 프로젝트의 감시는 버립니다. thread를 만들 수 없으면 감시 thread에서 시작합니다(이전
   동작). 시작 전의 변화는 이전처럼 시작 직후 첫 poll이 한 번 반영합니다.
4. **document thread stack은 2 MiB로 명시합니다**(`DOCUMENT_THREAD_STACK_BYTES`). 설치된 Rust std 문서(nightly 1.102)는 spawn한
   thread의 기본 stack을 "지금 Tier-1 플랫폼에서 2 MiB, 바뀔 수 있음"으로 적고, `RUST_MIN_STACK`이 바꾸며 `Builder::stack_size`가
   그 값을 이긴다고 적습니다. 그래서 지금과 같은 값을 명시해 실행 환경과 toolchain 기본값이 줄이지 못하게 합니다. debug 최악 식
   문장(약 1,056 KiB)에 약 2배 여유입니다. 시험이 이 thread의 job에서 그 문장이 든 token 원본을 읽습니다.
5. **Save Now의 잠금 대기를 writer thread로 옮기지 않습니다.** Save Now는 document thread job 안에서 저장 잠금을 잡으므로
   (ADR-0072 결정 3), 거기서 기다리면 그동안 편집·그리기 job이 멈춥니다. Save Now 전체를 writer로 보내는 일은 ADR-0072
   Alternatives의 후속(완료 event와 창 닫기 순서가 바뀜)이고 이 결정의 범위가 아닙니다. `Busy`는 이미 일시적 실패이고(편집은
   메모리에 남고, 자동 저장이 `max_delay_ms` 뒤 다시 시도하며, 창 닫기는 D6 시트의 "다시 시도"), 원인은 자식 프로세스를 만드는
   동안만 남는 잠금입니다. 그래서 동작을 바꾸지 않습니다.

## Alternatives

| 대안 | 판단 |
|---|---|
| 모델의 지도를 영속 자료구조(구조 공유)로 바꿔 캡처를 모델 복제 한 번으로 함 | 채택하지 않음. `NodeColumns`·ID registry·payload 지도 등 모델 내부와 그 읽기 경로를 모두 바꾸고 새 crate가 필요합니다. 변경 기록은 기존 메서드에 표시 한 줄씩이면 됩니다 |
| 창 history의 `ChangeSet`으로 바뀐 node를 셈 | 채택하지 않음. `ChangeSet`은 무효화 입력이라 영속 레코드 변경을 빠짐없이 센다는 계약이 없습니다. 하나라도 빠지면 저장이 편집을 잃습니다 |
| payload를 `Arc`로 들어 `to_records` 복사를 싸게 함 | 채택하지 않음. 레코드 목록 자체가 node 수만큼이라 비용이 여전히 문서 크기에 비례합니다(50k에서 2 ms를 넘을 것) |
| 기록을 모든 모델에서 늘 켬 | 채택하지 않음. CLI 일괄 편집·migration·병합이 변경마다 기록 비용과 메모리를 냅니다. 증분이 필요한 쪽은 앱 창뿐입니다 |
| 기준을 마지막 저장 레코드(`SavedSource`)로만 둠(점검의 제안) | 채택하지 않음. 원본이 없는 chunk 전용 session과 복구 체크포인트에는 저장 기록이 없고, 저장 사이에 캡처가 여럿이면 증분이 커집니다. 직전 snapshot을 기준으로 두면 두 경우가 같고 증분은 직전 캡처 뒤만입니다 |
| 모델 필드를 바꾸는 길을 표시까지 하는 접근자 하나로 모아 표시를 빠뜨릴 수 없게 함 | 채택하지 않음. 모델의 `&mut self` 메서드와 그 안의 갱신을 모두 바꾸는 구조 변경이고, 지금 메서드는 모두 표시합니다. 새 메서드와 빠진 표시는 목록 시험과 debug 대조가 잡습니다 |
| 복원 job(document thread)에서 `to_records`로 첫 기준을 만듦 | 채택하지 않음. 레코드 전체 복사를 첫 캡처에서 복원 job으로 옮길 뿐이라 큰 문서에서 2 ms를 넘습니다. 복구본을 읽는 worker가 이미 모델을 만들므로 레코드도 거기서 만듭니다 |
| 지문 항목 예산을 없앰 | 채택하지 않음. `design/` 아래 원본이 아닌 파일이 많으면 poll 하나가 끝없이 길어질 수 있습니다 |
| 감시기 시작을 thread pool 하나에서 차례로 | 채택하지 않음. 느린 시작 하나가 다른 프로젝트의 시작을 다시 막습니다. 열린 프로젝트 수가 적어 시작마다 thread 하나가 단순합니다 |
| document thread stack을 4\~8 MiB로 늘림 | 이번에는 채택하지 않음. 잰 최악 입력이 2 MiB 안이고 시험이 그 경로를 지킵니다. 필요량이 늘면 시험이 process 중단으로 알립니다 |
| Save Now가 `Busy`에서 짧게 기다림 | 채택하지 않음(결정 5). document thread를 막습니다 |

## Consequences

- 캡처가 document thread에서 하는 일은 직전 snapshot 뒤에 바뀐 단위의 복사, 문서 정의 복사(정의가 바뀐 경우), 영속 Context
  복사입니다. 이름 하나를 바꾼 뒤의 캡처는 문서 크기와 거의 무관합니다(Performance). 대규모 paste·delete처럼 바뀐 단위가 많으면
  그만큼 듭니다.
- writer(또는 복구 worker, Save Now)가 레코드를 합치므로 그쪽에 이전 캡처의 레코드 전체 복사 비용이 옮겨 갑니다. 자동 저장 쓰기는
  writer thread라 입력을 기다리게 하지 않습니다. Save Now는 이전처럼 document thread에서 저장 전체를 합니다(ADR-0072 결정 3).
- 합치기 전까지 snapshot은 기준 레코드를 함께 쥐고, 합친 뒤 놓습니다. 직전 snapshot을 합치지 않고 버렸으면(쓰기 전 종료 등) 다음
  캡처는 그 기준을 이어 써서 증분이 그만큼 큽니다.
- 변경 기록의 크기는 기록을 켠 뒤 바뀐 서로 다른 단위 수입니다(단위마다 항목 하나). 지운 node의 항목도 남습니다. 문서를 다시
  열면 새 기록입니다.
- 창은 열 때부터 첫 기준 레코드를 snapshot cache에 쥡니다. 원본에서 읽은 열기는 `SavedSource`와 같은 값이라 더 들지 않고, 원본
  기록이 없는 열기(chunk 전용 등)와 복원은 레코드 사본 하나를 첫 캡처 전부터 쥡니다. 이전에도 첫 캡처 뒤로는 snapshot cache가
  레코드 사본 하나를 쥐었으므로, 늘어난 것은 첫 캡처 전 구간입니다.
- 유지 규칙의 두 장치는 표시를 빠뜨린 새 메서드(목록 시험)와, 시험·개발 실행이 지나는 경로에서 빠뜨린 표시(debug 대조)를 잡습니다.
  필드가 private이라 다른 파일은 모델 필드를 바꿀 수 없고 `impl DocumentModel`도 `model.rs` 하나입니다. 목록 시험은 그 안의
  메서드만 보므로, `model.rs`의 자유 함수가 모델을 받아 필드를 바꾸면 잡지 못합니다(지금은 없음). debug 대조는 debug build
  캡처마다 레코드 전체를 두 번 만듭니다.
- 합친 레코드는 `to_records`와 같으므로 저장 bytes는 이전과 같습니다(시험: document `model::tests::record_delta_since_a_stamp_rebuilds_the_current_records`
  무작위 편집 48개 문서, runtime `window_session::source_tests::capture_holds_only_the_changes_and_the_writer_merges_the_saved_records`,
  복원 뒤 `app::recovery::lifecycle_tests::restored_checkpoint_seeds_the_autosave_capture_base`).
- 감시기 없는 대체 경로가 원본 파일 수 한도까지의 원본 변화를 봅니다(시험 `the_fallback_fingerprint_sees_a_change_past_sixteen_thousand_entries`).
  `design/` 아래 원본이 아닌 항목(폴더 포함)이 32,768개를 넘고 이름순으로 원본보다 앞에 오면, 읽을 수 있는 원본이어도 뒤쪽
  파일의 변화를 여전히 놓칩니다. 감시기가 있는 경로(FSEvents)는 이 예산과 무관합니다.
- 한 프로젝트의 감시 시작이 느려도 다른 프로젝트의 외부 변경은 반영됩니다(시험 `a_slow_watch_start_does_not_hold_back_another_projects_changes`,
  시험 전용 지연 30초). 시작 thread는 시작마다 하나 생겼다가 끝납니다.
- document thread stack이 실행 환경과 무관하게 2 MiB입니다(시험 `the_worst_formula_token_source_reads_on_the_document_thread`).
- Save Now가 드물게 `Busy`를 받는 일은 남습니다(결정 5).

## Compatibility

- 저장 형식·FFI·CLI·MCP 출력 변경은 없습니다. 같은 모델은 같은 bytes로 저장됩니다.
- 공개 API(document): `DocumentModel::track_record_changes`·`record_stamp`·`record_delta_since`, `RecordStamp`, `RecordDelta`,
  `DocumentRecords::with_delta`가 생겼습니다. 기존 함수의 동작은 같습니다.
- 공개 API(runtime): `DOCUMENT_THREAD_STACK_BYTES`가 생겼습니다. 같은 묶음의 ADR-0154 개정이 `ExternalSync::StyleDefaults`와
  `WindowSessionLoadError::Manifest`를 더합니다.

## Performance

Release, Apple M3 Max, macOS 27.2, 다른 작업이 함께 돌아 load average 27\~39(REF-MAC 판정 아님). 시작점(`58976e04`)과 이 결정의
release 시험 binary를 같은 조건에서 3회씩 번갈아 실행했고, 실행 하나가 이름 하나를 바꾼 뒤 캡처·쓰기·반영을 7번 잽니다. 측정
문서는 View 하나에 Frame 500개씩 둔 여러 View 문서이고, 열린 session이 chunk 전용이 아님을 시험이 확인합니다. 재현:
`cargo test -p stellar-runtime --release --lib app::autosave::tests::measure_document_thread_occupancy -- --ignored --nocapture`

| Frame 수 | 캡처(document thread) 전 | 캡처 후 | 쓰기(writer) 전 | 쓰기 후 |
|---|---|---|---|---|
| 2,000 | 0.38\~1.97 ms | 0.01\~0.02 ms | 98\~232 ms | 107\~208 ms |
| 20,000 | 4.52\~9.90 ms | 0.01\~0.30 ms | 147\~373 ms | 147\~906 ms |

- 판정 기준은 §6.3의 document thread 단일 점유 2 ms입니다. 전에는 20,000 Frame 21회 모두 2 ms를 넘었고, 후에는 42회 모두(2,000·
  20,000 Frame) 0.30 ms 이하입니다. 0.30 ms는 한 회이고 나머지는 0.03 ms 이하입니다.
- 쓰기는 부하가 커서 회차마다 크게 흔들립니다(20,000 Frame 후 906 ms 한 회). 쓰기에 레코드 합치기(이전 캡처의 복사 비용, 위 표의
  전 캡처 값 정도)가 더해졌지만 이 부하에서는 그 차이를 가려 내지 못했습니다. 반영(document thread)은 전후 모두 0.21 ms 이하입니다.
- 열 때 한 번 첫 기준을 만듭니다. 원본에서 읽은 열기는 이미 만든 레코드를 함께 쓰므로 비용이 늘지 않고, 그 밖의 열기는
  `to_records` 한 번이 더해집니다. 복원은 그 `to_records`를 복구본을 읽는 worker에서 하므로 document thread 비용이 늘지 않습니다.
- 변경 기록은 기록을 켠 모델에서 레코드를 바꾸는 호출마다 지도 두 개에 항목 하나를 넣거나 옮깁니다.

## Security

- 새 입력이나 파일 위치는 없습니다. 감시기 없는 대체 경로가 보는 항목 수가 늘었지만 상한이 있습니다.
- document thread stack을 명시해 `RUST_MIN_STACK`처럼 실행 환경이 정하는 값이 식 문장 parser의 stack 전제를 깨지 못합니다.

## Migration

없음. 기존 프로젝트와 저장 형식은 그대로입니다.
