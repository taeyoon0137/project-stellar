//! 신뢰하지 않는 이미지·글꼴 bytes를 어디서 해석할지 정하는 정책 (ADR-0143, ADR-0160).
//!
//! 앱 runtime·`stellar` CLI·headless MCP가 이 모듈 하나로 정책을 정합니다.
//!
//! - **설정**: 환경 변수 `STELLAR_PARSER_ISOLATION`(`auto` 기본, `worker`, `in-process`, 그 밖의 값은 `worker`)입니다
//!   ([`IsolationSetting`]). 프로젝트 파일은 이 값을 정하지 못합니다.
//! - **`auto`**: OS 사용자 데이터 신뢰 저장소가 신뢰한 프로젝트는 in-process, 신뢰하지 않았거나 신뢰를 확인하지 못한
//!   프로젝트(저장소 없음·읽기 실패·`stellar.yaml` 해석 실패 포함)는 worker process입니다.
//! - **worker 위치**: `STELLAR_PARSER_WORKER`(절대 경로) 또는 현재 실행 파일 옆의 `stellar-parser-worker`입니다.
//! - **실패**: worker가 결과를 내지 못하면(worker 없음·crash·시간·메모리 상한·잘못된 응답) 호출 지점은 그 입력을 쓰지
//!   않습니다. in-process로 대신 해석하지 않습니다(fail closed). 알릴 해결 방법은 [`worker_failure_hint`]입니다.
//!
//! 호출 지점: 저장 View 내보내기의 이미지 asset([`crate::export_view`], PNG·SVG)과 앱 runtime의 project 글꼴 열기
//! ([`ParserFontCheck`])입니다. project 글꼴 가져오기는 검사를 인자로 받는 서명만 바꿨고 아직 제품 호출자가 없습니다.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub use stellar_assets::isolate::{
    IsolationSetting, ParserIsolation, WorkerDiagnostic, WorkerFailure, WorkerProcess,
};
use stellar_assets::isolate::{FLAG_AUTO, FLAG_IN_PROCESS, FLAG_WORKER, SETTING_ENV};
use stellar_parser_worker::font::FontProbeRequest;
use stellar_project::fonts::check::{FontCheckFailure, FontFaceCheck};
use stellar_project::identity::{parse_project_id, ProjectIdentity};
use stellar_project::trust::TrustStatus;
use stellar_project::trust_store::FileTrustStore;

use crate::core_types::ids::StableId;
use crate::snapshot::{probe, ProjectSnapshot};
use crate::trusted::os_trust_data_dir;

/// `root`의 프로젝트(`project_id`)에 쓸 정책. 설정이 `auto`일 때만 신뢰 저장소를 읽습니다.
pub fn project_parser_isolation(root: &Path, project_id: StableId) -> ParserIsolation {
    resolve(
        IsolationSetting::from_env(),
        || project_trusted(root, project_id, os_trust_data_dir()),
        WorkerProcess::locate,
    )
}

/// 설정·신뢰 판정·worker 위치로 정책을 정합니다. 신뢰는 `auto`일 때만 묻습니다.
fn resolve(
    setting: IsolationSetting,
    trusted: impl FnOnce() -> bool,
    worker: impl FnOnce() -> WorkerProcess,
) -> ParserIsolation {
    let trusted = setting == IsolationSetting::Auto && trusted();
    setting.resolve(trusted, worker)
}

/// 연 snapshot의 프로젝트에 쓸 정책.
pub fn snapshot_parser_isolation(snapshot: &ProjectSnapshot) -> ParserIsolation {
    project_parser_isolation(snapshot.root(), snapshot.project_id())
}

/// 프로젝트 루트만 아는 호출자(앱 글꼴 loader)의 정책. `stellar.yaml`을 읽지 못하면 신뢰하지 않은 프로젝트로 봅니다.
pub fn root_parser_isolation(root: &Path) -> ParserIsolation {
    let id = probe(root)
        .ok()
        .and_then(|probe| parse_project_id(&probe.manifest.project.id));
    match id {
        Some(id) => project_parser_isolation(root, id),
        None => IsolationSetting::from_env().resolve(false, WorkerProcess::locate),
    }
}

/// worker가 결과를 내지 못했을 때 알릴 해결 방법(ADR-0160 결정 4). 현재 process 환경의 설정 값에 맞춥니다.
///
/// - worker를 시작하지 못함(`SpawnFailed`): worker 실행 파일이 필요하다는 것과 앱 안에서 해석하는 방법.
/// - 메모리·시간 상한(`MemoryLimitExceeded`·`TimedOut`): 이미지를 믿을 수 있을 때 앱 안에서 해석하는 방법.
/// - 그 밖(crash·잘못된 응답 등): 없음. parser가 그 입력에서 실패했으므로 앱 안 해석을 권하지 않습니다.
///
/// 앱 안에서 해석하는 방법은 설정이 `auto`이면 프로젝트 신뢰와 `in-process` 설정이고, `worker`·모르는 값이면 그 값이
/// 신뢰한 프로젝트도 worker로 보낸다는 것과 바꿀 값입니다. 설정이 `in-process`인데 worker를 썼다면 호출자가 정책을 직접
/// 넘긴 것이므로 설정 안내를 붙이지 않습니다.
pub fn worker_failure_hint(failure: &WorkerFailure) -> Option<String> {
    failure_hint(failure, std::env::var_os(SETTING_ENV).as_deref())
}

fn failure_hint(failure: &WorkerFailure, setting: Option<&OsStr>) -> Option<String> {
    let remedy = in_process_remedy(setting);
    match failure {
        WorkerFailure::SpawnFailed(_) => Some(match remedy {
            Some(remedy) => format!("{WORKER_NEEDED}. {remedy}"),
            None => WORKER_NEEDED.to_string(),
        }),
        WorkerFailure::MemoryLimitExceeded | WorkerFailure::TimedOut => {
            remedy.map(|remedy| format!("이 이미지를 믿을 수 있으면: {remedy}"))
        }
        _ => None,
    }
}

const WORKER_NEEDED: &str = "parser worker 실행 파일(stellar-parser-worker)이 필요합니다";

fn in_process_remedy(setting: Option<&OsStr>) -> Option<String> {
    let switch = format!("{SETTING_ENV}={FLAG_AUTO}(신뢰한 프로젝트만) 또는 {SETTING_ENV}={FLAG_IN_PROCESS}로 두면 앱 안에서 해석합니다");
    match IsolationSetting::from_env_value(setting.map(OsStr::to_os_string)) {
        IsolationSetting::Auto => Some(format!(
            "프로젝트를 신뢰하거나 {SETTING_ENV}={FLAG_IN_PROCESS}로 두면 앱 안에서 해석합니다"
        )),
        IsolationSetting::InProcess => None,
        IsolationSetting::Worker => {
            let value = setting.map(OsStr::to_string_lossy).unwrap_or_default();
            let read = if value == FLAG_WORKER {
                format!("{SETTING_ENV}={FLAG_WORKER}이면")
            } else {
                format!("{SETTING_ENV} 값 {value:?}은(는) 모르는 값이라 {FLAG_WORKER}로 읽으므로")
            };
            Some(format!(
                "{read} 신뢰한 프로젝트도 worker에서 해석합니다. {switch}"
            ))
        }
    }
}

/// `store` 신뢰 저장소가 `root`의 프로젝트를 신뢰하는지. 저장소·경로·identity를 확인하지 못하면 신뢰하지 않음입니다.
fn project_trusted(root: &Path, project_id: StableId, store: Option<PathBuf>) -> bool {
    let Some(store) = store.and_then(|dir| FileTrustStore::open(&dir).ok()) else {
        return false;
    };
    ProjectIdentity::new(project_id, root)
        .is_ok_and(|identity| store.status(&identity) == TrustStatus::Trusted)
}

/// 정책에 따른 project 글꼴 검사(ADR-0160 결정 4·6).
///
/// worker 정책이면 font 검사 job(face 로드·cmap·표본 shaping·외곽선, ADR-0143 결정 5)을 worker process에서 실행하고,
/// 통과한 bytes만 앱 process가 엽니다. in-process 정책은 검사하지 않습니다(기존 동작).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParserFontCheck {
    policy: ParserIsolation,
}

impl ParserFontCheck {
    /// 정책으로 검사를 만듭니다.
    pub fn new(policy: ParserIsolation) -> ParserFontCheck {
        ParserFontCheck { policy }
    }

    /// 정책.
    pub fn policy(&self) -> &ParserIsolation {
        &self.policy
    }
}

impl FontFaceCheck for ParserFontCheck {
    fn enabled(&self) -> bool {
        matches!(self.policy, ParserIsolation::Worker(_))
    }

    fn check(&self, bytes: &[u8], face_index: u32) -> Result<(), FontCheckFailure> {
        if !self.enabled() {
            return Ok(());
        }
        let request = FontProbeRequest {
            bytes: bytes.to_vec(),
            face_index,
            sample: String::new(),
        };
        match stellar_parser_worker::font::probe_font_isolated(&self.policy, request) {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(rejection)) => Err(FontCheckFailure::Rejected(rejection)),
            Err(diagnostic) => Err(FontCheckFailure::Worker(diagnostic)),
        }
    }
}

#[cfg(test)]
mod tests;
