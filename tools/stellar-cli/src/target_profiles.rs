//! `target-profile`: 프로젝트 Target Profile 목록·만들기·바꾸기·지우기·기본 profile 정하기(ADR-0166 결정 4).
//!
//! - `list <경로>`: `stellar.yaml` 절을 저장 순서대로(`inspect`의 `target_profiles`와 같은 항목). 옛 형식 항목마다 다시
//!   만들기 안내 진단을 붙입니다.
//! - `add <경로> <id> <web|apple|android> [<키>=<값>]... [--default] [--recreate-legacy] [--dry-run]`: 내장 최신 registry의
//!   기본값으로 만들고 키 값을 바꿉니다. 키는 파일 키(`baseline`, `capability_set_version`, `apple_platform`, `minimum_os`,
//!   `api_level`, `ui_system_version`)입니다. Apple은 `apple_platform=<ios|…>`가 필요합니다. 첫 profile은 `--default`가
//!   필요합니다. `--recreate-legacy`는 같은 id의 옛 형식 항목 자리를 이 profile로 다시 만듭니다.
//! - `set <경로> <id> <키>=<값>... [--dry-run]`: 현재 형식 profile의 종류별 값을 바꿉니다.
//! - `remove <경로> <id> [--dry-run]`, `default <경로> <id> [--dry-run]`.
//!
//! 쓰기는 `stellar_ops::target_profiles`(프로젝트 저장 잠금, 읽은 bytes hash 확인)이고 MCP
//! `document.propose_target_platforms`와 같은 편집 함수입니다. 옛 형식 항목은 값을 지어낼 수 없으므로 자동 변환하지 않습니다.

use std::path::Path;

use stellar_ops::lock::{default_lock_dir, LockPolicy};
use stellar_ops::target_profiles::{
    plan_target_profiles, write_target_profiles, ProjectTargetProfiles, TargetProfileEdit,
    TargetProfilePlan, TargetProfileWriteError,
};
use stellar_ops::types::Manifest;

use crate::exit::ExitStatus;
use crate::json::JsonValue;
use crate::output::{CliError, Diagnostic, Severity, Success};
use crate::views;

const USAGE: &str = "target-profile에는 list <경로> | add <경로> <id> <web|apple|android> [<키>=<값>]... [--default] [--recreate-legacy] [--dry-run] | set <경로> <id> <키>=<값>... [--dry-run] | remove <경로> <id> [--dry-run] | default <경로> <id> [--dry-run]가 필요합니다";

fn write_error(error: &TargetProfileWriteError) -> CliError {
    let status = match error {
        TargetProfileWriteError::Io(_) => ExitStatus::IoErr,
        TargetProfileWriteError::Manifest(_) | TargetProfileWriteError::Input(_) => {
            ExitStatus::DataErr
        }
        TargetProfileWriteError::Section(_) => ExitStatus::Failure,
        TargetProfileWriteError::Lock(lock) => return crate::project_cmds::lock_error(lock),
    };
    CliError::new(status, error.code(), error.to_string())
}

fn profiles_json(section: &ProjectTargetProfiles) -> JsonValue {
    JsonValue::Array(
        section
            .summaries()
            .into_iter()
            .map(|p| {
                let number = |n: Option<i64>| n.map_or(JsonValue::Null, JsonValue::int);
                JsonValue::object(vec![
                    ("id", JsonValue::string(p.id)),
                    ("platform", JsonValue::string(p.platform)),
                    ("minimum_os", JsonValue::opt_string(p.minimum_os.as_deref())),
                    ("baseline", JsonValue::opt_string(p.baseline.as_deref())),
                    ("legacy", JsonValue::Bool(p.legacy)),
                    ("default", JsonValue::Bool(p.default)),
                    (
                        "profile_schema_version",
                        number(p.profile_schema_version.map(i64::from)),
                    ),
                    (
                        "registry_version",
                        number(p.registry_version.map(i64::from)),
                    ),
                    ("apple_platform", JsonValue::opt_string(p.apple_platform)),
                    ("api_level", number(p.api_level.map(i64::from))),
                    (
                        "ui_system_version",
                        JsonValue::opt_string(p.ui_system_version.as_deref()),
                    ),
                    (
                        "capability_set_version",
                        number(p.capability_set_version.map(i64::from)),
                    ),
                ])
            })
            .collect(),
    )
}

/// 옛 형식 항목마다 다시 만들기 안내(값을 지어내지 않으므로 자동 변환하지 않음, ADR-0159 결정 4).
fn legacy_diagnostics(section: &ProjectTargetProfiles) -> Vec<Diagnostic> {
    section
        .legacy()
        .iter()
        .map(|entry| Diagnostic {
            severity: Severity::Warning,
            code: "legacy-target-profile",
            message: format!(
                "옛 형식 항목 {}는 profile로 해석할 수 없습니다(값을 지어내 바꾸지 않음). `stellar target-profile add <경로> {} <web|apple|android> <키>=<값>... --recreate-legacy`로 다시 만드세요",
                entry.id, entry.id
            ),
        })
        .collect()
}

fn section_result(
    section: &ProjectTargetProfiles,
    extra: Vec<(&'static str, JsonValue)>,
) -> Success {
    let mut fields = vec![
        ("target_profiles", profiles_json(section)),
        (
            "default",
            JsonValue::opt_string(section.default_id().map(|id| id.as_str())),
        ),
    ];
    fields.extend(extra);
    Success {
        result: JsonValue::object(fields),
        diagnostics: legacy_diagnostics(section),
    }
}

fn run_list(args: &[String]) -> Result<Success, CliError> {
    let [path] = args else {
        return Err(CliError::usage(
            "target-profile list에는 <프로젝트 경로>가 필요합니다",
        ));
    };
    let probe = stellar_ops::snapshot::probe(Path::new(path))
        .map_err(|e| views::open_error(&e).with_context(path.clone()))?;
    let manifest: &Manifest = &probe.manifest;
    Ok(section_result(&manifest.target_profiles, Vec::new()))
}

/// 편집 명령의 인자: 위치 인자, `<키>=<값>`, 플래그.
struct EditArgs {
    positional: Vec<String>,
    fields: Vec<(String, String)>,
    default: bool,
    recreate_legacy: bool,
    dry_run: bool,
}

fn edit_args(args: &[String], flags: &[&str]) -> Result<EditArgs, CliError> {
    let mut out = EditArgs {
        positional: Vec::new(),
        fields: Vec::new(),
        default: false,
        recreate_legacy: false,
        dry_run: false,
    };
    for arg in args {
        let flag = |name: &str, seen: bool| -> Result<bool, CliError> {
            if !flags.contains(&name) {
                return Err(CliError::usage(format!("알 수 없는 옵션: {name}")));
            }
            if seen {
                return Err(CliError::usage(format!("{name}를 두 번 지정했습니다")));
            }
            Ok(true)
        };
        match arg.as_str() {
            "--dry-run" => out.dry_run = flag("--dry-run", out.dry_run)?,
            "--default" => out.default = flag("--default", out.default)?,
            "--recreate-legacy" => {
                out.recreate_legacy = flag("--recreate-legacy", out.recreate_legacy)?
            }
            option if option.starts_with('-') => {
                return Err(CliError::usage(format!("알 수 없는 옵션: {option}")))
            }
            text => match text.split_once('=') {
                Some((key, value)) if out.positional.len() >= 2 => {
                    if out.fields.iter().any(|(k, _)| k == key) {
                        return Err(CliError::usage(format!("{key}를 두 번 지정했습니다")));
                    }
                    out.fields.push((key.to_string(), value.to_string()));
                }
                _ => out.positional.push(text.to_string()),
            },
        }
    }
    Ok(out)
}

fn run_edit(path: &str, edit: TargetProfileEdit, dry_run: bool) -> Result<Success, CliError> {
    let root = Path::new(path);
    // `list`처럼 Stellar 프로젝트 root(`stellar.yaml`과 `.git`)인지 먼저 봅니다. 아니면 같은 오류로 거부하고 쓰지 않습니다.
    stellar_ops::snapshot::probe(root)
        .map_err(|e| views::open_error(&e).with_context(path.to_string()))?;
    let plan: TargetProfilePlan = if dry_run {
        plan_target_profiles(root, &edit)
    } else {
        let lock = LockPolicy::Required {
            dir: default_lock_dir().map_err(|e| crate::project_cmds::lock_error(&e))?,
        };
        write_target_profiles(root, &edit, &lock)
    }
    .map_err(|e| write_error(&e).with_context(path.to_string()))?;
    Ok(section_result(
        &plan.after,
        vec![
            ("changed", JsonValue::Bool(plan.manifest.is_some())),
            ("dry_run", JsonValue::Bool(dry_run)),
        ],
    ))
}

/// `target-profile list|add|set|remove|default …`.
pub fn run(args: &[String]) -> Result<Success, CliError> {
    let Some((sub, rest)) = args.split_first() else {
        return Err(CliError::usage(USAGE));
    };
    match sub.as_str() {
        "list" => run_list(rest),
        "add" => {
            let parsed = edit_args(rest, &["--default", "--recreate-legacy", "--dry-run"])?;
            let [path, id, platform] = parsed.positional.as_slice() else {
                return Err(CliError::usage(
                    "target-profile add에는 <경로> <id> <web|apple|android> [<키>=<값>]...가 필요합니다",
                ));
            };
            let edit = TargetProfileEdit::Add {
                id: id.clone(),
                platform: platform.clone(),
                fields: parsed.fields,
                make_default: parsed.default,
                recreate_legacy: parsed.recreate_legacy,
            };
            run_edit(path, edit, parsed.dry_run)
        }
        "set" => {
            let parsed = edit_args(rest, &["--dry-run"])?;
            let ([path, id], false) = (parsed.positional.as_slice(), parsed.fields.is_empty())
            else {
                return Err(CliError::usage(
                    "target-profile set에는 <경로> <id> <키>=<값>...가 필요합니다",
                ));
            };
            let edit = TargetProfileEdit::Set {
                id: id.clone(),
                fields: parsed.fields,
            };
            run_edit(path, edit, parsed.dry_run)
        }
        "remove" | "default" => {
            let parsed = edit_args(rest, &["--dry-run"])?;
            let ([path, id], true) = (parsed.positional.as_slice(), parsed.fields.is_empty())
            else {
                return Err(CliError::usage(format!(
                    "target-profile {sub}에는 <경로> <id>가 필요합니다"
                )));
            };
            let edit = if sub == "remove" {
                TargetProfileEdit::Remove { id: id.clone() }
            } else {
                TargetProfileEdit::Default { id: id.clone() }
            };
            run_edit(path, edit, parsed.dry_run)
        }
        _ => Err(CliError::usage(USAGE)),
    }
}
