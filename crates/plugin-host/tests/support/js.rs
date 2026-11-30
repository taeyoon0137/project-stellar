//! JS 실행 환경 도구: node로 SDK script를 실행하고 deno로 형식 선언을 검사합니다(ADR-0140 결정 1).
//!
//! node·deno가 없으면 `None`을 돌려주고 호출한 test는 건너뜁니다(기존 TypeScript client smoke와 같은 정책).

use std::path::{Path, PathBuf};
use std::process::Command;

/// 저장소 루트.
pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `node <script> <args>`를 실행해 마지막 `RESULT <json>` 줄의 JSON을 돌려줍니다. node가 없으면 `None`. 실패하면
/// stderr와 함께 panic합니다.
pub fn run_node(script: &Path, args: &[&Path]) -> Option<String> {
    let output = match Command::new("node").arg(script).args(args).output() {
        Ok(output) => output,
        Err(_) => {
            eprintln!("node가 없어 건너뜁니다");
            return None;
        }
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "node 실패({}): {}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr),
        stdout
    );
    let line = stdout
        .lines()
        .rev()
        .find_map(|l| l.strip_prefix("RESULT "))
        .expect("RESULT 줄");
    Some(line.to_owned())
}

/// `deno check <paths>`. deno가 없으면 `None`, 있으면 (성공 여부, 출력).
pub fn deno_check(paths: &[PathBuf]) -> Option<(bool, String)> {
    let cache = std::env::temp_dir().join("stellar-plugin-sdk-deno");
    let output = Command::new("deno")
        .arg("check")
        .args(paths)
        .env("DENO_DIR", cache)
        .env("DENO_NO_UPDATE_CHECK", "1")
        .env("NO_COLOR", "1")
        .output()
        .ok()?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Some((output.status.success(), text))
}
