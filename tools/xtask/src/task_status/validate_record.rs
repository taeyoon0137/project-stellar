//! 단일 레코드 검증 (I.2.6).
//!
//! 한 `TaskStatusRecord`의 필수값·nullable·형식 규칙만 검사합니다.
//! 다른 레코드 존재 여부, 상태별 증거 규칙, 선행 graph는 검사하지 않습니다.

use crate::task_status::model::TaskStatusRecord;

/// 레코드 단위 검증 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordError {
    pub code: &'static str,
    pub message: String,
}

impl RecordError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        RecordError {
            code,
            message: message.into(),
        }
    }
}

/// 레코드를 검증하고 발견된 모든 오류를 반환합니다(빈 Vec = 통과).
pub fn validate_record(record: &TaskStatusRecord) -> Vec<RecordError> {
    let mut errors = Vec::new();

    if record.title.trim().is_empty() {
        errors.push(RecordError::new(
            "empty-title",
            format!("{}: title이 비어 있습니다", record.id),
        ));
    }

    if record.required_environments.is_empty() {
        errors.push(RecordError::new(
            "empty-required-environments",
            format!("{}: required_environments가 비어 있습니다", record.id),
        ));
    } else {
        let mut seen = Vec::new();
        for env in &record.required_environments {
            if seen.contains(env) {
                errors.push(RecordError::new(
                    "duplicate-environment",
                    format!("{}: 중복 환경 {}", record.id, env.as_str()),
                ));
            } else {
                seen.push(*env);
            }
        }
    }

    if let Some(report) = &record.report {
        if !is_valid_relative_path(report) {
            errors.push(RecordError::new(
                "invalid-report-path",
                format!("{}: 잘못된 report 상대 경로: {report}", record.id),
            ));
        }
    }

    if let Some(commit) = &record.commit {
        if !is_valid_commit_sha(commit) {
            errors.push(RecordError::new(
                "invalid-commit-sha",
                format!("{}: 잘못된 commit SHA: {commit}", record.id),
            ));
        }
    }

    errors
}

/// 상대 경로 규칙: 비어 있지 않고, 절대 경로가 아니며, `..`·빈 segment가 없어야 합니다.
fn is_valid_relative_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && path
            .split('/')
            .all(|segment| segment != ".." && !segment.is_empty())
}

/// git SHA 형식: 7~40자의 16진수.
fn is_valid_commit_sha(sha: &str) -> bool {
    (7..=40).contains(&sha.len()) && sha.bytes().all(|b| b.is_ascii_hexdigit())
}
