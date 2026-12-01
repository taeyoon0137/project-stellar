//! 신뢰하지 않는 글꼴 bytes를 앱 process가 해석하기 전의 검사 (ADR-0160 결정 4·6).
//!
//! project 글꼴을 열거나([`super::project_font::ProjectFontRecord::load_face`]) 가져올 때
//! ([`super::project_font::import_project_font`]) 호출자가 검사를 넘깁니다. 검사 구현은 이 crate 밖에 있습니다:
//! `stellar_ops::parser_isolation::ParserFontCheck`가 정책(ADR-0143·ADR-0160)에 따라 font 검사 job
//! (`stellar_text::isolate::probe_font`)을 worker process에서 실행합니다. 이 crate는 worker crate에 의존하지 않습니다.
//!
//! - [`InProcessFonts`]는 검사하지 않습니다(in-process 정책, 기존 동작).
//! - 검사가 실패하면 앱 process는 그 bytes를 shaping parser로 열지 않습니다. worker 실패(crash·시간·메모리·worker
//!   없음)도 실패이며 in-process로 대신 열지 않습니다(fail closed).

use std::fmt;

use stellar_assets::isolate::WorkerDiagnostic;
use stellar_text::isolate::FontProbeError;

/// 검사 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontCheckFailure {
    /// parser가 입력을 거부했습니다(in-process로 열어도 같은 거부).
    Rejected(FontProbeError),
    /// worker가 결과를 내지 못했습니다(crash·시간·메모리 상한·worker 없음·잘못된 응답).
    Worker(WorkerDiagnostic),
}

impl fmt::Display for FontCheckFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FontCheckFailure::Rejected(error) => write!(f, "글꼴 검사가 거부했습니다: {error}"),
            FontCheckFailure::Worker(diagnostic) => {
                write!(f, "글꼴을 격리 검사하지 못했습니다: {diagnostic}")
            }
        }
    }
}

impl std::error::Error for FontCheckFailure {}

/// 글꼴 face 하나를 앱 process가 열기 전에 검사합니다.
pub trait FontFaceCheck: Send + Sync {
    /// 검사가 bytes를 실제로 보는지. `false`면 호출자는 검사만을 위해 bytes를 읽지 않습니다.
    fn enabled(&self) -> bool {
        true
    }

    /// `bytes`의 `face_index` face를 검사합니다.
    fn check(&self, bytes: &[u8], face_index: u32) -> Result<(), FontCheckFailure>;
}

/// 검사하지 않습니다(in-process 정책).
#[derive(Debug, Clone, Copy, Default)]
pub struct InProcessFonts;

impl FontFaceCheck for InProcessFonts {
    fn enabled(&self) -> bool {
        false
    }

    fn check(&self, _: &[u8], _: u32) -> Result<(), FontCheckFailure> {
        Ok(())
    }
}
