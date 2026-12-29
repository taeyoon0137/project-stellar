//! Use the local Metal toolchain when installed. The same source stays in
//! the binary for hosts without the toolchain or with an older driver.
use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=src/stellar.metal");
    println!("cargo:rerun-if-env-changed=DEVELOPER_DIR");
    println!("cargo:rerun-if-env-changed=SDKROOT");
    println!("cargo:rustc-check-cfg=cfg(stellar_metallib)");
    if !cfg!(target_os = "macos") || env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }

    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"));
    let air = output.join("stellar.air");
    let library = output.join("stellar.metallib");
    let tool = |name: &str| {
        let mut cmd = Command::new("xcrun");
        cmd.args(["--sdk", "macosx", name]);
        cmd
    };
    let compiled = tool("metal")
        .args(["-mmacosx-version-min=26.0", "-c", "src/stellar.metal", "-o"])
        .arg(&air)
        .status()
        .is_ok_and(|status| status.success());
    if compiled
        && tool("metallib")
            .arg(&air)
            .arg("-o")
            .arg(&library)
            .status()
            .is_ok_and(|status| status.success())
    {
        println!("cargo:rustc-cfg=stellar_metallib");
    } else {
        println!("cargo:warning=Metal library unavailable at build time. Using runtime shader compilation.");
    }
}
