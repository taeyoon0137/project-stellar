//! `stellar merge-driver` — Git custom merge driver (XXIV.2, ADR-0081 결정 8).
//!
//! Git이 `merge.stellar.driver = stellar merge-driver %O %A %B %P`로 부릅니다(`%O` base, `%A` ours이자 결과,
//! `%B` theirs 임시 파일, `%P` 저장소 기준 경로). 텍스트 의미 파일(컴포넌트 원본, 그리고 텍스트 원본의 문서·View·
//! catalog·Context·token 파일, ADR-0113 결정 5)의 세 bytes를 semantic snapshot으로 올려 병합하고:
//!
//! - conflict가 없고 검증을 통과하면 `%A`에 결과 bytes를 쓰고 0으로 끝납니다.
//! - conflict가 있거나 지원하지 않는 파일·읽기·검증 실패면 `%A`를 바꾸지 않고 nonzero로 끝납니다. Git은 그 경로를
//!   conflict(unmerged)로 남깁니다.
//!
//! driver는 Git을 실행하지 않고 Git config·`.gitattributes`도 바꾸지 않습니다. 텍스트 원본 파일은 그 파일만으로 해석할 수
//! 없어, merge 중 작업 트리(= ours)의 나머지 원본 파일을 문맥으로 읽습니다(`stellar_ops::merge_text`, ADR-0153 결정 1).
//! 먼저 줄 단위 3-way 병합(`git merge`의 기본 histogram 차이와 같은 절차)을 하고, 충돌이 없으면 그 결과가 두 쪽 변경을
//! 각자 제자리에 담는지 파일 구조로 확인한 뒤 문맥과 함께 한 번 읽어 맞을 때 받습니다(의미 병합 없음, ADR-0153 개정 1).
//! 그렇지 않을 때만 의미 병합합니다. 다른 쪽이 원본 파일을 더하거나 지워 문맥으로 그쪽을 읽을 수 없으면, 구조 확인을 통과한
//! 줄 병합 결과(driver가 없을 때 Git이 쓰는 bytes)를 받고, 아니면 nonzero로 끝내 conflict 세션(`merge-driver resolve`)이 세
//! 쪽 commit의 원본으로 다시 병합하게 합니다.
//!
//! 등록은 사용자가 명시적으로 부르는 `stellar merge-driver install <프로젝트>`만 합니다(XXIV.2.3). 신뢰한 프로젝트에서만
//! 동작하고 저장소 로컬 config와 프로젝트 `.gitattributes` 한 줄만 바꿉니다. 전역·시스템 config는 바꾸지 않습니다.

use std::path::{Path, PathBuf};

use stellar_ops::candidate::apply::{apply_session, recover_interrupted, ApplyError};
use stellar_ops::candidate::file_merge::{merge_semantic_file, FileMergeError, FileMergeOutcome};
use stellar_ops::candidate::git_port::GatedMergeGit;
use stellar_ops::candidate::install::{install_driver, InstallError};
use stellar_ops::candidate::session::{parse_resolution, ConflictSession, PlanError};
use stellar_ops::git_merge_sources::{is_unit_source_path, merge_source_file};
use stellar_ops::merge_text::{design_relative, is_text_source_path};
use stellar_ops::trusted::TrustedProject;

use crate::exit::ExitStatus;
use crate::json::JsonValue;
use crate::output::{CliError, Diagnostic, Severity, Success};
use crate::project_cmds::conflict_json;

/// 한 입력 파일의 크기 상한(컴포넌트 원본 상한 1 MiB와 같음). 넘으면 읽지 않고 실패합니다.
const MAX_SIDE_BYTES: u64 = 1024 * 1024;

/// `merge-driver` 명령.
pub fn run(args: &[String]) -> Result<Success, CliError> {
    match args.first().map(String::as_str) {
        Some("install") => install(&args[1..]),
        Some("resolve") => resolve(&args[1..]),
        _ => drive(args),
    }
}

/// shell 한 단어로 감쌉니다(작은따옴표, 안의 작은따옴표는 `'\''`).
fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// ops Git 경로(`GatedGitRunner`)의 `MergeGit` 구현(ADR-0081 결정 7). 신뢰 판정은 [`trusted_root`]와 같은
/// OS 사용자 신뢰 등록입니다.
fn merge_git(root: &Path) -> Result<GatedMergeGit, CliError> {
    GatedMergeGit::for_os_user(root).map_err(|e| {
        let (status, code) = match e {
            stellar_ops::git::GitError::NotTrusted => (ExitStatus::NoPerm, "untrusted-project"),
            _ => (ExitStatus::Unavailable, "git-unavailable"),
        };
        CliError::new(status, code, e.to_string())
    })
}

/// 신뢰한 프로젝트 루트(절대 경로).
fn trusted_root(path: &str) -> Result<PathBuf, CliError> {
    let root = std::path::absolute(path)
        .map_err(|e| CliError::new(ExitStatus::NoInput, "project-path", format!("경로: {e}")))?;
    TrustedProject::select(&root).map_err(|_| {
        CliError::new(
            ExitStatus::NoPerm,
            "untrusted-project",
            "신뢰한 프로젝트에서만 Git 설정·index를 바꿉니다. 앱에서 프로젝트를 신뢰한 뒤 다시 실행하세요",
        )
        .with_context(path.to_owned())
    })?;
    Ok(root)
}

/// `resolve` 인자.
struct ResolveArgs {
    project: String,
    resolutions: Vec<(usize, String)>,
    apply: bool,
}

fn resolve_args(args: &[String]) -> Result<ResolveArgs, CliError> {
    let usage = || {
        CliError::usage(
            "merge-driver resolve <프로젝트> [--resolve <번호>=<base|ours|theirs|delete|custom:<16진수>>]... [--apply]",
        )
    };
    let mut iter = args.iter();
    let project = iter.next().ok_or_else(usage)?.clone();
    let mut resolutions = Vec::new();
    let mut apply = false;
    while let Some(flag) = iter.next() {
        match flag.as_str() {
            "--apply" => apply = true,
            "--resolve" => {
                let value = iter.next().ok_or_else(usage)?;
                let (index, action) = value.split_once('=').ok_or_else(usage)?;
                let index: usize = index.parse().map_err(|_| usage())?;
                // If a number is repeated, apply only the last one. Applying the earlier choice first would not bring back the
                // overrides it deleted.
                resolutions.retain(|(earlier, _)| *earlier != index);
                resolutions.push((index, action.to_owned()));
            }
            _ => return Err(usage()),
        }
    }
    Ok(ResolveArgs {
        project,
        resolutions,
        apply,
    })
}

fn session_json(session: &ConflictSession) -> JsonValue {
    let conflicts = session.conflicts();
    let units = session
        .units()
        .iter()
        .map(|unit| {
            let status = unit.status();
            let entries = conflicts
                .iter()
                .filter(|c| std::ptr::eq(c.unit, unit))
                .map(|c| {
                    let mut value = conflict_json(&c.entry());
                    if let JsonValue::Object(fields) = &mut value {
                        fields.insert(0, ("index".into(), JsonValue::int(c.index as i64)));
                        fields.push((
                            "allowed".into(),
                            JsonValue::Array(
                                c.allowed().into_iter().map(JsonValue::string).collect(),
                            ),
                        ));
                        fields.push((
                            "resolution".into(),
                            c.resolution().map_or(JsonValue::Null, JsonValue::string),
                        ));
                    }
                    value
                })
                .collect();
            JsonValue::object(vec![
                ("path", JsonValue::string(unit.path().to_string_lossy())),
                ("kind", JsonValue::string(unit.kind().name())),
                ("objects", JsonValue::int(unit.objects().len() as i64)),
                ("conflicts", JsonValue::Array(entries)),
                ("unresolved", JsonValue::int(status.unresolved as i64)),
                ("violations", JsonValue::int(status.violations as i64)),
                ("writable", JsonValue::Bool(status.writable())),
            ])
        })
        .collect();
    JsonValue::object(vec![
        ("operation", JsonValue::string(session.operation().name())),
        ("units", JsonValue::Array(units)),
        (
            "raw_conflicts",
            JsonValue::Array(
                session
                    .raw_conflicts()
                    .iter()
                    .map(|p| JsonValue::string(p.to_string_lossy()))
                    .collect(),
            ),
        ),
        (
            "unsupported",
            JsonValue::Array(
                session
                    .unsupported()
                    .iter()
                    .map(|(path, reason)| {
                        JsonValue::object(vec![
                            ("path", JsonValue::string(path.to_string_lossy())),
                            ("reason", JsonValue::string(reason.as_str())),
                        ])
                    })
                    .collect(),
            ),
        ),
    ])
}

/// `merge-driver resolve <프로젝트> [--resolve n=action]...`: conflict 세션을 열어 해결을 C에만 적용한 결과를
/// 보여 줍니다(XIV.12.2). 작업 트리·index를 바꾸지 않습니다.
fn resolve(args: &[String]) -> Result<Success, CliError> {
    let args = resolve_args(args)?;
    let root = trusted_root(&args.project)?;
    let git = merge_git(&root)?;
    if args.apply {
        // 쓰기 전에 중단된 저장 거래를 먼저 맞춰 세션이 복구된 작업 트리를 관찰하게 합니다(ADR-0078).
        recover_interrupted(&root).map_err(|e| {
            CliError::new(ExitStatus::IoErr, "journal-recover", e.to_string())
                .with_context(args.project.clone())
        })?;
    }
    let mut session = ConflictSession::open(&git, &root).map_err(|e| {
        CliError::new(ExitStatus::Unavailable, "conflict-session", e.to_string())
            .with_context(args.project.clone())
    })?;
    for (index, action) in &args.resolutions {
        let resolution = parse_resolution(action)
            .map_err(|e| CliError::usage(format!("--resolve {index}: {e}")))?;
        session.resolve(*index, resolution).map_err(|e| {
            CliError::new(ExitStatus::DataErr, "resolution", format!("{index}: {e}"))
        })?;
    }
    let mut result = session_json(&session);
    if args.apply {
        let report = apply_session(&git, &session).map_err(|e| {
            let (status, code) = match &e {
                ApplyError::Plan(PlanError::Blocked { .. }) => {
                    (ExitStatus::Failure, "unresolved-conflicts")
                }
                ApplyError::Plan(_) => (ExitStatus::DataErr, "merge-plan"),
                ApplyError::Stale(_) => (ExitStatus::TempFail, "stale-session"),
                ApplyError::Git(_) => (ExitStatus::Unavailable, "git"),
                ApplyError::Recover(_) => (ExitStatus::IoErr, "journal-recover"),
                ApplyError::Write { .. } => (ExitStatus::IoErr, "merge-write"),
                ApplyError::Add { .. } => (ExitStatus::Unavailable, "git-add"),
            };
            CliError::new(status, code, format!("{e}. {}", e.guidance()))
                .with_result(session_json(&session))
                .with_context(args.project.clone())
        })?;
        let paths = |paths: &[PathBuf]| {
            JsonValue::Array(
                paths
                    .iter()
                    .map(|p| JsonValue::string(p.to_string_lossy()))
                    .collect(),
            )
        };
        if let JsonValue::Object(fields) = &mut result {
            fields.push((
                "applied".into(),
                JsonValue::object(vec![
                    ("written", paths(&report.written)),
                    ("added", paths(&report.added)),
                ]),
            ));
            // Git 상태만 돌려주고 이어 가기·commit은 사용자가 합니다(XIV.12.5).
            fields.push((
                "git".into(),
                JsonValue::object(vec![
                    (
                        "operation",
                        report
                            .operation
                            .map_or(JsonValue::Null, |o| JsonValue::string(o.name())),
                    ),
                    (
                        "remaining_unmerged",
                        report.remaining.as_deref().map_or(JsonValue::Null, paths),
                    ),
                    (
                        "next",
                        JsonValue::string(
                            "Stellar는 merge·rebase·cherry-pick을 이어 가거나 commit하지 않습니다. 결과를 확인한 뒤 직접 실행하세요",
                        ),
                    ),
                ]),
            ));
        }
    }
    Ok(Success {
        result,
        diagnostics: Vec::new(),
    })
}

/// `merge-driver install <프로젝트>`(XXIV.2.3).
fn install(args: &[String]) -> Result<Success, CliError> {
    let [project] = args else {
        return Err(CliError::usage(
            "merge-driver install은 <프로젝트> 하나를 받습니다",
        ));
    };
    let root = trusted_root(project)?;
    let git = merge_git(&root)?;
    let exe = std::env::current_exe().map_err(|e| {
        CliError::new(
            ExitStatus::Software,
            "current-exe",
            format!("실행 파일 경로: {e}"),
        )
    })?;
    let command = format!(
        "{} merge-driver %O %A %B %P",
        shell_quote(&exe.to_string_lossy())
    );
    let report = install_driver(&git, &root, &command).map_err(|e| {
        let status = match e {
            InstallError::NotProject => ExitStatus::NoInput,
            InstallError::Git(_) => ExitStatus::Unavailable,
            InstallError::Io(_) => ExitStatus::IoErr,
        };
        CliError::new(status, "merge-driver-install", e.to_string()).with_context(project.clone())
    })?;
    Ok(Success {
        result: JsonValue::object(vec![
            ("driver", JsonValue::string(report.driver)),
            (
                "config_changed",
                JsonValue::Array(
                    report
                        .config_changed
                        .into_iter()
                        .map(JsonValue::string)
                        .collect(),
                ),
            ),
            (
                "attributes",
                JsonValue::string(report.attributes_path.to_string_lossy()),
            ),
            ("attributes_added", JsonValue::Bool(report.attributes_added)),
        ]),
        diagnostics: Vec::new(),
    })
}

fn read_side(path: &Path, side: &str) -> Result<Vec<u8>, CliError> {
    let fail = |message: String| CliError::new(ExitStatus::NoInput, "merge-input", message);
    let length = std::fs::metadata(path)
        .map_err(|e| fail(format!("{side} 파일을 읽을 수 없습니다: {e}")))?
        .len();
    if length > MAX_SIDE_BYTES {
        return Err(CliError::new(
            ExitStatus::DataErr,
            "merge-input-too-large",
            format!("{side} 파일이 {MAX_SIDE_BYTES} bytes를 넘습니다"),
        ));
    }
    std::fs::read(path).map_err(|e| fail(format!("{side} 파일을 읽을 수 없습니다: {e}")))
}

/// conflict 기록 폴더(프로젝트 루트 기준, Git 밖).
pub const MERGE_RECORD_DIR: &str = ".stellar/merge";

/// `%P`(현재 폴더 = 저장소 최상위 기준)를 담은 Stellar 프로젝트 루트(`stellar.yaml`이 있는 가장 가까운 조상).
fn project_root_of(relative: &Path) -> Option<PathBuf> {
    let mut current = relative.parent();
    while let Some(dir) = current {
        let candidate = if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            dir
        };
        if candidate.join("stellar.yaml").is_file() {
            return Some(candidate.to_path_buf());
        }
        current = dir.parent();
    }
    None
}

/// 기록 파일 이름: 프로젝트 기준 경로의 `/`를 `__`로 바꾼 이름 + `.json`.
fn record_name(relative: &Path) -> String {
    let text: Vec<String> = relative
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    format!("{}.json", text.join("__"))
}

/// conflict 목록을 프로젝트의 `.stellar/merge/`에 JSON으로 남깁니다(ADR-0081 결정 8). 폴더 안 `.gitignore`(`*`)로
/// Git 밖에 둡니다. 쓰기는 임시 파일 뒤 rename입니다.
fn record_conflicts(relative: &Path, value: &JsonValue) -> std::io::Result<PathBuf> {
    let root = project_root_of(relative).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "stellar.yaml을 찾지 못했습니다",
        )
    })?;
    let within = relative.strip_prefix(&root).unwrap_or(relative);
    let dir = record_dir(&root, true)?;
    let ignore = dir.join(".gitignore");
    match create_new(&ignore, "*\n") {
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            if !ignores_everything(&ignore)? {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("{MERGE_RECORD_DIR}/.gitignore가 기록을 Git에서 제외하지 않습니다"),
                ));
            }
        }
        result => result?,
    }
    let target = dir.join(record_name(within));
    let temp = dir.join(format!(
        ".{}.tmp-{}",
        record_name(within),
        std::process::id()
    ));
    let mut text = crate::json::write(value);
    text.push('\n');
    // A temporary file with this name was left by a finished run.
    let _ = std::fs::remove_file(&temp);
    create_new(&temp, &text)?;
    std::fs::rename(&temp, &target)?;
    Ok(target)
}

/// Whether an existing ignore file hides every record. Git does not follow a symlinked `.gitignore`, and any
/// negated pattern could expose a record.
fn ignores_everything(path: &Path) -> std::io::Result<bool> {
    if !std::fs::symlink_metadata(path)?.is_file() {
        return Ok(false);
    }
    let text = std::fs::read_to_string(path)?;
    let mut rules = text.split('\n').map(|line| line.trim_end_matches(' '));
    Ok(rules.clone().any(|rule| rule == "*") && !rules.any(|rule| rule.starts_with('!')))
}

/// Record directory. With `create`, creates missing directories one level at a time. If the repository tracks `.stellar`
/// or `.stellar/merge` as a symlink, fails instead of writing or deleting records outside the project.
fn record_dir(root: &Path, create: bool) -> std::io::Result<PathBuf> {
    use std::io::{Error, ErrorKind};
    let mut dir = root.to_path_buf();
    for name in MERGE_RECORD_DIR.split('/') {
        dir.push(name);
        if create {
            match std::fs::create_dir(&dir) {
                Err(error) if error.kind() != ErrorKind::AlreadyExists => return Err(error),
                _ => {}
            }
        }
        if !std::fs::symlink_metadata(&dir)?.is_dir() {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                format!("{MERGE_RECORD_DIR}가 프로젝트 안의 실제 폴더가 아닙니다"),
            ));
        }
    }
    Ok(dir)
}

/// Creates and writes a new file. Fails if anything already exists there, including a symlink.
fn create_new(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write as _;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?
        .write_all(text.as_bytes())
}

/// 같은 경로의 이전 conflict 기록을 지웁니다(병합 성공 시).
fn clear_record(relative: &Path) {
    if let Some(root) = project_root_of(relative) {
        let within = relative.strip_prefix(&root).unwrap_or(relative);
        if let Ok(dir) = record_dir(&root, false) {
            let _ = std::fs::remove_file(dir.join(record_name(within)));
        }
    }
}

/// 텍스트 원본 파일 하나(`relative`, 저장소 기준)를 작업 트리의 나머지 원본을 문맥으로 병합합니다(줄 병합 우선, 모듈 문서).
fn merge_text_path(
    relative: &Path,
    base: &[u8],
    ours: &[u8],
    theirs: &[u8],
) -> Result<Result<FileMergeOutcome, FileMergeError>, CliError> {
    let fail = |code: &'static str, message: String| {
        CliError::new(ExitStatus::DataErr, code, message)
            .with_context(relative.to_string_lossy().into_owned())
    };
    let root = project_root_of(relative)
        .ok_or_else(|| fail("merge-failed", "stellar.yaml을 찾지 못했습니다".into()))?;
    let within = relative.strip_prefix(&root).unwrap_or(relative);
    let design_path = design_relative(within)
        .ok_or_else(|| fail("merge-failed", "텍스트 원본 경로가 아닙니다".into()))?;
    let context = stellar_ops::merge_text::read_context(&root)
        .map_err(|e| fail("merge-input", format!("작업 트리 텍스트 원본: {e}")))?;
    Ok(
        merge_source_file(&context, &design_path, base, ours, theirs)
            .map_err(|e| FileMergeError::Merge(e.to_string())),
    )
}

/// driver 실행(`%O %A %B %P`).
fn drive(args: &[String]) -> Result<Success, CliError> {
    let [base, ours, theirs, path] = args else {
        return Err(CliError::usage(
            "merge-driver는 <%O> <%A> <%B> <%P> 네 인자를 받습니다",
        ));
    };
    let relative = Path::new(path);
    let base_bytes = read_side(Path::new(base), "base(%O)")?;
    let ours_bytes = read_side(Path::new(ours), "ours(%A)")?;
    let theirs_bytes = read_side(Path::new(theirs), "theirs(%B)")?;
    let path_json = JsonValue::string(path.as_str());
    let outcome = if is_text_source_path(relative) || is_unit_source_path(relative) {
        merge_text_path(relative, &base_bytes, &ours_bytes, &theirs_bytes)?
    } else {
        merge_semantic_file(relative, &base_bytes, &ours_bytes, &theirs_bytes)
    };
    match outcome {
        Ok(FileMergeOutcome::Merged(bytes)) => {
            std::fs::write(ours, &bytes).map_err(|e| {
                CliError::new(
                    ExitStatus::IoErr,
                    "merge-write",
                    format!("병합 결과를 %A에 쓸 수 없습니다: {e}"),
                )
            })?;
            clear_record(relative);
            Ok(Success {
                result: JsonValue::object(vec![
                    ("path", path_json),
                    ("outcome", JsonValue::string("merged")),
                    ("bytes", JsonValue::int(bytes.len() as i64)),
                ]),
                diagnostics: Vec::new(),
            })
        }
        Ok(FileMergeOutcome::Deleted) => Err(CliError::new(
            ExitStatus::Failure,
            "merge-deleted",
            "병합 결과에 정의가 없어 driver가 표현할 수 없습니다. 파일을 직접 지우고 git add 하세요",
        )
        .with_context(path.clone())),
        Ok(FileMergeOutcome::Conflicts(conflicts)) => {
            let mut fields = vec![
                ("path", path_json),
                ("outcome", JsonValue::string("conflicts")),
                (
                    "conflicts",
                    JsonValue::Array(conflicts.iter().map(conflict_json).collect()),
                ),
            ];
            // 기록 실패는 driver 결과(nonzero, %A 미변경)를 바꾸지 않고 결과에 남깁니다.
            let record = record_conflicts(relative, &JsonValue::object(fields.clone()));
            fields.push((
                "record",
                match &record {
                    Ok(path) => JsonValue::string(path.to_string_lossy()),
                    Err(_) => JsonValue::Null,
                },
            ));
            let mut error = CliError::new(
                ExitStatus::Failure,
                "unresolved-conflicts",
                format!(
                    "자동 병합할 수 없는 semantic conflict {}건이 있습니다. %A는 바꾸지 않았고 Git은 이 경로를 \
                     unmerged로 남깁니다. 앱이나 `stellar merge-driver resolve`로 해결하세요",
                    conflicts.len()
                ),
            )
            .with_result(JsonValue::object(fields))
            .with_context(path.clone());
            if let Err(e) = record {
                error = error.with_diagnostic(Diagnostic {
                    severity: Severity::Warning,
                    code: "merge-record",
                    message: format!("conflict 기록을 쓰지 못했습니다: {e}"),
                });
            }
            Err(error)
        }
        Err(FileMergeError::UnsupportedPath) => Err(CliError::new(
            ExitStatus::Unavailable,
            "unsupported-file",
            FileMergeError::UnsupportedPath.to_string(),
        )
        .with_context(path.clone())),
        Err(error) => Err(CliError::new(
            ExitStatus::DataErr,
            "merge-failed",
            error.to_string(),
        )
        .with_context(path.clone())),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn conflict_records_require_an_effective_ignore_rule() {
        let root = std::env::temp_dir().join(format!("stellar-ignore-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("stellar.yaml"), "").unwrap();
        let dir = root.join(MERGE_RECORD_DIR);
        fs::create_dir_all(&dir).unwrap();
        let ignore = dir.join(".gitignore");
        let path = root.join("design/example");
        let target = dir.join("design__example.json");
        for rules in ["", "*\n!*.json\n"] {
            fs::write(&ignore, rules).unwrap();
            assert!(record_conflicts(&path, &JsonValue::Null).is_err());
            assert!(!target.exists());
            assert_eq!(fs::read_to_string(&ignore).unwrap(), rules);
        }
        fs::write(&ignore, "*\n").unwrap();
        record_conflicts(&path, &JsonValue::Null).unwrap();
        assert!(target.is_file());
        clear_record(&path);
        assert!(!target.exists());
        fs::remove_dir_all(root).unwrap();
    }
}
