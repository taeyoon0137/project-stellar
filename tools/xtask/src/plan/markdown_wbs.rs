//! 계획서 Markdown에서 WBS 추출 (I.2.10).
//!
//! task 정의 표 행에서 WBS ID·title·status·선행 exact ID를 추출합니다.
//! fenced code block, prose 예시, range·Phase·Gate 표기는 WBS 정의로 세지 않습니다.

use crate::task_status::model::TaskState;
use crate::task_status::wbs_id::WbsId;

/// 계획서에서 추출한 WBS 항목.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanWbsEntry {
    pub id: String,
    pub title: String,
    pub status: TaskState,
    pub depends_on: Vec<String>,
}

/// Markdown 본문에서 WBS task 행을 추출합니다.
pub fn extract_wbs(markdown: &str) -> Vec<PlanWbsEntry> {
    let mut entries = Vec::new();
    let mut in_fence = false;

    for raw in markdown.lines() {
        let trimmed_start = raw.trim_start();
        if trimmed_start.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let line = raw.trim();
        if !line.starts_with('|') {
            continue;
        }
        let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
        if cells.len() < 5 {
            continue;
        }

        let id = cells[0].trim_matches('`').trim();
        if WbsId::parse(id).is_none() {
            continue;
        }
        let Some(status) = status_from_marker(cells[1]) else {
            continue;
        };
        let title = cells[2].to_string();
        let depends_on = parse_predecessors(cells[cells.len() - 1]);

        entries.push(PlanWbsEntry {
            id: id.to_string(),
            title,
            status,
            depends_on,
        });
    }

    entries
}

/// 상태 marker(`[x]`/`[~]`/`[ ]`/`[!]`)를 정확히 일치할 때만 변환합니다.
fn status_from_marker(cell: &str) -> Option<TaskState> {
    let marker = cell.trim().trim_matches('`').trim();
    match marker {
        "[x]" => Some(TaskState::Verified),
        "[~]" => Some(TaskState::ReportedDone),
        "[ ]" => Some(TaskState::NotStarted),
        "[!]" => Some(TaskState::Blocked),
        _ => None,
    }
}

/// 선행 cell에서 exact WBS ID만 추출합니다(없음·range·Gate·Phase 문자열 무시).
fn parse_predecessors(cell: &str) -> Vec<String> {
    cell.split(',')
        .map(|token| token.trim().trim_matches('`').trim())
        .filter(|token| WbsId::parse(token).is_some())
        .map(str::to_string)
        .collect()
}
