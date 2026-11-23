//! conformance corpus manifest와 기대 결과 schema (XXVIII.2.2, ADR-0144 결정 1·2).
//!
//! `docs/spec/conformance/manifest.yaml`을 기준 제한 YAML loader(`stellar_project::yaml`)로 읽고, 기대 결과 schema
//! 규칙으로 검사해 [`Corpus`]로 만듭니다. schema 규칙은 이 모듈의 검사 하나뿐이고, JSON Schema 문서
//! ([`expected_result_schema`])는 같은 상수(대상 목록·키 목록)에서 만듭니다.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use stellar_project::yaml::{load_restricted, YamlValue};

/// manifest 형식 버전.
pub const MANIFEST_SCHEMA_VERSION: &str = "1";

/// 판정 대상 형식(README §5.1). 순서는 문서 표 순서입니다.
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
}

impl Target {
    /// 전체 대상.
    pub const ALL: [Target; 13] = [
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
            Target::RestrictedYaml | Target::StellarYaml | Target::StellarLockYaml
        )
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

/// 항목 키(필수 표시). `canonical`·`source`의 필요 여부는 다른 키 값이 정합니다.
pub const ENTRY_KEYS: [(&str, bool); 11] = [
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
    match scalar(&root, "schema_version", "<root>", &mut out) {
        Some(MANIFEST_SCHEMA_VERSION) | None => {}
        Some(other) => out.push(violation(
            "<root>.schema_version",
            format!("지원하지 않는 버전 `{other}`"),
        )),
    }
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

/// 기대 결과 JSON Schema(draft 2020-12). 대상 목록과 키 목록은 이 모듈의 상수에서 옵니다.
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
    format!(
        r##"{{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "stellar.conformance-expected-result.v{version}",
  "title": "Stellar 파일 형식 conformance corpus 기대 결과",
  "type": "object",
  "required": ["schema_version", "name", "license", "content", "baseline_commit", "entries"],
  "additionalProperties": false,
  "properties": {{
    "schema_version": {{ "const": "{version}" }},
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
        "sha256": {{ "type": "string", "pattern": "^sha256:[0-9a-f]{{64}}$" }}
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
          "else": {{ "not": {{ "required": ["source"] }} }} }}
      ]
    }}
  }}
}}
"##,
        version = MANIFEST_SCHEMA_VERSION,
        targets = targets.join(", "),
        writer_less = writer_less.join(", "),
    )
}
