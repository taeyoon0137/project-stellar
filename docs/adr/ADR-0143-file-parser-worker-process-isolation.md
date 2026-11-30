# ADR-0143: 이미지·font parser를 정책으로 별도 worker process에서 실행한다

## Status

Accepted (2026-11-24). engine lane `parser-isolation`의 결정입니다(XVI.7.4). 보호 경로(`crates/storage`·`crates/core-types`·
`crates/ffi`·`schemas`·`config/performance-budgets.yaml`)는 바꾸지 않습니다. 셸 FFI와 Swift UI는 더하지 않습니다(사용자
방향 2026-11-23).

## Context

- 앱은 신뢰하지 않는 파일 bytes를 직접 해석합니다. PNG는 `stellar_export::png::decode::decode_png`(이미지 asset 내보내기·
  golden), font는 `stellar_text::shaping::FontFace::from_bytes`와 그 뒤 lazy table 읽기(cmap·GSUB·GPOS·`glyf`·`CFF`)입니다.
  두 parser는 순수 Rust이고 무 panic 계약을 두지만, release는 `panic = "abort"`라 계약을 어긴 입력 하나가 앱 전체를
  끝냅니다. 압축 폭탄처럼 형식은 맞지만 메모리를 크게 쓰는 입력도 앱 process의 메모리를 씁니다.
- XI.7.1은 decoder를 worker thread 전용으로 정했고 XII.1.4는 worker pool class를 나눴습니다. thread는 crash와 메모리를
  앱과 공유합니다. XVI.7.4는 process 격리 interface를 정의하고, 처음에는 flag로 켜도록 요구합니다.
- crate 방향: `assets`는 `storage`·`core-types`, `text`는 `core-types`만 의존합니다. PNG decoder는 `export`(scene 위)에
  있으므로 `assets`가 PNG decoder를 부를 수 없습니다.

## Decision

1. **정책과 위치.** `stellar_assets::isolate::ParserIsolation`은 `InProcess`(기본값)와 `Worker(WorkerProcess)` 두 값입니다.
   설정 flag 문자열 `in-process`·`worker`로 만듭니다(`ParserIsolation::from_flag`). compile-time cargo feature가 아니라
   runtime 정책 값으로 둡니다. 같은 build에서 두 경로를 같은 시험으로 비교할 수 있고, 앱·CLI가 설정으로 켤 수 있기
   때문입니다. 기본값이 in-process이므로 정책을 켜지 않은 호출의 동작은 바뀌지 않습니다.
2. **한 parser, 두 실행 위치.** 작업 단위는 `IsolatedJob` trait입니다: `run`(parser 호출), 요청·결과·거부 codec.
   `run_isolated(policy, job)`은 in-process이면 `run`을 바로 부르고, worker이면 요청 frame을 보내 같은 `run`의 결과를 같은
   codec으로 되읽습니다. worker 실행 파일은 `respond::<J>`로 같은 job에 응답합니다. 따라서 worker 상한(결정 4) 안에서
   결과와 typed 거부는 두 정책에서 같은 값입니다(통합 시험이 정상·잘린·거대 table 입력마다 비교). 상한에 닿은 입력은
   in-process에서 결과가 나오더라도 worker 정책에서는 typed 거부가 아니라 진단(`MemoryLimitExceeded`·`TimedOut`)입니다.
   - 일반 부분(frame·payload codec·정책·감시·진단·`IsolatedJob`)은 `crates/assets/src/isolate*`입니다. parser를 모르는
     부분이라 `assets`의 의존을 늘리지 않습니다.
   - font 검사 parser는 `crates/text/src/isolate.rs`의 `probe_font`입니다(결정 5).
   - job 정의(`PngDecodeJob`·`FontProbeJob`과 payload codec)와 worker 실행 파일은 새 crate `tools/stellar-parser-worker`
     (library + `stellar-parser-worker` binary)입니다. 허용 직접 의존은 `assets`·`text`·`export`이고, 전이적으로도
     `project`·`ops`·`runtime`·`ffi`·`local-ipc`·`mcp-core`·`agent-host`·`agent-edit`에 닿지 않습니다(crate graph 검사).
     host(앱 runtime·CLI)가 정책을 켜려면 이 library의 job을 씁니다. 그 연결은 이 결정의 범위 밖입니다(Consequences).
3. **frame 형식과 전달.** 요청 하나에 process 하나입니다. host는 요청 frame을 이름 없는 임시 파일(`0600`, `create_new`,
   쓰기 전에 이름 삭제)에 쓰고 그 파일을 worker의 stdin으로 넘깁니다. host가 pipe에 쓰지 않으므로, 요청을 다 읽기 전에
   끝난 worker 때문에 SIGPIPE를 무시하지 않는 host(앱 셸)가 끝나는 일이 없습니다. worker는 stdout에 응답 frame 하나를
   쓰고 끝나고, host는 pipe를 읽기만 합니다. header는 24 byte, little-endian 고정 폭입니다.
   - 요청: magic `SPWQ`, 판 1(`u16`), parser 종류(`u16`: 1 = PNG decode, 2 = font 검사), worker 메모리 상한(`u64`, 0 = 없음),
     payload 길이(`u64`).
   - 응답: magic `SPWR`, 판, 같은 종류, 상태(`u16`: 0 Parsed, 1 Rejected, 2 BadRequest), 예약 6 byte(0), payload 길이.
   - payload 값은 `PayloadWriter`·`PayloadReader` 하나로만 씁니다. 가변 길이는 `u64` 길이 접두이고, 길이가 남은 bytes보다
     길면 할당 전에 거부합니다. host는 worker 응답도 신뢰하지 않습니다(예: RGBA 길이가 너비×높이×4와 다르면 거부).
   - 판을 올리지 않는 한 위 형식은 바꾸지 않습니다. 이 frame은 같은 build의 host와 worker 사이에서만 쓰고 파일로 저장하지
     않습니다.
4. **상한.** `WorkerLimits`(잠정 기본값):
   - 시간: 10초 wall-clock. host가 넘으면 강제 종료(SIGKILL)합니다.
   - 메모리: 1 GiB. worker의 global allocator(`CappedAllocator`)가 요청 header를 읽은 직후 상한을 정하고, 할당 합이 넘는
     순간 할당 없이 stderr 표시를 쓰고 종료 code 86으로 `_exit`합니다. null 반환은 parser마다 다른 경로(abort·panic)로
     끝나 원인을 구별할 수 없으므로 code 하나로 모읍니다. macOS는 `RLIMIT_AS`를 강제하지 않아 rlimit을 쓰지 않습니다.
   - 요청: 512 MiB + 4 KiB(`config/asset-import.yaml` 단일 파일 상한). 넘으면 worker를 띄우지 않습니다.
   - 응답: 288 MiB(PNG decoder 최대 출력 64 Mi pixel × 4 byte + 여유). 넘으면 읽기를 멈추고 강제 종료합니다.
   - stderr: 앞 4 KiB만 진단 발췌로 남기고 나머지는 읽어 버립니다(worker가 쓰기에서 막히지 않게).
5. **font 검사.** font parser는 lazy라 load만으로는 위험 경로를 지나지 않습니다. `probe_font`는 face load(table directory·
   metric table), 표본 문자열(기본 Latin 표본, 최대 512자)의 cmap 조회와 shaping(GSUB·GPOS), shaping glyph(최대 512개)의
   외곽선을 차례로 실행하고 metric과 수를 보고합니다. 앱은 worker 검사를 통과한 bytes를 앱 안에서 다시 로드합니다.
   parser는 결정론적이라 같은 bytes는 같은 경로를 같은 결과로 지납니다. 표본 밖 문자·glyph의 lazy 읽기는 검사하지
   않으며 기존 무 panic 계약이 맡습니다. font file 상한은 256 MiB입니다.
6. **PNG decode.** parser는 `decode_png` 하나이고 결과는 `DecodedPng` 그대로입니다. 거부는 두 경로가 같은 값이 되도록
   `PngRejection { kind, message }`(message = `PngDecodeError` 표시 문자열)로 옮깁니다.
7. **진단.** 어떤 실패든 host는 `WorkerDiagnostic { kind, failure, exit, elapsed, stderr_excerpt }`를 받고 계속 실행됩니다.
   `failure`는 RequestTooLarge, SpawnFailed, TimedOut, MemoryLimitExceeded(code 86), ReplyTooLarge, Crashed(signal·0이
   아닌 code), NoReply, MalformedReply, KindMismatch, BadRequest, Io입니다. typed 거부(잘린 PNG 등)는 진단이 아니라
   `Ok(Err(rejection))`입니다.
8. **worker 환경.** 환경 변수를 비우고(`env_clear`) 작업 폴더를 `/`로 둡니다. worker에게는 경로가 아니라 bytes만 넘깁니다.
   인자를 받으면 사용법 오류(64), frame이 아닌 입력이면 응답 없이 65로 끝납니다.

## Alternatives

- **thread·`catch_unwind` 격리**: release가 `panic = "abort"`이고 abort·segfault·메모리 고갈은 잡을 수 없어 탈락.
- **cargo feature로 worker 경로를 켬**: 계획서 문구는 feature flag지만, compile-time 분기는 두 경로를 같은 build에서
  비교할 수 없고 설정으로 켤 수 없어 runtime 정책 값으로 대신했습니다.
- **상주 worker pool**: 요청마다 spawn 비용(수 ms)이 없지만, 한 입력의 crash·메모리 누적이 다음 요청에 남습니다. 초기에는
  요청당 process로 두고, 측정 뒤 재사용을 검토합니다.
- **macOS sandbox profile(seatbelt)·rlimit**: 파일·네트워크 접근까지 막지만 platform 전용 API·unsafe FFI가 필요합니다.
  이 결정은 crash·메모리·시간 격리까지이며 OS sandbox는 후속입니다.
- **요청을 stdin pipe에 씀**: 복사가 하나 적지만 worker가 먼저 끝나면 host가 SIGPIPE를 받습니다. Rust 실행 파일은
  SIGPIPE를 무시하지만 Swift 셸이 띄운 앱 process는 그렇지 않고, pipe에 `F_SETNOSIGPIPE`를 거는 것은 unsafe FFI라
  임시 파일로 대신했습니다.
- **parser crate마다 frame 구현**: 같은 frame을 여러 곳에서 해석하게 되어 탈락. frame과 payload 기본 codec은 `assets` 한
  곳이고, job codec은 worker crate 한 곳입니다.

## Consequences

- 정책을 켜면 parser crash·메모리 폭주·무한 loop가 앱이 아니라 worker만 끝냅니다. 통합 시험이 압축 폭탄 PNG(메모리
  상한), 시간 상한, 잘린 PNG, 거대 table font, frame이 아닌 입력, signal 종료(흉내 worker)를 확인합니다.
- 앱 runtime·`stellar` CLI·MCP의 실제 호출 지점(`ops::export_png` image asset, runtime font loader, project font import)은
  아직 in-process parser를 직접 부릅니다. 정책 연결과 설정 key, 앱 bundle에 worker 실행 파일을 넣는 일은 후속입니다.
  `stellar-cli`는 `ops`·`diagnostics`만 직접 의존하므로 CLI 연결은 `ops`를 통해야 합니다.
- `project::fonts::sfnt::read_font_file`(container probe·이름)은 이 결정의 job에 없습니다. 같은 job 방식으로 더할 수 있습니다.
- 기본 메모리 상한 1 GiB는 PNG decoder 최대 출력(256 MiB)과 응답 사본보다 크지만, 해제 buffer가 큰 입력(예: 최대 pixel
  수의 16-bit RGBA PNG는 해제 data만 약 576 MiB)은 입력 사본과 합쳐 상한을 넘을 수 있습니다. 그런 입력은 worker 정책에서
  `MemoryLimitExceeded` 진단입니다. 호출 지점을 연결할 때 decoder 상한(`DecodeLimits`)과 worker 상한을 함께 정합니다.

## Compatibility

저장 형식·FFI·schema 변경은 없습니다. 공개 API는 `stellar_assets::isolate`, `stellar_text::isolate`, `stellar-parser-worker`
library가 새로 생깁니다. frame은 같은 build 안에서만 쓰며 판 번호로 구별합니다.

## Performance

기본 정책(in-process)은 비용이 없습니다. worker 정책은 요청마다 process 시작(수 ms)과 요청 임시 파일 쓰기(page cache)가
더해집니다. 복사는 다음과 같습니다.

- host 요청: job의 요청 payload 1벌(`encode_request`). header와 payload는 이어 붙이지 않고 임시 파일에 바로 씁니다.
- worker: 요청 payload와 job 입력이 해석 중에만 함께 있고, payload는 해석 직후, job 입력은 parser 실행 직후 놓습니다.
  응답 때는 parser 결과와 응답 payload 2벌이 있습니다.
- host 응답: stdout buffer에서 header만 떼어 payload로 쓰고(새 할당 없음), 결과 값으로 해석할 때 1벌 복사합니다.

성능 예산 파일은 바꾸지 않습니다.

## Security

신뢰하지 않는 parser 입력의 crash·메모리·시간 영향을 앱에서 떼어 냅니다. worker는 환경 변수·경로를 받지 않습니다. stderr
발췌는 로컬 진단이며, 원격 전송 전에는 진단 scanner(XVI.8.2)를 거칩니다. OS 수준 파일·네트워크 차단은 아직 없습니다.

## Migration

없음. 기존 호출은 그대로 in-process입니다.

## 개정(2026-11-30, worker 실행 파일을 앱 bundle에 넣을 때의 출시 inventory)

1. **bundle 후속은 출시 inventory와 함께 바꿉니다.** Consequences의 후속 "앱 bundle에 worker 실행 파일을 넣는 일"은 출시
   inventory `release_build`(ADR-0144 결정 5)의 형식과 검사를 같은 변경에서 바꿔야 합니다. 지금 `release_build`는 Rust 코어
   package 하나(`stellar-ffi`)와 번들 추가 실행 파일 없음을 전제로 합니다. 그래서 build phase에 worker 빌드만 더하면
   inventory 검사가 실패하고, inventory에 실행 파일 이름만 더하면 worker package의 feature와 의존 도달이 검사 밖에
   남습니다. 바꿀 형식(여러 package, 번들 실행 파일과 그것을 만드는 package)과 검사는 ADR-0144 개정(같은 날짜) 한 곳에
   적습니다.
2. worker crate는 `export`(inert 기능 crate)에 직접 의존하지만, `export`는 이미 `stellar-ffi`에 링크되어 있으므로 `export`의
   링크 정책 판정은 바뀌지 않습니다.

- 호환성: 이 개정은 후속 작업의 범위만 정합니다. 코드·저장 형식·FFI 변경은 없습니다.

## 개정(2026-12-01, 호출 지점 연결과 PNG 검사 job)

1. **호출 지점 연결은 ADR-0160이 정합니다.** Consequences의 후속 중 정책 연결과 설정 key는 ADR-0160으로 닫습니다. 저장 View
   내보내기의 이미지 asset과 앱 runtime의 project 글꼴 loader가 사용자 설정(`STELLAR_PARSER_ISOLATION`)과 프로젝트 신뢰로 정한
   정책을 씁니다. project 글꼴 가져오기는 검사를 인자로 받는 서명으로 바꿨고, 아직 제품 호출자가 없습니다. 신뢰하지 않은
   프로젝트의 기본은 worker이고, worker가 결과를 내지 못하면 in-process로 대신 해석하지 않습니다. 정책 값
   `ParserIsolation`의 기본값(in-process)과 `from_flag`는 그대로입니다. 앱 bundle에 worker를 넣는 일은 여전히 후속입니다(이
   ADR 개정 2026-11-30, ADR-0144 개정).
2. **parser 종류 `PngCheck`(code 3)를 더합니다.** 결정 3의 종류 목록에 PNG 검사가 생깁니다. parser는 결정 6과 같은
   `decode_png`이고, 결과는 pixel 없는 크기·형식(`PngSummary`)입니다. 거부 값과 payload codec은 PNG decode와 같습니다.
   frame은 같은 build의 host와 worker 사이에서만 쓰므로 판 번호(1)는 올리지 않습니다. 모르는 code를 받은 worker는
   지금처럼 응답 없이 끝납니다(65).
3. Consequences의 "호출 지점을 연결할 때 decoder 상한과 worker 상한을 함께 정합니다"는 PNG 검사에서 worker 메모리 상한을
   decoder 상한에서 계산하는 것으로 정했습니다(ADR-0160 결정 5). 내보내기 이미지 asset은 `DecodeLimits::default()`(앱 안 렌더
   재해석과 같은 값)로 검사하고, 그 검사의 worker 메모리 상한은 `png_check_memory_bytes`(기본 상한에서 2337 MiB + 입력 × 8)
   이상입니다. 결정 4의 기본 1 GiB를 그대로 쓰면 이 Consequences가 예로 든 입력(최대 pixel 수의 16-bit RGBA, 8192²)이
   `MemoryLimitExceeded`였습니다(필요한 상한 1282 MiB). PNG decode job(`PngDecodeJob`)과 font 검사 job은 그대로 결정 4의
   기본값을 씁니다.

- 호환성: 저장 형식·FFI 변경 없음. worker frame에 종류 값 하나가 늘어납니다.
