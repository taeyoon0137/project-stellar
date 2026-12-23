//! What an agent waits for the user to allow, and the review the user reads first (ADR-0225).
//!
//! A review describes the saved document's request at one moment. Allowing it names that review, and the document thread
//! compares the same description again right before the write. An edit elsewhere in the document does not change the
//! description, so it does not close the review.

use std::collections::{BTreeMap, BTreeSet};

use stellar_agent_edit::agent_history::ProposalId;
use stellar_agent_edit::lease::{LeaseState, LeaseTargets};
use stellar_agent_edit::permission::AgentSessionId;
use stellar_agent_edit::provenance::UserUiAction;
use stellar_agent_host::json::{self, JsonValue as Json};
use stellar_commands::command::Command;
use stellar_commands::lock::lease::{self, LeaseId, PreviewError};
use stellar_core_types::ids::StableId;
use stellar_document::records::{DocumentRecords, NodePayload, NodeRecord};
use stellar_ops::diff::{diff_snapshots, snapshot_of, DiffEntry, DocumentInput};
use stellar_ops::query::{property_path_label, OpsValue};
use stellar_project::yaml::YamlValue;
use stellar_storage::hash::ContentHash;

use super::agent_connections::{AgentConnections, ConnectionError};
use crate::agent_edit::{AgentApplyError, AgentJobError, AgentWindow, WindowAgentEdit};

/// One request that waits for the user.
#[derive(Debug, Clone)]
pub(crate) struct Waiting {
    session: AgentSessionId,
    request: Request,
    /// The last review handed out and a digest of what it described.
    reviewed: Option<(StableId, ContentHash)>,
}

#[derive(Debug, Clone)]
pub(crate) enum Request {
    /// Lock these elements so that the agent may propose changes to them.
    Lock(LeaseId, LeaseTargets),
    /// Apply this proposal.
    Change(ProposalId),
}

impl WindowAgentEdit {
    pub(crate) fn wait_for_user(&mut self, session: AgentSessionId, request: Request) {
        self.drop_answered();
        self.waiting.insert(
            crate::agent_session::fresh_id(),
            Waiting {
                session,
                request,
                reviewed: None,
            },
        );
    }

    /// Forgets requests that were answered, withdrawn or expired, or whose session ended.
    fn drop_answered(&mut self) {
        let (sessions, leases) = (&self.sessions, &self.leases);
        self.waiting.retain(|_, waiting| match &waiting.request {
            Request::Lock(lease, _) => {
                sessions.lease(waiting.session) == Some(*lease)
                    && leases.as_ref().and_then(|l| l.state(*lease))
                        == Some(LeaseState::AwaitingApproval)
            }
            Request::Change(proposal) => sessions.proposal(waiting.session, *proposal).is_some(),
        });
    }

    /// Takes a proposal off the list once its first batch is written.
    pub(crate) fn start_writing(&mut self, session: AgentSessionId, proposal: ProposalId) {
        self.waiting.retain(|_, waiting| {
            waiting.session != session
                || !matches!(waiting.request, Request::Change(id) if id == proposal)
        });
    }
}

/// What a review shows, taken from the current document.
struct Description {
    fields: Vec<(&'static str, Json)>,
    /// Views that contain a touched element.
    views: BTreeSet<StableId>,
    /// Why the request cannot be allowed as it is.
    problem: Option<String>,
    digest: ContentHash,
}

fn id(value: StableId) -> Json {
    Json::string(value.to_string())
}

fn opt(value: Option<Json>) -> Json {
    value.unwrap_or(Json::Null)
}

/// Elements and Views of one set of records by ID.
struct Index<'a> {
    nodes: BTreeMap<StableId, &'a NodeRecord>,
    /// The View of each root frame.
    views: BTreeMap<StableId, (StableId, &'a str)>,
    /// The element or View that owns a part with its own ID, such as a modifier.
    owners: BTreeMap<StableId, StableId>,
}

impl<'a> Index<'a> {
    fn new(records: &'a DocumentRecords) -> Index<'a> {
        Index {
            nodes: records.nodes.iter().map(|node| (node.id, node)).collect(),
            views: records
                .views()
                .map(|view| (view.root_frame, (view.id, view.display_name())))
                .collect(),
            owners: BTreeMap::new(),
        }
    }

    /// The name of an element, or of the element that owns this part.
    fn name(&self, object: StableId) -> Option<Json> {
        let node = self.nodes.get(&object);
        let node = node.or_else(|| self.nodes.get(self.owners.get(&object)?))?;
        Some(Json::string(node.display_name.clone()))
    }

    fn parent_name(&self, node: StableId) -> Option<Json> {
        self.name(self.nodes.get(&node)?.parent?)
    }

    fn view(&self, object: StableId) -> Option<(StableId, &'a str)> {
        let mut at = object;
        if !self.nodes.contains_key(&object) {
            let owner = self.owners.get(&object).copied();
            let mut views = self.views.values();
            if let Some(view) = views.find(|(view, _)| *view == object || Some(*view) == owner) {
                return Some(*view);
            }
            at = owner?;
        }
        // The parents of a valid document end at a root. The bound only guards against damaged records.
        for _ in 0..=self.nodes.len() {
            match self.nodes.get(&at)?.parent {
                Some(parent) => at = parent,
                None => return self.views.get(&at).copied(),
            }
        }
        None
    }

    fn text(&self, node: StableId) -> Option<Json> {
        match &self.nodes.get(&node)?.payload {
            NodePayload::Text(text) => Some(Json::string(text.content())),
            _ => None,
        }
    }
}

fn value(value: &OpsValue) -> Json {
    let hex = |bytes: &[u8]| {
        let hex = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        Json::object(vec![("hex", Json::string(hex))])
    };
    match value {
        OpsValue::Bool(v) => Json::Bool(*v),
        OpsValue::Uint(v) => Json::string(v.to_string()),
        OpsValue::Text(v) => Json::string(v.clone()),
        OpsValue::Id(v) => id(*v),
        OpsValue::Ids(v) => Json::Array(v.iter().copied().map(id).collect()),
        OpsValue::Floats(v) => Json::Array(v.iter().map(|f| Json::string(f.to_string())).collect()),
        OpsValue::Typed { bytes, .. } | OpsValue::Bytes(bytes) => hex(bytes),
    }
}

fn change(entry: &DiffEntry, before: &Index<'_>, after: &Index<'_>, added: Option<Json>) -> Json {
    let object = entry.object;
    let view = after.view(object).or(before.view(object));
    let kind = entry.object_kind.clone();
    let parent = |index: &Index<'_>| entry.to.as_ref().and(index.parent_name(object));
    Json::object(vec![
        ("kind", Json::string(entry.kind)),
        ("object", id(object)),
        ("object_kind", opt(kind.map(Json::string))),
        (
            "name",
            opt(after.name(object).or_else(|| before.name(object))),
        ),
        ("view", opt(view.map(|(_, name)| Json::string(name)))),
        ("old_parent", opt(parent(before))),
        ("new_parent", opt(parent(after))),
        ("property", opt(entry.path.clone().map(Json::string))),
        ("old", opt(entry.old.as_ref().map(value))),
        ("new", opt(entry.new.as_ref().map(value))),
        ("old_text", opt(before.text(object))),
        ("new_text", opt(after.text(object))),
        ("properties", opt(added)),
    ])
}

impl AgentWindow<'_> {
    /// Describes the change of a proposal by running it on a copy. The document does not change.
    fn describe_change(
        &self,
        session: AgentSessionId,
        proposal: ProposalId,
    ) -> Result<Description, ConnectionError> {
        let gone = ConnectionError::UnknownRequest;
        let transaction = self
            .agent
            .sessions
            .proposal(session, proposal)
            .ok_or(gone)?;
        let state = self.session.document().ok_or(gone)?;
        // The document may have changed since the proposal arrived. Writing it uses the current revision too.
        let transaction = &transaction.rebased(state.revision());
        let table = self
            .agent
            .lease_table()
            .map_err(|_| ConnectionError::Busy)?;
        let refused = |problem: String| Description {
            fields: vec![("changes", Json::Array(Vec::new()))],
            views: BTreeSet::new(),
            digest: ContentHash::compute(problem.as_bytes()),
            problem: Some(problem),
        };
        let preview = match lease::preview(state, transaction, &table) {
            Ok(preview) => preview,
            Err(PreviewError::Transaction(e)) => return Ok(refused(e.to_string())),
            Err(PreviewError::Copy(e)) => return Ok(refused(e)),
        };
        let input = |records, context| DocumentInput { records, context };
        let old = snapshot_of(&[input(&preview.before, &preview.before_context)]);
        let new = snapshot_of(&[input(&preview.after, &preview.after_context)]);
        let (old, new) = match (old, new) {
            (Ok(old), Ok(new)) => (old, new),
            (Err(e), _) | (_, Err(e)) => return Ok(refused(e.0)),
        };
        let report = diff_snapshots(&old, &new);
        // The style default set is not part of the document records.
        let styles: Vec<&str> = transaction
            .requests
            .iter()
            .filter_map(|request| match &request.command {
                Command::SetStyleDefaults(set) => Some(set.name.as_str()),
                _ => None,
            })
            .collect();
        let (mut before, mut after) = (Index::new(&preview.before), Index::new(&preview.after));
        for (index, snapshot, context) in [
            (&mut before, &old, &preview.before_context),
            (&mut after, &new, &preview.after_context),
        ] {
            let parts = snapshot
                .objects()
                .filter(|part| !index.nodes.contains_key(&part.id()))
                .filter_map(|part| Some((part.id(), part.parent()?)));
            // A context value has no position. It belongs to the element that provides it.
            let provided = context.provisions().map(|p| (p.id(), p.provider()));
            index.owners = parts.chain(provided).collect();
        }
        let mut changes: Vec<Json> = report
            .entries
            .iter()
            .map(|entry| {
                let added = new.get(entry.object).filter(|_| entry.kind == "add-object");
                let added = added.map(|object| {
                    let properties = object.properties().iter().map(|(path, new)| {
                        Json::object(vec![
                            ("property", Json::string(property_path_label(path))),
                            ("new", value(&OpsValue::from(new))),
                        ])
                    });
                    Json::Array(properties.collect())
                });
                change(entry, &before, &after, added)
            })
            .collect();
        changes.extend(styles.iter().map(|name| {
            Json::object(vec![
                ("kind", Json::string("set-style-defaults")),
                ("new", Json::string(*name)),
            ])
        }));
        let hidden = changes.is_empty()
            && (preview.before != preview.after || preview.before_context != preview.after_context);
        let problem = match preview.scope {
            Err(violation) => Some(violation.to_string()),
            Ok(()) if hidden => Some("표시할 수 없는 변경입니다".to_string()),
            Ok(()) => self
                .session
                .check_libraries(transaction)
                .err()
                .map(|e| e.to_string()),
        };
        // The diff holds every old and new value, also of removed objects, which are listed without their properties.
        let digest = ContentHash::compute(format!("{:?}{styles:?}", report.diff).as_bytes());
        let views = report
            .entries
            .iter()
            .flat_map(|entry| {
                let node = |index: &Index<'_>| index.view(entry.object).map(|(view, _)| view);
                [node(&before), node(&after), Some(entry.object)]
            })
            .flatten()
            .collect();
        Ok(Description {
            fields: vec![("changes", Json::Array(changes))],
            views,
            problem,
            digest,
        })
    }

    fn describe_lock(&self, targets: &LeaseTargets) -> Result<Description, ConnectionError> {
        let state = self
            .session
            .document()
            .ok_or(ConnectionError::UnknownRequest)?;
        let model = state.model();
        let records = model.to_records().map_err(|_| ConnectionError::Busy)?;
        let index = Index::new(&records);
        let mut views = BTreeSet::new();
        let mut problem = None;
        let rows = targets.targets.iter().map(|target| {
            let node = index.nodes.get(target);
            if node.is_none() {
                problem = Some("잠글 요소가 문서에 없습니다".to_string());
            }
            let view = index.view(*target);
            views.extend(view.map(|(view, _)| view));
            Json::object(vec![
                ("object", id(*target)),
                (
                    "name",
                    opt(node.map(|node| Json::string(node.display_name.clone()))),
                ),
                ("view", opt(view.map(|(_, name)| Json::string(name)))),
            ])
        });
        let rows = Json::Array(rows.collect());
        let shared = targets.externals.iter().map(|external| {
            Json::object(vec![
                ("kind", Json::string(external.kind.name())),
                ("object", id(external.id)),
            ])
        });
        Ok(Description {
            digest: ContentHash::compute(json::write(&rows).as_bytes()),
            fields: vec![("targets", rows), ("shared", Json::Array(shared.collect()))],
            views,
            problem,
        })
    }

    /// Whether the proposal still does exactly what the review with this digest showed.
    pub(crate) fn still_as_reviewed(
        &self,
        session: AgentSessionId,
        proposal: ProposalId,
        digest: ContentHash,
    ) -> bool {
        self.describe_change(session, proposal)
            .is_ok_and(|now| now.problem.is_none() && now.digest == digest)
    }
}

/// The Flows that show one of `views`, or null if the saved Flows cannot be read right now.
fn flows(root: &std::path::Path, views: &BTreeSet<StableId>) -> Json {
    fn shows(value: &YamlValue, views: &BTreeSet<String>) -> bool {
        match value {
            YamlValue::Mapping(pairs) => pairs.iter().any(|(_, value)| shows(value, views)),
            YamlValue::Sequence(items) => items.iter().any(|value| shows(value, views)),
            other => other.as_scalar().is_some_and(|text| views.contains(text)),
        }
    }
    let views: BTreeSet<String> = views.iter().map(StableId::to_string).collect();
    let Ok(library) = stellar_ops::flow_source::read(root) else {
        return Json::Null;
    };
    let used = library.values().map(|source| &source.flow);
    let used = used.filter(|flow| shows(flow.source(), &views));
    Json::Array(
        used.map(|flow| {
            Json::object(vec![
                ("id", id(flow.id())),
                ("name", Json::string(flow.name())),
            ])
        })
        .collect(),
    )
}

impl AgentConnections {
    /// The requests that wait for the user as JSON: `{"requests":[{"id","session","kind"}]}`, oldest first. `kind` is
    /// `lock` or `change`.
    pub fn requests(&self) -> Result<String, ConnectionError> {
        let rows = self.run(|agent, _| {
            agent.agent.drop_answered();
            let rows = agent.agent.waiting.iter().map(|(request, waiting)| {
                let kind = match waiting.request {
                    Request::Lock(..) => "lock",
                    Request::Change(_) => "change",
                };
                Json::object(vec![
                    ("id", id(*request)),
                    ("session", id(waiting.session.0)),
                    ("kind", Json::string(kind)),
                ])
            });
            Ok(Json::Array(rows.collect()))
        })?;
        Ok(json::write(&Json::object(vec![("requests", rows)])))
    }

    /// Describes one request as JSON so that the user can decide. Every call hands out a new `review` ID, and only the
    /// last one can be allowed.
    ///
    /// - `problem`: why it cannot be allowed as it is, or null.
    /// - `flows`: saved Flows that show an affected View as `{"id","name"}`, or null if they cannot be read right now.
    /// - `targets` and `shared` (a lock) or `changes` (a change).
    pub fn review(&self, request: StableId) -> Result<String, ConnectionError> {
        let (review, description, root) = self.run(move |agent, _| {
            agent.agent.drop_answered();
            let waiting = agent.agent.waiting.get(&request);
            let waiting = waiting.ok_or(ConnectionError::UnknownRequest)?;
            let description = match &waiting.request {
                Request::Lock(_, targets) => agent.describe_lock(targets)?,
                Request::Change(proposal) => agent.describe_change(waiting.session, *proposal)?,
            };
            let review = crate::agent_session::fresh_id();
            if let Some(waiting) = agent.agent.waiting.get_mut(&request) {
                waiting.reviewed = Some((review, description.digest));
            }
            let root = agent.session.identity().canonical_target().to_path_buf();
            Ok((review, description, root))
        })?;
        let mut fields = vec![
            ("review", id(review)),
            ("problem", opt(description.problem.map(Json::string))),
            ("flows", flows(&root, &description.views)),
        ];
        fields.extend(description.fields);
        Ok(json::write(&Json::object(fields)))
    }

    /// Allows what `review` showed. Nothing is written if the request was answered, withdrawn or expired meanwhile, or if
    /// it would now do something else.
    pub fn allow(&self, request: StableId, review: StableId) -> Result<(), ConnectionError> {
        if !self.trusted() {
            return Err(ConnectionError::NotTrusted);
        }
        let change = self.run(move |agent, trusted| {
            if !trusted {
                return Err(ConnectionError::NotTrusted);
            }
            agent.agent.drop_answered();
            let waiting = agent.agent.waiting.get(&request);
            let waiting = waiting.ok_or(ConnectionError::UnknownRequest)?;
            let digest = match waiting.reviewed {
                Some((id, digest)) if id == review => digest,
                _ => return Err(ConnectionError::Changed),
            };
            match &waiting.request {
                Request::Change(proposal) => Ok(Some((waiting.session, *proposal, digest))),
                Request::Lock(lease, targets) => {
                    let (lease, now) = (*lease, agent.describe_lock(targets)?);
                    if now.problem.is_some() || now.digest != digest {
                        return Err(ConnectionError::Changed);
                    }
                    let approved = agent.approve_lease(lease, UserUiAction::from_user_interface());
                    crate::agent_wait::notify();
                    approved
                        .map(|_| None)
                        .map_err(|_| ConnectionError::Conflict)
                }
            }
        })?;
        let Some((session, proposal, digest)) = change else {
            return Ok(());
        };
        let applied = self.apply_reviewed(session, proposal, digest);
        let applied = applied.map_err(|error| match error {
            AgentJobError::UnknownWindow(_) => ConnectionError::UnknownWindow,
            AgentJobError::Busy => ConnectionError::Busy,
            AgentJobError::Stopped => ConnectionError::Stopped,
        })?;
        let applied = applied.recv().map_err(|_| ConnectionError::Stopped)?;
        match applied.error {
            None => Ok(()),
            Some(_) if !applied.applied.is_empty() => Err(ConnectionError::Partial),
            Some(AgentApplyError::Changed) => Err(ConnectionError::Changed),
            Some(_) => Err(ConnectionError::Conflict),
        }
    }

    /// Turns a request away. It needs no review and no trust.
    pub fn refuse(&self, request: StableId) -> Result<(), ConnectionError> {
        self.run(move |agent, _| {
            agent.agent.drop_answered();
            let waiting = agent.agent.waiting.remove(&request);
            let waiting = waiting.ok_or(ConnectionError::UnknownRequest)?;
            let ui = UserUiAction::from_user_interface();
            let refused = match waiting.request {
                Request::Lock(lease, _) => agent.deny_lease(lease, ui),
                Request::Change(proposal) => agent.reject_proposal(waiting.session, proposal, ui),
            };
            crate::agent_wait::notify();
            refused.map_err(|_| ConnectionError::UnknownRequest)
        })
    }
}
