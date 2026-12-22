//! `stellar cache status|rebuild [--discard-cache-edits]|gc|migrate [--convert] <프로젝트>`(ADR-0122, ADR-0131, ADR-0152)와
//! `stellar cache clean-journal <프로젝트> [--all | <거래 ID>...]`(ADR-0152 결정 5). 동작은 `stellar_ops::git_cache`가
//! 합니다.

use crate::exit::ExitStatus;
use crate::json::JsonValue;
use crate::output::{CliError, Success};
use stellar_ops::git_cache::{
    self, CacheCommandError, CacheEdits, CacheError, GcReport, JournalCleanup, LegacyConversion,
    Rebuild, RecoveredTransaction, RecoveryOutcome,
};

const USAGE: &str =
    "cache status|rebuild [--discard-cache-edits]|gc|migrate [--convert] <프로젝트> | cache clean-journal <프로젝트> [--all | <거래 ID>...]";

fn count(n: usize) -> JsonValue {
    JsonValue::int(i64::try_from(n).unwrap_or(i64::MAX))
}

/// cache 다시 만들기 결과 JSON. `cache rebuild`와 cache를 다시 만드는 다른 명령(`asset gc` 등)이 같은 모양을 씁니다.
pub(crate) fn rebuild_json(rebuild: Rebuild) -> JsonValue {
    match rebuild {
        Rebuild::Fresh => JsonValue::string("fresh"),
        Rebuild::NoTextSource => JsonValue::string("no-text-source"),
        Rebuild::Rebuilt {
            generation,
            manifest,
        } => JsonValue::object(vec![
            (
                "generation",
                JsonValue::int(i64::try_from(generation).unwrap_or(i64::MAX)),
            ),
            ("manifest", JsonValue::string(manifest.to_string())),
        ]),
        // cache가 원본보다 앞서 current generation을 그대로 두고 손상 chunk만 다시 씀(ADR-0152 결정 2).
        Rebuild::Repaired {
            generation,
            manifest,
            chunks,
        } => JsonValue::object(vec![
            (
                "generation",
                JsonValue::int(i64::try_from(generation).unwrap_or(i64::MAX)),
            ),
            ("manifest", JsonValue::string(manifest.to_string())),
            ("repaired_chunks", count(chunks)),
        ]),
        // 읽을 수 없던 current pointer를 cache에만 있는 편집을 담은 가장 새 generation으로 되돌림(ADR-0152 결정 1·2).
        Rebuild::Restored {
            generation,
            manifest,
            chunks,
        } => JsonValue::object(vec![
            (
                "generation",
                JsonValue::int(i64::try_from(generation).unwrap_or(i64::MAX)),
            ),
            ("manifest", JsonValue::string(manifest.to_string())),
            ("restored_current", JsonValue::Bool(true)),
            ("repaired_chunks", count(chunks)),
        ]),
    }
}

fn gc_json(gc: &GcReport) -> JsonValue {
    JsonValue::object(vec![
        ("retained", count(gc.retained.len())),
        ("deleted", count(gc.deleted)),
        ("kept_in_grace", count(gc.kept_in_grace)),
        ("carry_over", count(gc.carry_over.len())),
        ("quarantine_deleted", count(gc.quarantine_deleted)),
    ])
}

fn strings(values: &[String]) -> JsonValue {
    JsonValue::Array(
        values
            .iter()
            .map(|v| JsonValue::string(v.clone()))
            .collect(),
    )
}

fn recovery_json(transaction: &RecoveredTransaction) -> JsonValue {
    let (outcome, conflicts): (&str, &[String]) = match &transaction.outcome {
        RecoveryOutcome::Discarded => ("discarded", &[]),
        RecoveryOutcome::RolledBack => ("rolled-back", &[]),
        RecoveryOutcome::RolledForward => ("rolled-forward", &[]),
        RecoveryOutcome::Quarantined { conflicts } => ("quarantined", conflicts),
        RecoveryOutcome::Unreadable => ("unreadable", &[]),
    };
    JsonValue::object(vec![
        ("id", JsonValue::string(transaction.id.clone())),
        ("outcome", JsonValue::string(outcome)),
        ("conflicts", strings(conflicts)),
    ])
}

fn conversion_json(converted: Option<&LegacyConversion>) -> JsonValue {
    match converted {
        None => JsonValue::Null,
        Some(converted) => JsonValue::object(vec![
            (
                "manifest",
                JsonValue::string(converted.manifest.to_string()),
            ),
            ("documents", count(converted.documents)),
            ("components", count(converted.components)),
            ("written", count(converted.written)),
        ]),
    }
}

/// 인자를 `(작업, 선택 flag 여부, 프로젝트)`로 읽습니다. flag는 `migrate`의 `--convert`와 `rebuild`의
/// `--discard-cache-edits`만 받습니다.
fn parse(args: &[String]) -> Option<(&str, bool, &String)> {
    match args {
        [operation, project] if !project.starts_with("--") => {
            Some((operation.as_str(), false, project))
        }
        [operation, flag, project]
            if (operation == "migrate" && flag == "--convert")
                || (operation == "rebuild" && flag == "--discard-cache-edits") =>
        {
            Some((operation.as_str(), true, project))
        }
        _ => None,
    }
}

/// `clean-journal <프로젝트> [--all | <거래 ID>...]`의 지울 것.
fn parse_cleanup(rest: &[String]) -> Option<JournalCleanup> {
    match rest {
        [] => Some(JournalCleanup::List),
        [all] if all == "--all" => Some(JournalCleanup::All),
        ids if ids.iter().all(|id| !id.starts_with('-')) => {
            Some(JournalCleanup::Remove(ids.to_vec()))
        }
        _ => None,
    }
}

/// Exit status and code of a command error, shared by every subcommand.
fn command_error(error: CacheCommandError, project: &str) -> CliError {
    let message = error.to_string();
    match error {
        CacheCommandError::Lock(e) => crate::project_cmds::lock_error(&e),
        CacheCommandError::Path(kind) => {
            CliError::new(ExitStatus::from_io_kind(kind), "path", message)
        }
        // Nothing is written, to keep edits that exist only in the cache. The user can choose `--discard-cache-edits`.
        CacheCommandError::Cache(CacheError::CacheAhead(_)) => {
            CliError::new(ExitStatus::DataErr, "cache-ahead", message)
        }
        CacheCommandError::Observe(_) | CacheCommandError::Cache(_) => {
            CliError::new(ExitStatus::Failure, "cache-error", message)
        }
    }
    .with_context(project)
}

/// `cache` 명령을 실행합니다.
pub fn run(args: &[String]) -> Result<Success, CliError> {
    let usage = || CliError::usage(USAGE);
    if let [operation, project, rest @ ..] = args {
        if operation == "clean-journal" && !project.starts_with("--") {
            let cleanup = parse_cleanup(rest).ok_or_else(usage)?;
            let report = git_cache::clean_journal(std::path::Path::new(project), &cleanup)
                .map_err(|error| command_error(error, project))?;
            return Ok(Success {
                result: JsonValue::object(vec![
                    ("operation", JsonValue::string("clean-journal")),
                    ("quarantined", strings(&report.quarantined)),
                    ("removed", strings(&report.removed)),
                ]),
                diagnostics: Vec::new(),
            });
        }
    }
    let (operation, convert, project) = parse(args).ok_or_else(usage)?;
    let root = std::path::Path::new(project);
    let fail = |error: CacheCommandError| command_error(error, project);
    let lock = || -> Result<stellar_ops::lock::LockPolicy, CliError> {
        Ok(stellar_ops::lock::LockPolicy::Required {
            dir: stellar_ops::lock::default_lock_dir()
                .map_err(|e| crate::project_cmds::lock_error(&e))?,
        })
    };
    let result = match operation {
        "status" => {
            let status = git_cache::status(root).map_err(fail)?;
            JsonValue::object(vec![
                ("operation", JsonValue::string("status")),
                ("location", JsonValue::string(status.location)),
                ("plan", JsonValue::string(status.plan)),
                ("text_source", JsonValue::Bool(status.text_source)),
                (
                    "current",
                    JsonValue::opt_string(status.current.map(|h| h.to_string()).as_deref()),
                ),
                ("generations", count(status.generations)),
                ("legacy_moved", count(status.migrated.moved.moved)),
                (
                    "cache_damage",
                    JsonValue::opt_string(status.cache_damage.as_deref()),
                ),
                (
                    "cache_edits_unknown",
                    JsonValue::Bool(status.cache_edits_unknown),
                ),
                (
                    "superseded_generation",
                    status.superseded_generation.map_or(JsonValue::Null, |n| {
                        JsonValue::int(i64::try_from(n).unwrap_or(i64::MAX))
                    }),
                ),
                ("cache_quarantine", count(status.cache_quarantine)),
                ("journal_quarantine", strings(&status.journal_quarantine)),
                (
                    "recovered",
                    JsonValue::Array(status.recovered.iter().map(recovery_json).collect()),
                ),
            ])
        }
        "rebuild" => {
            let edits = if convert {
                CacheEdits::Discard
            } else {
                CacheEdits::Keep
            };
            // 다시 만들기가 버리는 cache 편집을 결과에도 알립니다(ADR-0152 개정): 원본과 함께 움직여 덮인 generation,
            // 그리고 cache에만 있는 편집이 있는지 판단할 수 없었는지. 관찰은 다시 만들기 전 상태입니다.
            let before = git_cache::status(root).ok();
            let rebuilt = git_cache::rebuild_with(root, &lock()?, edits).map_err(fail)?;
            JsonValue::object(vec![
                ("operation", JsonValue::string("rebuild")),
                ("rebuild", rebuild_json(rebuilt)),
                (
                    "superseded_generation",
                    before
                        .as_ref()
                        .and_then(|status| status.superseded_generation)
                        .map_or(JsonValue::Null, |n| {
                            JsonValue::int(i64::try_from(n).unwrap_or(i64::MAX))
                        }),
                ),
                (
                    "cache_edits_unknown",
                    JsonValue::Bool(before.is_some_and(|status| status.cache_edits_unknown)),
                ),
            ])
        }
        "gc" => {
            let report =
                git_cache::gc(root, &lock()?, std::time::SystemTime::now()).map_err(fail)?;
            JsonValue::object(vec![
                ("operation", JsonValue::string("gc")),
                ("gc", gc_json(&report)),
            ])
        }
        "migrate" => {
            let report =
                git_cache::migrate_with(root, &lock()?, std::time::SystemTime::now(), convert)
                    .map_err(fail)?;
            JsonValue::object(vec![
                ("operation", JsonValue::string("migrate")),
                ("legacy_moved", count(report.layout.moved.moved)),
                (
                    "converted",
                    conversion_json(report.layout.converted.as_ref()),
                ),
                (
                    "untracked",
                    match &report.untracked {
                        Ok(paths) => JsonValue::Array(
                            paths.iter().map(|p| JsonValue::string(p.clone())).collect(),
                        ),
                        Err(_) => JsonValue::Null,
                    },
                ),
                (
                    "git",
                    JsonValue::opt_string(report.untracked.as_ref().err().map(String::as_str)),
                ),
                ("rebuild", rebuild_json(report.rebuilt)),
                ("gc", gc_json(&report.gc)),
            ])
        }
        _ => return Err(usage()),
    };
    Ok(Success {
        result,
        diagnostics: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convert_flag_is_only_for_migrate() {
        let args = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert!(matches!(
            parse(&args(&["migrate", "--convert", "p"])),
            Some(("migrate", true, _))
        ));
        assert!(matches!(
            parse(&args(&["migrate", "p"])),
            Some(("migrate", false, _))
        ));
        assert!(parse(&args(&["status", "--convert", "p"])).is_none());
        assert!(parse(&args(&["migrate", "--convert"])).is_none());
        assert!(parse(&args(&["migrate", "p", "--convert"])).is_none());
    }
}
