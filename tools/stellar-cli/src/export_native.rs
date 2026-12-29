//! `export swiftui|appkit|compose`: 저장 View(또는 그 안 Frame 하나)를 SwiftUI·AppKit·Compose 소스로 JSON 결과에
//! 담습니다(XXII.3·XXII.4, ADR-0107 결정 8).
//!
//! 구조·배치·layout 값은 `export-web`과 같은 투영을 쓰고(`stellar_ops::export_native::export_native`), 생성은
//! `stellar-codegen` adapter가 맡습니다. 파일을 쓰지 않습니다. `--out-dir`로 파일을 쓰는 경로는 [`crate::export`]입니다.

use std::path::Path;

use stellar_ops::export_native::export_native;
use stellar_ops::snapshot::open_snapshot;
use stellar_ops::web_frame::HtmlDiagnostic;

use crate::exit::ExitStatus;
use crate::export::{native_target, parse_view_args, Allowed};
use crate::json::JsonValue;
use crate::output::{CliError, Diagnostic, Severity, Success};
use crate::views;
use crate::web_frame::html_error;

const USAGE: &str = "export에는 <swiftui|appkit|compose> <프로젝트 경로> <문서 id> <View id> [--frame <Frame id>] [--variant <Variant id>] [--platform ios|macos]가 필요합니다";

fn diagnostic(d: HtmlDiagnostic) -> Diagnostic {
    Diagnostic {
        severity: if d.error {
            Severity::Error
        } else {
            Severity::Warning
        },
        code: d.code,
        message: d.message,
    }
}

/// `export <swiftui|appkit|compose> <프로젝트 경로> <문서 id> <View id> [--frame <Frame id>] [--variant <Variant id>] [--platform ios|macos]`.
pub fn run(kind: &str, args: &[String]) -> Result<Success, CliError> {
    let parsed = parse_view_args(
        args,
        Allowed {
            platform: true,
            ..Allowed::default()
        },
        USAGE,
    )?;
    let target = native_target(kind, parsed.platform)?;
    let path = parsed.path.as_str();
    let (document, view, frame) = (parsed.document(), parsed.view(), parsed.frame);
    let snapshot =
        open_snapshot(Path::new(path)).map_err(|e| views::open_error(&e).with_context(path))?;
    let export = export_native(&snapshot, document, view, frame, target)
        .map_err(|e| html_error(e, document, view).with_context(path))?;
    let exported = export.source.is_some();
    let result = JsonValue::object(vec![
        ("revision", views::revision(export.revision)),
        ("document", views::id(export.document)),
        ("view", views::id(export.view)),
        ("root_frame", views::id(export.root_frame)),
        ("variant", views::opt_id(frame.variant)),
        ("target", JsonValue::string(target.name())),
        ("profile", JsonValue::string(export.profile.clone())),
        (
            "source",
            export
                .source
                .clone()
                .map_or(JsonValue::Null, JsonValue::string),
        ),
    ]);
    let mut diagnostics: Vec<_> = export.diagnostics.into_iter().map(diagnostic).collect();
    // 문서를 읽다 cache 손상을 원본으로 대신 읽었으면 그 경고도 알립니다(ADR-0152 결정 1).
    diagnostics.extend(views::issue_diagnostics(&snapshot.issues()));
    if exported {
        Ok(Success {
            result,
            diagnostics,
        })
    } else {
        let mut error = CliError::new(
            ExitStatus::Failure,
            "export-native-failed",
            "지정 View를 대상 소스로 내보내지 못했습니다",
        )
        .with_result(result)
        .with_context(path);
        error.diagnostics = diagnostics;
        Err(error)
    }
}
