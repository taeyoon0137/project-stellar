//! 직접 파일 편집 경고 상태 (XIX.8.2, ADR-0139 결정 3, 아키텍처 §31.6).
//!
//! agent가 MCP를 쓰지 않고 terminal에서 파일을 직접 고치면 그 변경은 일반 외부 파일 변경입니다. 창 session의 외부 변경
//! 반영 경로(`ProjectWindowSession::sync_external`·reconciliation, 문서 밖 의미 받기) 하나로 들어오고, lease·승인·출처 표시를
//! 거치지 않습니다. 쓴 프로세스가 agent인지는 알 수 없으므로 외부 변경을 에이전트 출처로 분류하지 않습니다.
//!
//! 이 module은 그 사실을 UI가 보여 줄 상태 값([`DirectEditWarning`])만 만듭니다. 표시는 UI 재설계 때 합니다.
//!
//! - 세는 곳: 창 session이 디스크 변경을 반영하는 자리(`sync_external`·reconciliation의 `note_external`, 문서 밖 의미 받기)가
//!   관찰 대기열의 `agent_observe::AgentWatch::note_write`로 반영 하나를 셉니다. 활성 에이전트 세션이 있고 그 변경의 writer가
//!   외부(이 프로세스의 앱 창이 아님, ADR-0142 결정 5의 판정)일 때만 셉니다. 다른 앱 창의 저장과 이 창 자신의 저장은 lease
//!   판정을 거친 사용자 편집이라 세지 않습니다. lease가 없는 세션도 셉니다(lease 겹침 판정과 별개, ADR-0139 개정
//!   2026-11-30).
//! - 상태 게시 앞(`agent_observe::drain`)에서 센 값을 창 상태로 옮기고, 그 반영이 lease와 겹쳐 끝낸 세션 수를 더합니다.
//! - 사용자가 확인하면([`DirectEditState::acknowledge`], 앱 사용자 UI 전용) 지웁니다. 창을 닫으면 함께 버립니다.
//!   직렬화 경로가 없습니다.

use stellar_agent_edit::provenance::UserUiAction;

use crate::agent_edit::{AgentJobError, WindowAgentEdit};
use crate::app::{AppRuntime, WindowSessionHandle};
use crate::document_thread::JobTicket;

/// 창 하나의 직접 파일 편집 경고(UI가 보여 줄 값).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectEditWarning {
    /// 이 창에 활성 에이전트 세션이 없고 확인하지 않은 외부 변경도 없습니다.
    Inactive,
    /// 활성 에이전트 세션이 있습니다. terminal에서 파일을 직접 고치면 lease·승인·출처 표시 밖의 일반 외부 변경이 된다는
    /// 상시 안내입니다.
    Unprotected {
        /// 활성 세션 수.
        sessions: usize,
    },
    /// 활성 세션이 있는 동안 외부 파일 변경이 일반 외부 변경 경로로 들어왔습니다. 사용자가 확인할 때까지 남습니다.
    ExternalWriteSeen {
        /// 반영한 외부 변경 수.
        writes: u32,
        /// 그 변경이 lease와 겹쳐 끝낸 세션 수(XIX.7.2).
        ended_sessions: u32,
    },
}

/// 창 메모리의 경고 기록.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DirectEditState {
    writes: u32,
    ended_sessions: u32,
}

impl DirectEditState {
    /// 상태 게시 앞에서 관찰 대기열이 센 외부 변경과 그 때문에 끝낸 세션 수를 더합니다.
    pub(crate) fn record(&mut self, writes: u32, ended_sessions: u32) {
        if writes == 0 && ended_sessions == 0 {
            return;
        }
        self.writes = self.writes.saturating_add(writes);
        self.ended_sessions = self.ended_sessions.saturating_add(ended_sessions);
    }

    /// 지금 경고. `sessions`는 이 창의 활성 에이전트 세션 수입니다.
    pub fn warning(&self, sessions: usize) -> DirectEditWarning {
        if self.writes > 0 {
            DirectEditWarning::ExternalWriteSeen {
                writes: self.writes,
                ended_sessions: self.ended_sessions,
            }
        } else if sessions > 0 {
            DirectEditWarning::Unprotected { sessions }
        } else {
            DirectEditWarning::Inactive
        }
    }

    /// 사용자가 경고를 확인했습니다(앱 사용자 UI 전용). 문서·history는 바뀌지 않습니다.
    pub fn acknowledge(&mut self, _ui: UserUiAction) {
        *self = DirectEditState::default();
    }
}

impl WindowAgentEdit {
    /// 이 창의 직접 파일 편집 경고.
    pub fn direct_edit_warning(&self) -> DirectEditWarning {
        self.direct_edit.warning(self.sessions.active_len())
    }

    /// 직접 파일 편집 경고를 확인합니다(앱 사용자 UI 전용).
    pub fn acknowledge_direct_edit(&mut self, ui: UserUiAction) {
        self.direct_edit.acknowledge(ui);
    }
}

impl AppRuntime {
    /// 창의 직접 파일 편집 경고를 document thread에서 읽습니다.
    pub fn agent_direct_edit_warning(
        &self,
        window: WindowSessionHandle,
    ) -> Result<JobTicket<Result<DirectEditWarning, AgentJobError>>, AgentJobError> {
        self.with_agent_edit(window, |agent| agent.agent().direct_edit_warning())
    }
}

#[cfg(test)]
#[path = "agent_direct_edit_tests.rs"]
mod tests;
