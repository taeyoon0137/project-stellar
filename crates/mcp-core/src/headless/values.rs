//! Saved nodes only. The headless session checks project and document scope
//! before dispatch. Bind each cursor to the use, Variant and resolved inputs.
use super::operations::{arg_id, opt_arg_id};
use super::{fail, id, opt_id, revision, uint, CachedRead, Failure, Kind};
use crate::catalog::paging::{self, PageRequest, PageSource};
use crate::json::JsonValue as J;
use crate::jsonrpc::RpcError;
use stellar_ops::core_types::ids::StableId;
use stellar_ops::query::{value_origins, QueryError, ValueOrigins};

#[derive(Debug)]
pub(super) struct Page {
    report: ValueOrigins,
    view: StableId,
    variant: Option<StableId>,
    digest: String,
}

fn location(report: &stellar_ops::query::ValueOrigins, target: StableId) -> J {
    report.spans.get(&target).map_or(J::Null, |span| {
        J::object(vec![
            ("file", J::string(&span.file)),
            ("start_line", uint(u64::from(span.start_line))),
            ("end_line", uint(u64::from(span.end_line))),
        ])
    })
}

fn row_json(report: &stellar_ops::query::ValueOrigins, row: &stellar_ops::query::ValueOrigin) -> J {
    J::object(vec![
        ("kind", J::string(row.kind)),
        ("target", id(row.target)),
        (
            "chain",
            J::Array(row.chain.iter().copied().map(id).collect()),
        ),
        ("component", opt_id(row.component)),
        ("path", J::string(&row.path)),
        ("key", J::string(&row.key)),
        ("value", J::opt_string(row.value.as_deref())),
        ("source", J::string(row.source)),
        ("origin", id(row.origin)),
        ("owner", opt_id(row.owner)),
        ("via", opt_id(row.via)),
        ("issue", J::opt_string(row.issue)),
        ("detail", J::opt_string(row.detail.as_deref())),
        ("location", location(report, row.declaration())),
    ])
}

impl PageSource for Page {
    fn key(&self) -> String {
        format!(
            "values-{}-{}-{}-{}",
            self.report.summary.document,
            self.view,
            self.report.summary.node,
            self.variant.unwrap_or(StableId::NIL)
        )
    }
    fn revision_token(&self) -> String {
        format!("{}-{}", self.report.summary.revision.token(), self.digest)
    }
    fn revision_json(&self) -> J {
        revision(self.report.summary.revision)
    }
    fn total(&self) -> usize {
        self.report.rows.len()
    }
    fn items_field(&self) -> &'static str {
        "rows"
    }
    fn item(&self, index: usize) -> J {
        row_json(&self.report, &self.report.rows[index])
    }
    fn header(&self) -> Vec<(&'static str, J)> {
        let (report, view, variant) = (&self.report, self.view, self.variant);
        vec![
            ("scope", J::string("saved")),
            ("location", location(report, report.summary.node)),
            ("document", id(report.summary.document)),
            ("view", id(view)),
            ("node", id(report.summary.node)),
            ("variant", opt_id(variant)),
            (
                "matched_variants",
                J::Array(report.matched.iter().copied().map(id).collect()),
            ),
            ("profile", J::opt_string(report.summary.profile.as_deref())),
            (
                "profile_issue",
                J::opt_string(report.summary.profile_issue.as_deref()),
            ),
        ]
    }
}

pub(super) fn read(
    cached: &mut CachedRead,
    args: &J,
    request: &PageRequest,
) -> Result<J, RpcError> {
    let document = arg_id(args, "document")?;
    let view = arg_id(args, "view")?;
    let node = arg_id(args, "node")?;
    let variant = opt_arg_id(args, "variant")?;
    let key = format!(
        "values-{document}-{view}-{node}-{}",
        variant.unwrap_or(StableId::NIL)
    );
    paging::validate_before_digest(&key, &cached.snapshot.revision().token(), request)
        .map_err(|error| error.failure())?;
    let unchanged = |page: &Page| {
        page.report.component_source_hash.is_some_and(|hash| {
            stellar_ops::compare::working_component_hash(&cached.snapshot)
                .is_ok_and(|current| current == hash)
        })
    };
    if let Some(page) = cached.values.as_ref().filter(|page| page.key() == key) {
        let result = paging::build_page(page, request);
        if unchanged(page) {
            return result.map_err(|error| error.failure());
        }
    }
    let report = value_origins(&cached.snapshot, document, view, node, variant).map_err(
        |error| match error {
            QueryError::UnknownNode { .. } => {
                fail(Kind::NotFound, "저장된 View에서 node를 찾을 수 없습니다")
            }
            QueryError::Projection(_) => fail(
                Kind::Rejected,
                "선택한 Variant와 속성값을 해석할 수 없습니다",
            ),
            _ => fail(Kind::Unavailable, "저장된 문서를 읽을 수 없습니다"),
        },
    )?;
    let mut page = Page {
        report,
        view,
        variant,
        digest: String::new(),
    };
    page.digest = paging::content_digest(&page);
    let body = paging::build_page(&page, request).map_err(|error| error.failure())?;
    if page.report.component_source_hash.is_some() {
        if !unchanged(&page) {
            return Err(fail(
                Kind::Unavailable,
                "조회 중 컴포넌트 원본이 변경되었습니다",
            ));
        }
        cached.values = Some(page);
    }
    Ok(body)
}
