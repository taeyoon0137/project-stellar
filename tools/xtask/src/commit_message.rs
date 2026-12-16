//! Subject checks for new work and historical WBS records.

use crate::task_status::wbs_id::WbsId;

/// Work types shared with the Git hooks.
pub const MAINTENANCE_PREFIXES: [&str; 6] = ["Feat", "Docs", "Refactor", "Fix", "Chore", "Test"];

/// Work branches use an English, capitalized summary with printable ASCII characters.
pub fn validate_work_subject(subject: &str) -> Option<&'static str> {
    let Some((prefix, summary)) = subject.split_once(": ") else {
        return Some("bad-separator");
    };
    if !MAINTENANCE_PREFIXES.contains(&prefix) {
        return Some("unknown-prefix");
    }
    if !summary.starts_with(|c: char| c.is_ascii_uppercase())
        || !summary.bytes().all(|b| (b' '..=b'~').contains(&b))
        || summary.ends_with(' ')
    {
        return Some("invalid-work-title");
    }
    None
}

/// Accept the older subject formats when reading historical records.
pub fn validate_commit_subject(subject: &str) -> Option<&'static str> {
    if subject.starts_with("Revert \"") && subject.ends_with('"') {
        return None;
    }
    if let Some(rest) = subject.strip_prefix("Task(") {
        return validate_task_subject(rest);
    }
    for prefix in MAINTENANCE_PREFIXES {
        if let Some(after) = subject.strip_prefix(prefix) {
            if let Some(after_colon) = after.strip_prefix(':') {
                return validate_title(after_colon);
            }
        }
    }
    Some("unknown-prefix")
}

/// `Task(` 뒤의 `<WBS-ID>): <제목>`을 검증합니다.
fn validate_task_subject(rest: &str) -> Option<&'static str> {
    let Some(close) = rest.find(')') else {
        return Some("malformed-id");
    };
    if WbsId::parse(&rest[..close]).is_none() {
        return Some("malformed-id");
    }
    let Some(after_colon) = rest[close + 1..].strip_prefix(':') else {
        return Some("bad-separator");
    };
    validate_title(after_colon)
}

/// `:` 뒤가 공백 하나와 비어 있지 않은 제목인지 확인합니다.
fn validate_title(after_colon: &str) -> Option<&'static str> {
    let Some(title) = after_colon.strip_prefix(' ') else {
        return Some("bad-separator");
    };
    if title.trim().is_empty() {
        return Some("empty-title");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_roman_task_subjects_pass() {
        for subject in [
            "Task(I.1.1): 저장소 기준선 검증",
            "Task(XXVIII.3.3): 마지막 작업",
            "Task(X.2.5): 중간 작업",
        ] {
            assert_eq!(validate_commit_subject(subject), None, "{subject}");
        }
    }

    #[test]
    fn agents_md_maintenance_prefixes_pass() {
        for subject in [
            "Feat: 기능 추가",
            "Docs: 기술 아키텍처 정의서 추가",
            "Refactor: 이름 정리",
            "Fix: 버그 수정",
            "Chore: task-status 레저 재생성",
            "Test: 테스트 보강",
            "Revert \"Task(I.1.1): 저장소 기준선 검증\"",
        ] {
            assert_eq!(validate_commit_subject(subject), None, "{subject}");
        }
    }

    #[test]
    fn invalid_subjects_fail() {
        let cases = [
            ("task(I.1.1): 소문자", "unknown-prefix"),
            ("docs: 소문자 prefix", "unknown-prefix"),
            ("Style: 허용되지 않은 prefix", "unknown-prefix"),
            ("Docsy: 비슷한 prefix", "unknown-prefix"),
            ("Task(1.1.1): 아라비아", "malformed-id"),
            ("Task(I.1): 두단계", "malformed-id"),
            ("Task(I.1.1): ", "empty-title"),
            ("Task(I.1.1):제목", "bad-separator"),
            ("Docs:제목", "bad-separator"),
            ("Chore: ", "empty-title"),
            ("Merge branch 'x'", "unknown-prefix"),
            ("fixup! Task(I.1.1): x", "unknown-prefix"),
            ("squash! Docs: x", "unknown-prefix"),
        ];
        for (subject, expected) in cases {
            assert_eq!(
                validate_commit_subject(subject),
                Some(expected),
                "{subject}"
            );
        }
    }
}
