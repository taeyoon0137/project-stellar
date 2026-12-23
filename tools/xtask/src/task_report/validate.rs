//! 작업 보고서 validator (I.2.15).
//!
//! # 검사 항목
//!
//! - 필수 절: 완료 보고서는 `docs/task-reports/TEMPLATE.md`(I.2.13)가 고정한 8개 절(WBS, 변경 파일,
//!   명령과 종료 코드, 환경과 증거, 테스트, 성능, 차이, 남은 위험), 차단 보고서는
//!   `docs/task-reports/BLOCKED_TEMPLATE.md`(I.2.14)의 6개 절이 있어야 합니다. 같은 `## ` 제목은
//!   두 번 나올 수 없습니다.
//! - WBS 일치: 머리 목록 또는 `## WBS` 절의 `WBS: <ID>`가 파일 이름의 ID와 같아야 합니다.
//! - 상태 줄: `- 상태:` 줄이 하나이고, 첫 상태 표기가 완료 보고서는 `[x]`·`[~]`, 차단 보고서는
//!   `[!]`입니다.
//! - 검증 환경: 완료 보고서의 환경 절에 검증 환경 코드(`DEV-MAC` 등)가 있어야 합니다.
//! - 명령 표: 완료 보고서의 명령 절에 `| 명령 | … |` 또는 `| 검사 | … |` 표(header·구분 줄·데이터
//!   줄)가 있고, header에 `결과` 또는 `종료 코드` 열이 있어야 합니다.
//! - placeholder: 목록 항목·`- 키: 값`의 값·표 셀이 template placeholder(`<WBS-ID>`,
//!   `` `<command>` `` 등) 하나뿐이면 안 됩니다. template을 복사만 한 보고서는 이 검사로 실패합니다.
//!
//! # 완료 보고서 절 별칭
//!
//! template 제목 외에, 실제 보고서 관례(예: `VI.9.5.md`)와 초기 보고서가 같은 기록에 쓰는 heading을
//! 절마다 별칭으로 인정합니다(전체 목록은 `COMPLETE_SECTIONS`). heading 뒤의 ` (...)` 한정어(예:
//! `` (`DEV-MAC`) ``)는 무시합니다.
//!
//! - WBS: `## WBS` 절 대신 제목 바로 아래 머리 목록의 `- WBS:` 줄.
//! - 변경 파일 `변경 파일 목록`, 환경과 증거 `필수 실행 환경`, 차이 `차이(작업 지시와 다른 점)`·
//!   `작업 지시와 다른 점`, 남은 위험 `남은 위험 / 한계`·`남은 위험 / 후속`·`남은 경고 수 / 한계`.
//! - 명령과 종료 코드: `실행한 명령 / 검증`·`실행한 명령`·`실행한 검증`·`실행한 명령과 결정론 검증`.
//! - 테스트·성능: `테스트 결과`·`남은 경고 수`(계획서 §1.2 규칙 11의 "테스트 결과와 남은 경고 수"),
//!   `성능 수치`. 명령과 검증 결과를 한 절에 담는 관례(`실행한 명령 / 검증`·`실행한 검증`·
//!   `실행한 명령과 결정론 검증`)를 쓰면 그 절이 테스트·성능 기록을 겸합니다.
//!
//! `남은 경고 수`는 경고 수 기록이므로 남은 위험 절로 인정하지 않습니다. 남은 위험 절이 관례가 되기
//! 전에 작성되어 그 절이 없는 초기 보고서는 `task_report::legacy`에 고정한 ID만 통과합니다.
//!
//! # 검사하지 않는 것
//!
//! 계획서 §1.2 규칙 11과 I.2.15 작업 행이 요구하는 기록 중 다음은 내용 형식을 검사하지 않습니다.
//! 기존 보고서 다수가 이 형식을 따르지 않아(예: `결과` 열만 있는 명령 표, `비0`·`—` 같은 종료 코드
//! 표기) 소급 강제하지 않았습니다.
//!
//! - 명령별 종료 코드: `결과` 열만 있는 명령 표도 통과하고, 종료 코드 값의 형식은 보지 않습니다.
//! - CI·LAB·REF 실행 URL과 artifact locator 형식, 성능 원시 결과 경로, 테스트 수·경고 수 값.
//!
//! 코드 펜스(```` ``` ````, `~~~`) 안의 줄은 heading·상태 줄·표로 세지 않습니다. 펜스의 열림·닫힘은
//! CommonMark 규칙(같은 문자, 여는 줄 이상 길이, 닫는 줄에는 정보 문자열 없음)으로 판정합니다.

use std::collections::HashSet;

use super::legacy::is_legacy_report_without_risk_section;
use crate::task_status::model::VerificationEnvironment;
use crate::task_status::wbs_id::WbsId;

/// 보고서 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportKind {
    Complete,
    Blocked,
}

/// 보고서 검증 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportError {
    pub code: &'static str,
    pub message: String,
}

impl ReportError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        ReportError {
            code,
            message: message.into(),
        }
    }
}

/// 보고서 한 절(`## ` heading)의 규칙.
struct SectionRule {
    /// template heading 제목(오류 메시지에 쓰는 이름).
    name: &'static str,
    /// 이 절로 인정하는 heading 제목(template 제목과 보고서 관례 별칭).
    accepted: &'static [&'static str],
    /// heading이 없을 때 이 절을 대신하는 기록.
    fallback: Fallback,
}

impl SectionRule {
    /// heading 제목이 이 절에 해당하는지 확인합니다.
    ///
    /// 허용 제목과 같거나, 허용 제목 뒤에 ` (...)` 한정어(예: `` (`DEV-MAC`) ``)가 붙은 경우입니다.
    fn matches(&self, title: &str) -> bool {
        self.accepted.iter().any(|accepted| {
            title == *accepted
                || title
                    .strip_prefix(accepted)
                    .and_then(|rest| rest.strip_prefix(" ("))
                    .is_some_and(|rest| rest.ends_with(')'))
        })
    }
}

/// heading이 없을 때 절을 대신하는 기록.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fallback {
    /// 대신하는 기록이 없습니다(heading 필수).
    None,
    /// 첫 `## ` heading 앞 머리 목록의 `- WBS:` 줄(보고서 관례).
    PreambleWbs,
    /// 명령과 검증 결과를 함께 담는 명령 절(`COMBINED_COMMANDS_SECTION`).
    CombinedCommands,
    /// 남은 위험 절이 관례가 되기 전의 초기 보고서(`task_report::legacy`에 고정한 ID).
    LegacyReport,
}

/// 완료 보고서 `WBS` 절(WBS·작업명·상태·선행 머리 목록).
const WBS_SECTION: SectionRule = SectionRule {
    name: "WBS",
    accepted: &["WBS"],
    fallback: Fallback::PreambleWbs,
};

/// 완료 보고서 `명령과 종료 코드` 절(명령·검증 표를 담는 절).
const COMMANDS_SECTION: SectionRule = SectionRule {
    name: "명령과 종료 코드",
    accepted: &[
        "명령과 종료 코드",
        "실행한 명령 / 검증",
        "실행한 명령",
        "실행한 검증",
        "실행한 명령과 결정론 검증",
    ],
    fallback: Fallback::None,
};

/// 명령과 검증 결과(테스트·성능 기록 포함)를 한 절에 담는 보고서 관례의 명령 절.
const COMBINED_COMMANDS_SECTION: SectionRule = SectionRule {
    name: "실행한 명령 / 검증",
    accepted: &[
        "실행한 명령 / 검증",
        "실행한 검증",
        "실행한 명령과 결정론 검증",
    ],
    fallback: Fallback::None,
};

/// 완료 보고서 `환경과 증거` 절(검증 환경 코드를 담는 절).
const ENVIRONMENT_SECTION: SectionRule = SectionRule {
    name: "환경과 증거",
    accepted: &["환경과 증거", "필수 실행 환경"],
    fallback: Fallback::None,
};

/// 완료 보고서 `남은 위험` 절. `남은 경고 수`(경고 수 기록)는 이 절로 인정하지 않습니다.
const RISK_SECTION: SectionRule = SectionRule {
    name: "남은 위험",
    accepted: &[
        "남은 위험",
        "남은 위험 / 한계",
        "남은 위험 / 후속",
        "남은 경고 수 / 한계",
    ],
    fallback: Fallback::LegacyReport,
};

/// 완료 보고서 절 규칙(`TEMPLATE.md` 순서, I.2.13).
const COMPLETE_SECTIONS: [SectionRule; 8] = [
    WBS_SECTION,
    SectionRule {
        name: "변경 파일",
        accepted: &["변경 파일", "변경 파일 목록"],
        fallback: Fallback::None,
    },
    COMMANDS_SECTION,
    ENVIRONMENT_SECTION,
    SectionRule {
        name: "테스트",
        accepted: &[
            "테스트",
            "테스트 결과",
            "남은 경고 수",
            "남은 경고 수 / 한계",
        ],
        fallback: Fallback::CombinedCommands,
    },
    SectionRule {
        name: "성능",
        accepted: &["성능", "성능 수치"],
        fallback: Fallback::CombinedCommands,
    },
    SectionRule {
        name: "차이",
        accepted: &[
            "차이",
            "차이(작업 지시와 다른 점)",
            "작업 지시와 다른 점",
            "작업 지시와 다른 점 / 후속",
        ],
        fallback: Fallback::None,
    },
    RISK_SECTION,
];

/// 차단 보고서 절 규칙(`BLOCKED_TEMPLATE.md` 순서, I.2.14).
const BLOCKED_SECTIONS: [SectionRule; 6] = [
    SectionRule {
        name: "WBS",
        accepted: &["WBS"],
        fallback: Fallback::None,
    },
    SectionRule {
        name: "실패 선행조건",
        accepted: &["실패 선행조건"],
        fallback: Fallback::None,
    },
    SectionRule {
        name: "재현 명령",
        accepted: &["재현 명령"],
        fallback: Fallback::None,
    },
    SectionRule {
        name: "필요한 결정과 환경",
        accepted: &["필요한 결정과 환경"],
        fallback: Fallback::None,
    },
    SectionRule {
        name: "변경되지 않은 파일",
        accepted: &["변경되지 않은 파일"],
        fallback: Fallback::None,
    },
    SectionRule {
        name: "재개 조건",
        accepted: &["재개 조건"],
        fallback: Fallback::None,
    },
];

/// WBS 머리 목록 줄 접두어.
const WBS_PREFIX: &str = "- WBS:";

/// 상태 줄 접두어.
const STATUS_PREFIX: &str = "- 상태:";

/// 계획서 상태 표기(§1.1).
const STATUS_MARKERS: [&str; 4] = ["[x]", "[~]", "[!]", "[ ]"];

/// 명령·검증 표 header 첫 열로 허용하는 이름.
const COMMAND_TABLE_FIRST_COLUMNS: [&str; 2] = ["명령", "검사"];

/// 명령·검증 표 header에 하나 이상 있어야 하는 결과 열 이름.
const COMMAND_TABLE_RESULT_COLUMNS: [&str; 2] = ["결과", "종료 코드"];

/// 보고서 내용을 검증합니다(빈 Vec = 통과).
pub fn validate_report(content: &str, kind: ReportKind, expected_id: &str) -> Vec<ReportError> {
    let mut errors = Vec::new();
    let lines = visible_lines(content);
    let report = ParsedReport::parse(&lines);

    let rules: &[SectionRule] = match kind {
        ReportKind::Complete => &COMPLETE_SECTIONS,
        ReportKind::Blocked => &BLOCKED_SECTIONS,
    };
    check_sections(&report, rules, expected_id, &mut errors);

    if !wbs_matches(report.wbs_lines(), expected_id) {
        errors.push(ReportError::new(
            "missing-wbs",
            format!("머리 목록 또는 `## WBS` 절에 WBS: {expected_id} 와 일치하는 항목이 없습니다"),
        ));
    }

    check_status(&lines, kind, &mut errors);
    check_placeholders(&lines, &mut errors);

    if kind == ReportKind::Complete {
        let environment_evidence = report
            .sections_of(&ENVIRONMENT_SECTION)
            .any(|section| has_environment_evidence(&section.body));
        if !environment_evidence {
            errors.push(ReportError::new(
                "missing-environment",
                format!(
                    "환경 절(## {})에 검증 환경 코드(예: DEV-MAC)가 없습니다",
                    ENVIRONMENT_SECTION.accepted.join(" | ")
                ),
            ));
        }

        let command_table = report
            .sections_of(&COMMANDS_SECTION)
            .any(|section| has_command_table(&section.body));
        if !command_table {
            errors.push(ReportError::new(
                "missing-command-table",
                format!(
                    "명령 절(## {})에 `| 명령 | 결과 |`·`| 명령 | 종료 코드 |`·`| 검사 | 결과 |` 형식의 표가 없습니다",
                    COMMANDS_SECTION.accepted.join(" | ")
                ),
            ));
        }
    }

    errors
}

/// `## ` heading 하나와 그 본문(다음 `#`/`##` heading 전까지의 줄).
struct Section<'a> {
    title: &'a str,
    body: Vec<&'a str>,
}

/// 머리 목록과 `## ` 절로 나눈 보고서.
struct ParsedReport<'a> {
    /// 첫 `## ` heading 앞의 줄(`# ` 제목 줄 제외). 보고서 관례의 WBS 머리 목록이 여기 있습니다.
    preamble: Vec<&'a str>,
    sections: Vec<Section<'a>>,
}

impl<'a> ParsedReport<'a> {
    /// 줄 목록을 머리 목록과 `## ` 절 단위로 나눕니다. `# ` heading은 직전 절을 끝냅니다.
    fn parse(lines: &[&'a str]) -> Self {
        let mut preamble = Vec::new();
        let mut sections: Vec<Section<'a>> = Vec::new();
        let mut in_section = false;
        for &line in lines {
            if let Some(title) = line.strip_prefix("## ") {
                sections.push(Section {
                    title: title.trim(),
                    body: Vec::new(),
                });
                in_section = true;
            } else if line.starts_with("# ") {
                in_section = false;
            } else if in_section {
                if let Some(section) = sections.last_mut() {
                    section.body.push(line);
                }
            } else if sections.is_empty() {
                preamble.push(line);
            }
        }
        ParsedReport { preamble, sections }
    }

    /// 규칙에 해당하는 절을 순서대로 반환합니다.
    fn sections_of<'s>(&'s self, rule: &'s SectionRule) -> impl Iterator<Item = &'s Section<'a>> {
        self.sections
            .iter()
            .filter(move |section| rule.matches(section.title))
    }

    /// 머리 목록과 `## WBS` 절 본문의 줄(WBS 기록이 있을 수 있는 자리)을 반환합니다.
    fn wbs_lines(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.preamble.iter().copied().chain(
            self.sections_of(&WBS_SECTION)
                .flat_map(|section| section.body.iter().copied()),
        )
    }

    /// 머리 목록에 `- WBS:` 줄이 있는지 확인합니다.
    fn has_preamble_wbs(&self) -> bool {
        self.preamble
            .iter()
            .any(|line| line.trim_start().starts_with(WBS_PREFIX))
    }
}

/// 코드 펜스 안의 줄(펜스 구분 줄 포함)을 빈 줄로 바꾼 줄 목록을 반환합니다.
///
/// 줄을 지우지 않고 비우므로 펜스 앞뒤 줄이 인접한 것처럼 보이지 않습니다. 닫히지 않은 펜스는
/// 문서 끝까지 이어집니다(CommonMark).
fn visible_lines(content: &str) -> Vec<&str> {
    let mut open: Option<Fence> = None;
    content
        .lines()
        .map(|line| match open {
            Some(fence) => {
                if fence.is_closed_by(line) {
                    open = None;
                }
                ""
            }
            None => match Fence::opened_by(line) {
                Some(fence) => {
                    open = Some(fence);
                    ""
                }
                None => line,
            },
        })
        .collect()
}

/// 열린 코드 펜스(펜스 문자와 여는 줄의 펜스 길이).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Fence {
    marker: u8,
    len: usize,
}

impl Fence {
    /// 줄이 코드 펜스를 여는지 확인합니다.
    ///
    /// CommonMark 규칙: `` ` `` 또는 `~`가 3개 이상 이어지고, backtick 펜스의 정보 문자열에는
    /// backtick이 없어야 합니다(있으면 인라인 코드). 목록 안 펜스를 위해 들여쓰기는 제한하지
    /// 않습니다.
    fn opened_by(line: &str) -> Option<Fence> {
        let trimmed = line.trim_start();
        let marker = *trimmed.as_bytes().first()?;
        if marker != b'`' && marker != b'~' {
            return None;
        }
        let len = run_length(trimmed, marker);
        if len < 3 {
            return None;
        }
        let info = &trimmed[len..];
        if marker == b'`' && info.contains('`') {
            return None;
        }
        Some(Fence { marker, len })
    }

    /// 줄이 이 펜스를 닫는지 확인합니다.
    ///
    /// CommonMark 규칙: 같은 펜스 문자가 여는 줄 이상 이어지고, 그 뒤에는 공백만 있어야 합니다
    /// (정보 문자열이 있는 줄은 닫는 줄이 아닙니다).
    fn is_closed_by(self, line: &str) -> bool {
        let trimmed = line.trim_start();
        let len = run_length(trimmed, self.marker);
        len >= self.len && trimmed[len..].trim().is_empty()
    }
}

/// 문자열 앞에서 ASCII 문자 `marker`가 이어지는 개수(바이트 수와 같음)를 반환합니다.
fn run_length(text: &str, marker: u8) -> usize {
    text.bytes().take_while(|byte| *byte == marker).count()
}

/// 필수 절 누락과 같은 `## ` 제목의 중복을 검사합니다.
///
/// 절은 허용 heading이 있거나, heading 대신 인정하는 기록(`Fallback`)이 있으면 있는 것으로 봅니다.
fn check_sections(
    report: &ParsedReport<'_>,
    rules: &[SectionRule],
    expected_id: &str,
    errors: &mut Vec<ReportError>,
) {
    for rule in rules {
        let present = report.sections_of(rule).next().is_some()
            || match rule.fallback {
                Fallback::None => false,
                Fallback::PreambleWbs => report.has_preamble_wbs(),
                Fallback::CombinedCommands => report
                    .sections_of(&COMBINED_COMMANDS_SECTION)
                    .next()
                    .is_some(),
                Fallback::LegacyReport => is_legacy_report_without_risk_section(expected_id),
            };
        if !present {
            errors.push(ReportError::new(
                "missing-heading",
                format!(
                    "필수 heading 누락: ## {} (허용 제목: {})",
                    rule.name,
                    rule.accepted.join(", ")
                ),
            ));
        }
    }

    let mut seen = HashSet::new();
    let mut reported = HashSet::new();
    for section in &report.sections {
        if !seen.insert(section.title) && reported.insert(section.title) {
            errors.push(ReportError::new(
                "duplicate-heading",
                format!("heading 중복: ## {}", section.title),
            ));
        }
    }
}

/// `WBS: <id>` 형태의 줄에서 expected_id와 일치하는 항목이 있는지 확인합니다.
fn wbs_matches<'a>(lines: impl IntoIterator<Item = &'a str>, expected_id: &str) -> bool {
    for line in lines {
        if let Some(rest) = line.split("WBS:").nth(1) {
            let token = rest.trim().trim_matches('`').split_whitespace().next();
            if let Some(token) = token {
                if WbsId::parse(token).is_some() && token == expected_id {
                    return true;
                }
            }
        }
    }
    false
}

/// `- 상태:` 줄이 정확히 하나이고, 첫 상태 표기가 보고서 종류와 맞는지 검사합니다.
///
/// 완료 보고서는 `[x]` 또는 `[~]`, 차단 보고서는 `[!]`만 허용합니다.
fn check_status(lines: &[&str], kind: ReportKind, errors: &mut Vec<ReportError>) {
    let values: Vec<&str> = lines
        .iter()
        .filter_map(|line| line.trim_start().strip_prefix(STATUS_PREFIX))
        .collect();
    let Some(value) = values.first() else {
        errors.push(ReportError::new(
            "missing-status",
            format!("상태 줄(`{STATUS_PREFIX} ...`)이 없습니다"),
        ));
        return;
    };
    if values.len() > 1 {
        errors.push(ReportError::new(
            "duplicate-status",
            format!("상태 줄(`{STATUS_PREFIX} ...`)이 {}개입니다", values.len()),
        ));
    }
    let allowed: &[&str] = match kind {
        ReportKind::Complete => &["[x]", "[~]"],
        ReportKind::Blocked => &["[!]"],
    };
    match first_status_marker(value) {
        Some(marker) if allowed.contains(&marker) => {}
        Some(marker) => errors.push(ReportError::new(
            "invalid-status",
            format!(
                "상태 표기 {marker}는 이 보고서 종류에 허용되지 않습니다(허용: {})",
                allowed.join(", ")
            ),
        )),
        None => errors.push(ReportError::new(
            "invalid-status",
            format!("상태 줄에 상태 표기({})가 없습니다", allowed.join(", ")),
        )),
    }
}

/// template placeholder가 그대로 남은 줄을 검사합니다(코드 펜스 밖).
///
/// 목록 항목 전체, `- 키: 값` 목록 항목의 값, 표 셀이 placeholder 하나뿐이면 채우지 않은 것으로
/// 봅니다. 문장이나 인라인 코드 속 `<...>` 표기(예: `` `inspect <경로>` ``)는 세지 않습니다. 오류는
/// 하나로 모으고 해당 줄 번호를 모두 적습니다.
fn check_placeholders(lines: &[&str], errors: &mut Vec<ReportError>) {
    let unfilled: Vec<String> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| has_placeholder_value(line))
        .map(|(index, _)| (index + 1).to_string())
        .collect();
    if !unfilled.is_empty() {
        errors.push(ReportError::new(
            "unfilled-placeholder",
            format!(
                "채우지 않은 template placeholder가 있습니다: 줄 {}",
                unfilled.join(", ")
            ),
        ));
    }
}

/// 줄의 목록 항목 값 또는 표 셀 중 placeholder 하나뿐인 값이 있는지 확인합니다.
fn has_placeholder_value(line: &str) -> bool {
    if let Some(cells) = table_cells(line) {
        return cells.iter().any(|cell| is_placeholder(cell));
    }
    let trimmed = line.trim_start();
    let Some(item) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
    else {
        return false;
    };
    if is_placeholder(item) {
        return true;
    }
    // `- 키: 값` 형식이면 값만 봅니다. 키에 `<`가 있으면 placeholder 안의 `:`이므로 나누지 않습니다.
    item.split_once(':')
        .is_some_and(|(key, value)| !key.contains('<') && is_placeholder(value))
}

/// 값이 template placeholder 하나뿐인지(예: `<WBS-ID>`, `` `<command>` ``) 확인합니다.
///
/// 앞뒤 공백·끝 마침표·감싼 backtick을 걷어낸 값이 `<`로 시작해 `>`로 끝나고, 안쪽이 비어 있지 않으며
/// `<`·`>`를 더 담지 않아야 합니다. autolink(`<https://…>`, `<a@b.c>`)와 HTML 주석·선언(`<!…>`)은
/// placeholder가 아닙니다.
fn is_placeholder(value: &str) -> bool {
    let value = value.trim();
    let value = value.strip_suffix('.').unwrap_or(value);
    let value = value
        .strip_prefix('`')
        .and_then(|inner| inner.strip_suffix('`'))
        .unwrap_or(value);
    let Some(inner) = value
        .strip_prefix('<')
        .and_then(|rest| rest.strip_suffix('>'))
    else {
        return false;
    };
    !inner.trim().is_empty()
        && !inner.contains(['<', '>'])
        && !inner.starts_with('!')
        && !is_autolink(inner)
}

/// `<`·`>` 안쪽이 CommonMark autolink(URI 또는 email)인지 확인합니다.
///
/// URI: 글자로 시작하는 2~32자 scheme(글자·숫자·`+`·`.`·`-`) 뒤에 `:`와 공백 없는 나머지.
/// email: 공백 없이 `@`를 담은 값.
fn is_autolink(inner: &str) -> bool {
    if inner.contains(char::is_whitespace) {
        return false;
    }
    if inner.contains('@') {
        return true;
    }
    inner.split_once(':').is_some_and(|(scheme, _)| {
        (2..=32).contains(&scheme.len())
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    })
}

/// 상태 값에서 가장 먼저 나오는 상태 표기를 반환합니다.
fn first_status_marker(value: &str) -> Option<&'static str> {
    STATUS_MARKERS
        .into_iter()
        .filter_map(|marker| value.find(marker).map(|position| (position, marker)))
        .min_by_key(|(position, _)| *position)
        .map(|(_, marker)| marker)
}

/// 절 본문에 검증 환경 코드가 하나라도 있는지 확인합니다.
fn has_environment_evidence(body: &[&str]) -> bool {
    body.iter().any(|line| {
        VerificationEnvironment::ALL
            .iter()
            .any(|env| line.contains(env.as_str()))
    })
}

/// 절 본문에 명령·검증 표(header, 구분 줄, 데이터 줄 1개 이상)가 있는지 확인합니다.
fn has_command_table(body: &[&str]) -> bool {
    body.windows(3).any(|rows| {
        let (Some(header), Some(separator), Some(data)) = (
            table_cells(rows[0]),
            table_cells(rows[1]),
            table_cells(rows[2]),
        ) else {
            return false;
        };
        is_command_table_header(&header)
            && separator.len() == header.len()
            && separator.iter().all(|cell| is_separator_cell(cell))
            && data.len() >= 2
            && !data[0].is_empty()
            && !data.iter().all(|cell| is_separator_cell(cell))
    })
}

/// `|`로 시작하는 표 줄의 셀을 잘라 반환합니다. 표 줄이 아니면 `None`.
fn table_cells(line: &str) -> Option<Vec<&str>> {
    let inner = line.trim().strip_prefix('|')?;
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    Some(inner.split('|').map(str::trim).collect())
}

/// 명령·검증 표 header인지 확인합니다.
fn is_command_table_header(cells: &[&str]) -> bool {
    cells.len() >= 2
        && COMMAND_TABLE_FIRST_COLUMNS.contains(&cells[0])
        && cells[1..]
            .iter()
            .any(|cell| COMMAND_TABLE_RESULT_COLUMNS.contains(cell))
}

/// 표 구분 셀(하이픈 1개 이상, 양끝 `:` 선택 — 예: `---`, `:--`, `--:`, `:-:`)인지 확인합니다.
fn is_separator_cell(cell: &str) -> bool {
    let dashes = cell.strip_prefix(':').unwrap_or(cell);
    let dashes = dashes.strip_suffix(':').unwrap_or(dashes);
    !dashes.is_empty() && dashes.chars().all(|c| c == '-')
}
