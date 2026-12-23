//! 플러그인 data namespace (XXI.6.2): 플러그인 데이터는 `plugins/<plugin-id>/`에만 있고, 지워도 프로젝트 core가 열립니다.

use crate::support::{json, Fixture, PLUGIN_ID};
use stellar_plugin_host::json::JsonValue;
use stellar_plugin_host::permission::Permission;

fn write_paths(value: &JsonValue) -> String {
    stellar_plugin_host::json::write(value.get("paths").unwrap())
}

#[test]
fn plugin_data_paths_do_not_escape_or_follow_symlinks() {
    let fx = Fixture::new("plugin-data-escape", 1);
    let dispatcher = fx.dispatcher(&[Permission::File]);
    let code =
        |method: &str, params: &str| dispatcher.call(method, &json(params)).unwrap_err().code;
    for path in ["../../stellar.yaml", "/etc/hosts", "a/../../b", "a\\b"] {
        let params = format!(
            r#"{{"path":{},"text":"x"}}"#,
            stellar_plugin_host::json::write(&JsonValue::string(path))
        );
        assert_eq!(code("file.write", &params), "invalid-params", "{path}");
    }
    // namespace 안 symlink는 따라가지 않습니다.
    dispatcher
        .call("file.write", &json(r#"{"path":"ok.txt","text":"x"}"#))
        .unwrap();
    let dir = fx.project.join("plugins").join(PLUGIN_ID);
    std::os::unix::fs::symlink(fx.project.join("stellar.yaml"), dir.join("link.txt")).unwrap();
    assert_eq!(
        code("file.read", r#"{"path":"link.txt"}"#),
        "permission-denied"
    );
    assert_eq!(
        code("file.write", r#"{"path":"link.txt","text":"overwrite"}"#),
        "permission-denied"
    );
    std::os::unix::fs::symlink(&fx.project, dir.join("up")).unwrap();
    assert_eq!(
        code("file.write", r#"{"path":"up/stellar.yaml","text":"x"}"#),
        "permission-denied"
    );
    let manifest = std::fs::read_to_string(fx.project.join("stellar.yaml")).unwrap();
    assert!(!manifest.contains("overwrite"));
    // 목록은 symlink를 건너뜁니다.
    let list = dispatcher.call("file.list", &json("{}")).unwrap();
    assert_eq!(write_paths(&list), r#"["ok.txt"]"#);
}
