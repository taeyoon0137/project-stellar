//! `render`·`export png`의 PNG 실행: 저장 View를 PNG 파일로 저장합니다(XX.2.3, ADR-0116 결정 5, ADR-0142 결정 2).
//!
//! 인자 해석은 [`crate::render`]가 맡습니다. 저장 generation의 문서 View를 앱과 같은 scene 변환으로 그리고
//! (`stellar_ops::export_png::view`), CPU target으로 렌더해 temp + atomic rename으로 저장합니다. 결과 JSON은 경로·크기·
//! profile·gamut 요약·빠진 node·확인한 진단입니다.
//!
//! - 준비 단계 실패(빠진 node·확인할 진단·없는 View 등)는 [`crate::render::prepare_error`]가 SVG와 같은 분류로 보고합니다.
//! - CPU target이 아직 그리지 않는 효과(drop shadow, layer blur, Normal이 아닌 blend)는 렌더 실패(`png-unsupported`, 종료
//!   1)이고 파일을 쓰지 않습니다. 출력 파일을 쓰지 못한 경우만 `png-write-failed`(종료 73)입니다.

use std::path::Path;

use stellar_ops::core_types::ids::StableId;
use stellar_ops::export_png::view::{export_view_png, SaveFailure, ViewPngError, ViewPngRequest};
use stellar_ops::export_png::PngSaveError;
use stellar_ops::snapshot::open_snapshot;

use crate::exit::ExitStatus;
use crate::json::JsonValue;
use crate::output::{CliError, Success};
use crate::render::{prepare_error, skipped_json, strings, ImageFormat, RenderArgs};
use crate::views;

fn ids(items: &[StableId]) -> JsonValue {
    JsonValue::Array(items.iter().copied().map(views::id).collect())
}

fn error(error: ViewPngError, path: &str) -> CliError {
    // stdout JSON carries no paths, so the output path goes to stderr.
    if let ViewPngError::Save(PngSaveError::Write {
        path: target,
        error,
    }) = &error
    {
        return CliError::new(
            ExitStatus::CantCreate,
            SaveFailure::Write.code(),
            format!("PNG를 저장하지 못했습니다: {error}"),
        )
        .with_context(target.display().to_string());
    }
    // 출력 파일을 쓰지 못한 경우만 `EX_CANTCREAT`입니다. target이 그리지 못하는 효과·크기 초과는 도메인 실패입니다.
    let failure = error.save_failure();
    let message = error.to_string();
    match error.into_prepare() {
        Ok(prepare) => prepare_error(prepare, ImageFormat::Png, path),
        Err(_) => {
            let failure = failure.unwrap_or(SaveFailure::Render);
            let status = match failure {
                SaveFailure::Write => ExitStatus::CantCreate,
                SaveFailure::Render => ExitStatus::Software,
                SaveFailure::Unsupported | SaveFailure::TooLarge | SaveFailure::Cancelled => {
                    ExitStatus::Failure
                }
            };
            CliError::new(status, failure.code(), message).with_context(path)
        }
    }
}

/// 해석한 인자로 PNG를 렌더해 저장합니다.
pub(crate) fn execute(args: &RenderArgs) -> Result<Success, CliError> {
    let path = args.path.as_str();
    let request = ViewPngRequest {
        document: args.request.document,
        view: args.request.view,
        variant: args.request.variant,
        scale: args.request.scale,
        profile: args.profile.clone(),
        background: args.request.background.clone(),
        output: args.request.output.clone(),
        accept_issues: args.request.accept_issues,
        omit_skipped: args.request.omit_skipped,
    };
    let snapshot =
        open_snapshot(Path::new(path)).map_err(|e| views::open_error(&e).with_context(path))?;
    let outcome = export_view_png(&snapshot, &request).map_err(|e| error(e, path))?;
    let saved = &outcome.saved;
    let result = JsonValue::object(vec![
        ("revision", views::revision(snapshot.revision())),
        ("document", views::id(request.document)),
        ("view", views::id(request.view)),
        (
            "path",
            JsonValue::string(saved.path.to_string_lossy().into_owned()),
        ),
        ("bytes", JsonValue::int(saved.bytes as i64)),
        ("width", JsonValue::int(i64::from(saved.width))),
        ("height", JsonValue::int(i64::from(saved.height))),
        ("profile", JsonValue::string(saved.profile.name())),
        (
            "gamut",
            JsonValue::object(vec![
                (
                    "clipped_colors",
                    JsonValue::int(saved.gamut.clipped_colors as i64),
                ),
                ("clipped_nodes", ids(&saved.gamut.clipped_nodes)),
                (
                    "extended_colors",
                    JsonValue::int(saved.gamut.extended_colors as i64),
                ),
                ("extended_nodes", ids(&saved.gamut.extended_nodes)),
            ]),
        ),
        ("skipped", skipped_json(&outcome.skipped)),
        ("accepted_issues", strings(&outcome.accepted)),
    ]);
    // 문서를 읽은 뒤에 모은 snapshot 진단입니다(cache 손상을 원본으로 대신 읽었으면 그 경고, ADR-0167 결정 6).
    Ok(Success {
        result,
        diagnostics: views::issue_diagnostics(&snapshot.issues()),
    })
}
