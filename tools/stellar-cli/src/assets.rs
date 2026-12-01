//! `stellar assets gc <프로젝트> [--dry-run] | attributes <프로젝트>`(ADR-0159 결정 1·5). 동작은
//! `stellar_ops::asset_cleanup`이 합니다.
//!
//! | 작업 | 동작 | 쓰기 |
//! |---|---|---|
//! | `gc` | 어떤 문서·컴포넌트 node도 참조하지 않는 이미지 record를 catalog에서 빼고, 어떤 record도 가리키지 않는 `assets/` 파일을 유예 시간(`config/storage-gc.yaml`) 뒤 지움 | catalog 원본·cache·`assets/`(저장 잠금 안) |
//! | `gc --dry-run` | 같은 판정으로 뺄 record와 지울 파일만 보고 | 없음 |
//! | `attributes` | `.gitattributes` 끝에 `assets/** -text`를 더함(이미 보호되면 그대로). 더했으면 이미 commit된 텍스트형 에셋을 다시 commit하라는 정보 진단(`asset-recommit`)을 냄 | `.gitattributes` |
//!
//! 이미지 node를 지워도 record와 파일은 자동으로 지우지 않습니다(앱 undo가 되살릴 수 있음). 정리는 이 명령뿐입니다.

use std::path::Path;
use std::time::SystemTime;

use crate::exit::ExitStatus;
use crate::json::JsonValue;
use crate::output::{CliError, Diagnostic, Severity, Success};
use stellar_ops::asset_cleanup::{
    self, default_grace, AssetCleanupError, AssetGcReport, GcOptions,
};
use stellar_ops::git_cache::Rebuild;

const USAGE: &str = "assets gc <프로젝트> [--dry-run] | attributes <프로젝트>";

/// `attributes`가 줄을 더했을 때 알리는 후속 작업(ADR-0159 Migration).
const RECOMMIT_NOTE: &str = "이 줄은 앞으로 할 commit만 보호합니다. 줄을 더하기 전에 commit된 SVG 같은 텍스트형 에셋은 Git에 줄 끝이 바뀐 채 들어 있을 수 있습니다. 원본 bytes를 가진 이 작업 트리에서 `.gitattributes`와 함께 `git status`에 수정됨으로 보이는 `assets/` 파일을 다시 commit하세요. 줄 끝이 바뀐 채 받은 사본(clone)에서는 고칠 수 없습니다";

fn count(n: usize) -> JsonValue {
    JsonValue::int(i64::try_from(n).unwrap_or(i64::MAX))
}

fn paths(paths: &[std::path::PathBuf]) -> JsonValue {
    JsonValue::Array(
        paths
            .iter()
            .map(|p| JsonValue::string(p.to_string_lossy().replace('\\', "/")))
            .collect(),
    )
}

fn cache_json(cache: &Option<Result<Rebuild, String>>) -> JsonValue {
    match cache {
        None => JsonValue::Null,
        Some(Ok(Rebuild::Fresh)) => JsonValue::string("fresh"),
        Some(Ok(Rebuild::NoTextSource)) => JsonValue::string("no-text-source"),
        Some(Ok(Rebuild::Rebuilt {
            generation,
            manifest,
        })) => JsonValue::object(vec![
            (
                "generation",
                JsonValue::int(i64::try_from(*generation).unwrap_or(i64::MAX)),
            ),
            ("manifest", JsonValue::string(manifest.to_string())),
        ]),
        Some(Err(error)) => JsonValue::object(vec![("error", JsonValue::string(error.clone()))]),
    }
}

fn gc_json(report: &AssetGcReport) -> JsonValue {
    JsonValue::object(vec![
        ("operation", JsonValue::string("gc")),
        ("dry_run", JsonValue::Bool(report.dry_run)),
        (
            "removed_records",
            JsonValue::Array(
                report
                    .removed_records
                    .iter()
                    .map(|id| JsonValue::string(id.to_string()))
                    .collect(),
            ),
        ),
        ("catalog_written", JsonValue::Bool(report.catalog_written)),
        ("cache", cache_json(&report.cache)),
        (
            "files",
            JsonValue::object(vec![
                ("deleted", paths(&report.deleted_files)),
                ("deleted_temp", paths(&report.deleted_temp)),
                ("kept_live", count(report.kept_live)),
                ("kept_in_grace", count(report.kept_in_grace)),
                ("ignored", count(report.ignored)),
                ("carry_over", paths(&report.carry_over)),
            ]),
        ),
    ])
}

fn fail(project: &str, error: AssetCleanupError) -> CliError {
    let message = error.to_string();
    match &error {
        AssetCleanupError::Lock(e) => crate::project_cmds::lock_error(e),
        AssetCleanupError::Path(kind) => {
            CliError::new(ExitStatus::from_io_kind(*kind), "path", message)
        }
        AssetCleanupError::Io(e) => {
            CliError::new(ExitStatus::from_io_kind(e.kind()), "io", message)
        }
        AssetCleanupError::Manifest(_) => CliError::new(ExitStatus::DataErr, "manifest", message),
        AssetCleanupError::NoTextSource => {
            CliError::new(ExitStatus::DataErr, "no-text-source", message)
        }
        AssetCleanupError::Source(_) => CliError::new(ExitStatus::DataErr, "text-source", message),
        AssetCleanupError::Changed => CliError::new(ExitStatus::TempFail, "changed", message),
        AssetCleanupError::Gc(_) => CliError::new(ExitStatus::Failure, "asset-gc", message),
    }
    .with_context(project.to_string())
}

/// `assets` 명령을 실행합니다.
pub fn run(args: &[String]) -> Result<Success, CliError> {
    let usage = || CliError::usage(USAGE);
    match args {
        [operation, project, rest @ ..] if operation == "gc" && !project.starts_with("--") => {
            let dry_run = match rest {
                [] => false,
                [flag] if flag == "--dry-run" => true,
                _ => return Err(usage()),
            };
            let lock = stellar_ops::lock::LockPolicy::Required {
                dir: stellar_ops::lock::default_lock_dir()
                    .map_err(|e| crate::project_cmds::lock_error(&e))?,
            };
            let report = asset_cleanup::collect(
                Path::new(project),
                &lock,
                GcOptions {
                    dry_run,
                    grace: default_grace(),
                    now: SystemTime::now(),
                },
            )
            .map_err(|e| fail(project, e))?;
            let diagnostics = match &report.cache {
                Some(Err(error)) => vec![Diagnostic {
                    severity: Severity::Warning,
                    code: "cache-rebuild",
                    message: format!(
                        "catalog 원본은 썼지만 cache를 다시 만들지 못했습니다(다음 열기가 원본에서 다시 만듦): {error}"
                    ),
                }],
                _ => Vec::new(),
            };
            Ok(Success {
                result: gc_json(&report),
                diagnostics,
            })
        }
        [operation, project] if operation == "attributes" && !project.starts_with("--") => {
            let report = asset_cleanup::protect_line_endings(Path::new(project))
                .map_err(|e| fail(project, e))?;
            // 줄은 앞으로 할 commit만 막습니다. 이미 줄 끝이 바뀐 채 commit된 에셋은 다시 commit해야 고쳐집니다.
            let diagnostics = if report.added {
                vec![Diagnostic {
                    severity: Severity::Info,
                    code: "asset-recommit",
                    message: RECOMMIT_NOTE.to_string(),
                }]
            } else {
                Vec::new()
            };
            Ok(Success {
                result: JsonValue::object(vec![
                    ("operation", JsonValue::string("attributes")),
                    ("path", JsonValue::string(asset_cleanup::ATTRIBUTES_FILE)),
                    (
                        "line",
                        JsonValue::string(asset_cleanup::ASSETS_ATTRIBUTE_LINE),
                    ),
                    ("added", JsonValue::Bool(report.added)),
                ]),
                diagnostics,
            })
        }
        _ => Err(usage()),
    }
}
