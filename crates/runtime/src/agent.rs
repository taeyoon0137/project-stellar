//! 내장 에이전트 세션의 앱 runtime 연결 (XXIX.3.2·XXIX.3.5, ADR-0005 §4.5·§8, ADR-0101 결정 3·5).
//!
//! `stellar-agent-host`는 project crate에 도달하지 않으므로(ADR-0005 §8), 프로젝트 identity와 신뢰 판정은
//! 이 모듈이 넘깁니다.
//!
//! - [`project_key`]: `ProjectIdentity`(IV.2.3)의 project id와 canonical target으로 승인 요청 저장 key를
//!   만듭니다. 신뢰 저장과 같은 canonical target이라 symlink로 연 같은 프로젝트는 같은 key, 다른 worktree는
//!   다른 key입니다.
//! - [`mcp_capability`]: XVI.7.1 capability 표(`ProjectCapability::Mcp`)의 판정 결과를 그대로 넘깁니다.
//!   이 모듈이 신뢰를 따로 판정하지 않습니다.
//! - [`prepare_agent_start`]·[`confirm_agent_start`]·[`on_project_trust_change`]: 위 둘을 agent-host 시작
//!   확인과 신뢰 철회 처리에 연결합니다.
//!
//! 신뢰 상태, 에이전트 모드, 권한, 약관 고지 기록은 모두 프로젝트 폴더와 Git 밖(앱 메모리·OS 사용자
//! 데이터)에 있으므로 프로젝트 파일을 고쳐 바꿀 수 없습니다(ADR-0005 §3·Security, 아래 tamper test).

use stellar_agent_host::approval::{ProjectKey, WindowSessionId};
use stellar_agent_host::profile::LaunchProfile;
use stellar_agent_host::session::{
    AgentSession, AgentSessionId, SessionEffect, SessionMode, TransitionError,
};
use stellar_agent_host::start::{
    confirm_start, on_trust_change, prepare_start, McpCapability, StartConfirmation, StartRefusal,
    StartedSession, TermsNoticeStore,
};
use stellar_project::capability::{capability_level, CapabilityLevel, ProjectCapability};
use stellar_project::identity::ProjectIdentity;
use stellar_project::trust::TrustStatus;

/// 승인 요청 저장 key(project id + canonical target).
pub fn project_key(identity: &ProjectIdentity) -> ProjectKey {
    ProjectKey::new(
        identity.project_id(),
        identity.canonical_target().to_path_buf(),
    )
}

/// XVI.7.1 capability 표의 MCP·에이전트 판정. `Allowed`만 허용이고 제한·금지는 모두 금지입니다.
pub fn mcp_capability(trust: TrustStatus) -> McpCapability {
    match capability_level(ProjectCapability::Mcp, trust) {
        CapabilityLevel::Allowed => McpCapability::Allowed,
        CapabilityLevel::Restricted | CapabilityLevel::Denied => McpCapability::Denied,
    }
}

/// 시작 확인 데이터를 만듭니다(신뢰되지 않은 프로젝트는 거부). 신뢰 상태는 같은 `identity`로
/// `trust_of`(앱의 신뢰 저장소 조회)에서 읽으므로, 다른 프로젝트의 신뢰 상태가 끼어들 수 없습니다.
pub fn prepare_agent_start(
    identity: &ProjectIdentity,
    trust_of: impl Fn(&ProjectIdentity) -> TrustStatus,
    window: WindowSessionId,
    profile: &LaunchProfile,
    mode: SessionMode,
    notices: &TermsNoticeStore,
) -> Result<StartConfirmation, StartRefusal> {
    prepare_start(
        project_key(identity),
        window,
        mcp_capability(trust_of(identity)),
        profile,
        mode,
        notices,
    )
}

/// 사용자가 시작을 확인했습니다. 그 순간의 신뢰 상태를 같은 `identity`로 다시 읽어 확인합니다. 확인 데이터의
/// 대상 프로젝트가 `identity`와 다르면 시작하지 않습니다([`StartRefusal::ProjectMismatch`]).
#[allow(clippy::too_many_arguments)]
pub fn confirm_agent_start(
    confirmation: StartConfirmation,
    identity: &ProjectIdentity,
    trust_of: impl Fn(&ProjectIdentity) -> TrustStatus,
    profile: &LaunchProfile,
    notices: &TermsNoticeStore,
    session: AgentSessionId,
    now_ms: u64,
    reconnect_grace_ms: u64,
) -> Result<StartedSession, StartRefusal> {
    if confirmation.project != project_key(identity) {
        return Err(StartRefusal::ProjectMismatch);
    }
    confirm_start(
        confirmation,
        mcp_capability(trust_of(identity)),
        profile,
        notices,
        session,
        now_ms,
        reconnect_grace_ms,
    )
}

/// 세션 중 프로젝트 신뢰 상태가 바뀌었습니다. 철회면 즉시 XIX.6.4 종료 절차를 시작합니다.
pub fn on_project_trust_change(
    session: &mut AgentSession,
    trust: TrustStatus,
    now_ms: u64,
) -> Result<Vec<SessionEffect>, TransitionError> {
    on_trust_change(session, mcp_capability(trust), now_ms)
}
