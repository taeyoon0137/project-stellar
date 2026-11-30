//! font face 검사 job (ADR-0143 결정 5).
//!
//! parser는 `stellar_text::isolate::probe_font` 하나입니다. 이 type은 그 요청을 감싸 frame codec을 붙입니다.

use stellar_assets::isolate::{
    run_isolated, FrameError, IsolatedJob, JobOutcome, ParserIsolation, ParserKind, PayloadReader,
    PayloadWriter, WorkerDiagnostic,
};
use stellar_text::isolate::probe_font;
pub use stellar_text::isolate::{FontProbeError, FontProbeReport, FontProbeRequest};
pub use stellar_text::shaping::{FontLoadError, LineMetrics};

/// font face 검사 job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontProbeJob(pub FontProbeRequest);

/// 정책에 따라 font face를 검사합니다.
pub fn probe_font_isolated(
    policy: &ParserIsolation,
    request: FontProbeRequest,
) -> Result<JobOutcome<FontProbeJob>, WorkerDiagnostic> {
    run_isolated(policy, &FontProbeJob(request))
}

impl IsolatedJob for FontProbeJob {
    const KIND: ParserKind = ParserKind::FontProbe;
    type Output = FontProbeReport;
    type Rejection = FontProbeError;

    fn run(&self) -> Result<FontProbeReport, FontProbeError> {
        probe_font(&self.0)
    }

    fn encode_request(&self) -> Vec<u8> {
        let mut w = PayloadWriter::new();
        w.u32(self.0.face_index)
            .str(&self.0.sample)
            .bytes(&self.0.bytes);
        w.finish()
    }

    fn decode_request(payload: &[u8]) -> Result<FontProbeJob, FrameError> {
        let mut r = PayloadReader::new(payload);
        let face_index = r.u32()?;
        let sample = r.str()?.to_string();
        let bytes = r.bytes()?.to_vec();
        r.finish()?;
        Ok(FontProbeJob(FontProbeRequest {
            bytes,
            face_index,
            sample,
        }))
    }

    fn encode_output(report: &FontProbeReport) -> Vec<u8> {
        let mut w = PayloadWriter::new();
        w.u32(report.face_index)
            .u16(report.units_per_em)
            .u32(report.glyph_count)
            .i32(report.line_metrics.ascender)
            .i32(report.line_metrics.descender)
            .i32(report.line_metrics.line_gap)
            .u32(report.missing_chars)
            .u32(report.shaped_glyphs)
            .u32(report.outlined_glyphs)
            .u32(report.outline_failures);
        w.finish()
    }

    fn decode_output(payload: &[u8]) -> Result<FontProbeReport, FrameError> {
        let mut r = PayloadReader::new(payload);
        let report = FontProbeReport {
            face_index: r.u32()?,
            units_per_em: r.u16()?,
            glyph_count: r.u32()?,
            line_metrics: LineMetrics {
                ascender: r.i32()?,
                descender: r.i32()?,
                line_gap: r.i32()?,
            },
            missing_chars: r.u32()?,
            shaped_glyphs: r.u32()?,
            outlined_glyphs: r.u32()?,
            outline_failures: r.u32()?,
        };
        r.finish()?;
        Ok(report)
    }

    fn encode_rejection(rejection: &FontProbeError) -> Vec<u8> {
        let mut w = PayloadWriter::new();
        match rejection {
            FontProbeError::TooLarge { len, limit } => {
                w.u8(1).u64(*len).u64(*limit);
            }
            FontProbeError::SampleTooLong { chars, limit } => {
                w.u8(2).u64(*chars).u64(*limit);
            }
            FontProbeError::Load(FontLoadError::Unsupported { face_index }) => {
                w.u8(3).u32(*face_index);
            }
            FontProbeError::Load(FontLoadError::NotSfnt) => {
                w.u8(4);
            }
            FontProbeError::Shape { reason } => {
                w.u8(5).str(reason);
            }
        }
        w.finish()
    }

    fn decode_rejection(payload: &[u8]) -> Result<FontProbeError, FrameError> {
        let mut r = PayloadReader::new(payload);
        let rejection = match r.u8()? {
            1 => FontProbeError::TooLarge {
                len: r.u64()?,
                limit: r.u64()?,
            },
            2 => FontProbeError::SampleTooLong {
                chars: r.u64()?,
                limit: r.u64()?,
            },
            3 => FontProbeError::Load(FontLoadError::Unsupported {
                face_index: r.u32()?,
            }),
            4 => FontProbeError::Load(FontLoadError::NotSfnt),
            5 => FontProbeError::Shape {
                reason: r.str()?.to_string(),
            },
            _ => return Err(FrameError::Invalid("모르는 font 거부 종류")),
        };
        r.finish()?;
        Ok(rejection)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_report_and_rejections_round_trip() {
        let job = FontProbeJob(FontProbeRequest {
            bytes: vec![0, 1, 0, 0, 9],
            face_index: 2,
            sample: "가나 abc".into(),
        });
        assert_eq!(
            FontProbeJob::decode_request(&job.encode_request()).unwrap(),
            job
        );
        let report = FontProbeReport {
            face_index: 1,
            units_per_em: 2048,
            glyph_count: 900,
            line_metrics: LineMetrics {
                ascender: 1900,
                descender: -500,
                line_gap: 0,
            },
            missing_chars: 3,
            shaped_glyphs: 40,
            outlined_glyphs: 30,
            outline_failures: 1,
        };
        let bytes = FontProbeJob::encode_output(&report);
        assert_eq!(FontProbeJob::decode_output(&bytes).unwrap(), report);
        for len in 0..bytes.len() {
            assert!(FontProbeJob::decode_output(&bytes[..len]).is_err());
        }
        for rejection in [
            FontProbeError::TooLarge { len: 9, limit: 8 },
            FontProbeError::SampleTooLong {
                chars: 600,
                limit: 512,
            },
            FontProbeError::Load(FontLoadError::Unsupported { face_index: 7 }),
            FontProbeError::Load(FontLoadError::NotSfnt),
            FontProbeError::Shape {
                reason: "engine".into(),
            },
        ] {
            let bytes = FontProbeJob::encode_rejection(&rejection);
            assert_eq!(FontProbeJob::decode_rejection(&bytes).unwrap(), rejection);
        }
        assert!(FontProbeJob::decode_rejection(&[99]).is_err());
    }
}
