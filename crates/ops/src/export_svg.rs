//! 저장 View → SVG 파일 (XXIV.1.4, ADR-0142 결정 1).
//!
//! 준비는 PNG와 같은 [`crate::export_view::prepare_view`]입니다(앱과 같은 scene 변환, 입력 고정, 사전 진단, 진행 허가).
//! 쓰기는 export crate의 SVG writer([`write_svg`], XX.3)이고, 저장은 storage atomic 쓰기(같은 디렉터리 temp → fsync →
//! rename)입니다. 쓰기에 실패하면 최종 경로는 이전 상태 그대로입니다.
//!
//! - 텍스트: SVG 정책은 모든 Text를 glyph outline Path로 씁니다(아키텍처 §34). headless 도구에는 Text layout이 없어
//!   scene 변환이 Text node를 넣지 못합니다. 그 node는 빠진 node로 보고하고 `omit_skipped` 확인 없이는 실패합니다.
//! - 래스터 경계: headless 도구에는 offscreen rasterizer가 없습니다. 래스터 경계가 필요한 기능(shadow·blur·Normal이 아닌
//!   blend)은 사전 진단이 형식 차단으로 거부합니다(근사·조용한 생략 없음).
//! - 결정론: 같은 저장 generation·요청이면 byte 단위로 같은 문서입니다(XX.3.3 writer 계약).

use std::fmt;
use std::path::PathBuf;

use stellar_export::request::ExportFormat;
use stellar_export::svg::{write_svg, SvgDocument, SvgExportError, SvgWriteOptions};
use stellar_export::text::NoText;
use stellar_storage::atomic_file::write_file_atomic;

use crate::export_view::{prepare_view, SkippedNode, ViewExportError, ViewExportRequest};
use crate::parser_isolation::{snapshot_parser_isolation, ParserIsolation};
use crate::snapshot::ProjectSnapshot;

/// 저장 View SVG 내보내기 실패.
#[derive(Debug)]
pub enum ViewSvgError {
    /// 준비 실패(PNG와 같은 분류).
    Prepare(ViewExportError),
    /// SVG writer 실패(기록할 수 없는 기능·값·출력 상한 등).
    Write(SvgExportError),
    /// 출력 파일을 쓰지 못했습니다. 최종 경로는 이전 상태입니다.
    Save {
        /// 대상 경로.
        path: PathBuf,
        /// 원인.
        error: std::io::Error,
    },
}

impl fmt::Display for ViewSvgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ViewSvgError::Prepare(error) => write!(f, "{error}"),
            ViewSvgError::Write(error) => write!(f, "SVG를 쓰지 못했습니다: {error}"),
            ViewSvgError::Save { path, error } => {
                write!(f, "SVG를 {}에 저장하지 못했습니다: {error}", path.display())
            }
        }
    }
}

impl std::error::Error for ViewSvgError {}

impl From<ViewExportError> for ViewSvgError {
    fn from(error: ViewExportError) -> ViewSvgError {
        ViewSvgError::Prepare(error)
    }
}

/// 렌더한 SVG 문서와 준비 정보(파일을 쓰지 않음).
#[derive(Debug, Clone)]
pub struct RenderedViewSvg {
    /// SVG 문서.
    pub document: SvgDocument,
    /// 빠진 node(확인함).
    pub skipped: Vec<SkippedNode>,
    /// 확인한 사전 진단.
    pub accepted: Vec<String>,
}

/// 저장 View를 SVG 문서로 씁니다. 출력 경로에는 쓰지 않습니다(경로는 확장자 검사에만 씁니다). 이미지 asset 해석
/// 위치는 사용자 설정과 프로젝트 신뢰로 정합니다(ADR-0160).
pub fn render_view_svg(
    snapshot: &ProjectSnapshot,
    request: &ViewExportRequest,
) -> Result<RenderedViewSvg, ViewSvgError> {
    render_view_svg_with(snapshot, request, &snapshot_parser_isolation(snapshot))
}

/// [`render_view_svg`]에 이미지 asset 해석 위치를 직접 넘긴 버전.
pub fn render_view_svg_with(
    snapshot: &ProjectSnapshot,
    request: &ViewExportRequest,
    parsers: &ParserIsolation,
) -> Result<RenderedViewSvg, ViewSvgError> {
    let prepared = prepare_view(snapshot, request, ExportFormat::Svg, parsers)?;
    let document = write_svg(
        &prepared.export,
        prepared.assets.as_ref(),
        &NoText,
        &SvgWriteOptions::default(),
    )
    .map_err(ViewSvgError::Write)?;
    Ok(RenderedViewSvg {
        document,
        skipped: prepared.skipped,
        accepted: prepared.accepted,
    })
}

/// 저장한 SVG.
#[derive(Debug, Clone)]
pub struct ViewSvgOutcome {
    /// 최종 경로.
    pub path: PathBuf,
    /// 파일 byte 수.
    pub bytes: u64,
    /// 쓴 node 그룹 수.
    pub groups: u64,
    /// vector로 남은 보이는 node 수.
    pub vector_nodes: u64,
    /// 빠진 node(확인함).
    pub skipped: Vec<SkippedNode>,
    /// 확인한 사전 진단.
    pub accepted: Vec<String>,
}

/// 저장 View를 SVG로 써 요청 경로에 atomic 저장합니다. 이미지 asset 해석 위치는 사용자 설정과 프로젝트 신뢰로
/// 정합니다(ADR-0160).
pub fn export_view_svg(
    snapshot: &ProjectSnapshot,
    request: &ViewExportRequest,
) -> Result<ViewSvgOutcome, ViewSvgError> {
    export_view_svg_with(snapshot, request, &snapshot_parser_isolation(snapshot))
}

/// [`export_view_svg`]에 이미지 asset 해석 위치를 직접 넘긴 버전.
pub fn export_view_svg_with(
    snapshot: &ProjectSnapshot,
    request: &ViewExportRequest,
    parsers: &ParserIsolation,
) -> Result<ViewSvgOutcome, ViewSvgError> {
    let rendered = render_view_svg_with(snapshot, request, parsers)?;
    write_file_atomic(&request.output, rendered.document.as_bytes()).map_err(|error| {
        ViewSvgError::Save {
            path: request.output.clone(),
            error,
        }
    })?;
    Ok(ViewSvgOutcome {
        path: request.output.clone(),
        bytes: rendered.document.as_bytes().len() as u64,
        groups: rendered.document.groups(),
        vector_nodes: rendered.document.report().vector_nodes,
        skipped: rendered.skipped,
        accepted: rendered.accepted,
    })
}

#[cfg(test)]
mod tests;
