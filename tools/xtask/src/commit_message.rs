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
