//! PNG decode job (ADR-0143 결정 5).
//!
//! parser는 `stellar_export::png::decode::decode_png` 하나입니다. in-process 정책은 이 함수를 바로 부르고, worker는 같은
//! 함수를 부른 결과를 frame으로 돌려줍니다. 거부 값은 두 경로가 같은 값이 되도록 소유 문자열로 옮긴
//! [`PngRejection`]입니다.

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
        let mut w = PayloadWriter::new();
        w.u64(self.limits.max_pixels)
            .u64(self.limits.max_inflated as u64)
            .bytes(&self.bytes);
        w.finish()
    }

    fn decode_request(payload: &[u8]) -> Result<PngDecodeJob, FrameError> {
        let mut r = PayloadReader::new(payload);
        let max_pixels = r.u64()?;
        let max_inflated = usize_from(r.u64()?)?;
        let bytes = r.bytes()?.to_vec();
        r.finish()?;
        Ok(PngDecodeJob {
            bytes,
            limits: DecodeLimits {
                max_pixels,
                max_inflated,
            },
        })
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
        let mut w = PayloadWriter::new();
        w.u8(rejection.kind.code());
        if let PngRejectionKind::Crc { chunk } = rejection.kind {
            w.raw(&chunk);
        }
        w.str(&rejection.message);
        w.finish()
    }

    fn decode_rejection(payload: &[u8]) -> Result<PngRejection, FrameError> {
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
