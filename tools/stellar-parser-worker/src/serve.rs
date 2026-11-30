//! worker 실행 파일의 요청 하나 처리.

use std::fmt;
use std::io::{self, Read, Write};

use stellar_assets::isolate::frame::{read_payload, read_request_header};
use stellar_assets::isolate::{respond, FrameError, ParserKind, ResponseFrame};

use crate::font::FontProbeJob;
use crate::png::{PngCheckJob, PngDecodeJob};

/// 요청 payload 상한(byte). host 기본 요청 상한과 같은 크기입니다. 실제 할당은 요청의 메모리 상한이 다시 막습니다.
pub const MAX_REQUEST_PAYLOAD: u64 = 512 << 20;

/// 요청 frame을 읽지 못했을 때의 종료 code.
pub const SERVE_FAILURE_EXIT_CODE: u8 = 65;

/// 인자를 받았을 때의 종료 code(사용법 오류).
pub const USAGE_EXIT_CODE: u8 = 64;

/// 처리 실패. worker 실행 파일은 응답 없이 [`SERVE_FAILURE_EXIT_CODE`]로 끝납니다.
#[derive(Debug)]
pub enum ServeError {
    /// 요청 frame이 잘못되었습니다.
    Frame(FrameError),
    /// 응답을 쓰지 못했습니다.
    Write(io::Error),
}

impl fmt::Display for ServeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ServeError::Frame(error) => write!(f, "요청 frame 오류: {error}"),
            ServeError::Write(error) => write!(f, "응답 쓰기 실패: {error}"),
        }
    }
}

impl std::error::Error for ServeError {}

/// parser 종류에 맞는 job으로 응답 frame을 만듭니다.
pub fn dispatch(kind: ParserKind, payload: Vec<u8>) -> ResponseFrame {
    match kind {
        ParserKind::PngDecode => respond::<PngDecodeJob>(payload),
        ParserKind::FontProbe => respond::<FontProbeJob>(payload),
        ParserKind::PngCheck => respond::<PngCheckJob>(payload),
    }
}

/// 요청 하나를 읽고 응답합니다. header를 읽은 직후 `set_memory_limit`으로 상한을 정하므로 payload부터 상한 안입니다.
pub fn serve(
    input: &mut impl Read,
    output: &mut impl Write,
    set_memory_limit: impl FnOnce(u64),
) -> Result<(), ServeError> {
    let header = read_request_header(input).map_err(ServeError::Frame)?;
    set_memory_limit(header.memory_limit);
    let payload =
        read_payload(input, header.payload_len, MAX_REQUEST_PAYLOAD).map_err(ServeError::Frame)?;
    let reply = dispatch(header.kind, payload);
    reply.write_to(output).map_err(ServeError::Write)
}

#[cfg(test)]
mod tests {
    use super::*;
    use stellar_assets::isolate::{ReplyStatus, RequestFrame};

    #[test]
    fn serve_reads_one_request_sets_the_limit_and_writes_one_reply() {
        let request = RequestFrame {
            kind: ParserKind::PngDecode,
            memory_limit: 12345,
            payload: b"junk".to_vec(),
        }
        .encode();
        let mut out = Vec::new();
        let mut limit = None;
        serve(&mut &request[..], &mut out, |l| limit = Some(l)).unwrap();
        assert_eq!(limit, Some(12345));
        let reply = ResponseFrame::decode(&out).unwrap();
        assert_eq!(reply.kind, ParserKind::PngDecode);
        assert_eq!(reply.status, ReplyStatus::BadRequest);
    }

    #[test]
    fn truncated_frames_fail_without_a_reply() {
        let request = RequestFrame {
            kind: ParserKind::FontProbe,
            memory_limit: 0,
            payload: vec![0; 32],
        }
        .encode();
        for len in [0, 10, 24, 40] {
            let mut out = Vec::new();
            let result = serve(&mut &request[..len], &mut out, |_| {});
            assert!(matches!(
                result,
                Err(ServeError::Frame(FrameError::Truncated))
            ));
            assert!(out.is_empty());
        }
    }
}
