//! What the user sees and decides about external agent connections (ADR-0224).
//!
//! The shell calls [`AgentConnections`] from a worker thread, because a call waits for the document thread and may read
//! the trust store. Nothing here opens a connection, starts a program or changes a document.

use stellar_agent_edit::agent_history::EndReason;
use stellar_agent_edit::permission::{
    AgentSessionId, Confirmation, ConnectionApproval, Permission,
};
use stellar_agent_edit::provenance::UserUiAction;
use stellar_agent_host::json::{self, JsonValue as Json};

use super::*;
use crate::agent_edit::AgentWindow;

/// One user decision about one connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionDecision {
    /// Accept a waiting connection for reading only.
    Approve,
    /// Turn a waiting connection away.
    Refuse,
    /// Let an approved connection ask for a lock and propose changes. Each one still needs the user's answer.
    AllowProposals,
    /// Answer no to the connection's request to propose changes.
    RefuseProposals,
    /// End the connection's session, its lock and all its permissions.
    Revoke,
}

/// Why a connection call failed. Nothing changed, except for `Partial`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionError {
    /// The window is not open.
    UnknownWindow,
    /// The connection is gone.
    UnknownConnection,
    /// The project is not trusted at its current location.
    NotTrusted,
    /// The connection is no longer waiting for this decision.
    NotWaiting,
    /// The request was answered, withdrawn or expired.
    UnknownRequest,
    /// The request does something else than the review showed, or cannot be allowed. Read it again.
    Changed,
    /// The engine refused the request, for example because another agent holds the same elements.
    Conflict,
    /// Part of a large change was written before the rest failed. The written part can be undone.
    Partial,
    /// The app is busy. The same call can be made again.
    Busy,
    /// The app is stopping.
    Stopped,
}

impl fmt::Display for ConnectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ConnectionError::UnknownWindow => "열려 있지 않은 창입니다",
            ConnectionError::UnknownConnection => "이미 끝난 에이전트 연결입니다",
            ConnectionError::NotTrusted => "프로젝트 신뢰가 필요합니다",
            ConnectionError::NotWaiting => "이 결정을 기다리는 연결이 아닙니다",
            ConnectionError::UnknownRequest => "이미 끝난 요청입니다",
            ConnectionError::Changed => {
                "검토한 내용과 달라졌거나 허용할 수 없습니다. 다시 확인하세요"
            }
            ConnectionError::Conflict => "요청을 적용할 수 없습니다",
            ConnectionError::Partial => "변경 일부만 적용했습니다. 실행 취소로 되돌릴 수 있습니다",
            ConnectionError::Busy => "앱이 바쁩니다. 다시 시도하세요",
            ConnectionError::Stopped => "앱이 종료 중입니다",
        })
    }
}

impl std::error::Error for ConnectionError {}

/// The external connections of one window.
#[derive(Debug)]
pub struct AgentConnections {
    publisher: JobPublisher,
    window: WindowSessionHandle,
}

impl AppRuntime {
    /// The external agent connections of `window`. Does not wait.
    pub fn agent_connections(&self, window: WindowSessionHandle) -> AgentConnections {
        AgentConnections {
            publisher: self.job_publisher(),
            window,
        }
    }
}

impl JobPublisher {
    /// Reads the trust store and the manifest again. Must not run on the document thread.
    pub(crate) fn window_trusted(&self, window: WindowSessionHandle) -> bool {
        let state = self.shared.current_state();
        let Some(project) = state.window(window).and_then(|w| state.project(w.project)) else {
            return false;
        };
        let store = self
            .shared
            .trust_data_dir()
            .and_then(|dir| FileTrustStore::open(&dir).ok());
        let identity = ProjectIdentity::new(project.project_id, &project.canonical_root).ok();
        project.verify_location().is_ok()
            && store
                .zip(identity)
                .is_some_and(|(store, identity)| store.status(&identity) == TrustStatus::Trusted)
    }
}

impl AgentConnections {
    /// The connections as JSON:
    /// `{"trusted":bool,"connections":[{"id","name","state","proposals"}]}`. `state` is `pending`, `approved` or
    /// `refused`. `proposals` is `not-requested`, `pending`, `allowed` or `refused`. A name is what the client reported
    /// and proves nothing about who it is.
    pub fn list(&self) -> Result<String, ConnectionError> {
        let trusted = self.trusted();
        let connections = self.run(|agent, _| {
            let sessions = agent.agent().external.iter();
            let rows = sessions.map(|(id, name)| {
                let key = agent.permission_key(*id);
                let store = agent.agent().permissions();
                let state = match store.connection(&key) {
                    Some(ConnectionApproval::Approved) => "approved",
                    Some(ConnectionApproval::Pending) => "pending",
                    Some(ConnectionApproval::Denied) | None => "refused",
                };
                let proposals = match store.confirmation(&key, Permission::Propose) {
                    Confirmation::NotRequested => "not-requested",
                    Confirmation::Pending(_) => "pending",
                    Confirmation::Approved(_) => "allowed",
                    Confirmation::Denied(_) => "refused",
                };
                Json::object(vec![
                    ("id", Json::string(id.0.to_string())),
                    ("name", Json::string(display_name(name))),
                    ("state", Json::string(state)),
                    ("proposals", Json::string(proposals)),
                ])
            });
            Ok(Json::Array(rows.collect()))
        })?;
        Ok(json::write(&Json::object(vec![
            ("trusted", Json::Bool(trusted)),
            ("connections", connections),
        ])))
    }

    /// Applies one user decision to the connection `id` from [`Self::list`]. Refusing and revoking also work after the
    /// project lost its trust.
    pub fn decide(
        &self,
        id: StableId,
        decision: ConnectionDecision,
    ) -> Result<(), ConnectionError> {
        let grants = matches!(
            decision,
            ConnectionDecision::Approve | ConnectionDecision::AllowProposals
        );
        if grants && !self.trusted() {
            return Err(ConnectionError::NotTrusted);
        }
        let id = AgentSessionId(id);
        self.run(move |agent, trusted| {
            // Trust can also be revoked between the check above and this job.
            if grants && !trusted {
                return Err(ConnectionError::NotTrusted);
            }
            if !agent.agent().external.contains_key(&id) {
                return Err(ConnectionError::UnknownConnection);
            }
            let key = agent.permission_key(id);
            let ui = UserUiAction::from_user_interface();
            let store = agent.agent.permissions_mut(ui);
            let approved = store.connection(&key) == Some(ConnectionApproval::Approved);
            let answered = match decision {
                ConnectionDecision::Approve => store.respond_connection(&key, true).map(drop),
                ConnectionDecision::Refuse => store.respond_connection(&key, false).map(drop),
                ConnectionDecision::AllowProposals if approved => {
                    match store.request(&key, Permission::Propose) {
                        Ok(Confirmation::Pending(request)) => {
                            store.respond(&key, request, true).map(drop)
                        }
                        other => other.map(drop),
                    }
                }
                ConnectionDecision::RefuseProposals if approved => {
                    match store.confirmation(&key, Permission::Propose) {
                        Confirmation::Pending(request) => {
                            store.respond(&key, request, false).map(drop)
                        }
                        _ => return Err(ConnectionError::NotWaiting),
                    }
                }
                ConnectionDecision::AllowProposals | ConnectionDecision::RefuseProposals => {
                    return Err(ConnectionError::NotWaiting)
                }
                ConnectionDecision::Revoke => {
                    let _ = agent.end_external(id, EndReason::UserStopped, entry_id());
                    Ok(())
                }
            };
            crate::agent_wait::notify();
            answered.map_err(|_| ConnectionError::NotWaiting)
        })
    }

    pub(super) fn trusted(&self) -> bool {
        self.publisher.window_trusted(self.window)
    }

    /// Writes a proposal if it still does what the review with this digest showed.
    pub(super) fn apply_reviewed(
        &self,
        session: AgentSessionId,
        proposal: stellar_agent_edit::agent_history::ProposalId,
        digest: stellar_storage::hash::ContentHash,
    ) -> Result<
        std::sync::mpsc::Receiver<crate::agent_edit::ProposalApplied>,
        crate::agent_edit::AgentJobError,
    > {
        crate::agent_edit::apply_proposal(
            self.publisher.clone(),
            self.window,
            session,
            proposal,
            Some(digest),
            UserUiAction::from_user_interface(),
        )
    }

    /// Runs `job` on the document thread with this window and the trust its project session holds.
    pub(super) fn run<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut AgentWindow<'_>, bool) -> Result<T, ConnectionError> + Send + 'static,
    ) -> Result<T, ConnectionError> {
        let window = self.window;
        let submitted =
            self.publisher
                .try_submit(crate::command_queue::SubmitOptions::command(), move |ctx| {
                    let sessions = ctx.app_sessions_mut();
                    let entry = sessions
                        .windows
                        .get_mut(&window)
                        .ok_or(ConnectionError::UnknownWindow)?;
                    let trusted = sessions
                        .projects
                        .get(&entry.project)
                        .is_some_and(|project| project.trust == TrustStatus::Trusted);
                    job(
                        &mut AgentWindow::new(&mut entry.session, &mut entry.agent),
                        trusted,
                    )
                });
        match submitted {
            Ok(ticket) => ticket.wait().map_err(|_| ConnectionError::Stopped)?,
            Err(SubmitError::QueueFull { .. }) => Err(ConnectionError::Busy),
            Err(SubmitError::Stopped) => Err(ConnectionError::Stopped),
        }
    }
}

/// Ends the approved external connections of every window on `identity`, which just lost its trust. A connection that
/// still waits for approval holds no permission, and approving it needs trust.
pub(super) fn end_untrusted(sessions: &mut AppSessions, identity: &ProjectIdentity) {
    for entry in sessions.windows.values_mut() {
        let owner = entry.session.identity();
        if owner.project_id() != identity.project_id() || !owner.same_target(identity) {
            continue;
        }
        let mut agent = AgentWindow::new(&mut entry.session, &mut entry.agent);
        let ids: Vec<AgentSessionId> = agent.agent().external.keys().copied().collect();
        for id in ids {
            let key = agent.permission_key(id);
            if agent.agent().permissions().connection(&key) == Some(ConnectionApproval::Approved) {
                let _ = agent.end_external(id, EndReason::TrustRevoked, entry_id());
            }
        }
    }
    crate::agent_wait::notify();
}

fn entry_id() -> stellar_commands::id::CommandId {
    stellar_commands::id::CommandId::from_stable_id(crate::agent_session::fresh_id())
}

/// A client chooses its own name, so drop the characters that could rearrange or hide the text around it.
fn display_name(name: &str) -> String {
    name.chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        })
        .take(128)
        .collect()
}

#[cfg(test)]
impl AppRuntime {
    /// Trusts `project` in a trust store under `data`, never in the user's own.
    pub(crate) fn trust_in(&self, project: ProjectSessionId, data: &Path) {
        *self.shared.trust_dir.lock().unwrap() = Some(data.to_path_buf());
        self.project_trust(project, Some(true)).unwrap();
        let event = crate::app_window_tests::next_event(self);
        assert!(matches!(
            event,
            RuntimeEvent::ProjectTrust { trusted: true, .. }
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_attached::{AgentConnection, AppAgentHost};
    use crate::agent_frame::AgentFrontEnd;
    use crate::app_window_tests::{next_event, open_project, open_window};
    use crate::window_session::test_fixtures::{locks_at, saved_project, sid, TempDir};
    use stellar_local_ipc::frame::Frame;

    /// Reading, proposing and losing trust are separate: approval alone locks nothing, and a revocation ends the
    /// connection together with the lock it holds.
    #[test]
    fn approval_only_reads_and_lost_trust_ends_the_connection() {
        let wait = Duration::from_secs(5);
        let project = saved_project("agent-connections");
        let data = TempDir::new("agent-connections-data");
        let app = AppRuntime::start().unwrap();
        let owner = open_project(&app, project.path());
        let (window, _, _) = open_window(&app, owner);
        let locks = data.path().join("locks");
        app.with_agent_edit(window, move |a| a.session.set_lock_dir(locks_at(&locks)))
            .unwrap()
            .wait()
            .unwrap()
            .unwrap();
        let connections = app.agent_connections(window);
        let mut front = AgentFrontEnd::new(AppAgentHost::new(app.agent_io()))
            .with_approval_wait(Duration::from_millis(10));
        let connection = AgentConnection(1);
        let (id, ticket) = front
            .connect_external(connection, window, "client\u{202e}")
            .unwrap();
        ticket.wait().unwrap().unwrap().unwrap();
        let begin = |front: &mut AgentFrontEnd| {
            let frame = Frame::BeginEdit {
                request: 1,
                document: sid(1),
                targets: vec![sid(11)],
                externals: Vec::new(),
                description: "rename".into(),
            };
            front.handle(connection, frame, wait).unwrap_err().code
        };

        let approve = ConnectionDecision::Approve;
        assert_eq!(
            connections.decide(id.0, approve),
            Err(ConnectionError::NotTrusted)
        );
        app.trust_in(owner, data.path());
        assert_eq!(connections.decide(id.0, approve), Ok(()));
        assert_eq!(begin(&mut front), "confirmation-required");
        let list = connections.list().unwrap();
        assert!(
            list.contains(r#""name":"client","state":"approved","proposals":"pending""#),
            "{list}"
        );
        assert_eq!(
            connections.decide(id.0, ConnectionDecision::AllowProposals),
            Ok(())
        );
        // Allowed to ask. The lock itself still waits for the user, who does not answer here.
        assert_eq!(begin(&mut front), "approval-expired");

        app.project_trust(owner, Some(false)).unwrap();
        next_event(&app);
        assert_eq!(begin(&mut front), "session-ended");
        assert_eq!(
            connections.decide(id.0, ConnectionDecision::Revoke),
            Err(ConnectionError::UnknownConnection)
        );
    }
}
