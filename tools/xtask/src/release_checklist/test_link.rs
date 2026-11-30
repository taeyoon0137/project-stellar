//! 체크리스트 시험 링크 판정 (XVI.11.9, ADR-0144 결정 8).
//!
//! `경로::함수` 링크는 기본 시험 실행에서 실제로 도는 `#[test]` 함수여야 자동 증빙입니다. 기본 시험 실행은 실행 환경
//! `DEV-MAC`·`CI-MAC`·`REF-MAC`(macOS arm64)에서 cargo feature 없이 돌린 `cargo test`(test profile)이고, 그 `cfg` 값은
//! [`default_run_cfg`]입니다. workspace 전체 실행에서 다른 crate의 dev 의존이 우연히 켜는 feature는 참으로 보지
//! 않습니다(그 crate의 선언에 따라 바뀌고 package 단독 실행에서는 돌지 않음).
//!
//! 판정(모두 xtask 공용 소스 lexer [`crate::rust_source`]와 crate graph manifest 해석기·target 규칙으로 읽음):
//!
//! 1. 그 파일 module 범위(파일·inline module 안, 함수 본문·`impl`·macro 정의·macro 호출 인자 밖)에 그 이름의 함수가
//!    있고, `cfg_attr`를 기본 실행 환경으로 펼친 속성에 `#[test]`가 있고 `#[ignore]`가 없으며, 함수와 감싼 inline
//!    module의 `cfg`가 모두 참입니다.
//! 2. 그 파일이 기본 실행에서 컴파일됩니다: 파일 첫머리 `#![cfg]`가 참이고, Cargo target의 루트 파일이거나 `mod 이름;`
//!    선언(그 `cfg`가 참, `#[path]` 없음)을 거쳐 루트 파일에 닿습니다. Rust module 경로 규칙대로 찾습니다(`d/m.rs`·
//!    `d/m/mod.rs`는 `d/mod.rs`, `d.rs`, 또는 `d` 안 crate 루트가 선언).
//! 3. 그 target이 기본 실행에서 시험됩니다: lib·bin·test target이고 `required-features`·`test = false`·
//!    `harness = false`가 없습니다([`crate::crate_graph::targets::CargoTarget::default_test_run`]).
//!
//! 해석할 수 없는 소스·속성·`cfg`·manifest, `#[path]` module, inline module 안의 `mod 이름;` 선언, default feature가
//! 있는 package(`cargo test`가 feature를 켜 `feature = ..` 판정이 맞지 않음)의 시험은 증빙으로 세지 않습니다(fail closed).
//!
//! `경로` 링크(파일)는 자격 증명 없이 실행되는 script여야 자동 증빙입니다([`check_script_link`]). script는 머리
//! 주석에 [`CREDENTIAL_MARKER`] 선언(`없음` 또는 `필요`)을 하나 두고, `없음`인 script가 부르는 `scripts/` 아래 script도
//! 모두 `없음`이어야 합니다. 선언이 없거나 `필요`인 script(`sign_release.sh`·`notarize.sh`)는 자동 증빙이 아니고 수동
//! 절차에 적습니다.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use crate::crate_graph::manifest::parse_manifest;
use crate::crate_graph::targets::{package_targets, CargoTarget};
use crate::rust_source::{
    parse_cfg, parse_meta, scan_items, split_commas, Attr, FnItem, MetaArgs, SourceItems,
};

/// 기본 시험 실행 환경(macOS arm64, test profile, cargo feature 없음)의 `cfg` 값.
pub fn default_run_cfg(name: &str, value: Option<&str>) -> bool {
    matches!(
        (name, value),
        ("unix" | "test" | "debug_assertions", None)
            | ("target_os", Some("macos"))
            | ("target_family", Some("unix"))
            | ("target_vendor", Some("apple"))
            | ("target_arch", Some("aarch64"))
            | ("target_pointer_width", Some("64"))
            | ("target_endian", Some("little"))
            | ("target_env", Some(""))
            | ("panic", Some("unwind"))
            | ("target_has_atomic", Some("8" | "16" | "32" | "64" | "ptr"))
    )
}

/// script 머리 주석의 자격 증명 선언 줄 접두어. 뒤의 첫 낱말이 `없음`(자격 증명 없이 실행) 또는 `필요`입니다.
pub const CREDENTIAL_MARKER: &str = "# 자격 증명:";

/// script가 부르는 다른 script를 찾는 저장소 디렉터리.
pub const SCRIPTS_DIR: &str = "scripts";

/// 테스트 artifact 링크가 유효한지(`경로::함수`는 기본 시험 실행에서 도는 `#[test]` 함수, `경로`는 자격 증명 없이
/// 도는 script).
pub fn check_test_link(repo_root: &Path, link: &str) -> Result<(), String> {
    let (path, function) = match link.split_once("::") {
        Some((path, function)) => (path, Some(function)),
        None => (link, None),
    };
    if !crate::conformance::corpus::is_contained_relative(path) {
        return Err(format!("`{link}`: 저장소 root 기준 상대 경로가 아닙니다"));
    }
    let full = repo_root.join(path);
    if !full.is_file() {
        return Err(format!("`{link}`: 파일이 없습니다"));
    }
    let result = match function {
        Some(function) => check_test_function(repo_root, &full, function),
        None => check_script_link(repo_root, path),
    };
    result.map_err(|e| format!("`{link}`: {e}"))
}

/// script의 자격 증명 선언.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Credentials {
    NotNeeded,
    Required,
}

/// script 머리 주석(`#!` 다음 `#` 줄들)의 자격 증명 선언을 읽습니다. 실행 script가 아니거나, 선언이 없거나 둘 이상이거나,
/// 값이 `없음`·`필요`가 아니면 오류입니다.
fn script_credentials(text: &str) -> Result<Credentials, String> {
    let mut lines = text.lines();
    if !lines.next().is_some_and(|line| line.starts_with("#!")) {
        return Err(
            "실행 script(`#!`로 시작)가 아닙니다. Rust 시험은 `경로::함수`로 적습니다".to_owned(),
        );
    }
    let mut found = None;
    for line in lines.take_while(|line| line.starts_with('#')) {
        let Some(rest) = line.strip_prefix(CREDENTIAL_MARKER) else {
            continue;
        };
        let credentials = match rest.split_whitespace().next() {
            Some("없음") => Credentials::NotNeeded,
            Some("필요") => Credentials::Required,
            _ => {
                return Err(format!(
                    "자격 증명 선언 `{line}`의 값은 `없음`이나 `필요`여야 합니다"
                ))
            }
        };
        if found.replace(credentials).is_some() {
            return Err("머리 주석에 자격 증명 선언이 두 번 있습니다".to_owned());
        }
    }
    found.ok_or_else(|| {
        format!("머리 주석에 `{CREDENTIAL_MARKER} 없음` 선언이 없어 자동 증빙으로 세지 않습니다")
    })
}

/// `name`(script 파일 이름)이 `code`에 낱말로 나오는지(앞뒤가 파일 이름 문자가 아님).
fn mentions(code: &str, name: &str) -> bool {
    let part_of_name = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');
    code.match_indices(name).any(|(at, _)| {
        !code[..at].chars().next_back().is_some_and(part_of_name)
            && !code[at + name.len()..]
                .chars()
                .next()
                .is_some_and(part_of_name)
    })
}

/// 저장소 `scripts/` 아래 파일(저장소 root 기준 `/` 경로, 정렬).
fn repo_scripts(repo_root: &Path) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut stack = vec![repo_root.join(SCRIPTS_DIR)];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries {
            let path = entry.map_err(|e| format!("{}: {e}", dir.display()))?.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(relative) = path.strip_prefix(repo_root) {
                out.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// 파일 링크가 자격 증명 없이 도는 script인지: 그 script와, 주석이 아닌 줄에서 파일 이름으로 부르는 `scripts/` 아래
/// script(전이적으로)가 모두 `없음`을 선언합니다.
pub fn check_script_link(repo_root: &Path, path: &str) -> Result<(), String> {
    let scripts = repo_scripts(repo_root)?;
    let mut visited = BTreeSet::new();
    let mut stack = vec![path.to_owned()];
    while let Some(current) = stack.pop() {
        if !visited.insert(current.clone()) {
            continue;
        }
        let text = std::fs::read_to_string(repo_root.join(&current))
            .map_err(|e| format!("`{current}`: {e}"))?;
        let via = if current == path {
            String::new()
        } else {
            format!("부르는 script `{current}`: ")
        };
        match script_credentials(&text) {
            Ok(Credentials::NotNeeded) => {}
            Ok(Credentials::Required) => {
                return Err(format!(
                    "{via}자격 증명이 필요한 script는 자동 증빙이 아닙니다(수동 절차에 적습니다)"
                ))
            }
            Err(e) => return Err(format!("{via}{e}")),
        }
        let code: Vec<&str> = text
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
            .collect();
        let code = code.join("\n");
        for script in &scripts {
            let name = script.rsplit('/').next().unwrap_or(script);
            if *script != current && mentions(&code, name) {
                stack.push(script.clone());
            }
        }
    }
    Ok(())
}

/// 속성 하나를 펼친 결과: (경로, 인자, 나온 속성 원문).
struct Effective<'a> {
    path: Vec<&'a str>,
    args: MetaArgs<'a>,
    origin: &'a str,
}

/// 속성 목록을 기본 실행 환경으로 펼칩니다. `cfg_attr(조건, 속성..)`은 조건이 참이면 그 속성들로 바뀌고 거짓이면
/// 사라집니다(중첩 포함).
fn effective<'a>(attrs: impl IntoIterator<Item = &'a Attr>) -> Result<Vec<Effective<'a>>, String> {
    let mut out = Vec::new();
    for attr in attrs {
        let mut stack = vec![attr.tokens.as_slice()];
        while let Some(tokens) = stack.pop() {
            let meta = parse_meta(tokens).map_err(|e| format!("속성 `{}`: {e}", attr.text))?;
            if meta.path != ["cfg_attr"] {
                out.push(Effective {
                    path: meta.path,
                    args: meta.args,
                    origin: &attr.text,
                });
                continue;
            }
            let MetaArgs::List(inner) = meta.args else {
                return Err(format!("속성 `{}`: cfg_attr 인자가 없습니다", attr.text));
            };
            let parts = split_commas(inner);
            let Some((predicate, rest)) = parts.split_first() else {
                return Err(format!("속성 `{}`: cfg_attr 조건이 없습니다", attr.text));
            };
            let cfg = parse_cfg(predicate).map_err(|e| format!("속성 `{}`: {e}", attr.text))?;
            if cfg.eval(&default_run_cfg) {
                stack.extend(rest.iter().rev());
            }
        }
    }
    Ok(out)
}

/// 펼친 속성의 `cfg` 가운데 기본 실행에서 거짓인 것(원문). 모두 참이면 `None`.
fn cfg_off<'a>(attrs: &[Effective<'a>]) -> Result<Option<&'a str>, String> {
    for attr in attrs.iter().filter(|a| a.path == ["cfg"]) {
        let predicate = match attr.args {
            MetaArgs::List(inner) => match split_commas(inner).as_slice() {
                [predicate] => *predicate,
                _ => {
                    return Err(format!(
                        "속성 `{}`: cfg 조건은 하나여야 합니다",
                        attr.origin
                    ))
                }
            },
            _ => return Err(format!("속성 `{}`: cfg 인자가 없습니다", attr.origin)),
        };
        let cfg = parse_cfg(predicate).map_err(|e| format!("속성 `{}`: {e}", attr.origin))?;
        if !cfg.eval(&default_run_cfg) {
            return Ok(Some(attr.origin));
        }
    }
    Ok(None)
}

/// 함수 하나의 판정.
enum FnStatus {
    NotTest,
    Ignored(String),
    CfgOff(String),
    Runs,
}

fn fn_status(items: &SourceItems, item: &FnItem) -> Result<FnStatus, String> {
    let attrs = effective(&item.attrs)?;
    if !attrs
        .iter()
        .any(|a| a.path == ["test"] && a.args == MetaArgs::None)
    {
        return Ok(FnStatus::NotTest);
    }
    if let Some(off) = cfg_off(&attrs)? {
        return Ok(FnStatus::CfgOff(off.to_owned()));
    }
    let mut parent = item.parent;
    while let Some(index) = parent {
        let module = &items.mods[index];
        let module_attrs = effective(module.attrs.iter().chain(&module.inner_attrs))?;
        if let Some(off) = cfg_off(&module_attrs)? {
            return Ok(FnStatus::CfgOff(off.to_owned()));
        }
        parent = module.parent;
    }
    if let Some(ignore) = attrs.iter().find(|a| a.path == ["ignore"]) {
        return Ok(FnStatus::Ignored(ignore.origin.to_owned()));
    }
    Ok(FnStatus::Runs)
}

fn check_test_function(repo_root: &Path, full: &Path, function: &str) -> Result<(), String> {
    let text = std::fs::read_to_string(full).map_err(|e| e.to_string())?;
    let items = scan_items(&text).map_err(|e| format!("Rust 소스를 해석하지 못했습니다: {e}"))?;
    let (package_dir, default_features) = package_of(repo_root, full)?;
    // `feature = ..`를 거짓으로 보는 판정([`default_run_cfg`])은 package에 default feature가 없을 때만 맞습니다. 있으면
    // `cargo test`가 그 feature를 켜므로 `cfg(not(feature = ..))`·`cfg_attr(feature = .., ignore)` 판정이 뒤집힙니다.
    if !default_features.is_empty() {
        return Err(format!(
            "package에 default feature({})가 있어 `cargo test`가 feature를 켜므로 cargo feature 없는 기본 시험 실행으로 판정하지 않습니다",
            default_features.join(", ")
        ));
    }
    let (mut runs, mut ignored, mut off) = (false, None, None);
    for item in items
        .fns
        .iter()
        .filter(|f| f.name == function && f.module_scope)
    {
        match fn_status(&items, item)? {
            FnStatus::Runs => runs = true,
            FnStatus::Ignored(attr) => {
                ignored.get_or_insert(attr);
            }
            FnStatus::CfgOff(attr) => {
                off.get_or_insert(attr);
            }
            FnStatus::NotTest => {}
        }
    }
    if !runs {
        return Err(match (ignored, off) {
            (Some(attr), _) => format!(
                "#[ignore] 시험은 기본 시험 실행에서 돌지 않아 증빙이 아닙니다(`{attr}`)"
            ),
            (None, Some(attr)) => format!(
                "`{attr}` 때문에 기본 시험 실행(macOS arm64, cargo feature 없음)에서 컴파일되지 않아 증빙이 아닙니다"
            ),
            (None, None) => format!("그 파일에 #[test] 함수 `{function}`이 없습니다"),
        });
    }
    let targets = package_targets(&package_dir.join("Cargo.toml")).map_err(|e| {
        format!(
            "Cargo target을 해석하지 못했습니다: [{}] {}",
            e.code, e.message
        )
    })?;
    let relative = clean(full.strip_prefix(&package_dir).unwrap_or(full));
    let mut resolver = ModuleResolver {
        package_dir,
        targets,
        cache: BTreeMap::new(),
    };
    resolver.cache.insert(relative.clone(), Rc::new(items));
    resolver.reaches(&relative, Context::Any, 0)
}

/// 파일을 담은 Cargo package 디렉터리와 그 `[features].default`: 파일 위로 올라가며 저장소 안에서 처음 만나는
/// `[package]` manifest.
fn package_of(repo_root: &Path, file: &Path) -> Result<(PathBuf, Vec<String>), String> {
    for dir in file.ancestors().skip(1) {
        if !dir.starts_with(repo_root) {
            break;
        }
        let manifest = dir.join("Cargo.toml");
        if !manifest.is_file() {
            continue;
        }
        let text = std::fs::read_to_string(&manifest).map_err(|e| e.to_string())?;
        let parsed = parse_manifest(&text).map_err(|e| {
            format!(
                "{}를 해석하지 못했습니다: [{}] {}",
                manifest.display(),
                e.code,
                e.message
            )
        })?;
        if parsed.package.is_some() {
            return Ok((
                dir.to_path_buf(),
                parsed.default_features.unwrap_or_default(),
            ));
        }
    }
    Err("Cargo package 안의 파일이 아닙니다".to_owned())
}

/// `.` 경로 조각을 뺀 경로(`..`는 그대로).
fn clean(path: &Path) -> PathBuf {
    path.components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect()
}

/// module 경로 깊이 상한.
const MAX_MODULE_DEPTH: usize = 64;

/// 파일이 컴파일되는 방식. crate 루트와 `mod.rs`는 같은 디렉터리에, 그 밖의 module 파일 `d/m.rs`는 `d/m/`에 하위
/// module을 둡니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Context {
    /// 아직 모름(링크 파일, `mod.rs`).
    Any,
    /// crate 루트로만.
    Root,
    /// 다른 파일의 `mod 이름;` 선언으로만.
    Module,
}

struct ModuleResolver {
    package_dir: PathBuf,
    targets: Vec<CargoTarget>,
    cache: BTreeMap<PathBuf, Rc<SourceItems>>,
}

impl ModuleResolver {
    fn items(&mut self, file: &Path) -> Result<Rc<SourceItems>, String> {
        if let Some(items) = self.cache.get(file) {
            return Ok(Rc::clone(items));
        }
        let text = std::fs::read_to_string(self.package_dir.join(file))
            .map_err(|e| format!("`{}`: {e}", file.display()))?;
        let items =
            Rc::new(scan_items(&text).map_err(|e| {
                format!("`{}`: Rust 소스를 해석하지 못했습니다: {e}", file.display())
            })?);
        self.cache.insert(file.to_path_buf(), Rc::clone(&items));
        Ok(items)
    }

    /// `file`(package 기준)을 `mod 이름;`으로 선언할 수 있는 파일과 그 파일의 컴파일 방식.
    fn declaring_candidates(&self, file: &Path, owner: &Path) -> Vec<(PathBuf, Context)> {
        let mut out = vec![(owner.join("mod.rs"), Context::Any)];
        if let (Some(parent), Some(name)) = (owner.parent(), owner.file_name()) {
            let mut sibling = name.to_os_string();
            sibling.push(".rs");
            out.push((parent.join(sibling), Context::Module));
        }
        for target in &self.targets {
            let root = clean(&target.path);
            if root.parent() == Some(owner) {
                out.push((root, Context::Root));
            }
        }
        out.retain(|(candidate, _)| {
            candidate != file && self.package_dir.join(candidate).is_file()
        });
        out.dedup();
        out
    }

    /// `file`이 기본 시험 실행 target에 컴파일되는지. 아니면 이유입니다.
    fn reaches(&mut self, file: &Path, context: Context, depth: usize) -> Result<(), String> {
        if depth > MAX_MODULE_DEPTH {
            return Err("module 경로가 너무 깊습니다".to_owned());
        }
        let items = self.items(file)?;
        let shown = file.display().to_string();
        if let Some(off) = cfg_off(&effective(&items.inner_attrs)?)? {
            return Err(format!(
                "`{shown}`의 파일 속성 `{off}` 때문에 기본 시험 실행에서 컴파일되지 않습니다"
            ));
        }
        let mut reasons = Vec::new();
        if context != Context::Module {
            for target in self.targets.iter().filter(|t| clean(&t.path) == file) {
                match target.default_test_run() {
                    Ok(()) => return Ok(()),
                    Err(reason) => reasons.push(reason),
                }
            }
        }
        if context != Context::Root {
            if let Some((name, owner)) = module_name_and_owner(file) {
                for (candidate, candidate_context) in self.declaring_candidates(file, &owner) {
                    let parent = self.items(&candidate)?;
                    let shown_parent = candidate.display();
                    for decl in parent.mods.iter().filter(|m| {
                        m.name == name && !m.inline && m.module_scope && m.parent.is_none()
                    }) {
                        let attrs = effective(&decl.attrs)?;
                        if attrs.iter().any(|a| a.path == ["path"]) {
                            reasons.push(format!(
                                "`{shown_parent}`의 `mod {name};`는 #[path]로 경로를 바꿔 해석하지 않습니다"
                            ));
                            continue;
                        }
                        if let Some(off) = cfg_off(&attrs)? {
                            reasons.push(format!(
                                "`{shown_parent}`의 `mod {name};` 속성 `{off}` 때문에 기본 시험 실행에서 컴파일되지 않습니다"
                            ));
                            continue;
                        }
                        match self.reaches(&candidate, candidate_context, depth + 1) {
                            Ok(()) => return Ok(()),
                            Err(reason) => reasons.push(reason),
                        }
                    }
                }
            }
        }
        if reasons.is_empty() {
            return Err(format!(
                "`{shown}`를 컴파일하는 Cargo target이나 `mod` 선언이 없어 기본 시험 실행에서 빌드되지 않습니다"
            ));
        }
        reasons.dedup();
        Err(reasons.join("; "))
    }
}

/// module 파일의 module 이름과 그 module을 담는 디렉터리(`d/m.rs`·`d/m/mod.rs` → (`m`, `d`)).
fn module_name_and_owner(file: &Path) -> Option<(String, PathBuf)> {
    let stem = file.file_name()?.to_str()?.strip_suffix(".rs")?;
    if stem == "mod" {
        let dir = file.parent()?;
        let name = dir.file_name()?.to_str()?;
        return Some((name.to_owned(), dir.parent()?.to_path_buf()));
    }
    Some((stem.to_owned(), file.parent()?.to_path_buf()))
}
