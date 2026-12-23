//! 두 source의 비교 기준 — `git merge-base` (XXIII.1.2).
//!
//! 두 [`ResolvedSource`]의 이력 기준 commit에 공통 이력이 있으면 시스템 Git
//! `git merge-base --all <a> <b>`로 base를 구합니다. Stellar가 commit graph를 직접 순회하지 않습니다.
//!
//! | 결과 | 의미 |
//! |---|---|
//! | [`ComparisonMode::ThreeWay`] | merge base가 하나 — 3-way 비교 |
//! | [`ComparisonMode::CrissCross`] | merge base가 둘 이상(criss-cross) — 단일 base를 고르지 않고 명시 |
//! | [`ComparisonMode::TwoWay`] | 공통 이력 없음(`merge-base` 종료 코드 1) 또는 한쪽에 commit 없음 |
//!
//! base 후보는 정렬·중복 제거한 object ID 목록입니다. 종료 코드 0·1 외는 Git 실패로 보존합니다.

use std::path::Path;

use super::source::ResolvedSource;
use crate::object::ObjectId;
use crate::ops::{failure_of, GitOpError, ParseFailure};
use crate::runner::argv;
use crate::trust::GatedGitRunner;

const COMMAND: &str = "merge-base --all";

/// 2-way 비교인 이유.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TwoWayReason {
    /// 두 commit에 공통 조상이 없음.
    NoCommonHistory,
    /// 한쪽 또는 양쪽 source에 이력 기준 commit이 없음(unborn HEAD의 index·작업 트리).
    MissingHistory,
}

/// 두 source의 비교 방식.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComparisonMode {
    /// merge base 하나로 3-way 비교.
    ThreeWay {
        /// merge base commit.
        base: ObjectId,
    },
    /// merge base가 여럿(criss-cross). 단일 base를 고르지 않습니다.
    CrissCross {
        /// base 후보(정렬).
        bases: Vec<ObjectId>,
    },
    /// 공통 base 없이 2-way 비교.
    TwoWay {
        /// 이유.
        reason: TwoWayReason,
    },
}

impl ComparisonMode {
    /// 단일 base(3-way일 때만).
    pub fn base(&self) -> Option<&ObjectId> {
        match self {
            ComparisonMode::ThreeWay { base } => Some(base),
            _ => None,
        }
    }
}

/// `merge-base --all` stdout(줄마다 object ID)을 해석합니다(정렬·중복 제거).
pub fn parse_merge_bases(stdout: &[u8]) -> Result<Vec<ObjectId>, ParseFailure> {
    let body = stdout
        .strip_suffix(b"\n")
        .ok_or_else(|| ParseFailure::new(COMMAND, "LF로 끝나지 않음", stdout))?;
    let mut bases = Vec::new();
    for line in body.split(|b| *b == b'\n') {
        bases.push(
            ObjectId::from_hex_bytes(line)
                .ok_or_else(|| ParseFailure::new(COMMAND, "object ID 아님", line))?,
        );
    }
    bases.sort();
    bases.dedup();
    Ok(bases)
}

/// 두 commit의 비교 방식을 구합니다(`cwd`: 같은 저장소의 worktree).
pub fn comparison_mode_for_commits(
    git: &GatedGitRunner,
    cwd: &Path,
    a: &ObjectId,
    b: &ObjectId,
) -> Result<ComparisonMode, GitOpError> {
    let output = git.run(
        &argv([
            "merge-base",
            "--all",
            "--end-of-options",
            a.as_str(),
            b.as_str(),
        ]),
        cwd,
    )?;
    match output.exit_code {
        Some(0) => {
            let mut bases = parse_merge_bases(&output.stdout)?;
            if bases.len() == 1 {
                Ok(ComparisonMode::ThreeWay {
                    base: bases.remove(0),
                })
            } else {
                Ok(ComparisonMode::CrissCross { bases })
            }
        }
        Some(1) if output.stdout.is_empty() => Ok(ComparisonMode::TwoWay {
            reason: TwoWayReason::NoCommonHistory,
        }),
        _ => Err(GitOpError::Git(failure_of(output))),
    }
}

/// 두 source의 비교 방식을 구합니다. 한쪽이라도 이력 기준 commit이 없으면 Git을 실행하지 않고
/// [`TwoWayReason::MissingHistory`]입니다.
pub fn comparison_mode(
    git: &GatedGitRunner,
    cwd: &Path,
    a: &ResolvedSource,
    b: &ResolvedSource,
) -> Result<ComparisonMode, GitOpError> {
    match (&a.commit, &b.commit) {
        (Some(a), Some(b)) => comparison_mode_for_commits(git, cwd, a, b),
        _ => Ok(ComparisonMode::TwoWay {
            reason: TwoWayReason::MissingHistory,
        }),
    }
}
