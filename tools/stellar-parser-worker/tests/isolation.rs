//! parser crash가 host process를 끝내지 않는지 실제 worker 실행 파일로 확인합니다 (XVI.7.4, ADR-0143).
//!
//! 이 시험 process가 host(앱 runtime 자리)입니다. 압축 폭탄 PNG를 worker 정책으로 보내 진단을 받은 뒤, 같은 process에서
//! 정상 요청을 이어서 처리합니다.

use stellar_assets::isolate::{
    ParserIsolation, ParserKind, WorkerExit, WorkerFailure, WorkerLimits, WorkerProcess,
    MEMORY_LIMIT_EXIT_CODE,
};
use stellar_export::png::decode::DecodeLimits;
use stellar_export::png::zlib::{compress, crc32};
use stellar_parser_worker::png::decode_png_isolated;

const WORKER: &str = env!("CARGO_BIN_EXE_stellar-parser-worker");

fn worker(limits: WorkerLimits) -> ParserIsolation {
    ParserIsolation::Worker(WorkerProcess {
        program: WORKER.into(),
        args: Vec::new(),
        limits,
    })
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut typed = kind.to_vec();
    typed.extend_from_slice(data);
    out.extend_from_slice(&typed);
    out.extend_from_slice(&crc32(&typed).to_be_bytes());
}

/// 8 bit PNG(IDAT chunk 하나).
fn png(width: u32, height: u32, color_type: u8, idat: &[u8]) -> Vec<u8> {
    let mut out = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'];
    let mut header = Vec::new();
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, color_type, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", idat);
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
    let raw = u64::from(height) * (u64::from(width) + 1);
    png(width, height, 0, &zlib_zeros(raw))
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

#[test]
fn compression_bomb_hits_the_worker_memory_limit_and_the_host_continues() {
    const SIDE: u32 = 512;
    const LIMIT: u64 = 1 << 20;
    let bomb = compression_bomb_png(SIDE, SIDE);
    assert!(
        bomb.len() < 4 * 1024,
        "압축 폭탄은 작아야 합니다: {}",
        bomb.len()
    );
    // 정상 형식이고 decoder 상한 안이라, RGBA(1 MiB)와 해제 버퍼의 합을 막는 것은 worker 메모리 상한뿐입니다.
    let limits = DecodeLimits::default();
    let tight = worker(WorkerLimits {
        memory_bytes: LIMIT,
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
