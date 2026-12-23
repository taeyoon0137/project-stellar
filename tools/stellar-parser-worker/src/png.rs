//! PNG decode·검사 job (ADR-0143 결정 6, ADR-0160 결정 5).
//!
//! parser는 `stellar_export::png::decode::decode_png` 하나입니다. in-process 정책은 이 함수를 바로 부르고, worker는 같은
//! 함수를 부른 결과를 frame으로 돌려줍니다. 거부 값은 두 경로가 같은 값이 되도록 소유 문자열로 옮긴
//! [`PngRejection`]입니다.
//!
//! - [`PngDecodeJob`]은 pixel까지 돌려줍니다.
//! - [`PngCheckJob`]은 decode를 끝까지 실행하고 pixel 없이 크기·형식([`PngSummary`])만 돌려줍니다. 호출 지점(내보내기
//!   이미지 asset)은 worker 검사를 통과한 같은 bytes를 같은 상한으로 앱 안에서 다시 decode합니다. decoder는
//!   결정론적이라 같은 bytes는 같은 경로를 같은 결과로 지나므로, pixel을 pipe로 옮기는 비용(최대 256 MiB)을 쓰지
//!   않습니다.
//! - 검사의 worker 메모리 상한은 decoder 상한에서 계산합니다([`png_check_memory_bytes`]). 앱 안 재해석이 같은 상한으로
//!   decode할 수 있는 입력을 worker 메모리 상한이 먼저 거부하지 않게 하기 위해서입니다(ADR-0160 개정).

use std::fmt;

use stellar_assets::isolate::{
    run_isolated, FrameError, IsolatedJob, JobOutcome, ParserIsolation, ParserKind, PayloadReader,
    PayloadWriter, WorkerDiagnostic,
};
use stellar_export::png::decode::{
    decode_png, Cicp, DecodeLimits, DecodedPng, PngColorInfo, PngDecodeError,
};

/// PNG decode 요청.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PngDecodeJob {
    /// PNG file bytes.
    pub bytes: Vec<u8>,
    /// decoder 상한.
    pub limits: DecodeLimits,
}

/// PNG 거부 종류(`PngDecodeError` variant).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PngRejectionKind {
    /// PNG signature가 아닙니다.
    NotPng,
    /// 입력이 중간에 끝났습니다.
    Truncated,
    /// chunk CRC가 맞지 않습니다.
    Crc {
        /// chunk 형식.
        chunk: [u8; 4],
    },
    /// 형식 오류.
    Malformed,
    /// 지원하지 않는 변형.
    Unsupported,
    /// 크기·해제 상한 초과.
    TooLarge,
    /// 압축 data 오류.
    Inflate,
}

impl PngRejectionKind {
    fn code(self) -> u8 {
        match self {
            PngRejectionKind::NotPng => 1,
            PngRejectionKind::Truncated => 2,
            PngRejectionKind::Crc { .. } => 3,
            PngRejectionKind::Malformed => 4,
            PngRejectionKind::Unsupported => 5,
            PngRejectionKind::TooLarge => 6,
            PngRejectionKind::Inflate => 7,
        }
    }
}

/// PNG decoder 거부. 설명은 `PngDecodeError`의 표시 문자열입니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PngRejection {
    /// 종류.
    pub kind: PngRejectionKind,
    /// 설명.
    pub message: String,
}

impl From<PngDecodeError> for PngRejection {
    fn from(error: PngDecodeError) -> PngRejection {
        let kind = match &error {
            PngDecodeError::NotPng => PngRejectionKind::NotPng,
            PngDecodeError::Truncated => PngRejectionKind::Truncated,
            PngDecodeError::Crc { chunk } => PngRejectionKind::Crc { chunk: *chunk },
            PngDecodeError::Malformed { .. } => PngRejectionKind::Malformed,
            PngDecodeError::Unsupported { .. } => PngRejectionKind::Unsupported,
            PngDecodeError::TooLarge => PngRejectionKind::TooLarge,
            PngDecodeError::Inflate(_) => PngRejectionKind::Inflate,
        };
        PngRejection {
            kind,
            message: error.to_string(),
        }
    }
}

impl fmt::Display for PngRejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for PngRejection {}

/// 정책에 따라 PNG를 decode합니다.
pub fn decode_png_isolated(
    policy: &ParserIsolation,
    bytes: Vec<u8>,
    limits: DecodeLimits,
) -> Result<JobOutcome<PngDecodeJob>, WorkerDiagnostic> {
    run_isolated(policy, &PngDecodeJob { bytes, limits })
}

/// PNG 검사 요청(모듈 문서).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PngCheckJob {
    /// PNG file bytes.
    pub bytes: Vec<u8>,
    /// decoder 상한. 앱 안에서 다시 decode할 때와 같은 값이어야 합니다.
    pub limits: DecodeLimits,
}

/// PNG 검사 결과: decode에 성공한 이미지의 크기·형식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PngSummary {
    /// 너비.
    pub width: u32,
    /// 높이.
    pub height: u32,
    /// 원본 bit 깊이.
    pub bit_depth: u8,
    /// 원본 color type.
    pub color_type: u8,
}

/// 정책에 따라 PNG를 검사합니다.
///
/// worker 정책이면 메모리 상한을 이 검사가 쓸 수 있는 최대 크기([`png_check_memory_bytes`]) 이상으로 올립니다(ADR-0160
/// 개정). 그래서 decoder 상한(`job.limits`) 안에서 decode되는 입력은 worker 메모리 상한에 닿지 않습니다. 정책의 상한이
/// 더 크거나 상한이 없으면(0) 그대로 둡니다.
pub fn check_png_isolated(
    policy: &ParserIsolation,
    job: &PngCheckJob,
) -> Result<JobOutcome<PngCheckJob>, WorkerDiagnostic> {
    match policy {
        ParserIsolation::InProcess => run_isolated(policy, job),
        ParserIsolation::Worker(process) => {
            let mut process = process.clone();
            let memory = &mut process.limits.memory_bytes;
            if *memory != 0 {
                *memory = (*memory).max(png_check_memory_bytes(job.bytes.len(), job.limits));
            }
            run_isolated(&ParserIsolation::Worker(process), job)
        }
    }
}

/// PNG 검사 하나가 worker 안에서 할당할 수 있는 최대 byte(ADR-0160 개정).
///
/// worker allocator는 할당한 용량의 합을 셉니다. 값은 decoder 상한(`limits`)과 입력 길이(`input_len`)로 정하고,
/// `decode_png`가 만드는 buffer를 다음과 같이 셉니다.
///
/// - 해제 data: 길이는 `max_inflated` 이하이고 `(행 byte + 1) × 높이 ≤ 9 × max_pixels`입니다(16-bit RGBA는 pixel 하나에
///   8 byte). 한 byte씩 늘어나므로 용량은 길이 이상의 가장 작은 2의 거듭제곱입니다.
/// - 행 buffer 둘: 각각 행 byte이고 `8 × max_pixels`와 `max_inflated`를 넘지 않습니다(높이 1인 가장 넓은 이미지).
/// - RGBA 출력: `4 × max_pixels`.
/// - ICC profile: 해제 상한 `min(max_inflated, 16 MiB)` 이상의 가장 작은 2의 거듭제곱이고, 다음 `iCCP`를 읽는 동안 두
///   벌입니다.
/// - 입력에서 나온 buffer: 요청 payload와 job 입력 사본(payload는 job을 만든 직후 놓음), IDAT 모음(용량 ≤ 길이의 2배),
///   chunk 형식 목록, `tRNS`·`PLTE`, `iCCP` 이름(손실 변환 용량 ≤ 길이의 6배). 이들은 서로 다른 chunk에서 오므로 합쳐
///   입력 길이의 8배 이하입니다.
/// - 여유 1 MiB(표준 입출력 buffer, Huffman 표, 응답 frame).
pub fn png_check_memory_bytes(input_len: usize, limits: DecodeLimits) -> u64 {
    const SLACK: u64 = 1 << 20;
    const ICC_INFLATE_MAX: u64 = 1 << 24;
    let pixels = limits.max_pixels;
    let inflated = u64::try_from(limits.max_inflated).unwrap_or(u64::MAX);
    let input = u64::try_from(input_len).unwrap_or(u64::MAX);
    let parts = [
        capacity_of(inflated.min(pixels.saturating_mul(9))),
        inflated.min(pixels.saturating_mul(8)).saturating_mul(2),
        pixels.saturating_mul(4),
        capacity_of(inflated.min(ICC_INFLATE_MAX)).saturating_mul(2),
        input.saturating_mul(8),
        SLACK,
    ];
    parts.into_iter().fold(0, u64::saturating_add)
}

/// byte 하나씩 `len`까지 늘린 `Vec<u8>`의 용량 상한: `len` 이상의 가장 작은 2의 거듭제곱(최소 8).
fn capacity_of(len: u64) -> u64 {
    len.max(8).checked_next_power_of_two().unwrap_or(u64::MAX)
}

fn encode_png_request(bytes: &[u8], limits: DecodeLimits) -> Vec<u8> {
    let mut w = PayloadWriter::new();
    w.u64(limits.max_pixels)
        .u64(limits.max_inflated as u64)
        .bytes(bytes);
    w.finish()
}

fn decode_png_request(payload: &[u8]) -> Result<(Vec<u8>, DecodeLimits), FrameError> {
    let mut r = PayloadReader::new(payload);
    let max_pixels = r.u64()?;
    let max_inflated = usize_from(r.u64()?)?;
    let bytes = r.bytes()?.to_vec();
    r.finish()?;
    Ok((
        bytes,
        DecodeLimits {
            max_pixels,
            max_inflated,
        },
    ))
}

fn encode_png_rejection(rejection: &PngRejection) -> Vec<u8> {
    let mut w = PayloadWriter::new();
    w.u8(rejection.kind.code());
    if let PngRejectionKind::Crc { chunk } = rejection.kind {
        w.raw(&chunk);
    }
    w.str(&rejection.message);
    w.finish()
}

fn decode_png_rejection(payload: &[u8]) -> Result<PngRejection, FrameError> {
    let mut r = PayloadReader::new(payload);
    let kind = match r.u8()? {
        1 => PngRejectionKind::NotPng,
        2 => PngRejectionKind::Truncated,
        3 => PngRejectionKind::Crc { chunk: r.raw()? },
        4 => PngRejectionKind::Malformed,
        5 => PngRejectionKind::Unsupported,
        6 => PngRejectionKind::TooLarge,
        7 => PngRejectionKind::Inflate,
        _ => return Err(FrameError::Invalid("모르는 PNG 거부 종류")),
    };
    let message = r.str()?.to_string();
    r.finish()?;
    Ok(PngRejection { kind, message })
}

impl IsolatedJob for PngCheckJob {
    const KIND: ParserKind = ParserKind::PngCheck;
    type Output = PngSummary;
    type Rejection = PngRejection;

    fn run(&self) -> Result<PngSummary, PngRejection> {
        let png = decode_png(&self.bytes, self.limits).map_err(PngRejection::from)?;
        Ok(PngSummary {
            width: png.width,
            height: png.height,
            bit_depth: png.bit_depth,
            color_type: png.color_type,
        })
    }

    fn encode_request(&self) -> Vec<u8> {
        encode_png_request(&self.bytes, self.limits)
    }

    fn decode_request(payload: &[u8]) -> Result<PngCheckJob, FrameError> {
        let (bytes, limits) = decode_png_request(payload)?;
        Ok(PngCheckJob { bytes, limits })
    }

    fn encode_output(summary: &PngSummary) -> Vec<u8> {
        let mut w = PayloadWriter::new();
        w.u32(summary.width)
            .u32(summary.height)
            .u8(summary.bit_depth)
            .u8(summary.color_type);
        w.finish()
    }

    fn decode_output(payload: &[u8]) -> Result<PngSummary, FrameError> {
        let mut r = PayloadReader::new(payload);
        let summary = PngSummary {
            width: r.u32()?,
            height: r.u32()?,
            bit_depth: r.u8()?,
            color_type: r.u8()?,
        };
        r.finish()?;
        Ok(summary)
    }

    fn encode_rejection(rejection: &PngRejection) -> Vec<u8> {
        encode_png_rejection(rejection)
    }

    fn decode_rejection(payload: &[u8]) -> Result<PngRejection, FrameError> {
        decode_png_rejection(payload)
    }
}

fn usize_from(value: u64) -> Result<usize, FrameError> {
    usize::try_from(value).map_err(|_| FrameError::Invalid("usize 범위 밖"))
}

impl IsolatedJob for PngDecodeJob {
    const KIND: ParserKind = ParserKind::PngDecode;
    type Output = DecodedPng;
    type Rejection = PngRejection;

    fn run(&self) -> Result<DecodedPng, PngRejection> {
        decode_png(&self.bytes, self.limits).map_err(PngRejection::from)
    }

    fn encode_request(&self) -> Vec<u8> {
        encode_png_request(&self.bytes, self.limits)
    }

    fn decode_request(payload: &[u8]) -> Result<PngDecodeJob, FrameError> {
        let (bytes, limits) = decode_png_request(payload)?;
        Ok(PngDecodeJob { bytes, limits })
    }

    fn encode_output(png: &DecodedPng) -> Vec<u8> {
        let mut w = PayloadWriter::new();
        w.u32(png.width)
            .u32(png.height)
            .u8(png.bit_depth)
            .u8(png.color_type)
            .bytes(&png.rgba);
        let color = &png.color;
        w.option(color.srgb_intent, |w, v| {
            w.u8(v);
        })
        .option(color.cicp, |w, c| {
            w.u8(c.primaries)
                .u8(c.transfer)
                .u8(c.matrix)
                .u8(c.full_range);
        })
        .option(color.icc.as_ref(), |w, (name, profile)| {
            w.str(name).bytes(profile);
        })
        .option(color.gamma, |w, v| {
            w.u32(v);
        })
        .option(color.chromaticities, |w, values| {
            for v in values {
                w.u32(v);
            }
        })
        .option(color.physical, |w, (x, y, unit)| {
            w.u32(x).u32(y).u8(unit);
        });
        w.u64(png.chunks.len() as u64);
        for chunk in &png.chunks {
            w.raw(chunk);
        }
        w.finish()
    }

    fn decode_output(payload: &[u8]) -> Result<DecodedPng, FrameError> {
        let mut r = PayloadReader::new(payload);
        let width = r.u32()?;
        let height = r.u32()?;
        let bit_depth = r.u8()?;
        let color_type = r.u8()?;
        let rgba = r.bytes()?;
        // worker 응답도 신뢰하지 않습니다. pixel buffer 길이는 크기와 맞아야 합니다.
        let expected = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|n| n.checked_mul(4));
        if expected != Some(rgba.len() as u64) {
            return Err(FrameError::Invalid("RGBA 길이가 크기와 맞지 않습니다"));
        }
        let rgba = rgba.to_vec();
        let color = PngColorInfo {
            srgb_intent: r.option(|r| r.u8())?,
            cicp: r.option(|r| {
                Ok(Cicp {
                    primaries: r.u8()?,
                    transfer: r.u8()?,
                    matrix: r.u8()?,
                    full_range: r.u8()?,
                })
            })?,
            icc: r.option(|r| Ok((r.str()?.to_string(), r.bytes()?.to_vec())))?,
            gamma: r.option(|r| r.u32())?,
            chromaticities: r.option(|r| {
                let mut values = [0u32; 8];
                for v in &mut values {
                    *v = r.u32()?;
                }
                Ok(values)
            })?,
            physical: r.option(|r| Ok((r.u32()?, r.u32()?, r.u8()?)))?,
        };
        let count = usize_from(r.u64()?)?;
        // chunk 하나는 4 byte이므로 남은 길이보다 많은 수는 할당 전에 잘린 입력으로 판정됩니다.
        if count > payload.len() / 4 {
            return Err(FrameError::Truncated);
        }
        let mut chunks = Vec::with_capacity(count);
        for _ in 0..count {
            chunks.push(r.raw::<4>()?);
        }
        r.finish()?;
        Ok(DecodedPng {
            width,
            height,
            bit_depth,
            color_type,
            rgba,
            color,
            chunks,
        })
    }

    fn encode_rejection(rejection: &PngRejection) -> Vec<u8> {
        encode_png_rejection(rejection)
    }

    fn decode_rejection(payload: &[u8]) -> Result<PngRejection, FrameError> {
        decode_png_rejection(payload)
    }
}
