//! 저장 View → PNG 내보내기 (XX.2.3, ADR-0116 결정 5).
//!
//! [`prepare_view_png`]는 저장 generation의 문서 View를 SVG와 같은 공용 준비([`crate::export_view`]: 앱과 같은 scene
//! 변환 → 입력 고정 → 사전 진단 → 진행 허가)로 준비합니다. [`export_view_png`]는 그 결과를 worker([`PngExport`])로
//! 렌더·저장하고, [`render_view_png`]는 파일을 쓰지 않고 PNG bytes만 돌려줍니다(MCP).
//!
//! # PNG 규칙
//!
//! - 준비 규칙(저장 generation만, 빠진 node·사전 진단 확인, 이미지, revision 고정)은 [`crate::export_view`]에 있습니다.
//! - **이미지 asset 해석 위치**: 기본 진입점은 사용자 설정과 프로젝트 신뢰로 정합니다(신뢰하지 않은 프로젝트는 worker
//!   process, ADR-0160). `_with` 진입점은 정책을 직접 받습니다. CLI(`stellar export png`)와 MCP(`document.export_png`)는
//!   기본 진입점을 씁니다.
//! - **target**: CPU target([`SoftwareTarget`])입니다. headless 도구는 GPU backend에 닿지 않습니다(ADR-0005 §8).
//!   CPU target이 아직 그리지 않는 효과(drop shadow, layer blur, Normal이 아닌 blend)는 근사하지 않고 렌더 오류입니다.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use stellar_export::capture::CaptureError;
use stellar_export::png::{render_png, PngFile, PngOptions};
use stellar_export::preflight::ConfirmedExport;
use stellar_export::raster::software::SoftwareTarget;
use stellar_export::raster::{CancelToken, OffscreenTarget};
use stellar_export::request::ExportFormat;
use stellar_export::text::NoText;

use super::{PngExport, PngSaveError, PngSaveOutcome};
use crate::core_types::ids::StableId;
use crate::error::DocumentReadError;
use crate::export_view::{prepare_view, ViewExportError, ViewExportRequest};
pub use crate::export_view::{SkippedNode, BASE_PROFILE};
use crate::parser_isolation::{snapshot_parser_isolation, ParserIsolation};
use crate::snapshot::ProjectSnapshot;

/// 저장 View PNG 내보내기 요청.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewPngRequest {
    /// 문서.
    pub document: StableId,
    /// View.
    pub view: StableId,
    /// 출력 배율(1 = scene 단위 1 → 1 pixel).
    pub scale: f32,
    /// 출력 색 profile 이름(`srgb`·`display-p3`).
    pub profile: String,
    /// 배경 CSS 색(없으면 투명).
    pub background: Option<String>,
    /// 출력 경로(절대 경로, `.png`). [`render_view_png`]는 이 경로에 쓰지 않습니다.
    pub output: PathBuf,
    /// 확인이 필요한 사전 진단을 확인하고 진행합니다.
    pub accept_issues: bool,
    /// 변환이 넣지 못한 node를 빼고 그리는 것을 확인합니다.
    pub omit_skipped: bool,
}

/// 내보내기 준비 결과.
#[derive(Debug, Clone)]
pub struct PreparedViewPng {
    /// 진행 허가.
    pub export: ConfirmedExport,
    /// encoder 옵션.
    pub options: PngOptions,
    /// 빠진 node(확인함).
    pub skipped: Vec<SkippedNode>,
    /// 확인한 사전 진단(표시 문장).
    pub accepted: Vec<String>,
    /// 적용하지 않은 View Variant patch 수(Variant를 고르지 않으면 0).
    pub unapplied_variant_patches: usize,
    target: Arc<SoftwareTarget>,
}

impl PreparedViewPng {
    /// 렌더 target.
    pub fn target(&self) -> Arc<dyn OffscreenTarget + Send + Sync> {
        self.target.clone()
    }
}

/// 저장 View PNG 내보내기 실패.
#[derive(Debug)]
pub enum ViewPngError {
    /// 저장된 generation이 없습니다.
    Unsaved,
    /// 문서를 읽지 못했습니다.
    Document(DocumentReadError),
    /// 문서에 View가 없습니다.
    UnknownView(StableId),
    /// 요청 값이 잘못되었습니다.
    InvalidRequest(String),
    /// scene을 만들지 못했습니다.
    Scene(String),
    /// 변환이 넣지 못한 node가 있습니다(`omit_skipped`로 확인).
    SkippedNodes(Vec<SkippedNode>),
    /// PNG가 아닌 이미지 asset.
    UnsupportedImage {
        /// asset.
        asset: StableId,
        /// media type.
        media: String,
    },
    /// 내보내기 입력 고정 실패(보이는 내용 없음 등).
    Capture(CaptureError),
    /// 확인이 필요한 사전 진단이 있습니다(`accept_issues`로 확인).
    ConfirmationRequired(Vec<String>),
    /// 진행할 수 없는 사전 진단.
    Rejected(String),
    /// 렌더·encode·저장 실패.
    Save(PngSaveError),
}

impl fmt::Display for ViewPngError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ViewPngError::Unsaved => f.write_str("저장된 generation이 없습니다"),
            ViewPngError::Document(error) => write!(f, "문서를 읽지 못했습니다: {error}"),
            ViewPngError::UnknownView(view) => write!(f, "문서에 View {view}가 없습니다"),
            ViewPngError::InvalidRequest(message) => f.write_str(message),
            ViewPngError::Scene(message) => write!(f, "scene을 만들지 못했습니다: {message}"),
            ViewPngError::SkippedNodes(nodes) => write!(
                f,
                "그리지 못하는 node {}개가 있습니다(빼고 그리려면 확인이 필요합니다)",
                nodes.len()
            ),
            ViewPngError::UnsupportedImage { asset, media } => write!(
                f,
                "이미지 asset {asset}의 형식 {media}를 PNG 내보내기가 해석하지 못합니다"
            ),
            ViewPngError::Capture(error) => write!(f, "내보내기 범위를 정하지 못했습니다: {error}"),
            ViewPngError::ConfirmationRequired(issues) => {
                write!(f, "확인이 필요한 사전 진단 {}개가 있습니다", issues.len())
            }
            ViewPngError::Rejected(message) => write!(f, "내보낼 수 없습니다: {message}"),
            ViewPngError::Save(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for ViewPngError {}

/// 렌더·encode·저장 실패([`ViewPngError::Save`])의 종류. CLI 종료 code와 MCP 실패 종류가 같은 분류를 씁니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveFailure {
    /// target이 그리지 못하는 기능(예: CPU target의 drop shadow·layer blur·Normal이 아닌 blend, 이미지 형식).
    Unsupported,
    /// 출력 pixel 크기가 상한을 넘습니다.
    TooLarge,
    /// 출력 파일을 쓰지 못했습니다.
    Write,
    /// 취소되었습니다.
    Cancelled,
    /// 그 밖의 렌더·encode 실패.
    Render,
}

impl SaveFailure {
    /// 안정 code(CLI·MCP 보고용).
    pub const fn code(self) -> &'static str {
        match self {
            SaveFailure::Unsupported => "png-unsupported",
            SaveFailure::TooLarge => "png-too-large",
            SaveFailure::Write => "png-write-failed",
            SaveFailure::Cancelled => "png-cancelled",
            SaveFailure::Render => "png-render-failed",
        }
    }
}

impl ViewPngError {
    /// 렌더·encode·저장 실패의 종류. [`ViewPngError::Save`]가 아니면 `None`입니다.
    pub fn save_failure(&self) -> Option<SaveFailure> {
        use stellar_export::png::PngExportError;
        use stellar_export::raster::OffscreenError;
        let ViewPngError::Save(error) = self else {
            return None;
        };
        Some(match error {
            PngSaveError::Write { .. } => SaveFailure::Write,
            PngSaveError::Cancelled => SaveFailure::Cancelled,
            PngSaveError::Export(PngExportError::Cancelled)
            | PngSaveError::Export(PngExportError::Render(OffscreenError::Cancelled)) => {
                SaveFailure::Cancelled
            }
            PngSaveError::Export(PngExportError::Render(OffscreenError::Unsupported {
                ..
            })) => SaveFailure::Unsupported,
            PngSaveError::Export(PngExportError::Render(OffscreenError::TooLarge { .. })) => {
                SaveFailure::TooLarge
            }
            PngSaveError::Export(_) => SaveFailure::Render,
        })
    }

    /// 준비 단계 실패면 형식과 무관한 [`ViewExportError`]로, 렌더·저장 실패([`ViewPngError::Save`])면 그대로 돌려줍니다.
    /// CLI가 PNG·SVG 준비 실패를 한 분류로 보고할 때 씁니다(ADR-0142 결정 1).
    pub fn into_prepare(self) -> Result<ViewExportError, PngSaveError> {
        Ok(match self {
            ViewPngError::Unsaved => ViewExportError::Unsaved,
            ViewPngError::Document(error) => ViewExportError::Document(error),
            ViewPngError::UnknownView(view) => ViewExportError::UnknownView(view),
            ViewPngError::InvalidRequest(message) => ViewExportError::InvalidRequest(message),
            ViewPngError::Scene(message) => ViewExportError::Scene(message),
            ViewPngError::SkippedNodes(nodes) => ViewExportError::SkippedNodes(nodes),
            ViewPngError::UnsupportedImage { asset, media } => {
                ViewExportError::UnsupportedImage { asset, media }
            }
            ViewPngError::Capture(error) => ViewExportError::Capture(error),
            ViewPngError::ConfirmationRequired(issues) => {
                ViewExportError::ConfirmationRequired(issues)
            }
            ViewPngError::Rejected(message) => ViewExportError::Rejected(message),
            ViewPngError::Save(error) => return Err(error),
        })
    }
}

impl From<ViewExportError> for ViewPngError {
    fn from(error: ViewExportError) -> ViewPngError {
        match error {
            ViewExportError::Unsaved => ViewPngError::Unsaved,
            ViewExportError::Document(error) => ViewPngError::Document(error),
            ViewExportError::UnknownView(view) => ViewPngError::UnknownView(view),
            ViewExportError::InvalidRequest(message) => ViewPngError::InvalidRequest(message),
            ViewExportError::Scene(message) => ViewPngError::Scene(message),
            ViewExportError::SkippedNodes(nodes) => ViewPngError::SkippedNodes(nodes),
            ViewExportError::UnsupportedImage { asset, media } => {
                ViewPngError::UnsupportedImage { asset, media }
            }
            ViewExportError::Capture(error) => ViewPngError::Capture(error),
            ViewExportError::ConfirmationRequired(issues) => {
                ViewPngError::ConfirmationRequired(issues)
            }
            ViewExportError::Rejected(message) => ViewPngError::Rejected(message),
        }
    }
}

impl ViewPngRequest {
    /// 형식과 무관한 준비 요청.
    pub fn view_request(&self) -> ViewExportRequest {
        ViewExportRequest {
            document: self.document,
            view: self.view,
            variant: None,
            scale: self.scale,
            background: self.background.clone(),
            output: self.output.clone(),
            accept_issues: self.accept_issues,
            omit_skipped: self.omit_skipped,
        }
    }
}

/// 저장 View를 내보내기 진행 허가까지 준비합니다(준비 규칙은 [`crate::export_view`]).
pub fn prepare_view_png(
    snapshot: &ProjectSnapshot,
    request: &ViewPngRequest,
) -> Result<PreparedViewPng, ViewPngError> {
    prepare_view_png_with(snapshot, request, &snapshot_parser_isolation(snapshot))
}

/// [`prepare_view_png`]에 이미지 asset 해석 위치를 직접 넘긴 버전.
pub fn prepare_view_png_with(
    snapshot: &ProjectSnapshot,
    request: &ViewPngRequest,
    parsers: &ParserIsolation,
) -> Result<PreparedViewPng, ViewPngError> {
    prepare(snapshot, request, None, parsers)
}

fn prepare(
    snapshot: &ProjectSnapshot,
    request: &ViewPngRequest,
    variant: Option<StableId>,
    parsers: &ParserIsolation,
) -> Result<PreparedViewPng, ViewPngError> {
    // profile 이름은 scene·진단보다 먼저 검사합니다(잘못된 요청은 문서를 읽지 않고 거부).
    let options = PngOptions::from_names(&request.profile, 8)
        .map_err(|error| ViewPngError::InvalidRequest(error.to_string()))?;
    let prepared = prepare_view(
        snapshot,
        &ViewExportRequest {
            variant,
            ..request.view_request()
        },
        ExportFormat::Png,
        parsers,
    )?;
    let target = Arc::new(SoftwareTarget::new(prepared.assets, Arc::new(NoText)));
    Ok(PreparedViewPng {
        export: prepared.export,
        options,
        skipped: prepared.skipped,
        accepted: prepared.accepted,
        unapplied_variant_patches: prepared.unapplied_variant_patches,
        target,
    })
}

/// 저장한 PNG와 준비 정보.
#[derive(Debug, Clone)]
pub struct ViewPngOutcome {
    /// 저장 결과.
    pub saved: PngSaveOutcome,
    /// 빠진 node(확인함).
    pub skipped: Vec<SkippedNode>,
    /// 확인한 사전 진단.
    pub accepted: Vec<String>,
}

/// 저장 View를 PNG로 렌더해 요청 경로에 저장합니다(worker 렌더, atomic 저장).
pub fn export_view_png(
    snapshot: &ProjectSnapshot,
    request: &ViewPngRequest,
) -> Result<ViewPngOutcome, ViewPngError> {
    export_view_png_with(snapshot, request, &snapshot_parser_isolation(snapshot))
}

/// [`export_view_png`]에 이미지 asset 해석 위치를 직접 넘긴 버전.
pub fn export_view_png_with(
    snapshot: &ProjectSnapshot,
    request: &ViewPngRequest,
    parsers: &ParserIsolation,
) -> Result<ViewPngOutcome, ViewPngError> {
    save(prepare_view_png_with(snapshot, request, parsers)?)
}

/// [`export_view_png`] with one saved View Variant applied.
pub fn export_variant_png(
    snapshot: &ProjectSnapshot,
    request: &ViewPngRequest,
    variant: StableId,
) -> Result<ViewPngOutcome, ViewPngError> {
    let parsers = snapshot_parser_isolation(snapshot);
    save(prepare(snapshot, request, Some(variant), &parsers)?)
}

fn save(prepared: PreparedViewPng) -> Result<ViewPngOutcome, ViewPngError> {
    let job = PngExport::start(prepared.export.clone(), prepared.target(), prepared.options)
        .map_err(ViewPngError::Save)?;
    let saved = job.finish().map_err(ViewPngError::Save)?;
    Ok(ViewPngOutcome {
        saved,
        skipped: prepared.skipped,
        accepted: prepared.accepted,
    })
}

/// 렌더한 PNG bytes와 준비 정보(파일을 쓰지 않음).
#[derive(Debug, Clone)]
pub struct RenderedViewPng {
    /// PNG.
    pub file: PngFile,
    /// 출력 profile 이름.
    pub profile: &'static str,
    /// 빠진 node(확인함).
    pub skipped: Vec<SkippedNode>,
    /// 확인한 사전 진단.
    pub accepted: Vec<String>,
}

/// 저장 View를 PNG bytes로 렌더합니다. 출력 경로에는 쓰지 않습니다.
pub fn render_view_png(
    snapshot: &ProjectSnapshot,
    request: &ViewPngRequest,
) -> Result<RenderedViewPng, ViewPngError> {
    render_view_png_with(snapshot, request, &snapshot_parser_isolation(snapshot))
}

/// [`render_view_png`]에 이미지 asset 해석 위치를 직접 넘긴 버전.
pub fn render_view_png_with(
    snapshot: &ProjectSnapshot,
    request: &ViewPngRequest,
    parsers: &ParserIsolation,
) -> Result<RenderedViewPng, ViewPngError> {
    let prepared = prepare_view_png_with(snapshot, request, parsers)?;
    let file = render_png(
        &prepared.export,
        prepared.target.as_ref(),
        prepared.options,
        &CancelToken::new(),
    )
    .map_err(|error| ViewPngError::Save(error.into()))?;
    Ok(RenderedViewPng {
        file,
        profile: prepared.options.profile().name(),
        skipped: prepared.skipped,
        accepted: prepared.accepted,
    })
}

/// [`render_view_png`]가 쓰지 않는 출력 경로(요청 계약상 절대 `.png` 경로가 필요해 프로젝트 root 아래 이름을 씁니다).
pub fn unwritten_output_path(root: &Path) -> PathBuf {
    root.join("stellar-export-preview.png")
}

/// PNG bytes의 base64(RFC 4648, SVG data URI와 같은 encoder).
pub fn png_base64(file: &PngFile) -> String {
    let mut out = String::new();
    stellar_export::svg::format::push_base64(&mut out, file.bytes());
    out
}
