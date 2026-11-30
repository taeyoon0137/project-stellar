//! 외부 구현 실행 파일 규약 (XXVIII.2.2, ADR-0144 결정 1).
//!
//! 저장소 밖 reader·writer 구현(독립 구현, 아키텍처 §35)을 같은 runner로 판정하기 위한 규약입니다.
//!
//! - 실행: `<실행 파일> <target> <입력 파일 경로>`. 입력 파일은 binary 대상이면 `.hex`를 푼 bytes, YAML 대상이면
//!   파일 bytes 그대로입니다. 표준 입력은 닫혀 있고 환경은 상속합니다.
//! - 표준 출력 첫 줄: `ok` 또는 `error:<이름>`. 받아들인 대상에 writer가 있으면 둘째 줄에 `canonical:true` 또는
//!   `canonical:false`를 씁니다. 그 밖의 출력은 판정 실패입니다. 종료 코드는 보지 않습니다.
//! - 오류 이름은 기준 구현과 같지 않아도 됩니다(받아들임·거부와 canonical만 판정).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use super::corpus::Target;
use super::official::{Implementation, Outcome};

/// 실행 파일로 붙인 구현.
#[derive(Debug, Clone)]
pub struct External {
    program: PathBuf,
}

impl External {
    /// 실행 파일 경로로 만듭니다.
    pub fn new(program: impl Into<PathBuf>) -> External {
        External {
            program: program.into(),
        }
    }
}

/// 규약 출력 해석.
pub fn parse_output(target: Target, stdout: &str) -> Outcome {
    let mut lines = stdout.lines();
    let Some(first) = lines.next() else {
        return Outcome::Failed("출력이 없습니다".to_owned());
    };
    let canonical_line = lines.next();
    if lines.any(|l| !l.is_empty()) {
        return Outcome::Failed("규약 밖 출력이 있습니다".to_owned());
    }
    if first == "ok" {
        let canonical = match canonical_line {
            None | Some("") => None,
            Some("canonical:true") => Some(true),
            Some("canonical:false") => Some(false),
            Some(other) => {
                return Outcome::Failed(format!("canonical 줄 형식이 아닙니다: {other}"))
            }
        };
        if target.has_writer() && canonical.is_none() {
            return Outcome::Failed("writer가 있는 대상인데 canonical 줄이 없습니다".to_owned());
        }
        return Outcome::Accepted { canonical };
    }
    match first.strip_prefix("error:") {
        Some(name) if !name.is_empty() && canonical_line.is_none_or(str::is_empty) => {
            Outcome::Rejected(name.to_owned())
        }
        _ => Outcome::Failed(format!("첫 줄 형식이 아닙니다: {first}")),
    }
}

fn scratch_file(bytes: &[u8]) -> std::io::Result<PathBuf> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "stellar-conformance-input-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&path, bytes)?;
    Ok(path)
}

fn run_program(program: &Path, target: Target, input: &Path) -> Outcome {
    match Command::new(program)
        .arg(target.as_str())
        .arg(input)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    {
        Ok(output) => match String::from_utf8(output.stdout) {
            Ok(text) => parse_output(target, &text),
            Err(_) => Outcome::Failed("출력이 UTF-8이 아닙니다".to_owned()),
        },
        Err(e) => Outcome::Failed(format!("실행 실패: {e}")),
    }
}

impl Implementation for External {
    fn name(&self) -> String {
        format!("external:{}", self.program.display())
    }

    fn strict_error_names(&self) -> bool {
        false
    }

    fn run(&self, target: Target, input: &[u8]) -> Outcome {
        let path = match scratch_file(input) {
            Ok(path) => path,
            Err(e) => return Outcome::Failed(format!("입력 파일: {e}")),
        };
        let outcome = run_program(&self.program, target, &path);
        let _ = std::fs::remove_file(&path);
        outcome
    }
}
