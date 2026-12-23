//! TaskStatus 데이터 모델 (I.2.1).
//!
//! 데이터 모델만 정의합니다. YAML 파싱과 파일 I/O는 별도 모듈에서 처리하며,
//! 이 모듈은 표준 라이브러리 외 어떤 것도 import 하지 않습니다.

/// 작업 상태. `planning/task-status.yaml`의 `status` 값과 1:1 대응합니다.
///
/// 폐기 상태는 두지 않습니다. 목적이 사라진 행은 계획서와 ledger에서 삭제합니다
/// (XXIX.1.4, 2026-11-14 제품 소유자 결정). `cancelled` 토큰은 알 수 없는 상태로 거부됩니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    NotStarted,
    InProgress,
    ReportedDone,
    Verified,
    Blocked,
}

impl TaskState {
    /// 허용되는 모든 상태.
    pub const ALL: [TaskState; 5] = [
        TaskState::NotStarted,
        TaskState::InProgress,
        TaskState::ReportedDone,
        TaskState::Verified,
        TaskState::Blocked,
    ];

    /// 직렬화 토큰.
    pub fn as_str(&self) -> &'static str {
        match self {
            TaskState::NotStarted => "not_started",
            TaskState::InProgress => "in_progress",
            TaskState::ReportedDone => "reported_done",
            TaskState::Verified => "verified",
            TaskState::Blocked => "blocked",
        }
    }

    /// 토큰을 상태로 변환합니다. 알 수 없는 토큰은 `None`.
    pub fn from_token(token: &str) -> Option<TaskState> {
        TaskState::ALL
            .into_iter()
            .find(|state| state.as_str() == token)
    }
}

/// 검증 실행 환경 코드. `config/verification-environments.yaml`과 1:1 대응합니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerificationEnvironment {
    DevMac,
    CiMac,
    CiWin,
    LabWin,
    RefMac,
    RefWin,
}

impl VerificationEnvironment {
    /// 허용되는 모든 환경 코드.
    pub const ALL: [VerificationEnvironment; 6] = [
        VerificationEnvironment::DevMac,
        VerificationEnvironment::CiMac,
        VerificationEnvironment::CiWin,
        VerificationEnvironment::LabWin,
        VerificationEnvironment::RefMac,
        VerificationEnvironment::RefWin,
    ];

    /// 직렬화 토큰(계약 코드).
    pub fn as_str(&self) -> &'static str {
        match self {
            VerificationEnvironment::DevMac => "DEV-MAC",
            VerificationEnvironment::CiMac => "CI-MAC",
            VerificationEnvironment::CiWin => "CI-WIN",
            VerificationEnvironment::LabWin => "LAB-WIN",
            VerificationEnvironment::RefMac => "REF-MAC",
            VerificationEnvironment::RefWin => "REF-WIN",
        }
    }

    /// 토큰을 환경 코드로 변환합니다. 알 수 없는 토큰은 `None`.
    pub fn from_token(token: &str) -> Option<VerificationEnvironment> {
        VerificationEnvironment::ALL
            .into_iter()
            .find(|env| env.as_str() == token)
    }
}

/// 한 환경에서의 검증 증거.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerificationEvidence {
    /// 증거가 속한 환경.
    pub environment: VerificationEnvironment,
    /// CI check URL, runner ID 또는 artifact locator.
    pub locator: String,
    /// artifact의 SHA-256(있으면).
    pub artifact_sha256: Option<String>,
}

impl VerificationEvidence {
    pub fn new(environment: VerificationEnvironment, locator: String) -> Self {
        VerificationEvidence {
            environment,
            locator,
            artifact_sha256: None,
        }
    }
}

/// 단일 작업 레코드의 raw 필드 구조.
///
/// 필드 형식·상태 규칙·그래프 검증은 별도 validator 모듈에서 수행합니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskStatusRecord {
    /// WBS ID 문자열(형식 검증은 `wbs_id` 모듈에서).
    pub id: String,
    /// 작업 제목.
    pub title: String,
    /// 상태.
    pub status: TaskState,
    /// 담당자(없을 수 있음).
    pub owner: Option<String>,
    /// 선행 작업 WBS ID 목록.
    pub depends_on: Vec<String>,
    /// 필수 검증 환경 코드 목록.
    pub required_environments: Vec<VerificationEnvironment>,
    /// 환경별 검증 증거 목록.
    pub evidence: Vec<VerificationEvidence>,
    /// 최종 커밋 SHA(없을 수 있음).
    pub commit: Option<String>,
    /// 보고서 상대 경로(없을 수 있음).
    pub report: Option<String>,
    /// 검증 완료 시각(없을 수 있음).
    pub verified_at: Option<String>,
}

impl TaskStatusRecord {
    /// 필수 핵심 필드로 레코드를 생성하고 나머지는 빈 기본값으로 둡니다.
    pub fn new(id: String, title: String, status: TaskState) -> Self {
        TaskStatusRecord {
            id,
            title,
            status,
            owner: None,
            depends_on: Vec::new(),
            required_environments: Vec::new(),
            evidence: Vec::new(),
            commit: None,
            report: None,
            verified_at: None,
        }
    }
}
