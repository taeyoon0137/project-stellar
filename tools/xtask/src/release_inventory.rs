//! `cargo xtask release-inventory` — 초기 릴리스 로드맵 기능 노출 검사 (XVI.11.8, ADR-0144 결정 5·6).
//!
//! ```text
//! cargo xtask release-inventory [--app <Stellar.app>]
//! ```
//!
//! 빌드 설정과 기능 inventory(`docs/release/initial-release-features.yaml`)를 읽어 내장 터미널, MCP, agent, export,
//! plugin, codegen, 고급 Git UI가 초기 빌드에 노출되지 않음을 확인합니다.
//!
//! 1. **inventory 형식**: 계획서 XVI.11.8의 일곱 기능이 모두 있고 `exposure: off`, 링크 정책(`absent`·`inert`)이
//!    정해져 있으며, 적은 crate가 workspace에 있습니다.
//! 2. **빌드 설정**: 앱이 실제로 실행하는 Rust 코어 빌드 명령(Xcode project의 `Build Rust core (cargo)` build
//!    phase, XVI.9.1)을 읽어 inventory `release_build`(package·`--release`·target)와 맞고 cargo feature를 켜지 않으며
//!    release package 밖을 빌드하지 않는지 봅니다. release package manifest의 `default` feature가 비어 있고, 번들
//!    추가 실행 파일에 기능 실행 파일(`stellar-mcp` 등)이 없습니다.
//! 3. **링크**: `absent` 기능 crate에 release package가 전이적으로도 도달하지 않습니다(normal·build 의존,
//!    [`crate::crate_graph::reach::reach_paths`]). `inert` 기능 crate는 실제로 링크되는지 확인해 inventory가 낡지
//!    않게 합니다.
//! 4. **셸 경계 API·명령**: C ABI 헤더 식별자, FFI 소스 식별자, 셸 공유 명령 이름(`AppCommand`, 메뉴 명령 ID)에 기능
//!    이름 조각이 없습니다. 앱이 코어에 닿는 길은 이 셋뿐이므로(ADR-0013) 진입점이 없으면 기능이 꺼져 있습니다.
//! 5. **고급 Git 쓰기 flag**: 모든 쓰기 기능이 기본 비활성이고 승인된 구현이 없습니다(XXVI.4.2).
//! 6. `--app`이면 빌드한 앱 번들에 기능 실행 파일 이름이 없습니다. 기능 crate가 만드는 실행 파일(`[[bin]]`,
//!    `src/main.rs`)은 모두 그 기능의 `executables`에 있어야 합니다(번들 검사가 빠뜨리지 않게).
//!
//! 종료 코드: 0 통과, 65 위반, 64 입력 오류.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use stellar_git_porcelain::advanced::features::{AdvancedFeatureFlags, AdvancedWriteFeature};
use stellar_project::yaml::{load_restricted, YamlValue};
use stellar_runtime::app_command::AppCommand;

use crate::crate_graph::manifest::{
    member_manifests, parse_manifest, scan_workspace, ManifestEdge, ManifestError, WorkspaceGraph,
};
use crate::crate_graph::reach::reach_paths;

/// inventory 경로(저장소 root 기준).
pub const INVENTORY_PATH: &str = "docs/release/initial-release-features.yaml";

/// C ABI 헤더(저장소 root 기준).
pub const FFI_HEADER: &str = "crates/ffi/include/stellar_ffi.h";

/// 앱 Xcode project(저장소 root 기준). Rust 코어 build phase가 앱이 링크하는 코어의 실제 빌드 명령입니다(XVI.9.1).
pub const XCODE_PROJECT: &str = "apps/macos/Stellar.xcodeproj/project.pbxproj";

/// Rust 코어 build phase 이름(`scripts/macos/rust_core_phase_check.sh`가 같은 phase를 실행해 검사).
pub const RUST_CORE_PHASE: &str = "Build Rust core (cargo)";

/// 계획서 XVI.11.8이 초기 빌드에 노출하지 않는다고 정한 기능.
pub const REQUIRED_FEATURES: [&str; 7] = [
    "terminal",
    "mcp",
    "agent",
    "export",
    "plugin",
    "codegen",
    "advanced-git-ui",
];

/// 링크 정책.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkPolicy {
    /// 앱에 코드가 없어야 함.
    Absent,
    /// 링크되지만 진입점이 없어야 함.
    Inert,
}

/// 기능 항목.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feature {
    pub id: String,
    pub title: String,
    pub exposure: String,
    pub link: LinkPolicy,
    pub reason: Option<String>,
    pub crates: Vec<String>,
    pub executables: Vec<String>,
    pub api_words: Vec<String>,
}

/// release 빌드 설정.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseBuild {
    pub package: String,
    pub profile: String,
    pub target: String,
    pub features: Vec<String>,
    pub bundled_executables: Vec<String>,
}

/// 기능 낱말이 들어 있지만 기능과 무관한 셸 경계 식별자.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfaceAllow {
    pub name: String,
    pub reason: String,
}

/// inventory 전체.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inventory {
    pub build: ReleaseBuild,
    pub surface_allow: Vec<SurfaceAllow>,
    pub features: Vec<Feature>,
}

/// 위반 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub code: &'static str,
    pub message: String,
}

impl std::fmt::Display for Violation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.code, self.message)
    }
}

fn violation(code: &'static str, message: impl Into<String>) -> Violation {
    Violation {
        code,
        message: message.into(),
    }
}

fn scalar(value: &YamlValue, key: &str, at: &str) -> Result<String, Violation> {
    match value.get(key) {
        Some(YamlValue::Scalar(s)) => Ok(s.clone()),
        Some(_) => Err(violation(
            "inventory-format",
            format!("{at}.{key}: 스칼라여야 합니다"),
        )),
        None => Err(violation(
            "inventory-format",
            format!("{at}.{key}: 필수 키입니다"),
        )),
    }
}

fn list(value: &YamlValue, key: &str, at: &str) -> Result<Vec<String>, Violation> {
    match value.get(key) {
        Some(YamlValue::Sequence(items)) => items
            .iter()
            .map(|item| {
                item.as_scalar().map(str::to_owned).ok_or_else(|| {
                    violation(
                        "inventory-format",
                        format!("{at}.{key}: 스칼라 목록이어야 합니다"),
                    )
                })
            })
            .collect(),
        Some(_) => Err(violation(
            "inventory-format",
            format!("{at}.{key}: 목록이어야 합니다"),
        )),
        None => Err(violation(
            "inventory-format",
            format!("{at}.{key}: 필수 키입니다"),
        )),
    }
}

fn closed_keys(value: &YamlValue, keys: &[&str], at: &str) -> Result<(), Violation> {
    let Some(pairs) = value.as_mapping() else {
        return Err(violation(
            "inventory-format",
            format!("{at}: mapping이어야 합니다"),
        ));
    };
    for (key, _) in pairs {
        let name = key.as_scalar().unwrap_or("");
        if !keys.contains(&name) {
            return Err(violation(
                "inventory-format",
                format!("{at}: 알 수 없는 키 `{name}`"),
            ));
        }
    }
    Ok(())
}

/// inventory 텍스트를 읽습니다(기준 제한 YAML loader).
pub fn parse_inventory(text: &str) -> Result<Inventory, Violation> {
    let root = load_restricted(text)
        .map_err(|e| violation("inventory-format", format!("제한 YAML loader: {e}")))?;
    closed_keys(
        &root,
        &[
            "schema_version",
            "release_build",
            "surface_allow",
            "features",
        ],
        "<root>",
    )?;
    let version = scalar(&root, "schema_version", "<root>")?;
    if version != "1" {
        return Err(violation(
            "inventory-format",
            format!("지원하지 않는 schema_version `{version}`"),
        ));
    }
    let build_value = root
        .get("release_build")
        .ok_or_else(|| violation("inventory-format", "release_build가 없습니다"))?;
    closed_keys(
        build_value,
        &[
            "package",
            "profile",
            "target",
            "features",
            "bundled_executables",
        ],
        "release_build",
    )?;
    let build = ReleaseBuild {
        package: scalar(build_value, "package", "release_build")?,
        profile: scalar(build_value, "profile", "release_build")?,
        target: scalar(build_value, "target", "release_build")?,
        features: list(build_value, "features", "release_build")?,
        bundled_executables: list(build_value, "bundled_executables", "release_build")?,
    };
    let mut surface_allow = Vec::new();
    match root.get("surface_allow") {
        None => {}
        Some(YamlValue::Sequence(items)) => {
            for (index, item) in items.iter().enumerate() {
                let at = format!("surface_allow[{index}]");
                closed_keys(item, &["name", "reason"], &at)?;
                let allow = SurfaceAllow {
                    name: scalar(item, "name", &at)?,
                    reason: scalar(item, "reason", &at)?,
                };
                if allow.reason.trim().is_empty() {
                    return Err(violation(
                        "inventory-format",
                        format!("{at}.reason: 비어 있습니다"),
                    ));
                }
                surface_allow.push(allow);
            }
        }
        Some(_) => {
            return Err(violation(
                "inventory-format",
                "surface_allow: 목록이어야 합니다",
            ))
        }
    }
    let Some(YamlValue::Sequence(items)) = root.get("features") else {
        return Err(violation("inventory-format", "features 목록이 없습니다"));
    };
    let mut features = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let at = format!("features[{index}]");
        closed_keys(
            item,
            &[
                "id",
                "title",
                "architecture",
                "exposure",
                "link",
                "reason",
                "crates",
                "executables",
                "api_words",
            ],
            &at,
        )?;
        let link = match scalar(item, "link", &at)?.as_str() {
            "absent" => LinkPolicy::Absent,
            "inert" => LinkPolicy::Inert,
            other => {
                return Err(violation(
                    "inventory-format",
                    format!("{at}.link: absent 또는 inert여야 합니다(`{other}`)"),
                ))
            }
        };
        let reason = match item.get("reason") {
            Some(_) => Some(scalar(item, "reason", &at)?),
            None => None,
        };
        scalar(item, "architecture", &at)?;
        features.push(Feature {
            id: scalar(item, "id", &at)?,
            title: scalar(item, "title", &at)?,
            exposure: scalar(item, "exposure", &at)?,
            link,
            reason,
            crates: list(item, "crates", &at)?,
            executables: list(item, "executables", &at)?,
            api_words: list(item, "api_words", &at)?,
        });
    }
    Ok(Inventory {
        build,
        surface_allow,
        features,
    })
}

/// inventory 자체 규칙(필수 기능, off, 정책 사유, 낱말·crate 비어 있지 않음).
pub fn check_inventory_rules(inventory: &Inventory, graph: &WorkspaceGraph) -> Vec<Violation> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for feature in &inventory.features {
        if !seen.insert(feature.id.as_str()) {
            out.push(violation(
                "inventory-format",
                format!("기능 `{}` 중복", feature.id),
            ));
        }
        if feature.exposure != "off" {
            out.push(violation(
                "feature-exposed",
                format!(
                    "{}: 로드맵 기능은 초기 빌드에서 꺼져 있어야 합니다(exposure `{}`)",
                    feature.id, feature.exposure
                ),
            ));
        }
        if feature.link == LinkPolicy::Inert && feature.reason.as_deref().is_none_or(str::is_empty)
        {
            out.push(violation(
                "inventory-format",
                format!(
                    "{}: inert 기능은 링크되는 이유(reason)를 적습니다",
                    feature.id
                ),
            ));
        }
        if feature.crates.is_empty() || feature.api_words.is_empty() {
            out.push(violation(
                "inventory-format",
                format!("{}: crates와 api_words는 비어 있으면 안 됩니다", feature.id),
            ));
        }
        for name in &feature.crates {
            if !graph.packages.iter().any(|p| p == name) {
                out.push(violation(
                    "unknown-crate",
                    format!("{}: workspace에 없는 crate `{name}`", feature.id),
                ));
            }
        }
        for word in &feature.api_words {
            if word.is_empty()
                || !word
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            {
                out.push(violation(
                    "inventory-format",
                    format!(
                        "{}: api_words `{word}`는 소문자·숫자·`_`만 씁니다",
                        feature.id
                    ),
                ));
            }
        }
    }
    for required in REQUIRED_FEATURES {
        if !seen.contains(required) {
            out.push(violation(
                "feature-missing",
                format!("계획서 XVI.11.8 기능 `{required}`이 inventory에 없습니다"),
            ));
        }
    }
    out
}

/// release 빌드 설정: `--features` 없음, release package의 `default` feature 비어 있음, 번들 실행 파일 확인.
pub fn check_build_settings(
    inventory: &Inventory,
    graph: &WorkspaceGraph,
    package_manifest: &str,
) -> Vec<Violation> {
    let mut out = Vec::new();
    let build = &inventory.build;
    if !graph.packages.contains(&build.package) {
        out.push(violation(
            "unknown-crate",
            format!("release package `{}`가 workspace에 없습니다", build.package),
        ));
    }
    if build.profile != "release" {
        out.push(violation(
            "build-setting",
            format!("release_build.profile은 release입니다(`{}`)", build.profile),
        ));
    }
    if !build.features.is_empty() {
        out.push(violation(
            "build-setting",
            format!(
                "release 빌드는 cargo --features를 쓰지 않습니다({})",
                build.features.join(", ")
            ),
        ));
    }
    if let Some(defaults) = default_features(package_manifest) {
        if !defaults.is_empty() {
            out.push(violation(
                "build-setting",
                format!(
                    "{}의 default feature가 비어 있지 않습니다({})",
                    build.package,
                    defaults.join(", ")
                ),
            ));
        }
    }
    for exe in &build.bundled_executables {
        for feature in &inventory.features {
            if feature.executables.contains(exe) {
                out.push(violation(
                    "bundled-feature-executable",
                    format!(
                        "번들 실행 파일 `{exe}`는 꺼진 기능 `{}`의 실행 파일입니다",
                        feature.id
                    ),
                ));
            }
        }
    }
    out
}

/// Cargo manifest의 `[features]` 표 `default` 값(표가 없거나 `default`가 없으면 `None`).
pub fn default_features(manifest: &str) -> Option<Vec<String>> {
    let mut inside = false;
    let mut collecting: Option<String> = None;
    for raw in manifest.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if let Some(buffer) = collecting.as_mut() {
            buffer.push_str(line);
            if line.contains(']') {
                return Some(parse_string_array(buffer));
            }
            continue;
        }
        if line.starts_with('[') && !line.starts_with("[[") {
            inside = line == "[features]";
            continue;
        }
        if inside {
            if let Some(rest) = line.strip_prefix("default") {
                let rest = rest.trim_start();
                if let Some(value) = rest.strip_prefix('=') {
                    let value = value.trim().to_owned();
                    if value.contains(']') {
                        return Some(parse_string_array(&value));
                    }
                    collecting = Some(value);
                }
            }
        }
    }
    collecting.map(|buffer| parse_string_array(&buffer))
}

fn parse_string_array(text: &str) -> Vec<String> {
    text.split('"')
        .enumerate()
        .filter(|(i, _)| i % 2 == 1)
        .map(|(_, s)| s.to_owned())
        .collect()
}

/// pbxproj에서 이름이 `phase`인 build phase object의 `shellScript` 값(따옴표 escape를 푼 텍스트).
///
/// object 정의(`<ID> /* <phase> */ = {`)부터 그 object를 닫는 `};` 줄 사이에서 찾습니다. 목록 안 참조
/// (`<ID> /* <phase> */,`)는 정의가 아닙니다. 찾지 못하면 `None`입니다.
pub fn build_phase_script(pbxproj: &str, phase: &str) -> Option<String> {
    let header = format!("/* {phase} */ = {{");
    let mut lines = pbxproj.lines().skip_while(|line| !line.contains(&header));
    lines.next()?;
    let key = "shellScript = \"";
    let line = lines
        .take_while(|line| line.trim() != "};")
        .find_map(|line| line.trim_start().strip_prefix(key))?;
    let mut out = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
}

/// 셸 스크립트를 단순 명령 문장으로 나눕니다.
///
/// 주석(`#` 뒤)을 지우고, 줄 끝 `\` 이음은 한 줄로 합치고, 명령 구분자(`;`·`&&`·`||`·`|`·`&`)로 나눕니다. 구분자가
/// 낱말에 붙어 있어도(`darwin;`) 나눕니다. 한 줄에 이어 쓴 두 번째 명령이나 다음 줄로 넘긴 인자를 놓치지 않기 위한
/// 것이고, 셸 문법 전체(따옴표 안 구분자, 변수 전개)를 해석하지는 않습니다.
fn shell_statements(script: &str) -> Vec<String> {
    let mut logical = Vec::new();
    let mut pending = String::new();
    for line in script.lines() {
        let code = line.split('#').next().unwrap_or("").trim_end();
        match code.strip_suffix('\\') {
            Some(head) => {
                pending.push_str(head);
                pending.push(' ');
            }
            None => {
                pending.push_str(code);
                logical.push(std::mem::take(&mut pending));
            }
        }
    }
    logical.push(pending);
    logical
        .iter()
        .flat_map(|line| line.split([';', '&', '|']))
        .map(str::trim)
        .filter(|statement| !statement.is_empty())
        .map(str::to_owned)
        .collect()
}

/// 문장이 `cargo build`(별칭 `b`, `+toolchain`·전역 옵션 허용) 명령이면 build 인자를 돌려줍니다.
fn cargo_build_args(words: &[&str]) -> Option<Vec<String>> {
    let at = words.iter().position(|word| {
        let word = word.trim_matches(|c| c == '"' || c == '\'');
        word == "cargo" || word.ends_with("/cargo")
    })?;
    let mut i = at + 1;
    while let Some(word) = words.get(i) {
        if word.starts_with('+') || word.starts_with('-') {
            // 값을 다음 낱말로 받는 전역 옵션(`-C <dir>`, `-Z <flag>`, `--config <v>`, `--color <when>`).
            if matches!(*word, "-C" | "-Z" | "--config" | "--color") {
                i += 1;
            }
            i += 1;
            continue;
        }
        break;
    }
    match words.get(i) {
        Some(&"build") | Some(&"b") => {
            Some(words[i + 1..].iter().map(|w| (*w).to_owned()).collect())
        }
        _ => None,
    }
}

/// `cargo build` 인자에서 읽은 빌드 설정.
#[derive(Debug, Default)]
struct BuildArgs {
    packages: Vec<String>,
    target: Option<String>,
    release: bool,
    features: bool,
}

/// `cargo build` 인자를 읽습니다. 긴 옵션은 `--flag value`·`--flag=value`, 짧은 옵션은 붙여 쓴 값(`-Fagent`,
/// `-pstellar-mcp`)과 묶음(`-rF agent`)도 읽습니다.
fn parse_build_args(args: &[String], profile: &str) -> BuildArgs {
    let mut out = BuildArgs::default();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if let Some(long) = arg.strip_prefix("--") {
            let (flag, inline) = match long.split_once('=') {
                Some((flag, value)) => (flag, Some(value.to_owned())),
                None => (long, None),
            };
            let mut value = || {
                inline.clone().or_else(|| {
                    i += 1;
                    args.get(i).cloned()
                })
            };
            match flag {
                "package" => out.packages.push(value().unwrap_or_default()),
                "target" => out.target = value(),
                "release" => out.release = true,
                "profile" => out.release |= value().as_deref() == Some(profile),
                "features" | "all-features" => out.features = true,
                _ => {}
            }
        } else if let Some(cluster) = arg.strip_prefix('-').filter(|c| !c.is_empty()) {
            for (at, c) in cluster.char_indices() {
                // 값을 받는 짧은 옵션: 묶음의 나머지가 값이고, 비어 있으면 다음 낱말이 값입니다.
                if matches!(c, 'p' | 'F' | 'j' | 'Z' | 'C') {
                    let rest = &cluster[at + c.len_utf8()..];
                    let value = if rest.is_empty() {
                        i += 1;
                        args.get(i).cloned().unwrap_or_default()
                    } else {
                        rest.to_owned()
                    };
                    match c {
                        'p' => out.packages.push(value),
                        'F' => out.features = true,
                        _ => {}
                    }
                    break;
                }
                if c == 'r' {
                    out.release = true;
                }
            }
        }
        i += 1;
    }
    out
}

/// Rust 코어 build phase 스크립트의 `cargo build` 명령이 inventory `release_build`와 맞는지 검사합니다.
///
/// - `cargo build`가 하나 이상 있고, 모두 release package만 빌드하며(`-p`/`--package`), cargo feature를 켜지
///   않습니다(`-F`·`--features`·`--all-features`, 붙여 쓴 짧은 옵션 포함).
/// - 그 가운데 `-p <package> --release --target <target>` 명령(inventory `release_build`)이 있습니다.
///
/// 스크립트는 [`shell_statements`]로 명령 문장마다 나눠 봅니다(한 줄의 여러 명령, `\` 줄 이음).
/// 스크립트가 없으면(`None`) 검사를 건너뛰지 않고 위반입니다(닫힌 쪽 실패).
pub fn check_build_phase(inventory: &Inventory, script: Option<&str>) -> Vec<Violation> {
    let build = &inventory.build;
    let Some(script) = script else {
        return vec![violation(
            "build-setting",
            format!("{XCODE_PROJECT}: `{RUST_CORE_PHASE}` build phase 스크립트를 찾지 못했습니다"),
        )];
    };
    let mut out = Vec::new();
    let mut commands = 0;
    let mut release_commands = 0;
    for statement in shell_statements(script) {
        let words: Vec<&str> = statement.split_whitespace().collect();
        let Some(args) = cargo_build_args(&words) else {
            continue;
        };
        commands += 1;
        let BuildArgs {
            packages,
            target,
            release,
            features,
        } = parse_build_args(&args, &build.profile);
        if features {
            out.push(violation(
                "build-setting",
                format!("Rust 코어 build phase가 cargo feature를 켭니다: `{statement}`"),
            ));
        }
        if packages.is_empty() || packages.iter().any(|p| *p != build.package) {
            out.push(violation(
                "build-setting",
                format!(
                    "Rust 코어 build phase가 release package `{}`만 빌드하지 않습니다: `{statement}`",
                    build.package
                ),
            ));
        }
        if release
            && target.as_deref() == Some(build.target.as_str())
            && packages.len() == 1
            && packages[0] == build.package
        {
            release_commands += 1;
        }
    }
    if commands == 0 {
        out.push(violation(
            "build-setting",
            format!("`{RUST_CORE_PHASE}` build phase에 cargo build 명령이 없습니다"),
        ));
    } else if release_commands == 0 {
        out.push(violation(
            "build-setting",
            format!(
                "`{RUST_CORE_PHASE}` build phase에 inventory release_build 명령(-p {} --release --target {})이 \
                 없습니다",
                build.package, build.target
            ),
        ));
    }
    out
}

/// release package가 normal·build 의존으로 도달하는 crate와 최단 경로.
pub fn release_reach(
    package: &str,
    edges: &[ManifestEdge],
) -> std::collections::BTreeMap<String, Vec<String>> {
    let propagating: Vec<ManifestEdge> = edges
        .iter()
        .filter(|e| e.table.kind.propagates())
        .cloned()
        .collect();
    reach_paths(package, &propagating)
}

/// 링크 정책 검사.
pub fn check_link_policy(inventory: &Inventory, graph: &WorkspaceGraph) -> Vec<Violation> {
    let reach = release_reach(&inventory.build.package, &graph.edges);
    let mut out = Vec::new();
    for feature in &inventory.features {
        match feature.link {
            LinkPolicy::Absent => {
                for name in &feature.crates {
                    if let Some(path) = reach.get(name) {
                        out.push(violation(
                            "feature-linked",
                            format!(
                                "{}: release 빌드가 꺼진 기능 crate에 도달합니다: {}",
                                feature.id,
                                path.join(" -> ")
                            ),
                        ));
                    }
                }
            }
            LinkPolicy::Inert => {
                if !feature.crates.iter().any(|name| reach.contains_key(name)) {
                    out.push(violation(
                        "inventory-stale",
                        format!(
                            "{}: inert로 적었지만 release 빌드에 링크되지 않습니다(absent로 바꿉니다)",
                            feature.id
                        ),
                    ));
                }
            }
        }
    }
    out
}

/// 식별자를 이름 조각으로 나눕니다(`_`·`.`·`-`·영숫자 밖 문자·소문자→대문자 경계, 소문자로).
pub fn identifier_parts(identifier: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut previous_lower = false;
    for c in identifier.chars() {
        if !c.is_ascii_alphanumeric() {
            if !current.is_empty() {
                parts.push(std::mem::take(&mut current));
            }
            previous_lower = false;
            continue;
        }
        if c.is_ascii_uppercase() && previous_lower && !current.is_empty() {
            parts.push(std::mem::take(&mut current));
        }
        previous_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        current.push(c.to_ascii_lowercase());
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

/// 식별자에 낱말(`a_b`는 연속 두 조각)이 들어 있는지.
pub fn contains_word(identifier: &str, word: &str) -> bool {
    let parts = identifier_parts(identifier);
    let needle: Vec<&str> = word.split('_').collect();
    !needle.is_empty()
        && parts
            .windows(needle.len())
            .any(|window| window.iter().zip(&needle).all(|(a, b)| a == b))
}

/// 주석·문자열을 뺀 소스의 식별자(C 헤더와 Rust 소스 공용, 중복 제거·정렬).
pub fn code_identifiers(source: &str) -> BTreeSet<String> {
    let chars: Vec<char> = source.chars().collect();
    let mut out = BTreeSet::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '/' && next == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && next == Some('*') {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i += 2;
            continue;
        }
        if c == 'r' && (next == Some('#') || next == Some('"')) {
            // raw string literal r#"..."#
            let mut j = i + 1;
            let mut hashes = 0;
            while chars.get(j) == Some(&'#') {
                hashes += 1;
                j += 1;
            }
            if chars.get(j) == Some(&'"') {
                j += 1;
                loop {
                    if j >= chars.len() {
                        break;
                    }
                    if chars[j] == '"' && (0..hashes).all(|k| chars.get(j + 1 + k) == Some(&'#')) {
                        j += 1 + hashes;
                        break;
                    }
                    j += 1;
                }
                i = j;
                continue;
            }
        }
        if c == '"' {
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' {
                    i += 1;
                }
                i += 1;
            }
            i += 1;
            continue;
        }
        if c == '\'' {
            // 문자 literal('x', '\n')은 건너뛰고 lifetime('a)은 식별자로 둡니다.
            if chars.get(i + 2) == Some(&'\'') {
                i += 3;
                continue;
            }
            if next == Some('\\') {
                let mut j = i + 2;
                while j < chars.len() && chars[j] != '\'' {
                    j += 1;
                }
                i = j + 1;
                continue;
            }
            i += 1;
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.insert(chars[start..i].iter().collect());
            continue;
        }
        i += 1;
    }
    out
}

/// 셸 경계 이름 하나(출처와 이름).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SurfaceName {
    pub source: String,
    pub name: String,
}

/// 셸 경계 이름 모음: 헤더 식별자, FFI 소스 식별자, 셸 공유 명령 이름.
pub fn shell_surface(repo_root: &Path) -> Result<Vec<SurfaceName>, String> {
    let mut names = Vec::new();
    let header = std::fs::read_to_string(repo_root.join(FFI_HEADER))
        .map_err(|e| format!("{FFI_HEADER}: {e}"))?;
    for name in code_identifiers(&header) {
        names.push(SurfaceName {
            source: FFI_HEADER.to_owned(),
            name,
        });
    }
    let src = repo_root.join("crates/ffi/src");
    let mut files = Vec::new();
    collect_rs(&src, &mut files).map_err(|e| format!("crates/ffi/src: {e}"))?;
    files.sort();
    for file in files {
        let text =
            std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let relative = file
            .strip_prefix(repo_root)
            .unwrap_or(&file)
            .display()
            .to_string();
        for name in code_identifiers(&text) {
            names.push(SurfaceName {
                source: relative.clone(),
                name,
            });
        }
    }
    for command in AppCommand::ALL {
        names.push(SurfaceName {
            source: "stellar_runtime::app_command::AppCommand".to_owned(),
            name: command.name().to_owned(),
        });
    }
    Ok(names)
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect_rs(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

/// 셸 경계 이름에 꺼진 기능 낱말이 있는지.
pub fn check_surface(inventory: &Inventory, surface: &[SurfaceName]) -> Vec<Violation> {
    let mut out = Vec::new();
    let allowed: BTreeSet<&str> = inventory
        .surface_allow
        .iter()
        .map(|a| a.name.as_str())
        .collect();
    for allow in &inventory.surface_allow {
        let used = surface.iter().any(|n| n.name == allow.name);
        let has_word = inventory
            .features
            .iter()
            .flat_map(|f| &f.api_words)
            .any(|w| contains_word(&allow.name, w));
        if !used || !has_word {
            out.push(violation(
                "inventory-stale",
                format!(
                    "surface_allow `{}`가 셸 경계에 없거나 기능 낱말을 담지 않습니다(지웁니다)",
                    allow.name
                ),
            ));
        }
    }
    for feature in &inventory.features {
        for word in &feature.api_words {
            for name in surface {
                if allowed.contains(name.name.as_str()) {
                    continue;
                }
                if contains_word(&name.name, word) {
                    out.push(violation(
                        "feature-entry-point",
                        format!(
                            "{}: 셸 경계에 꺼진 기능 이름 `{word}`가 있습니다: {} ({})",
                            feature.id, name.name, name.source
                        ),
                    ));
                }
            }
        }
    }
    out
}

/// 고급 Git 쓰기 기능 flag가 모두 꺼져 있고 승인된 구현이 없음.
pub fn check_advanced_git_flags() -> Vec<Violation> {
    let flags = AdvancedFeatureFlags::default();
    let mut out = Vec::new();
    for feature in AdvancedWriteFeature::ALL {
        if flags.is_enabled(feature) || feature.approved_task().is_some() {
            out.push(violation(
                "feature-exposed",
                format!(
                    "고급 Git 쓰기 기능 `{}`이 켜질 수 있습니다",
                    feature.as_str()
                ),
            ));
        }
    }
    out
}

fn manifest_error(path: &Path, error: &ManifestError) -> String {
    format!("{}: [{}] {}", path.display(), error.code, error.message)
}

/// workspace package 이름 → manifest 경로.
///
/// crate graph 검사([`crate::crate_graph::manifest`])와 같은 manifest 해석기와 member 규칙(`crates/*`,
/// `tools/stellar-*`, 루트 `[workspace].members`)을 씁니다. 별도 이름 찾기를 두지 않습니다.
pub fn package_manifests(repo_root: &Path) -> Result<BTreeMap<String, PathBuf>, String> {
    let read =
        |path: &Path| std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()));
    let root_manifest = repo_root.join("Cargo.toml");
    let root =
        parse_manifest(&read(&root_manifest)?).map_err(|e| manifest_error(&root_manifest, &e))?;
    let members = member_manifests(
        repo_root,
        &root.workspace_members.unwrap_or_default(),
        &root.workspace_exclude.unwrap_or_default(),
    )
    .map_err(|e| manifest_error(repo_root, &e))?;
    let mut out = BTreeMap::new();
    for manifest in members {
        let parsed =
            parse_manifest(&read(&manifest)?).map_err(|e| manifest_error(&manifest, &e))?;
        if let Some(name) = parsed.package {
            out.insert(name, manifest);
        }
    }
    Ok(out)
}

/// Cargo package가 만드는 실행 파일 이름(`[[bin]]` 표의 `name`, `src/main.rs`가 있으면 package 이름).
///
/// `src/bin/` 자동 발견 실행 파일은 해석하지 않고 오류입니다(닫힌 쪽 실패, 기능 crate는 `[[bin]]`으로 선언).
pub fn package_binaries(manifest: &Path) -> Result<Vec<String>, String> {
    let text =
        std::fs::read_to_string(manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
    let mut out = binaries_in_manifest(&text);
    let dir = manifest.parent().unwrap_or(Path::new("."));
    if dir.join("src/bin").is_dir() {
        return Err(format!(
            "{}: src/bin 자동 발견 실행 파일은 해석하지 않습니다([[bin]]으로 선언합니다)",
            dir.display()
        ));
    }
    if dir.join("src/main.rs").is_file() {
        let name = parse_manifest(&text)
            .map_err(|e| manifest_error(manifest, &e))?
            .package
            .ok_or_else(|| format!("{}: [package].name이 없습니다", manifest.display()))?;
        if !out.contains(&name) {
            out.push(name);
        }
    }
    Ok(out)
}

/// manifest 텍스트의 `[[bin]]` 표 `name` 값.
pub fn binaries_in_manifest(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_bin = false;
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') {
            in_bin = line == "[[bin]]";
            continue;
        }
        if in_bin {
            if let Some(value) = toml_string_value(line, "name") {
                out.push(value);
                in_bin = false;
            }
        }
    }
    out
}

fn toml_string_value(line: &str, key: &str) -> Option<String> {
    let rest = line.strip_prefix(key)?.trim_start();
    let value = rest.strip_prefix('=')?.trim();
    let value = value.strip_prefix('"')?;
    value.split('"').next().map(str::to_owned)
}

/// 기능 crate가 만드는 실행 파일이 모두 그 기능의 `executables`에 있는지(번들 검사가 빠뜨리지 않게).
///
/// `binaries`는 package 이름으로 실행 파일 목록을 돌려줍니다(manifest를 찾거나 해석하지 못하면 `Err` → 위반).
pub fn check_feature_executables(
    inventory: &Inventory,
    binaries: impl Fn(&str) -> Result<Vec<String>, String>,
) -> Vec<Violation> {
    let mut out = Vec::new();
    for feature in &inventory.features {
        for name in &feature.crates {
            match binaries(name) {
                Ok(bins) => {
                    for bin in bins {
                        if !feature.executables.contains(&bin) {
                            out.push(violation(
                                "inventory-stale",
                                format!(
                                    "{}: 기능 crate `{name}`의 실행 파일 `{bin}`이 executables에 없습니다",
                                    feature.id
                                ),
                            ));
                        }
                    }
                }
                Err(reason) => out.push(violation(
                    "feature-executables",
                    format!(
                        "{}: 기능 crate `{name}`의 실행 파일을 확인하지 못했습니다: {reason}",
                        feature.id
                    ),
                )),
            }
        }
    }
    out
}

/// 앱 번들 안 파일 이름에 기능 실행 파일이 있는지.
pub fn check_app_bundle(inventory: &Inventory, app: &Path) -> Vec<Violation> {
    let mut files = Vec::new();
    let mut stack = vec![app.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.filter_map(Result::ok) {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    let mut out = Vec::new();
    for file in files {
        let Some(name) = file.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        for feature in &inventory.features {
            if feature.executables.iter().any(|exe| exe == name) {
                out.push(violation(
                    "bundled-feature-executable",
                    format!(
                        "{}: 앱 번들에 꺼진 기능 실행 파일이 있습니다: {}",
                        feature.id,
                        file.strip_prefix(app).unwrap_or(&file).display()
                    ),
                ));
            }
        }
    }
    out
}

/// 검사 결과.
#[derive(Debug, Clone, Default)]
pub struct InventoryReport {
    pub violations: Vec<Violation>,
    /// 기능별 release 빌드 링크 crate.
    pub linked: Vec<(String, Vec<String>)>,
    /// 검사한 셸 경계 이름 수.
    pub surface_names: usize,
}

/// 저장소 전체 검사.
pub fn run_inventory(repo_root: &Path, app: Option<&Path>) -> Result<InventoryReport, String> {
    let text = std::fs::read_to_string(repo_root.join(INVENTORY_PATH))
        .map_err(|e| format!("{INVENTORY_PATH}: {e}"))?;
    let inventory = parse_inventory(&text).map_err(|v| v.to_string())?;
    let graph = scan_workspace(repo_root).map_err(|e| format!("{e:?}"))?;
    let mut violations = check_inventory_rules(&inventory, &graph);
    let manifests = package_manifests(repo_root)?;
    // release package manifest를 읽지 못하면 `default` feature 검사를 건너뛰지 않고 위반으로 둡니다(닫힌 쪽 실패).
    let package_manifest = match manifests
        .get(&inventory.build.package)
        .and_then(|p| std::fs::read_to_string(p).ok())
    {
        Some(text) => text,
        None => {
            violations.push(violation(
                "build-setting",
                format!(
                    "release package `{}`의 Cargo.toml을 읽지 못해 default feature를 확인할 수 없습니다",
                    inventory.build.package
                ),
            ));
            String::new()
        }
    };
    violations.extend(check_build_settings(&inventory, &graph, &package_manifest));
    // 실제 빌드 명령(Xcode Rust 코어 build phase)이 inventory release_build와 맞는지. 읽지 못하면 위반입니다.
    let phase = std::fs::read_to_string(repo_root.join(XCODE_PROJECT))
        .ok()
        .and_then(|pbxproj| build_phase_script(&pbxproj, RUST_CORE_PHASE));
    violations.extend(check_build_phase(&inventory, phase.as_deref()));
    violations.extend(check_feature_executables(&inventory, |name| {
        let manifest = manifests
            .get(name)
            .ok_or_else(|| "workspace member에 없습니다".to_owned())?;
        package_binaries(manifest)
    }));
    violations.extend(check_link_policy(&inventory, &graph));
    let surface = shell_surface(repo_root)?;
    violations.extend(check_surface(&inventory, &surface));
    violations.extend(check_advanced_git_flags());
    if let Some(app) = app {
        violations.extend(check_app_bundle(&inventory, app));
    }
    let reach = release_reach(&inventory.build.package, &graph.edges);
    let linked = inventory
        .features
        .iter()
        .map(|f| {
            (
                f.id.clone(),
                f.crates
                    .iter()
                    .filter(|c| reach.contains_key(*c))
                    .cloned()
                    .collect(),
            )
        })
        .collect();
    Ok(InventoryReport {
        violations,
        linked,
        surface_names: surface.len(),
    })
}

/// CLI 실행.
pub fn run_cli(args: &[String], repo_root: &Path) -> Result<(), (i32, String)> {
    let usage = || {
        (
            64,
            "사용법: cargo xtask release-inventory [--app <Stellar.app>]".to_owned(),
        )
    };
    let app = match args {
        [] => None,
        [flag, path] if flag == "--app" => Some(PathBuf::from(path)),
        _ => return Err(usage()),
    };
    if let Some(app) = &app {
        if !app.is_dir() {
            return Err((
                64,
                format!("앱 번들 디렉터리가 아닙니다: {}", app.display()),
            ));
        }
    }
    let report = run_inventory(repo_root, app.as_deref()).map_err(|e| (70, e))?;
    for (id, linked) in &report.linked {
        let state = if linked.is_empty() {
            "링크 없음".to_owned()
        } else {
            format!("링크됨(진입점 없어야 함): {}", linked.join(", "))
        };
        println!("{id}: off, {state}");
    }
    println!("셸 경계 이름 {}개 검사", report.surface_names);
    if report.violations.is_empty() {
        println!("release feature inventory 통과: 로드맵 기능 7개 모두 초기 빌드 비노출");
        Ok(())
    } else {
        for v in &report.violations {
            eprintln!("{v}");
        }
        Err((
            65,
            format!(
                "release feature inventory 위반 {}건",
                report.violations.len()
            ),
        ))
    }
}

#[cfg(test)]
mod tests;
