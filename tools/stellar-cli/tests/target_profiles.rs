//! `stellar.yaml` Target Profile 절(ADR-0159 결정 4): 현재 형식 profile과 기본 profile을 담은 파일을 열고, 옛 형식 항목과
//! 함께 저장 순서대로 보여 주는지 확인합니다. 고치기 전에는 `default_target_profile`·`profile_schema_version`이
//! `UnknownKey`(종료 코드 65)였습니다.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use stellar_cli::json::{parse, JsonLimits, JsonValue};

const MANIFEST: &str = "\
schema_version: \"1\"
project:
  id: \"0195c530-3acd-7bc1-8414-c213f61cb965\"
  name: Profiles
target_profiles:
  -
    id: web-modern
    platform: web
    profile_schema_version: \"1\"
    registry_version: \"1\"
    baseline: \"2024\"
    capability_set_version: \"1\"
  -
    id: old-desktop
    platform: apple
    minimum_os: \"26.0\"
  -
    id: phone
    platform: apple
    profile_schema_version: \"1\"
    registry_version: \"1\"
    apple_platform: ios
    minimum_os: \"26\"
default_target_profile: phone
dependencies: {}
";

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn inspect(manifest: &str) -> (i32, JsonValue) {
    let dir = TempDir(std::env::temp_dir().join(format!(
        "stellar-cli-target-profiles-{}-{}",
        std::process::id(),
        manifest.len()
    )));
    let root = dir.0.join("project");
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(root.join("stellar.yaml"), manifest).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_stellar"))
        .args(["inspect", root.to_str().unwrap()])
        .env_clear()
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    (
        output.status.code().unwrap(),
        parse(text.trim_end(), JsonLimits::default()).unwrap(),
    )
}

fn field<'a>(value: &'a JsonValue, key: &str) -> &'a JsonValue {
    value.get(key).unwrap_or_else(|| panic!("{key} 없음"))
}

#[test]
fn current_format_profiles_and_default_are_readable_next_to_legacy_entries() {
    let (code, envelope) = inspect(MANIFEST);
    assert_eq!(code, 0, "{envelope:?}");
    let profiles = field(field(&envelope, "result"), "target_profiles")
        .as_array()
        .unwrap();
    let ids: Vec<&str> = profiles
        .iter()
        .map(|p| field(p, "id").as_str().unwrap())
        .collect();
    assert_eq!(ids, ["web-modern", "old-desktop", "phone"], "저장 순서");

    let web = &profiles[0];
    assert_eq!(field(web, "legacy").as_bool(), Some(false));
    assert_eq!(field(web, "default").as_bool(), Some(false));
    assert_eq!(field(web, "baseline").as_str(), Some("2024"));
    assert_eq!(field(web, "capability_set_version").as_i64(), Some(1));
    assert_eq!(field(web, "registry_version").as_i64(), Some(1));
    assert_eq!(field(web, "minimum_os"), &JsonValue::Null);

    let old = &profiles[1];
    assert_eq!(field(old, "legacy").as_bool(), Some(true));
    assert_eq!(field(old, "minimum_os").as_str(), Some("26.0"));
    assert_eq!(field(old, "profile_schema_version"), &JsonValue::Null);

    let phone = &profiles[2];
    assert_eq!(field(phone, "default").as_bool(), Some(true));
    assert_eq!(field(phone, "apple_platform").as_str(), Some("ios"));
    // version 텍스트는 canonical로 정규화됩니다(`26` → `26.0`).
    assert_eq!(field(phone, "minimum_os").as_str(), Some("26.0"));
}

#[test]
fn default_pointing_at_a_legacy_entry_is_rejected() {
    let manifest = MANIFEST.replace(
        "default_target_profile: phone",
        "default_target_profile: old-desktop",
    );
    let (code, envelope) = inspect(&manifest);
    assert_eq!(code, 65, "{envelope:?}");
    assert_eq!(
        field(field(&envelope, "error"), "code").as_str(),
        Some("manifest-schema")
    );
}

#[test]
fn unknown_key_in_a_legacy_entry_is_reported_as_that_key() {
    // 옛 형식 항목의 오타 키는 그 키를 알립니다(현재 형식 필수 키 누락으로 알리지 않음).
    let manifest = "\
schema_version: \"1\"
project:
  id: \"0195c530-3acd-7bc1-8414-c213f61cb965\"
  name: Typo
target_profiles:
  -
    id: a
    platform: web
    typo: x
dependencies: {}
";
    let (code, envelope) = inspect(manifest);
    assert_eq!(code, 65, "{envelope:?}");
    let messages: Vec<&str> = field(&envelope, "diagnostics")
        .as_array()
        .unwrap()
        .iter()
        .map(|d| field(d, "message").as_str().unwrap())
        .collect();
    assert_eq!(messages, ["알 수 없는 키: target_profiles[0].typo"]);
}
