//! `document.flow_handoff`: list saved Flows, read one source or compare a Scenario.
//! Reads the same files as `stellar flow-source` and never writes.
use super::{fail, id, invalid, revision, CachedRead, Failure, Kind};
use crate::catalog::paging::{self, PageRequest, PageSource};
use crate::json::{self, JsonValue as J};
use crate::jsonrpc::RpcError;
use stellar_ops::core_types::ids::StableId;
use stellar_ops::flow_source::{self, trace, Library, Source};
use stellar_ops::revision::ProjectRevision;

struct FlowPage {
    revision: ProjectRevision,
    flows: Vec<J>,
    /// The snapshot revision does not cover Flow files.
    digest: String,
}

impl PageSource for FlowPage {
    fn key(&self) -> String {
        "flows".into()
    }
    fn revision_token(&self) -> String {
        format!("{}-{}", self.revision.token(), self.digest)
    }
    fn revision_json(&self) -> J {
        revision(self.revision)
    }
    fn total(&self) -> usize {
        self.flows.len()
    }
    fn items_field(&self) -> &'static str {
        "flows"
    }
    fn item(&self, index: usize) -> J {
        self.flows[index].clone()
    }
}

fn summary(entry: &Source) -> Vec<(&'static str, J)> {
    vec![
        ("id", id(entry.flow.id())),
        ("name", J::string(entry.flow.name())),
        ("path", J::string(format!("design/{}", entry.path))),
        ("hash", J::string(entry.hash.to_string())),
    ]
}

fn list(cached: &CachedRead, library: &Library, request: &PageRequest) -> Result<J, RpcError> {
    let mut page = FlowPage {
        revision: cached.snapshot.revision(),
        flows: library.values().map(|f| J::object(summary(f))).collect(),
        digest: String::new(),
    };
    page.digest = paging::content_digest(&page);
    paging::build_page(&page, request).map_err(|e| e.failure())
}

pub(super) fn read(cached: &CachedRead, args: &J, request: &PageRequest) -> Result<J, RpcError> {
    let key = |name: &str| {
        args.get(name)
            .map(|value| {
                value
                    .as_str()
                    .and_then(|text| text.parse::<StableId>().ok())
                    .ok_or_else(|| invalid(format!("{name}에는 StableId가 필요합니다")))
            })
            .transpose()
    };
    let (flow, scenario) = (key("flow")?, key("scenario")?);
    let visit = args
        .get("visit")
        .map(|value| {
            value
                .as_i64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(|| invalid("visit는 0부터 세는 방문 번호입니다"))
        })
        .transpose()?;
    if scenario.is_some() && flow.is_none() || visit.is_some() && scenario.is_none() {
        return Err(invalid(
            "scenario에는 flow가, visit에는 scenario가 필요합니다",
        ));
    }
    if flow.is_some() && *request != PageRequest::default() {
        return Err(invalid("cursor와 limit은 Flow 목록에만 씁니다"));
    }
    let library = flow_source::read(cached.snapshot.root()).map_err(|_| {
        fail(
            Kind::Unavailable,
            "저장된 Flow 원본을 읽을 수 없습니다. stellar flow-source list로 파일과 이유를 확인하세요",
        )
    })?;
    let Some(flow) = flow else {
        return list(cached, &library, request);
    };
    let entry = library
        .get(&flow)
        .ok_or_else(|| fail(Kind::NotFound, "저장된 Flow가 없습니다"))?;
    let body = match scenario {
        Some(scenario) => J::from(
            &trace::compare(&library, flow, scenario, visit)
                .map_err(|_| fail(Kind::NotFound, "Flow에 Scenario나 그 방문이 없습니다"))?,
        ),
        None => {
            let mut fields = summary(entry);
            fields.push(("source", J::from(entry.flow.source())));
            J::object(fields)
        }
    };
    if json::write(&body).len() > paging::MAX_PAGE_BYTES {
        return Err(fail(
            Kind::TooLarge,
            "결과가 응답 크기 상한을 넘습니다. stellar flow-source로 읽으세요",
        ));
    }
    Ok(body)
}
