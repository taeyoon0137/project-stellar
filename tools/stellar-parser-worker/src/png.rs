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

#[cfg(test)]
mod tests {
    use super::*;
    use stellar_export::png::decode::PngDecodeError;
    use stellar_export::png::zlib::InflateError;

    fn sample_png() -> DecodedPng {
        DecodedPng {
            width: 2,
            height: 1,
            bit_depth: 8,
            color_type: 6,
            rgba: vec![1, 2, 3, 4, 5, 6, 7, 8],
            color: PngColorInfo {
                srgb_intent: Some(0),
                cicp: Some(Cicp {
                    primaries: 12,
                    transfer: 13,
                    matrix: 0,
                    full_range: 1,
                }),
                icc: Some(("Display P3".into(), vec![9; 40])),
                gamma: Some(45_455),
                chromaticities: Some([1, 2, 3, 4, 5, 6, 7, 8]),
                physical: Some((2835, 2835, 1)),
            },
            chunks: vec![*b"IHDR", *b"IDAT", *b"IEND"],
        }
    }

    #[test]
    fn request_output_and_rejection_round_trip() {
        let job = PngDecodeJob {
            bytes: b"\x89PNG...".to_vec(),
            limits: DecodeLimits {
                max_pixels: 99,
                max_inflated: 1234,
            },
        };
        assert_eq!(
            PngDecodeJob::decode_request(&job.encode_request()).unwrap(),
            job
        );
        for png in [
            sample_png(),
            DecodedPng {
                color: PngColorInfo::default(),
                ..sample_png()
            },
        ] {
            let bytes = PngDecodeJob::encode_output(&png);
            assert_eq!(PngDecodeJob::decode_output(&bytes).unwrap(), png);
        }
        for error in [
            PngDecodeError::NotPng,
            PngDecodeError::Truncated,
            PngDecodeError::Crc { chunk: *b"IDAT" },
            PngDecodeError::Malformed { reason: "x" },
            PngDecodeError::Unsupported {
                reason: "interlace PNG",
            },
            PngDecodeError::TooLarge,
            PngDecodeError::Inflate(InflateError::Checksum),
        ] {
            let rejection = PngRejection::from(error.clone());
            assert_eq!(rejection.message, error.to_string());
            let bytes = PngDecodeJob::encode_rejection(&rejection);
            assert_eq!(PngDecodeJob::decode_rejection(&bytes).unwrap(), rejection);
        }
    }

    #[test]
    fn check_request_summary_and_rejection_round_trip() {
        let job = PngCheckJob {
            bytes: b"\x89PNG...".to_vec(),
            limits: DecodeLimits {
                max_pixels: 99,
                max_inflated: 1234,
            },
        };
        assert_eq!(
            PngCheckJob::decode_request(&job.encode_request()).unwrap(),
            job
        );
        let summary = PngSummary {
            width: 640,
            height: 480,
            bit_depth: 16,
            color_type: 6,
        };
        let bytes = PngCheckJob::encode_output(&summary);
        assert_eq!(PngCheckJob::decode_output(&bytes).unwrap(), summary);
        for len in 0..bytes.len() {
            assert!(PngCheckJob::decode_output(&bytes[..len]).is_err());
        }
        let rejection = PngRejection::from(PngDecodeError::Crc { chunk: *b"IDAT" });
        let bytes = PngCheckJob::encode_rejection(&rejection);
        assert_eq!(PngCheckJob::decode_rejection(&bytes).unwrap(), rejection);
        // 검사 결과는 같은 bytes의 decode 결과와 같은 크기·형식입니다.
        let png = PngDecodeJob {
            bytes: b"not a png".to_vec(),
            limits: DecodeLimits::default(),
        };
        let check = PngCheckJob {
            bytes: png.bytes.clone(),
            limits: png.limits,
        };
        assert_eq!(check.run().unwrap_err(), png.run().unwrap_err());
    }

    /// 기본 decoder 상한의 검사 상한은 해제 data 1 GiB(9 × 64 Mi = 576 Mi 이상의 가장 작은 2의 거듭제곱), 행 buffer
    /// 1 GiB(2 × 8 × 64 Mi), RGBA 256 MiB, ICC 2 × 16 MiB, 입력 8배, 여유 1 MiB의 합입니다.
    #[test]
    fn check_memory_bound_follows_the_decoder_limits() {
        const MIB: u64 = 1 << 20;
        let limits = DecodeLimits::default();
        assert_eq!(
            png_check_memory_bytes(0, limits),
            1024 * MIB + 1024 * MIB + 256 * MIB + 32 * MIB + MIB
        );
        assert_eq!(
            png_check_memory_bytes(1000, limits) - png_check_memory_bytes(0, limits),
            8000
        );
        // 작은 상한: 9 × 4096 = 36864 → 65536, 행 2 × 32768, RGBA 16384, ICC 2 × 2^20(해제 상한 1 MiB).
        let small = DecodeLimits {
            max_pixels: 4096,
            max_inflated: 1 << 20,
        };
        assert_eq!(
            png_check_memory_bytes(10, small),
            65_536 + 65_536 + 16_384 + 2 * MIB + 80 + MIB
        );
        // 넘침은 포화합니다.
        let huge = DecodeLimits {
            max_pixels: u64::MAX,
            max_inflated: usize::MAX,
        };
        assert_eq!(png_check_memory_bytes(usize::MAX, huge), u64::MAX);
        assert_eq!(capacity_of(0), 8);
        assert_eq!(capacity_of(9), 16);
        assert_eq!(capacity_of(1 << 29), 1 << 29);
        assert_eq!(capacity_of((1 << 29) + 1), 1 << 30);
    }

    /// worker 정책의 검사는 메모리 상한을 검사 상한까지 올리고, 더 큰 상한과 상한 없음(0)은 그대로 둡니다. 정책 값 자체는
    /// 바꾸지 않습니다.
    #[test]
    fn check_raises_only_the_worker_memory_limit() {
        use stellar_assets::isolate::{WorkerLimits, WorkerProcess};
        let job = PngCheckJob {
            bytes: vec![0; 100],
            limits: DecodeLimits::default(),
        };
        let needed = png_check_memory_bytes(100, DecodeLimits::default());
        for (memory, sent) in [
            (1 << 30, needed),
            (8 << 20, needed),
            (needed + 1, needed + 1),
            (0, 0),
        ] {
            let dir = std::env::temp_dir().join(format!(
                "stellar-png-check-limit-{}-{memory}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let request = dir.join("request.bin");
            // 받은 요청 header만 남기고 응답 없이 끝나는 흉내 worker.
            let policy = ParserIsolation::Worker(WorkerProcess {
                program: "/bin/sh".into(),
                args: vec![
                    "-c".into(),
                    r#"/bin/cat > "$0""#.into(),
                    request.clone().into(),
                ],
                limits: WorkerLimits {
                    memory_bytes: memory,
                    ..WorkerLimits::default()
                },
            });
            let before = policy.clone();
            assert!(check_png_isolated(&policy, &job).is_err());
            assert_eq!(policy, before);
            let sent_bytes = std::fs::read(&request).unwrap();
            let header =
                stellar_assets::isolate::frame::read_request_header(&mut &sent_bytes[..]).unwrap();
            assert_eq!(header.kind, ParserKind::PngCheck);
            assert_eq!(header.memory_limit, sent, "정책 상한 {memory}");
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn forged_outputs_are_rejected() {
        let mut bytes = PngDecodeJob::encode_output(&DecodedPng {
            width: 3,
            ..sample_png()
        });
        assert!(PngDecodeJob::decode_output(&bytes).is_err());
        bytes = PngDecodeJob::encode_output(&sample_png());
        for len in 0..bytes.len() {
            assert!(PngDecodeJob::decode_output(&bytes[..len]).is_err());
        }
        bytes.push(0);
        assert_eq!(
            PngDecodeJob::decode_output(&bytes),
            Err(FrameError::Trailing)
        );
    }
}
