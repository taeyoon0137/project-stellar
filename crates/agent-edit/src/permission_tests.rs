//! 권한 저장·판정 test (XIX.3.2~XIX.3.4).

use super::*;

fn sid(n: u64) -> StableId {
    StableId::new_v7(n, 0, n)
}

fn key(session: u64) -> PermissionKey {
    PermissionKey::new(
        sid(1),
        PathBuf::from("/projects/a"),
        AgentSessionId(sid(session)),
    )
}

const ATTACHED: BackendPolicy = BackendPolicy::Attached { trusted: true };

#[test]
fn attached_connection_needs_first_approval_even_for_read() {
    // 검증 기준(XIX.3.3): attached 첫 연결은 승인 전 denied/prompt 상태입니다.
    let key = key(10);
    let mut store = PermissionStore::new();
    assert_eq!(store.connect(key.clone()), ConnectionApproval::Pending);
    for permission in Permission::ALL {
        assert_eq!(
            store.decide(ATTACHED, &key, permission),
            Decision::AwaitingConnection,
            "{permission:?}"
        );
    }
    assert_eq!(
        store.request(&key, Permission::Read),
        Err(PermissionError::ReadFollowsConnection)
    );
    let mut denied = PermissionStore::new();
    denied.connect(key.clone());
    denied.respond_connection(&key, false).unwrap();
    assert_eq!(
        denied.respond_connection(&key, true),
        Err(PermissionError::ConnectionAnswered),
        "첫 응답만 유효"
    );
    assert_eq!(
        denied.decide(ATTACHED, &key, Permission::Read),
        Decision::Denied(DenyReason::ConnectionDenied)
    );
    store.respond_connection(&key, true).unwrap();
    assert_eq!(
        store.decide(ATTACHED, &key, Permission::Read),
        Decision::Allow
    );
    assert_eq!(
        store.decide(ATTACHED, &key, Permission::Propose),
        Decision::AwaitingConfirmation
    );
    // 신뢰되지 않은 프로젝트는 승인과 무관하게 모두 거부합니다.
    for permission in Permission::ALL {
        assert_eq!(
            store.decide(BackendPolicy::Attached { trusted: false }, &key, permission),
            Decision::Denied(DenyReason::NotTrusted)
        );
    }
}
