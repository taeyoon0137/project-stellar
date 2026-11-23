//! `stellar-parser-worker` 실행 파일 (XVI.7.4, ADR-0143).
//!
//! 인자 없이 실행합니다. stdin의 요청 frame 하나를 처리하고 stdout에 응답 frame 하나를 쓴 뒤 끝납니다.

use std::io;
use std::process::ExitCode;

use stellar_parser_worker::alloc::CappedAllocator;
use stellar_parser_worker::serve::{serve, SERVE_FAILURE_EXIT_CODE, USAGE_EXIT_CODE};

#[global_allocator]
static ALLOCATOR: CappedAllocator = CappedAllocator::new();

fn main() -> ExitCode {
    if std::env::args_os().len() > 1 {
        eprintln!("사용법: stellar-parser-worker < 요청 frame > 응답 frame (인자 없음)");
        return ExitCode::from(USAGE_EXIT_CODE);
    }
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    match serve(&mut input, &mut output, |limit| ALLOCATOR.set_limit(limit)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("stellar-parser-worker: {error}");
            ExitCode::from(SERVE_FAILURE_EXIT_CODE)
        }
    }
}
