//! 프로젝트 신뢰 capability matrix (XVI.7.1).
//!
//! 신뢰 상태(IV.5.2·XVI.7.2)에 따라 허용되는 기능을 **표 하나**([`CAPABILITY_MATRIX`])로 정의합니다
//! (기술 아키텍처 24.3 "처음 여는 프로젝트는 제한 모드", 37.1 "신뢰되지 않은 프로젝트"). 실제 차단
//! 지점은 이 표에서 값을 얻습니다.
//!
//! | capability | 비신뢰 | 신뢰 | 차단 지점 |
//! |---|---|---|---|
//! | 문서 읽기 | 제한(프로젝트 내부만) | 허용 | [`PathResolver`](crate::path_resolver::PathResolver) |
//! | 시스템 Git 실행 | 금지 | 허용 | [`GatedGitRunner`](stellar_git_porcelain::trust::GatedGitRunner) |
//! | 터미널 | 금지 | 허용 | 로드맵(내장 터미널 구현 시 이 표를 사용) |
//! | MCP·에이전트 | 금지 | 허용 | 로드맵(MCP 구현 시 이 표를 사용) |
//! | 외부 filter·diff/merge driver·프로젝트 지정 명령 | 금지 | 허용 | Git 실행 gate(시스템 Git만 실행) |
//! | 외부 symlink target 내용 읽기 | 금지 | 허용 | [`PathResolver`](crate::path_resolver::PathResolver) |
//!
//! "허용"은 신뢰 상태가 막지 않는다는 뜻이며, 기능별 권한(예: MCP 세션 승인)은 따로 적용됩니다.

use stellar_git_porcelain::trust::GitTrust;

use crate::trust::TrustStatus;

/// 신뢰 상태로 허용 여부가 정해지는 프로젝트 기능.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ProjectCapability {
    /// 프로젝트 문서·메타데이터 읽기.
    ReadDocument,
    /// 저장소 안에서의 시스템 Git 실행(hooks·filters·fsmonitor를 실행할 수 있음).
    RunGit,
    /// 내장 터미널(로드맵).
    Terminal,
    /// MCP와 에이전트(로드맵).
    Mcp,
    /// 외부 filter·diff/merge driver·프로젝트가 지정한 외부 명령.
    ExternalFilter,
    /// 프로젝트 밖을 가리키는 symlink target의 내용 읽기.
    ReadExternalSymlinkTarget,
}

impl ProjectCapability {
    /// 모든 capability(표 순서).
    pub const ALL: [ProjectCapability; 6] = [
        ProjectCapability::ReadDocument,
        ProjectCapability::RunGit,
        ProjectCapability::Terminal,
        ProjectCapability::Mcp,
        ProjectCapability::ExternalFilter,
        ProjectCapability::ReadExternalSymlinkTarget,
    ];

    /// 고정 코드 문자열.
    pub fn code(self) -> &'static str {
        match self {
            ProjectCapability::ReadDocument => "read-document",
            ProjectCapability::RunGit => "run-git",
            ProjectCapability::Terminal => "terminal",
            ProjectCapability::Mcp => "mcp",
            ProjectCapability::ExternalFilter => "external-filter",
            ProjectCapability::ReadExternalSymlinkTarget => "read-external-symlink-target",
        }
    }
}

/// capability 허용 수준.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilityLevel {
    /// 허용.
    Allowed,
    /// 제한 허용(문서 읽기: 프로젝트 내부 내용만, 외부 target은 metadata만).
    Restricted,
    /// 금지.
    Denied,
}

impl CapabilityLevel {
    /// 고정 코드 문자열.
    pub fn code(self) -> &'static str {
        match self {
            CapabilityLevel::Allowed => "allowed",
            CapabilityLevel::Restricted => "restricted",
            CapabilityLevel::Denied => "denied",
        }
    }
}

/// 표의 한 행.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CapabilityRule {
    /// 기능.
    pub capability: ProjectCapability,
    /// 신뢰되지 않은 프로젝트에서의 수준.
    pub untrusted: CapabilityLevel,
    /// 신뢰된 프로젝트에서의 수준.
    pub trusted: CapabilityLevel,
}

/// 신뢰 capability matrix. 각 capability는 정확히 한 행을 가집니다.
pub const CAPABILITY_MATRIX: [CapabilityRule; 6] = [
    CapabilityRule {
        capability: ProjectCapability::ReadDocument,
        untrusted: CapabilityLevel::Restricted,
        trusted: CapabilityLevel::Allowed,
    },
    CapabilityRule {
        capability: ProjectCapability::RunGit,
        untrusted: CapabilityLevel::Denied,
        trusted: CapabilityLevel::Allowed,
    },
    CapabilityRule {
        capability: ProjectCapability::Terminal,
        untrusted: CapabilityLevel::Denied,
        trusted: CapabilityLevel::Allowed,
    },
    CapabilityRule {
        capability: ProjectCapability::Mcp,
        untrusted: CapabilityLevel::Denied,
        trusted: CapabilityLevel::Allowed,
    },
    CapabilityRule {
        capability: ProjectCapability::ExternalFilter,
        untrusted: CapabilityLevel::Denied,
        trusted: CapabilityLevel::Allowed,
    },
    CapabilityRule {
        capability: ProjectCapability::ReadExternalSymlinkTarget,
        untrusted: CapabilityLevel::Denied,
        trusted: CapabilityLevel::Allowed,
    },
];

/// capability의 허용 수준.
pub fn capability_level(capability: ProjectCapability, trust: TrustStatus) -> CapabilityLevel {
    let rule = CAPABILITY_MATRIX
        .iter()
        .find(|rule| rule.capability == capability);
    match (rule, trust) {
        (Some(rule), TrustStatus::Trusted) => rule.trusted,
        (Some(rule), TrustStatus::NotTrusted) => rule.untrusted,
        // 표에 없는 capability는 금지(안전한 기본값).
        (None, _) => CapabilityLevel::Denied,
    }
}

/// capability 거부.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CapabilityDenied {
    /// 거부된 기능.
    pub capability: ProjectCapability,
}

impl std::fmt::Display for CapabilityDenied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "신뢰되지 않은 프로젝트에서는 허용되지 않는 기능입니다: {}",
            self.capability.code()
        )
    }
}

impl std::error::Error for CapabilityDenied {}

/// capability를 검사합니다. 금지면 [`CapabilityDenied`], 아니면 허용 수준(`Allowed`/`Restricted`).
pub fn check_capability(
    capability: ProjectCapability,
    trust: TrustStatus,
) -> Result<CapabilityLevel, CapabilityDenied> {
    match capability_level(capability, trust) {
        CapabilityLevel::Denied => Err(CapabilityDenied { capability }),
        level => Ok(level),
    }
}

/// 표의 [`ProjectCapability::RunGit`] 행에서 Git 실행 gate 상태를 얻습니다.
pub fn git_trust(trust: TrustStatus) -> GitTrust {
    match capability_level(ProjectCapability::RunGit, trust) {
        CapabilityLevel::Allowed => GitTrust::Trusted,
        CapabilityLevel::Restricted | CapabilityLevel::Denied => GitTrust::NotTrusted,
    }
}
