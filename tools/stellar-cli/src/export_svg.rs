//! `render`·`export svg`의 SVG 실행: 저장 View를 SVG 파일로 저장합니다(XXIV.1.4, ADR-0142 결정 1·2).
//!
//! 인자 해석은 [`crate::render`]가 맡습니다. 준비는 PNG와 같은 `stellar_ops::export_view`, 쓰기는
//! `stellar_ops::export_svg::export_view_svg`(SVG writer, atomic 저장)입니다. 결과 JSON은 경로·크기·node 그룹 수·vector
//! node 수·빠진 node·확인한 진단입니다.
//!
//! - 준비 단계 실패는 [`crate::render::prepare_error`]가 PNG와 같은 분류(code 접두어 `svg-`)로 보고합니다. 래스터 경계가
//!   필요한 기능(shadow·blur·Normal이 아닌 blend)은 `svg-rejected`(종료 1)입니다. headless 도구에는 rasterizer가 없습니다.
//! - SVG writer가 기록하지 못한 값·출력 상한은 `svg-write-failed`(종료 1), 출력 파일을 쓰지 못한 경우는
//!   `svg-save-failed`(종료 73)입니다. 어느 실패든 최종 경로는 이전 상태입니다.

use std::path::Path;

use stellar_ops::export_svg::{export_view_svg, ViewSvgError};
use stellar_ops::snapshot::open_snapshot;

use crate::exit::ExitStatus;
use crate::json::JsonValue;
use crate::output::{CliError, Success};
use crate::render::{prepare_error, skipped_json, strings, ImageFormat, RenderArgs};
use crate::views;

fn error(error: ViewSvgError, path: &str) -> CliError {
    let message = error.to_string();
    match error {
        ViewSvgError::Prepare(prepare) => prepare_error(prepare, ImageFormat::Svg, path),
        ViewSvgError::Write(_) => {
            CliError::new(ExitStatus::Failure, "svg-write-failed", message).with_context(path)
        }
        // stdout JSON carries no paths, so the output path goes to stderr.
        ViewSvgError::Save {
            path: target,
            error,
        } => CliError::new(
            ExitStatus::CantCreate,
            "svg-save-failed",
            format!("SVG를 저장하지 못했습니다: {error}"),
        )
        .with_context(target.display().to_string()),
    }
}

/// 해석한 인자로 SVG를 써 저장합니다.
pub(crate) fn execute(args: &RenderArgs) -> Result<Success, CliError> {
    let path = args.path.as_str();
    let snapshot =
        open_snapshot(Path::new(path)).map_err(|e| views::open_error(&e).with_context(path))?;
    let outcome = export_view_svg(&snapshot, &args.request).map_err(|e| error(e, path))?;
    let result = JsonValue::object(vec![
        ("revision", views::revision(snapshot.revision())),
        ("document", views::id(args.request.document)),
        ("view", views::id(args.request.view)),
        (
            "path",
            JsonValue::string(outcome.path.to_string_lossy().into_owned()),
        ),
        ("bytes", JsonValue::int(outcome.bytes as i64)),
        ("groups", JsonValue::int(outcome.groups as i64)),
        ("vector_nodes", JsonValue::int(outcome.vector_nodes as i64)),
        ("skipped", skipped_json(&outcome.skipped)),
        ("accepted_issues", strings(&outcome.accepted)),
    ]);
    // 문서를 읽은 뒤에 모은 snapshot 진단입니다(cache 손상을 원본으로 대신 읽었으면 그 경고, ADR-0167 결정 6).
    Ok(Success {
        result,
        diagnostics: views::issue_diagnostics(&snapshot.issues()),
    })
}
