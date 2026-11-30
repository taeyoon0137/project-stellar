//! worker process에서 실행할 수 있는 font face 검사 (XVI.7.4, ADR-0143 결정 5).
//!
//! [`probe_font`]는 신뢰하지 않는 font bytes를 앱 process가 쓰기 전에 같은 parser 경로로 한 번 끝까지 읽어 봅니다.
//! face 로드(table directory·`head`·`maxp`·metric table), cmap 조회, 표본 문자열 shaping(GSUB·GPOS), shaping glyph의
//! 외곽선(`glyf`·`CFF`·variation) 순서입니다. 앱은 이 함수를 `tools/stellar-parser-worker`의 font 검사 job으로 worker
//! process에서 실행해, parser가 process를 죽이는 입력이라도 앱이 아니라 worker만 끝나게 할 수 있습니다. parser는 결정론적이므로 worker 검사를 통과한 bytes는 앱 안에서도 같은 경로를 같은 결과로 지납니다.
//!
//! 검사하지 않는 경로(표본에 없는 문자·glyph의 lazy table 읽기)는 남습니다. 그 경로는 기존 parser의 무 panic 계약
//! (shaping·outline 모듈 문서)이 지킵니다.

use std::collections::BTreeSet;
use std::fmt;

use crate::shaping::{
    shape, FontFace, FontLoadError, GlyphId, LineMetrics, ScriptTag, ShapeRequest, TextDirection,
};
use crate::units::FontSize;

/// 검사할 font file 최대 크기(byte). `config/asset-import.yaml` 단일 파일 상한보다 작게 둡니다(font는 수십 MiB 이하).
pub const MAX_PROBE_FONT_BYTES: usize = 256 << 20;

/// 표본 문자열 최대 문자 수.
pub const MAX_PROBE_SAMPLE_CHARS: usize = 512;

/// 외곽선을 그려 볼 최대 glyph 수(표본 shaping 결과의 서로 다른 glyph).
pub const MAX_PROBE_OUTLINES: usize = 512;

/// 표본을 주지 않았을 때 쓰는 문자열(Latin 대소문자·숫자·기호).
pub const DEFAULT_PROBE_SAMPLE: &str = "Hamburgefonstiv HAMBURGEFONSTIV 0123456789 .,:;!?()&@";

/// 외곽선 검사 크기(px).
const PROBE_OUTLINE_PX: i32 = 64;

/// font 검사 요청.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontProbeRequest {
    /// font file bytes.
    pub bytes: Vec<u8>,
    /// 검사할 face index(collection이 아니면 0).
    pub face_index: u32,
    /// shaping·외곽선을 확인할 표본. 비어 있으면 [`DEFAULT_PROBE_SAMPLE`]입니다.
    pub sample: String,
}

/// font 검사 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FontProbeReport {
    /// 검사한 face index.
    pub face_index: u32,
    /// em당 unit.
    pub units_per_em: u16,
    /// glyph 수.
    pub glyph_count: u32,
    /// 줄 metric.
    pub line_metrics: LineMetrics,
    /// 표본 문자 중 cmap에 없는 문자 수.
    pub missing_chars: u32,
    /// 표본 shaping glyph 수.
    pub shaped_glyphs: u32,
    /// 외곽선을 그린 서로 다른 glyph 수.
    pub outlined_glyphs: u32,
    /// 외곽선이 잘못되었거나 예산을 넘은 glyph 수(앱은 그 glyph를 그리지 않습니다).
    pub outline_failures: u32,
}

/// font 검사 거부.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontProbeError {
    /// font file이 상한보다 큽니다.
    TooLarge {
        /// 길이.
        len: u64,
        /// 상한.
        limit: u64,
    },
    /// 표본 문자열이 상한보다 깁니다.
    SampleTooLong {
        /// 문자 수.
        chars: u64,
        /// 상한.
        limit: u64,
    },
    /// face를 로드하지 못했습니다.
    Load(FontLoadError),
    /// 표본 shaping이 실패했습니다.
    Shape {
        /// 실패 설명.
        reason: String,
    },
}

impl fmt::Display for FontProbeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FontProbeError::TooLarge { len, limit } => {
                write!(f, "font file {len} byte가 상한 {limit} byte를 넘습니다")
            }
            FontProbeError::SampleTooLong { chars, limit } => {
                write!(f, "표본 {chars}자가 상한 {limit}자를 넘습니다")
            }
            FontProbeError::Load(error) => write!(f, "font face를 로드하지 못했습니다: {error}"),
            FontProbeError::Shape { reason } => write!(f, "표본 shaping 실패: {reason}"),
        }
    }
}

impl std::error::Error for FontProbeError {}

/// font face 하나를 검사합니다(모듈 문서). 어떤 입력에도 panic하지 않습니다.
pub fn probe_font(request: &FontProbeRequest) -> Result<FontProbeReport, FontProbeError> {
    if request.bytes.len() > MAX_PROBE_FONT_BYTES {
        return Err(FontProbeError::TooLarge {
            len: request.bytes.len() as u64,
            limit: MAX_PROBE_FONT_BYTES as u64,
        });
    }
    let sample = if request.sample.is_empty() {
        DEFAULT_PROBE_SAMPLE
    } else {
        request.sample.as_str()
    };
    let chars = sample.chars().count();
    if chars > MAX_PROBE_SAMPLE_CHARS {
        return Err(FontProbeError::SampleTooLong {
            chars: chars as u64,
            limit: MAX_PROBE_SAMPLE_CHARS as u64,
        });
    }
    let face = FontFace::from_bytes(request.bytes.clone(), request.face_index)
        .map_err(FontProbeError::Load)?;
    let missing_chars = sample
        .chars()
        .filter(|c| !c.is_whitespace() && face.nominal_glyph(*c).is_none())
        .count() as u32;
    let run = shape(
        &face,
        &ShapeRequest {
            text: sample,
            range: 0..sample.len(),
            direction: TextDirection::LeftToRight,
            script: ScriptTag::COMMON,
            language: None,
            features: &[],
        },
    )
    .map_err(|error| FontProbeError::Shape {
        reason: error.to_string(),
    })?;
    let glyphs: BTreeSet<GlyphId> = run
        .glyphs
        .iter()
        .map(|g| g.glyph)
        .take(MAX_PROBE_OUTLINES)
        .collect();
    let size = FontSize::from_px(PROBE_OUTLINE_PX).map_err(|_| FontProbeError::Shape {
        reason: "외곽선 검사 크기가 잘못되었습니다".to_string(),
    })?;
    let (mut outlined, mut failures) = (0u32, 0u32);
    for glyph in glyphs {
        match face.glyph_outline(glyph, size) {
            Ok(_) => outlined += 1,
            Err(_) => failures += 1,
        }
    }
    Ok(FontProbeReport {
        face_index: request.face_index,
        units_per_em: face.units_per_em(),
        glyph_count: face.glyph_count(),
        line_metrics: face.line_metrics(),
        missing_chars,
        shaped_glyphs: run.glyphs.len() as u32,
        outlined_glyphs: outlined,
        outline_failures: failures,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fonts::{latin_spec, outline_test_font};

    fn request(bytes: Vec<u8>) -> FontProbeRequest {
        FontProbeRequest {
            bytes,
            face_index: 0,
            sample: String::new(),
        }
    }

    #[test]
    fn valid_fonts_report_metrics_shaping_and_outlines() {
        let bytes = latin_spec().build();
        let report = probe_font(&FontProbeRequest {
            sample: "ab".into(),
            ..request(bytes.clone())
        })
        .unwrap();
        let face = FontFace::from_bytes(bytes, 0).unwrap();
        assert_eq!(report.units_per_em, face.units_per_em());
        assert_eq!(report.glyph_count, face.glyph_count());
        assert_eq!(report.line_metrics, face.line_metrics());
        assert_eq!(report.shaped_glyphs, 2);
        assert_eq!(report.missing_chars, 0);

        let outline = probe_font(&request(outline_test_font())).unwrap();
        assert!(outline.outlined_glyphs > 0);
        assert!(
            outline.missing_chars > 0,
            "표본 대부분은 시험 font에 없습니다"
        );
    }

    #[test]
    fn malformed_and_oversized_inputs_are_typed_rejections() {
        assert!(matches!(
            probe_font(&request(b"not a font".to_vec())),
            Err(FontProbeError::Load(_))
        ));
        assert!(matches!(
            probe_font(&FontProbeRequest {
                face_index: 3,
                ..request(latin_spec().build())
            }),
            Err(FontProbeError::Load(FontLoadError::Unsupported {
                face_index: 3
            }))
        ));
        assert!(matches!(
            probe_font(&FontProbeRequest {
                sample: "a".repeat(MAX_PROBE_SAMPLE_CHARS + 1),
                ..request(latin_spec().build())
            }),
            Err(FontProbeError::SampleTooLong { .. })
        ));
        assert!(matches!(
            probe_font(&request(vec![0; MAX_PROBE_FONT_BYTES + 1])),
            Err(FontProbeError::TooLarge { .. })
        ));
    }

    #[test]
    fn every_truncation_of_a_valid_font_is_handled_without_panic() {
        let bytes = outline_test_font();
        for len in (0..bytes.len()).step_by(7) {
            let _ = probe_font(&request(bytes[..len].to_vec()));
        }
    }

    fn assert_empty_or_rejected(result: Result<FontProbeReport, FontProbeError>) {
        if let Ok(report) = result {
            assert_eq!(report.glyph_count, 0);
            assert_eq!(report.outlined_glyphs, 0);
        }
    }

    #[test]
    fn giant_table_records_are_rejected_or_survived() {
        // sfnt header 1 table, record 길이가 파일보다 훨씬 깁니다.
        let mut bytes = vec![0, 1, 0, 0, 0, 1, 0, 16, 0, 0, 0, 0];
        bytes.extend_from_slice(b"cmap");
        bytes.extend_from_slice(&[0, 0, 0, 0]);
        bytes.extend_from_slice(&28u32.to_be_bytes());
        bytes.extend_from_slice(&0xFFFF_FF00u32.to_be_bytes());
        // 범위 밖 table은 없는 table로 읽혀 glyph가 없는 face가 됩니다. 어느 쪽이든 panic·거대 할당은 없습니다.
        assert_empty_or_rejected(probe_font(&request(bytes)));
        // table 수가 최대인데 directory가 없습니다.
        let header = vec![0, 1, 0, 0, 0xFF, 0xFF, 0, 0, 0, 0, 0, 0];
        assert_empty_or_rejected(probe_font(&request(header)));
    }
}
