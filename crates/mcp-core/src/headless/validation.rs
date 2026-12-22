//! 기존 CLI와 같은 저장 문서 validator 결과를 세션과 revision에 묶어 나눠 반환합니다.
use super::{count, id, invalid, opt_id, revision, snapshot_issues, CachedRead};
use crate::catalog::paging::{self, PageRequest, PageSource};
use crate::json::JsonValue as J;
use crate::jsonrpc::RpcError;
use stellar_ops::core_types::ids::StableId;
use stellar_ops::revision::ProjectRevision;
use stellar_ops::snapshot::{IssueSeverity, ProjectSnapshot, SnapshotIssue};
use stellar_ops::validate::{
    validate_snapshot, validate_snapshot_document, Finding, FindingSeverity,
};

#[derive(Debug)]
pub(super) struct FindingsPage {
    document: Option<StableId>,
    revision: ProjectRevision,
    documents_checked: usize,
    errors: usize,
    findings: Vec<Finding>,
    /// 프로젝트를 연 일의 진단(원본을 읽을 수 없음 등, ADR-0152 결정 3). 오류가 있으면 문서 목록이 비어도 유효하지
    /// 않습니다.
    issues: Vec<SnapshotIssue>,
    /// [`paging::content_digest`] of this result.
    digest: String,
}

fn cursor_key(document: Option<StableId>) -> String {
    document.map_or_else(|| "validate-all".into(), |id| format!("validate-{id}"))
}

impl FindingsPage {
    fn load(snapshot: &ProjectSnapshot, document: Option<StableId>) -> Self {
        // Without a document this validates everything with the function behind `stellar validate`. An unreadable source is
        // then a single error in `issues`.
        let documents = match document {
            None => validate_snapshot(snapshot).documents,
            Some(id) => vec![validate_snapshot_document(snapshot, id)],
        };
        let documents_checked = documents.len();
        let findings: Vec<Finding> = documents.into_iter().flat_map(|d| d.findings).collect();
        let errors = findings
            .iter()
            .filter(|f| f.severity == FindingSeverity::Error)
            .count();
        let mut page = Self {
            document,
            revision: snapshot.revision(),
            documents_checked,
            errors,
            findings,
            issues: snapshot.issues(),
            digest: String::new(),
        };
        page.digest = paging::content_digest(&page);
        page
    }
}

impl PageSource for FindingsPage {
    fn key(&self) -> String {
        cursor_key(self.document)
    }
    fn revision_token(&self) -> String {
        format!("{}-{}", self.revision, self.digest)
    }
    fn revision_json(&self) -> J {
        revision(self.revision)
    }
    fn total(&self) -> usize {
        self.findings.len()
    }
    fn header(&self) -> Vec<(&'static str, J)> {
        vec![
            ("document", opt_id(self.document)),
            ("documents_checked", count(self.documents_checked)),
            (
                "valid",
                J::Bool(
                    self.errors == 0
                        && !self
                            .issues
                            .iter()
                            .any(|issue| issue.severity == IssueSeverity::Error),
                ),
            ),
            ("errors", count(self.errors)),
            ("warnings", count(self.findings.len() - self.errors)),
            ("issues", snapshot_issues(&self.issues)),
        ]
    }
    fn item(&self, index: usize) -> J {
        let f = &self.findings[index];
        let severity = match f.severity {
            FindingSeverity::Error => "error",
            FindingSeverity::Warning => "warning",
        };
        J::object(vec![
            ("document", id(f.document)),
            ("severity", J::string(severity)),
            ("code", J::string(f.code)),
            ("message", J::string(&f.message)),
        ])
    }
}

pub(super) fn page(
    cached: &mut CachedRead,
    arguments: &J,
    request: &PageRequest,
) -> Result<J, RpcError> {
    let document = arguments
        .get("document")
        .map(|v| {
            v.as_str()
                .and_then(|s| s.parse::<StableId>().ok())
                .ok_or_else(|| invalid("문서 ID가 필요합니다"))
        })
        .transpose()?;
    paging::validate_before_digest(
        &cursor_key(document),
        &cached.snapshot.revision().token(),
        request,
    )
    .map_err(|error| super::Failure::failure(&error))?;
    // Validation also reads component sources the snapshot does not pin. The first page therefore always validates again,
    // and only later pages reuse the result.
    if request.cursor.is_none()
        || cached
            .validation
            .as_ref()
            .is_none_or(|page| page.document != document)
    {
        cached.validation = None;
        cached.validation = Some(FindingsPage::load(&cached.snapshot, document));
    }

    paging::build_page(cached.validation.as_ref().expect("검증을 마쳤음"), request)
        .map_err(|error| super::Failure::failure(&error))
}
