//! 파일 parser worker (XVI.7.4, ADR-0143).
//!
//! - [`png`]·[`font`]: worker로 옮길 수 있는 parser job(PNG decode·PNG 검사·font 검사). host는 [`stellar_assets::isolate::run_isolated`]에 정책과 job을
//!   넘기고, worker 실행 파일은 같은 job으로 응답합니다. 그래서 in-process와 worker의 결과는 같은 값입니다.
//! - [`serve`]: worker 실행 파일의 요청 하나 처리.
//! - [`alloc`]: worker의 heap 상한 allocator. 상한에 닿으면 정해진 종료 code로 바로 끝납니다.
//!
//! worker는 파일 경로·환경 변수·프로젝트 정보를 받지 않고 요청 frame의 bytes만 읽습니다.

/// worker heap 상한 allocator.
pub mod alloc;

/// font face 검사 job.
pub mod font;

/// PNG decode job.
pub mod png;

/// 요청 하나 처리.
pub mod serve;

pub use font::FontProbeJob;
pub use png::{PngCheckJob, PngDecodeJob, PngRejection, PngRejectionKind, PngSummary};
