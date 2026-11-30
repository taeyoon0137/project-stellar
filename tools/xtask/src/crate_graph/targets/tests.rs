//! Cargo target 발견 시험. 기준은 같은 manifest를 읽은 `cargo metadata`입니다.

use std::path::{Path, PathBuf};

use yaml_rust2::{Yaml, YamlLoader};

use super::*;

/// 시험이 끝나면 지우는 임시 package 디렉터리.
struct TempPackage(PathBuf);

impl TempPackage {
    fn new(tag: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let dir = std::env::temp_dir().join(format!(
            "xtask-targets-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        TempPackage(dir)
    }

    fn write(&self, relative: &str, text: &str) {
        let path = self.0.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// 실행 파일·시험 루트 파일을 만듭니다.
    fn sources(&self, files: &[&str]) {
        for file in files {
            self.write(file, "fn main() {}\n");
        }
    }

    fn manifest(&self) -> PathBuf {
        self.0.join("Cargo.toml")
    }
}

impl Drop for TempPackage {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 비교 단위: (종류, 이름, package 기준 경로, required-features, test).
type Row = (String, String, PathBuf, Vec<String>, bool);

fn ours(manifest: &Path) -> Vec<Row> {
    let mut rows: Vec<Row> = package_targets(manifest)
        .unwrap()
        .into_iter()
        .map(|t| {
            (
                t.kind.table_name().to_owned(),
                t.name,
                normalize(&t.path),
                t.required_features,
                t.test != Some(false),
            )
        })
        .collect();
    rows.sort();
    rows
}

fn normalize(path: &Path) -> PathBuf {
    path.components()
        .filter(|c| !matches!(c, std::path::Component::CurDir))
        .collect()
}

/// `cargo metadata --no-deps`가 보고한 lib·bin·test target.
fn cargo(package: &TempPackage) -> Vec<Row> {
    let output = std::process::Command::new("cargo")
        .current_dir(&package.0)
        .args([
            "metadata",
            "--no-deps",
            "--offline",
            "--format-version",
            "1",
        ])
        .output()
        .expect("cargo 실행");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json = String::from_utf8(output.stdout).unwrap();
    let docs = YamlLoader::load_from_str(&json).expect("cargo metadata JSON");
    let root = std::fs::canonicalize(&package.0).unwrap();
    let mut rows = Vec::new();
    for target in docs[0]["packages"][0]["targets"].as_vec().unwrap() {
        let kind = target["kind"][0].as_str().unwrap();
        if !matches!(kind, "lib" | "bin" | "test") {
            continue;
        }
        let src = std::fs::canonicalize(target["src_path"].as_str().unwrap()).unwrap();
        let features = match &target["required-features"] {
            Yaml::Array(items) => items
                .iter()
                .map(|f| f.as_str().unwrap().to_owned())
                .collect(),
            _ => Vec::new(),
        };
        rows.push((
            kind.to_owned(),
            target["name"].as_str().unwrap().to_owned(),
            src.strip_prefix(&root).unwrap().to_path_buf(),
            features,
            target["test"].as_bool().unwrap(),
        ));
    }
    rows.sort();
    rows
}

/// 표 머리글 공백, literal string 이름, inline target 배열, 자동 발견(`src/main.rs`·`src/bin/*.rs`·`src/bin/*/main.rs`·
/// `tests/*.rs`·`tests/*/main.rs`), 이름만 쓴 명시 target의 경로 추론, `autobins`·`autotests`, edition 2015와
/// `edition.workspace = true`가 모두 `cargo metadata`와 같은 target을 냅니다.
#[test]
fn targets_match_cargo_metadata() {
    let common = [
        "src/main.rs",
        "src/bin/auto.rs",
        "src/bin/sub/main.rs",
        "src/bin/.hidden.rs",
        "src/x.rs",
        "src/y.rs",
        "tests/it.rs",
        "tests/dir/main.rs",
        "tests/gated.rs",
    ];
    // (이름, manifest, cargo가 만드는 bin 이름)
    let cases: [(&str, &str, &[&str]); 6] = [
        (
            "spaced",
            "[package]\nname = \"probe\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n\
             [ features ]\n\"default\" = [ \"a\" ]\na = []\n\n\
             [[ bin ]]\nname = 'lit-name'\npath = \"src/x.rs\"\n\n\
             [[bin]]\nname = \"y\"\npath = \"./src/y.rs\"\nrequired-features = [\"a\"]\n\n\
             [[ test ]]\nname = 'gated'\nrequired-features = ['a']\n",
            &["auto", "lit-name", "probe", "sub", "y"],
        ),
        (
            "inline",
            "bin = [{ name = \"inline-a\", path = \"src/x.rs\" }, { name = \"auto\", test = false },]\n\
             test = [{ name = \"it\", harness = false }]\n\
             [package]\nname = \"probe\"\nversion = \"0.0.0\"\nedition = \"2021\"\nautotests = false\n\
             [features]\na = []\n",
            &["auto", "inline-a", "probe", "sub"],
        ),
        (
            "no-autobins",
            "[package]\nname = \"probe\"\nversion = \"0.0.0\"\nedition = \"2021\"\nautobins = false\n\
             [[bin]]\nname = \"sub\"\n",
            &["sub"],
        ),
        (
            "same-path",
            "[package]\nname = \"probe\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\
             [[bin]]\nname = \"main-renamed\"\npath = \"./src/main.rs\"\n",
            &["auto", "main-renamed", "sub"],
        ),
        (
            "edition-2015",
            "[package]\nname = \"probe\"\nversion = \"0.0.0\"\n\
             [[bin]]\nname = \"lit-name\"\npath = \"src/x.rs\"\n",
            &["lit-name"],
        ),
        (
            "workspace-edition",
            "[workspace]\n[workspace.package]\nedition = \"2021\"\n\
             [package]\nname = \"probe\"\nversion = \"0.0.0\"\nedition.workspace = true\n\
             [lib]\npath = \"src/y.rs\"\ntest = false\n",
            &["auto", "probe", "sub"],
        ),
    ];
    for (tag, manifest, bins) in cases {
        let package = TempPackage::new(tag);
        package.sources(&common);
        package.write("src/lib.rs", "");
        package.write("tests/common/mod.rs", "");
        package.write("Cargo.toml", manifest);
        let want = cargo(&package);
        let cargo_bins: Vec<&str> = want
            .iter()
            .filter(|row| row.0 == "bin")
            .map(|row| row.1.as_str())
            .collect();
        assert_eq!(cargo_bins, bins, "{tag}: cargo metadata");
        assert_eq!(ours(&package.manifest()), want, "{tag}");
    }
}

/// Cargo가 거부하거나 이 해석기가 해석하지 않는 target 선언은 오류입니다(fail closed).
#[test]
fn invalid_target_declarations_fail_closed() {
    let head = "[package]\nname = \"probe\"\nversion = \"0.0.0\"\nedition = \"2021\"\n";
    for (body, code) in [
        ("[[bin]]\npath = \"src/x.rs\"\n", "manifest-target"),
        ("[[bin]]\nname = \"\"\npath = \"src/x.rs\"\n", "manifest-target"),
        ("[[bin]]\nname = \"ghost\"\n", "manifest-target"),
        ("[bin]\nname = \"x\"\n", "manifest-target"),
        ("[[lib]]\npath = \"src/x.rs\"\n", "manifest-target"),
        ("[bin.x]\nname = \"x\"\n", "manifest-target"),
        ("[lib]\n[lib]\n", "manifest-target"),
        ("[[bin]]\nname = 1\n", "manifest-target"),
        ("[[bin]]\nname = \"x\"\nname = \"y\"\n", "manifest-target"),
        ("[[bin]]\nname.x = \"y\"\n", "manifest-target"),
        ("[[test]]\nname = \"t\"\nrequired-features = \"a\"\n", "manifest-target"),
        ("[[test]]\nname = \"t\"\ntest = \"no\"\n", "manifest-target"),
        ("[[bin]]\nname = \"x\"\npath = \"src/x.rs\"\n[[bin]]\nname = \"x\"\npath = \"src/y.rs\"\n", "manifest-target"),
        ("autobins = \"no\"\n", "manifest-target"),
    ] {
        let package = TempPackage::new("invalid");
        package.sources(&["src/x.rs", "src/y.rs"]);
        package.write("Cargo.toml", &format!("{head}{body}"));
        let err = package_targets(&package.manifest()).unwrap_err();
        assert_eq!(err.code, code, "{body:?}: {err:?}");
    }
    for (root, code) in [
        ("bin = { name = \"x\" }\n", "manifest-target"),
        ("bin.name = \"x\"\n", "manifest-target"),
        ("bin = [\"x\"]\n", "manifest-target"),
        ("lib = 1\n", "manifest-syntax"),
    ] {
        let package = TempPackage::new("invalid-root");
        package.write("Cargo.toml", &format!("{root}{head}"));
        let err = package_targets(&package.manifest()).unwrap_err();
        assert_eq!(err.code, code, "{root:?}: {err:?}");
    }
}

/// 저장소: required-features가 있는 시험 target과 명시 경로 실행 파일.
#[test]
fn repository_targets_are_found() {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let porcelain = package_targets(&root.join("crates/git-porcelain/Cargo.toml")).unwrap();
    let harness = porcelain
        .iter()
        .find(|t| t.kind == TargetKind::Test && t.name == "fixture_harness")
        .expect("fixture_harness");
    assert_eq!(harness.path, Path::new("tests/fixture_harness.rs"));
    assert!(harness
        .default_test_run()
        .unwrap_err()
        .contains("test-support"));
    let lib = porcelain
        .iter()
        .find(|t| t.kind == TargetKind::Lib)
        .unwrap();
    assert_eq!(lib.default_test_run(), Ok(()));
    let plugin = package_targets(&root.join("crates/plugin-host/Cargo.toml")).unwrap();
    let bins: Vec<&str> = plugin
        .iter()
        .filter(|t| t.kind == TargetKind::Bin)
        .map(|t| t.name.as_str())
        .collect();
    assert_eq!(bins, ["stellar-plugin-bindgen", "stellar-plugin-lint"]);
}
