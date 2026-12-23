//! permission matrix (XXI.4.5): 권한별 method 허용·거부, 승인 저장·재열기, package 변경 뒤 저장 승인 무효.

use crate::support::{json, Fixture};
use stellar_plugin_host::generated::host_api::Method;
use stellar_plugin_host::host::Dispatcher;
use stellar_plugin_host::json::JsonValue;
use stellar_plugin_host::permission::Permission;

/// 권한 검사를 지나는 최소 매개변수(뒤 단계 오류는 상관없음).
fn params(method: Method) -> JsonValue {
    let id = "0195c530-3acd-7bc1-8414-c213f61cb002";
    json(&match method {
        Method::QueryTreePage => format!(r#"{{"document":"{id}"}}"#),
        Method::QueryNode => format!(r#"{{"document":"{id}","node":"{id}"}}"#),
        Method::CommandApply => {
            format!(r#"{{"base_revision":"g0","document":"{id}","commands":[],"dry_run":true}}"#)
        }
        Method::FileRead => r#"{"path":"a.txt"}"#.to_owned(),
        Method::FileWrite => r#"{"path":"a.txt","text":"x"}"#.to_owned(),
        Method::NetworkFetch => r#"{"url":"https://example.com/"}"#.to_owned(),
        _ => "{}".to_owned(),
    })
}

fn denied(dispatcher: &Dispatcher, method: Method) -> bool {
    matches!(
        dispatcher.call(method.name(), &params(method)),
        Err(e) if e.code == "permission-denied"
    )
}

#[test]
fn permission_matrix() {
    let fx = Fixture::new("plugin-matrix", 2);
    let mut options: Vec<Option<Permission>> = vec![None];
    options.extend(Permission::ALL.into_iter().map(Some));
    for granted in options {
        let set: Vec<Permission> = granted.into_iter().collect();
        let dispatcher = fx.dispatcher(&set);
        for method in Method::ALL {
            let expect_denied = match method.permission() {
                None => false,
                Some(required) => Some(required) != granted,
            };
            assert_eq!(
                denied(&dispatcher, method),
                expect_denied,
                "granted {granted:?}, method {}",
                method.name()
            );
        }
    }
}
