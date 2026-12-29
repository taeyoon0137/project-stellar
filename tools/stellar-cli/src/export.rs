//! `export`: 내보내기 명령 체계 하나 (XXIV.1.4, XXII.5.3, ADR-0142 결정 2·3).
//!
//! ```text
//! stellar export png|svg <경로> <문서 id> <View id> --output <파일> [옵션]        (= stellar render, 형식 고정)
//! stellar export web <경로> <문서 id> <View id> [--frame <id>] [--variant <id>] [--out-dir <디렉터리>]
//! stellar export styles <경로> <문서 id> <View id> [--frame <id>] [--variant <id>] [--target web|react-native] [--out-dir <디렉터리>]
//! stellar export swiftui|appkit|compose <경로> <문서 id> <View id> [--frame <id>] [--variant <id>] [--platform ios|macos] [--out-dir <디렉터리>]
//! ```
//!
//! - 하위 명령마다 ops 함수는 하나입니다. `export web`은 `export-web`, `export styles`는 `export-styles`와 같은 함수이고
//!   두 옛 이름은 그대로 동작합니다(같은 실행 경로).
//! - `--out-dir`이 없으면 생성 결과를 JSON에 담고 파일을 쓰지 않습니다. 있으면 같은 생성 결과를 생성 파일 집합
//!   (`stellar_ops::export_files`)으로 만들어 그 디렉터리에 씁니다. 파일마다 첫 줄(HTML은 doctype 다음)에 "직접 고친 내용은
//!   다음 생성 때 사라지고 Stellar로 가져오지 않습니다" 머리 경고가 붙습니다. 디렉터리에 생성 manifest 밖 사용자 파일이
//!   있으면 아무것도 쓰지 않습니다(XXII.5.2).
//! - 생성 코드를 Stellar 문서로 되돌리는 명령은 없습니다(아키텍처 §17.3, XXII.5.3).
//! - `export styles --target web`은 파일로 쓰지 않습니다. Web CSS는 `export web`의 `index.html`에 들어 있습니다.

use std::path::{Path, PathBuf};

use stellar_ops::core_types::ids::StableId;
use stellar_ops::export_files::{code_files, write_code_files, CodeFilesError, CodeTarget};
use stellar_ops::export_native::NativeTarget;
use stellar_ops::export_web_write::WriteError;
use stellar_ops::snapshot::open_snapshot;
use stellar_ops::web_frame::HtmlDiagnostic;

use crate::exit::ExitStatus;
use crate::json::JsonValue;
use crate::output::{CliError, Diagnostic, Severity, Success};
use crate::render::ImageFormat;
use crate::views;
use crate::web_frame::html_error;

/// `export` 하위 명령: (이름, 한 줄 설명). 도움말과 dispatch가 같은 목록을 씁니다.
pub const SUBCOMMANDS: &[(&str, &str)] = &[
    ("png", "저장 View를 PNG 파일로 렌더(= render --format png)"),
    ("svg", "저장 View를 SVG 파일로 렌더(= render --format svg)"),
    ("web", "고정 Free Frame HTML+CSS(= export-web)"),
    ("styles", "대상별 layout 스타일(= export-styles)"),
    ("swiftui", "SwiftUI 소스(--platform ios|macos)"),
    ("appkit", "AppKit 소스"),
    ("compose", "Jetpack Compose 소스"),
];

/// 하위 명령 공용 인자: `<경로> <문서 id> <View id>`와 허용한 옵션.
#[derive(Debug, Default)]
pub(crate) struct ViewArgs {
    /// 프로젝트 경로.
    pub path: String,
    /// 문서.
    pub document: Option<StableId>,
    /// View.
    pub view: Option<StableId>,
    /// `--frame` and `--variant` for a single View projection.
    pub frame: stellar_ops::web_frame::FrameSelection,
    /// `--platform`(macos면 true).
    pub platform: Option<bool>,
    /// `--target`.
    pub target: Option<String>,
    /// `--out-dir`.
    pub out_dir: Option<String>,
}

impl ViewArgs {
    /// 문서 id.
    pub fn document(&self) -> StableId {
        self.document.expect("parse가 채움")
    }

    /// View id.
    pub fn view(&self) -> StableId {
        self.view.expect("parse가 채움")
    }
}

/// 옵션 허용 목록.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Allowed {
    pub platform: bool,
    pub target: bool,
    pub out_dir: bool,
}

fn parse_id(value: &str, what: &str) -> Result<StableId, CliError> {
    value
        .parse()
        .map_err(|_| CliError::usage(format!("{what}는 UUID 형식이어야 합니다: {value}")))
}

/// `<경로> <문서 id> <View id> [옵션]`을 해석합니다. 옵션은 한 번씩만 받습니다.
pub(crate) fn parse_view_args(
    args: &[String],
    allowed: Allowed,
    usage: &str,
) -> Result<ViewArgs, CliError> {
    let mut parsed = ViewArgs::default();
    let mut positional = Vec::new();
    let mut frame = None;
    let mut variant = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let mut value = || iter.next().cloned().ok_or_else(|| CliError::usage(usage));
        match arg.as_str() {
            "--frame" if frame.is_none() => frame = Some(value()?),
            "--variant" if variant.is_none() => variant = Some(value()?),
            "--platform" if allowed.platform && parsed.platform.is_none() => {
                parsed.platform = Some(match value()?.as_str() {
                    "ios" => false,
                    "macos" => true,
                    other => {
                        return Err(CliError::usage(format!(
                            "알 수 없는 플랫폼: {other}(ios 또는 macos)"
                        )))
                    }
                })
            }
            "--target" if allowed.target && parsed.target.is_none() => {
                parsed.target = Some(value()?)
            }
            "--out-dir" if allowed.out_dir && parsed.out_dir.is_none() => {
                parsed.out_dir = Some(value()?)
            }
            option if option.starts_with('-') => {
                return Err(CliError::usage(format!("알 수 없는 옵션: {option}")))
            }
            _ => positional.push(arg),
        }
    }
    let [path, document, view] = positional[..] else {
        return Err(CliError::usage(usage));
    };
    parsed.path = path.clone();
    parsed.document = Some(parse_id(document, "문서 id")?);
    parsed.view = Some(parse_id(view, "View id")?);
    parsed.frame = stellar_ops::web_frame::FrameSelection {
        frame: frame.map(|f| parse_id(&f, "Frame id")).transpose()?,
        variant: variant.map(|v| parse_id(&v, "Variant id")).transpose()?,
    };
    Ok(parsed)
}

/// 하위 명령 이름과 `--platform`으로 native 대상을 정합니다.
pub(crate) fn native_target(kind: &str, platform: Option<bool>) -> Result<NativeTarget, CliError> {
    match (kind, platform) {
        ("swiftui", Some(true)) => Ok(NativeTarget::SwiftUiMacOs),
        ("swiftui", _) => Ok(NativeTarget::SwiftUiIos),
        ("appkit", None | Some(true)) => Ok(NativeTarget::AppKit),
        ("compose", None) => Ok(NativeTarget::Compose),
        ("appkit" | "compose", Some(_)) => Err(CliError::usage(
            "--platform은 swiftui에만 씁니다(appkit은 macOS, compose는 Android)",
        )),
        (other, _) => Err(CliError::usage(format!(
            "알 수 없는 대상: {other}(swiftui, appkit, compose)"
        ))),
    }
}

fn usage_text() -> String {
    let names: Vec<&str> = SUBCOMMANDS.iter().map(|(name, _)| *name).collect();
    format!(
        "export에는 <{}> <프로젝트 경로> <문서 id> <View id> [옵션]이 필요합니다",
        names.join("|")
    )
}

/// `export <하위 명령> …`.
pub fn run(args: &[String]) -> Result<Success, CliError> {
    let Some((kind, rest)) = args.split_first() else {
        return Err(CliError::usage(usage_text()));
    };
    let out_dir = rest.iter().any(|arg| arg == "--out-dir");
    match kind.as_str() {
        "png" => crate::render::run_format(ImageFormat::Png, rest),
        "svg" => crate::render::run_format(ImageFormat::Svg, rest),
        "web" if out_dir => write_files(kind, rest),
        "web" => crate::web_frame::run(rest),
        "styles" if out_dir => write_files(kind, rest),
        "styles" => crate::export_styles::run(rest),
        "swiftui" | "appkit" | "compose" if out_dir => write_files(kind, rest),
        "swiftui" | "appkit" | "compose" => crate::export_native::run(kind, rest),
        other => Err(CliError::usage(format!(
            "알 수 없는 export 대상: {other}\n{}",
            usage_text()
        ))),
    }
}

/// 옛 최상위 이름(`export-web`·`export-styles`): `export <kind> …`와 같은 실행 경로입니다.
pub fn run_alias(kind: &str, args: &[String]) -> Result<Success, CliError> {
    let mut full = Vec::with_capacity(args.len() + 1);
    full.push(kind.to_string());
    full.extend_from_slice(args);
    run(&full)
}

fn diagnostic(d: &HtmlDiagnostic) -> Diagnostic {
    Diagnostic {
        severity: if d.error {
            Severity::Error
        } else {
            Severity::Warning
        },
        code: d.code,
        message: d.message.clone(),
    }
}

fn absolute(path: &str) -> Result<PathBuf, CliError> {
    let path = Path::new(path);
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }
    let cwd = std::env::current_dir().map_err(|e| {
        CliError::new(
            ExitStatus::IoErr,
            "io",
            format!("현재 디렉터리를 읽지 못했습니다: {e}"),
        )
    })?;
    Ok(cwd.join(path))
}

fn out_dir_error(message: &str, path: &Path) -> CliError {
    CliError::new(ExitStatus::Failure, "export-out-dir", message)
        .with_context(path.display().to_string())
}

fn write_error(error: WriteError) -> CliError {
    let message = error.to_string();
    match error {
        WriteError::UserFiles(files) => {
            // stdout JSON carries no paths, so user files and output paths go to stderr.
            CliError::new(
                ExitStatus::Failure,
                "export-user-files",
                format!(
                    "생성 manifest 밖 파일 {}개가 있어 덮어쓰지 않습니다",
                    files.len()
                ),
            )
            .with_context(files.join(", "))
        }
        WriteError::NotADirectory(path) => out_dir_error("출력 경로가 디렉터리가 아닙니다", &path),
        WriteError::Symlink(path) => out_dir_error("symlink는 쓰지 않습니다", &path),
        WriteError::InvalidManifest(path) => out_dir_error("생성 manifest가 잘못되었습니다", &path),
        WriteError::MarkerMissing(_) | WriteError::MarkerMismatch(_) => {
            CliError::new(ExitStatus::Failure, "export-marker", message)
        }
        WriteError::Io(_) => CliError::new(ExitStatus::CantCreate, "export-write-failed", message),
        WriteError::RestoreFailed { .. } => CliError::new(
            ExitStatus::CantCreate,
            "export-write-failed",
            "출력 폴더를 교체하지 못했고 원래 폴더도 되돌리지 못했습니다",
        )
        .with_context(message),
    }
}

/// `--out-dir` 모드: 생성 파일 집합을 만들어 출력 디렉터리에 씁니다(모듈 문서).
fn write_files(kind: &str, args: &[String]) -> Result<Success, CliError> {
    let usage = format!(
        "export {kind} --out-dir에는 <프로젝트 경로> <문서 id> <View id> [--frame <Frame id>] [--variant <Variant id>]{} --out-dir <디렉터리>가 필요합니다",
        match kind {
            "styles" => " --target react-native",
            "swiftui" => " [--platform ios|macos]",
            _ => "",
        }
    );
    let parsed = parse_view_args(
        args,
        Allowed {
            platform: matches!(kind, "swiftui" | "appkit" | "compose"),
            target: kind == "styles",
            out_dir: true,
        },
        &usage,
    )?;
    let target = match kind {
        "web" => CodeTarget::Web,
        "styles" => match parsed.target.as_deref() {
            Some("react-native") => CodeTarget::ReactNative,
            Some("web") | None => {
                return Err(CliError::usage(
                    "export styles --out-dir는 --target react-native만 씁니다(Web CSS는 export web의 index.html에 있음)",
                ))
            }
            Some(other) => {
                return Err(CliError::usage(format!(
                    "알 수 없는 대상: {other}(web 또는 react-native)"
                )))
            }
        },
        native => CodeTarget::Native(native_target(native, parsed.platform)?),
    };
    let out_dir = absolute(parsed.out_dir.as_deref().expect("out_dir 모드"))?;
    let path = parsed.path.as_str();
    let (document, view) = (parsed.document(), parsed.view());
    let snapshot =
        open_snapshot(Path::new(path)).map_err(|e| views::open_error(&e).with_context(path))?;
    let files = code_files(&snapshot, document, view, parsed.frame, target).map_err(|e| {
        match e {
            CodeFilesError::Input(e) => html_error(e, document, view),
            CodeFilesError::Output(_) => {
                CliError::new(ExitStatus::Software, "export-files", e.to_string())
            }
        }
        .with_context(path)
    })?;
    let mut diagnostics: Vec<Diagnostic> = files.diagnostics.iter().map(diagnostic).collect();
    // 문서를 읽다 cache 손상을 원본으로 대신 읽었으면 그 경고도 알립니다(ADR-0152 결정 1).
    diagnostics.extend(views::issue_diagnostics(&snapshot.issues()));
    let mut fields = vec![
        ("revision", views::revision(files.revision)),
        ("document", views::id(document)),
        ("view", views::id(view)),
        ("root_frame", views::id(files.root_frame)),
        ("variant", views::opt_id(parsed.frame.variant)),
        ("target", JsonValue::string(target.name())),
        (
            "out_dir",
            JsonValue::string(out_dir.to_string_lossy().into_owned()),
        ),
        (
            "notice",
            JsonValue::string(stellar_ops::export_files::GENERATED_NOTICE),
        ),
    ];
    if !files.exported() {
        let mut error = CliError::new(
            ExitStatus::Failure,
            "export-files-failed",
            "지정 View를 생성 파일로 내보내지 못했습니다(파일을 쓰지 않음)",
        )
        .with_result(JsonValue::object(fields))
        .with_context(path);
        error.diagnostics = diagnostics;
        return Err(error);
    }
    let report = write_code_files(&out_dir, &files.files).map_err(|e| {
        let error = write_error(e);
        match error.context {
            Some(_) => error,
            None => error.with_context(path),
        }
    })?;
    let list =
        |items: &[String]| JsonValue::Array(items.iter().cloned().map(JsonValue::string).collect());
    fields.push(("written", list(&report.written)));
    fields.push(("removed", list(&report.removed)));
    Ok(Success {
        result: JsonValue::object(fields),
        diagnostics,
    })
}
