//! 파일 parser worker process 격리 interface (XVI.7.4, ADR-0143).
//!
//! 이미지·font 같은 신뢰하지 않는 파일 bytes의 parser를 앱 process 안([`ParserIsolation::InProcess`], 기본값) 또는 별도
//! worker process([`ParserIsolation::Worker`])에서 실행합니다. 어느 쪽이든 같은 parser 함수([`IsolatedJob::run`])가 같은
//! 결과를 냅니다. worker 쪽은 요청을 frame([`frame`])으로 보내고 응답 frame을 같은 codec으로 되읽습니다.
//!
//! - **정책**: 정책 값의 기본은 in-process입니다. worker는 정책 값([`ParserIsolation::from_flag`])으로 켭니다(ADR-0143
//!   결정 1). 앱·CLI·MCP의 호출 지점은 사용자 설정과 프로젝트 신뢰로 정책을 정합니다([`setting`], ADR-0160): 설정이
//!   없으면 신뢰하지 않은 프로젝트는 worker입니다.
//! - **상한**: 시간(host가 강제 종료), 메모리(worker allocator가 스스로 종료), 요청·응답 크기([`WorkerLimits`]).
//! - **진단**: worker가 signal·abort·메모리 상한·잘못된 응답으로 끝나도 host는 [`WorkerDiagnostic`]을 받고 계속
//!   실행됩니다.
//!
//! 이 crate는 parser 자체를 갖지 않습니다. job(요청·결과 codec과 parser 호출)은 parser를 가진 crate 위의
//! `tools/stellar-parser-worker`가 정의하고, worker 실행 파일도 같은 job으로 응답합니다.

use std::fmt;

/// 요청·응답 frame과 payload 기본 codec.
pub mod frame;

/// worker process 실행·감시와 실패 진단.
pub mod supervisor;

/// 사용자 설정과 프로젝트 신뢰로 정책을 정하는 규칙(ADR-0160).
pub mod setting;

pub use frame::{
    FrameError, ParserKind, PayloadReader, PayloadWriter, ReplyStatus, RequestFrame, ResponseFrame,
};
pub use setting::{IsolationSetting, FLAG_AUTO, SETTING_ENV, WORKER_PATH_ENV};
pub use supervisor::{
    run_worker, WorkerDiagnostic, WorkerExit, WorkerFailure, WorkerLimits, WorkerProcess,
    MEMORY_LIMIT_EXIT_CODE, WORKER_PROGRAM_NAME,
};

/// parser 실행 위치 정책.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ParserIsolation {
    /// 앱 process 안에서 실행합니다(기본값).
    #[default]
    InProcess,
    /// 요청마다 worker process를 띄워 실행합니다.
    Worker(WorkerProcess),
}

/// 정책 flag 값.
pub const FLAG_IN_PROCESS: &str = "in-process";
/// 정책 flag 값.
pub const FLAG_WORKER: &str = "worker";

/// 알 수 없는 정책 flag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownIsolationFlag(pub String);

impl fmt::Display for UnknownIsolationFlag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "parser 격리 값 `{}`을(를) 모릅니다({FLAG_IN_PROCESS}·{FLAG_WORKER}, 설정은 {FLAG_AUTO}도 받음)",
            self.0
        )
    }
}

impl std::error::Error for UnknownIsolationFlag {}

impl ParserIsolation {
    /// 설정 flag 값에서 정책을 만듭니다. `worker`이면 주어진 worker를 씁니다.
    pub fn from_flag(
        flag: &str,
        worker: impl FnOnce() -> WorkerProcess,
    ) -> Result<ParserIsolation, UnknownIsolationFlag> {
        match flag {
            FLAG_IN_PROCESS => Ok(ParserIsolation::InProcess),
            FLAG_WORKER => Ok(ParserIsolation::Worker(worker())),
            other => Err(UnknownIsolationFlag(other.to_string())),
        }
    }

    /// 정책 flag 값.
    pub fn flag(&self) -> &'static str {
        match self {
            ParserIsolation::InProcess => FLAG_IN_PROCESS,
            ParserIsolation::Worker(_) => FLAG_WORKER,
        }
    }
}

/// worker로 옮길 수 있는 parser 작업 하나.
///
/// 구현은 요청 값 → bytes → 요청 값, 결과 값 → bytes → 결과 값이 같은 값으로 돌아오게 해야 합니다(왕복 시험).
pub trait IsolatedJob: Sized {
    /// 이 작업의 parser 종류.
    const KIND: ParserKind;
    /// parser 결과.
    type Output;
    /// parser가 입력을 거부한 typed error.
    type Rejection;

    /// parser를 실행합니다. in-process 정책과 worker가 모두 이 함수를 부릅니다.
    fn run(&self) -> Result<Self::Output, Self::Rejection>;
    /// 요청 payload.
    fn encode_request(&self) -> Vec<u8>;
    /// 요청 payload를 해석합니다(worker 쪽).
    fn decode_request(payload: &[u8]) -> Result<Self, FrameError>;
    /// 결과 payload.
    fn encode_output(output: &Self::Output) -> Vec<u8>;
    /// 결과 payload를 해석합니다(host 쪽).
    fn decode_output(payload: &[u8]) -> Result<Self::Output, FrameError>;
    /// 거부 payload.
    fn encode_rejection(rejection: &Self::Rejection) -> Vec<u8>;
    /// 거부 payload를 해석합니다(host 쪽).
    fn decode_rejection(payload: &[u8]) -> Result<Self::Rejection, FrameError>;
}

/// parser 결과 또는 typed 거부.
pub type JobOutcome<J> = Result<<J as IsolatedJob>::Output, <J as IsolatedJob>::Rejection>;

/// 정책에 따라 작업을 실행합니다. worker 실패(crash·상한·잘못된 응답)는 `Err(WorkerDiagnostic)`이고, parser 결과와
/// typed 거부는 `Ok` 안에 있습니다.
pub fn run_isolated<J: IsolatedJob>(
    policy: &ParserIsolation,
    job: &J,
) -> Result<JobOutcome<J>, WorkerDiagnostic> {
    let process = match policy {
        ParserIsolation::InProcess => return Ok(job.run()),
        ParserIsolation::Worker(process) => process,
    };
    let request = RequestFrame {
        kind: J::KIND,
        memory_limit: process.limits.memory_bytes,
        payload: job.encode_request(),
    };
    let started = std::time::Instant::now();
    let reply = run_worker(process, &request)?;
    let decoded = match reply.status {
        ReplyStatus::Parsed => J::decode_output(&reply.payload).map(Ok),
        ReplyStatus::Rejected => J::decode_rejection(&reply.payload).map(Err),
        // run_worker가 BadRequest를 진단으로 바꿉니다.
        ReplyStatus::BadRequest => Err(FrameError::Invalid("BadRequest 응답")),
    };
    decoded.map_err(|error| WorkerDiagnostic {
        kind: J::KIND,
        failure: WorkerFailure::MalformedReply(error),
        exit: Some(WorkerExit::Code(0)),
        elapsed: started.elapsed(),
        stderr_excerpt: String::new(),
    })
}

/// worker 쪽: 요청 payload 하나에 응답 frame을 만듭니다.
///
/// worker 메모리 상한 안에 들도록, 요청 payload는 job으로 해석한 직후, job(입력 bytes)은 parser 실행 직후 놓습니다.
/// 그래서 입력·parser 결과·응답 payload가 한꺼번에 살아 있지 않습니다.
pub fn respond<J: IsolatedJob>(payload: Vec<u8>) -> ResponseFrame {
    let decoded = J::decode_request(&payload);
    drop(payload);
    let (status, payload) = match decoded {
        Err(error) => (ReplyStatus::BadRequest, error.to_string().into_bytes()),
        Ok(job) => {
            let outcome = job.run();
            drop(job);
            match outcome {
                Ok(output) => (ReplyStatus::Parsed, J::encode_output(&output)),
                Err(rejection) => (ReplyStatus::Rejected, J::encode_rejection(&rejection)),
            }
        }
    };
    ResponseFrame {
        kind: J::KIND,
        status,
        payload,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 홀수를 거부하고 짝수의 절반을 돌려주는 시험용 parser.
    #[derive(Debug, PartialEq)]
    struct Halve(u32);

    impl IsolatedJob for Halve {
        const KIND: ParserKind = ParserKind::FontProbe;
        type Output = u32;
        type Rejection = String;

        fn run(&self) -> Result<u32, String> {
            if self.0.is_multiple_of(2) {
                Ok(self.0 / 2)
            } else {
                Err(format!("{} is odd", self.0))
            }
        }
        fn encode_request(&self) -> Vec<u8> {
            self.0.to_le_bytes().to_vec()
        }
        fn decode_request(payload: &[u8]) -> Result<Halve, FrameError> {
            let mut reader = PayloadReader::new(payload);
            let value = reader.u32()?;
            reader.finish()?;
            Ok(Halve(value))
        }
        fn encode_output(output: &u32) -> Vec<u8> {
            output.to_le_bytes().to_vec()
        }
        fn decode_output(payload: &[u8]) -> Result<u32, FrameError> {
            let mut reader = PayloadReader::new(payload);
            let value = reader.u32()?;
            reader.finish()?;
            Ok(value)
        }
        fn encode_rejection(rejection: &String) -> Vec<u8> {
            let mut writer = PayloadWriter::new();
            writer.str(rejection);
            writer.finish()
        }
        fn decode_rejection(payload: &[u8]) -> Result<String, FrameError> {
            let mut reader = PayloadReader::new(payload);
            let text = reader.str()?.to_string();
            reader.finish()?;
            Ok(text)
        }
    }

    #[test]
    fn default_policy_is_in_process_and_flags_round_trip() {
        assert_eq!(ParserIsolation::default(), ParserIsolation::InProcess);
        let worker = || WorkerProcess::new("/bin/false");
        for flag in [FLAG_IN_PROCESS, FLAG_WORKER] {
            assert_eq!(
                ParserIsolation::from_flag(flag, worker).unwrap().flag(),
                flag
            );
        }
        assert_eq!(
            ParserIsolation::from_flag("sandbox", worker),
            Err(UnknownIsolationFlag("sandbox".into()))
        );
    }

    #[test]
    fn in_process_policy_runs_the_parser_directly() {
        let policy = ParserIsolation::InProcess;
        assert_eq!(run_isolated(&policy, &Halve(8)), Ok(Ok(4)));
        assert_eq!(run_isolated(&policy, &Halve(3)), Ok(Err("3 is odd".into())));
    }

    #[test]
    fn worker_reply_is_the_same_outcome_as_in_process() {
        for value in [0, 3, 8, u32::MAX] {
            let request = Halve(value).encode_request();
            let reply = respond::<Halve>(request);
            let decoded = match reply.status {
                ReplyStatus::Parsed => Ok(Halve::decode_output(&reply.payload).unwrap()),
                ReplyStatus::Rejected => Err(Halve::decode_rejection(&reply.payload).unwrap()),
                ReplyStatus::BadRequest => panic!("요청을 읽어야 합니다"),
            };
            assert_eq!(decoded, Halve(value).run());
        }
        let bad = respond::<Halve>(vec![1, 2]);
        assert_eq!(bad.status, ReplyStatus::BadRequest);
        assert_eq!(bad.kind, ParserKind::FontProbe);
    }

    #[cfg(unix)]
    #[test]
    fn worker_policy_maps_a_crash_to_a_diagnostic() {
        let process = WorkerProcess {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "kill -SEGV $$".into()],
            limits: WorkerLimits::default(),
        };
        let diag = run_isolated(&ParserIsolation::Worker(process), &Halve(8)).unwrap_err();
        assert_eq!(diag.failure, WorkerFailure::Crashed);
        assert_eq!(diag.kind, ParserKind::FontProbe);
    }
}
