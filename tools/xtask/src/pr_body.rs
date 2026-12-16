//! Validate decision records and retain the evidence checks for WBS work (I.2.16).

use crate::task_status::model::VerificationEnvironment;
use crate::task_status::wbs_id::WbsId;

/// A PR body validation error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrBodyError {
    pub code: &'static str,
    pub message: String,
}

impl PrBodyError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        PrBodyError {
            code,
            message: message.into(),
        }
    }
}

/// Validate a PR body, including the earlier WBS-only format.
pub fn validate_pr_body(body: &str) -> Vec<PrBodyError> {
    let mut errors = Vec::new();
    let visible = without_comments(body).replace("\r\n", "\n");
    let body = visible.trim();
    let legacy =
        (body.starts_with("## WBS\n") || body.starts_with("WBS ") || body.starts_with("WBS:"))
            && !body
                .lines()
                .any(|line| matches!(line, "## Decision" | "## Why" | "## Verification"));
    if !legacy && !valid_decision(body) {
        errors.push(PrBodyError::new(
            "invalid-decision",
            "Complete Decision, Why and Verification in English, in that order.",
        ));
    }

    if !legacy {
        if !body.contains("WBS:") && !body.contains("docs/task-reports/") {
            return errors;
        }
        let verification = body
            .rsplit_once("\n## Verification\n")
            .map_or("", |(_, text)| text);
        let mut markers = body.lines().filter(|line| line.starts_with("WBS:"));
        let marker = markers.next().unwrap_or_default();
        let id = marker.strip_prefix("WBS: ").unwrap_or_default();
        if WbsId::parse(id).is_none()
            || markers.next().is_some()
            || !verification.lines().any(|line| line == marker)
        {
            errors.push(PrBodyError::new(
                "missing-wbs",
                "Include one WBS: <ID> line under Verification.",
            ));
        } else if !verification.contains(&format!("docs/task-reports/{id}.md"))
            && !verification.contains(&format!("docs/task-reports/{id}-blocked.md"))
        {
            errors.push(PrBodyError::new(
                "missing-report",
                "Link the matching WBS report.",
            ));
        }
        if !has_environment_evidence(verification) {
            errors.push(PrBodyError::new(
                "missing-evidence",
                "Missing verification environment code.",
            ));
        }
        return errors;
    }
    if !contains_wbs_id(body) {
        errors.push(PrBodyError::new("missing-wbs", "Missing WBS ID."));
    }
    if !has_environment_evidence(body) {
        errors.push(PrBodyError::new(
            "missing-evidence",
            "Missing verification environment code.",
        ));
    }
    if !body.contains("docs/task-reports/") {
        errors.push(PrBodyError::new(
            "missing-report",
            "Missing task report link.",
        ));
    }

    errors
}

fn without_comments(mut body: &str) -> String {
    let mut visible = String::new();
    while let Some((before, comment)) = body.split_once("<!--") {
        visible.push_str(before);
        let Some((_, after)) = comment.split_once("-->") else {
            return visible;
        };
        body = after;
    }
    visible.push_str(body);
    visible
}

fn valid_decision(body: &str) -> bool {
    let Some(body) = body.strip_prefix("## ") else {
        return false;
    };
    let mut sections = body.split("\n## ");
    for expected in ["Decision", "Why", "Verification"] {
        let Some((heading, text)) = sections.next().and_then(|part| part.split_once('\n')) else {
            return false;
        };
        let text = text.trim();
        if heading != expected
            || matches!(
                text.to_ascii_lowercase().as_str(),
                "todo" | "tbd" | "none" | "n/a"
            )
            || !text
                .as_bytes()
                .windows(2)
                .any(|pair| pair.iter().all(u8::is_ascii_alphabetic))
        {
            return false;
        }
    }
    sections.next().is_none()
}

fn contains_wbs_id(body: &str) -> bool {
    body.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
        .any(|token| WbsId::parse(token.trim_end_matches('.')).is_some())
}

fn has_environment_evidence(body: &str) -> bool {
    VerificationEnvironment::ALL
        .iter()
        .any(|env| body.contains(env.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_a() -> &'static str {
        "## WBS\n- WBS: I.1.1\n## 증거\n- 검증 환경: DEV-MAC\n## 보고서\n- docs/task-reports/I.1.1.md\n"
    }

    fn valid_b() -> &'static str {
        "WBS I.2.16 변경. 환경 CI-MAC, CI-WIN 통과. 보고서 docs/task-reports/I.2.16.md 참조.\n"
    }

    #[test]
    fn valid_bodies_pass() {
        assert!(validate_pr_body(valid_a()).is_empty());
        assert!(validate_pr_body(valid_b()).is_empty());
    }

    #[test]
    fn missing_wbs_fails() {
        let body = "환경 DEV-MAC, 보고서 docs/task-reports/x.md";
        let codes: Vec<&str> = validate_pr_body(body).iter().map(|e| e.code).collect();
        assert!(codes.contains(&"missing-wbs"));
    }

    #[test]
    fn missing_evidence_fails() {
        let body = "WBS: I.1.1, 보고서 docs/task-reports/I.1.1.md";
        let codes: Vec<&str> = validate_pr_body(body).iter().map(|e| e.code).collect();
        assert!(codes.contains(&"missing-evidence"));
    }

    #[test]
    fn missing_report_fails() {
        let body = "WBS: I.1.1, 환경 DEV-MAC";
        let codes: Vec<&str> = validate_pr_body(body).iter().map(|e| e.code).collect();
        assert!(codes.contains(&"missing-report"));
    }
}
