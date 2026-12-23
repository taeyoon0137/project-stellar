//! `render`: 저장 View를 PNG·SVG 파일로 렌더합니다(XXIV.1.4, ADR-0142 결정 2).
//!
//! `stellar render <경로> <문서 id> <View id> --output <파일> [--format png|svg] [옵션]`. 형식은 `--format`이 없으면 출력
//! 파일 확장자(`.png`·`.svg`)로 정합니다. `stellar export png|svg`는 형식을 고정한 같은 명령입니다(같은 인자 해석·같은
//! ops 함수). 준비(scene 변환·사전 진단)는 두 형식 모두 `stellar_ops::export_view`이고, 렌더·저장은
//! `stellar_ops::export_png::view`(CPU target)와 `stellar_ops::export_svg`(SVG writer)입니다.
//!
//! - 빠진 node(headless Text 등)가 있으면 실패하고 파일을 쓰지 않습니다. `--omit-skipped`로 빼고 그리는 것을 확인합니다.
//! - 확인이 필요한 사전 진단(없는 이미지, 검사하지 못한 target profile)은 `--accept-issues`로 확인합니다.
//! - `--profile`(srgb·display-p3)은 PNG 출력 색 profile입니다. SVG는 받지 않습니다(사용법 오류).
//! - `--variant <id>`는 저장된 View Variant 하나를 적용한 화면을 냅니다(ADR-0220).
//! - 프로젝트 파일은 바꾸지 않습니다.

use std::path::{Path, PathBuf};

use stellar_ops::core_types::ids::StableId;
use stellar_ops::export_view::{SkippedNode, ViewExportError, ViewExportRequest};

use crate::exit::ExitStatus;
use crate::json::JsonValue;
use crate::output::{CliError, Success};
use crate::views;

const USAGE: &str = "render에는 <프로젝트 경로> <문서 id> <View id> --output <파일> [--format png|svg] [--scale <배율>] [--profile srgb|display-p3] [--background <CSS 색>] [--variant <Variant id>] [--accept-issues] [--omit-skipped]가 필요합니다";

/// 이미지 형식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    /// PNG(CPU target 렌더).
    Png,
    /// SVG(vector writer).
    Svg,
}

impl ImageFormat {
    /// 형식 이름.
    pub fn name(self) -> &'static str {
        match self {
            ImageFormat::Png => "png",
            ImageFormat::Svg => "svg",
        }
    }

    fn from_name(name: &str) -> Option<ImageFormat> {
        match name {
            "png" => Some(ImageFormat::Png),
            "svg" => Some(ImageFormat::Svg),
            _ => None,
        }
    }

    fn of_path(path: &str) -> Option<ImageFormat> {
        let extension = Path::new(path).extension()?.to_str()?;
        ImageFormat::from_name(&extension.to_ascii_lowercase())
    }

    /// 준비 단계 실패의 오류 code(형식별 접두어).
    fn codes(self) -> PrepareCodes {
        match self {
            ImageFormat::Png => PrepareCodes {
                scene: "png-scene",
                skipped: "png-skipped-nodes",
                unsupported_image: "png-unsupported-image",
                capture: "png-capture",
                confirmation: "png-confirmation-required",
                rejected: "png-rejected",
            },
            ImageFormat::Svg => PrepareCodes {
                scene: "svg-scene",
                skipped: "svg-skipped-nodes",
                unsupported_image: "svg-unsupported-image",
                capture: "svg-capture",
                confirmation: "svg-confirmation-required",
                rejected: "svg-rejected",
            },
        }
    }
}

/// 형식별 준비 실패 code.
struct PrepareCodes {
    scene: &'static str,
    skipped: &'static str,
    unsupported_image: &'static str,
    capture: &'static str,
    confirmation: &'static str,
    rejected: &'static str,
}

/// 해석한 렌더 인자.
#[derive(Debug, Clone)]
pub(crate) struct RenderArgs {
    /// 프로젝트 경로(인자 그대로, 오류 문맥).
    pub path: String,
    /// 형식과 무관한 요청.
    pub request: ViewExportRequest,
    /// PNG 출력 profile 이름.
    pub profile: String,
}

pub(crate) fn skipped_json(nodes: &[SkippedNode]) -> JsonValue {
    JsonValue::Array(
        nodes
            .iter()
            .map(|node| {
                JsonValue::object(vec![
                    ("node", views::id(node.node)),
                    ("reason", JsonValue::string(node.reason.code())),
                ])
            })
            .collect(),
    )
}

pub(crate) fn strings(items: &[String]) -> JsonValue {
    JsonValue::Array(items.iter().cloned().map(JsonValue::string).collect())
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

/// 준비 단계 실패 → CLI 오류(PNG·SVG 공용 분류, code만 형식별).
pub(crate) fn prepare_error(error: ViewExportError, format: ImageFormat, path: &str) -> CliError {
    let codes = format.codes();
    let message = error.to_string();
    let failed = match error {
        ViewExportError::Unsaved => CliError::new(ExitStatus::NoInput, "unsaved", message),
        ViewExportError::Document(_) => CliError::new(ExitStatus::DataErr, "document", message),
        ViewExportError::UnknownView(_) => {
            CliError::new(ExitStatus::NoInput, "unknown-view", message)
        }
        ViewExportError::InvalidRequest(_) => CliError::usage(message),
        ViewExportError::Scene(_) => CliError::new(ExitStatus::DataErr, codes.scene, message),
        ViewExportError::SkippedNodes(nodes) => {
            CliError::new(ExitStatus::Failure, codes.skipped, message)
                .with_result(JsonValue::object(vec![("skipped", skipped_json(&nodes))]))
        }
        ViewExportError::UnsupportedImage { .. } => {
            CliError::new(ExitStatus::Failure, codes.unsupported_image, message)
        }
        ViewExportError::Capture(_) => CliError::new(ExitStatus::Failure, codes.capture, message),
        ViewExportError::ConfirmationRequired(issues) => {
            CliError::new(ExitStatus::Failure, codes.confirmation, message)
                .with_result(JsonValue::object(vec![("issues", strings(&issues))]))
        }
        ViewExportError::Rejected(_) => CliError::new(ExitStatus::Failure, codes.rejected, message),
    };
    failed.with_context(path)
}

/// 인자를 해석합니다. `fixed`가 있으면(`export png|svg`) `--format`을 받지 않습니다.
fn parse(
    args: &[String],
    fixed: Option<ImageFormat>,
) -> Result<(ImageFormat, RenderArgs), CliError> {
    let usage = || {
        match fixed {
        None => CliError::usage(USAGE),
        Some(format) => CliError::usage(format!(
            "export {}에는 <프로젝트 경로> <문서 id> <View id> --output <파일> [--scale <배율>]{} [--background <CSS 색>] [--variant <Variant id>] [--accept-issues] [--omit-skipped]가 필요합니다",
            format.name(),
            if format == ImageFormat::Png {
                " [--profile srgb|display-p3]"
            } else {
                ""
            }
        )),
    }
    };
    let mut positional = Vec::new();
    let mut output = None;
    let mut format = None;
    let mut scale = None;
    let mut profile = None;
    let mut background = None;
    let mut variant = None;
    let mut accept_issues = false;
    let mut omit_skipped = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let mut value = |slot: &mut Option<String>| -> Result<(), CliError> {
            if slot.is_some() {
                return Err(CliError::usage(format!("{arg}는 한 번만 씁니다")));
            }
            *slot = Some(iter.next().ok_or_else(usage)?.clone());
            Ok(())
        };
        match arg.as_str() {
            "--output" => value(&mut output)?,
            "--format" if fixed.is_none() => value(&mut format)?,
            "--scale" => value(&mut scale)?,
            "--profile" => value(&mut profile)?,
            "--background" => value(&mut background)?,
            "--variant" => value(&mut variant)?,
            "--accept-issues" if !accept_issues => accept_issues = true,
            "--omit-skipped" if !omit_skipped => omit_skipped = true,
            "--accept-issues" | "--omit-skipped" => {
                return Err(CliError::usage(format!("{arg}는 한 번만 씁니다")))
            }
            option if option.starts_with('-') => {
                return Err(CliError::usage(format!("알 수 없는 옵션: {option}")))
            }
            _ => positional.push(arg),
        }
    }
    let [path, document, view] = positional[..] else {
        return Err(usage());
    };
    let output = output.ok_or_else(usage)?;
    let format = match (fixed, format) {
        (Some(format), _) => format,
        (None, Some(name)) => ImageFormat::from_name(&name)
            .ok_or_else(|| CliError::usage(format!("알 수 없는 형식: {name}(png 또는 svg)")))?,
        (None, None) => ImageFormat::of_path(&output).ok_or_else(|| {
            CliError::usage("출력 파일 확장자(.png·.svg)나 --format으로 형식을 정해야 합니다")
        })?,
    };
    if format == ImageFormat::Svg && profile.is_some() {
        return Err(CliError::usage(
            "--profile은 PNG 출력 색 profile입니다(SVG는 받지 않음)",
        ));
    }
    let parse_id = |value: &str, what: &str| -> Result<StableId, CliError> {
        value
            .parse()
            .map_err(|_| CliError::usage(format!("{what}는 UUID 형식이어야 합니다: {value}")))
    };
    let scale = match scale {
        None => 1.0,
        Some(text) => text
            .parse::<f32>()
            .map_err(|_| CliError::usage(format!("배율은 수여야 합니다: {text}")))?,
    };
    let request = ViewExportRequest {
        document: parse_id(document, "문서 id")?,
        view: parse_id(view, "View id")?,
        variant: variant
            .as_deref()
            .map(|id| parse_id(id, "Variant id"))
            .transpose()?,
        scale,
        background,
        output: absolute(&output)?,
        accept_issues,
        omit_skipped,
    };
    Ok((
        format,
        RenderArgs {
            path: path.clone(),
            request,
            profile: profile.unwrap_or_else(|| "srgb".to_string()),
        },
    ))
}

/// PNG of one saved View Variant. The base View goes through [`crate::export_png`].
fn variant_png(args: &RenderArgs, variant: StableId) -> Result<Success, CliError> {
    use stellar_ops::export_png::view::{
        export_variant_png, SaveFailure, ViewPngError, ViewPngRequest,
    };
    use stellar_ops::export_png::PngSaveError;
    let path = args.path.as_str();
    let request = &args.request;
    let snapshot = stellar_ops::snapshot::open_snapshot(Path::new(path))
        .map_err(|e| views::open_error(&e).with_context(path))?;
    let png = ViewPngRequest {
        document: request.document,
        view: request.view,
        scale: request.scale,
        profile: args.profile.clone(),
        background: request.background.clone(),
        output: request.output.clone(),
        accept_issues: request.accept_issues,
        omit_skipped: request.omit_skipped,
    };
    let outcome = export_variant_png(&snapshot, &png, variant).map_err(|error| {
        // stdout JSON carries no paths, so the output path goes to stderr.
        if let ViewPngError::Save(PngSaveError::Write { path, error }) = &error {
            let message = format!("PNG를 저장하지 못했습니다: {error}");
            return CliError::new(ExitStatus::CantCreate, SaveFailure::Write.code(), message)
                .with_context(path.display().to_string());
        }
        let failure = error.save_failure().unwrap_or(SaveFailure::Render);
        let message = error.to_string();
        match error.into_prepare() {
            Ok(prepare) => prepare_error(prepare, ImageFormat::Png, path),
            Err(_) => {
                let status = match failure {
                    SaveFailure::Write => ExitStatus::CantCreate,
                    SaveFailure::Render => ExitStatus::Software,
                    _ => ExitStatus::Failure,
                };
                CliError::new(status, failure.code(), message).with_context(path)
            }
        }
    })?;
    let saved = &outcome.saved;
    let ids = |nodes: &[StableId]| JsonValue::Array(nodes.iter().copied().map(views::id).collect());
    let output = saved.path.to_string_lossy().into_owned();
    Ok(Success {
        result: JsonValue::object(vec![
            ("revision", views::revision(snapshot.revision())),
            ("document", views::id(request.document)),
            ("view", views::id(request.view)),
            ("path", JsonValue::string(output)),
            ("bytes", views::uint(saved.bytes)),
            ("width", views::uint(u64::from(saved.width))),
            ("height", views::uint(u64::from(saved.height))),
            ("profile", JsonValue::string(saved.profile.name())),
            (
                "gamut",
                JsonValue::object(vec![
                    ("clipped_colors", views::uint(saved.gamut.clipped_colors)),
                    ("clipped_nodes", ids(&saved.gamut.clipped_nodes)),
                    ("extended_colors", views::uint(saved.gamut.extended_colors)),
                    ("extended_nodes", ids(&saved.gamut.extended_nodes)),
                ]),
            ),
            ("skipped", skipped_json(&outcome.skipped)),
            ("accepted_issues", strings(&outcome.accepted)),
        ]),
        diagnostics: views::issue_diagnostics(&snapshot.issues()),
    })
}

fn execute(format: ImageFormat, args: RenderArgs) -> Result<Success, CliError> {
    let variant = args.request.variant;
    let mut success = match (format, variant) {
        (ImageFormat::Png, Some(variant)) => variant_png(&args, variant)?,
        (ImageFormat::Png, None) => crate::export_png::execute(&args)?,
        (ImageFormat::Svg, _) => crate::export_svg::execute(&args)?,
    };
    if let JsonValue::Object(fields) = &mut success.result {
        fields.insert(3, ("format".to_string(), JsonValue::string(format.name())));
        if let Some(variant) = variant {
            fields.insert(3, ("variant".to_string(), views::id(variant)));
        }
    }
    Ok(success)
}

/// `render <프로젝트 경로> <문서 id> <View id> --output <파일> [--format png|svg] [옵션]`.
pub fn run(args: &[String]) -> Result<Success, CliError> {
    let (format, args) = parse(args, None)?;
    execute(format, args)
}

/// `export png|svg …`: 형식을 고정한 `render`.
pub(crate) fn run_format(format: ImageFormat, args: &[String]) -> Result<Success, CliError> {
    let (format, args) = parse(args, Some(format))?;
    execute(format, args)
}
