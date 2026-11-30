//! Cargo manifest 내부 의존 추출 (XXIX.1.1).
//!
//! crate graph 검사에 필요한 부분만 읽는 제한 TOML 해석기입니다. `[package].name`과 다음 표의
//! 의존 이름을 추출합니다.
//!
//! - `[dependencies]`, `[build-dependencies]`, `[dev-dependencies]`(밑줄 표기 포함)
//! - `[target.<spec>.dependencies]` 등 target 한정 표
//! - `[dependencies.<name>]` 형태의 하위 표와 `<name>.path = ...` 같은 dotted key
//! - 의존 표 자체나 그 상위 표를 inline table로 쓴 형태(`dev-dependencies = { .. }`,
//!   `[target.'cfg(unix)']` 아래 `dependencies = { .. }`, `[target]` 아래 `'cfg(unix)' = { .. }`,
//!   `target = { .. }`, `workspace = { dependencies = { .. } }`)
//! - `package = "..."` 이름 변경과 `[workspace.dependencies]`를 상속하는 `workspace = true`
//! - 의존의 `path = "..."`(자동 workspace member 판정용)와 루트 `[workspace].members`·`exclude`
//! - release 검사(XVI.11.8·XVI.11.9, ADR-0144 개정)가 쓰는 값: `[features].default`, target 표(`[lib]`,
//!   `[[bin]]`·`[[test]]`·`[[bench]]`·`[[example]]`, inline `bin = [{ .. }]`)의 `name`·`path`·
//!   `required-features`·`test`·`harness`, `[package]`의 `edition`·`autolib`·`autobins`·`autotests`,
//!   `[workspace.package].edition`. 이 값으로 package의 실제 target을 찾는 일은 [`super::targets`]가 합니다.
//!
//! 검사 대상 manifest는 [`scan_workspace`]가 Cargo의 workspace member 규칙(path 의존 자동 member,
//! `exclude`, root package)대로 모읍니다.
//!
//! 문자열·배열·inline table·주석을 구분해 문장 단위로 나누므로, 여러 줄 배열이나 문자열 안의
//! `stellar-*` 텍스트를 의존으로 오인하지 않습니다. 해석할 수 없는 구문(값 하나 뒤에 다른 내용이
//! 붙은 문장, 의존 표 위치에 표가 아닌 값 등)은 오류로 거부합니다(fail closed). 입력 크기는
//! [`MAX_MANIFEST_BYTES`]로 제한하고 모든 처리는 반복문입니다.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// manifest 한 개의 최대 크기(bytes). 넘으면 `manifest-too-large`로 거부합니다.
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;

/// 내부(workspace 제품) crate 이름 prefix.
pub const INTERNAL_PREFIX: &str = "stellar-";

/// 의존 표 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DepKind {
    /// `[dependencies]`
    Normal,
    /// `[build-dependencies]`
    Build,
    /// `[dev-dependencies]`
    Dev,
}

impl DepKind {
    /// 표 이름(정규 표기).
    pub fn table_name(self) -> &'static str {
        match self {
            DepKind::Normal => "dependencies",
            DepKind::Build => "build-dependencies",
            DepKind::Dev => "dev-dependencies",
        }
    }

    /// 이 crate에 의존하는 crate를 빌드할 때도 함께 빌드되는 종류인지 여부입니다.
    /// dev 의존은 그 crate 자신의 test·example·bench에서만 쓰이므로 전이되지 않습니다.
    pub fn propagates(self) -> bool {
        !matches!(self, DepKind::Dev)
    }

    fn from_segment(segment: &str) -> Option<DepKind> {
        match segment {
            "dependencies" => Some(DepKind::Normal),
            "build-dependencies" | "build_dependencies" => Some(DepKind::Build),
            "dev-dependencies" | "dev_dependencies" => Some(DepKind::Dev),
            _ => None,
        }
    }
}

/// 의존이 선언된 표(종류 + target spec).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DepTable {
    pub kind: DepKind,
    /// `[target.<spec>.*]` 표의 spec(따옴표 제거). 일반 표면 `None`.
    pub target: Option<String>,
}

impl DepTable {
    /// 진단용 표 표기(예: `[dev-dependencies]`, `[target.'cfg(unix)'.dependencies]`).
    pub fn label(&self) -> String {
        match &self.target {
            None => format!("[{}]", self.kind.table_name()),
            Some(spec) => format!("[target.'{spec}'.{}]", self.kind.table_name()),
        }
    }
}

/// manifest 해석 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestError {
    pub code: &'static str,
    pub message: String,
}

impl ManifestError {
    pub(super) fn new(code: &'static str, message: impl Into<String>) -> Self {
        ManifestError {
            code,
            message: message.into(),
        }
    }

    fn at(code: &'static str, line: usize, message: impl Into<String>) -> Self {
        ManifestError::new(code, format!("{line}행: {}", message.into()))
    }
}

/// manifest에 선언된 의존 하나(이름 변경·상속 해석 전).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct DeclaredDep {
    /// 표에 쓰인 key.
    pub key: String,
    /// `package = "..."`로 지정한 실제 package 이름.
    pub package: Option<String>,
    /// `workspace = true`로 `[workspace.dependencies]`를 상속하는지 여부.
    pub inherits_workspace: bool,
    /// `path = "..."` 원문(이 manifest 디렉터리 기준). `workspace = true`로 상속한 path는 루트의
    /// [`ParsedManifest::workspace_dep_paths`]에 있습니다.
    pub path: Option<String>,
    pub table: DepTable,
}

impl DeclaredDep {
    /// 실제 package 이름(이름 변경과 workspace 상속 반영).
    pub fn resolved_name(&self, workspace_renames: &BTreeMap<String, String>) -> String {
        if let Some(package) = &self.package {
            return package.clone();
        }
        if self.inherits_workspace {
            if let Some(package) = workspace_renames.get(&self.key) {
                return package.clone();
            }
        }
        self.key.clone()
    }
}

/// Cargo target 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TargetKind {
    /// `[lib]`
    Lib,
    /// `[[bin]]`
    Bin,
    /// `[[test]]`
    Test,
    /// `[[bench]]`
    Bench,
    /// `[[example]]`
    Example,
}

impl TargetKind {
    /// 표 이름(`lib`, `bin`, `test`, `bench`, `example`).
    pub fn table_name(self) -> &'static str {
        match self {
            TargetKind::Lib => "lib",
            TargetKind::Bin => "bin",
            TargetKind::Test => "test",
            TargetKind::Bench => "bench",
            TargetKind::Example => "example",
        }
    }

    /// 표 배열(`[[..]]`)로 쓰는 target 종류(`bin`·`test`·`bench`·`example`).
    fn array_from_segment(segment: &str) -> Option<TargetKind> {
        match segment {
            "bin" => Some(TargetKind::Bin),
            "test" => Some(TargetKind::Test),
            "bench" => Some(TargetKind::Bench),
            "example" => Some(TargetKind::Example),
            _ => None,
        }
    }
}

/// manifest에 선언한 target 표 하나(`[lib]`, `[[bin]]`, `[[test]]`, `[[bench]]`, `[[example]]`, inline
/// `bin = [{ .. }]` 포함). 이 검사가 쓰는 key만 담고, 그 밖의 key(`crate-type`, `doc` 등)는 읽지 않습니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetDecl {
    pub kind: TargetKind,
    /// `name`.
    pub name: Option<String>,
    /// `path` 원문(package 디렉터리 기준).
    pub path: Option<String>,
    /// `required-features`.
    pub required_features: Option<Vec<String>>,
    /// `test`.
    pub test: Option<bool>,
    /// `harness`.
    pub harness: Option<bool>,
}

impl TargetDecl {
    fn new(kind: TargetKind) -> Self {
        TargetDecl {
            kind,
            name: None,
            path: None,
            required_features: None,
            test: None,
            harness: None,
        }
    }
}

/// `[package]`의 target 자동 발견 설정(`autolib`·`autobins`·`autotests`). 없으면 `None`(Cargo 기본값).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AutoDiscovery {
    pub lib: Option<bool>,
    pub bins: Option<bool>,
    pub tests: Option<bool>,
}

/// `[package].edition` 선언.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditionDecl {
    /// `edition = "2021"`
    Value(String),
    /// `edition.workspace = true`(`[workspace.package].edition` 상속)
    Workspace,
}

/// 해석된 manifest.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedManifest {
    /// `[package].name`. virtual manifest면 `None`.
    pub package: Option<String>,
    /// 모든 의존 표의 의존(외부 포함), 정렬·중복 제거.
    pub deps: Vec<DeclaredDep>,
    /// `[workspace.dependencies]`에서 `package = "..."`로 이름을 바꾼 항목(key → package).
    pub workspace_renames: BTreeMap<String, String>,
    /// `[workspace.dependencies]`의 `path = "..."` 원문(key → path, workspace 루트 기준).
    pub workspace_dep_paths: BTreeMap<String, String>,
    /// `[workspace].members`(선언 순서). 없으면 `None`.
    pub workspace_members: Option<Vec<String>>,
    /// `[workspace].exclude`(선언 순서). 없으면 `None`.
    pub workspace_exclude: Option<Vec<String>>,
    /// `[workspace]` 표가 있는지(workspace 루트 manifest).
    pub workspace_root: bool,
    /// `[workspace.package].edition`.
    pub workspace_edition: Option<String>,
    /// `[package].edition`. 없으면 `None`(Cargo는 2015로 봄).
    pub edition: Option<EditionDecl>,
    /// `[features].default`(cargo 기본 feature). `default` key가 없으면 `None`.
    pub default_features: Option<Vec<String>>,
    /// target 표(선언 순서).
    pub targets: Vec<TargetDecl>,
    /// target 자동 발견 설정.
    pub autodiscovery: AutoDiscovery,
}

/// workspace 내부 의존 edge.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ManifestEdge {
    pub from: String,
    pub to: String,
    pub table: DepTable,
}

/// 검사 대상 manifest 전체에서 모은 package와 내부 의존 edge.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceGraph {
    /// 검사 대상 package 이름(정렬).
    pub packages: Vec<String>,
    /// 내부(`stellar-*`) 의존 edge(정렬·중복 제거).
    pub edges: Vec<ManifestEdge>,
}

/// 해석 중 문장.
enum Statement {
    Header { array: bool, path: Vec<String> },
    KeyValue { key: Vec<String>, value: String },
}

/// 문자 단위 lexer 상태.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LexState {
    Normal,
    Basic,
    Literal,
    MultiBasic,
    MultiLiteral,
    Comment,
}

/// manifest 문자열을 해석합니다.
pub fn parse_manifest(text: &str) -> Result<ParsedManifest, ManifestError> {
    if text.len() > MAX_MANIFEST_BYTES {
        return Err(ManifestError::new(
            "manifest-too-large",
            format!("manifest가 {MAX_MANIFEST_BYTES} bytes를 넘습니다"),
        ));
    }
    let mut parsed = ParsedManifest::default();
    let mut deps: BTreeMap<(DepTable, String), DeclaredDep> = BTreeMap::new();
    let mut header: Vec<String> = Vec::new();
    let mut in_array_table = false;
    // 지금 머리글이 target 표(`[lib]`, `[[bin]]` 등)이면 그 표의 `parsed.targets` index.
    let mut target: Option<usize> = None;

    for (line, statement) in statements(text)? {
        match statement {
            Statement::Header { array, path } => {
                target = header_target(&mut parsed, array, &path, line)?;
                in_array_table = array;
                header = path;
                parsed.workspace_root |= header.first().is_some_and(|s| s == "workspace");
                if !in_array_table {
                    if let Some((table, key, _rest)) = dep_location(&header) {
                        dep_entry(&mut deps, table, key);
                    }
                }
            }
            Statement::KeyValue { key, value } => {
                if let Some(index) = target {
                    check_single_value(&value, line)?;
                    apply_target_key(&mut parsed.targets[index], &key, &value, line)?;
                    continue;
                }
                if in_array_table {
                    continue;
                }
                let mut full = header.clone();
                full.extend(key);
                apply_statement(&mut parsed, &mut deps, full, value, line)?;
            }
        }
    }
    parsed.deps = deps.into_values().collect();
    Ok(parsed)
}

/// 표 머리글이 target 표면 새 [`TargetDecl`]을 만들고 그 index를 돌려줍니다.
///
/// `[lib]`·`[[bin]]`·`[[test]]`·`[[bench]]`·`[[example]]`만 target 표입니다. Cargo가 받지 않는 형태(`[bin]`,
/// `[[lib]]`, `[bin.x]`, `[lib.x]`)와 `[features]`를 표 배열이나 하위 표로 쓴 형태(`[[features]]`,
/// `[features.default]`)는 거부합니다(fail closed).
fn header_target(
    parsed: &mut ParsedManifest,
    array: bool,
    path: &[String],
    line: usize,
) -> Result<Option<usize>, ManifestError> {
    let Some(first) = path.first().map(String::as_str) else {
        return Ok(None);
    };
    let array_kind = TargetKind::array_from_segment(first);
    match (array, array_kind, path.len()) {
        (true, Some(kind), 1) => {
            parsed.targets.push(TargetDecl::new(kind));
            return Ok(Some(parsed.targets.len() - 1));
        }
        (false, None, 1) if first == "lib" => {
            if parsed.targets.iter().any(|t| t.kind == TargetKind::Lib) {
                return Err(ManifestError::at(
                    "manifest-target",
                    line,
                    "[lib] 표가 두 번 정의되었습니다",
                ));
            }
            parsed.targets.push(TargetDecl::new(TargetKind::Lib));
            return Ok(Some(parsed.targets.len() - 1));
        }
        _ => {}
    }
    if array_kind.is_some() || first == "lib" {
        return Err(ManifestError::at(
            "manifest-target",
            line,
            format!(
                "`{}` 머리글은 Cargo target 표 형식이 아닙니다",
                path.join(".")
            ),
        ));
    }
    if first == "features" && (array || path.len() > 1) {
        return Err(ManifestError::at(
            "manifest-features",
            line,
            format!(
                "`{}` 머리글: [features]는 표 하나여야 합니다",
                path.join(".")
            ),
        ));
    }
    Ok(None)
}

/// target 표의 key 하나를 적용합니다. `name`·`path`(문자열), `required-features`(문자열 배열),
/// `test`·`harness`(불리언)만 읽고 그 밖의 key는 무시합니다. 이 key의 값이 다른 형식이거나, 같은 key를 두 번
/// 쓰거나, dotted key로 하위 표를 만들면 거부합니다.
fn apply_target_key(
    target: &mut TargetDecl,
    key: &[String],
    value: &str,
    line: usize,
) -> Result<(), ManifestError> {
    let label = target.kind.table_name();
    let invalid = |what: &str| {
        ManifestError::at(
            "manifest-target",
            line,
            format!("{label} target `{}`: {what}", key.join(".")),
        )
    };
    let [field] = key else {
        return match key.first().map(String::as_str) {
            Some("name" | "path" | "required-features" | "test" | "harness") => {
                Err(invalid("값은 표가 아니어야 합니다"))
            }
            _ => Ok(()),
        };
    };
    let duplicate = || invalid("key가 두 번 정의되었습니다");
    match field.as_str() {
        "name" | "path" => {
            let text = string_value(value, line)?.ok_or_else(|| invalid("문자열이어야 합니다"))?;
            let slot = if field == "name" {
                &mut target.name
            } else {
                &mut target.path
            };
            if slot.replace(text).is_some() {
                return Err(duplicate());
            }
        }
        "required-features" => {
            let items =
                string_array(value, line)?.ok_or_else(|| invalid("문자열 배열이어야 합니다"))?;
            if target.required_features.replace(items).is_some() {
                return Err(duplicate());
            }
        }
        "test" | "harness" => {
            let flag = boolean_value(value).ok_or_else(|| invalid("불리언이어야 합니다"))?;
            let slot = if field == "test" {
                &mut target.test
            } else {
                &mut target.harness
            };
            if slot.replace(flag).is_some() {
                return Err(duplicate());
            }
        }
        _ => {}
    }
    Ok(())
}

/// `true`·`false` 값.
fn boolean_value(value: &str) -> Option<bool> {
    match value.trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// 표 밖에서 쓴 target 값을 적용합니다: `bin = [{ .. }, ..]`(inline 표 배열)과 `lib.<key>`(dotted key·inline
/// `lib = { .. }`). 표 배열 종류를 표나 dotted key로 쓰면(`bin = { .. }`, `bin.name = ..`) 거부합니다. 다른
/// 경로면 `false`를 돌려줍니다.
fn apply_root_target(
    parsed: &mut ParsedManifest,
    full: &[String],
    value: &str,
    line: usize,
) -> Result<bool, ManifestError> {
    let Some(first) = full.first().map(String::as_str) else {
        return Ok(false);
    };
    if first == "lib" {
        let index = match parsed
            .targets
            .iter()
            .position(|t| t.kind == TargetKind::Lib)
        {
            Some(index) => index,
            None => {
                parsed.targets.push(TargetDecl::new(TargetKind::Lib));
                parsed.targets.len() - 1
            }
        };
        apply_target_key(&mut parsed.targets[index], &full[1..], value, line)?;
        return Ok(true);
    }
    let Some(kind) = TargetKind::array_from_segment(first) else {
        return Ok(false);
    };
    let not_array = || {
        ManifestError::at(
            "manifest-target",
            line,
            format!("`{first}`는 inline 표의 배열이어야 합니다"),
        )
    };
    if full.len() != 1 {
        return Err(not_array());
    }
    let inner = value
        .trim()
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .ok_or_else(not_array)?;
    let pieces = split_top_level(inner, ',');
    let last = pieces.len() - 1;
    for (index, piece) in pieces.iter().enumerate() {
        if piece.trim().is_empty() && index == last {
            continue;
        }
        let entries = inline_table_entries(piece, line)?.ok_or_else(not_array)?;
        let mut target = TargetDecl::new(kind);
        for (key, raw) in entries {
            apply_target_key(&mut target, &key, &raw, line)?;
        }
        parsed.targets.push(target);
    }
    Ok(true)
}

/// `[features]`·`[package]`·`[workspace.package]`에서 target 발견과 release 검사에 쓰는 값을 적용합니다:
/// `features.default`, `package.edition`, `package.autolib`·`autobins`·`autotests`, `workspace.package.edition`.
/// 처리한 경로면 `true`입니다. 값 형식이 다르거나 같은 key를 두 번 쓰면 거부합니다.
fn apply_package_setting(
    parsed: &mut ParsedManifest,
    full: &[String],
    value: &str,
    line: usize,
) -> Result<bool, ManifestError> {
    let path: Vec<&str> = full.iter().map(String::as_str).collect();
    let invalid = |code: &'static str, what: &str| {
        ManifestError::at(code, line, format!("`{}`: {what}", full.join(".")))
    };
    match path.as_slice() {
        ["features", "default"] => {
            let items = string_array(value, line)?
                .ok_or_else(|| invalid("manifest-features", "문자열 배열이어야 합니다"))?;
            if parsed.default_features.replace(items).is_some() {
                return Err(invalid("manifest-features", "key가 두 번 정의되었습니다"));
            }
        }
        ["features", "default", ..] => {
            return Err(invalid(
                "manifest-features",
                "default feature는 배열이어야 합니다",
            ))
        }
        ["package", "edition"] => {
            let decl = match string_value(value, line)? {
                Some(edition) => EditionDecl::Value(edition),
                None if inline_table_value(value, "workspace", line)?
                    .is_some_and(|raw| raw.trim() == "true") =>
                {
                    EditionDecl::Workspace
                }
                None => {
                    return Err(invalid(
                        "manifest-edition",
                        "문자열이나 { workspace = true }여야 합니다",
                    ))
                }
            };
            if parsed.edition.replace(decl).is_some() {
                return Err(invalid("manifest-edition", "key가 두 번 정의되었습니다"));
            }
        }
        ["package", "edition", "workspace"] => {
            if boolean_value(value) != Some(true) {
                return Err(invalid("manifest-edition", "true여야 합니다"));
            }
            if parsed.edition.replace(EditionDecl::Workspace).is_some() {
                return Err(invalid("manifest-edition", "key가 두 번 정의되었습니다"));
            }
        }
        ["workspace", "package", "edition"] => {
            let edition = string_value(value, line)?
                .ok_or_else(|| invalid("manifest-edition", "문자열이어야 합니다"))?;
            if parsed.workspace_edition.replace(edition).is_some() {
                return Err(invalid("manifest-edition", "key가 두 번 정의되었습니다"));
            }
        }
        ["package", flag @ ("autolib" | "autobins" | "autotests")] => {
            let enabled = boolean_value(value)
                .ok_or_else(|| invalid("manifest-target", "불리언이어야 합니다"))?;
            let slot = match *flag {
                "autolib" => &mut parsed.autodiscovery.lib,
                "autobins" => &mut parsed.autodiscovery.bins,
                _ => &mut parsed.autodiscovery.tests,
            };
            if slot.replace(enabled).is_some() {
                return Err(invalid("manifest-target", "key가 두 번 정의되었습니다"));
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// key-value 문장 하나를 적용합니다.
///
/// 경로가 의존 표 자체나 그 상위 표([`is_table_container`])이면 값은 inline table이어야 하며,
/// 항목마다 경로를 이어 붙여 같은 규칙으로 다시 적용합니다. 재귀 대신 명시적 작업 목록을 씁니다.
fn apply_statement(
    parsed: &mut ParsedManifest,
    deps: &mut BTreeMap<(DepTable, String), DeclaredDep>,
    full: Vec<String>,
    value: String,
    line: usize,
) -> Result<(), ManifestError> {
    check_single_value(&value, line)?;
    parsed.workspace_root |= full.first().is_some_and(|s| s == "workspace");
    let mut pending = vec![(full, value)];
    while let Some((full, value)) = pending.pop() {
        if !is_table_container(&full) {
            apply_key_value(parsed, deps, &full, &value, line)?;
            continue;
        }
        let entries = inline_table_entries(&value, line)?.ok_or_else(|| {
            ManifestError::at(
                "manifest-syntax",
                line,
                format!("`{}` 위치의 값은 표여야 합니다", full.join(".")),
            )
        })?;
        // 선언 순서대로 처리하도록 뒤에서부터 넣습니다.
        for (key, entry) in entries.into_iter().rev() {
            let mut next = full.clone();
            next.extend(key);
            pending.push((next, entry));
        }
    }
    Ok(())
}

/// 의존 표 자체(`dependencies`, `target.<spec>.dependencies` 등)이거나 의존 표를 담는 상위 표
/// (`target`, `target.<spec>`, `workspace`, `workspace.dependencies`, `package`), 또는 이 해석기가 읽는 값을 담는
/// 표(`features`, `lib`, `workspace.package`)의 경로인지 여부.
///
/// 이 경로에 값으로 온 inline table은 하위 표와 같으므로 펼쳐 읽어야 합니다. 건너뛰면
/// `dev-dependencies = { stellar-ffi = { .. } }`나 `features = { default = [..] }` 같은 유효한 manifest의 값을
/// 놓칩니다.
fn is_table_container(path: &[String]) -> bool {
    match path {
        [single] => {
            DepKind::from_segment(single).is_some()
                || matches!(
                    single.as_str(),
                    "target" | "workspace" | "package" | "features" | "lib"
                )
        }
        [first, second] => {
            first == "target"
                || (first == "workspace" && matches!(second.as_str(), "dependencies" | "package"))
        }
        [target, _spec, kind] => target == "target" && DepKind::from_segment(kind).is_some(),
        _ => false,
    }
}

/// 의존 위치(표, key, 나머지 key 경로)를 찾습니다.
fn dep_location(path: &[String]) -> Option<(DepTable, &str, &[String])> {
    match path {
        [table, key, rest @ ..] => DepKind::from_segment(table)
            .map(|kind| (DepTable { kind, target: None }, key.as_str(), rest)),
        _ => None,
    }
    .or_else(|| match path {
        [target, spec, table, key, rest @ ..] if target == "target" => DepKind::from_segment(table)
            .map(|kind| {
                (
                    DepTable {
                        kind,
                        target: Some(spec.clone()),
                    },
                    key.as_str(),
                    rest,
                )
            }),
        _ => None,
    })
}

fn dep_entry<'a>(
    deps: &'a mut BTreeMap<(DepTable, String), DeclaredDep>,
    table: DepTable,
    key: &str,
) -> &'a mut DeclaredDep {
    deps.entry((table.clone(), key.to_string()))
        .or_insert_with(|| DeclaredDep {
            key: key.to_string(),
            package: None,
            inherits_workspace: false,
            path: None,
            table,
        })
}

fn apply_key_value(
    parsed: &mut ParsedManifest,
    deps: &mut BTreeMap<(DepTable, String), DeclaredDep>,
    full: &[String],
    value: &str,
    line: usize,
) -> Result<(), ManifestError> {
    if apply_package_setting(parsed, full, value, line)?
        || apply_root_target(parsed, full, value, line)?
    {
        return Ok(());
    }
    if full == ["package", "name"] {
        let name = string_value(value, line)?.ok_or_else(|| {
            ManifestError::at("package-name", line, "[package].name은 문자열이어야 합니다")
        })?;
        parsed.package = Some(name);
        return Ok(());
    }
    if full == ["workspace", "members"] {
        let members = string_array(value, line)?.ok_or_else(|| {
            ManifestError::at(
                "workspace-members",
                line,
                "[workspace].members는 문자열 배열이어야 합니다",
            )
        })?;
        parsed.workspace_members = Some(members);
        return Ok(());
    }
    if full == ["workspace", "exclude"] {
        let exclude = string_array(value, line)?.ok_or_else(|| {
            ManifestError::at(
                "workspace-exclude",
                line,
                "[workspace].exclude는 문자열 배열이어야 합니다",
            )
        })?;
        parsed.workspace_exclude = Some(exclude);
        return Ok(());
    }
    if let [workspace, dependencies, key, rest @ ..] = full {
        if workspace == "workspace" && dependencies == "dependencies" {
            if let Some(package) = package_override(rest, value, line)? {
                parsed.workspace_renames.insert(key.clone(), package);
            }
            if let Some(path) = path_override(rest, value, line)? {
                parsed.workspace_dep_paths.insert(key.clone(), path);
            }
            return Ok(());
        }
    }
    let Some((table, key, rest)) = dep_location(full) else {
        return Ok(());
    };
    let package = package_override(rest, value, line)?;
    let path = path_override(rest, value, line)?;
    let inherits = inherits_workspace(rest, value, line)?;
    let entry = dep_entry(deps, table, key);
    if package.is_some() {
        entry.package = package;
    }
    if path.is_some() {
        entry.path = path;
    }
    entry.inherits_workspace |= inherits;
    Ok(())
}

/// `package` 지정(`rest == ["package"]` 또는 inline table의 `package` key)을 읽습니다.
fn package_override(
    rest: &[String],
    value: &str,
    line: usize,
) -> Result<Option<String>, ManifestError> {
    dep_string_field(rest, value, "package", "dependency-package", line)
}

/// `path` 지정(`rest == ["path"]` 또는 inline table의 `path` key)을 읽습니다. path 의존은
/// workspace 자동 member 판정에 쓰입니다([`scan_workspace`]).
fn path_override(
    rest: &[String],
    value: &str,
    line: usize,
) -> Result<Option<String>, ManifestError> {
    dep_string_field(rest, value, "path", "dependency-path", line)
}

/// 의존 항목의 문자열 field 하나를 읽습니다. `rest == [field]`(dotted key·하위 표)이면 값 자체를,
/// `rest`가 비어 있으면 inline table 값의 `field` key를 봅니다. 문자열이 아니면 `code` 오류입니다.
fn dep_string_field(
    rest: &[String],
    value: &str,
    field: &str,
    code: &'static str,
    line: usize,
) -> Result<Option<String>, ManifestError> {
    let raw = match rest {
        [] => inline_table_value(value, field, line)?,
        [key] if key == field => Some(value.trim().to_string()),
        _ => None,
    };
    match raw {
        None => Ok(None),
        Some(raw) => string_value(&raw, line)?.map(Some).ok_or_else(|| {
            ManifestError::at(code, line, format!("{field} 값은 문자열이어야 합니다"))
        }),
    }
}

/// `workspace = true` 상속 여부를 읽습니다.
fn inherits_workspace(rest: &[String], value: &str, line: usize) -> Result<bool, ManifestError> {
    let raw = match rest {
        [] => inline_table_value(value, "workspace", line)?,
        [key] if key == "workspace" => Some(value.trim().to_string()),
        _ => None,
    };
    Ok(raw.is_some_and(|raw| raw.trim() == "true"))
}

/// inline table 항목 목록: (dotted key 경로, 값 원문).
type InlineEntries = Vec<(Vec<String>, String)>;

/// inline table(`{ a = 1, b.c = "x" }`)의 항목(dotted key 경로, 값 원문)을 선언 순서대로
/// 읽습니다. 값이 inline table이 아니면 `None`. 각 항목 값도 [`check_single_value`]로 검사합니다.
fn inline_table_entries(value: &str, line: usize) -> Result<Option<InlineEntries>, ManifestError> {
    let value = value.trim();
    let Some(inner) = value
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
    else {
        return Ok(None);
    };
    let mut entries = Vec::new();
    for piece in split_top_level(inner, ',') {
        if piece.trim().is_empty() {
            continue;
        }
        let Some((key, raw)) = split_key_value(&piece) else {
            return Err(ManifestError::at(
                "manifest-syntax",
                line,
                "inline table 항목은 key = value여야 합니다",
            ));
        };
        check_single_value(&raw, line)?;
        entries.push((parse_dotted_key(&key, line)?, raw.trim().to_string()));
    }
    Ok(Some(entries))
}

/// inline table에서 최상위 key 하나의 값 원문을 찾습니다.
fn inline_table_value(
    value: &str,
    wanted: &str,
    line: usize,
) -> Result<Option<String>, ManifestError> {
    Ok(inline_table_entries(value, line)?.and_then(|entries| {
        entries
            .into_iter()
            .find(|(key, _)| key.len() == 1 && key[0] == wanted)
            .map(|(_, raw)| raw)
    }))
}

/// 값 원문이 TOML 값 하나인지 확인합니다. 문자열·배열·inline table은 짝이 맞는 끝 뒤에 다른
/// 내용이 없어야 하고, 그 밖의 값(정수·실수·불리언·날짜)은 그런 값에 쓰이는 문자만 가집니다.
/// `stellar-a = { path = "a" } stellar-b = 1`처럼 한 줄에 두 문장을 쓴 manifest를 거부합니다.
fn check_single_value(value: &str, line: usize) -> Result<(), ManifestError> {
    let value = value.trim();
    let single = match value.as_bytes().first() {
        None => false,
        Some(b'"' | b'\'' | b'[' | b'{') => {
            leading_value_end(value).is_some_and(|end| value[end..].trim().is_empty())
        }
        Some(_) => value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '+' | '_' | '.' | ':' | ' ')),
    };
    if single {
        Ok(())
    } else {
        Err(ManifestError::at(
            "manifest-syntax",
            line,
            "값이 없거나, 값 하나 뒤에 다른 내용이 있습니다",
        ))
    }
}

/// 값 원문 맨 앞의 문자열·배열·inline table이 끝나는 byte 위치. 짝이 맞지 않으면 `None`.
fn leading_value_end(value: &str) -> Option<usize> {
    let bytes = value.as_bytes();
    match bytes.first()? {
        b'"' | b'\'' => string_end(value, 0),
        b'[' | b'{' => {
            // 괄호 종류까지 맞는지 확인하려고 닫는 괄호를 쌓습니다(깊이는 입력 길이 이하).
            let mut closers: Vec<u8> = Vec::new();
            let mut i = 0;
            while i < bytes.len() {
                match bytes[i] {
                    b'"' | b'\'' => {
                        i = string_end(value, i)?;
                        continue;
                    }
                    b'[' => closers.push(b']'),
                    b'{' => closers.push(b'}'),
                    close @ (b']' | b'}') => {
                        if closers.pop() != Some(close) {
                            return None;
                        }
                        if closers.is_empty() {
                            return Some(i + 1);
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            None
        }
        _ => None,
    }
}

/// `text[start..]`가 문자열(basic·literal, 한 줄·여러 줄)로 시작할 때 닫는 따옴표 다음 byte
/// 위치. 닫히지 않았거나 문자열로 시작하지 않으면 `None`.
///
/// 따옴표와 `\`는 ASCII라 UTF-8 연속 byte와 겹치지 않으므로 byte 단위로 훑습니다.
fn string_end(text: &str, start: usize) -> Option<usize> {
    let bytes = &text.as_bytes()[start..];
    let quote = *bytes.first()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let multi = bytes.starts_with(&[quote, quote, quote]);
    let mut i = if multi { 3 } else { 1 };
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && quote == b'"' {
            i += 2;
            continue;
        }
        if b == quote {
            if !multi {
                return Some(start + i + 1);
            }
            if bytes[i..].starts_with(&[quote, quote, quote]) {
                // 여러 줄 문자열은 닫는 따옴표 셋 앞에 내용 따옴표가 두 개까지 붙을 수 있습니다.
                let mut end = i + 3;
                let mut extra = 0;
                while extra < 2 && bytes.get(end) == Some(&quote) {
                    end += 1;
                    extra += 1;
                }
                return Some(start + end);
            }
        }
        i += 1;
    }
    None
}

/// 문장 목록을 만듭니다. 각 문장은 시작 행 번호와 함께 반환합니다.
fn statements(text: &str) -> Result<Vec<(usize, Statement)>, ManifestError> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut state = LexState::Normal;
    let mut depth: usize = 0;
    let mut line = 1usize;
    let mut start_line = 1usize;
    let mut i = 0usize;

    while i < chars.len() {
        let c = chars[i];
        let triple = |q: char| i + 2 < chars.len() && chars[i + 1] == q && chars[i + 2] == q;
        match state {
            LexState::Comment => {
                if c == '\n' {
                    state = LexState::Normal;
                    continue; // 줄바꿈은 Normal 상태에서 처리합니다.
                }
            }
            LexState::Basic => {
                if c == '\n' {
                    return Err(ManifestError::at(
                        "manifest-syntax",
                        line,
                        "닫히지 않은 문자열",
                    ));
                }
                buf.push(c);
                if c == '\\' {
                    if let Some(&next) = chars.get(i + 1) {
                        if next != '\n' {
                            buf.push(next);
                            i += 1;
                        }
                    }
                } else if c == '"' {
                    state = LexState::Normal;
                }
            }
            LexState::Literal => {
                if c == '\n' {
                    return Err(ManifestError::at(
                        "manifest-syntax",
                        line,
                        "닫히지 않은 문자열",
                    ));
                }
                buf.push(c);
                if c == '\'' {
                    state = LexState::Normal;
                }
            }
            LexState::MultiBasic => {
                if c == '\\' {
                    buf.push(c);
                    if let Some(&next) = chars.get(i + 1) {
                        if next == '\n' {
                            line += 1;
                        }
                        buf.push(next);
                        i += 1;
                    }
                } else if c == '"' && triple('"') {
                    let run = closing_run(&chars, i, '"');
                    buf.extend(std::iter::repeat_n('"', run));
                    i += run - 1;
                    state = LexState::Normal;
                } else {
                    if c == '\n' {
                        line += 1;
                    }
                    buf.push(c);
                }
            }
            LexState::MultiLiteral => {
                if c == '\'' && triple('\'') {
                    let run = closing_run(&chars, i, '\'');
                    buf.extend(std::iter::repeat_n('\'', run));
                    i += run - 1;
                    state = LexState::Normal;
                } else {
                    if c == '\n' {
                        line += 1;
                    }
                    buf.push(c);
                }
            }
            LexState::Normal => match c {
                '#' => state = LexState::Comment,
                '\n' => {
                    if depth == 0 {
                        push_statement(&mut out, &mut buf, start_line)?;
                        start_line = line + 1;
                    } else {
                        buf.push(' ');
                    }
                    line += 1;
                }
                '"' => {
                    if triple('"') {
                        buf.push_str("\"\"\"");
                        i += 2;
                        state = LexState::MultiBasic;
                    } else {
                        buf.push(c);
                        state = LexState::Basic;
                    }
                }
                '\'' => {
                    if triple('\'') {
                        buf.push_str("'''");
                        i += 2;
                        state = LexState::MultiLiteral;
                    } else {
                        buf.push(c);
                        state = LexState::Literal;
                    }
                }
                '[' | '{' => {
                    depth += 1;
                    buf.push(c);
                }
                ']' | '}' => {
                    depth = depth.checked_sub(1).ok_or_else(|| {
                        ManifestError::at("manifest-syntax", line, "짝이 없는 닫는 괄호")
                    })?;
                    buf.push(c);
                }
                _ => buf.push(c),
            },
        }
        i += 1;
    }
    match state {
        LexState::Normal | LexState::Comment => {}
        _ => {
            return Err(ManifestError::at(
                "manifest-syntax",
                line,
                "닫히지 않은 문자열",
            ))
        }
    }
    if depth != 0 {
        return Err(ManifestError::at(
            "manifest-syntax",
            line,
            "닫히지 않은 괄호",
        ));
    }
    push_statement(&mut out, &mut buf, start_line)?;
    Ok(out)
}

/// 여러 줄 문자열을 닫는 따옴표 묶음의 길이(3~5). TOML은 닫는 따옴표 셋 바로 앞에 내용 따옴표를
/// 두 개까지 허용하므로(`"""a"""""`는 `a""`), 이어진 따옴표를 다섯 개까지 한 번에 닫습니다.
fn closing_run(chars: &[char], start: usize, quote: char) -> usize {
    let mut run = 3;
    while run < 5 && chars.get(start + run) == Some(&quote) {
        run += 1;
    }
    run
}

fn push_statement(
    out: &mut Vec<(usize, Statement)>,
    buf: &mut String,
    line: usize,
) -> Result<(), ManifestError> {
    let text = std::mem::take(buf);
    let text = text.trim();
    if text.is_empty() {
        return Ok(());
    }
    if let Some(rest) = text.strip_prefix('[') {
        let (array, inner) = match rest.strip_prefix('[') {
            Some(inner) => (true, inner.strip_suffix("]]")),
            None => (false, rest.strip_suffix(']')),
        };
        let inner = inner.ok_or_else(|| {
            ManifestError::at(
                "manifest-syntax",
                line,
                "표 머리글 뒤에 다른 내용이 있습니다",
            )
        })?;
        let path = parse_dotted_key(inner, line)?;
        out.push((line, Statement::Header { array, path }));
        return Ok(());
    }
    let (key, value) = split_key_value(text)
        .ok_or_else(|| ManifestError::at("manifest-syntax", line, "key = value 형식이 아닙니다"))?;
    let key = parse_dotted_key(&key, line)?;
    out.push((line, Statement::KeyValue { key, value }));
    Ok(())
}

/// 따옴표 밖의 첫 `=`에서 key와 value를 나눕니다. key의 따옴표가 닫히지 않으면 `None`.
fn split_key_value(text: &str) -> Option<(String, String)> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => i = string_end(text, i)?,
            b'=' => return Some((text[..i].to_string(), text[i + 1..].to_string())),
            _ => i += 1,
        }
    }
    None
}

/// 따옴표와 괄호 밖의 ASCII 구분자 `sep`으로 나눕니다(inline table 항목·dotted key 분리용).
fn split_top_level(text: &str, sep: char) -> Vec<String> {
    debug_assert!(sep.is_ascii());
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0;
    let mut depth: usize = 0;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => {
                // 닫히지 않은 따옴표는 나머지 전체를 한 조각으로 둡니다(이후 해석에서 거부).
                i = string_end(text, i).unwrap_or(bytes.len());
                continue;
            }
            b'[' | b'{' => depth += 1,
            b']' | b'}' => depth = depth.saturating_sub(1),
            b if b == sep as u8 && depth == 0 => {
                parts.push(text[start..i].to_string());
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    parts.push(text[start..].to_string());
    parts
}

/// dotted key(`a."b.c".'d'`)를 segment 목록으로 해석합니다.
fn parse_dotted_key(text: &str, line: usize) -> Result<Vec<String>, ManifestError> {
    let mut segments = Vec::new();
    for raw in split_top_level(text, '.') {
        let raw = raw.trim();
        let segment = if raw.starts_with('"') || raw.starts_with('\'') {
            // 따옴표 key는 한 줄 문자열 하나여야 하며, escape는 값 문자열과 같은 규칙으로 풉니다.
            string_value(raw, line)?
                .ok_or_else(|| ManifestError::at("manifest-syntax", line, "잘못된 따옴표 key"))?
        } else {
            let bare = !raw.is_empty()
                && raw
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
            if !bare {
                return Err(ManifestError::at(
                    "manifest-syntax",
                    line,
                    format!("잘못된 key: `{raw}`"),
                ));
            }
            raw.to_string()
        };
        segments.push(segment);
    }
    Ok(segments)
}

/// 한 줄 문자열 값(`"..."`, `'...'`)을 읽습니다. 문자열이 아닌 값(여러 줄 문자열 포함)은
/// `Ok(None)`, 문자열 본문이 잘못되었으면(escape 오류, 닫는 따옴표 앞의 따옴표) 오류입니다.
fn string_value(value: &str, line: usize) -> Result<Option<String>, ManifestError> {
    let value = value.trim();
    if value.starts_with("\"\"\"") || value.starts_with("'''") {
        return Ok(None);
    }
    if let Some(inner) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        return unescape_basic(inner, line).map(Some);
    }
    match value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')) {
        Some(inner) if inner.contains('\'') => Err(ManifestError::at(
            "manifest-syntax",
            line,
            "literal string 안에 작은따옴표가 있습니다",
        )),
        Some(inner) => Ok(Some(inner.to_string())),
        None => Ok(None),
    }
}

/// 한 줄 문자열만 담은 배열(`["a", 'b',]`)을 읽습니다. 배열이 아니거나, 문자열이 아닌 항목이나
/// 빈 항목(마지막 쉼표 뒤 제외)이 있으면 `Ok(None)`.
fn string_array(value: &str, line: usize) -> Result<Option<Vec<String>>, ManifestError> {
    let value = value.trim();
    let Some(inner) = value
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    else {
        return Ok(None);
    };
    let pieces = split_top_level(inner, ',');
    let last = pieces.len() - 1;
    let mut items = Vec::with_capacity(pieces.len());
    for (index, piece) in pieces.iter().enumerate() {
        let piece = piece.trim();
        if piece.is_empty() {
            if index == last {
                continue;
            }
            return Ok(None);
        }
        match string_value(piece, line)? {
            Some(item) => items.push(item),
            None => return Ok(None),
        }
    }
    Ok(Some(items))
}

/// basic string 본문의 escape를 Cargo의 TOML 해석기와 같게 풉니다. TOML 1.0의
/// `\b \t \n \f \r \" \\ \uXXXX \UXXXXXXXX`와, Cargo 1.96이 받는 TOML 1.1의 `\e`(U+001B)·
/// `\xHH`(U+00HH)입니다.
///
/// Cargo는 `"stellar-ffi"`와 `"\x73tellar-ffi"`를 `stellar-ffi`로 읽으므로 같은 이름으로 풀어야
/// 내부 의존 판정에서 빠지지 않습니다. 그 밖의 escape, 끝나지 않은 escape, escape하지 않은 `"`,
/// 유니코드 scalar가 아닌 코드는 거부합니다(fail closed).
fn unescape_basic(inner: &str, line: usize) -> Result<String, ManifestError> {
    let invalid = || {
        ManifestError::at(
            "manifest-syntax",
            line,
            "basic string의 escape나 따옴표가 잘못되었습니다",
        )
    };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Err(invalid()),
            '\\' => {
                let decoded = match chars.next().ok_or_else(invalid)? {
                    'b' => '\u{8}',
                    't' => '\t',
                    'n' => '\n',
                    'f' => '\u{c}',
                    'r' => '\r',
                    'e' => '\u{1b}',
                    '"' => '"',
                    '\\' => '\\',
                    'x' => hex_scalar(&mut chars, 2).ok_or_else(invalid)?,
                    'u' => hex_scalar(&mut chars, 4).ok_or_else(invalid)?,
                    'U' => hex_scalar(&mut chars, 8).ok_or_else(invalid)?,
                    _ => return Err(invalid()),
                };
                out.push(decoded);
            }
            _ => out.push(c),
        }
    }
    Ok(out)
}

/// 16진 숫자 `digits`개를 읽어 유니코드 scalar 값으로 바꿉니다. 숫자가 모자라거나 16진이 아니거나
/// scalar가 아니면(surrogate, `U+10FFFF` 초과) `None`.
fn hex_scalar(chars: &mut std::str::Chars<'_>, digits: usize) -> Option<char> {
    let mut code: u32 = 0;
    for _ in 0..digits {
        // 8자리여도 `0xFFFF_FFFF` 이하라 u32에서 넘치지 않습니다.
        code = code * 16 + chars.next()?.to_digit(16)?;
    }
    char::from_u32(code)
}

/// 크기 상한을 지켜 manifest를 읽습니다.
pub(super) fn read_bounded(path: &Path) -> Result<String, ManifestError> {
    let display = path.display();
    let file = File::open(path).map_err(|e| ManifestError::new("io", format!("{display}: {e}")))?;
    let mut text = String::new();
    file.take(MAX_MANIFEST_BYTES as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|e| ManifestError::new("io", format!("{display}: {e}")))?;
    if text.len() > MAX_MANIFEST_BYTES {
        return Err(ManifestError::new(
            "manifest-too-large",
            format!("{display}: {MAX_MANIFEST_BYTES} bytes를 넘습니다"),
        ));
    }
    Ok(text)
}

/// crate graph 검사에서 빼는 workspace member: 개발 도구, benchmark fixture crate(ADR-0019 결정 3), crate 사이
/// 종단 시나리오 테스트 crate(`tests/integration`, dev 의존만 있고 제품 crate가 의존하지 않음). 셋 다 제품 crate가
/// 아닌 개발용 crate입니다.
pub const EXCLUDED_MEMBERS: &[&str] = &["tools/xtask", "benchmarks/fixtures", "tests/integration"];

/// workspace 탐색을 시작할 manifest 경로(경로 순 정렬·중복 제거).
///
/// - `crates/*/Cargo.toml`(필수 디렉터리)과 `tools/stellar-*/Cargo.toml`
/// - 루트 `[workspace].members`의 모든 member. 디렉터리 패턴 밖(`tools/agent-host`, `apps/*` 등)에
///   추가한 product crate도 검사하기 위해서입니다. glob은 마지막 segment 전체가 `*`인 형태만
///   펼치고, 그 밖의 glob은 거부합니다(fail closed). glob으로 펼친 디렉터리는 Cargo처럼
///   `[workspace].exclude`를 적용합니다([`cargo_excluded`]).
///
/// [`EXCLUDED_MEMBERS`]도 결과에 남깁니다. 그 path 의존이 자동 member가 될 수 있어서이며, graph
/// 검사에서 빼는 일은 [`scan_workspace`]가 합니다.
pub fn member_manifests(
    repo_root: &Path,
    workspace_members: &[String],
    workspace_exclude: &[String],
) -> Result<Vec<PathBuf>, ManifestError> {
    let mut manifests = Vec::new();
    let crates = repo_root.join("crates");
    if !crates.is_dir() {
        return Err(ManifestError::new(
            "missing-crates-dir",
            "crates 디렉터리 없음",
        ));
    }
    collect_manifests(&crates, |_| true, &mut manifests)?;
    let tools = repo_root.join("tools");
    if tools.is_dir() {
        collect_manifests(
            &tools,
            |name| name.starts_with(INTERNAL_PREFIX),
            &mut manifests,
        )?;
    }
    for raw in workspace_members {
        let member = normalize_member(raw)?;
        if let Some(parent) = member.strip_suffix("/*") {
            let dir = repo_root.join(parent);
            // 일치하는 디렉터리가 없는 glob은 member가 없는 것과 같습니다(검사할 crate 없음).
            if dir.is_dir() {
                collect_manifests(
                    &dir,
                    |name| {
                        let manifest = dir.join(name).join("Cargo.toml");
                        !cargo_excluded(repo_root, &manifest, workspace_members, workspace_exclude)
                    },
                    &mut manifests,
                )?;
            }
        } else {
            let manifest = repo_root.join(&member).join("Cargo.toml");
            if !manifest.is_file() {
                return Err(ManifestError::new(
                    "missing-member-manifest",
                    format!("workspace member `{raw}`에 Cargo.toml이 없습니다"),
                ));
            }
            manifests.push(manifest);
        }
    }
    manifests.sort();
    manifests.dedup();
    Ok(manifests)
}

/// `[workspace].members` 항목을 `/`로 구분한 상대 경로로 정규화합니다(앞의 `./`와 끝의 `/` 제거).
///
/// 절대 경로, 빈 segment, `.`·`..`, 마지막 segment 전체가 `*`가 아닌 glob은 거부합니다.
fn normalize_member(raw: &str) -> Result<String, ManifestError> {
    let invalid = |why: &str| ManifestError::new("workspace-member", format!("`{raw}`: {why}"));
    let mut member = raw;
    while let Some(rest) = member.strip_prefix("./") {
        member = rest;
    }
    let member = member.trim_end_matches('/');
    if member.is_empty() || member.starts_with('/') || member.contains('\\') {
        return Err(invalid("workspace 루트 기준 상대 경로여야 합니다"));
    }
    let segments: Vec<&str> = member.split('/').collect();
    for (index, segment) in segments.iter().enumerate() {
        if segment.is_empty() || *segment == "." || *segment == ".." {
            return Err(invalid("빈 segment나 `.`·`..`는 쓸 수 없습니다"));
        }
        let glob = segment.contains(['*', '?', '[', ']', '{', '}']);
        if glob && !(*segment == "*" && index + 1 == segments.len() && index > 0) {
            return Err(invalid(
                "glob은 마지막 segment 전체가 `*`인 형태(`dir/*`)만 지원합니다",
            ));
        }
    }
    Ok(member.to_string())
}

fn collect_manifests(
    dir: &Path,
    accept: impl Fn(&str) -> bool,
    out: &mut Vec<PathBuf>,
) -> Result<(), ManifestError> {
    let entries = std::fs::read_dir(dir)
        .map_err(|e| ManifestError::new("io", format!("{}: {e}", dir.display())))?;
    for entry in entries {
        let entry =
            entry.map_err(|e| ManifestError::new("io", format!("{}: {e}", dir.display())))?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let manifest = entry.path().join("Cargo.toml");
        if accept(name) && manifest.is_file() {
            out.push(manifest);
        }
    }
    Ok(())
}

/// 저장소의 검사 대상 manifest 전체를 읽어 내부 의존 graph를 만듭니다.
///
/// 검사 대상은 Cargo workspace member 전체에서 [`EXCLUDED_MEMBERS`]를 뺀 것에 디렉터리 패턴
/// (`crates/*`, `tools/stellar-*`)을 더한 것입니다. member는 Cargo 규칙대로 모읍니다.
///
/// - [`member_manifests`]의 시작 manifest와, 루트 manifest가 package면 루트 자신
/// - 자동 member: 위 manifest의 모든 의존 표(dev·build·target 한정·optional 포함)에 있는 path
///   의존과 `workspace = true`로 상속한 `[workspace.dependencies]` path 의존 중, workspace 루트
///   안에 있고 [`cargo_excluded`]가 아닌 manifest입니다. 자동 member의 path 의존도 같은 규칙으로
///   따라갑니다. `[patch]`·`[replace]`의 path와 쓰이지 않는 `[workspace.dependencies]` path는
///   member가 아닙니다.
///
/// 이름이 `stellar-`로 시작하지 않는 자동 member도 검사하므로, 그런 crate를 거쳐 금지 edge를
/// 숨길 수 없습니다(정책에 없는 crate로 거부). 루트 안 path 의존의 manifest가 없으면 Cargo처럼
/// `missing-path-dependency`로 거부합니다. `[workspace.dependencies]` 이름 변경은
/// `workspace = true` 의존에 반영합니다.
pub fn scan_workspace(repo_root: &Path) -> Result<WorkspaceGraph, ManifestError> {
    let repo_root = absolute_root(repo_root)?;
    let root_manifest = repo_root.join("Cargo.toml");
    let root = if root_manifest.is_file() {
        parse_manifest(&read_bounded(&root_manifest)?).map_err(|e| with_path(e, &root_manifest))?
    } else {
        ParsedManifest::default()
    };
    let members = root.workspace_members.clone().unwrap_or_default();
    let exclude = root.workspace_exclude.clone().unwrap_or_default();
    let mut queue: VecDeque<PathBuf> = member_manifests(&repo_root, &members, &exclude)?.into();
    if root.package.is_some() {
        queue.push_back(root_manifest.clone());
    }
    // 방문 집합을 쓰는 반복 BFS입니다. manifest 수는 저장소 안 파일 수를 넘지 않습니다.
    let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
    let mut loaded: BTreeMap<PathBuf, ParsedManifest> = BTreeMap::new();
    while let Some(path) = queue.pop_front() {
        if !seen.insert(path.clone()) {
            continue;
        }
        let parsed = if path == root_manifest {
            root.clone()
        } else {
            parse_manifest(&read_bounded(&path)?).map_err(|e| with_path(e, &path))?
        };
        let dir = path.parent().unwrap_or(&repo_root);
        for dep in &parsed.deps {
            let Some(target_dir) = dependency_dir(dep, dir, &repo_root, &root.workspace_dep_paths)
            else {
                continue;
            };
            let target = target_dir.join("Cargo.toml");
            if seen.contains(&target)
                || !target_dir.starts_with(&repo_root)
                || cargo_excluded(&repo_root, &target, &members, &exclude)
            {
                continue;
            }
            if !target.is_file() {
                return Err(ManifestError::new(
                    "missing-path-dependency",
                    format!(
                        "{}: path 의존 `{}`의 Cargo.toml이 없습니다: {}",
                        path.display(),
                        dep.key,
                        target.display()
                    ),
                ));
            }
            queue.push_back(target);
        }
        loaded.insert(path, parsed);
    }
    let mut checked = Vec::new();
    let mut skipped_names = BTreeSet::new();
    for (path, parsed) in loaded {
        if policy_excluded(&repo_root, &path) {
            skipped_names.extend(parsed.package);
        } else {
            checked.push((path, parsed));
        }
    }
    build_graph_with(&checked, &root.workspace_renames, &skipped_names)
}

/// 상대 경로면 현재 디렉터리에 이어 붙이고, `.`·`..`를 글자 그대로 정리한 절대 경로입니다.
fn absolute_root(repo_root: &Path) -> Result<PathBuf, ManifestError> {
    if repo_root.is_absolute() {
        return Ok(normalize_path(repo_root));
    }
    let cwd = std::env::current_dir()
        .map_err(|e| ManifestError::new("io", format!("현재 디렉터리: {e}")))?;
    Ok(normalize_path(&cwd.join(repo_root)))
}

/// Cargo `paths::normalize_path`와 같은 글자 단위 정리입니다(`.` 제거, `..`는 앞 segment 제거).
/// symlink는 풀지 않습니다.
fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// path 의존이 가리키는 디렉터리(정리된 절대 경로). path 의존이 아니면 `None`.
///
/// 의존 자신의 `path`는 그 manifest 디렉터리 기준이고, `workspace = true`로 상속한 path는
/// workspace 루트 기준입니다.
fn dependency_dir(
    dep: &DeclaredDep,
    manifest_dir: &Path,
    repo_root: &Path,
    workspace_dep_paths: &BTreeMap<String, String>,
) -> Option<PathBuf> {
    if let Some(path) = &dep.path {
        return Some(normalize_path(&manifest_dir.join(path)));
    }
    if dep.inherits_workspace {
        if let Some(path) = workspace_dep_paths.get(&dep.key) {
            return Some(normalize_path(&repo_root.join(path)));
        }
    }
    None
}

/// Cargo의 `[workspace].exclude` 판정입니다. manifest가 exclude 경로 아래에 있고, members에 글자
/// 그대로 쓴 경로 아래에는 없으면 제외입니다. glob member(`apps/*`)는 글자 그대로 비교하므로
/// 펼친 디렉터리의 제외를 막지 않습니다.
fn cargo_excluded(
    repo_root: &Path,
    manifest: &Path,
    workspace_members: &[String],
    workspace_exclude: &[String],
) -> bool {
    let under = |entries: &[String]| {
        entries
            .iter()
            .any(|entry| manifest.starts_with(normalize_path(&repo_root.join(entry))))
    };
    under(workspace_exclude) && !under(workspace_members)
}

/// crate graph 검사에서 빼는 member([`EXCLUDED_MEMBERS`])의 manifest인지 여부.
fn policy_excluded(repo_root: &Path, manifest: &Path) -> bool {
    manifest
        .parent()
        .and_then(|dir| dir.strip_prefix(repo_root).ok())
        .is_some_and(|dir| {
            EXCLUDED_MEMBERS
                .iter()
                .any(|member| dir == Path::new(member))
        })
}

/// 해석된 manifest 목록으로 graph를 만듭니다(fixture 테스트용 진입점).
pub fn build_graph(
    sources: &[(PathBuf, ParsedManifest)],
    workspace_renames: &BTreeMap<String, String>,
) -> Result<WorkspaceGraph, ManifestError> {
    build_graph_with(sources, workspace_renames, &BTreeSet::new())
}

/// [`build_graph`]에 검사하지 않는 workspace member 이름(`other_members`)을 더해 graph를 만듭니다.
///
/// 의존 이름이 `stellar-`로 시작하거나 workspace member(검사 대상과 `other_members`) 이름이면
/// 내부 edge로 기록합니다.
fn build_graph_with(
    sources: &[(PathBuf, ParsedManifest)],
    workspace_renames: &BTreeMap<String, String>,
    other_members: &BTreeSet<String>,
) -> Result<WorkspaceGraph, ManifestError> {
    let mut packages = BTreeSet::new();
    let mut named = Vec::with_capacity(sources.len());
    for (path, parsed) in sources {
        let Some(package) = &parsed.package else {
            return Err(ManifestError::new(
                "missing-package-name",
                format!("{}: [package].name이 없습니다", path.display()),
            ));
        };
        if !packages.insert(package.clone()) {
            return Err(ManifestError::new(
                "duplicate-package",
                format!("{}: package 이름 중복: {package}", path.display()),
            ));
        }
        named.push((package, parsed));
    }
    let mut edges = BTreeSet::new();
    for (package, parsed) in named {
        for dep in &parsed.deps {
            let to = dep.resolved_name(workspace_renames);
            if to.starts_with(INTERNAL_PREFIX)
                || packages.contains(&to)
                || other_members.contains(&to)
            {
                edges.insert(ManifestEdge {
                    from: package.clone(),
                    to,
                    table: dep.table.clone(),
                });
            }
        }
    }
    Ok(WorkspaceGraph {
        packages: packages.into_iter().collect(),
        edges: edges.into_iter().collect(),
    })
}

pub(super) fn with_path(error: ManifestError, path: &Path) -> ManifestError {
    ManifestError {
        code: error.code,
        message: format!("{}: {}", path.display(), error.message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn internal(text: &str) -> Vec<(String, String)> {
        let parsed = parse_manifest(text).expect("parse");
        parsed
            .deps
            .iter()
            .map(|d| (d.resolved_name(&BTreeMap::new()), d.table.label()))
            .filter(|(name, _)| name.starts_with(INTERNAL_PREFIX))
            .collect()
    }

    fn pair(name: &str, table: &str) -> (String, String) {
        (name.to_string(), table.to_string())
    }

    #[test]
    fn reads_package_name_and_all_dependency_tables() {
        let text = r#"
[package]
name = "stellar-sample"
version = "0.0.0"

[dependencies]
stellar-core-types = { path = "../core-types" }
yaml-rust2 = "=0.11.0"

[build-dependencies]
stellar-scene = { path = "../scene" }

[dev-dependencies]
stellar-document = { path = "../document", features = ["test-support"] }

[dev_dependencies]
stellar-text = { path = "../text" }

[target.'cfg(target_os = "macos")'.dependencies]
stellar-renderer-metal = { path = "../renderer-metal" }

[target.x86_64-pc-windows-msvc.dev-dependencies]
stellar-renderer-d3d12 = { path = "../renderer-d3d12" }
"#;
        let parsed = parse_manifest(text).unwrap();
        assert_eq!(parsed.package.as_deref(), Some("stellar-sample"));
        let mut got = internal(text);
        got.sort();
        let mut want = vec![
            pair("stellar-core-types", "[dependencies]"),
            pair("stellar-scene", "[build-dependencies]"),
            pair("stellar-document", "[dev-dependencies]"),
            pair("stellar-text", "[dev-dependencies]"),
            pair(
                "stellar-renderer-metal",
                "[target.'cfg(target_os = \"macos\")'.dependencies]",
            ),
            pair(
                "stellar-renderer-d3d12",
                "[target.'x86_64-pc-windows-msvc'.dev-dependencies]",
            ),
        ];
        want.sort();
        assert_eq!(got, want);
        // 외부 의존도 선언 목록에는 남습니다(외부 의존 검사용).
        assert!(parsed.deps.iter().any(|d| d.key == "yaml-rust2"));
    }

    #[test]
    fn reads_sub_tables_dotted_keys_and_renames() {
        let text = r#"
[package]
name = "stellar-sample"

[dependencies.stellar-history]
path = "../history"

[dependencies]
alias = { package = "stellar-commands", path = "../commands" }
stellar-layout.path = "../layout"
"stellar-text" = { path = "../text" }
renamed.package = "stellar-scene"
renamed.path = "../scene"

[target.'cfg(unix)'.build-dependencies.helper]
package = "stellar-diagnostics"
path = "../diagnostics"
"#;
        let mut got = internal(text);
        got.sort();
        let mut want = vec![
            pair("stellar-history", "[dependencies]"),
            pair("stellar-commands", "[dependencies]"),
            pair("stellar-layout", "[dependencies]"),
            pair("stellar-text", "[dependencies]"),
            pair("stellar-scene", "[dependencies]"),
            pair(
                "stellar-diagnostics",
                "[target.'cfg(unix)'.build-dependencies]",
            ),
        ];
        want.sort();
        assert_eq!(got, want);
    }

    #[test]
    fn ignores_strings_comments_arrays_and_other_tables() {
        let text = r#"
[package]
name = "stellar-sample" # stellar-ffi = { path = "../ffi" }
description = """
stellar-ffi = { path = "../ffi" }
"""
keywords = [
  "stellar-ffi = 1",
]

[features]
stellar-ffi = []

[[bin]]
name = "stellar-ffi"

[dependencies]
# stellar-runtime = { path = "../runtime" }
stellar-core-types = { path = "../core-types", features = [
  "a",
] }
"#;
        assert_eq!(
            internal(text),
            vec![pair("stellar-core-types", "[dependencies]")]
        );
        assert_eq!(
            parse_manifest(text).unwrap().package.as_deref(),
            Some("stellar-sample")
        );
    }

    #[test]
    fn inline_table_dependency_tables_are_read() {
        // 의존 표 전체나 그 상위 표를 inline table로 쓴 유효한 manifest(Cargo가 그대로 받음).
        // 이전 해석기는 아래 의존을 모두 조용히 건너뛰었습니다.
        let cases: [(&str, Vec<(String, String)>); 7] = [
            (
                "[package]\nname = \"stellar-document\"\n[target.'cfg(unix)']\ndependencies = { stellar-ffi = { path = \"../ffi\" } }\n",
                vec![pair("stellar-ffi", "[target.'cfg(unix)'.dependencies]")],
            ),
            (
                "dev-dependencies = { stellar-ffi = { path = \"../ffi\" } }\n[package]\nname = \"stellar-document\"\n",
                vec![pair("stellar-ffi", "[dev-dependencies]")],
            ),
            (
                "[package]\nname = \"stellar-document\"\n[target]\n'cfg(unix)' = { dependencies = { stellar-ffi = { path = \"../ffi\" } } }\n",
                vec![pair("stellar-ffi", "[target.'cfg(unix)'.dependencies]")],
            ),
            (
                "target = { 'cfg(unix)' = { build-dependencies = { stellar-ffi = { path = \"../ffi\" } } } }\n[package]\nname = \"stellar-document\"\n",
                vec![pair("stellar-ffi", "[target.'cfg(unix)'.build-dependencies]")],
            ),
            (
                "dependencies = { stellar-ffi.path = \"../ffi\", alias = { package = \"stellar-runtime\", path = \"../runtime\" } }\n[package]\nname = \"stellar-document\"\n",
                vec![
                    pair("stellar-ffi", "[dependencies]"),
                    pair("stellar-runtime", "[dependencies]"),
                ],
            ),
            (
                "[target.'cfg(unix)']\ndev_dependencies = { stellar-ffi = \"0.0.0\" }\n",
                vec![pair("stellar-ffi", "[target.'cfg(unix)'.dev-dependencies]")],
            ),
            (
                "[target.'cfg(unix)'.dependencies]\nalias = { package = \"stellar-ffi\", path = \"../ffi\" }\n",
                vec![pair("stellar-ffi", "[target.'cfg(unix)'.dependencies]")],
            ),
        ];
        for (text, want) in cases {
            let mut got = internal(text);
            got.sort();
            let mut want = want;
            want.sort();
            assert_eq!(got, want, "{text:?}");
        }
        // `[package]` 아래의 `dev-dependencies = { .. }`는 `package.dev-dependencies`이므로 Cargo도
        // 의존으로 보지 않습니다(사용하지 않는 key 경고).
        assert!(internal(
            "[package]\nname = \"stellar-a\"\ndev-dependencies = { stellar-ffi = { path = \"f\" } }\n"
        )
        .is_empty());
        // inline `package`·`workspace` 표도 같은 위치로 읽습니다.
        let parsed = parse_manifest("package = { name = \"stellar-a\" }\n").unwrap();
        assert_eq!(parsed.package.as_deref(), Some("stellar-a"));
        let root = parse_manifest(
            "workspace = { dependencies = { core = { package = \"stellar-core-types\", path = \"c\" } } }\n",
        )
        .unwrap();
        assert_eq!(
            root.workspace_renames.get("core").map(String::as_str),
            Some("stellar-core-types")
        );
        let root = parse_manifest(
            "[workspace]\ndependencies = { core = { package = \"stellar-core-types\" } }\n",
        )
        .unwrap();
        assert_eq!(root.workspace_renames.len(), 1);
    }

    #[test]
    fn dependency_table_positions_require_tables() {
        for text in [
            "dependencies = 1\n",
            "dev-dependencies = \"stellar-ffi\"\n",
            "[target]\n'cfg(unix)' = \"x\"\n",
            "[target.'cfg(unix)']\ndependencies = [\"stellar-ffi\"]\n",
            "target = 1\n",
            "workspace = { dependencies = [] }\n",
        ] {
            assert_eq!(
                parse_manifest(text).unwrap_err().code,
                "manifest-syntax",
                "{text:?}"
            );
        }
    }

    #[test]
    fn statements_with_trailing_content_fail_closed() {
        // 값 하나 뒤에 다른 문장이 붙은 잘못된 TOML(Cargo도 거부)을 앞부분만 읽고 넘기지 않습니다.
        for text in [
            "[dependencies]\nstellar-a = { path = \"a\" } stellar-b = 1\n",
            "[dependencies]\nstellar-a = \"1\" stellar-b = \"1\"\n",
            "[dependencies]\nstellar-a = 1 stellar-b = 1\n",
            "[dependencies]\nstellar-a = { path = \"a\" x = 1 }\n",
            "[dependencies]\nstellar-a = { path = \"a\", f = [1] x }\n",
            "[dependencies]\nstellar-a = { path = \"a\" ]\n",
            "[dependencies]\nstellar-a =\n",
            "[dependencies]\nstellar-a = { path = }\n",
            "[package]\ndescription = \"\"\"x\"\"\" stellar-b = 1\n",
        ] {
            assert_eq!(
                parse_manifest(text).unwrap_err().code,
                "manifest-syntax",
                "{text:?}"
            );
        }
        // 한 값으로 끝나는 정상 값은 그대로 받습니다.
        let ok = r#"
[package]
name = "stellar-a"
description = """a "quoted" ""word"""""
readme = '''x''''
keywords = ["""x, "y" """, 'z', { a = [1, { b = "}" }] }]
date = 1979-05-27 07:32:00Z
num = +1_000
ratio = -6.5e-3
flag = true
[dependencies]
stellar-b = { path = "../b", features = ["x"], default-features = false }
"#;
        assert_eq!(internal(ok), vec![pair("stellar-b", "[dependencies]")]);
    }

    #[test]
    fn escaped_names_resolve_like_cargo() {
        // Cargo는 basic string escape를 풀어 읽습니다. 이전 해석기는 `\u0073`를 `u0073`로 읽어
        // 내부 의존을 `stellar-` prefix 판정에서 놓쳤습니다.
        let text = r#"
[package]
name = "\u0073tellar-sample"

[dependencies]
"\u0073tellar-ffi" = { path = "../ffi" }
alias = { package = "stellar\u002Druntime", path = "../runtime" }
other.package = "\U00000073tellar-project"
"tab\tkey" = "1"

[dependencies."stellar\u002ddocument"]
path = "../document"
"#;
        let parsed = parse_manifest(text).unwrap();
        assert_eq!(parsed.package.as_deref(), Some("stellar-sample"));
        let mut got = internal(text);
        got.sort();
        let mut want = vec![
            pair("stellar-ffi", "[dependencies]"),
            pair("stellar-runtime", "[dependencies]"),
            pair("stellar-project", "[dependencies]"),
            pair("stellar-document", "[dependencies]"),
        ];
        want.sort();
        assert_eq!(got, want);
        assert!(parsed.deps.iter().any(|d| d.key == "tab\tkey"));
        // 따옴표 key 안의 escape된 `"`와 `=`도 key의 일부로 읽습니다.
        let quoted = parse_manifest("[dependencies]\n\"a\\\"=b\" = \"1\"\n").unwrap();
        assert_eq!(quoted.deps[0].key, "a\"=b");
        let root = parse_manifest(
            "[workspace.dependencies]\ncore = { package = \"stellar\\u002dcore-types\" }\n",
        )
        .unwrap();
        assert_eq!(
            root.workspace_renames.get("core").map(String::as_str),
            Some("stellar-core-types")
        );
    }

    #[test]
    fn toml_1_1_escapes_resolve_like_cargo() {
        // Cargo 1.96의 TOML 해석기는 TOML 1.1의 `\e`(U+001B)와 `\xHH`(U+00HH)도 받습니다(실측).
        // 이전 해석기는 이 manifest를 manifest-syntax로 거부했습니다.
        let text = "[package]\nname = \"\\x73tellar-a\"\ndescription = \"esc \\e \\xff\"\n\n\
                    [dev-dependencies]\n\"\\x73tellar-git-porcelain\" = { path = \"../git-porcelain\" }\n\
                    alias = { package = \"stellar\\x2dffi\", path = \"../ffi\" }\n";
        let parsed = parse_manifest(text).unwrap();
        assert_eq!(parsed.package.as_deref(), Some("stellar-a"));
        let mut got = internal(text);
        got.sort();
        assert_eq!(
            got,
            [
                pair("stellar-ffi", "[dev-dependencies]"),
                pair("stellar-git-porcelain", "[dev-dependencies]")
            ]
        );
        let parsed = parse_manifest("[dependencies]\n\"k\\e\" = \"1\"\n").unwrap();
        assert_eq!(parsed.deps[0].key, "k\u{1b}");
        // 16진 숫자가 두 개가 아니면 Cargo처럼 거부합니다.
        for text in [
            "[dependencies]\n\"\\xZZ\" = \"1\"\n",
            "[dependencies]\n\"\\x7\" = \"1\"\n",
        ] {
            assert_eq!(
                parse_manifest(text).unwrap_err().code,
                "manifest-syntax",
                "{text:?}"
            );
        }
    }

    #[test]
    fn invalid_string_escapes_and_quotes_fail_closed() {
        for text in [
            "[dependencies]\n\"\\u00\" = \"1\"\n",
            "[dependencies]\n\"\\u00zz\" = \"1\"\n",
            "[dependencies]\n\"\\uD800\" = \"1\"\n",
            "[dependencies]\n\"\\U00110000\" = \"1\"\n",
            "[dependencies]\n\"a\\q\" = \"1\"\n",
            "[dependencies]\n\"a\" \"b\" = \"1\"\n",
            "[dependencies]\n'a' 'b' = \"1\"\n",
            "[dependencies]\na = { package = \"stellar\\-ffi\" }\n",
            "[dependencies]\na.package = \"\\u0073tellar-ffi\\\"\n",
            "[package]\nname = \"\\z\"\n",
        ] {
            assert_eq!(
                parse_manifest(text).unwrap_err().code,
                "manifest-syntax",
                "{text:?}"
            );
        }
    }

    #[test]
    fn workspace_inheritance_resolves_root_renames() {
        let root = r#"
[workspace]
members = ["crates/a"]

[workspace.dependencies]
core = { package = "stellar-core-types", path = "crates/core-types" }
"#;
        let member = r#"
[package]
name = "stellar-a"

[dependencies]
core = { workspace = true }
other.workspace = true
"#;
        let renames = parse_manifest(root).unwrap().workspace_renames;
        assert_eq!(
            renames.get("core").map(String::as_str),
            Some("stellar-core-types")
        );
        let graph = build_graph(
            &[(PathBuf::from("crates/a"), parse_manifest(member).unwrap())],
            &renames,
        )
        .unwrap();
        let to: Vec<&str> = graph.edges.iter().map(|e| e.to.as_str()).collect();
        assert_eq!(to, ["stellar-core-types"]);
    }

    #[test]
    fn malformed_manifests_fail_closed() {
        for (text, code) in [
            ("[package]\nname = \"x\n", "manifest-syntax"),
            ("[dependencies\nstellar-a = 1\n", "manifest-syntax"),
            (
                "[dependencies]\nstellar-a = { path = \"x\" \n",
                "manifest-syntax",
            ),
            ("[dependencies]\nstellar-a\n", "manifest-syntax"),
            ("[dependencies] stellar-a = 1\n", "manifest-syntax"),
            ("[dependencies]\nbad key = 1\n", "manifest-syntax"),
            ("[dependencies]\na = ]\n", "manifest-syntax"),
            ("[package]\nname = 3\n", "package-name"),
            (
                "[dependencies]\na = { package = 3, path = \"x\" }\n",
                "dependency-package",
            ),
            ("description = \"\"\"\nopen\n", "manifest-syntax"),
        ] {
            assert_eq!(parse_manifest(text).unwrap_err().code, code, "{text:?}");
        }
        let huge = "#".repeat(MAX_MANIFEST_BYTES + 1);
        assert_eq!(
            parse_manifest(&huge).unwrap_err().code,
            "manifest-too-large"
        );
    }

    #[test]
    fn graph_rejects_missing_or_duplicate_package_names() {
        let named = parse_manifest("[package]\nname = \"stellar-a\"\n").unwrap();
        let unnamed = parse_manifest("[workspace]\n").unwrap();
        let err = build_graph(
            &[(PathBuf::from("crates/x/Cargo.toml"), unnamed)],
            &BTreeMap::new(),
        )
        .unwrap_err();
        assert_eq!(err.code, "missing-package-name");
        let err = build_graph(
            &[
                (PathBuf::from("crates/a/Cargo.toml"), named.clone()),
                (PathBuf::from("crates/b/Cargo.toml"), named),
            ],
            &BTreeMap::new(),
        )
        .unwrap_err();
        assert_eq!(err.code, "duplicate-package");
    }

    #[test]
    fn real_workspace_scan_covers_crates_and_tools() {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let graph = scan_workspace(root).expect("scan");
        for package in [
            "stellar-core-types",
            "stellar-project",
            "stellar-cli",
            "stellar-mcp",
        ] {
            assert!(graph.packages.iter().any(|p| p == package), "{package}");
        }
        // xtask와 benchmark fixture crate는 검사 대상이 아닙니다(ADR-0019).
        assert!(!graph.packages.iter().any(|p| p == "xtask"));
        assert!(!graph.packages.iter().any(|p| p == "stellar-bench-fixtures"));
        // dev 의존 표도 읽습니다(project의 test-support document 의존).
        assert!(graph.edges.iter().any(|e| e.from == "stellar-project"
            && e.to == "stellar-document"
            && e.table.kind == DepKind::Dev));
        assert!(graph
            .edges
            .iter()
            .any(|e| e.from == "stellar-cli" && e.to == "stellar-ops"));
        // 루트 `[workspace].members`의 제외 대상이 아닌 member는 모두 검사 대상입니다.
        let root_text = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
        let members = parse_manifest(&root_text)
            .unwrap()
            .workspace_members
            .expect("root members");
        assert!(members.iter().any(|m| m == "tools/xtask"));
        let scanned = member_manifests(root, &members, &[]).unwrap();
        for member in members
            .iter()
            .filter(|m| !EXCLUDED_MEMBERS.contains(&m.as_str()))
        {
            assert!(
                scanned.contains(&root.join(member).join("Cargo.toml")),
                "{member}"
            );
        }
    }

    /// 테스트가 끝나면 지우는 임시 저장소 디렉터리.
    struct TempRepo(PathBuf);

    impl TempRepo {
        fn new(tag: &str) -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default();
            let dir = std::env::temp_dir().join(format!(
                "xtask-manifest-{tag}-{}-{nanos}",
                std::process::id()
            ));
            std::fs::create_dir_all(dir.join("crates")).unwrap();
            TempRepo(dir)
        }

        fn write(&self, relative: &str, text: &str) {
            let path = self.0.join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        fn package(&self, dir: &str, name: &str, deps: &str) {
            self.write(
                &format!("{dir}/Cargo.toml"),
                &format!("[package]\nname = \"{name}\"\n\n[dependencies]\n{deps}"),
            );
        }

        /// `cargo metadata`도 읽을 수 있는 package(버전·edition·빈 lib target)를 씁니다.
        /// `tables`는 `[package]` 뒤에 붙는 표 원문입니다.
        fn cargo_package(&self, dir: &str, name: &str, tables: &str) {
            self.write(
                &format!("{dir}/Cargo.toml"),
                &format!(
                    "[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n{tables}"
                ),
            );
            self.write(&format!("{dir}/src/lib.rs"), "");
        }
    }

    /// `cargo metadata --no-deps`가 보고한 workspace member의 package 이름(정렬).
    ///
    /// `--no-deps` 출력의 `packages`는 workspace member뿐이고 `manifest_path` key는 package에만
    /// 있으므로, 그 값만 모아 각 manifest의 `[package].name`을 읽습니다.
    fn cargo_member_names(repo_root: &Path) -> Vec<String> {
        let output = std::process::Command::new("cargo")
            .current_dir(repo_root)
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
        let json = String::from_utf8(output.stdout).expect("utf-8 출력");
        let key = "\"manifest_path\":\"";
        let mut names: Vec<String> = json
            .match_indices(key)
            .map(|(at, _)| {
                let rest = &json[at + key.len()..];
                let path = &rest[..rest.find('"').expect("닫는 따옴표")];
                let text = std::fs::read_to_string(path).expect("member manifest");
                parse_manifest(&text)
                    .unwrap()
                    .package
                    .expect("package 이름")
            })
            .collect();
        names.sort();
        names
    }

    /// cargo member 목록에서 crate graph 검사 제외 대상(ADR-0019)을 뺍니다.
    fn without_policy_excluded(names: Vec<String>) -> Vec<String> {
        names
            .into_iter()
            .filter(|name| {
                ![
                    "xtask",
                    "stellar-bench-fixtures",
                    "stellar-integration-tests",
                ]
                .contains(&name.as_str())
            })
            .collect()
    }

    #[test]
    fn implicit_path_dependency_member_cannot_launder_forbidden_edge() {
        // 리뷰 probe 재현: root members에 없는 `misc/helper`(이름 `helper`)는 document의 path 의존이라
        // Cargo가 자동 member로 넣습니다. 이전 검사기는 helper를 읽지 않고, helper로 가는 edge도
        // `stellar-` 이름이 아니라 버려서, helper를 거친 git-porcelain 도달을 놓쳤습니다.
        let repo = TempRepo::new("implicit-member");
        repo.write(
            "Cargo.toml",
            "[workspace]\nresolver = \"2\"\nmembers = [\"crates/document\", \"crates/git-porcelain\"]\n",
        );
        repo.cargo_package(
            "crates/document",
            "stellar-document",
            "[dependencies]\nhelper = { path = \"../../misc/helper\" }\n",
        );
        repo.cargo_package("crates/git-porcelain", "stellar-git-porcelain", "");
        repo.cargo_package(
            "misc/helper",
            "helper",
            "[dependencies]\nstellar-git-porcelain = { path = \"../../crates/git-porcelain\" }\n",
        );
        assert_eq!(
            cargo_member_names(&repo.0),
            ["helper", "stellar-document", "stellar-git-porcelain"]
        );

        let graph = scan_workspace(&repo.0).unwrap();
        assert_eq!(
            graph.packages,
            ["helper", "stellar-document", "stellar-git-porcelain"]
        );
        let violations = crate::crate_graph::check_workspace_graph(&graph);
        assert!(
            violations
                .iter()
                .any(|v| v.code == "unknown-crate" && v.message.contains("helper")),
            "{violations:?}"
        );
        assert!(
            violations
                .iter()
                .any(|v| v.code == "forbidden-edge"
                    && v.message.contains("stellar-document -> helper")),
            "{violations:?}"
        );
    }

    #[test]
    fn scanned_packages_match_cargo_workspace_members() {
        // 자동 member 규칙(모든 의존 표·target 한정·optional·`workspace = true` 상속 path, 재귀,
        // 제외 대상 member에서 시작한 path 포함), `[workspace].exclude`, root package member를 Cargo와
        // 같게 따릅니다. 검사 대상 = Cargo workspace member - ADR-0019 제외 대상입니다.
        let repo = TempRepo::new("cargo-members");
        repo.write(
            "Cargo.toml",
            "[package]\nname = \"root-tool\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n\
             [workspace]\nresolver = \"2\"\n\
             members = [\"crates/a\", \"apps/*\", \"tools/xtask\", \"benchmarks/fixtures\"]\n\
             exclude = [\"apps/legacy\", \"./misc/excluded\"]\n\n\
             [workspace.dependencies]\ninherited = { path = \"misc/inherited\" }\n\
             unused = { path = \"misc/unused\" }\n\n\
             [patch.crates-io]\npatched = { path = \"misc/patched\" }\n",
        );
        repo.write("src/lib.rs", "");
        repo.cargo_package(
            "crates/a",
            "stellar-a",
            "[dependencies]\nnormal = { path = \"../../misc/normal\" }\n\
             inherited = { workspace = true }\n\
             excluded = { path = \"../../misc/excluded\" }\n\
             [dependencies.opt]\npath = \"../../misc/opt\"\noptional = true\n\
             [dev-dependencies]\ndevdep.path = \"../../misc/devdep\"\n\
             [build-dependencies]\nbuilddep = { path = \"../../misc/builddep\" }\n\
             [target.'cfg(windows)'.dependencies]\nwindep = { path = \"../../misc/windep\" }\n",
        );
        repo.cargo_package("apps/viewer", "stellar-viewer", "");
        repo.cargo_package("apps/legacy", "legacy-tool", "[workspace]\n");
        repo.cargo_package(
            "tools/xtask",
            "xtask",
            "[dependencies]\nfrom-tool = { path = \"../../misc/from-tool\" }\n",
        );
        repo.cargo_package("benchmarks/fixtures", "stellar-bench-fixtures", "");
        repo.cargo_package(
            "misc/normal",
            "normal",
            "[dependencies]\nnested = { path = \"../nested\" }\n",
        );
        for name in [
            "inherited",
            "unused",
            "patched",
            "excluded",
            "opt",
            "devdep",
            "builddep",
            "windep",
            "from-tool",
            "nested",
        ] {
            repo.cargo_package(&format!("misc/{name}"), name, "");
        }

        let want = without_policy_excluded(cargo_member_names(&repo.0));
        assert_eq!(
            want,
            [
                "builddep",
                "devdep",
                "from-tool",
                "inherited",
                "nested",
                "normal",
                "opt",
                "root-tool",
                "stellar-a",
                "stellar-viewer",
                "windep"
            ]
        );
        let graph = scan_workspace(&repo.0).unwrap();
        assert_eq!(graph.packages, want);
        // `workspace = true`로 상속한 path 의존도 workspace member로 가는 edge입니다.
        assert!(graph
            .edges
            .iter()
            .any(|e| e.from == "stellar-a" && e.to == "inherited"));
        // 제외(exclude)된 path 의존은 workspace member가 아니므로 edge로 세지 않습니다.
        assert!(!graph.edges.iter().any(|e| e.to == "excluded"));
    }

    #[test]
    fn real_workspace_scan_matches_cargo_members() {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let graph = scan_workspace(root).expect("scan");
        assert_eq!(
            graph.packages,
            without_policy_excluded(cargo_member_names(root))
        );
    }

    #[test]
    fn missing_member_path_dependency_fails_closed() {
        // Cargo도 다른 target 한정 표의 없는 path 의존까지 읽다가 실패합니다.
        let repo = TempRepo::new("missing-path-dep");
        repo.write("Cargo.toml", "[workspace]\nmembers = [\"crates/a\"]\n");
        repo.write(
            "crates/a/Cargo.toml",
            "[package]\nname = \"stellar-a\"\n\n[target.'cfg(none)'.dev-dependencies]\ngone = { path = \"../../misc/gone\" }\n",
        );
        assert_eq!(
            scan_workspace(&repo.0).unwrap_err().code,
            "missing-path-dependency"
        );
        // workspace 루트 밖 path는 member가 아니므로(외부 의존 검사 대상) 따라가지 않습니다.
        repo.write(
            "crates/a/Cargo.toml",
            "[package]\nname = \"stellar-a\"\n\n[dependencies]\nfar = { path = \"../../../far-away\" }\n",
        );
        assert_eq!(scan_workspace(&repo.0).unwrap().packages, ["stellar-a"]);
    }

    #[test]
    fn non_string_paths_and_excludes_fail_closed() {
        for (text, code) in [
            ("[dependencies]\na = { path = 1 }\n", "dependency-path"),
            ("[dependencies.a]\npath = [\"x\"]\n", "dependency-path"),
            (
                "[workspace.dependencies]\na = { path = true }\n",
                "dependency-path",
            ),
            ("[workspace]\nexclude = \"apps/x\"\n", "workspace-exclude"),
        ] {
            assert_eq!(parse_manifest(text).unwrap_err().code, code, "{text:?}");
        }
    }

    impl Drop for TempRepo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn workspace_members_outside_directory_patterns_are_scanned() {
        // 이전 검사기는 crates/*와 tools/stellar-*만 읽어 아래 apps/*·tools/agent-host member를
        // unknown-crate·전이 도달 검사에서 빠뜨렸습니다.
        let repo = TempRepo::new("members");
        repo.write(
            "Cargo.toml",
            "[workspace]\nmembers = [\n  \"crates/core-types\",\n  \"./tools/agent-host/\",\n  \"apps/*\",\n  \"tools/xtask\",\n  \"benchmarks/fixtures\",\n  \"empty/*\",\n]\n",
        );
        repo.package("crates/core-types", "stellar-core-types", "");
        repo.package("crates/document", "stellar-document", "");
        repo.package(
            "tools/agent-host",
            "stellar-agent-host",
            "stellar-document = { path = \"../../crates/document\" }\n",
        );
        repo.package("apps/viewer", "stellar-viewer", "");
        repo.write("apps/notes/README.md", "manifest 없는 디렉터리\n");
        // 제외 대상의 의존은 검사하지 않습니다(path 의존은 자동 member 탐색에만 쓰이므로 버전 의존으로 둠).
        repo.package("tools/xtask", "xtask", "stellar-ffi = \"0.0.0\"\n");
        repo.package("benchmarks/fixtures", "stellar-bench-fixtures", "");

        let graph = scan_workspace(&repo.0).unwrap();
        assert_eq!(
            graph.packages,
            [
                "stellar-agent-host",
                "stellar-core-types",
                "stellar-document",
                "stellar-viewer"
            ]
        );
        let violations = crate::crate_graph::check_workspace_graph(&graph);
        assert!(violations
            .iter()
            .any(|v| v.code == "unknown-crate" && v.message.contains("stellar-viewer")));
        assert!(violations.iter().any(|v| v.code == "forbidden-reach"
            && v.message.contains("stellar-agent-host -> stellar-document")));
    }

    #[test]
    fn unsupported_or_missing_workspace_members_fail_closed() {
        for (members, code) in [
            ("[\"apps/missing\"]", "missing-member-manifest"),
            ("[\"apps/v*\"]", "workspace-member"),
            ("[\"apps/**\"]", "workspace-member"),
            ("[\"*\"]", "workspace-member"),
            ("[\"apps/*/x\"]", "workspace-member"),
            ("[\"../outside\"]", "workspace-member"),
            ("[\"/abs\"]", "workspace-member"),
            ("[\"apps//x\"]", "workspace-member"),
            ("[\"\"]", "workspace-member"),
            ("\"crates/a\"", "workspace-members"),
            ("[\"a\", 1]", "workspace-members"),
            ("[, \"a\"]", "workspace-members"),
        ] {
            let repo = TempRepo::new("bad-members");
            repo.write("Cargo.toml", &format!("[workspace]\nmembers = {members}\n"));
            let err = scan_workspace(&repo.0).unwrap_err();
            assert_eq!(err.code, code, "{members}: {err:?}");
        }
    }
}
