//! conformance corpus manifest와 기대 결과 schema (XXVIII.2.2, ADR-0144 결정 1·2, ADR-0171).
//!
//! `docs/spec/conformance/manifest.yaml`을 기준 제한 YAML loader(`stellar_project::yaml`)로 읽고, 기대 결과 schema
//! 규칙으로 검사해 [`Corpus`]로 만듭니다. schema 규칙은 이 모듈의 검사 하나뿐이고, JSON Schema 문서
//! ([`expected_result_schema`])는 같은 상수(대상 목록·키 목록)에서 만듭니다.
//!
//! manifest 형식 2(ADR-0171)는 Git 원본인 텍스트 원본 대상([`Target::TextSource`])을 더합니다. 그 항목의 입력은 파일이
//! 아니라 `design` 폴더 하나를 담은 디렉터리이고, `sha256`은 디렉터리 digest([`tree_digest`])이며, 저장소에 둘 수 없는
//! 입력(큰 파일, symlink)은 `generate` 지시([`Generate`])로 runner가 임시 사본에 만듭니다. 형식 1 manifest도 그대로
//! 읽습니다(텍스트 원본 항목과 `generate`가 없음).

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use stellar_project::yaml::{load_restricted, YamlValue};

/// manifest 형식 버전(쓰는 버전). 텍스트 원본 대상과 `generate`가 생긴 형식 2입니다(ADR-0171).
pub const MANIFEST_SCHEMA_VERSION: &str = "2";

/// 읽는 manifest 형식 버전. 형식 1은 텍스트 원본 항목과 `generate`를 담을 수 없습니다.
pub const READABLE_SCHEMA_VERSIONS: [&str; 2] = ["1", MANIFEST_SCHEMA_VERSION];

/// 판정 대상 형식(README §5.1). 순서는 문서 표 순서입니다. 텍스트 원본(`text-source`)만 Git 원본이고, chunk·manifest·
/// current pointer와 문서 의미 레코드 binary 대상은 로컬 cache 형식입니다(ADR-0122).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Target {
    ChunkFile,
    Envelope,
    Pointer,
    Manifest,
    ViewTree,
    CurrentPointer,
    DocumentDefinition,
    DocumentManifest,
    Subtree,
    ModifierStack,
    RestrictedYaml,
    StellarYaml,
    StellarLockYaml,
    TextSource,
}

impl Target {
    /// 전체 대상.
    pub const ALL: [Target; 14] = [
        Target::ChunkFile,
        Target::Envelope,
        Target::Pointer,
        Target::Manifest,
        Target::ViewTree,
        Target::CurrentPointer,
        Target::DocumentDefinition,
        Target::DocumentManifest,
        Target::Subtree,
        Target::ModifierStack,
        Target::RestrictedYaml,
        Target::StellarYaml,
        Target::StellarLockYaml,
        Target::TextSource,
    ];

    /// manifest 표기.
    pub fn as_str(self) -> &'static str {
        match self {
            Target::ChunkFile => "chunk-file",
            Target::Envelope => "envelope",
            Target::Pointer => "pointer",
            Target::Manifest => "manifest",
            Target::ViewTree => "view-tree",
            Target::CurrentPointer => "current-pointer",
            Target::DocumentDefinition => "document-definition",
            Target::DocumentManifest => "document-manifest",
            Target::Subtree => "subtree",
            Target::ModifierStack => "modifier-stack",
            Target::RestrictedYaml => "restricted-yaml",
            Target::StellarYaml => "stellar-yaml",
            Target::StellarLockYaml => "stellar-lock-yaml",
            Target::TextSource => "text-source",
        }
    }

    /// 표기에서 복원합니다.
    pub fn parse(text: &str) -> Option<Target> {
        Target::ALL.into_iter().find(|t| t.as_str() == text)
    }

    /// 입력이 binary(`.hex` 텍스트)인지.
    pub fn is_binary(self) -> bool {
        !matches!(
            self,
            Target::RestrictedYaml
                | Target::StellarYaml
                | Target::StellarLockYaml
                | Target::TextSource
        )
    }

    /// 입력이 디렉터리(`design` 폴더 하나)인지. 그 밖의 대상은 파일 하나입니다.
    pub fn is_directory(self) -> bool {
        self == Target::TextSource
    }

    /// Git 원본 형식인지. 그 밖의 binary 대상은 로컬 cache 형식이고(ADR-0122), YAML 대상은 프로젝트 매니페스트입니다.
    pub fn is_git_source(self) -> bool {
        self == Target::TextSource
    }

    /// 이 대상에 writer가 있어 canonical 판정을 하는지(`restricted-yaml`은 loader만).
    pub fn has_writer(self) -> bool {
        self != Target::RestrictedYaml
    }
}

/// 기대 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expect {
    /// 받아들임.
    Ok,
    /// 거부. 값은 기준 구현 오류 이름(README §5.2).
    Error(String),
}

impl Expect {
    /// manifest 표기에서 복원합니다.
    pub fn parse(text: &str) -> Option<Expect> {
        if text == "ok" {
            return Some(Expect::Ok);
        }
        text.strip_prefix("error:")
            .filter(|name| !name.is_empty())
            .map(|name| Expect::Error(name.to_owned()))
    }

    /// manifest 표기.
    pub fn to_text(&self) -> String {
        match self {
            Expect::Ok => "ok".to_owned(),
            Expect::Error(name) => format!("error:{name}"),
        }
    }

    /// 받아들이는 결과인지.
    pub fn accepts(&self) -> bool {
        matches!(self, Expect::Ok)
    }
}

/// 입력 출처.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// 저장소 seed를 byte 그대로 복사(원본 경로).
    Copied(String),
    /// 기준 encoder 출력 또는 그 변형.
    Generated,
}

/// corpus 항목 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub file: String,
    pub target: Target,
    pub valid: bool,
    pub expect: Expect,
    /// `Some(true)`: 다시 쓰면 같은 bytes, `Some(false)`: 읽지만 canonical 기록과 다름, `None`: 판정 없음.
    pub canonical: Option<bool>,
    pub spec: String,
    pub description: String,
    pub origin: Origin,
    pub sha256: String,
    /// 디렉터리 입력의 임시 사본에 runner가 더 만드는 항목(`text-source`만).
    pub generate: Vec<Generate>,
}

/// 디렉터리 입력의 임시 사본에 runner가 만드는 항목 하나(`generate` 지시, ADR-0171). 저장소에 그대로 둘 수 없는
/// 입력(한도를 넘는 큰 파일, symlink, macOS 압축 도구가 메타데이터로 다루는 `._` 이름 파일)을 같은 결과로 다시 만듭니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Generate {
    /// `zeros <폴더> <개수> <bytes>`: `<폴더>/z00000.stellar.yaml`부터 번호 다섯 자리 파일 `<개수>`개. 내용은 0x00
    /// `<bytes>`개입니다(runner는 sparse 파일로 만들 수 있음).
    Zeros { dir: String, count: u32, bytes: u64 },
    /// `symlink <경로> <대상>`: `<경로>`에 `<대상>`(문자 그대로)을 가리키는 symlink.
    Symlink { path: String, target: String },
    /// `bytes <경로> <hex>`: `<경로>`에 소문자 16진수로 적은 bytes(최대 [`GENERATE_MAX_LITERAL`]) 파일 하나.
    Bytes { path: String, bytes: Vec<u8> },
}

/// `bytes` 지시 하나의 bytes 상한.
pub const GENERATE_MAX_LITERAL: usize = 4_096;

/// `zeros` 지시 하나의 파일 수 상한과 파일 하나의 크기 상한. corpus가 실행마다 임시 폴더에 만드는 양을 묶습니다.
pub const GENERATE_MAX_COUNT: u32 = 4_096;
/// [`GENERATE_MAX_COUNT`]와 같은 이유의 파일 하나 상한(16 MiB).
pub const GENERATE_MAX_BYTES: u64 = 16 * 1024 * 1024;

impl Generate {
    /// 지시 문자열을 읽습니다. 형식이 아니면 이유를 돌려줍니다.
    pub fn parse(text: &str) -> Result<Generate, String> {
        let words: Vec<&str> = text.split(' ').collect();
        match words.as_slice() {
            ["zeros", dir, count, bytes] => {
                if !is_contained_relative(dir) {
                    return Err(format!("폴더 `{dir}`는 입력 기준 상대 경로여야 합니다"));
                }
                let count = parse_decimal(count)
                    .and_then(|n| u32::try_from(n).ok())
                    .filter(|n| (1..=GENERATE_MAX_COUNT).contains(n))
                    .ok_or_else(|| {
                        format!("개수는 1 이상 {GENERATE_MAX_COUNT} 이하 10진 정수입니다")
                    })?;
                let bytes = parse_decimal(bytes)
                    .filter(|n| *n <= GENERATE_MAX_BYTES)
                    .ok_or_else(|| format!("bytes는 {GENERATE_MAX_BYTES} 이하 10진 정수입니다"))?;
                Ok(Generate::Zeros {
                    dir: (*dir).to_owned(),
                    count,
                    bytes,
                })
            }
            ["symlink", path, target] => {
                if !is_contained_relative(path) {
                    return Err(format!("경로 `{path}`는 입력 기준 상대 경로여야 합니다"));
                }
                if target.is_empty() {
                    return Err("symlink 대상이 비었습니다".to_owned());
                }
                Ok(Generate::Symlink {
                    path: (*path).to_owned(),
                    target: (*target).to_owned(),
                })
            }
            ["bytes", path, hex] => {
                if !is_contained_relative(path) {
                    return Err(format!("경로 `{path}`는 입력 기준 상대 경로여야 합니다"));
                }
                if hex.is_empty() || hex.len() > GENERATE_MAX_LITERAL * 2 {
                    return Err(format!(
                        "bytes는 1 이상 {GENERATE_MAX_LITERAL} 이하 bytes의 16진수입니다"
                    ));
                }
                let bytes = decode_hex_text(hex)?;
                Ok(Generate::Bytes {
                    path: (*path).to_owned(),
                    bytes,
                })
            }
            _ => Err(format!(
                "`zeros <폴더> <개수> <bytes>`, `symlink <경로> <대상>`, `bytes <경로> <hex>` 가운데 하나여야 \
                 합니다(`{text}`)"
            )),
        }
    }

    /// `zeros`가 만드는 파일의 입력 기준 상대 경로들.
    pub fn zero_paths(dir: &str, count: u32) -> impl Iterator<Item = String> + '_ {
        (0..count).map(move |n| format!("{dir}/z{n:05}.stellar.yaml"))
    }
}

/// 앞자리 0이 없는 10진 정수(`0`은 허용).
fn parse_decimal(text: &str) -> Option<u64> {
    let canonical = !text.is_empty()
        && text.bytes().all(|b| b.is_ascii_digit())
        && (text == "0" || !text.starts_with('0'));
    canonical.then(|| text.parse().ok()).flatten()
}

/// 디렉터리 입력의 digest(README §3.3): 아래 모든 일반 파일을 입력 기준 상대 경로(`/` 구분)의 byte 순으로 놓고
/// `<파일 sha256 hex64>  <경로>` 줄(LF로 끝남)을 이은 텍스트의 content hash입니다. 일반 파일이나 폴더가 아닌 항목
/// (symlink 등), UTF-8이 아니거나 줄바꿈이 든 이름은 오류입니다. 빈 디렉터리는 들어가지 않습니다.
pub fn tree_digest(dir: &Path) -> Result<String, String> {
    use stellar_storage::hash::ContentHash;
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
        let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|name| format!("UTF-8이 아닌 이름 {name:?}"))?;
            if name.contains('\n') {
                return Err(format!("줄바꿈이 든 이름 {name:?}"));
            }
            let relative = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let kind = entry.file_type().map_err(|e| format!("{relative}: {e}"))?;
            if kind.is_dir() {
                walk(&entry.path(), &relative, out)?;
            } else if kind.is_file() {
                out.push((relative, entry.path()));
            } else {
                return Err(format!("{relative}: 일반 파일이나 폴더가 아님"));
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    walk(dir, "", &mut files)?;
    files.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut listing = String::new();
    for (relative, path) in files {
        let bytes = std::fs::read(&path).map_err(|e| format!("{relative}: {e}"))?;
        let hash = ContentHash::compute(&bytes).to_string();
        let hex = hash.strip_prefix("sha256:").unwrap_or(&hash);
        listing.push_str(&format!("{hex}  {relative}\n"));
    }
    Ok(ContentHash::compute(listing.as_bytes()).to_string())
}

/// 넣지 않은 seed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Excluded {
    pub source: String,
    pub reason: String,
}

/// corpus manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Corpus {
    /// manifest가 있는 디렉터리(항목 `file` 기준).
    pub dir: PathBuf,
    pub name: String,
    pub license_status: String,
    pub baseline_commit: String,
    pub entries: Vec<Entry>,
    pub excluded: Vec<Excluded>,
}

/// manifest 최상위 키(필수 표시).
pub const TOP_KEYS: [(&str, bool); 8] = [
    ("schema_version", true),
    ("name", true),
    ("license", true),
    ("content", true),
    ("baseline_commit", true),
    ("entries", true),
    ("excluded", false),
    ("related_fixtures", false),
];

/// 항목 키(필수 표시). `canonical`·`source`·`generate`의 필요 여부는 다른 키 값이 정합니다.
pub const ENTRY_KEYS: [(&str, bool); 12] = [
    ("id", true),
    ("file", true),
    ("target", true),
    ("validity", true),
    ("expect", true),
    ("canonical", false),
    ("spec", true),
    ("description", true),
    ("origin", true),
    ("source", false),
    ("sha256", true),
    ("generate", false),
];

/// schema 위반 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaViolation {
    /// 위치(`entries[3].expect` 등).
    pub at: String,
    /// 내용.
    pub message: String,
}

impl std::fmt::Display for SchemaViolation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.at, self.message)
    }
}

fn violation(at: impl Into<String>, message: impl Into<String>) -> SchemaViolation {
    SchemaViolation {
        at: at.into(),
        message: message.into(),
    }
}

fn scalar<'v>(
    map: &'v YamlValue,
    key: &str,
    at: &str,
    out: &mut Vec<SchemaViolation>,
) -> Option<&'v str> {
    match map.get(key) {
        Some(YamlValue::Scalar(s)) => Some(s),
        Some(_) => {
            out.push(violation(format!("{at}.{key}"), "스칼라여야 합니다"));
            None
        }
        None => None,
    }
}

fn check_keys(
    map: &YamlValue,
    keys: &[(&str, bool)],
    at: &str,
    out: &mut Vec<SchemaViolation>,
) -> bool {
    let Some(pairs) = map.as_mapping() else {
        out.push(violation(at, "mapping이어야 합니다"));
        return false;
    };
    for (key, _) in pairs {
        let name = key.as_scalar().unwrap_or("");
        if !keys.iter().any(|(k, _)| *k == name) {
            out.push(violation(at, format!("알 수 없는 키 `{name}`")));
        }
    }
    for (key, required) in keys {
        if *required && map.get(key).is_none() {
            out.push(violation(at, format!("필수 키 `{key}`가 없습니다")));
        }
    }
    true
}

/// 상대 경로가 manifest 디렉터리 밖으로 나가지 않는지(`..`·절대 경로 금지).
pub fn is_contained_relative(path: &str) -> bool {
    let path = Path::new(path);
    !path.as_os_str().is_empty() && path.components().all(|c| matches!(c, Component::Normal(_)))
}

/// content hash 표기(`sha256:` + 소문자 hex 64자)인지.
pub fn is_sha256_text(text: &str) -> bool {
    text.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn is_id(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// manifest 텍스트를 기대 결과 schema로 검사해 corpus를 만듭니다. 위반이 하나라도 있으면 전부 돌려줍니다.
pub fn parse_manifest(text: &str, dir: &Path) -> Result<Corpus, Vec<SchemaViolation>> {
    let root = load_restricted(text)
        .map_err(|e| vec![violation("<manifest>", format!("제한 YAML loader: {e}"))])?;
    let mut out = Vec::new();
    if !check_keys(&root, &TOP_KEYS, "<root>", &mut out) {
        return Err(out);
    }
    let schema_version = scalar(&root, "schema_version", "<root>", &mut out);
    match schema_version {
        Some(version) if READABLE_SCHEMA_VERSIONS.contains(&version) => {}
        None => {}
        Some(other) => out.push(violation(
            "<root>.schema_version",
            format!("지원하지 않는 버전 `{other}`"),
        )),
    }
    let version_one = schema_version == Some("1");
    let name = scalar(&root, "name", "<root>", &mut out)
        .unwrap_or_default()
        .to_owned();
    match scalar(&root, "content", "<root>", &mut out) {
        Some("synthetic") | None => {}
        Some(other) => out.push(violation(
            "<root>.content",
            format!("synthetic이어야 합니다(`{other}`)"),
        )),
    }
    let baseline_commit = scalar(&root, "baseline_commit", "<root>", &mut out)
        .unwrap_or_default()
        .to_owned();
    let mut license_status = String::new();
    if let Some(license) = root.get("license") {
        if check_keys(
            license,
            &[("status", true), ("note", false)],
            "<root>.license",
            &mut out,
        ) {
            license_status = scalar(license, "status", "<root>.license", &mut out)
                .unwrap_or_default()
                .to_owned();
        }
    }

    let mut entries = Vec::new();
    let mut ids = BTreeSet::new();
    match root.get("entries").map(|v| v.as_sequence()) {
        Some(Some(items)) => {
            for (index, item) in items.iter().enumerate() {
                let at = format!("entries[{index}]");
                if let Some(entry) = parse_entry(item, &at, &mut out) {
                    if !ids.insert(entry.id.clone()) {
                        out.push(violation(&at, format!("id `{}` 중복", entry.id)));
                    }
                    if version_one && entry.target.is_directory() {
                        out.push(violation(
                            format!("{at}.target"),
                            "텍스트 원본 대상은 manifest 형식 2부터입니다",
                        ));
                    }
                    entries.push(entry);
                }
            }
            if items.is_empty() {
                out.push(violation("<root>.entries", "항목이 없습니다"));
            }
        }
        Some(None) => out.push(violation("<root>.entries", "sequence여야 합니다")),
        None => {}
    }

    let mut excluded = Vec::new();
    match root.get("excluded").map(|v| v.as_sequence()) {
        Some(Some(items)) => {
            for (index, item) in items.iter().enumerate() {
                let at = format!("excluded[{index}]");
                if check_keys(item, &[("source", true), ("reason", true)], &at, &mut out) {
                    let source = scalar(item, "source", &at, &mut out).unwrap_or_default();
                    let reason = scalar(item, "reason", &at, &mut out).unwrap_or_default();
                    if !is_contained_relative(source) {
                        out.push(violation(&at, "source는 저장소 root 기준 상대 경로입니다"));
                    }
                    excluded.push(Excluded {
                        source: source.to_owned(),
                        reason: reason.to_owned(),
                    });
                }
            }
        }
        Some(None) => out.push(violation("<root>.excluded", "sequence여야 합니다")),
        None => {}
    }
    if let Some(fixtures) = root.get("related_fixtures") {
        match fixtures.as_sequence() {
            Some(items) => {
                for (index, item) in items.iter().enumerate() {
                    let at = format!("related_fixtures[{index}]");
                    check_keys(
                        item,
                        &[("path", true), ("check", true), ("spec", true)],
                        &at,
                        &mut out,
                    );
                }
            }
            None => out.push(violation("<root>.related_fixtures", "sequence여야 합니다")),
        }
    }

    if out.is_empty() {
        Ok(Corpus {
            dir: dir.to_path_buf(),
            name,
            license_status,
            baseline_commit,
            entries,
            excluded,
        })
    } else {
        Err(out)
    }
}

fn parse_entry(item: &YamlValue, at: &str, out: &mut Vec<SchemaViolation>) -> Option<Entry> {
    let before = out.len();
    if !check_keys(item, &ENTRY_KEYS, at, out) {
        return None;
    }
    let get = |key: &str, out: &mut Vec<SchemaViolation>| {
        scalar(item, key, at, out).unwrap_or_default().to_owned()
    };
    let id = get("id", out);
    if !is_id(&id) {
        out.push(violation(format!("{at}.id"), "소문자·숫자·`-`만 씁니다"));
    }
    let file = get("file", out);
    if !is_contained_relative(&file) {
        out.push(violation(
            format!("{at}.file"),
            "manifest 기준 상대 경로(`..` 없음)여야 합니다",
        ));
    }
    let target_text = get("target", out);
    let target = Target::parse(&target_text);
    if target.is_none() {
        out.push(violation(
            format!("{at}.target"),
            format!("알 수 없는 대상 `{target_text}`"),
        ));
    }
    let valid = match get("validity", out).as_str() {
        "valid" => Some(true),
        "invalid" => Some(false),
        other => {
            out.push(violation(
                format!("{at}.validity"),
                format!("valid 또는 invalid여야 합니다(`{other}`)"),
            ));
            None
        }
    };
    let expect_text = get("expect", out);
    let expect = Expect::parse(&expect_text);
    if expect.is_none() {
        out.push(violation(
            format!("{at}.expect"),
            format!("`ok` 또는 `error:<이름>`이어야 합니다(`{expect_text}`)"),
        ));
    }
    if let (Some(valid), Some(expect)) = (valid, &expect) {
        if valid != expect.accepts() {
            out.push(violation(
                format!("{at}.validity"),
                "valid는 expect: ok와 같이만 씁니다",
            ));
        }
    }
    let canonical = match scalar(item, "canonical", at, out) {
        None => None,
        Some("true") => Some(true),
        Some("false") => Some(false),
        Some(other) => {
            out.push(violation(
                format!("{at}.canonical"),
                format!("\"true\" 또는 \"false\"여야 합니다(`{other}`)"),
            ));
            None
        }
    };
    if let (Some(target), Some(expect)) = (target, &expect) {
        let needs = expect.accepts() && target.has_writer();
        if needs && canonical.is_none() && item.get("canonical").is_none() {
            out.push(violation(
                format!("{at}.canonical"),
                "받아들이는 항목이고 대상에 writer가 있으면 필수입니다",
            ));
        }
        if !needs && item.get("canonical").is_some() {
            out.push(violation(
                format!("{at}.canonical"),
                "거부 항목이나 writer가 없는 대상에는 쓰지 않습니다",
            ));
        }
    }
    let origin = match get("origin", out).as_str() {
        "copied" => match scalar(item, "source", at, out) {
            Some(source) if is_contained_relative(source) => {
                Some(Origin::Copied(source.to_owned()))
            }
            Some(_) => {
                out.push(violation(
                    format!("{at}.source"),
                    "저장소 root 기준 상대 경로여야 합니다",
                ));
                None
            }
            None => {
                out.push(violation(
                    format!("{at}.source"),
                    "origin: copied에는 필수입니다",
                ));
                None
            }
        },
        "generated" => {
            if item.get("source").is_some() {
                out.push(violation(
                    format!("{at}.source"),
                    "origin: generated에는 쓰지 않습니다",
                ));
            }
            Some(Origin::Generated)
        }
        other => {
            out.push(violation(
                format!("{at}.origin"),
                format!("copied 또는 generated여야 합니다(`{other}`)"),
            ));
            None
        }
    };
    let sha256 = get("sha256", out);
    if !is_sha256_text(&sha256) {
        out.push(violation(
            format!("{at}.sha256"),
            "`sha256:` + 소문자 hex 64자여야 합니다",
        ));
    }
    let directory = target.is_some_and(Target::is_directory);
    if directory && matches!(origin, Some(Origin::Copied(_))) {
        out.push(violation(
            format!("{at}.origin"),
            "디렉터리 입력은 generated입니다",
        ));
    }
    let mut generate = Vec::new();
    match item.get("generate") {
        None => {}
        Some(_) if !directory => out.push(violation(
            format!("{at}.generate"),
            "디렉터리 입력 대상에만 씁니다",
        )),
        Some(YamlValue::Sequence(items)) if !items.is_empty() => {
            for (index, directive) in items.iter().enumerate() {
                let place = format!("{at}.generate[{index}]");
                match directive.as_scalar().map(Generate::parse) {
                    Some(Ok(parsed)) => generate.push(parsed),
                    Some(Err(message)) => out.push(violation(place, message)),
                    None => out.push(violation(place, "스칼라여야 합니다")),
                }
            }
        }
        Some(_) => out.push(violation(
            format!("{at}.generate"),
            "비어 있지 않은 sequence여야 합니다",
        )),
    }
    let spec = get("spec", out);
    let description = get("description", out);
    for (key, value) in [("spec", &spec), ("description", &description)] {
        if value.is_empty() && item.get(key).is_some() {
            out.push(violation(format!("{at}.{key}"), "비어 있습니다"));
        }
    }
    if out.len() != before {
        return None;
    }
    Some(Entry {
        id,
        file,
        target: target?,
        valid: valid?,
        expect: expect?,
        canonical,
        spec,
        description,
        origin: origin?,
        sha256,
        generate,
    })
}

/// binary 입력 텍스트(`.hex`)를 bytes로 바꿉니다(README §3.1).
pub fn decode_hex_text(text: &str) -> Result<Vec<u8>, String> {
    let mut digits = Vec::new();
    for line in text.lines() {
        if line.trim_start().starts_with('#') {
            continue;
        }
        digits.extend(line.bytes().filter(|b| !b.is_ascii_whitespace()));
    }
    if digits.len() % 2 != 0 {
        return Err("16진수 자리 수가 홀수입니다".to_owned());
    }
    let nibble = |b: u8| match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        _ => Err(format!("16진수 소문자가 아닌 문자 `{}`", b as char)),
    };
    digits
        .chunks(2)
        .map(|pair| Ok(nibble(pair[0])? << 4 | nibble(pair[1])?))
        .collect()
}

/// `.hex` 주석의 `# expect:` 값(복사한 storage seed의 harness 주석).
pub fn hex_comment_expect(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        line.trim_start()
            .strip_prefix("# expect:")
            .map(|v| v.trim().to_owned())
    })
}

/// 기대 결과 JSON Schema(draft 2020-12). 대상 목록과 키 목록은 이 모듈의 상수에서 옵니다. 형식 1 manifest가 텍스트
/// 원본 항목을 담지 못한다는 규칙과 `generate` 지시의 값 범위는 Rust 검사([`parse_manifest`])만 봅니다.
pub fn expected_result_schema() -> String {
    let targets: Vec<String> = Target::ALL
        .iter()
        .map(|t| format!("\"{}\"", t.as_str()))
        .collect();
    let writer_less: Vec<String> = Target::ALL
        .iter()
        .filter(|t| !t.has_writer())
        .map(|t| format!("\"{}\"", t.as_str()))
        .collect();
    let directories: Vec<String> = Target::ALL
        .iter()
        .filter(|t| t.is_directory())
        .map(|t| format!("\"{}\"", t.as_str()))
        .collect();
    let versions: Vec<String> = READABLE_SCHEMA_VERSIONS
        .iter()
        .map(|v| format!("\"{v}\""))
        .collect();
    format!(
        r##"{{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "stellar.conformance-expected-result.v{version}",
  "title": "Stellar 파일 형식 conformance corpus 기대 결과",
  "type": "object",
  "required": ["schema_version", "name", "license", "content", "baseline_commit", "entries"],
  "additionalProperties": false,
  "properties": {{
    "schema_version": {{ "enum": [{versions}] }},
    "name": {{ "type": "string", "minLength": 1 }},
    "license": {{
      "type": "object",
      "required": ["status"],
      "additionalProperties": false,
      "properties": {{ "status": {{ "type": "string" }}, "note": {{ "type": "string" }} }}
    }},
    "content": {{ "const": "synthetic" }},
    "baseline_commit": {{ "type": "string", "minLength": 1 }},
    "entries": {{ "type": "array", "minItems": 1, "items": {{ "$ref": "#/$defs/entry" }} }},
    "excluded": {{
      "type": "array",
      "items": {{
        "type": "object",
        "required": ["source", "reason"],
        "additionalProperties": false,
        "properties": {{ "source": {{ "$ref": "#/$defs/relativePath" }}, "reason": {{ "type": "string" }} }}
      }}
    }},
    "related_fixtures": {{
      "type": "array",
      "items": {{
        "type": "object",
        "required": ["path", "check", "spec"],
        "additionalProperties": false,
        "properties": {{ "path": {{ "type": "string" }}, "check": {{ "type": "string" }}, "spec": {{ "type": "string" }} }}
      }}
    }}
  }},
  "$defs": {{
    "relativePath": {{ "type": "string", "minLength": 1, "not": {{ "pattern": "(^/|(^|/)\\.\\.?(/|$))" }} }},
    "entry": {{
      "type": "object",
      "required": ["id", "file", "target", "validity", "expect", "spec", "description", "origin", "sha256"],
      "additionalProperties": false,
      "properties": {{
        "id": {{ "type": "string", "pattern": "^[a-z0-9-]+$" }},
        "file": {{ "$ref": "#/$defs/relativePath" }},
        "target": {{ "enum": [{targets}] }},
        "validity": {{ "enum": ["valid", "invalid"] }},
        "expect": {{ "type": "string", "pattern": "^(ok|error:.+)$" }},
        "canonical": {{ "enum": ["true", "false"] }},
        "spec": {{ "type": "string", "minLength": 1 }},
        "description": {{ "type": "string", "minLength": 1 }},
        "origin": {{ "enum": ["copied", "generated"] }},
        "source": {{ "$ref": "#/$defs/relativePath" }},
        "sha256": {{ "type": "string", "pattern": "^sha256:[0-9a-f]{{64}}$" }},
        "generate": {{
          "type": "array",
          "minItems": 1,
          "items": {{ "type": "string", "pattern": "^(zeros [^ ]+ [1-9][0-9]* (0|[1-9][0-9]*)|symlink [^ ]+ [^ ]+|bytes [^ ]+ ([0-9a-f]{{2}})+)$" }}
        }}
      }},
      "allOf": [
        {{ "if": {{ "properties": {{ "expect": {{ "const": "ok" }} }} }},
          "then": {{ "properties": {{ "validity": {{ "const": "valid" }} }} }},
          "else": {{ "properties": {{ "validity": {{ "const": "invalid" }} }}, "not": {{ "required": ["canonical"] }} }} }},
        {{ "if": {{ "properties": {{ "target": {{ "enum": [{writer_less}] }} }} }},
          "then": {{ "not": {{ "required": ["canonical"] }} }},
          "else": {{ "if": {{ "properties": {{ "expect": {{ "const": "ok" }} }} }}, "then": {{ "required": ["canonical"] }} }} }},
        {{ "if": {{ "properties": {{ "origin": {{ "const": "copied" }} }} }},
          "then": {{ "required": ["source"] }},
          "else": {{ "not": {{ "required": ["source"] }} }} }},
        {{ "if": {{ "properties": {{ "target": {{ "enum": [{directories}] }} }} }},
          "then": {{ "properties": {{ "origin": {{ "const": "generated" }} }} }},
          "else": {{ "not": {{ "required": ["generate"] }} }} }}
      ]
    }}
  }}
}}
"##,
        version = MANIFEST_SCHEMA_VERSION,
        versions = versions.join(", "),
        targets = targets.join(", "),
        writer_less = writer_less.join(", "),
        directories = directories.join(", "),
    )
}
