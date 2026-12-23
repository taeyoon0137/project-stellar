//! Deterministic ledger writer (I.2.11).
//!
//! `TaskStatusRecord` 목록을 고정 key 순서, 2-space indent, LF, 끝 newline,
//! task ID 정렬로 직렬화합니다. 주석은 생성하지 않습니다.

use std::cmp::Ordering;

use crate::task_status::model::TaskStatusRecord;
use crate::task_status::wbs_id::WbsId;

/// 레코드 목록을 결정론적 YAML ledger 문자열로 직렬화합니다.
pub fn write_ledger(records: &[TaskStatusRecord]) -> String {
    let mut sorted: Vec<&TaskStatusRecord> = records.iter().collect();
    sorted.sort_by(|a, b| compare_id(&a.id, &b.id));

    let mut out = String::from("tasks:\n");
    for record in sorted {
        out.push_str(&format!("  - id: {}\n", quote(&record.id)));
        out.push_str(&format!("    title: {}\n", quote(&record.title)));
        out.push_str(&format!("    status: {}\n", record.status.as_str()));
        if let Some(owner) = &record.owner {
            out.push_str(&format!("    owner: {}\n", quote(owner)));
        }
        if !record.depends_on.is_empty() {
            out.push_str("    depends_on:\n");
            for dep in &record.depends_on {
                out.push_str(&format!("      - {}\n", quote(dep)));
            }
        }
        if !record.required_environments.is_empty() {
            out.push_str("    required_environments:\n");
            for env in &record.required_environments {
                out.push_str(&format!("      - {}\n", env.as_str()));
            }
        }
        if !record.evidence.is_empty() {
            out.push_str("    evidence:\n");
            for ev in &record.evidence {
                out.push_str(&format!(
                    "      - environment: {}\n",
                    ev.environment.as_str()
                ));
                out.push_str(&format!("        locator: {}\n", quote(&ev.locator)));
                if let Some(sha) = &ev.artifact_sha256 {
                    out.push_str(&format!("        artifact_sha256: {}\n", quote(sha)));
                }
            }
        }
        if let Some(commit) = &record.commit {
            out.push_str(&format!("    commit: {}\n", quote(commit)));
        }
        if let Some(report) = &record.report {
            out.push_str(&format!("    report: {}\n", quote(report)));
        }
        if let Some(verified_at) = &record.verified_at {
            out.push_str(&format!("    verified_at: {}\n", quote(verified_at)));
        }
    }
    out
}

fn compare_id(a: &str, b: &str) -> Ordering {
    match (WbsId::parse(a), WbsId::parse(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => a.cmp(b),
    }
}

/// 모든 scalar 문자열을 double-quote로 감싸고 `\`, `"`를 escape 합니다.
fn quote(value: &str) -> String {
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}
