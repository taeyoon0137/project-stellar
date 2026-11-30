//! 승인 대기 결과 (XIX.9.5, ADR-0005 §3 결과 종류, ADR-0139 결정 5).
//!
//! 사용자 승인이 필요한 attached tool 호출(`document.begin_agent_edit`, `document.propose_commands`)은 판정이 날 때까지 앱
//! 앞단([`crate::agent_frame::AgentFrontEnd`])이 기다립니다(MCP 명세의 오래 걸리는 요청).
//!
//! - **판정 신호**: 에이전트 편집 상태를 바꾼 document thread job(사용자 UI 동작, 에이전트 요청 처리, 승인 batch, 외부 변경으로
//!   끝낸 세션, 창 닫기)이 끝나면 프로세스 안 판정 신호([`notify`])를 깨웁니다. 상태 조회 요청은 신호를 깨우지 않습니다. 앞단은
//!   조회 전에 본 신호 값([`epoch`])이 바뀔 때까지만 기다리므로 놓치는 깨움이 없고, 바뀌지 않으면 조회 job을 넣지 않습니다.
//! - **대기 상한**: [`APPROVAL_WAIT`](25 s)는 bridge 호출 상한 `CALL_DEADLINE`(30 s)에서 frame 왕복·document thread job 여유
//!   5 s를 뺀 값입니다. 상한까지 사용자 응답이 없으면 그 대기 요청을 거부(`approval-expired`)로 닫습니다(lease 요청 해제, 제안
//!   삭제). 닫기는 아직 대기 중인 요청에만 하므로 상한 직전의 승인은 승인 판정으로 돌아갑니다.
//! - **세션 종료**: 기다리는 동안 세션이 끝나면 `session-ended`입니다. 종료 절차가 대기 요청을 모두 닫았습니다(ADR-0100).
//! - **gesture 대기**: 사용자 조작(gesture) 때문에 기다리는 lease 요청은 상태 조회([`AgentWindow::poll_pending`])와 상한
//!   닫기가 조정자를 다시 봐 다시 시도합니다. gesture는 프로젝트 조정자에 걸리므로 그 조작이 다른 창·다른 프로세스에서
//!   끝나도 앞단의 다음 조회(판정 신호 또는 1 s 재확인)에서 획득하고, 25 s 상한 전에 승인 판정으로 돌아갑니다(ADR-0146 개정
//!   2026-11-30). 다시 시도는 문서를 바꾸지 않습니다.
//! - **거부 사유**: 판정은 [`Verdict`] 표 하나에서만 옵니다.

use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use stellar_agent_edit::agent_history::{ProposalId, ProposalStatus};
use stellar_agent_edit::lease::LeaseState;
use stellar_agent_edit::permission::AgentSessionId;
use stellar_agent_edit::provenance::UserUiAction;
use stellar_agent_edit::verdict::Verdict;
use stellar_commands::lock::lease::LeaseId;

use crate::agent_edit::{AgentEditError, AgentWindow};

/// 앱 쪽 승인 대기 상한(모듈 문서). bridge 호출 상한보다 5 s 짧습니다.
pub const APPROVAL_WAIT: Duration = Duration::from_secs(25);

const _: () =
    assert!(APPROVAL_WAIT.as_secs() + 5 == stellar_agent_protocol::limits::CALL_DEADLINE.as_secs());

/// 기다리는 대상.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingTarget {
    /// 사용자 승인을 기다리는 lease 요청.
    Lease(LeaseId),
    /// 사용자 승인을 기다리는 제안.
    Proposal(ProposalId),
}

/// 대기 대상의 지금 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingStatus {
    /// 아직 판정이 없습니다.
    Waiting,
    /// 판정이 났습니다([`Verdict::LeaseGranted`]·[`Verdict::Applied`]는 성공).
    Decided(Verdict),
    /// 세션이 끝났습니다.
    SessionEnded,
}

struct Signal {
    epoch: Mutex<u64>,
    changed: Condvar,
}

static DECISIONS: Signal = Signal {
    epoch: Mutex::new(0),
    changed: Condvar::new(),
};

/// 에이전트 편집 상태가 바뀌었을 수 있음을 기다리는 쪽에 알립니다(document thread job 끝).
pub(crate) fn notify() {
    let mut epoch = DECISIONS
        .epoch
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    *epoch = epoch.wrapping_add(1);
    DECISIONS.changed.notify_all();
}

/// 지금 신호 값.
pub(crate) fn epoch() -> u64 {
    *DECISIONS
        .epoch
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// 신호 값이 `seen`과 달라지거나 `timeout`이 지날 때까지 기다립니다.
pub(crate) fn wait_changed(seen: u64, timeout: Duration) {
    let guard = DECISIONS
        .epoch
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let _ = DECISIONS
        .changed
        .wait_timeout_while(guard, timeout, |epoch| *epoch == seen);
}

impl AgentWindow<'_> {
    /// 대기 대상의 지금 상태(문서·상태를 바꾸지 않음).
    pub fn pending_status(&self, session: AgentSessionId, target: PendingTarget) -> PendingStatus {
        let sessions = self.agent.sessions();
        if !sessions.is_active(session) {
            return PendingStatus::SessionEnded;
        }
        match target {
            PendingTarget::Lease(lease) => {
                if let Some(verdict) = self.agent.lease_outcomes.get(&lease) {
                    return PendingStatus::Decided(*verdict);
                }
                match self.agent.leases.as_ref().and_then(|l| l.state(lease)) {
                    Some(LeaseState::Granted) => PendingStatus::Decided(Verdict::LeaseGranted),
                    Some(LeaseState::AwaitingApproval | LeaseState::WaitingForGesture(_)) => {
                        PendingStatus::Waiting
                    }
                    None => PendingStatus::Decided(Verdict::LeaseDenied),
                }
            }
            PendingTarget::Proposal(proposal) => {
                match sessions.proposal_status(session, proposal) {
                    ProposalStatus::Pending => PendingStatus::Waiting,
                    ProposalStatus::Closed(verdict) => PendingStatus::Decided(verdict),
                    ProposalStatus::Unknown => PendingStatus::Decided(Verdict::ProposalRejected),
                }
            }
        }
    }

    /// 승인 대기 상태 조회(앞단의 `Status` 요청). gesture 때문에 기다리는 lease 요청이면 먼저 조정자를 다시 봐 다시
    /// 시도합니다([`AgentWindow::retry_waiting_leases`]). 그 조작이 어느 창·프로세스에서 끝났든 여기서 획득합니다(모듈 문서).
    /// 문서는 바뀌지 않습니다.
    pub fn poll_pending(
        &mut self,
        session: AgentSessionId,
        target: PendingTarget,
    ) -> PendingStatus {
        if let PendingTarget::Lease(lease) = target {
            let waiting = matches!(
                self.agent.leases.as_ref().and_then(|l| l.state(lease)),
                Some(LeaseState::WaitingForGesture(_))
            );
            if waiting && self.agent.sessions().is_active(session) {
                self.retry_waiting_leases();
            }
        }
        self.pending_status(session, target)
    }

    /// 대기 상한까지 사용자 응답이 없는 요청을 거부(`approval-expired`)로 닫고 닫은 뒤 상태를 돌려줍니다. 이미 판정이 났으면
    /// 그 판정입니다(상한 직전 승인). gesture 대기는 닫기 전에 한 번 더 다시 시도합니다([`AgentWindow::poll_pending`]).
    pub fn expire_pending(
        &mut self,
        session: AgentSessionId,
        target: PendingTarget,
    ) -> PendingStatus {
        let status = self.poll_pending(session, target);
        if status != PendingStatus::Waiting {
            return status;
        }
        match target {
            PendingTarget::Lease(lease) => {
                self.close_lease_request(session, lease, Verdict::ApprovalExpired)
            }
            PendingTarget::Proposal(proposal) => {
                let _ = self.agent.sessions.expire_proposal(session, proposal);
            }
        }
        self.pending_status(session, target)
    }

    /// 사용자가 lease 요청을 거부했습니다(앱 사용자 UI 전용). 요청을 풀고 판정 `lease-denied`를 남깁니다.
    pub fn deny_lease(&mut self, lease: LeaseId, _ui: UserUiAction) -> Result<(), AgentEditError> {
        let session =
            self.agent
                .sessions()
                .session_of_lease(lease)
                .ok_or(AgentEditError::Session(
                    stellar_agent_edit::agent_history::SessionError::NoEdit,
                ))?;
        self.close_lease_request(session, lease, Verdict::LeaseDenied);
        Ok(())
    }

    /// 아직 잠그지 않은 lease 요청을 판정 `verdict`로 닫습니다(요청 해제, 세션에서 뗌).
    pub(crate) fn close_lease_request(
        &mut self,
        session: AgentSessionId,
        lease: LeaseId,
        verdict: Verdict,
    ) {
        if let Some(leases) = self.agent.leases.as_mut() {
            let _ = leases.release(lease);
        }
        let _ = self.agent.sessions.withdraw_edit(session, lease);
        self.agent.lease_outcomes.insert(lease, verdict);
    }
}

#[cfg(test)]
#[path = "agent_wait_tests.rs"]
mod tests;
