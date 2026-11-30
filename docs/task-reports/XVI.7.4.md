# 작업 보고서: XVI.7.4 file parser worker process 격리

- WBS: XVI.7.4
- 작업명: file parser worker process 격리 interface를 정의하고 이미지·font parser를 선택적으로 worker에서 실행
- 상태: 완료 (`[x]` 후보)
- 선행: XI.7.1, XIII.6.1, XII.1.4
- 결정: ADR-0143

## 필수 실행 환경

- `DEV-MAC` (순수 Rust, 로컬 검증). worker 실행 파일은 `cargo test`가 같이 build한 `stellar-parser-worker`이고, 흉내 worker는
  `/bin/sh` 명령입니다.

## 변경 파일 목록

- `crates/assets/src/isolate.rs`(신규) — 정책 `ParserIsolation`(기본 in-process, flag `in-process`·`worker`), `IsolatedJob`,
  `run_isolated`, `respond`.
- `crates/assets/src/isolate/frame.rs`(신규) — 요청·응답 frame(24 byte header), `ParserKind`, `ReplyStatus`, `PayloadWriter`·
  `PayloadReader`, `FrameError`.
- `crates/assets/src/isolate/supervisor.rs`(신규) — `WorkerProcess`, `WorkerLimits`, `run_worker`(임시 파일 stdin, 시간 상한
  강제 종료, 응답 상한, stderr 발췌), `WorkerDiagnostic`·`WorkerFailure`·`WorkerExit`.
- `crates/assets/src/lib.rs` — `pub mod isolate;` 등록.
- `crates/text/src/isolate.rs`(신규) — `probe_font`(face load → cmap → 표본 shaping → glyph 외곽선), `FontProbeRequest`·
  `FontProbeReport`·`FontProbeError`.
- `crates/text/src/lib.rs` — `pub mod isolate;` 등록.
- `tools/stellar-parser-worker/`(신규 crate) — `Cargo.toml`, `src/lib.rs`, `src/png.rs`(`PngDecodeJob`, `PngRejection`,
  `decode_png_isolated`), `src/font.rs`(`FontProbeJob`, `probe_font_isolated`), `src/serve.rs`, `src/alloc.rs`
  (`CappedAllocator`), `src/main.rs`(실행 파일), `tests/isolation.rs`(통합 시험).
- `Cargo.toml`·`Cargo.lock` — workspace member 등록.
- `tools/xtask/src/crate_graph.rs`·`tools/xtask/src/crate_graph/reach.rs`·`docs/architecture/crate-dependency-graph.md` — 새
  crate의 허용 직접 의존(assets·text·export)과 전이 도달 금지 규칙 등록.
- `docs/adr/ADR-0143-file-parser-worker-process-isolation.md`(신규), `docs/task-reports/XVI.7.4.md`(신규).

## 구현 요약

- **한 parser, 두 실행 위치**: `run_isolated(policy, job)`은 in-process이면 `job.run()`을 바로 부르고, worker이면 요청 frame을
  보내 worker가 같은 `run()`을 실행한 결과를 같은 codec으로 되읽습니다. PNG는 `decode_png`, font는 `probe_font` 하나뿐입니다.
- **기본 in-process, 정책으로 켬**: `ParserIsolation::default()`는 `InProcess`입니다. 계획서의 "feature flag"는 compile-time
  cargo feature가 아니라 runtime 정책 값으로 구현했습니다(ADR-0143 결정 1과 Alternatives).
- **상한**: 시간은 host가 SIGKILL, 메모리는 worker allocator가 상한을 넘는 순간 종료 code 86으로 `_exit`, 요청이 상한을
  넘으면 spawn하지 않음, 응답이 상한을 넘으면 읽기를 멈추고 강제 종료. 기본값은 10초·1 GiB·요청 512 MiB+4 KiB·응답 288 MiB.
- **진단**: signal·0이 아닌 code·메모리 상한·시간 초과·응답 없음·잘못된 frame·종류 불일치·BadRequest는 모두
  `WorkerDiagnostic`(원인, 종료 상태, 걸린 시간, stderr 앞 4 KiB)입니다. typed 거부는 `Ok(Err(..))`로 in-process와 같은 값입니다.
- **SIGPIPE 방지**: host는 요청을 pipe가 아니라 이름 없는 `0600` 임시 파일로 worker stdin에 넘깁니다. 요청을 다 읽기 전에
  worker가 끝나도 SIGPIPE를 무시하지 않는 앱 process가 끝나지 않습니다.
- **worker 환경**: 환경 변수 비움, 작업 폴더 `/`, 경로가 아닌 bytes만 전달. 인자를 받으면 64, frame이 아닌 입력이면 응답
  없이 65로 끝납니다.

## 실행한 명령 / 검증 (`DEV-MAC`)

| 명령 | 결과 |
|---|---|
| `cargo test -p stellar-parser-worker -p stellar-assets -p stellar-text` | 모두 통과(assets 164, text 123, worker lib 6, worker 통합 9 등, 실패 0) |
| `cargo clippy -p stellar-assets -p stellar-text -p stellar-parser-worker -p xtask --all-targets --locked -- -D warnings` | 경고 0 |
| `cargo fmt --all -- --check` | 통과 |
| `cargo xtask validate-crate-graph` | exit 0 |
| `cargo test -p xtask` | 209 통과 |

| 검사 | 결과 |
|---|---|
| 압축 폭탄 PNG(2048×2048 gray, IDAT 약 26 KiB)를 메모리 상한 8 MiB worker로 보냄 → `MemoryLimitExceeded`, 종료 code 86, stderr 표시. 같은 host에서 다음 정상 PNG decode 성공 (`compression_bomb_hits_the_worker_memory_limit_and_the_host_continues`) | 통과 |
| 같은 폭탄을 시간 상한 1 ms로 → `TimedOut` (`slow_parse_is_killed_at_the_time_limit`) | 통과 |
| 잘린 PNG 8가지 길이 → in-process와 worker가 같은 typed 거부 (`truncated_pngs_are_the_same_typed_rejection_in_both_modes`) | 통과 |
| 정상 PNG → 두 정책의 `DecodedPng`가 같음 (`valid_png_decodes_to_the_same_value_in_process_and_in_the_worker`) | 통과 |
| 거대 table font 3종(약 4 GiB table record, table 수 65535, 실물 font의 table 길이 최대) + 잘린 font + 비 font → 두 정책 결과가 같음 (`fonts_probe_to_the_same_value_in_process_and_in_the_worker`) | 통과 |
| font 요청이 worker 메모리 상한보다 큼 → `MemoryLimitExceeded`, 이어서 정상 font 검사 성공 | 통과 |
| 흉내 worker: SIGSEGV·SIGABRT, `exit 101`, 응답 없는 `exit 0`, 30초 sleep(300 ms에 SIGKILL), `yes` 무한 출력(64 KiB에서 종료), 쓰레기 출력, 다른 종류 응답, 없는 실행 파일, 큰 요청 → 각각 해당 `WorkerFailure` (`isolate::supervisor::tests`) | 통과 |

## 테스트

- `cargo test -p stellar-assets isolate` 18개, `cargo test -p stellar-text isolate` 4개, `cargo test -p stellar-parser-worker` lib
  6개·통합 9개가 모두 통과했습니다. 최종 `check-core`·workspace 시험 결과는 lane 결과 보고에 적습니다.

## 성능

- 기본 정책(in-process)은 추가 비용이 없습니다. worker 정책은 요청마다 process 시작과 요청 임시 파일 쓰기, payload 복사가
  더해집니다. 성능 예산 대상 경로를 바꾸지 않았고 수치를 측정하지 않았습니다.

## 검토 보완

- 복사 줄이기: host는 요청 header와 payload를 이어 붙인 사본 없이 임시 파일에 바로 쓰고(`RequestFrame::write_to`), 응답은
  stdout buffer에서 header만 떼어 payload로 씁니다(`ResponseFrame::decode_owned`). worker는 요청 payload를 job 해석 직후,
  job 입력을 parser 실행 직후 놓아(`respond`가 payload를 소유) 입력·결과·응답 사본이 한꺼번에 살아 있지 않습니다. 같은 상한
  안에서 worker가 정상 입력을 메모리 상한으로 잘못 끝내는 범위가 줄었습니다.
- ADR-0143의 "두 정책이 같은 값" 문장을 worker 상한 안으로 한정하고 Performance의 복사 설명을 코드와 맞췄습니다. 코드 주석의
  ADR 결정 번호(frame = 결정 3, 상한 = 결정 4, PNG = 결정 6)를 고쳤습니다.

## 차이(작업 지시와 다른 점)

- "feature flag"를 runtime 정책 값(`ParserIsolation`, flag 문자열)으로 구현했습니다(ADR-0143 결정 1).
- 앱 runtime·CLI·MCP의 실제 parser 호출 지점에는 정책을 연결하지 않았습니다. 이 lane의 소유 파일 밖이고, 셸·UI는 다루지
  않는다는 사용자 방향(2026-11-23)에 따랐습니다. "app process를 종료하지 않는" 검증은 시험 process를 host로 두고 실제
  worker 실행 파일로 했습니다.
- 새 crate 등록에 필요한 crate graph 정책(xtask)과 crate graph 문서를 함께 고쳤습니다.

## 남은 위험 / 한계

- 정책을 앱 runtime(font loader·image 배치)·`ops::export_png`·project font import에 연결하는 일과 앱 bundle에 worker 실행 파일을
  넣는 일이 남았습니다.
- OS sandbox(파일·네트워크 차단)는 없습니다. crash·메모리·시간 격리까지입니다.
- font 검사는 표본 문자·glyph 경로만 미리 지납니다. 표본 밖 lazy table 읽기는 기존 parser의 무 panic 계약에 기댑니다.
- `project::fonts::sfnt::read_font_file`(container probe)은 아직 job이 없습니다.
- 기본 메모리 상한 1 GiB는 해제 buffer가 큰 정상 입력(최대 pixel 수의 16-bit RGBA PNG 등)에서 넘을 수 있습니다. 그런
  입력은 in-process에서는 decode되지만 worker 정책에서는 `MemoryLimitExceeded` 진단입니다(ADR-0143 Consequences). 호출 지점
  연결 때 decoder 상한과 함께 정해야 합니다.
- 실제 worker 실행 파일의 비정상 종료 시험은 메모리 상한 종료(parser 할당 중 `_exit(86)`)와 시간 상한 강제 종료입니다.
  signal(SIGSEGV·SIGABRT)·panic code 종료는 흉내 worker(`/bin/sh`)로 확인했습니다. 무 panic parser를 실제로 crash시키는 입력은
  없으므로 실행 파일에 crash 유도 경로를 넣지 않았습니다.
- 메모리 상한은 worker 안 allocator가 지키므로 allocator를 거치지 않는 할당(mmap 직접 사용 등)은 세지 않습니다. 현재 parser에는
  그런 할당이 없습니다.
