//! parser crash가 host process를 끝내지 않는지 실제 worker 실행 파일로 확인합니다 (XVI.7.4, ADR-0143).
//!
//! 이 시험 process가 host(앱 runtime 자리)입니다. 악성 fixture(잘린 PNG, 압축 폭탄 PNG, 거대 table font, frame이 아닌
//! 입력)를 worker 정책으로 보내 진단을 받은 뒤, 같은 process에서 정상 요청을 이어서 처리합니다. 정상·거부 결과는
//! in-process 정책과 같은 값이어야 합니다.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

use stellar_assets::isolate::{
    run_isolated, run_worker, ParserIsolation, ParserKind, RequestFrame, WorkerExit, WorkerFailure,
    WorkerLimits, WorkerProcess, MEMORY_LIMIT_EXIT_CODE,
};
use stellar_export::png::decode::DecodeLimits;
use stellar_export::png::zlib::{compress, crc32};
use stellar_parser_worker::font::probe_font_isolated;
use stellar_parser_worker::png::{check_png_isolated, decode_png_isolated};
use stellar_parser_worker::serve::{SERVE_FAILURE_EXIT_CODE, USAGE_EXIT_CODE};
use stellar_parser_worker::{PngCheckJob, PngRejectionKind, PngSummary};
use stellar_text::isolate::FontProbeRequest;
use stellar_text::test_support::outline_test_font;

const WORKER: &str = env!("CARGO_BIN_EXE_stellar-parser-worker");

fn worker(limits: WorkerLimits) -> ParserIsolation {
    ParserIsolation::Worker(WorkerProcess {
        program: WORKER.into(),
        args: Vec::new(),
        limits,
    })
}

fn default_worker() -> ParserIsolation {
    worker(WorkerLimits::default())
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut typed = kind.to_vec();
    typed.extend_from_slice(data);
    out.extend_from_slice(&typed);
    out.extend_from_slice(&crc32(&typed).to_be_bytes());
}

fn png(width: u32, height: u32, color_type: u8, idat: &[u8]) -> Vec<u8> {
    png_with(width, height, 8, color_type, &[], &[idat])
}

/// `before`의 chunk를 IHDR 뒤에 두고 `idat` 조각마다 IDAT chunk 하나를 쓰는 PNG.
fn png_with(
    width: u32,
    height: u32,
    depth: u8,
    color_type: u8,
    before: &[(&[u8; 4], Vec<u8>)],
    idat: &[&[u8]],
) -> Vec<u8> {
    let mut out = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'];
    let mut header = Vec::new();
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[depth, color_type, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    for (kind, data) in before {
        chunk(&mut out, kind, data);
    }
    for part in idat {
        chunk(&mut out, b"IDAT", part);
    }
    chunk(&mut out, b"IEND", &[]);
    out
}

/// 3×2 RGBA PNG.
fn valid_png() -> Vec<u8> {
    let mut raw = Vec::new();
    for y in 0..2u8 {
        raw.push(0);
        for x in 0..3u8 {
            raw.extend_from_slice(&[x * 80, y * 120, 7, 255 - x]);
        }
    }
    png(3, 2, 6, &compress(&raw, &mut || true).unwrap())
}

/// DEFLATE 고정 Huffman bit 쓰기.
struct Bits {
    out: Vec<u8>,
    acc: u32,
    count: u32,
}

impl Bits {
    fn bit(&mut self, bit: u32) {
        self.acc |= (bit & 1) << self.count;
        self.count += 1;
        if self.count == 8 {
            self.out.push(self.acc as u8);
            self.acc = 0;
            self.count = 0;
        }
    }

    /// Huffman code는 상위 bit부터 씁니다.
    fn code(&mut self, code: u32, len: u32) {
        for i in (0..len).rev() {
            self.bit(code >> i);
        }
    }
}

/// `width`×`height` 8-bit gray PNG. 모든 pixel이 0이고, IDAT는 길이 258 반복 match뿐이라 해제 크기의 약 1/160입니다.
fn compression_bomb_png(width: u32, height: u32) -> Vec<u8> {
    zero_png(width, height, 8, 0)
}

/// pixel이 모두 0인 PNG(IDAT는 [`zlib_zeros`]).
fn zero_png(width: u32, height: u32, depth: u8, color_type: u8) -> Vec<u8> {
    let channels: u64 = match color_type {
        2 => 3,
        4 => 2,
        6 => 4,
        _ => 1,
    };
    let stride = (u64::from(width) * channels * u64::from(depth)).div_ceil(8);
    let idat = zlib_zeros(u64::from(height) * (stride + 1));
    png_with(width, height, depth, color_type, &[], &[&idat])
}

/// 0 byte `total`개의 zlib stream: 고정 Huffman 한 block에 literal 0 하나와 길이 258·거리 1 match 반복.
fn zlib_zeros(total: u64) -> Vec<u8> {
    let mut bits = Bits {
        out: vec![0x78, 0x01],
        acc: 0,
        count: 0,
    };
    // BFINAL = 1, BTYPE = 01(고정 Huffman).
    bits.bit(1);
    bits.bit(1);
    bits.bit(0);
    let literal_zero = |bits: &mut Bits| bits.code(0x30, 8);
    literal_zero(&mut bits);
    let rest = total - 1;
    for _ in 0..rest / 258 {
        // 길이 258 = symbol 285(8 bit 0xC5), 거리 1 = 거리 code 0(5 bit).
        bits.code(0xC5, 8);
        bits.code(0, 5);
    }
    for _ in 0..rest % 258 {
        literal_zero(&mut bits);
    }
    // block 끝 = symbol 256(7 bit 0).
    bits.code(0, 7);
    if bits.count > 0 {
        bits.out.push(bits.acc as u8);
    }
    bits.out
        .extend_from_slice(&zeros_adler32(total).to_be_bytes());
    bits.out
}

/// 0 byte n개의 Adler-32: a = 1, b = n mod 65521.
fn zeros_adler32(total: u64) -> u32 {
    ((total % 65_521) as u32) << 16 | 1
}

/// 0 byte `total`개를 압축하지 않은 block(stored)으로 담은 zlib stream. 압축 data가 해제 크기와 거의 같습니다.
fn zlib_stored_zeros(total: u64) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut left = total;
    loop {
        let len = left.min(65_535) as u16;
        left -= u64::from(len);
        out.push(u8::from(left == 0));
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.resize(out.len() + usize::from(len), 0);
        if left == 0 {
            break;
        }
    }
    out.extend_from_slice(&zeros_adler32(total).to_be_bytes());
    out
}

#[test]
fn valid_png_decodes_to_the_same_value_in_process_and_in_the_worker() {
    let bytes = valid_png();
    let limits = DecodeLimits::default();
    let local = decode_png_isolated(&ParserIsolation::InProcess, bytes.clone(), limits).unwrap();
    let remote = decode_png_isolated(&default_worker(), bytes, limits).unwrap();
    let decoded = local.clone().expect("정상 PNG");
    assert_eq!((decoded.width, decoded.height), (3, 2));
    assert_eq!(remote, local);
}

#[test]
fn truncated_pngs_are_the_same_typed_rejection_in_both_modes() {
    let bytes = valid_png();
    let limits = DecodeLimits::default();
    for len in [0, 7, 8, 20, 33, 40, bytes.len() - 13, bytes.len() - 1] {
        let cut = bytes[..len].to_vec();
        let local = decode_png_isolated(&ParserIsolation::InProcess, cut.clone(), limits).unwrap();
        let remote = decode_png_isolated(&default_worker(), cut, limits).unwrap();
        let rejection = local.clone().expect_err("잘린 PNG는 거부");
        assert!(matches!(
            rejection.kind,
            PngRejectionKind::NotPng | PngRejectionKind::Truncated | PngRejectionKind::Crc { .. }
        ));
        assert_eq!(remote, local, "길이 {len}");
    }
}

#[test]
fn compression_bomb_hits_the_worker_memory_limit_and_the_host_continues() {
    let bomb = compression_bomb_png(2048, 2048);
    assert!(
        bomb.len() < 64 * 1024,
        "압축 폭탄은 작아야 합니다: {}",
        bomb.len()
    );
    let limits = DecodeLimits::default();
    // 정상 형식이므로 상한이 넉넉하면 decode됩니다(16 MiB RGBA).
    let decoded = decode_png_isolated(&ParserIsolation::InProcess, bomb.clone(), limits)
        .unwrap()
        .expect("형식은 정상입니다");
    assert_eq!(decoded.rgba.len(), 2048 * 2048 * 4);

    let tight = worker(WorkerLimits {
        memory_bytes: 8 << 20,
        ..WorkerLimits::default()
    });
    let diag = decode_png_isolated(&tight, bomb, limits).unwrap_err();
    assert_eq!(diag.failure, WorkerFailure::MemoryLimitExceeded);
    assert_eq!(diag.exit, Some(WorkerExit::Code(MEMORY_LIMIT_EXIT_CODE)));
    assert_eq!(diag.kind, ParserKind::PngDecode);
    assert!(diag.stderr_excerpt.contains("memory limit"));

    // host는 계속 실행되고, 같은 정책으로 다음 요청을 처리합니다.
    let next = decode_png_isolated(&tight, valid_png(), limits).unwrap();
    assert!(next.is_ok());
}

#[test]
fn slow_parse_is_killed_at_the_time_limit() {
    let bomb = compression_bomb_png(2048, 2048);
    let hurried = worker(WorkerLimits {
        timeout: Duration::from_millis(1),
        ..WorkerLimits::default()
    });
    let diag = decode_png_isolated(&hurried, bomb, DecodeLimits::default()).unwrap_err();
    assert_eq!(diag.failure, WorkerFailure::TimedOut);
}

fn check_job(bytes: Vec<u8>) -> PngCheckJob {
    PngCheckJob {
        bytes,
        limits: DecodeLimits::default(),
    }
}

/// PNG 검사(ADR-0160 결정 5)는 같은 bytes의 decode와 같은 크기·형식 또는 같은 typed 거부를 두 정책에서 같은 값으로
/// 돌려줍니다.
#[test]
fn png_check_matches_decode_in_process_and_in_the_worker() {
    let bytes = valid_png();
    let mut inputs = vec![bytes.clone(), b"not a png".to_vec(), Vec::new()];
    inputs.extend([7, 20, 33, bytes.len() - 13].map(|len| bytes[..len].to_vec()));
    for input in inputs {
        let job = check_job(input.clone());
        let local = check_png_isolated(&ParserIsolation::InProcess, &job).unwrap();
        let remote = check_png_isolated(&default_worker(), &job).unwrap();
        assert_eq!(remote, local, "길이 {}", input.len());
        let decoded =
            decode_png_isolated(&ParserIsolation::InProcess, input, DecodeLimits::default())
                .unwrap();
        match (local, decoded) {
            (Ok(summary), Ok(png)) => assert_eq!(
                summary,
                PngSummary {
                    width: png.width,
                    height: png.height,
                    bit_depth: png.bit_depth,
                    color_type: png.color_type,
                }
            ),
            (Err(check), Err(decode)) => assert_eq!(check, decode),
            other => panic!("검사와 decode가 다릅니다: {other:?}"),
        }
    }
}

/// PNG 검사의 worker 메모리 상한은 decoder 상한이 정합니다(ADR-0160 개정). 요청 frame의 상한을 넘는 검사는 여전히 worker
/// 메모리 상한 진단이고 host는 다음 요청을 이어 처리합니다. [`check_png_isolated`]는 상한을 검사 상한까지 올리므로 decoder
/// 상한 안의 같은 입력(해제 16 MiB)을 통과시킵니다.
#[test]
fn png_check_bomb_hits_the_frame_memory_limit_but_not_the_check_limit() {
    let tight = worker(WorkerLimits {
        memory_bytes: 8 << 20,
        ..WorkerLimits::default()
    });
    let bomb = check_job(compression_bomb_png(2048, 2048));
    let diag = run_isolated(&tight, &bomb).unwrap_err();
    assert_eq!(diag.failure, WorkerFailure::MemoryLimitExceeded);
    assert_eq!(diag.kind, ParserKind::PngCheck);
    let next = check_png_isolated(&tight, &check_job(valid_png())).unwrap();
    assert_eq!(next.map(|s| (s.width, s.height)), Ok((3, 2)));
    let checked = check_png_isolated(&tight, &bomb).unwrap();
    assert_eq!(checked.map(|s| (s.width, s.height)), Ok((2048, 2048)));
}

/// 기본 decoder 상한의 경계 입력(최대 pixel 수의 16-bit RGBA, 8192²)은 worker 정책의 검사에서 decode됩니다. 기본 worker
/// 메모리 상한(1 GiB)을 그대로 쓰면 해제 data 용량(1 GiB)과 RGBA 출력(256 MiB)만으로 넘습니다.
///
/// 시험 build(최적화 없음)의 decode는 수십 초까지 걸리므로 시간 상한만 늘립니다. release worker는 약 1.3초입니다.
#[test]
fn largest_16_bit_png_within_the_default_decode_limits_passes_the_worker_check() {
    let policy = worker(WorkerLimits {
        timeout: Duration::from_secs(600),
        ..WorkerLimits::default()
    });
    let job = check_job(zero_png(8192, 8192, 16, 6));
    assert_eq!(
        u64::from(8192u32 * 8192),
        DecodeLimits::default().max_pixels
    );
    let summary = check_png_isolated(&policy, &job)
        .unwrap()
        .expect("decoder 상한 안의 PNG");
    assert_eq!(
        summary,
        PngSummary {
            width: 8192,
            height: 8192,
            bit_depth: 16,
            color_type: 6,
        }
    );
    let unraised = run_isolated(&policy, &job).unwrap_err();
    assert_eq!(unraised.failure, WorkerFailure::MemoryLimitExceeded);
}

/// 작은 decoder 상한에서 buffer 모양별 경계 입력: 최대 pixel 수의 정사각형, 높이 1인 가장 넓은 이미지(행 buffer 최대),
/// 압축하지 않은 IDAT를 1 byte chunk로 나누고 `iCCP`(이름은 UTF-8이 아님, profile은 해제 상한 크기)·`tRNS`·`PLTE`를 두
/// 번씩 둔 이미지(입력에서 나온 buffer 최대). 모두 검사 상한 안에서 decode되어 in-process와 같은 값이고, 요청 frame의
/// 작은 상한으로는 넘습니다.
#[test]
fn boundary_inputs_of_small_decode_limits_fit_the_check_limit() {
    let limits = DecodeLimits {
        max_pixels: 1 << 16,
        max_inflated: 1 << 20,
    };
    let tight = worker(WorkerLimits {
        memory_bytes: 512 << 10,
        ..WorkerLimits::default()
    });
    let raw_len = 256 * (256 * 8 + 1);
    let stored = zlib_stored_zeros(raw_len);
    let pieces: Vec<&[u8]> = stored.chunks(1).collect();
    let mut iccp = vec![0xFF; 4000];
    iccp.extend_from_slice(&[0, 0]);
    iccp.extend_from_slice(&zlib_zeros(1 << 20));
    let metadata: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"PLTE", vec![1; 768]),
        (b"PLTE", vec![2; 768]),
        (b"iCCP", iccp.clone()),
        (b"iCCP", iccp),
        (b"tRNS", vec![3; 4000]),
        (b"tRNS", vec![4; 4000]),
    ];
    let cases = [
        ("정사각형", zero_png(256, 256, 16, 6)),
        ("높이 1", zero_png(1 << 16, 1, 16, 6)),
        ("입력 buffer", png_with(256, 256, 16, 6, &metadata, &pieces)),
    ];
    for (name, bytes) in cases {
        let job = PngCheckJob { bytes, limits };
        let local = check_png_isolated(&ParserIsolation::InProcess, &job).unwrap();
        assert!(local.is_ok(), "{name}: {local:?}");
        let remote = check_png_isolated(&tight, &job).unwrap();
        assert_eq!(remote, local, "{name}");
        let unraised = run_isolated(&tight, &job).unwrap_err();
        assert_eq!(
            unraised.failure,
            WorkerFailure::MemoryLimitExceeded,
            "{name}"
        );
    }
}

/// 요청 하나당 추가 시간을 잽니다(`cargo test -p stellar-parser-worker --release --test isolation -- --ignored
/// --nocapture`). 판정하지 않고 값만 출력합니다(ADR-0160 Performance).
#[test]
#[ignore = "측정 전용"]
fn measure_per_request_overhead() {
    use std::time::Instant;
    const RUNS: u32 = 50;
    let median = |mut samples: Vec<Duration>| {
        samples.sort();
        samples[samples.len() / 2]
    };
    let time = |f: &mut dyn FnMut()| {
        let samples: Vec<Duration> = (0..RUNS)
            .map(|_| {
                let start = Instant::now();
                f();
                start.elapsed()
            })
            .collect();
        median(samples)
    };
    let worker = default_worker();
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("png 3x2", valid_png()),
        (
            "png 2048x2048 (16 MiB RGBA)",
            compression_bomb_png(2048, 2048),
        ),
    ];
    for (name, bytes) in cases {
        let job = check_job(bytes);
        let local = time(&mut || {
            check_png_isolated(&ParserIsolation::InProcess, &job)
                .unwrap()
                .unwrap();
        });
        let remote = time(&mut || {
            check_png_isolated(&worker, &job).unwrap().unwrap();
        });
        println!("{name}: in-process {local:?}, worker {remote:?}");
    }
    // `STELLAR_MEASURE_FONT`가 있으면 그 글꼴 파일(face 0)도 잽니다.
    let mut fonts = vec![("test font".to_string(), outline_test_font())];
    if let Some(path) = std::env::var_os("STELLAR_MEASURE_FONT") {
        let path = std::path::PathBuf::from(path);
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        fonts.push((name, std::fs::read(&path).unwrap()));
    }
    for (name, font) in fonts {
        let local = time(&mut || {
            probe_font_isolated(&ParserIsolation::InProcess, font_request(font.clone()))
                .unwrap()
                .unwrap();
        });
        let remote = time(&mut || {
            probe_font_isolated(&worker, font_request(font.clone()))
                .unwrap()
                .unwrap();
        });
        println!(
            "font probe {name} ({} byte): in-process {local:?}, worker {remote:?}",
            font.len()
        );
    }
}

#[test]
fn oversized_requests_never_start_a_worker() {
    let small = worker(WorkerLimits {
        max_request_bytes: 1024,
        ..WorkerLimits::default()
    });
    let diag = decode_png_isolated(&small, vec![0; 4096], DecodeLimits::default()).unwrap_err();
    assert!(matches!(
        diag.failure,
        WorkerFailure::RequestTooLarge { limit: 1024, .. }
    ));
    assert_eq!(diag.exit, None);
}

fn font_request(bytes: Vec<u8>) -> FontProbeRequest {
    FontProbeRequest {
        bytes,
        face_index: 0,
        sample: String::new(),
    }
}

/// table record 하나가 길이 약 4 GiB를 주장하는 sfnt와, table 수가 최대인데 directory가 없는 sfnt.
fn giant_table_fonts() -> Vec<Vec<u8>> {
    let mut giant = vec![0, 1, 0, 0, 0, 1, 0, 16, 0, 0, 0, 0];
    giant.extend_from_slice(b"glyf");
    giant.extend_from_slice(&[0, 0, 0, 0]);
    giant.extend_from_slice(&28u32.to_be_bytes());
    giant.extend_from_slice(&0xFFFF_FF00u32.to_be_bytes());
    let many = vec![0, 1, 0, 0, 0xFF, 0xFF, 0, 0, 0, 0, 0, 0];
    // 실물 font의 첫 table record 길이를 최대로 바꿉니다.
    let mut real = outline_test_font();
    real[12 + 12..12 + 16].copy_from_slice(&u32::MAX.to_be_bytes());
    vec![giant, many, real]
}

#[test]
fn fonts_probe_to_the_same_value_in_process_and_in_the_worker() {
    let mut inputs = vec![
        outline_test_font(),
        b"definitely not a font".to_vec(),
        Vec::new(),
    ];
    inputs.extend(giant_table_fonts());
    let full = outline_test_font();
    inputs.extend((0..full.len()).step_by(97).map(|len| full[..len].to_vec()));
    for bytes in inputs {
        let local = probe_font_isolated(&ParserIsolation::InProcess, font_request(bytes.clone()));
        let remote = probe_font_isolated(&default_worker(), font_request(bytes.clone()));
        assert_eq!(remote, local, "길이 {}", bytes.len());
    }
    let report = probe_font_isolated(&default_worker(), font_request(outline_test_font()))
        .unwrap()
        .expect("정상 font");
    assert!(report.outlined_glyphs > 0);
}

#[test]
fn font_probe_memory_limit_is_a_diagnostic_not_a_host_failure() {
    // 요청 payload 자체가 상한보다 크면 worker는 payload를 읽는 중에 상한에 닿습니다.
    let tight = worker(WorkerLimits {
        memory_bytes: 256 * 1024,
        ..WorkerLimits::default()
    });
    let diag = probe_font_isolated(&tight, font_request(vec![0; 1 << 20])).unwrap_err();
    assert_eq!(diag.failure, WorkerFailure::MemoryLimitExceeded);
    assert_eq!(diag.kind, ParserKind::FontProbe);
    let next = probe_font_isolated(&default_worker(), font_request(outline_test_font())).unwrap();
    assert!(next.is_ok());
}

#[test]
fn malformed_request_payload_is_a_bad_request_diagnostic() {
    let process = WorkerProcess::new(WORKER);
    let request = RequestFrame {
        kind: ParserKind::FontProbe,
        memory_limit: 0,
        payload: vec![1, 2, 3],
    };
    let diag = run_worker(&process, &request).unwrap_err();
    assert!(matches!(diag.failure, WorkerFailure::BadRequest(_)));
    assert_eq!(diag.exit, Some(WorkerExit::Code(0)));
}

#[test]
fn non_frame_input_and_arguments_exit_without_a_reply() {
    let mut child = Command::new(WORKER)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"GET / HTTP/1.1\r\n\r\n not a frame")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(i32::from(SERVE_FAILURE_EXIT_CODE))
    );
    assert!(output.stdout.is_empty());

    let output = Command::new(WORKER).arg("--help").output().unwrap();
    assert_eq!(output.status.code(), Some(i32::from(USAGE_EXIT_CODE)));
    assert!(output.stdout.is_empty());
}
