//! Cargo package target 발견 (XVI.11.8·XVI.11.9, ADR-0144 개정).
//!
//! [`super::manifest::parse_manifest`]가 읽은 target 표와 자동 발견 설정으로 Cargo가 만드는 lib·bin·test target을
//! 찾습니다. release feature inventory(기능 crate 실행 파일)와 수용 기준 체크리스트(시험이 기본 시험 실행 target에
//! 있는지)가 함께 쓰는 하나뿐인 target 규칙입니다. Cargo(`util/toml/targets.rs`)와 같게 따릅니다.
//!
//! - lib: `[lib]`(경로가 없으면 `src/lib.rs`). 없으면 `autolib`이 꺼지지 않았고 `src/lib.rs`가 있을 때.
//! - bin: 명시 `[[bin]]`(`name` 필수, 경로가 없으면 자동 발견 후보 중 같은 이름 하나)과, 자동 발견이 켜져 있으면
//!   `src/main.rs`(package 이름)·`src/bin/*.rs`(파일 이름)·`src/bin/*/main.rs`(디렉터리 이름) 가운데 명시 target과
//!   이름·경로가 겹치지 않는 것. `.`으로 시작하는 항목은 건너뜁니다.
//! - test: 명시 `[[test]]`와 `tests/*.rs`·`tests/*/main.rs`(같은 규칙).
//! - 자동 발견 기본값: `autobins`·`autotests`가 없으면 켜짐. edition 2015에서 그 종류의 명시 target이 있으면 꺼짐.
//!
//! bench·example target은 찾지 않습니다(`cargo test`는 기본으로 그 `#[test]`를 돌리지 않음). 경로를 추론할 수 없는
//! 명시 target(이름 없음, 후보 없음·둘 이상)과 같은 이름의 target 둘은 Cargo처럼 오류입니다. edition 2015의 legacy
//! 경로(`src/<name>.rs`)는 추론하지 않고 오류로 둡니다(fail closed).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::manifest::{
    parse_manifest, read_bounded, with_path, EditionDecl, ManifestError, ParsedManifest,
    TargetDecl, TargetKind,
};

/// Cargo가 만드는 target 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CargoTarget {
    pub kind: TargetKind,
    pub name: String,
    /// 루트 소스 파일(package 디렉터리 기준, 선언 원문).
    pub path: PathBuf,
    pub required_features: Vec<String>,
    pub test: Option<bool>,
    pub harness: Option<bool>,
}

impl CargoTarget {
    fn declared(decl: &TargetDecl, name: String, path: PathBuf) -> Self {
        CargoTarget {
            kind: decl.kind,
            name,
            path,
            required_features: decl.required_features.clone().unwrap_or_default(),
            test: decl.test,
            harness: decl.harness,
        }
    }

    fn inferred(kind: TargetKind, name: String, path: PathBuf) -> Self {
        CargoTarget {
            kind,
            name,
            path,
            required_features: Vec::new(),
            test: None,
            harness: None,
        }
    }

    /// cargo feature 없이 돌린 `cargo test`가 이 target의 `#[test]` 함수를 실행하는지. 아니면 이유입니다.
    pub fn default_test_run(&self) -> Result<(), String> {
        let label = format!("{} target `{}`", self.kind.table_name(), self.name);
        if !self.required_features.is_empty() {
            return Err(format!(
                "{label}는 required-features({})가 있어 cargo feature 없는 시험 실행에서 빌드되지 않습니다",
                self.required_features.join(", ")
            ));
        }
        if self.test == Some(false) {
            return Err(format!(
                "{label}는 test = false라 cargo test가 시험하지 않습니다"
            ));
        }
        if self.harness == Some(false) {
            return Err(format!(
                "{label}는 harness = false라 시험 harness가 #[test] 함수를 돌리지 않습니다"
            ));
        }
        if !matches!(
            self.kind,
            TargetKind::Lib | TargetKind::Bin | TargetKind::Test
        ) {
            return Err(format!(
                "{label}는 cargo test가 기본으로 시험하지 않는 종류입니다"
            ));
        }
        Ok(())
    }
}

/// manifest 파일 package의 lib·bin·test target(lib, bin, test 순, 각 종류는 명시 target 다음 자동 발견).
pub fn package_targets(manifest: &Path) -> Result<Vec<CargoTarget>, ManifestError> {
    let parsed = parse_manifest(&read_bounded(manifest)?).map_err(|e| with_path(e, manifest))?;
    let dir = manifest.parent().unwrap_or(Path::new("."));
    let edition = match &parsed.edition {
        None => "2015".to_owned(),
        Some(EditionDecl::Value(edition)) => edition.clone(),
        Some(EditionDecl::Workspace) => workspace_edition(dir)?,
    };
    discover(dir, &parsed, &edition).map_err(|e| with_path(e, manifest))
}

/// `edition.workspace = true`가 상속하는 `[workspace.package].edition`. package 디렉터리부터 위로 올라가며 처음
/// 만나는 workspace 루트 manifest의 값입니다.
fn workspace_edition(package_dir: &Path) -> Result<String, ManifestError> {
    for dir in package_dir.ancestors() {
        let manifest = dir.join("Cargo.toml");
        if !manifest.is_file() {
            continue;
        }
        let parsed =
            parse_manifest(&read_bounded(&manifest)?).map_err(|e| with_path(e, &manifest))?;
        if parsed.workspace_root {
            return parsed.workspace_edition.ok_or_else(|| {
                ManifestError::new(
                    "manifest-edition",
                    format!(
                        "{}: [workspace.package].edition이 없습니다",
                        manifest.display()
                    ),
                )
            });
        }
    }
    Err(ManifestError::new(
        "manifest-edition",
        format!(
            "{}: edition.workspace = true인데 workspace 루트를 찾지 못했습니다",
            package_dir.display()
        ),
    ))
}

fn target_error(message: impl Into<String>) -> ManifestError {
    ManifestError::new("manifest-target", message)
}

fn discover(
    dir: &Path,
    parsed: &ParsedManifest,
    edition: &str,
) -> Result<Vec<CargoTarget>, ManifestError> {
    let package = parsed
        .package
        .as_deref()
        .ok_or_else(|| ManifestError::new("missing-package-name", "[package].name이 없습니다"))?;
    let mut out = Vec::new();
    let lib_name = package.replace('-', "_");
    let inferred_lib = dir
        .join("src/lib.rs")
        .is_file()
        .then(|| PathBuf::from("src/lib.rs"));
    match parsed.targets.iter().find(|t| t.kind == TargetKind::Lib) {
        Some(lib) => {
            let path = lib
                .path
                .as_ref()
                .map(PathBuf::from)
                .or(inferred_lib)
                .ok_or_else(|| {
                    target_error("lib target의 경로를 찾지 못했습니다(src/lib.rs나 lib.path)")
                })?;
            out.push(CargoTarget::declared(
                lib,
                lib.name.clone().unwrap_or(lib_name),
                path,
            ));
        }
        None if parsed.autodiscovery.lib != Some(false) => {
            if let Some(path) = inferred_lib {
                out.push(CargoTarget::inferred(TargetKind::Lib, lib_name, path));
            }
        }
        None => {}
    }
    let mut bins = Vec::new();
    if dir.join("src/main.rs").is_file() {
        bins.push((package.to_owned(), PathBuf::from("src/main.rs")));
    }
    bins.extend(infer_directory(dir, "src/bin")?);
    merge(
        &mut out,
        dir,
        parsed,
        TargetKind::Bin,
        &bins,
        parsed.autodiscovery.bins,
        edition,
    )?;
    let tests = infer_directory(dir, "tests")?;
    merge(
        &mut out,
        dir,
        parsed,
        TargetKind::Test,
        &tests,
        parsed.autodiscovery.tests,
        edition,
    )?;
    Ok(out)
}

/// 한 종류의 명시 target과 자동 발견 후보를 Cargo 규칙대로 합칩니다.
fn merge(
    out: &mut Vec<CargoTarget>,
    dir: &Path,
    parsed: &ParsedManifest,
    kind: TargetKind,
    inferred: &[(String, PathBuf)],
    autodiscover: Option<bool>,
    edition: &str,
) -> Result<(), ManifestError> {
    let label = kind.table_name();
    let explicit: Vec<&TargetDecl> = parsed.targets.iter().filter(|t| t.kind == kind).collect();
    let mut names = BTreeSet::new();
    // Cargo는 명시 경로를 package 디렉터리에 이어 붙여 비교합니다(`./src/main.rs`와 `src/main.rs`는 같은 경로).
    let mut paths = BTreeSet::new();
    let mut add = |out: &mut Vec<CargoTarget>, target: CargoTarget| {
        if !names.insert(target.name.clone()) {
            return Err(target_error(format!(
                "{label} target 이름 `{}`이 둘 이상입니다",
                target.name
            )));
        }
        out.push(target);
        Ok(())
    };
    for decl in &explicit {
        let name = decl
            .name
            .clone()
            .filter(|name| !name.trim().is_empty())
            .ok_or_else(|| target_error(format!("{label} target에 name이 없습니다")))?;
        let path = match &decl.path {
            Some(path) => {
                paths.insert(dir.join(path));
                PathBuf::from(path)
            }
            None => {
                let mut matching = inferred.iter().filter(|(n, _)| *n == name);
                match (matching.next(), matching.next()) {
                    (Some((_, path)), None) => path.clone(),
                    (None, _) => {
                        return Err(target_error(format!(
                            "{label} target `{name}`의 경로를 추론하지 못했습니다({label}.path를 적습니다)"
                        )))
                    }
                    (Some(_), Some(_)) => {
                        return Err(target_error(format!(
                            "{label} target `{name}`의 경로 후보가 둘 이상입니다({label}.path를 적습니다)"
                        )))
                    }
                }
            }
        };
        add(out, CargoTarget::declared(decl, name, path))?;
    }
    let explicit_names: BTreeSet<&str> =
        explicit.iter().filter_map(|t| t.name.as_deref()).collect();
    // 자동 발견 기본값은 켜짐이고, edition 2015에서 이 종류의 명시 target이 있으면 꺼짐입니다.
    if autodiscover.unwrap_or(edition != "2015" || explicit.is_empty()) {
        for (name, path) in inferred {
            if !explicit_names.contains(name.as_str()) && !paths.contains(&dir.join(path)) {
                add(out, CargoTarget::inferred(kind, name.clone(), path.clone()))?;
            }
        }
    }
    Ok(())
}

/// 자동 발견 디렉터리(`src/bin`, `tests`)의 후보: `*.rs`(파일 이름)와 `*/main.rs`(디렉터리 이름). 디렉터리가 없으면
/// 빈 목록입니다.
fn infer_directory(dir: &Path, relative: &str) -> Result<Vec<(String, PathBuf)>, ManifestError> {
    let Ok(entries) = std::fs::read_dir(dir.join(relative)) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| {
            ManifestError::new("io", format!("{}: {e}", dir.join(relative).display()))
        })?;
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            if path.join("main.rs").is_file() {
                out.push((
                    name.to_owned(),
                    Path::new(relative).join(name).join("main.rs"),
                ));
            }
        } else if let Some(stem) = name.strip_suffix(".rs") {
            out.push((stem.to_owned(), Path::new(relative).join(name)));
        }
    }
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests;
