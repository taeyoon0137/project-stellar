//! parser 격리 사용자 설정과 정책 결정 (ADR-0160 결정 1·2·3).
//!
//! 앱·CLI·MCP는 같은 규칙으로 정책을 정합니다.
//!
//! - **설정 key**: 환경 변수 [`SETTING_ENV`](`STELLAR_PARSER_ISOLATION`)입니다. 값은 `auto`(없을 때 기본값), `worker`,
//!   `in-process`이고, 그 밖의 값은 가장 엄한 `worker`로 읽습니다(fail closed). 프로젝트 파일은 이 값을 정하지 못합니다.
//! - **`auto`**: 신뢰한 프로젝트는 in-process, 신뢰하지 않았거나 신뢰를 확인하지 못한 프로젝트는 worker입니다.
//! - **worker 위치**: [`WORKER_PATH_ENV`](`STELLAR_PARSER_WORKER`)에 절대 경로가 있으면 그 파일, 없으면 현재 실행 파일과
//!   같은 폴더의 `stellar-parser-worker`입니다. 값이 절대 경로가 아니면 다른 위치로 넘어가지 않고 실행할 수 없는 빈
//!   경로를 둡니다. worker를 띄우지 못하면 [`super::WorkerFailure::SpawnFailed`] 진단이고, 호출 지점은 in-process로
//!   대신 해석하지 않습니다.

use std::ffi::OsString;
use std::path::PathBuf;

use super::{
    ParserIsolation, UnknownIsolationFlag, WorkerProcess, FLAG_IN_PROCESS, FLAG_WORKER,
    WORKER_PROGRAM_NAME,
};

/// parser 격리 설정 key(환경 변수).
pub const SETTING_ENV: &str = "STELLAR_PARSER_ISOLATION";

/// worker 실행 파일 경로를 정하는 환경 변수. 절대 경로만 받습니다.
pub const WORKER_PATH_ENV: &str = "STELLAR_PARSER_WORKER";

/// 설정 값: 프로젝트 신뢰에 따라 정합니다.
pub const FLAG_AUTO: &str = "auto";

/// parser 격리 사용자 설정.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IsolationSetting {
    /// 신뢰한 프로젝트는 in-process, 그 밖은 worker(기본값).
    #[default]
    Auto,
    /// 모든 프로젝트를 앱 process 안에서 해석합니다.
    InProcess,
    /// 모든 프로젝트를 worker process에서 해석합니다.
    Worker,
}

impl IsolationSetting {
    /// 설정 값 하나를 읽습니다.
    pub fn parse(value: &str) -> Result<IsolationSetting, UnknownIsolationFlag> {
        match value {
            FLAG_AUTO => Ok(IsolationSetting::Auto),
            FLAG_IN_PROCESS => Ok(IsolationSetting::InProcess),
            FLAG_WORKER => Ok(IsolationSetting::Worker),
            other => Err(UnknownIsolationFlag(other.to_string())),
        }
    }

    /// 설정 값 문자열.
    pub fn flag(self) -> &'static str {
        match self {
            IsolationSetting::Auto => FLAG_AUTO,
            IsolationSetting::InProcess => FLAG_IN_PROCESS,
            IsolationSetting::Worker => FLAG_WORKER,
        }
    }

    /// 환경 변수 값에서 설정을 정합니다. 없거나 비어 있으면 `auto`이고, 읽을 수 없는 값(UTF-8이 아님, 모르는 값)은
    /// `worker`입니다(fail closed).
    pub fn from_env_value(value: Option<OsString>) -> IsolationSetting {
        match value {
            None => IsolationSetting::Auto,
            Some(value) if value.is_empty() => IsolationSetting::Auto,
            Some(value) => value
                .to_str()
                .and_then(|text| IsolationSetting::parse(text).ok())
                .unwrap_or(IsolationSetting::Worker),
        }
    }

    /// 현재 process 환경의 설정.
    pub fn from_env() -> IsolationSetting {
        IsolationSetting::from_env_value(std::env::var_os(SETTING_ENV))
    }

    /// 프로젝트 신뢰 여부로 정책을 정합니다. worker 정책일 때만 `worker`를 부릅니다.
    pub fn resolve(
        self,
        project_trusted: bool,
        worker: impl FnOnce() -> WorkerProcess,
    ) -> ParserIsolation {
        let isolate = match self {
            IsolationSetting::Auto => !project_trusted,
            IsolationSetting::InProcess => false,
            IsolationSetting::Worker => true,
        };
        if isolate {
            ParserIsolation::Worker(worker())
        } else {
            ParserIsolation::InProcess
        }
    }
}

impl WorkerProcess {
    /// worker 실행 파일 위치를 정합니다(모듈 문서). `get`은 환경 조회, `current_exe`는 현재 실행 파일 경로입니다.
    pub fn locate_with(
        get: impl Fn(&str) -> Option<OsString>,
        current_exe: impl FnOnce() -> std::io::Result<PathBuf>,
    ) -> WorkerProcess {
        if let Some(value) = get(WORKER_PATH_ENV) {
            let path = PathBuf::from(value);
            // 절대 경로가 아니면 다른 위치로 넘어가지 않습니다. 빈 경로는 실행되지 않아 SpawnFailed 진단이 됩니다.
            return WorkerProcess::new(if path.is_absolute() {
                path
            } else {
                PathBuf::new()
            });
        }
        let beside = current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join(WORKER_PROGRAM_NAME)));
        WorkerProcess::new(beside.unwrap_or_default())
    }

    /// 현재 process 환경과 실행 파일로 worker 위치를 정합니다.
    pub fn locate() -> WorkerProcess {
        WorkerProcess::locate_with(|key| std::env::var_os(key), std::env::current_exe)
    }
}
