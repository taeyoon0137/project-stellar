//! 플러그인 package 책임 경계 권고 lint (XXI.3.4, ADR-0140 결정 5).
//!
//! `cargo run -p stellar-plugin-host --bin stellar-plugin-lint -- <package>...`
//!
//! package마다 먼저 package 검증(ADR-0097 결정 3)을 하고, 지적을 한 줄에 JSON object 하나로 stdout에 씁니다.
//! 종료 code: 지적 없음 0, 지적 있음 1, package를 열 수 없음·사용법 오류 2.

use std::path::Path;
use std::process::ExitCode;

use stellar_plugin_host::boundary_lint::lint_package;
use stellar_plugin_host::json::{write, JsonValue};
use stellar_plugin_host::package::PluginPackage;
use stellar_plugin_host::HOST_API_VERSION;

fn main() -> ExitCode {
    let packages: Vec<String> = std::env::args().skip(1).collect();
    if packages.is_empty() {
        eprintln!("사용법: stellar-plugin-lint <package.stellar-plugin>...");
        return ExitCode::from(2);
    }
    let mut found = false;
    for path in &packages {
        let package = match PluginPackage::open(Path::new(path), HOST_API_VERSION) {
            Ok(package) => package,
            Err(error) => {
                println!(
                    "{}",
                    write(&JsonValue::object(vec![
                        ("rule", JsonValue::string("package-invalid")),
                        ("path", JsonValue::string(path.clone())),
                        ("code", JsonValue::string(error.code())),
                        ("message", JsonValue::string(error.to_string())),
                    ]))
                );
                return ExitCode::from(2);
            }
        };
        for finding in lint_package(&package) {
            found = true;
            println!("{}", write(&finding.to_json()));
        }
    }
    if found {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}
