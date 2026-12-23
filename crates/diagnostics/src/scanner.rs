//! 금지 필드 scanner (XVI.8.2, ADR-0109 결정 4).
//!
//! 진단 번들(또는 임의 진단 text)에서 아키텍처 §39 수집 금지 정보를 찾습니다. 세 층으로 봅니다.
//!
//! 1. **내용 규칙**: 경로, Git 원격 URL, branch 표기, commit hash, 터미널 입출력, MCP·에이전트 payload, 프로젝트
//!    텍스트, 자격 증명·계정 식별 표기를 문맥 없이 찾습니다. 규칙마다 금지 범주가 정해져 있습니다.
//! 2. **문맥 값**: 앱이 아는 열린 프로젝트의 이름·경로·텍스트, Git 원격·branch·commit을 [`ScanContext`]로 받아 그
//!    값이 나타나는지 봅니다(ASCII 대소문자 무시). 4 bytes 미만이거나 schema 어휘와 같은 값은 공개 어휘와 구별할
//!    수 없으므로 비교하지 않습니다. 그런 값이 어긋난 자리에 들어오면 구조 검사가 막습니다.
//! 3. **구조 검사**([`scan_bundle`]만): 번들 형식과 schema에 정확히 맞지 않는 줄은 [`ForbiddenCategory::Unrecognized`]입니다.
//!
//! 결과 [`Finding`]은 줄 번호, 범주, 규칙 이름만 담고, 찾은 문자열 자체는 담지 않습니다.

use std::collections::BTreeSet;
use std::fmt;

use crate::bundle::{decode_bundle, BundleEnvironment, BUNDLE_HEADER, BUNDLE_SCHEMAS, END_SCHEMA};
use crate::store::{
    decode_line, parse_value, schema_vocabulary, DiagnosticRecord, FieldType, FieldValue,
    StoreError, MAX_DIAGNOSTIC_BYTES, META_SCHEMA, STORE_HEADER,
};

/// 금지 범주(아키텍처 §39 수집 금지 항목).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ForbiddenCategory {
    /// 프로젝트 내용·텍스트.
    ProjectText,
    /// 프로젝트·문서·레이어·토큰 이름.
    ProjectName,
    /// 파일 경로.
    ProjectPath,
    /// Git 원격 URL.
    GitUrl,
    /// Git branch.
    GitBranch,
    /// Git commit.
    GitCommit,
    /// 터미널 입출력.
    TerminalPayload,
    /// MCP·에이전트 입출력.
    McpPayload,
    /// 자격 증명·계정 식별 정보.
    Credential,
    /// 번들 schema에 없는 내용.
    Unrecognized,
}

impl ForbiddenCategory {
    /// 모든 범주.
    pub const ALL: [ForbiddenCategory; 10] = [
        ForbiddenCategory::ProjectText,
        ForbiddenCategory::ProjectName,
        ForbiddenCategory::ProjectPath,
        ForbiddenCategory::GitUrl,
        ForbiddenCategory::GitBranch,
        ForbiddenCategory::GitCommit,
        ForbiddenCategory::TerminalPayload,
        ForbiddenCategory::McpPayload,
        ForbiddenCategory::Credential,
        ForbiddenCategory::Unrecognized,
    ];

    /// 고정 이름.
    pub const fn name(self) -> &'static str {
        match self {
            ForbiddenCategory::ProjectText => "project_text",
            ForbiddenCategory::ProjectName => "project_name",
            ForbiddenCategory::ProjectPath => "project_path",
            ForbiddenCategory::GitUrl => "git_url",
            ForbiddenCategory::GitBranch => "git_branch",
            ForbiddenCategory::GitCommit => "git_commit",
            ForbiddenCategory::TerminalPayload => "terminal_payload",
            ForbiddenCategory::McpPayload => "mcp_payload",
            ForbiddenCategory::Credential => "credential",
            ForbiddenCategory::Unrecognized => "unrecognized",
        }
    }
}

/// 탐지 하나. 찾은 문자열은 담지 않습니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Finding {
    /// 1부터 센 줄 번호(0은 파일 전체).
    pub line: usize,
    /// 범주.
    pub category: ForbiddenCategory,
    /// 규칙 이름.
    pub rule: &'static str,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}번째 줄: {} ({})",
            self.line,
            self.category.name(),
            self.rule
        )
    }
}

/// 검사 결과.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanReport {
    /// 탐지(줄·범주·규칙 순, 중복 없음).
    pub findings: Vec<Finding>,
}

impl ScanReport {
    /// 탐지가 없는지.
    pub fn is_clean(&self) -> bool {
        self.findings.is_empty()
    }

    /// 탐지된 범주.
    pub fn categories(&self) -> BTreeSet<ForbiddenCategory> {
        self.findings.iter().map(|f| f.category).collect()
    }
}

/// 문맥 값 최소 길이(bytes).
pub const MIN_CONTEXT_VALUE_BYTES: usize = 4;

/// 앱이 아는 금지 값. 값은 비교에만 쓰고 결과에 넣지 않습니다.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ScanContext {
    values: Vec<(ForbiddenCategory, String)>,
}

impl fmt::Debug for ScanContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 값은 출력하지 않습니다.
        f.debug_struct("ScanContext")
            .field("values", &self.values.len())
            .finish()
    }
}

impl ScanContext {
    /// 빈 문맥.
    pub fn new() -> ScanContext {
        ScanContext::default()
    }

    /// 금지 값을 더합니다. 비교할 수 없는 값(짧거나 schema 어휘)은 더하지 않고 `false`를 돌려줍니다.
    pub fn add(&mut self, category: ForbiddenCategory, value: &str) -> bool {
        let value = value.trim();
        if value.len() < MIN_CONTEXT_VALUE_BYTES || is_public_vocabulary(value) {
            return false;
        }
        self.values.push((category, value.to_ascii_lowercase()));
        true
    }

    /// builder 형식의 [`Self::add`].
    pub fn with(mut self, category: ForbiddenCategory, value: &str) -> ScanContext {
        self.add(category, value);
        self
    }

    /// 비교하는 값 수.
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// 비교하는 값이 없는지.
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

/// 번들 schema 어휘(정렬, 한 번만 만듭니다).
fn bundle_vocabulary() -> &'static [&'static str] {
    static VOCABULARY: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    VOCABULARY.get_or_init(|| schema_vocabulary(&BUNDLE_SCHEMAS))
}

/// schema 어휘, 형식 이름, 정수·version처럼 번들에 정상으로 나오는 값인지.
fn is_public_vocabulary(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower == BUNDLE_HEADER
        || lower == STORE_HEADER
        || bundle_vocabulary().binary_search(&lower.as_str()).is_ok()
        || parse_value(FieldType::OptU64, &lower).is_some()
        || parse_value(FieldType::Version, &lower).is_some()
}

/// 줄의 `[start, end)` 구간이 공개 조각 하나 안에 들어 있는지.
///
/// 조각은 형식 이름 줄이면 줄 전체이고, 그 밖에는 공백과 `=`로 나눈 token입니다. 공개 조각은 schema 어휘,
/// 형식 이름, 정수·`none`·version입니다. 문맥 값이 `uptime_ms` 안의 `time`, `renderer_error` 안의 `error`,
/// 형식 이름 안의 `stellar`처럼 공개 조각의 일부로만 나오면 프로젝트 값이 아니라 schema 어휘이므로 탐지하지
/// 않습니다. 공개 조각 밖으로 걸치거나 공개가 아닌 조각에 나오면 탐지합니다.
fn within_public_piece(lower: &str, start: usize, end: usize) -> bool {
    if lower == BUNDLE_HEADER || lower == STORE_HEADER {
        return true;
    }
    let mut piece_start = 0;
    for piece in lower.split([' ', '=']) {
        let piece_end = piece_start + piece.len();
        if start >= piece_start && end <= piece_end {
            return is_public_vocabulary(piece);
        }
        piece_start = piece_end + 1;
    }
    false
}

/// 문맥 값이 공개 조각 밖에 나오는지.
fn context_value_appears(lower: &str, value: &str) -> bool {
    lower
        .match_indices(value)
        .any(|(start, found)| !within_public_piece(lower, start, start + found.len()))
}

const PATH_PREFIXES: [&str; 12] = [
    "/users/",
    "/home/",
    "/volumes/",
    "/private/",
    "/var/",
    "/tmp/",
    "/opt/",
    "/library/",
    "/applications/",
    "~/",
    "file:",
    "\\\\",
];

const FILE_EXTENSIONS: [&str; 16] = [
    "stellar", "stl", "png", "jpg", "jpeg", "svg", "pdf", "json", "yaml", "yml", "md", "txt",
    "sketch", "fig", "ttf", "otf",
];

const BRANCH_MARKERS: [&str; 9] = [
    "refs/heads/",
    "refs/remotes/",
    "refs/tags/",
    "origin/",
    "upstream/",
    "feature/",
    "bugfix/",
    "hotfix/",
    "release/",
];

const TERMINAL_MARKERS: [&str; 22] = [
    "$ ", "% ", "# ", "❯", "#!", "/bin/", "bash", "zsh", "sudo ", "&&", "||", "| ", "2>&1", "$(",
    "`", "terminal", "pty", "tty", "stdin", "stdout", "stderr", "shell",
];

const MCP_MARKERS: [&str; 12] = [
    "jsonrpc",
    "\"method\"",
    "\"params\"",
    "\"result\"",
    "\"role\"",
    "tools/call",
    "tools/list",
    "resources/read",
    "prompts/get",
    "mcp",
    "agent",
    "transcript",
];

const CREDENTIAL_MARKERS: [&str; 14] = [
    "bearer ",
    "sk-",
    "ghp_",
    "gho_",
    "github_pat_",
    "xoxb-",
    "akia",
    "password",
    "passwd",
    "secret",
    "api_key",
    "apikey",
    "token=",
    "-----begin",
];

fn has_any(lower: &str, markers: &[&str]) -> bool {
    markers.iter().any(|marker| lower.contains(marker))
}

/// 영숫자 덩어리 중 commit hash처럼 보이는 것이 있는지.
fn has_commit_like_run(line: &str) -> bool {
    line.split(|c: char| !c.is_ascii_alphanumeric()).any(|run| {
        let all_hex = !run.is_empty() && run.bytes().all(|b| b.is_ascii_hexdigit());
        let digits = run.bytes().filter(u8::is_ascii_digit).count();
        let letters = run.len() - digits;
        all_hex && ((7..=64).contains(&run.len()) && digits > 0 && letters > 0 || digits >= 21)
    })
}

/// `user@host:` 같은 scp 형식 원격인지.
fn has_scp_remote(line: &str) -> bool {
    line.match_indices('@').any(|(at, _)| {
        let host: String = line[at + 1..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
            .collect();
        !host.is_empty() && line[at + 1 + host.len()..].starts_with(':')
    })
}

/// `a@b` 형식(계정 식별)인지.
fn has_account_like(line: &str) -> bool {
    let bytes = line.as_bytes();
    line.match_indices('@').any(|(at, _)| {
        at > 0
            && bytes[at - 1].is_ascii_alphanumeric()
            && bytes.get(at + 1).is_some_and(u8::is_ascii_alphanumeric)
    })
}

fn has_file_extension(line: &str) -> bool {
    line.split(|c: char| c.is_whitespace() || c == '=')
        .any(|token| {
            token.rsplit_once('.').is_some_and(|(stem, ext)| {
                !stem.is_empty() && FILE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str())
            })
        })
}

fn has_windows_drive(line: &str) -> bool {
    let bytes = line.as_bytes();
    bytes
        .windows(3)
        .any(|w| w[0].is_ascii_alphabetic() && w[1] == b':' && (w[2] == b'\\' || w[2] == b'/'))
}

/// 내용 규칙 하나: (규칙 이름, 범주, 검사).
type Rule = (&'static str, ForbiddenCategory, fn(&str, &str) -> bool);

const RULES: [Rule; 19] = [
    (
        "control_char",
        ForbiddenCategory::TerminalPayload,
        |l, _| l.chars().any(char::is_control),
    ),
    (
        "terminal_marker",
        ForbiddenCategory::TerminalPayload,
        |_, lower| has_any(lower, &TERMINAL_MARKERS),
    ),
    ("mcp_marker", ForbiddenCategory::McpPayload, |_, lower| {
        has_any(lower, &MCP_MARKERS)
    }),
    ("json_like", ForbiddenCategory::McpPayload, |l, _| {
        l.contains('{') || l.contains('}') || l.contains('[') || l.contains(']')
    }),
    (
        "credential_marker",
        ForbiddenCategory::Credential,
        |_, lower| has_any(lower, &CREDENTIAL_MARKERS),
    ),
    ("account_like", ForbiddenCategory::Credential, |l, _| {
        has_account_like(l)
    }),
    ("url_scheme", ForbiddenCategory::GitUrl, |l, _| {
        l.contains("://")
    }),
    ("scp_remote", ForbiddenCategory::GitUrl, |l, _| {
        has_scp_remote(l)
    }),
    ("git_suffix", ForbiddenCategory::GitUrl, |_, lower| {
        lower.contains(".git ") || lower.ends_with(".git") || lower.contains(".git/")
    }),
    ("branch_marker", ForbiddenCategory::GitBranch, |l, lower| {
        has_any(lower, &BRANCH_MARKERS) || l.contains("HEAD")
    }),
    ("commit_hash", ForbiddenCategory::GitCommit, |l, _| {
        has_commit_like_run(l)
    }),
    ("path_prefix", ForbiddenCategory::ProjectPath, |_, lower| {
        has_any(lower, &PATH_PREFIXES)
    }),
    ("windows_drive", ForbiddenCategory::ProjectPath, |l, _| {
        has_windows_drive(l)
    }),
    ("path_separator", ForbiddenCategory::ProjectPath, |l, _| {
        l.contains('/') || l.contains('\\')
    }),
    ("file_extension", ForbiddenCategory::ProjectPath, |l, _| {
        has_file_extension(l)
    }),
    ("non_ascii", ForbiddenCategory::ProjectText, |l, _| {
        !l.is_ascii()
    }),
    ("quote", ForbiddenCategory::ProjectText, |l, _| {
        l.contains('"') || l.contains('\'')
    }),
    ("uppercase", ForbiddenCategory::ProjectText, |l, _| {
        l.bytes().any(|b| b.is_ascii_uppercase())
    }),
    ("punctuation", ForbiddenCategory::ProjectText, |l, _| {
        l.chars()
            .any(|c| matches!(c, ',' | '!' | '?' | ';' | '(' | ')' | '<' | '>' | '*'))
    }),
];

/// 모든 내용 규칙 이름(문서·CLI 표시용).
pub fn rule_names() -> Vec<&'static str> {
    RULES.iter().map(|(name, _, _)| *name).collect()
}

fn scan_line(line_no: usize, line: &str, ctx: &ScanContext, out: &mut BTreeSet<Finding>) {
    let lower = line.to_ascii_lowercase();
    for (rule, category, check) in RULES {
        if check(line, &lower) {
            out.insert(Finding {
                line: line_no,
                category,
                rule,
            });
        }
    }
    for (category, value) in &ctx.values {
        if context_value_appears(&lower, value) {
            out.insert(Finding {
                line: line_no,
                category: *category,
                rule: "context_value",
            });
        }
    }
}

fn scan_content(bytes: &[u8], ctx: &ScanContext, out: &mut BTreeSet<Finding>) -> Vec<String> {
    let mut lines = Vec::new();
    for (index, raw) in bytes.split(|b| *b == b'\n').enumerate() {
        let line_no = index + 1;
        let line = match std::str::from_utf8(raw) {
            Ok(text) => text.to_owned(),
            Err(_) => {
                out.insert(Finding {
                    line: line_no,
                    category: ForbiddenCategory::ProjectText,
                    rule: "non_utf8",
                });
                String::from_utf8_lossy(raw).into_owned()
            }
        };
        scan_line(line_no, &line, ctx, out);
        lines.push(line);
    }
    lines
}

fn too_large() -> ScanReport {
    ScanReport {
        findings: vec![Finding {
            line: 0,
            category: ForbiddenCategory::Unrecognized,
            rule: "too_large",
        }],
    }
}

/// 임의 진단 text를 내용 규칙과 문맥 값으로 검사합니다(구조 검사 없음).
pub fn scan_text(bytes: &[u8], ctx: &ScanContext) -> ScanReport {
    if bytes.len() > MAX_DIAGNOSTIC_BYTES {
        return too_large();
    }
    let mut out = BTreeSet::new();
    scan_content(bytes, ctx, &mut out);
    ScanReport {
        findings: out.into_iter().collect(),
    }
}

/// 진단 번들을 내용 규칙, 문맥 값, 구조 검사로 검사합니다.
pub fn scan_bundle(bytes: &[u8], ctx: &ScanContext) -> ScanReport {
    if bytes.len() > MAX_DIAGNOSTIC_BYTES {
        return too_large();
    }
    let mut out = BTreeSet::new();
    let lines = scan_content(bytes, ctx, &mut out);
    check_structure(&lines, &mut out);
    if out.is_empty() {
        // 줄마다 맞아도 순서·중복·개수 규칙(정규형)을 어기면 그 줄을 알립니다.
        if let Err(e) = decode_bundle(bytes) {
            let line = match e {
                StoreError::Line(line) => line.line,
                _ => 0,
            };
            out.insert(Finding {
                line,
                category: ForbiddenCategory::Unrecognized,
                rule: "layout",
            });
        }
    }
    ScanReport {
        findings: out.into_iter().collect(),
    }
}

fn unrecognized(out: &mut BTreeSet<Finding>, line: usize, rule: &'static str) {
    out.insert(Finding {
        line,
        category: ForbiddenCategory::Unrecognized,
        rule,
    });
}

/// 줄마다 자리에 맞는 schema로 봅니다. 첫 오류에서 멈추지 않고 모든 줄을 봅니다.
fn check_structure(lines: &[String], out: &mut BTreeSet<Finding>) {
    // 파일은 줄바꿈으로 끝나므로 마지막 조각은 비어 있어야 합니다.
    let Some((last, lines)) = lines.split_last() else {
        return;
    };
    if !last.is_empty() {
        unrecognized(out, lines.len() + 1, "final_newline");
    }
    let count = lines.len();
    for (index, line) in lines.iter().enumerate() {
        let line_no = index + 1;
        let ok = match line_no {
            1 => line == BUNDLE_HEADER,
            2 => BundleEnvironment::from_line(line, line_no).is_ok(),
            3 => decode_line(&[&META_SCHEMA], line, line_no).is_ok(),
            n if n == count && n > 3 => {
                matches!(decode_line(&[&END_SCHEMA], line, line_no),
                    Ok((_, values)) if values[0] == FieldValue::Int((count - 4) as u64))
            }
            _ => DiagnosticRecord::from_line(line, line_no).is_ok(),
        };
        if !ok {
            unrecognized(
                out,
                line_no,
                match line_no {
                    1 => "header",
                    2 => "env",
                    3 => "meta",
                    n if n == count => "end",
                    _ => "record",
                },
            );
        }
    }
    if count < 4 {
        unrecognized(out, count + 1, "truncated");
    }
}
