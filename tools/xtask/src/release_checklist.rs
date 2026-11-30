//! `cargo xtask release-checklist` — 초기 릴리스 수용 기준 체크리스트 생성 (XVI.11.9, ADR-0144 결정 7·8).
//!
//! ```text
//! cargo xtask release-checklist [--check]
//! ```
//!
//! - 항목: 아키텍처 §41(`docs/PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.md`)의 소제목과 목록을 그대로 읽습니다.
//! - 증빙: `docs/release/acceptance-evidence.yaml`이 항목마다 테스트 artifact, 수동 절차(owner·증거·절차), 보류 결정을
//!   연결합니다. 링크는 실제로 있어야 합니다(`경로::함수`는 그 파일의 `#[ignore]`가 아닌 `#[test]`
//!   함수, `경로`는 파일). 테스트 링크·수동 증거·보류 결정 경로는 모두 저장소 root 기준 상대 경로이고, 보류
//!   결정은 ADR(`docs/adr/ADR-*`) 파일입니다.
//! - 연결 행: 계획서 행 ID를 적고 원장(`planning/task-status.yaml`)에 있는지 확인합니다. 없는 행 ID는 위반입니다.
//!   원장 상태는 통합 때마다 바뀌므로 결과물에 넣지 않고, verified가 아닌 행을 표준 출력에 씁니다.
//! - 출력: `docs/release/initial-release-checklist.md`(생성 결과물). `--check`면 쓰지 않고 최신인지 확인합니다.
//! - 판정: §41 항목이 모두 연결되고(빠진 항목·없는 항목 0), 링크가 모두 유효하고, 미증빙 항목이 0이어야 통과입니다.
//!
//! 종료 코드: 0 통과, 65 위반(미증빙·낡은 결과물 포함), 64 입력 오류, 70 내부 오류.

use std::collections::BTreeMap;
use std::path::Path;

use stellar_project::yaml::{load_restricted, YamlValue};

use crate::task_status::decode::decode_collection;

/// 아키텍처 문서(저장소 root 기준).
pub const ARCHITECTURE: &str = "docs/PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.md";

/// 수용 기준 절 제목 접두어.
pub const SECTION_PREFIX: &str = "## 41. ";

/// 증빙 연결(저장소 root 기준).
pub const EVIDENCE_PATH: &str = "docs/release/acceptance-evidence.yaml";

/// 생성 결과물(저장소 root 기준).
pub const CHECKLIST_PATH: &str = "docs/release/initial-release-checklist.md";

/// 원장(저장소 root 기준).
pub const LEDGER_PATH: &str = "planning/task-status.yaml";

/// 테스트 실행 환경 토큰.
pub const ENVIRONMENTS: [&str; 3] = ["DEV-MAC", "CI-MAC", "REF-MAC"];

/// §41 항목 하나.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Criterion {
    pub group: String,
    pub item: String,
}

/// 수동 확인 절차.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manual {
    pub owner: String,
    pub evidence: String,
    pub procedure: String,
}

/// 보류 결정.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deferred {
    pub decision: String,
    pub reason: String,
}

/// 항목의 증빙 연결.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    pub criterion: Criterion,
    pub rows: Vec<String>,
    pub environment: String,
    pub tests: Vec<String>,
    pub manual: Option<Manual>,
    pub deferred: Option<Deferred>,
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

/// 아키텍처 문서에서 §41 항목을 순서대로 읽습니다.
pub fn parse_criteria(architecture: &str) -> Vec<Criterion> {
    let mut out = Vec::new();
    let mut inside = false;
    let mut group = String::new();
    for line in architecture.lines() {
        if line.starts_with("## ") {
            inside = line.starts_with(SECTION_PREFIX);
            continue;
        }
        if !inside {
            continue;
        }
        if let Some(title) = line.strip_prefix("### ") {
            group = title.trim().to_owned();
        } else if let Some(item) = line.strip_prefix("- ") {
            if !group.is_empty() {
                out.push(Criterion {
                    group: group.clone(),
                    item: item.trim().to_owned(),
                });
            }
        }
    }
    out
}

fn scalar(value: &YamlValue, key: &str, at: &str) -> Result<String, Violation> {
    match value.get(key) {
        Some(YamlValue::Scalar(s)) if !s.trim().is_empty() => Ok(s.clone()),
        Some(YamlValue::Scalar(_)) => Err(violation(
            "evidence-format",
            format!("{at}.{key}: 비어 있습니다"),
        )),
        Some(_) => Err(violation(
            "evidence-format",
            format!("{at}.{key}: 스칼라여야 합니다"),
        )),
        None => Err(violation(
            "evidence-format",
            format!("{at}.{key}: 필수 키입니다"),
        )),
    }
}

fn list(value: &YamlValue, key: &str, at: &str) -> Result<Vec<String>, Violation> {
    match value.get(key) {
        None => Ok(Vec::new()),
        Some(YamlValue::Sequence(items)) => items
            .iter()
            .map(|item| {
                item.as_scalar().map(str::to_owned).ok_or_else(|| {
                    violation(
                        "evidence-format",
                        format!("{at}.{key}: 스칼라 목록이어야 합니다"),
                    )
                })
            })
            .collect(),
        Some(_) => Err(violation(
            "evidence-format",
            format!("{at}.{key}: 목록이어야 합니다"),
        )),
    }
}

fn closed_keys(value: &YamlValue, keys: &[&str], at: &str) -> Result<(), Violation> {
    let Some(pairs) = value.as_mapping() else {
        return Err(violation(
            "evidence-format",
            format!("{at}: mapping이어야 합니다"),
        ));
    };
    for (key, _) in pairs {
        let name = key.as_scalar().unwrap_or("");
        if !keys.contains(&name) {
            return Err(violation(
                "evidence-format",
                format!("{at}: 알 수 없는 키 `{name}`"),
            ));
        }
    }
    Ok(())
}

/// 증빙 연결 파일을 읽습니다.
pub fn parse_evidence(text: &str) -> Result<Vec<Evidence>, Violation> {
    let root = load_restricted(text)
        .map_err(|e| violation("evidence-format", format!("제한 YAML loader: {e}")))?;
    closed_keys(&root, &["schema_version", "items"], "<root>")?;
    if scalar(&root, "schema_version", "<root>")? != "1" {
        return Err(violation("evidence-format", "지원하지 않는 schema_version"));
    }
    let Some(YamlValue::Sequence(items)) = root.get("items") else {
        return Err(violation("evidence-format", "items 목록이 없습니다"));
    };
    let mut out = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let at = format!("items[{index}]");
        closed_keys(
            item,
            &[
                "group",
                "item",
                "rows",
                "environment",
                "tests",
                "manual",
                "deferred",
            ],
            &at,
        )?;
        let manual = match item.get("manual") {
            None => None,
            Some(value) => {
                let m_at = format!("{at}.manual");
                closed_keys(value, &["owner", "evidence", "procedure"], &m_at)?;
                Some(Manual {
                    owner: scalar(value, "owner", &m_at)?,
                    evidence: scalar(value, "evidence", &m_at)?,
                    procedure: scalar(value, "procedure", &m_at)?,
                })
            }
        };
        let deferred = match item.get("deferred") {
            None => None,
            Some(value) => {
                let d_at = format!("{at}.deferred");
                closed_keys(value, &["decision", "reason"], &d_at)?;
                Some(Deferred {
                    decision: scalar(value, "decision", &d_at)?,
                    reason: scalar(value, "reason", &d_at)?,
                })
            }
        };
        out.push(Evidence {
            criterion: Criterion {
                group: scalar(item, "group", &at)?,
                item: scalar(item, "item", &at)?,
            },
            rows: list(item, "rows", &at)?,
            environment: scalar(item, "environment", &at)?,
            tests: list(item, "tests", &at)?,
            manual,
            deferred,
        });
    }
    Ok(out)
}

/// 보류 결정 경로 접두어(ADR).
pub const ADR_PREFIX: &str = "docs/adr/ADR-";

/// 저장소 root 기준 상대 경로(`..`·절대 경로 없음)이고 파일이 있는지.
fn repo_file(repo_root: &Path, path: &str) -> bool {
    crate::conformance::corpus::is_contained_relative(path) && repo_root.join(path).is_file()
}

/// 테스트 artifact 링크가 유효한지(`경로::함수`는 `#[test]` 함수, `경로`는 파일).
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
    let Some(function) = function else {
        return Ok(());
    };
    let text = std::fs::read_to_string(&full).map_err(|e| format!("`{link}`: {e}"))?;
    let lines: Vec<&str> = text.lines().collect();
    let needle = format!("fn {function}(");
    // 함수 바로 위에 이어진 속성·주석 줄. `#[ignore]` 시험은 기본 시험 실행에서 돌지 않으므로 증빙이 아닙니다.
    let attributes = |i: usize| {
        lines[..i]
            .iter()
            .rev()
            .map(|l| l.trim())
            .take_while(|l| l.starts_with("#[") || l.starts_with("//"))
            .collect::<Vec<_>>()
    };
    let mut ignored = false;
    for (i, line) in lines.iter().enumerate() {
        if !line.trim_start().starts_with(&needle) {
            continue;
        }
        let attributes = attributes(i);
        if !attributes.contains(&"#[test]") {
            continue;
        }
        if attributes.iter().any(|l| l.starts_with("#[ignore")) {
            ignored = true;
            continue;
        }
        return Ok(());
    }
    if ignored {
        Err(format!(
            "`{link}`: #[ignore] 시험은 기본 시험 실행에서 돌지 않아 증빙이 아닙니다"
        ))
    } else {
        Err(format!(
            "`{link}`: 그 파일에 #[test] 함수 `{function}`이 없습니다"
        ))
    }
}

/// 항목 판정.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Proof {
    /// 유효한 테스트 artifact가 있음(수동 절차가 함께 있을 수 있음).
    Automated,
    /// 수동 절차만 있음.
    Manual,
    /// 보류 결정.
    Deferred,
    /// 증빙 없음.
    Unproven,
}

impl Proof {
    fn label(&self) -> &'static str {
        match self {
            Proof::Automated => "자동",
            Proof::Manual => "수동",
            Proof::Deferred => "보류",
            Proof::Unproven => "미증빙",
        }
    }
}

/// 체크리스트 한 줄.
#[derive(Debug, Clone)]
pub struct Line {
    pub evidence: Evidence,
    pub proof: Proof,
    /// 행 ID → 원장 상태(없는 행은 `None`).
    pub rows: Vec<(String, Option<String>)>,
}

/// 생성 결과.
#[derive(Debug, Clone, Default)]
pub struct Checklist {
    pub lines: Vec<Line>,
    pub violations: Vec<Violation>,
}

impl Checklist {
    /// 미증빙 항목 수.
    pub fn unproven(&self) -> usize {
        self.lines
            .iter()
            .filter(|l| l.proof == Proof::Unproven)
            .count()
    }
}

/// 원장에서 행 ID → 상태 토큰.
pub fn ledger_states(ledger: &str) -> Result<BTreeMap<String, String>, String> {
    let value = crate::yaml::restricted_loader::load_restricted(ledger)
        .map_err(|e| format!("원장 loader: {}", e.kind.code()))?;
    let records = decode_collection(&value).map_err(|e| format!("원장 decode: {}", e.code))?;
    Ok(records
        .into_iter()
        .map(|r| (r.id, r.status.as_str().to_owned()))
        .collect())
}

/// 체크리스트를 만듭니다.
pub fn build_checklist(
    repo_root: &Path,
    criteria: &[Criterion],
    evidence: Vec<Evidence>,
    ledger: &BTreeMap<String, String>,
) -> Checklist {
    let mut violations = Vec::new();
    let mut by_criterion: BTreeMap<Criterion, Evidence> = BTreeMap::new();
    for entry in evidence {
        if !criteria.contains(&entry.criterion) {
            violations.push(violation(
                "unknown-criterion",
                format!(
                    "§41에 없는 항목입니다: {} / {}",
                    entry.criterion.group, entry.criterion.item
                ),
            ));
            continue;
        }
        if by_criterion.contains_key(&entry.criterion) {
            violations.push(violation(
                "duplicate-criterion",
                format!(
                    "항목이 두 번 연결되었습니다: {} / {}",
                    entry.criterion.group, entry.criterion.item
                ),
            ));
            continue;
        }
        by_criterion.insert(entry.criterion.clone(), entry);
    }
    let mut lines = Vec::new();
    for criterion in criteria {
        let Some(entry) = by_criterion.remove(criterion) else {
            violations.push(violation(
                "unproven",
                format!(
                    "증빙이 연결되지 않은 항목: {} / {}",
                    criterion.group, criterion.item
                ),
            ));
            lines.push(Line {
                evidence: Evidence {
                    criterion: criterion.clone(),
                    rows: Vec::new(),
                    environment: String::new(),
                    tests: Vec::new(),
                    manual: None,
                    deferred: None,
                },
                proof: Proof::Unproven,
                rows: Vec::new(),
            });
            continue;
        };
        let label = format!("{} / {}", criterion.group, criterion.item);
        if !ENVIRONMENTS.contains(&entry.environment.as_str()) {
            violations.push(violation(
                "evidence-format",
                format!("{label}: 알 수 없는 환경 `{}`", entry.environment),
            ));
        }
        let mut valid_tests = 0;
        for link in &entry.tests {
            match check_test_link(repo_root, link) {
                Ok(()) => valid_tests += 1,
                Err(e) => violations.push(violation("broken-link", format!("{label}: {e}"))),
            }
        }
        // 수동 증거와 보류 결정도 테스트 링크처럼 저장소 안 상대 경로의 파일이어야 합니다(절대 경로·`..` 거부).
        // 보류 결정은 ADR(`docs/adr/ADR-*`)입니다.
        let manual_ok = entry.manual.as_ref().is_some_and(|m| {
            let exists = repo_file(repo_root, &m.evidence);
            if !exists {
                violations.push(violation(
                    "broken-link",
                    format!(
                        "{label}: 수동 확인 증거 `{}`가 저장소 안 파일이 아닙니다",
                        m.evidence
                    ),
                ));
            }
            exists
        });
        let deferred_ok = entry.deferred.as_ref().is_some_and(|d| {
            let exists = d.decision.starts_with(ADR_PREFIX) && repo_file(repo_root, &d.decision);
            if !exists {
                violations.push(violation(
                    "broken-link",
                    format!(
                        "{label}: 보류 결정 `{}`가 저장소의 ADR 파일({ADR_PREFIX}*)이 아닙니다",
                        d.decision
                    ),
                ));
            }
            exists
        });
        if entry.deferred.is_some() && (!entry.tests.is_empty() || entry.manual.is_some()) {
            violations.push(violation(
                "evidence-format",
                format!("{label}: 보류 항목에는 테스트·수동 절차를 함께 쓰지 않습니다"),
            ));
        }
        let proof = if deferred_ok {
            Proof::Deferred
        } else if valid_tests > 0 && valid_tests == entry.tests.len() {
            Proof::Automated
        } else if entry.tests.is_empty() && manual_ok {
            Proof::Manual
        } else {
            Proof::Unproven
        };
        if proof == Proof::Unproven {
            violations.push(violation(
                "unproven",
                format!("증빙이 유효하지 않은 항목: {label}"),
            ));
        }
        let mut rows = Vec::new();
        for row in &entry.rows {
            let state = ledger.get(row).cloned();
            if state.is_none() {
                violations.push(violation(
                    "unknown-row",
                    format!("{label}: 원장에 없는 행 `{row}`"),
                ));
            }
            rows.push((row.clone(), state));
        }
        if entry.rows.is_empty() {
            violations.push(violation(
                "evidence-format",
                format!("{label}: 구현 행(rows)이 없습니다"),
            ));
        }
        lines.push(Line {
            evidence: entry,
            proof,
            rows,
        });
    }
    Checklist { lines, violations }
}

fn link_markdown(link: &str) -> String {
    let path = link.split_once("::").map_or(link, |(p, _)| p);
    format!("[`{link}`](../../{path})")
}

/// 체크리스트 Markdown(생성 결과물).
pub fn render_markdown(checklist: &Checklist) -> String {
    let mut out = String::new();
    out.push_str("# 초기 릴리스 수용 기준 체크리스트\n\n");
    out.push_str(
        "- 생성 결과물입니다. 직접 고치지 않습니다. 원본은 아키텍처 §41(항목)과 \
         [`acceptance-evidence.yaml`](acceptance-evidence.yaml)(증빙 연결)이고 `cargo xtask release-checklist`로 \
         다시 만듭니다(XVI.11.9, ADR-0144).\n",
    );
    out.push_str(
        "- 증빙 종류: 자동(테스트 artifact 링크가 모두 유효), 수동(owner·증거·절차), 보류(ADR 결정), 미증빙(연결 없음 \
         또는 링크 무효).\n",
    );
    out.push_str(
        "- 연결 행은 그 항목을 구현한 계획서 행이고 모두 원장(`planning/task-status.yaml`)에 있습니다. 행 상태는 원장이 \
         기준이며 `cargo xtask release-checklist`가 verified가 아닌 행을 출력합니다. 이 체크리스트는 증빙 연결을 \
         확인하며, 테스트 통과와 기준 장비 실행 판정은 G8 release report(XVI.11.7)가 합니다.\n\n",
    );
    let count = |p: Proof| checklist.lines.iter().filter(|l| l.proof == p).count();
    out.push_str("## 요약\n\n");
    out.push_str("| 항목 | 자동 | 수동 | 보류 | 미증빙 |\n|---:|---:|---:|---:|---:|\n");
    out.push_str(&format!(
        "| {} | {} | {} | {} | {} |\n\n",
        checklist.lines.len(),
        count(Proof::Automated),
        count(Proof::Manual),
        count(Proof::Deferred),
        count(Proof::Unproven)
    ));
    let mut group = String::new();
    for (index, line) in checklist.lines.iter().enumerate() {
        let criterion = &line.evidence.criterion;
        if criterion.group != group {
            group = criterion.group.clone();
            out.push_str(&format!("## {group}\n\n"));
            out.push_str(
                "| 항목 | 증빙 | 테스트 artifact | 연결 행 | 환경 |\n|---|---|---|---|---|\n",
            );
        }
        let mut proof = line.proof.label().to_owned();
        let mut artifacts: Vec<String> = line
            .evidence
            .tests
            .iter()
            .map(|t| link_markdown(t))
            .collect();
        if let Some(manual) = &line.evidence.manual {
            if line.proof == Proof::Automated {
                proof.push_str(" + 수동");
            }
            artifacts.push(format!(
                "수동: owner `{}`, 증거 [`{}`](../../{}), 절차: {}",
                manual.owner, manual.evidence, manual.evidence, manual.procedure
            ));
        }
        if let Some(deferred) = &line.evidence.deferred {
            artifacts.push(format!(
                "보류: [`{}`](../../{}) — {}",
                deferred.decision, deferred.decision, deferred.reason
            ));
        }
        // 행 상태는 원장이 바뀔 때마다 달라지므로 결과물에 넣지 않습니다(CLI 출력에만 씀).
        let rows: Vec<String> = line.rows.iter().map(|(id, _)| id.clone()).collect();
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} |\n",
            criterion.item.replace('|', "\\|"),
            proof,
            artifacts.join(" · "),
            rows.join(", "),
            line.evidence.environment
        ));
        let next_group = checklist
            .lines
            .get(index + 1)
            .map(|l| l.evidence.criterion.group.as_str());
        if next_group.is_some_and(|next| next != group) {
            out.push('\n');
        }
    }
    out
}

/// 저장소에서 체크리스트를 만듭니다.
pub fn generate(repo_root: &Path) -> Result<(Checklist, String), String> {
    let read = |path: &str| {
        std::fs::read_to_string(repo_root.join(path)).map_err(|e| format!("{path}: {e}"))
    };
    let criteria = parse_criteria(&read(ARCHITECTURE)?);
    if criteria.is_empty() {
        return Err(format!("{ARCHITECTURE}: §41 항목을 찾지 못했습니다"));
    }
    let evidence = parse_evidence(&read(EVIDENCE_PATH)?).map_err(|v| v.to_string())?;
    let ledger = ledger_states(&read(LEDGER_PATH)?)?;
    let checklist = build_checklist(repo_root, &criteria, evidence, &ledger);
    let markdown = render_markdown(&checklist);
    Ok((checklist, markdown))
}

/// CLI 실행.
pub fn run_cli(args: &[String], repo_root: &Path) -> Result<(), (i32, String)> {
    let check = match args {
        [] => false,
        [flag] if flag == "--check" => true,
        _ => {
            return Err((
                64,
                "사용법: cargo xtask release-checklist [--check]".to_owned(),
            ))
        }
    };
    let (checklist, markdown) = generate(repo_root).map_err(|e| (70, e))?;
    let mut violations = checklist.violations.clone();
    let target = repo_root.join(CHECKLIST_PATH);
    if check {
        let current = std::fs::read_to_string(&target).unwrap_or_default();
        if current != markdown {
            violations.push(violation(
                "stale-checklist",
                format!("{CHECKLIST_PATH}가 최신이 아닙니다(cargo xtask release-checklist로 다시 만듭니다)"),
            ));
        }
    } else {
        std::fs::write(&target, &markdown).map_err(|e| (70, format!("{CHECKLIST_PATH}: {e}")))?;
    }
    let mut open_rows: Vec<String> = checklist
        .lines
        .iter()
        .flat_map(|l| &l.rows)
        .filter(|(_, state)| state.as_deref() != Some("verified"))
        .map(|(id, state)| format!("{id}({})", state.as_deref().unwrap_or("없음")))
        .collect();
    open_rows.sort();
    open_rows.dedup();
    println!(
        "초기 릴리스 수용 기준 {}개: 미증빙 {}",
        checklist.lines.len(),
        checklist.unproven()
    );
    println!(
        "verified가 아닌 연결 행 {}개: {}",
        open_rows.len(),
        open_rows.join(", ")
    );
    if violations.is_empty() {
        Ok(())
    } else {
        for v in &violations {
            eprintln!("{v}");
        }
        Err((65, format!("release checklist 위반 {}건", violations.len())))
    }
}

#[cfg(test)]
mod tests;
