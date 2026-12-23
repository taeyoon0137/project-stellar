//! `stellar` 명령의 AI 무관성 inventory (XXIV.4.7, ADR-0005 §1·§8, ADR-0085 결정 10).
//!
//! L1 headless 도구 `stellar`(package `stellar-cli`)는 AI·MCP·모델·에이전트와 무관해야 합니다.
//!
//! - **명령 inventory**: `stellar --help` 출력 golden(`tools/stellar-cli/tests/fixtures/help.txt`, CLI test가 실제
//!   도움말과 byte 비교)의 `명령:` 절 명령 이름에 AI 관련 낱말이 없습니다.
//! - **전이 도달 금지**: `stellar-cli`가 직접·전이로 도달하는 workspace crate 이름에 AI 관련 낱말이 없습니다.
//!   이름에 그 낱말이 들어간 crate가 새로 생겨도 이 검사가 잡습니다(ADR-0005 §8 금지 목록은 이미 있는 crate만 셈).
//!
//! 낱말 판정은 이름을 `-`·`_`로 나눈 조각 단위입니다(`stellar-mcp-core`의 `mcp`). `email`·`maintain`처럼
//! 조각 안에 글자가 들어 있는 경우는 걸리지 않습니다.

use super::manifest::WorkspaceGraph;
use super::reach::reach_paths;
use super::GraphViolation;

/// AI·MCP·모델·에이전트 관련 이름 조각.
pub const AI_TERMS: [&str; 7] = ["ai", "mcp", "agent", "agents", "model", "models", "llm"];

/// 검사 대상 L1 package.
pub const CLI_PACKAGE: &str = "stellar-cli";

/// 도움말 golden 경로(저장소 기준).
pub const HELP_FIXTURE: &str = "tools/stellar-cli/tests/fixtures/help.txt";

/// 이름 조각 중 AI 관련 낱말.
pub fn ai_term(name: &str) -> Option<&'static str> {
    name.split(['-', '_']).find_map(|part| {
        AI_TERMS
            .iter()
            .copied()
            .find(|t| part.eq_ignore_ascii_case(t))
    })
}

/// 도움말 `명령:` 절의 명령 이름(들여쓰기 4칸 뒤 첫 낱말).
pub fn help_commands(help: &str) -> Vec<&str> {
    let mut commands = Vec::new();
    let mut inside = false;
    for line in help.lines() {
        if line == "명령:" {
            inside = true;
            continue;
        }
        if inside {
            if line.trim().is_empty() {
                break;
            }
            if let Some(name) = line
                .strip_prefix("    ")
                .and_then(|l| l.split_whitespace().next())
            {
                commands.push(name);
            }
        }
    }
    commands
}

/// 도움말 명령과 `stellar-cli` 도달 crate를 검사합니다(빈 Vec = 통과).
pub fn check_cli_ai_inventory(graph: &WorkspaceGraph, help: &str) -> Vec<GraphViolation> {
    let mut violations = Vec::new();
    let commands = help_commands(help);
    if commands.is_empty() {
        violations.push(GraphViolation::new(
            "cli-help-inventory",
            format!("{HELP_FIXTURE}에서 명령 목록을 읽지 못했습니다"),
        ));
    }
    for command in commands {
        if let Some(term) = ai_term(command) {
            violations.push(GraphViolation::new(
                "cli-ai-command",
                format!(
                    "`stellar {command}` 명령 이름에 AI 관련 낱말 `{term}`이 있습니다(XXIV.4.7)"
                ),
            ));
        }
    }
    for (target, path) in reach_paths(CLI_PACKAGE, &graph.edges) {
        if let Some(term) = ai_term(&target) {
            violations.push(GraphViolation::new(
                "cli-ai-reach",
                format!(
                    "`stellar`가 AI 관련 crate에 도달합니다: {} (낱말 `{term}`, XXIV.4.7)",
                    path.join(" -> ")
                ),
            ));
        }
    }
    violations
}
