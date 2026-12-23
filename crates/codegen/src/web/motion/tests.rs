//! XXII.2.6 검증: motion CSS·근사·미지원 진단·reduced motion·상호작용 상태 selector·state.js.

use crate::fixture::{self as fx, check_golden, Fixture};
use crate::web::state::lower_state_machines;

#[test]
fn state_machines_become_event_listeners_with_atomic_commit() {
    // 검증 기준(XXII.2.6): 상태 전환은 생성 코드로 냅니다.
    let ir = Fixture::new().ir(&fx::web_profile());
    let out = lower_state_machines(&ir);
    check_golden("web_state.js", &out.script);
    assert!(out.script.contains("addEventListener(\"click\""));
    assert!(out
        .script
        .contains("commit([[\"00000000000000000000000000000034\", true]]);"));
    assert!(out
        .script
        .contains("new CustomEvent(\"stellar:000000000000000000000000000000c9\""));
    assert!(out.diagnostics.is_empty());
    // 같은 입력은 같은 출력입니다.
    assert_eq!(lower_state_machines(&ir), out);
}
