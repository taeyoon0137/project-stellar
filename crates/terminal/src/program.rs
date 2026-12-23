//! 외부 CLI를 일반 profile 명령으로 실행하기 (XVIII.5.1).
//!
//! 외부 CLI 에이전트도 셸이나 다른 명령과 똑같이 [`ProfileCommand::Argv`](crate::profile::ProfileCommand)
//! profile로 실행합니다. 이 crate에는 특정 CLI를 알아보는 분기, 전용 실행 경로, 출력 parser가 없습니다
//! (기술 아키텍처 31.9 "터미널 경로에는 공급자별 출력 parser를 두지 않음", 32 "터미널은 AI 로직을
//! 재구현하지 않음"). CLI 출력은 다른 프로그램 출력처럼 emulator 화면으로만 해석됩니다.
//!
//! - **실행 파일 찾기**([`find_program`]): 사용자는 보통 명령 이름만 압니다. profile을 만들 때 child가
//!   받을 `PATH` 값에서 이름을 찾아 **절대 경로**로 바꾸고, profile에는 그 절대 경로를 저장합니다.
//!   실행할 때마다 `PATH`를 검색하지 않으므로 나중에 `PATH` 앞쪽에 생긴 같은 이름의 파일이 대신
//!   실행되지 않습니다([`ArgvCommand`](crate::profile::ArgvCommand) 규칙). UI는 찾은 경로를 사용자에게
//!   보여 줍니다.
//! - `PATH`의 빈 항목과 상대 경로 항목(현재 디렉터리 검색)은 건너뜁니다. 이름에 `/`가 있으면 절대
//!   경로만 받습니다.
//! - 인자는 argv 배열 그대로 전달합니다(셸 문자열 해석 없음).

use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::profile::MAX_ARG_BYTES;
use crate::shell::{check_shell_path, ShellPathProblem};

/// `PATH`에서 확인하는 항목 수 상한.
pub const MAX_PATH_ENTRIES: usize = 256;

/// 실행 파일 찾기 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProgramError {
    /// 이름이 비었거나 NUL이 있거나 너무 길거나, `/`가 있는 상대 경로입니다.
    InvalidName,
    /// `PATH`에서 찾지 못했습니다.
    NotFound {
        /// 찾은 이름.
        name: PathBuf,
    },
    /// 지정한 절대 경로를 실행할 수 없습니다.
    Unusable {
        /// 경로.
        path: PathBuf,
        /// 이유.
        problem: ShellPathProblem,
    },
}

impl fmt::Display for ProgramError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProgramError::InvalidName => f.write_str("실행할 명령 이름이 올바르지 않습니다"),
            ProgramError::NotFound { name } => {
                write!(f, "PATH에서 명령을 찾지 못했습니다: {}", name.display())
            }
            ProgramError::Unusable { path, problem } => write!(
                f,
                "명령을 실행할 수 없습니다({}): {}",
                problem.code(),
                path.display()
            ),
        }
    }
}

impl std::error::Error for ProgramError {}

/// 명령 이름(또는 절대 경로)을 실행 파일 절대 경로로 바꿉니다. `path_var`는 child가 받을 `PATH`
/// 값입니다(없으면 이름 검색 불가).
pub fn find_program(name: &OsStr, path_var: Option<&OsStr>) -> Result<PathBuf, ProgramError> {
    let bytes = name.as_encoded_bytes();
    if bytes.is_empty() || bytes.len() > MAX_ARG_BYTES || bytes.contains(&0) {
        return Err(ProgramError::InvalidName);
    }
    let path = Path::new(name);
    if path.is_absolute() {
        check_shell_path(path).map_err(|problem| ProgramError::Unusable {
            path: path.to_path_buf(),
            problem,
        })?;
        return Ok(path.to_path_buf());
    }
    if bytes.contains(&b'/') {
        return Err(ProgramError::InvalidName);
    }
    let not_found = || ProgramError::NotFound {
        name: path.to_path_buf(),
    };
    let path_var = path_var.ok_or_else(not_found)?;
    std::env::split_paths(path_var)
        .take(MAX_PATH_ENTRIES)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(path))
        .find(|candidate| check_shell_path(candidate).is_ok())
        .ok_or_else(not_found)
}
