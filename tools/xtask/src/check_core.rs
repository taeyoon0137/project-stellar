//! `cargo xtask check-core` (II.1.6).
//!
//! 먼저 기준 커밋 대비 정책 검사(사용자 결정 D9: ADR 보호 경로, 커밋 제목)를 하고, 전체 workspace fmt → clippy →
//! test → doc test를 고정 순서로 실행해 첫 실패에서 중단합니다. 명령별 로그를 `target/xtask-logs/<step>.log`에
//! 저장합니다. Phase I의 xtask-only 부트스트랩 검사와 이름·동작을 혼합하지 않습니다. CI에는 넣지 않습니다(제품
//! 검사는 로컬).
//!
//! Use the merge base of HEAD and `STELLAR_CHECK_BASE` when set. Otherwise try `origin/develop`,
//! `origin/main`, then the current branch's upstream. Apply the `validate-adr` rules to changed paths
//! (including uncommitted and untracked files) and the `validate-commit-message --work` rules to new commits.
//!
//! 시험 단계(`test`·`doc-test`)는 전·후로 사용자 실제 데이터의 Stellar 폴더(잠금·lease·복구본·신뢰 목록)의 항목 수와
//! 최신 수정 시각을 비교해, 바뀌었으면 실패합니다(ADR-0028 개정 2026-11-30). 시험은 cargo 설정이 준 시험 전용 위치
//! (`STELLAR_USER_DATA_DIR`)만 써야 합니다. 비교는 metadata만 보고 파일 내용은 읽지 않습니다.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use stellar_ops::lock::APP_DATA_DIR;
use stellar_project::trust_store::{user_data_base_from, USER_DATA_DIR_ENV};

use crate::adr_policy::{check_adr_policy, is_adr};
use crate::commit_message::{validate_commit_subject, validate_work_subject};

/// check-core 단계 정의.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckStep {
    pub name: &'static str,
    pub args: &'static [&'static str],
}

/// 고정 실행 순서.
pub const STEPS: [CheckStep; 4] = [
    CheckStep {
        name: "fmt",
        args: &["fmt", "--all", "--", "--check"],
    },
    CheckStep {
        name: "clippy",
        args: &[
            "clippy",
            "--workspace",
            "--all-targets",
            "--locked",
            "--",
            "-D",
            "warnings",
        ],
    },
    CheckStep {
        name: "test",
        args: &["test", "--workspace", "--locked"],
    },
    CheckStep {
        name: "doc-test",
        args: &["test", "--workspace", "--doc", "--locked"],
    },
];

/// 전·후로 사용자 실제 데이터 폴더를 비교하는 단계.
pub const USER_DATA_WATCHED_STEPS: [&str; 2] = ["test", "doc-test"];

/// 사용자 실제 데이터의 Stellar 폴더 아래 비교할 폴더(빈 문자열은 그 폴더 자신). 저장 잠금(XXIV.4.5), 에이전트 lease
/// 조정(ADR-0093), 복구본(ADR-0028), 신뢰 목록(XVI.7.2)입니다.
pub const USER_DATA_WATCHED_DIRS: [&str; 5] =
    ["", "locks", "locks/agent-leases", "recovery", "trust"];

/// 폴더 하나의 항목 수와 최신 수정 시각(폴더 자신과 직계 항목 가운데 가장 늦은 값). 직계 항목의 수정 시각은 그 아래
/// 항목이 생기거나 지워져도 바뀌므로(복구본 identity 폴더, lease key 폴더) 한 단계 아래 변화도 잡습니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirStamp {
    pub entries: usize,
    pub latest: Option<SystemTime>,
}

/// 제품이 [`USER_DATA_DIR_ENV`] 없이 쓰는 사용자 실제 데이터의 Stellar 폴더. xtask는 cargo가 띄워 시험 전용 값을 받으므로,
/// 제품과 같은 판정 함수에 그 변수만 뺀 환경을 넘깁니다(경로를 따로 조합하지 않음).
pub fn real_app_data_dir() -> Option<PathBuf> {
    user_data_base_from(|key| {
        (key != USER_DATA_DIR_ENV)
            .then(|| std::env::var_os(key))
            .flatten()
    })
    .map(|base| base.join(APP_DATA_DIR))
}

/// 폴더 하나의 [`DirStamp`]. 이름 목록과 metadata만 읽고 파일 내용은 읽지 않으며 symlink를 따라가지 않습니다. 없는
/// 폴더는 항목 0개, 시각 없음입니다.
pub fn dir_stamp(dir: &Path) -> DirStamp {
    let mut latest = std::fs::symlink_metadata(dir)
        .and_then(|m| m.modified())
        .ok();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return DirStamp { entries: 0, latest };
    };
    let mut count = 0;
    for entry in entries.flatten() {
        count += 1;
        // `DirEntry::metadata`는 symlink를 따라가지 않습니다.
        latest = latest.max(entry.metadata().and_then(|m| m.modified()).ok());
    }
    DirStamp {
        entries: count,
        latest,
    }
}

/// [`USER_DATA_WATCHED_DIRS`] 순서의 [`DirStamp`] 목록.
pub fn user_data_stamps(app_data: &Path) -> Vec<DirStamp> {
    USER_DATA_WATCHED_DIRS
        .iter()
        .map(|sub| dir_stamp(&app_data.join(sub)))
        .collect()
}

/// 전·후 [`user_data_stamps`]를 비교합니다(순수 로직, 테스트용). 항목 수가 다르거나 최신 수정 시각이 늘어난 폴더마다
/// 한 줄이고, 빈 Vec이면 바뀌지 않았습니다.
pub fn user_data_changes(before: &[DirStamp], after: &[DirStamp]) -> Vec<String> {
    USER_DATA_WATCHED_DIRS
        .iter()
        .zip(before.iter().zip(after))
        .filter(|(_, (b, a))| a.entries != b.entries || a.latest > b.latest)
        .map(|(sub, (b, a))| {
            let name = if sub.is_empty() { "." } else { sub };
            let touched = if a.latest > b.latest {
                ", 수정 시각 늘어남"
            } else {
                ""
            };
            format!("{name}: 항목 {} → {}{touched}", b.entries, a.entries)
        })
        .collect()
}

/// check-core 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckCoreError {
    /// 입력/실행 불가(70) 또는 검사 실패(65).
    pub code: i32,
    pub message: String,
}

/// 단계를 순서대로 실행하고 첫 실패에서 멈춥니다(순수 로직, 테스트용).
///
/// `exec`는 각 단계를 실행해 성공 여부를 반환합니다. 실패 시 그 단계 이름을 반환합니다.
pub fn run_steps<F>(steps: &[CheckStep], mut exec: F) -> Result<(), &'static str>
where
    F: FnMut(&CheckStep) -> bool,
{
    for step in steps {
        if !exec(step) {
            return Err(step.name);
        }
    }
    Ok(())
}

/// 기준 커밋 대비 정책 위반 목록(순수 로직, 테스트용). 빈 Vec이면 통과입니다.
pub fn policy_problems(changed_paths: &[&str], subjects: &[&str]) -> Vec<String> {
    policy_problems_with(changed_paths, subjects, validate_commit_subject)
}

fn policy_problems_with(
    changed_paths: &[&str],
    subjects: &[&str],
    validate: fn(&str) -> Option<&'static str>,
) -> Vec<String> {
    let mut problems: Vec<String> = check_adr_policy(changed_paths)
        .into_iter()
        .map(|error| format!("{}: {}", error.code, error.message))
        .collect();
    for subject in subjects {
        if let Some(code) = validate(subject) {
            problems.push(format!("커밋 제목 {code}: {subject}"));
        }
    }
    problems
}

fn git(repo_root: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .current_dir(repo_root)
        .args(args)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// 기준 커밋 뒤에 바뀐 경로(커밋하지 않은 파일 포함)입니다. 이름을 바꾼 파일은 옛 경로도 넣고, 지운 ADR은 변경을
/// 설명하지 못하므로 뺍니다. git이 실패하면 `None`입니다.
fn changed_paths(repo_root: &Path, base: &str) -> Option<Vec<String>> {
    let raw = ["-c", "core.quotePath=false"];
    let diff = |extra: &[&str]| {
        let args = [
            &raw[..],
            &["diff", "--no-renames", "--name-only"],
            extra,
            &[base],
        ]
        .concat();
        git(repo_root, &args)
    };
    let deleted = diff(&["--diff-filter=D"])?;
    let deleted: Vec<&str> = deleted.lines().filter(|path| is_adr(path)).collect();
    let untracked = [&raw[..], &["ls-files", "--others", "--exclude-standard"]].concat();
    let untracked = git(repo_root, &untracked)?;
    Some(
        diff(&[])?
            .lines()
            .filter(|path| !deleted.contains(path))
            .chain(untracked.lines())
            .map(str::to_string)
            .collect(),
    )
}

/// 기준 커밋(merge-base)을 정합니다(모듈 문서).
fn base_commit(repo_root: &Path) -> Result<String, CheckCoreError> {
    let requested = std::env::var("STELLAR_CHECK_BASE").ok();
    // During adoption, released commits can predate the new work policy and be ahead of develop.
    if requested.is_none()
        && git(
            repo_root,
            &[
                "merge-base",
                "--is-ancestor",
                "origin/develop",
                "origin/main",
            ],
        )
        .is_some()
        && git(
            repo_root,
            &["merge-base", "--is-ancestor", "origin/main", "HEAD"],
        )
        .is_some()
    {
        if let Some(release) = git(repo_root, &["rev-parse", "origin/main"]) {
            return Ok(release.trim().to_owned());
        }
    }
    let candidates = requested.iter().map(String::as_str).chain([
        "origin/develop",
        "origin/main",
        "@{upstream}",
    ]);
    for candidate in candidates {
        if let Some(base) = git(repo_root, &["merge-base", "HEAD", candidate]) {
            return Ok(base.trim().to_owned());
        }
        if requested.as_deref() == Some(candidate) {
            return Err(CheckCoreError {
                code: 70,
                message: format!(
                    "STELLAR_CHECK_BASE {candidate}와 HEAD의 merge-base를 찾지 못했습니다"
                ),
            });
        }
    }
    Err(CheckCoreError {
        code: 70,
        message:
            "No merge base with origin/develop, origin/main or upstream. Set STELLAR_CHECK_BASE."
                .into(),
    })
}

/// 기준 커밋 대비 ADR 보호 경로·커밋 제목 검사(사용자 결정 D9).
pub fn run_policy_checks(repo_root: &Path) -> Result<(), CheckCoreError> {
    let base = base_commit(repo_root)?;
    let internal = |what: &str| CheckCoreError {
        code: 70,
        message: format!("git {what}을 읽지 못했습니다"),
    };
    let changed = changed_paths(repo_root, &base).ok_or_else(|| internal("diff"))?;
    let log = git(repo_root, &["log", "--format=%s", &format!("{base}..HEAD")])
        .ok_or_else(|| internal("log"))?;
    let changed: Vec<&str> = changed.iter().map(String::as_str).collect();
    let subjects: Vec<&str> = log.lines().collect();
    let mut problems = policy_problems_with(&changed, &subjects, validate_work_subject);
    let merges = git(
        repo_root,
        &[
            "rev-list",
            "--merges",
            "--max-count=1",
            &format!("{base}..HEAD"),
        ],
    )
    .ok_or_else(|| internal("rev-list"))?;
    if !merges.trim().is_empty() {
        problems.push("Work branches must have linear history.".into());
    }
    if problems.is_empty() {
        return Ok(());
    }
    Err(CheckCoreError {
        code: 65,
        message: format!(
            "기준 커밋 {base} 대비 정책 위반:\n  {}",
            problems.join("\n  ")
        ),
    })
}

/// 실제 cargo 명령으로 check-core를 실행합니다. 정책 검사가 먼저입니다.
pub fn run_check_core(repo_root: &Path) -> Result<(), CheckCoreError> {
    run_policy_checks(repo_root)?;
    let log_dir = repo_root.join("target/xtask-logs");
    std::fs::create_dir_all(&log_dir).map_err(|e| CheckCoreError {
        code: 70,
        message: format!("로그 디렉터리 생성 실패: {e}"),
    })?;

    let real_user_data = real_app_data_dir();
    let mut spawn_error: Option<String> = None;
    let mut user_data_problem: Option<String> = None;
    let result = run_steps(&STEPS, |step| {
        let watched = real_user_data
            .as_deref()
            .filter(|_| USER_DATA_WATCHED_STEPS.contains(&step.name));
        let before = watched.map(user_data_stamps);
        match Command::new("cargo")
            .current_dir(repo_root)
            .args(step.args)
            .output()
        {
            Ok(output) => {
                let mut log = output.stdout.clone();
                log.extend_from_slice(&output.stderr);
                let _ = std::fs::write(log_dir.join(format!("{}.log", step.name)), &log);
                if !output.status.success() {
                    return false;
                }
                let (Some(dir), Some(before)) = (watched, before) else {
                    return true;
                };
                let changes = user_data_changes(&before, &user_data_stamps(dir));
                if changes.is_empty() {
                    return true;
                }
                user_data_problem = Some(format!(
                    "check-core 단계 {}가 사용자 실제 데이터 폴더 {}를 바꿨습니다(항목 수·수정 시각만 비교):\n  {}\n  \
                     시험은 {USER_DATA_DIR_ENV}(cargo 설정의 target/test-user-data)만 써야 합니다. 같은 시간에 Stellar 앱이나 \
                     시험 전용 위치 설정이 없는 다른 checkout의 시험이 그 폴더를 썼어도 바뀌므로, 그것이 끝난 뒤 다시 실행하세요",
                    step.name,
                    dir.display(),
                    changes.join("\n  ")
                ));
                false
            }
            Err(e) => {
                spawn_error = Some(format!("{}: {e}", step.name));
                false
            }
        }
    });

    match result {
        Ok(()) => Ok(()),
        Err(step_name) => {
            if let Some(message) = spawn_error {
                Err(CheckCoreError { code: 70, message })
            } else if let Some(message) = user_data_problem {
                Err(CheckCoreError { code: 65, message })
            } else {
                Err(CheckCoreError {
                    code: 65,
                    message: format!("check-core 단계 실패: {step_name} (로그: target/xtask-logs/{step_name}.log)"),
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_in_fixed_order() {
        let names: Vec<&str> = STEPS.iter().map(|s| s.name).collect();
        assert_eq!(names, ["fmt", "clippy", "test", "doc-test"]);
    }

    #[test]
    fn policy_checks_use_the_adr_and_commit_subject_rules() {
        assert!(policy_problems(&["docs/x.md"], &["Docs: 문서 고침"]).is_empty());
        assert!(policy_problems(
            &["crates/storage/src/x.rs", "docs/adr/ADR-0061-x.md"],
            &["Fix: 저장 고침"]
        )
        .is_empty());
        let problems = policy_problems(&["crates/ffi/src/lib.rs"], &["fix: 소문자", "Docs: 정상"]);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].starts_with("missing-adr"));
        assert!(problems[1].contains("fix: 소문자"));
    }

    #[test]
    fn changed_paths_keep_renamed_and_non_ascii_files_and_drop_deleted_adrs() {
        let dir = std::env::temp_dir().join(format!("stellar-xtask-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let write = |path: &str, text: &str| {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let run = |args: &[&str]| git(&dir, args).unwrap_or_else(|| panic!("git {args:?}"));
        let commit = || {
            run(&["add", "-A"]);
            let identity = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
            let hooks = [
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgsign=false",
            ];
            run(&[&identity[..], &hooks, &["commit", "-qm", "x"]].concat());
            run(&["rev-parse", "HEAD"]).trim().to_string()
        };
        write("crates/storage/a.rs", "same content\n");
        write("docs/adr/ADR-0001-x.md", "old decision\n");
        run(&["init", "-q"]);
        let base = commit();
        write("crates/other/a.rs", "same content\n");
        std::fs::remove_file(dir.join("crates/storage/a.rs")).unwrap();
        std::fs::remove_file(dir.join("docs/adr/ADR-0001-x.md")).unwrap();
        commit();
        write("crates/ffi/한글.rs", "x\n");

        let changed = changed_paths(&dir, &base).unwrap();
        assert_eq!(
            changed,
            [
                "crates/other/a.rs",
                "crates/storage/a.rs",
                "crates/ffi/한글.rs"
            ]
        );
        let changed: Vec<&str> = changed.iter().map(String::as_str).collect();
        assert_eq!(check_adr_policy(&changed).len(), 1);
        assert_eq!(changed_paths(&dir, "does-not-exist"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stops_at_first_failure() {
        let mut executed = Vec::new();
        let result = run_steps(&STEPS, |step| {
            executed.push(step.name);
            step.name != "clippy" // clippy에서 실패
        });
        assert_eq!(result, Err("clippy"));
        // clippy 이후(test, doc-test)는 실행되지 않아야 함.
        assert_eq!(executed, ["fmt", "clippy"]);
    }

    #[test]
    fn real_user_data_dir_ignores_the_test_only_override() {
        // cargo로 띄운 시험이라 시험 전용 값이 있습니다. 실제 위치는 그 값을 빼고 같은 판정 함수로 구합니다(폴더는 읽지 않음).
        let configured = std::env::var_os(USER_DATA_DIR_ENV).map(PathBuf::from);
        let real = real_app_data_dir();
        if let (Some(configured), Some(real)) = (configured, real) {
            assert!(real.ends_with(APP_DATA_DIR));
            assert!(!real.starts_with(&configured), "{real:?}");
        }
    }

    #[test]
    fn user_data_comparison_reports_new_entries_and_newer_times() {
        let dir =
            std::env::temp_dir().join(format!("xtask-check-core-user-data-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let before = user_data_stamps(&dir);
        assert!(before.iter().all(|s| s.entries == 0 && s.latest.is_none()));
        assert!(user_data_changes(&before, &before).is_empty());

        std::fs::create_dir_all(dir.join("locks/agent-leases/key")).unwrap();
        std::fs::write(dir.join("locks/a.lock"), b"").unwrap();
        let after = user_data_stamps(&dir);
        let changes = user_data_changes(&before, &after);
        assert!(
            changes.iter().any(|c| c.starts_with(".: 항목 0 → 1")),
            "{changes:?}"
        );
        assert!(
            changes.iter().any(|c| c.starts_with("locks: 항목 0 → 2")),
            "{changes:?}"
        );
        assert!(
            changes
                .iter()
                .any(|c| c.starts_with("locks/agent-leases: 항목 0 → 1")),
            "{changes:?}"
        );
        assert!(
            !changes.iter().any(|c| c.starts_with("recovery")),
            "{changes:?}"
        );
        assert!(user_data_changes(&after, &user_data_stamps(&dir)).is_empty());

        // 항목 수가 같아도 수정 시각이 늘면 바뀐 것입니다.
        let later = DirStamp {
            entries: after[4].entries,
            latest: Some(SystemTime::now() + std::time::Duration::from_secs(60)),
        };
        let mut touched = after.clone();
        touched[4] = later;
        assert_eq!(
            user_data_changes(&after, &touched),
            ["trust: 항목 0 → 0, 수정 시각 늘어남"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn runs_all_steps_on_success() {
        let mut executed = Vec::new();
        let result = run_steps(&STEPS, |step| {
            executed.push(step.name);
            true
        });
        assert_eq!(result, Ok(()));
        assert_eq!(executed.len(), 4);
    }
}
