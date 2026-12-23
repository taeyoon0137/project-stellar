//! 레코드 집합 검증 (I.2.7).
//!
//! task ID 중복과 같은 ID의 title mismatch를 검사합니다.
//! 허용 상태(not_started, in_progress, reported_done, verified, blocked)는
//! `TaskState` 타입과 decoder(I.2.5)에서 이미 강제되므로 여기서는 ID·title만 검사합니다.
//! `cancelled`는 XXIX.1.4에서 허용 목록에서 제거되어 decoder가 unknown status로 거부합니다.
//! 선행 graph(I.2.8)와 증거 규칙(I.2.9)은 다루지 않습니다.

use crate::task_status::model::TaskStatusRecord;

/// 집합 단위 검증 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionError {
    pub code: &'static str,
    pub message: String,
}

impl CollectionError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        CollectionError {
            code,
            message: message.into(),
        }
    }
}

/// 레코드 집합을 검증하고 발견된 모든 오류를 반환합니다(빈 Vec = 통과).
pub fn validate_collection(records: &[TaskStatusRecord]) -> Vec<CollectionError> {
    let mut errors = Vec::new();
    // (id, first_title) 누적. 같은 id 재등장 시 중복, title이 다르면 mismatch.
    let mut seen: Vec<(&str, &str)> = Vec::new();
    let mut reported_dup: Vec<&str> = Vec::new();

    for record in records {
        if let Some((_, first_title)) = seen.iter().find(|(id, _)| *id == record.id) {
            if !reported_dup.contains(&record.id.as_str()) {
                errors.push(CollectionError::new(
                    "duplicate-id",
                    format!("중복 task ID: {}", record.id),
                ));
                reported_dup.push(record.id.as_str());
            }
            if *first_title != record.title {
                errors.push(CollectionError::new(
                    "title-mismatch",
                    format!("같은 ID {}의 title 불일치", record.id),
                ));
            }
        } else {
            seen.push((record.id.as_str(), record.title.as_str()));
        }
    }

    errors
}
