//! `export-web`: 저장된 View 하나(또는 그 안의 Frame 하나)의 고정 Free Frame HTML+CSS 문서를 JSON 결과에 담습니다.
//! 앱과 같은 투영 함수(`stellar_ops::web_frame::export_web_frame_node`)를 씁니다.

use std::path::Path;

use stellar_ops::core_types::ids::StableId;
use stellar_ops::snapshot::open_snapshot;
use stellar_ops::web_frame::{export_web_frame_node, HtmlError};

use crate::exit::ExitStatus;
use crate::json::JsonValue;
use crate::output::{CliError, Diagnostic, Severity, Success};
use crate::views;

/// 내보내기 입력 오류 → CLI 오류(`export-web`·`export-styles` 공용).
pub(crate) fn html_error(e: HtmlError, document: StableId, view: StableId) -> CliError {
    match e {
        HtmlError::Unsaved => CliError::new(
            ExitStatus::NoInput,
            "unsaved-project",
            "저장된 generation이 없습니다",
        ),
        HtmlError::UnsupportedSchema(version) => CliError::new(
            ExitStatus::DataErr,
            "unsupported-schema",
            format!("generation schema {version}은 지원하지 않습니다"),
        ),
        HtmlError::Document(e) => views::document_error(&e),
        HtmlError::UnknownView(id) => CliError::new(
            ExitStatus::NoInput,
            "unknown-view",
            format!("문서 {document}에 View {id}가 없습니다"),
        ),
        HtmlError::UnknownFrame(id) => CliError::new(
            ExitStatus::NoInput,
            "unknown-frame",
            format!("View {view}에 Frame {id}가 없습니다"),
        ),
    }
}

/// `export-web <프로젝트 경로> <문서 id> <View id> [--frame <Frame id>]`.
pub fn run(args: &[String]) -> Result<Success, CliError> {
    let (positional, frame) = match args {
        [path, document, view, flag, frame] if flag == "--frame" => {
            ([path, document, view], Some(frame))
        }
        [path, document, view] => ([path, document, view], None),
        _ => {
            if let Some(option) = args
                .iter()
                .find(|s| s.starts_with('-') && s.as_str() != "--frame")
            {
                return Err(CliError::usage(format!("알 수 없는 옵션: {option}")));
            }
            return Err(CliError::usage(
                "export-web에는 <프로젝트 경로> <문서 id> <View id> [--frame <Frame id>]가 필요합니다",
            ));
        }
    };
    let [path, document, view] = positional;
    if let Some(option) = positional.iter().find(|s| s.starts_with('-')) {
        return Err(CliError::usage(format!("알 수 없는 옵션: {option}")));
    }
    let parse_id = |value: &str, kind: &str| -> Result<StableId, CliError> {
        value
            .parse()
            .map_err(|_| CliError::usage(format!("{kind}는 UUID 형식이어야 합니다: {value}")))
    };
    let document = parse_id(document, "문서 id")?;
    let view = parse_id(view, "View id")?;
    let frame = frame.map(|frame| parse_id(frame, "Frame id")).transpose()?;
    let snapshot =
        open_snapshot(Path::new(path)).map_err(|e| views::open_error(&e).with_context(path))?;
    let report = export_web_frame_node(&snapshot, document, view, frame)
        .map_err(|e| html_error(e, document, view).with_context(path))?;
    let mut fields = vec![
        ("revision", views::revision(report.revision)),
        ("document", views::id(report.document)),
        ("view", views::id(report.view)),
        ("root_frame", views::id(report.root_frame)),
        ("format", JsonValue::string(report.format)),
        (
            "html",
            report
                .html
                .as_ref()
                .map_or(JsonValue::Null, JsonValue::string),
        ),
    ];
    if let Some(hash) = report.component_source_hash {
        fields.push(("component_source_hash", JsonValue::string(hash.to_string())));
    }
    let result = JsonValue::object(fields);
    let mut diagnostics: Vec<_> = report
        .diagnostics
        .into_iter()
        .map(|d| Diagnostic {
            severity: if d.error {
                Severity::Error
            } else {
                Severity::Warning
            },
            code: d.code,
            message: d.message,
        })
        .collect();
    // 문서를 읽다 cache 손상을 원본으로 대신 읽었으면 그 경고도 알립니다(ADR-0152 결정 1).
    diagnostics.extend(views::issue_diagnostics(&snapshot.issues()));
    if report.html.is_some() {
        Ok(Success {
            result,
            diagnostics,
        })
    } else {
        let mut error = CliError::new(
            ExitStatus::Failure,
            "web-export-failed",
            "지정 View를 고정 Free Frame HTML+CSS로 내보내지 못했습니다",
        )
        .with_result(result)
        .with_context(path);
        error.diagnostics = diagnostics;
        Err(error)
    }
}
