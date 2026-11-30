//! tool 결과 범주: Stellar 승인·lease 모델의 판정 (XIX.9.5, ADR-0005 §3 결과 종류, ADR-0139 결정 5).
//!
//! attached 편집 tool의 결과는 아래 [`Verdict`] 값 하나입니다. 각 값은 XIX.3(첫 연결·권한 확인) 또는 XIX.4(lease·제안·완료)
//! 판정 하나를 그대로 나타내고, 결과 종류([`ResultKind`], ADR-0085)와 고정 code를 갖습니다. 거부 사유 문자열은 이 표에서만
//! 나옵니다. bridge·앞단은 이 표를 읽기만 하고 자기 사유를 만들지 않습니다(입력 형식 오류·연결 실패·busy 같은 transport
//! 실패는 판정이 아니므로 이 표 밖의 기존 결과 종류를 씁니다).
//!
//! | 판정 | 출처 | 결과 종류 | code |
//! |---|---|---|---|
//! | 첫 연결 승인 대기 | XIX.3.3 | not-trusted | `connection-pending` |
//! | 첫 연결 거부 | XIX.3.3 | not-trusted | `connection-denied` |
//! | 프로젝트 미신뢰 | XIX.3.2 | not-trusted | `project-not-trusted` |
//! | backend가 제공하지 않는 권한 | XIX.3.2 | out-of-scope | `permission-not-offered` |
//! | 권한 확인 필요 | XIX.3.4 | out-of-scope | `confirmation-required` |
//! | 권한 확인 거부 | XIX.3.4 | out-of-scope | `confirmation-denied` |
//! | lease 획득 | XIX.4.2 | ok | `lease-granted` |
//! | 사용자가 lease 거부 | XIX.4.2 | rejected | `lease-denied` |
//! | 다른 lease와 겹침 | XIX.4.6 | rejected | `lease-conflict` |
//! | lease 범위 밖 변경 | XIX.5.2 | out-of-scope | `out-of-lease` |
//! | 이미 진행 중인 편집 | XIX.4.5 | rejected | `edit-in-progress` |
//! | 진행 중인 편집 없음 | XIX.4.5 | not-found | `no-edit` |
//! | 제안 적용 | XIX.5.2 | ok | `applied` |
//! | 사용자가 제안 거부 | XIX.5.2 | rejected | `proposal-rejected` |
//! | command validator 거부 | XIX.5.2 | rejected | `command-rejected` |
//! | 외부 library 읽기 전용 | XIX.5.4 | rejected | `library-read-only` |
//! | 기준 revision이 창과 다름 | XIX.5.1 | stale | `stale-base` |
//! | 정상 완료 | XIX.6.2 | ok | `completed` |
//! | 대기 상한까지 사용자 응답 없음 | XIX.9.5 | rejected | `approval-expired` |
//! | 대기 중 세션 종료 | XIX.6.4 | rejected | `session-ended` |

use crate::agent_protocol::outcome::ResultKind;
use crate::attached::edit::AttachedEditError;
use crate::lease::LeaseServiceError;
use crate::permission::{ConnectionApproval, Decision, DenyReason};

/// Stellar 승인·lease 판정 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Verdict {
    /// 첫 연결 승인 대기.
    ConnectionPending,
    /// 첫 연결 거부.
    ConnectionDenied,
    /// 프로젝트가 신뢰되지 않음.
    ProjectNotTrusted,
    /// backend가 이 권한을 제공하지 않음.
    PermissionNotOffered,
    /// 이 권한의 확인이 필요함.
    ConfirmationRequired,
    /// 사용자가 권한 확인을 거부함.
    ConfirmationDenied,
    /// lease를 쥠.
    LeaseGranted,
    /// 사용자가 lease 요청을 거부함.
    LeaseDenied,
    /// 다른 lease와 겹쳐 거부함.
    LeaseConflict,
    /// lease 범위 밖이거나 다른 lease 안을 바꿈.
    OutOfLease,
    /// 세션에 이미 진행 중인 편집이 있음.
    EditInProgress,
    /// 세션에 진행 중인 편집이 없음.
    NoEdit,
    /// 제안을 모두 적용함.
    Applied,
    /// 사용자가 제안을 거부함.
    ProposalRejected,
    /// command validator가 거부함.
    CommandRejected,
    /// 외부 library 읽기 전용 정책이 거부함.
    LibraryReadOnly,
    /// 제안 기준 revision이 창이 열어 둔 revision과 다름.
    StaleBase,
    /// 정상 완료.
    Completed,
    /// 대기 상한까지 사용자 응답이 없어 거부로 닫음.
    ApprovalExpired,
    /// 기다리는 동안 세션이 끝남.
    SessionEnded,
}

impl Verdict {
    /// 모든 판정(표 순서).
    pub const ALL: [Verdict; 20] = [
        Verdict::ConnectionPending,
        Verdict::ConnectionDenied,
        Verdict::ProjectNotTrusted,
        Verdict::PermissionNotOffered,
        Verdict::ConfirmationRequired,
        Verdict::ConfirmationDenied,
        Verdict::LeaseGranted,
        Verdict::LeaseDenied,
        Verdict::LeaseConflict,
        Verdict::OutOfLease,
        Verdict::EditInProgress,
        Verdict::NoEdit,
        Verdict::Applied,
        Verdict::ProposalRejected,
        Verdict::CommandRejected,
        Verdict::LibraryReadOnly,
        Verdict::StaleBase,
        Verdict::Completed,
        Verdict::ApprovalExpired,
        Verdict::SessionEnded,
    ];

    /// 결과 종류(ADR-0085).
    pub fn kind(self) -> ResultKind {
        match self {
            Verdict::ConnectionPending | Verdict::ConnectionDenied | Verdict::ProjectNotTrusted => {
                ResultKind::NotTrusted
            }
            Verdict::PermissionNotOffered
            | Verdict::ConfirmationRequired
            | Verdict::ConfirmationDenied
            | Verdict::OutOfLease => ResultKind::OutOfScope,
            Verdict::LeaseGranted | Verdict::Applied | Verdict::Completed => ResultKind::Ok,
            Verdict::LeaseDenied
            | Verdict::LeaseConflict
            | Verdict::EditInProgress
            | Verdict::ProposalRejected
            | Verdict::CommandRejected
            | Verdict::LibraryReadOnly
            | Verdict::ApprovalExpired
            | Verdict::SessionEnded => ResultKind::Rejected,
            Verdict::NoEdit => ResultKind::NotFound,
            Verdict::StaleBase => ResultKind::Stale,
        }
    }

    /// 고정 code(결과의 `message`, 실패의 사유).
    pub fn code(self) -> &'static str {
        match self {
            Verdict::ConnectionPending => "connection-pending",
            Verdict::ConnectionDenied => "connection-denied",
            Verdict::ProjectNotTrusted => "project-not-trusted",
            Verdict::PermissionNotOffered => "permission-not-offered",
            Verdict::ConfirmationRequired => "confirmation-required",
            Verdict::ConfirmationDenied => "confirmation-denied",
            Verdict::LeaseGranted => "lease-granted",
            Verdict::LeaseDenied => "lease-denied",
            Verdict::LeaseConflict => "lease-conflict",
            Verdict::OutOfLease => "out-of-lease",
            Verdict::EditInProgress => "edit-in-progress",
            Verdict::NoEdit => "no-edit",
            Verdict::Applied => "applied",
            Verdict::ProposalRejected => "proposal-rejected",
            Verdict::CommandRejected => "command-rejected",
            Verdict::LibraryReadOnly => "library-read-only",
            Verdict::StaleBase => "stale-base",
            Verdict::Completed => "completed",
            Verdict::ApprovalExpired => "approval-expired",
            Verdict::SessionEnded => "session-ended",
        }
    }

    /// code로 찾습니다.
    pub fn from_code(code: &str) -> Option<Verdict> {
        Verdict::ALL.into_iter().find(|v| v.code() == code)
    }

    /// 첫 연결 승인 상태의 판정. 승인이면 판정이 아닙니다(`None`).
    pub fn of_connection(state: ConnectionApproval) -> Option<Verdict> {
        match state {
            ConnectionApproval::Pending => Some(Verdict::ConnectionPending),
            ConnectionApproval::Denied => Some(Verdict::ConnectionDenied),
            ConnectionApproval::Approved => None,
        }
    }

    /// 권한 판정(XIX.3.2~XIX.3.4). 허용이면 `None`.
    pub fn of_decision(decision: Decision) -> Option<Verdict> {
        match decision {
            Decision::Allow => None,
            Decision::AwaitingConnection => Some(Verdict::ConnectionPending),
            Decision::AwaitingConfirmation => Some(Verdict::ConfirmationRequired),
            Decision::Denied(DenyReason::NotTrusted) => Some(Verdict::ProjectNotTrusted),
            Decision::Denied(DenyReason::NotOffered) => Some(Verdict::PermissionNotOffered),
            Decision::Denied(DenyReason::ConnectionDenied) => Some(Verdict::ConnectionDenied),
            Decision::Denied(DenyReason::ConfirmationDenied) => Some(Verdict::ConfirmationDenied),
        }
    }

    /// lease 요청 판정. 대상 입력 오류·조정자 오류는 판정이 아닙니다(`None`, 기존 결과 종류).
    pub fn of_lease_error(error: &LeaseServiceError) -> Option<Verdict> {
        match error {
            LeaseServiceError::Conflict(_) => Some(Verdict::LeaseConflict),
            _ => None,
        }
    }

    /// 승인된 적용 판정. 입력 형식·내부 오류는 판정이 아닙니다(`None`).
    pub fn of_edit_error(error: &AttachedEditError) -> Option<Verdict> {
        match error {
            AttachedEditError::OutOfScope(_) => Some(Verdict::OutOfLease),
            AttachedEditError::Rejected(_) => Some(Verdict::CommandRejected),
            AttachedEditError::StaleBase { .. } => Some(Verdict::StaleBase),
            AttachedEditError::Input { .. }
            | AttachedEditError::ForeignDocument(_)
            | AttachedEditError::Internal(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verdict_table_golden() {
        // 검증 기준(XIX.9.5): 결과 종류 golden. 판정마다 결과 종류와 code가 고정입니다.
        let table: Vec<(&str, &str)> = Verdict::ALL
            .iter()
            .map(|v| (v.code(), v.kind().name()))
            .collect();
        assert_eq!(
            table,
            [
                ("connection-pending", "not-trusted"),
                ("connection-denied", "not-trusted"),
                ("project-not-trusted", "not-trusted"),
                ("permission-not-offered", "out-of-scope"),
                ("confirmation-required", "out-of-scope"),
                ("confirmation-denied", "out-of-scope"),
                ("lease-granted", "ok"),
                ("lease-denied", "rejected"),
                ("lease-conflict", "rejected"),
                ("out-of-lease", "out-of-scope"),
                ("edit-in-progress", "rejected"),
                ("no-edit", "not-found"),
                ("applied", "ok"),
                ("proposal-rejected", "rejected"),
                ("command-rejected", "rejected"),
                ("library-read-only", "rejected"),
                ("stale-base", "stale"),
                ("completed", "ok"),
                ("approval-expired", "rejected"),
                ("session-ended", "rejected"),
            ]
        );
        for verdict in Verdict::ALL {
            assert_eq!(Verdict::from_code(verdict.code()), Some(verdict));
            // 판정은 protocol 오류가 아니라 tool 결과입니다(MCP Tools Error Handling).
            assert!(!verdict.kind().is_protocol_error());
        }
    }

    #[test]
    fn permission_decisions_map_one_to_one() {
        use crate::permission::Decision as D;
        let cases = [
            (D::Allow, None),
            (D::AwaitingConnection, Some(Verdict::ConnectionPending)),
            (D::AwaitingConfirmation, Some(Verdict::ConfirmationRequired)),
            (
                D::Denied(DenyReason::NotTrusted),
                Some(Verdict::ProjectNotTrusted),
            ),
            (
                D::Denied(DenyReason::NotOffered),
                Some(Verdict::PermissionNotOffered),
            ),
            (
                D::Denied(DenyReason::ConnectionDenied),
                Some(Verdict::ConnectionDenied),
            ),
            (
                D::Denied(DenyReason::ConfirmationDenied),
                Some(Verdict::ConfirmationDenied),
            ),
        ];
        for (decision, verdict) in cases {
            assert_eq!(Verdict::of_decision(decision), verdict, "{decision:?}");
        }
        assert_eq!(Verdict::of_connection(ConnectionApproval::Approved), None);
    }
}
