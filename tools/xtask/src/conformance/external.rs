//! 외부 구현 실행 파일 규약 (XXVIII.2.2, ADR-0144 결정 1과 개정, ADR-0171).
//!
//! 저장소 밖 reader·writer 구현(독립 구현, 아키텍처 §35)을 같은 runner로 판정하기 위한 규약입니다.
//!
//! - 실행: `<실행 파일> <target> <입력 경로>`. 파일 대상의 입력은 임시 파일 하나이고, binary 대상이면 `.hex`를 푼
//!   bytes, YAML 대상이면 파일 bytes 그대로입니다. 디렉터리 대상(`text-source`)의 입력은 `design` 폴더 하나의 임시
//!   사본 경로입니다(`generate` 지시까지 만든 뒤). 구현은 입력을 바꾸지 않아야 하며, 바꿔도 corpus에는 영향이 없습니다.
//!   표준 입력은 닫혀 있고 환경은 상속합니다.
//! - 표준 출력 첫 줄: `ok` 또는 `error:<이름>`. 받아들인 대상에 writer가 있으면 둘째 줄에 `canonical:true` 또는
//!   `canonical:false`를 씁니다. `text-source`의 canonical은 읽은 원본(`style-defaults/`와 AppleDouble 파일 제외)을 다시
//!   쓴 파일 집합이 경로·bytes까지 그 읽은 원본과 같은지입니다. 그 밖의 출력은 판정 실패입니다. 종료 코드는 보지 않습니다.
//! - 오류 이름은 기준 구현과 같지 않아도 됩니다(받아들임·거부와 canonical만 판정).
//! - 시간 제한: 입력 하나마다 실행 시작부터 표준 출력이 닫히고 프로세스가 끝날 때까지 [`External::timeout`]
//!   (기본 [`DEFAULT_TIMEOUT`]) 안이어야 합니다. 넘으면 그 프로세스를 강제 종료하고 [`Outcome::TimedOut`]입니다.
//!   끝난 프로세스의 자손이 표준 출력을 잡고 있어도 끝나지 않은 것으로 봅니다.
//! - 표준 출력은 [`MAX_OUTPUT_BYTES`]까지만 읽습니다. 넘으면 프로세스를 강제 종료하고 판정 실패입니다.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use super::corpus::Target;
use super::official::{Implementation, Input, Outcome};

/// 입력 하나의 기본 시간 제한.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

/// 표준 출력 상한(bytes). 규약 출력은 두 줄이라 넉넉합니다.
pub const MAX_OUTPUT_BYTES: u64 = 64 * 1024;

/// 프로세스 종료를 확인하는 간격.
const EXIT_POLL: Duration = Duration::from_millis(5);

/// 실행 파일로 붙인 구현.
#[derive(Debug, Clone)]
pub struct External {
    program: PathBuf,
    timeout: Duration,
}

impl External {
    /// 실행 파일 경로로 만듭니다. 시간 제한은 [`DEFAULT_TIMEOUT`]입니다.
    pub fn new(program: impl Into<PathBuf>) -> External {
        External {
            program: program.into(),
            timeout: DEFAULT_TIMEOUT,
        }
    }

    /// 입력 하나의 시간 제한을 바꿉니다.
    pub fn with_timeout(self, timeout: Duration) -> External {
        External { timeout, ..self }
    }

    /// 입력 하나의 시간 제한.
    pub fn timeout(&self) -> Duration {
        self.timeout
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

/// 직접 자식을 강제 종료하고 회수합니다. 이미 끝났으면 회수만 합니다.
fn stop(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn run_program(program: &Path, target: Target, input: &Path, limit: Duration) -> Outcome {
    // 시계로 나타낼 수 없을 만큼 긴 제한(`--timeout`의 큰 초 값)은 마감 시각이 없고, 제한이 없는 것과 같습니다.
    let deadline = Instant::now().checked_add(limit);
    let mut child = match Command::new(program)
        .arg(target.as_str())
        .arg(input)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(e) => return Outcome::Failed(format!("실행 실패: {e}")),
    };
    let Some(stdout) = child.stdout.take() else {
        stop(&mut child);
        return Outcome::Failed("표준 출력 pipe가 없습니다".to_owned());
    };
    // 표준 출력은 다른 스레드가 끝까지 읽습니다. 이 스레드는 시간 제한만 지키고, 제한을 넘기면 읽기 스레드를
    // 기다리지 않습니다(자손이 pipe를 잡고 있으면 그 스레드는 자손이 끝날 때 끝납니다).
    let (sender, receiver) = mpsc::channel();
    let reader = std::thread::Builder::new().spawn(move || {
        let mut bytes = Vec::new();
        let read = stdout
            .take(MAX_OUTPUT_BYTES + 1)
            .read_to_end(&mut bytes)
            .map(|_| bytes);
        let _ = sender.send(read);
    });
    if let Err(e) = reader {
        stop(&mut child);
        return Outcome::Failed(format!("표준 출력 읽기 스레드: {e}"));
    }
    let timed_out = |child: &mut Child| {
        stop(child);
        Outcome::TimedOut { limit }
    };
    // 마감 시각이 없으면 `Duration::MAX`이고, `recv_timeout`은 그 값을 제한 없는 대기로 처리합니다.
    let remaining = deadline.map_or(Duration::MAX, |d| {
        d.saturating_duration_since(Instant::now())
    });
    let stdout = match receiver.recv_timeout(remaining) {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(e)) => {
            stop(&mut child);
            return Outcome::Failed(format!("표준 출력 읽기: {e}"));
        }
        Err(RecvTimeoutError::Timeout) => return timed_out(&mut child),
        Err(RecvTimeoutError::Disconnected) => {
            stop(&mut child);
            return Outcome::Failed("표준 출력 읽기 스레드가 끝났습니다".to_owned());
        }
    };
    if stdout.len() as u64 > MAX_OUTPUT_BYTES {
        stop(&mut child);
        return Outcome::Failed(format!("표준 출력이 {MAX_OUTPUT_BYTES} bytes를 넘습니다"));
    }
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if deadline.is_some_and(|d| Instant::now() >= d) => {
                return timed_out(&mut child)
            }
            Ok(None) => std::thread::sleep(EXIT_POLL),
            Err(e) => {
                stop(&mut child);
                return Outcome::Failed(format!("종료 대기: {e}"));
            }
        }
    }
    match String::from_utf8(stdout) {
        Ok(text) => parse_output(target, &text),
        Err(_) => Outcome::Failed("출력이 UTF-8이 아닙니다".to_owned()),
    }
}

impl Implementation for External {
    fn name(&self) -> String {
        format!("external:{}", self.program.display())
    }

    fn strict_error_names(&self) -> bool {
        false
    }

    fn run(&self, target: Target, input: Input<'_>) -> Outcome {
        match input {
            Input::Directory(dir) => run_program(&self.program, target, dir, self.timeout),
            Input::Bytes(bytes) => {
                let path = match scratch_file(bytes) {
                    Ok(path) => path,
                    Err(e) => return Outcome::Failed(format!("입력 파일: {e}")),
                };
                let outcome = run_program(&self.program, target, &path, self.timeout);
                let _ = std::fs::remove_file(&path);
                outcome
            }
        }
    }
}
