//! `document.flow_handoff`: list saved Flows, read one source or compare a Scenario.
//! Reads the same files as `stellar flow-source` and never writes.
use super::{fail, id, invalid, revision, CachedRead, Failure, Kind};
use crate::catalog::paging::{self, PageRequest, PageSource};
use crate::failure::WithDetail;
use crate::json::{self, JsonValue as J};
use crate::jsonrpc::RpcError;
use std::collections::{BTreeMap, BTreeSet};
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

type Sources = BTreeMap<StableId, String>;

/// The `sources` that an earlier comparison returned. Its other fields are accepted, so
/// that a client can send them back as they are.
fn expected_sources(args: &J) -> Result<Option<Sources>, RpcError> {
    let Some(value) = args.get("expected_sources") else {
        return Ok(None);
    };
    let rows = value.as_array().unwrap_or_default();
    let sources: Sources = rows
        .iter()
        .filter_map(|row| {
            let text = |key: &str| row.get(key).and_then(J::as_str);
            Some((text("flow")?.parse().ok()?, text("hash")?.to_owned()))
        })
        .collect();
    if sources.is_empty() || sources.len() != rows.len() {
        return Err(invalid(
            "expected_sources에는 앞선 비교 결과의 sources를 그대로 넣습니다",
        ));
    }
    Ok(Some(sources))
}

/// A visit number or a pointer read earlier has the same meaning only while every
/// compared file is the same. A removed Scenario or Flow counts as a change too.
fn check_sources(
    library: &Library,
    flow: StableId,
    scenario: StableId,
    expected: &Sources,
) -> Result<(), RpcError> {
    let current: Sources = trace::compare(library, flow, scenario, None)
        .ok()
        .and_then(|result| {
            let used = result.get("sources")?.as_sequence()?.iter();
            Some(
                used.filter_map(|row| row.get("flow")?.as_scalar()?.parse().ok())
                    .filter_map(|id| Some((id, library.get(&id)?.hash.to_string())))
                    .collect(),
            )
        })
        .unwrap_or_default();
    check_hashes(current, expected)
}

fn check_hashes(current: Sources, expected: &Sources) -> Result<(), RpcError> {
    if current == *expected {
        return Ok(());
    }
    let ids: BTreeSet<_> = expected.keys().chain(current.keys()).collect();
    let changed = ids
        .into_iter()
        .filter(|flow| expected.get(flow) != current.get(flow));
    Err(fail(
        Kind::Stale,
        "비교한 Flow가 바뀌었습니다. expected_sources 없이 다시 비교하세요",
    )
    .with_detail("changed", J::Array(changed.map(|flow| id(*flow)).collect())))
}

pub(super) fn read(
    cached: &mut CachedRead,
    args: &J,
    request: &PageRequest,
) -> Result<J, RpcError> {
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
    let flow = key("flow")?;
    let selection = args
        .get("scenario")
        .and_then(J::as_str)
        .filter(|s| s.contains(','));
    let scenario = if selection.is_none() {
        key("scenario")?
    } else {
        None
    };
    let has_scenario = scenario.is_some() || selection.is_some();
    let visit = args
        .get("visit")
        .map(|value| {
            value
                .as_i64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(|| invalid("visit는 0부터 세는 방문 번호입니다"))
        })
        .transpose()?;
    if has_scenario && flow.is_none() || visit.is_some() && scenario.is_none() {
        return Err(invalid(
            "scenario에는 flow가, visit에는 scenario가 필요합니다",
        ));
    }
    let expected = expected_sources(args)?;
    if expected.is_some() && !has_scenario {
        return Err(invalid("expected_sources에는 scenario가 필요합니다"));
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
    if let (Some(scenario), Some(expected)) = (scenario, &expected) {
        check_sources(&library, flow, scenario, expected)?;
    }
    let entry = library
        .get(&flow)
        .ok_or_else(|| fail(Kind::NotFound, "저장된 Flow가 없습니다"))?;
    let body = match (scenario, selection) {
        (_, Some(selection)) => {
            let ids = selection
                .split(',')
                .map(str::parse)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| invalid("Expected comma-separated Scenario StableIds"))?;
            let result = cached.user_flow.overlay(&library, flow, &ids);
            if let Some(expected) = &expected {
                let current = result
                    .as_ref()
                    .ok()
                    .and_then(|value| value.get("sources"))
                    .and_then(|items| items.as_sequence())
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|row| {
                        let id = row.get("flow")?.as_scalar()?.parse::<StableId>().ok()?;
                        Some((id, library.get(&id)?.hash.to_string()))
                    })
                    .collect();
                check_hashes(current, expected)?;
            }
            J::from(&result.map_err(|e| invalid(e.to_string()))?)
        }
        (Some(scenario), None) => J::from(
            &trace::compare(&library, flow, scenario, visit)
                .map_err(|_| fail(Kind::NotFound, "Flow에 Scenario나 그 방문이 없습니다"))?,
        ),
        (None, None) => {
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

#[cfg(test)]
mod tests {
    use super::*;
    use stellar_ops::summary::artifact_hash;

    #[test]
    fn an_edited_flow_or_a_removed_scenario_makes_earlier_evidence_stale() {
        const SOURCE: &str = r#"format: stellar-flow
schema_version: 1
id: 0195c530-3acd-7bc1-8414-c213f61cb952
name: Sign up
feature: account
entry: 0195c530-3acd-7bc1-8414-c213f61cb960
screens: {}
outcomes: {}
calls: []
actions:
  - {id: 0195c530-3acd-7bc1-8414-c213f61cb960, name: Form, kind: view}
routes:
  - id: 0195c530-3acd-7bc1-8414-c213f61cb961
    steps: [{action: 0195c530-3acd-7bc1-8414-c213f61cb960}]
scenarios:
  - id: 0195c530-3acd-7bc1-8414-c213f61cb962
    name: Opens the form
    route: 0195c530-3acd-7bc1-8414-c213f61cb961
    expected: [{action: 0195c530-3acd-7bc1-8414-c213f61cb960}]
"#;
        let flow: StableId = "0195c530-3acd-7bc1-8414-c213f61cb952".parse().unwrap();
        let scenario = "0195c530-3acd-7bc1-8414-c213f61cb962".parse().unwrap();
        let library = |text: &str| {
            let source = Source {
                flow: flow_source::Flow::decode(text).unwrap(),
                path: format!("flows/{flow}.stellar.yaml"),
                hash: artifact_hash(text.as_bytes()).parse().unwrap(),
            };
            Library::from([(flow, source)])
        };
        let saved = library(SOURCE);
        let expected = Sources::from([(flow, saved[&flow].hash.to_string())]);
        assert!(check_sources(&saved, flow, scenario, &expected).is_ok());
        for (from, to) in [
            ("Opens the form", "Shows the form"),
            ("f61cb962", "f61cb963"),
        ] {
            let edited = library(&SOURCE.replace(from, to));
            let refused = check_sources(&edited, flow, scenario, &expected).unwrap_err();
            let data = refused.data.unwrap();
            assert_eq!(data.get("changed"), Some(&J::Array(vec![id(flow)])));
        }
    }
}
