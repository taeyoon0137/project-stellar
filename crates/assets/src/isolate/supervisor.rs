//! parser worker process 실행·감시와 실패 진단 (ADR-0143 결정 3·4).
//!
//! 요청 한 번에 worker process 하나를 띄웁니다. 요청 frame은 이름 없는 임시 파일로 worker stdin에 넘기고(host는 pipe에
//! 쓰지 않음), stdout(응답)과 stderr(진단 발췌)를 별도 thread가 상한까지 읽고, 이 thread는 시간 상한까지 종료를
//! 기다립니다. 상한을 넘거나 응답이 상한보다 길면
//! worker를 강제 종료합니다. worker가 어떻게 끝나든(signal·abort·메모리 상한·잘못된 응답) host는 [`WorkerDiagnostic`]을
//! 받고 계속 실행됩니다.
//!
//! worker 환경은 비웁니다(`env_clear`), 작업 폴더는 `/`입니다. worker에게는 파일 경로가 아니라 bytes만 넘깁니다.

use std::ffi::OsString;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::frame::{FrameError, ParserKind, ReplyStatus, RequestFrame, ResponseFrame};

/// worker가 메모리 상한에 닿았을 때 쓰는 종료 code(ADR-0143 결정 4). worker의 allocator가 `_exit`로 바로 끝냅니다.
pub const MEMORY_LIMIT_EXIT_CODE: i32 = 86;

/// stderr 발췌 상한(byte). 나머지는 읽어 버립니다.
pub const STDERR_EXCERPT_BYTES: usize = 4096;

/// worker 실행 상한. 값은 잠정값입니다(ADR-0143 결정 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkerLimits {
    /// 시작부터 응답 끝까지의 wall-clock 상한. 넘으면 강제 종료합니다.
    pub timeout: Duration,
    /// worker가 스스로 지키는 heap 상한(byte). 0이면 상한이 없습니다.
    pub memory_bytes: u64,
    /// 요청 frame 상한(byte). 넘으면 worker를 띄우지 않습니다.
    pub max_request_bytes: u64,
    /// 응답 frame 상한(byte). 넘으면 강제 종료합니다.
    pub max_response_bytes: u64,
}

impl Default for WorkerLimits {
    fn default() -> WorkerLimits {
        WorkerLimits {
            timeout: Duration::from_secs(10),
            memory_bytes: 1 << 30,
            // `config/asset-import.yaml`의 단일 파일 상한(512 MiB)에 header 여유를 둡니다.
            max_request_bytes: (512 << 20) + 4096,
            // PNG decoder 최대 출력(64 Mi pixel × 4 byte)에 색 정보·header 여유를 둡니다.
            max_response_bytes: (256 << 20) + (32 << 20),
        }
    }
}

/// 실행할 worker program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerProcess {
    /// 실행 파일 경로.
    pub program: PathBuf,
    /// 인자.
    pub args: Vec<OsString>,
    /// 실행 상한.
    pub limits: WorkerLimits,
}

impl WorkerProcess {
    /// 기본 상한으로 program을 씁니다.
    pub fn new(program: impl Into<PathBuf>) -> WorkerProcess {
        WorkerProcess {
            program: program.into(),
            args: Vec::new(),
            limits: WorkerLimits::default(),
        }
    }

    /// 현재 실행 파일과 같은 폴더의 `stellar-parser-worker`를 씁니다(앱·CLI 묶음 배치).
    pub fn beside_current_exe() -> io::Result<WorkerProcess> {
        let exe = std::env::current_exe()?;
        let dir = exe
            .parent()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "실행 파일 폴더가 없습니다"))?;
        Ok(WorkerProcess::new(dir.join(WORKER_PROGRAM_NAME)))
    }
}

/// worker 실행 파일 이름.
pub const WORKER_PROGRAM_NAME: &str = "stellar-parser-worker";

/// worker 종료 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerExit {
    /// 종료 code.
    Code(i32),
    /// signal로 끝났습니다(unix).
    Signal(i32),
    /// 종료 상태를 알 수 없습니다.
    Unknown,
}

impl WorkerExit {
    fn from_status(status: ExitStatus) -> WorkerExit {
        if let Some(code) = status.code() {
            return WorkerExit::Code(code);
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            if let Some(signal) = status.signal() {
                return WorkerExit::Signal(signal);
            }
        }
        WorkerExit::Unknown
    }
}

impl fmt::Display for WorkerExit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WorkerExit::Code(code) => write!(f, "종료 code {code}"),
            WorkerExit::Signal(signal) => write!(f, "signal {signal}"),
            WorkerExit::Unknown => f.write_str("알 수 없는 종료"),
        }
    }
}

/// worker 실패 원인.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerFailure {
    /// 요청 frame이 상한을 넘어 worker를 띄우지 않았습니다.
    RequestTooLarge {
        /// 요청 frame 길이.
        len: u64,
        /// 상한.
        limit: u64,
    },
    /// worker를 띄우지 못했습니다.
    SpawnFailed(io::ErrorKind),
    /// 시간 상한을 넘어 강제 종료했습니다.
    TimedOut,
    /// worker가 메모리 상한에 닿아 스스로 끝났습니다.
    MemoryLimitExceeded,
    /// 응답이 상한보다 길어 강제 종료했습니다.
    ReplyTooLarge {
        /// 상한.
        limit: u64,
    },
    /// worker가 signal·비정상 code로 끝났습니다(panic·abort·segfault 등).
    Crashed,
    /// worker가 정상 종료했지만 응답을 쓰지 않았습니다.
    NoReply,
    /// 응답 frame·payload가 형식에 어긋납니다.
    MalformedReply(FrameError),
    /// 응답의 parser 종류가 요청과 다릅니다.
    KindMismatch {
        /// 응답이 밝힌 종류.
        replied: ParserKind,
    },
    /// worker가 요청 payload를 읽지 못했다고 답했습니다.
    BadRequest(String),
    /// worker 감시 중 입출력 실패.
    Io(io::ErrorKind),
}

impl fmt::Display for WorkerFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WorkerFailure::RequestTooLarge { len, limit } => {
                write!(f, "요청 {len} byte가 상한 {limit} byte를 넘습니다")
            }
            WorkerFailure::SpawnFailed(kind) => write!(f, "worker를 시작하지 못했습니다: {kind}"),
            WorkerFailure::TimedOut => f.write_str("시간 상한을 넘어 worker를 종료했습니다"),
            WorkerFailure::MemoryLimitExceeded => {
                f.write_str("worker가 메모리 상한에 닿아 종료했습니다")
            }
            WorkerFailure::ReplyTooLarge { limit } => {
                write!(f, "응답이 상한 {limit} byte를 넘어 worker를 종료했습니다")
            }
            WorkerFailure::Crashed => f.write_str("worker가 비정상 종료했습니다"),
            WorkerFailure::NoReply => f.write_str("worker가 응답 없이 종료했습니다"),
            WorkerFailure::MalformedReply(error) => {
                write!(f, "worker 응답이 잘못되었습니다: {error}")
            }
            WorkerFailure::KindMismatch { replied } => {
                write!(f, "worker 응답 종류 {replied}가 요청과 다릅니다")
            }
            WorkerFailure::BadRequest(reason) => {
                write!(f, "worker가 요청을 읽지 못했습니다: {reason}")
            }
            WorkerFailure::Io(kind) => write!(f, "worker 입출력 실패: {kind}"),
        }
    }
}

/// worker 실패 진단. host는 이 값을 받고 계속 실행됩니다.
///
/// stderr 발췌는 로컬 진단용입니다. worker는 경로·프로젝트 정보를 받지 않지만, 원격 전송 전에는 진단 scanner(XVI.8.2)를
/// 거칩니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerDiagnostic {
    /// 요청한 parser 종류.
    pub kind: ParserKind,
    /// 실패 원인.
    pub failure: WorkerFailure,
    /// worker 종료 상태(띄우지 않았으면 `None`).
    pub exit: Option<WorkerExit>,
    /// 시작부터 판정까지 걸린 시간.
    pub elapsed: Duration,
    /// stderr 앞부분(최대 [`STDERR_EXCERPT_BYTES`], UTF-8 손실 변환).
    pub stderr_excerpt: String,
}

impl fmt::Display for WorkerDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} parser worker: {}", self.kind, self.failure)?;
        if let Some(exit) = self.exit {
            write!(f, " ({exit})")?;
        }
        Ok(())
    }
}

impl std::error::Error for WorkerDiagnostic {}

/// 요청 frame 하나를 worker process에서 실행하고 응답 frame을 돌려줍니다.
///
/// 응답의 상태가 [`ReplyStatus::BadRequest`]이면 진단으로 바꿉니다. `Parsed`·`Rejected` payload 해석은 호출자 몫입니다.
pub fn run_worker(
    process: &WorkerProcess,
    request: &RequestFrame,
) -> Result<ResponseFrame, WorkerDiagnostic> {
    let start = Instant::now();
    let kind = request.kind;
    let limits = process.limits;
    let diagnostic = |failure, exit, stderr_excerpt| WorkerDiagnostic {
        kind,
        failure,
        exit,
        elapsed: start.elapsed(),
        stderr_excerpt,
    };
    let len = request.encoded_len();
    if len > limits.max_request_bytes {
        return Err(diagnostic(
            WorkerFailure::RequestTooLarge {
                len,
                limit: limits.max_request_bytes,
            },
            None,
            String::new(),
        ));
    }
    let stdin = request_file(request)
        .map_err(|e| diagnostic(WorkerFailure::Io(e.kind()), None, String::new()))?;
    let mut child = Command::new(&process.program)
        .args(&process.args)
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::from(stdin))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| diagnostic(WorkerFailure::SpawnFailed(e.kind()), None, String::new()))?;

    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(diagnostic(
            WorkerFailure::Io(io::ErrorKind::BrokenPipe),
            None,
            String::new(),
        ));
    };
    let overflow = Arc::new(AtomicBool::new(false));
    let (reply_tx, reply_rx) = mpsc::channel();
    {
        let overflow = Arc::clone(&overflow);
        let limit = limits.max_response_bytes;
        thread::spawn(move || {
            let mut out = Vec::new();
            let result = stdout.take(limit.saturating_add(1)).read_to_end(&mut out);
            if out.len() as u64 > limit {
                // 읽기 끝을 닫으면 worker의 다음 쓰기는 실패합니다. 감시 loop가 강제 종료합니다.
                overflow.store(true, Ordering::SeqCst);
            }
            let _ = reply_tx.send(result.map(|_| out).map_err(|e| e.kind()));
        });
    }
    let (err_tx, err_rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = err_tx.send(read_excerpt(stderr));
    });

    let deadline = start + limits.timeout;
    let mut poll = Duration::from_millis(1);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(diagnostic(
                    WorkerFailure::Io(error.kind()),
                    None,
                    String::new(),
                ));
            }
        }
        let early = if overflow.load(Ordering::SeqCst) {
            Some(WorkerFailure::ReplyTooLarge {
                limit: limits.max_response_bytes,
            })
        } else if Instant::now() >= deadline {
            Some(WorkerFailure::TimedOut)
        } else {
            None
        };
        if let Some(failure) = early {
            let _ = child.kill();
            let exit = child.wait().ok().map(WorkerExit::from_status);
            let excerpt = err_rx
                .recv_timeout(Duration::from_millis(200))
                .unwrap_or_default();
            return Err(diagnostic(failure, exit, excerpt));
        }
        thread::sleep(poll.min(deadline.saturating_duration_since(Instant::now())));
        poll = (poll * 2).min(Duration::from_millis(10));
    };

    let exit = WorkerExit::from_status(status);
    // worker가 끝났으면 pipe가 닫혀 두 thread도 곧 끝납니다. 손자 process가 pipe를 쥐고 있으면 남은 시간까지만 기다립니다.
    let remaining = deadline
        .saturating_duration_since(Instant::now())
        .max(Duration::from_millis(200));
    let excerpt = err_rx.recv_timeout(remaining).unwrap_or_default();
    let fail = |failure| Err(diagnostic(failure, Some(exit), excerpt.clone()));
    let reply = reply_rx.recv_timeout(remaining);
    if overflow.load(Ordering::SeqCst) {
        return fail(WorkerFailure::ReplyTooLarge {
            limit: limits.max_response_bytes,
        });
    }
    if exit == WorkerExit::Code(MEMORY_LIMIT_EXIT_CODE) {
        return fail(WorkerFailure::MemoryLimitExceeded);
    }
    if !status.success() {
        return fail(WorkerFailure::Crashed);
    }
    let bytes = match reply {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(kind)) => return fail(WorkerFailure::Io(kind)),
        Err(_) => return fail(WorkerFailure::TimedOut),
    };
    if bytes.is_empty() {
        return fail(WorkerFailure::NoReply);
    }
    let frame = match ResponseFrame::decode_owned(bytes) {
        Ok(frame) => frame,
        Err(error) => return fail(WorkerFailure::MalformedReply(error)),
    };
    if frame.kind != kind {
        return fail(WorkerFailure::KindMismatch {
            replied: frame.kind,
        });
    }
    if frame.status == ReplyStatus::BadRequest {
        let reason = String::from_utf8_lossy(&frame.payload).into_owned();
        return fail(WorkerFailure::BadRequest(reason));
    }
    Ok(frame)
}

/// 요청 frame을 담은 이름 없는 임시 파일(offset 0). worker의 stdin이 됩니다.
///
/// host는 pipe에 쓰지 않습니다. 앱 셸처럼 SIGPIPE를 무시하지 않는 host에서, 요청을 다 읽기 전에 끝난 worker의 pipe에 쓰면
/// host가 SIGPIPE로 끝나기 때문입니다(ADR-0143 결정 3). 파일은 `0600`·`create_new`로 만들고 쓰기 전에 이름을 지우므로
/// 남지 않습니다. payload는 따로 이어 붙이지 않고 파일에 바로 씁니다(큰 요청의 복사 1벌을 줄임).
fn request_file(request: &RequestFrame) -> io::Result<File> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    for _ in 0..16 {
        let name = format!(
            "stellar-parser-request-{}-{}-{nanos}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let path = dir.join(name);
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = match options.open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        std::fs::remove_file(&path)?;
        request.write_to(&mut file)?;
        file.seek(SeekFrom::Start(0))?;
        return Ok(file);
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "임시 요청 파일 이름을 고르지 못했습니다",
    ))
}

/// 앞 [`STDERR_EXCERPT_BYTES`]만 남기고 나머지는 EOF까지 읽어 버립니다(worker가 stderr 쓰기에서 막히지 않게).
fn read_excerpt(mut stderr: impl Read) -> String {
    let mut kept = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        match stderr.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let room = STDERR_EXCERPT_BYTES.saturating_sub(kept.len());
                kept.extend_from_slice(&buf[..n.min(room)]);
            }
        }
    }
    String::from_utf8_lossy(&kept).into_owned()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// `/bin/sh -c <script>`로 worker 흉내를 냅니다. 환경이 비어 있으므로 외부 명령은 절대 경로로 씁니다.
    fn shell(script: &str, limits: WorkerLimits) -> WorkerProcess {
        WorkerProcess {
            program: PathBuf::from("/bin/sh"),
            args: vec!["-c".into(), script.into()],
            limits,
        }
    }

    fn request() -> RequestFrame {
        RequestFrame {
            kind: ParserKind::PngDecode,
            memory_limit: 0,
            payload: b"payload".to_vec(),
        }
    }

    fn quick() -> WorkerLimits {
        WorkerLimits {
            timeout: Duration::from_secs(5),
            ..WorkerLimits::default()
        }
    }

    fn failure(process: &WorkerProcess) -> WorkerDiagnostic {
        run_worker(process, &request()).expect_err("실패해야 합니다")
    }

    #[test]
    fn worker_killed_by_a_signal_is_reported_and_the_host_keeps_running() {
        let diag = failure(&shell("echo 'parser fault' >&2; kill -SEGV $$", quick()));
        assert_eq!(diag.failure, WorkerFailure::Crashed);
        assert_eq!(diag.exit, Some(WorkerExit::Signal(11)));
        assert!(diag.stderr_excerpt.contains("parser fault"));
        assert_eq!(diag.kind, ParserKind::PngDecode);
        // 같은 host에서 다음 요청이 그대로 실행됩니다.
        let again = failure(&shell("kill -ABRT $$", quick()));
        assert_eq!(again.exit, Some(WorkerExit::Signal(6)));
    }

    #[test]
    fn nonzero_exit_memory_limit_code_and_silent_exit_are_distinguished() {
        assert_eq!(
            failure(&shell("exit 101", quick())).failure,
            WorkerFailure::Crashed
        );
        let memory = failure(&shell("exit 86", quick()));
        assert_eq!(memory.failure, WorkerFailure::MemoryLimitExceeded);
        assert_eq!(memory.exit, Some(WorkerExit::Code(MEMORY_LIMIT_EXIT_CODE)));
        assert_eq!(
            failure(&shell("exit 0", quick())).failure,
            WorkerFailure::NoReply
        );
    }

    #[test]
    fn hung_worker_is_killed_at_the_deadline() {
        let limits = WorkerLimits {
            timeout: Duration::from_millis(300),
            ..WorkerLimits::default()
        };
        let started = Instant::now();
        let diag = failure(&shell("exec /bin/sleep 30", limits));
        assert_eq!(diag.failure, WorkerFailure::TimedOut);
        assert_eq!(diag.exit, Some(WorkerExit::Signal(9)));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn oversized_reply_is_cut_and_the_worker_killed() {
        let limits = WorkerLimits {
            max_response_bytes: 64 * 1024,
            ..quick()
        };
        let diag = failure(&shell("exec /usr/bin/yes", limits));
        assert_eq!(
            diag.failure,
            WorkerFailure::ReplyTooLarge { limit: 64 * 1024 }
        );
    }

    #[test]
    fn garbage_reply_and_wrong_kind_are_malformed() {
        let diag = failure(&shell("printf 'not a frame at all, definitely'", quick()));
        assert_eq!(
            diag.failure,
            WorkerFailure::MalformedReply(FrameError::BadMagic)
        );
        let font_reply = ResponseFrame {
            kind: ParserKind::FontProbe,
            status: ReplyStatus::Parsed,
            payload: Vec::new(),
        }
        .encode();
        let escaped: String = font_reply.iter().map(|b| format!("\\{b:03o}")).collect();
        let diag = failure(&shell(&format!("printf '{escaped}'"), quick()));
        assert_eq!(
            diag.failure,
            WorkerFailure::KindMismatch {
                replied: ParserKind::FontProbe
            }
        );
    }

    #[test]
    fn echoed_reply_frame_is_returned() {
        let reply = ResponseFrame {
            kind: ParserKind::PngDecode,
            status: ReplyStatus::Rejected,
            payload: b"why".to_vec(),
        };
        let escaped: String = reply
            .encode()
            .iter()
            .map(|b| format!("\\{b:03o}"))
            .collect();
        // 요청을 다 읽고 응답합니다.
        let script = format!("/bin/cat >/dev/null; printf '{escaped}'");
        assert_eq!(run_worker(&shell(&script, quick()), &request()), Ok(reply));
    }

    #[test]
    fn oversized_request_and_missing_program_never_reach_a_worker() {
        let limits = WorkerLimits {
            max_request_bytes: 8,
            ..quick()
        };
        let diag = failure(&shell("exit 0", limits));
        assert!(matches!(
            diag.failure,
            WorkerFailure::RequestTooLarge { limit: 8, .. }
        ));
        assert_eq!(diag.exit, None);
        let missing = WorkerProcess::new("/nonexistent/stellar-parser-worker");
        assert_eq!(
            failure(&missing).failure,
            WorkerFailure::SpawnFailed(io::ErrorKind::NotFound)
        );
    }

    #[test]
    fn stderr_excerpt_is_bounded() {
        let script =
            "i=0; while [ $i -lt 2000 ]; do echo 0123456789abcdef >&2; i=$((i+1)); done; exit 3";
        let diag = failure(&shell(script, quick()));
        assert_eq!(diag.failure, WorkerFailure::Crashed);
        assert_eq!(diag.exit, Some(WorkerExit::Code(3)));
        assert_eq!(diag.stderr_excerpt.len(), STDERR_EXCERPT_BYTES);
    }

    #[test]
    fn request_reaches_stdin_through_an_unlinked_private_file() {
        // worker가 요청을 하나도 읽지 않고 끝나도 host는 pipe에 쓰지 않으므로 SIGPIPE가 없습니다.
        let diag = failure(&shell("exit 7", quick()));
        assert_eq!(diag.exit, Some(WorkerExit::Code(7)));
        let file = request_file(&request()).unwrap();
        let mut written = Vec::new();
        (&file).read_to_end(&mut written).unwrap();
        assert_eq!(written, request().encode());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = file.metadata().unwrap();
            assert_eq!(meta.nlink(), 0, "이름이 남지 않습니다");
            assert_eq!(meta.mode() & 0o777, 0o600);
        }
        let prefix = format!("stellar-parser-request-{}-", std::process::id());
        let left = std::fs::read_dir(std::env::temp_dir())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
            .count();
        assert_eq!(left, 0);
    }

    #[test]
    fn worker_environment_is_cleared() {
        std::env::var_os("PATH").expect("test 환경에는 PATH가 있습니다");
        let reply = ResponseFrame {
            kind: ParserKind::PngDecode,
            status: ReplyStatus::Parsed,
            payload: Vec::new(),
        };
        let escaped: String = reply
            .encode()
            .iter()
            .map(|b| format!("\\{b:03o}"))
            .collect();
        let script = format!("[ -z \"${{HOME}}\" ] && [ \"$(pwd)\" = / ] && printf '{escaped}'");
        assert_eq!(run_worker(&shell(&script, quick()), &request()), Ok(reply));
    }
}
