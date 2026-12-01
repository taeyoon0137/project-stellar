//! parser worker 요청·응답 frame과 payload 기본 codec (ADR-0143 결정 3).
//!
//! 모든 정수는 little-endian 고정 폭입니다. frame header는 24 byte이고 그 뒤에 payload가 옵니다.
//!
//! | 위치 | 요청(host → worker stdin) | 응답(worker stdout → host) |
//! |---|---|---|
//! | 0..4 | magic `SPWQ` | magic `SPWR` |
//! | 4..6 | 판 번호 [`FRAME_VERSION`] | 판 번호 |
//! | 6..8 | [`ParserKind`] code | 요청과 같은 [`ParserKind`] code |
//! | 8..16 | worker 메모리 상한(byte) | 2 byte [`ReplyStatus`] code + 6 byte 0 |
//! | 16..24 | payload 길이 | payload 길이 |
//!
//! payload 안의 값은 [`PayloadWriter`]·[`PayloadReader`]로만 씁니다. 가변 길이 값은 `u64` 길이를 앞에 둡니다.

use std::fmt;
use std::io::{self, Read};

/// frame 판 번호. 호환되지 않게 바꾸면 올립니다.
pub const FRAME_VERSION: u16 = 1;

/// frame header 길이.
pub const HEADER_LEN: usize = 24;

const REQUEST_MAGIC: [u8; 4] = *b"SPWQ";
const REPLY_MAGIC: [u8; 4] = *b"SPWR";

/// worker가 실행할 parser 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParserKind {
    /// PNG decode(`stellar-export` PNG decoder).
    PngDecode,
    /// font face 검사(`stellar-text` font probe).
    FontProbe,
    /// PNG 검사: decode를 끝까지 실행하고 pixel 없이 크기·형식만 돌려줍니다(ADR-0160 결정 5).
    PngCheck,
}

impl ParserKind {
    /// 모든 종류(code 순).
    pub const ALL: [ParserKind; 3] = [
        ParserKind::PngDecode,
        ParserKind::FontProbe,
        ParserKind::PngCheck,
    ];

    /// frame code.
    pub const fn code(self) -> u16 {
        match self {
            ParserKind::PngDecode => 1,
            ParserKind::FontProbe => 2,
            ParserKind::PngCheck => 3,
        }
    }

    /// frame code에서 찾습니다.
    pub fn from_code(code: u16) -> Option<ParserKind> {
        ParserKind::ALL.into_iter().find(|kind| kind.code() == code)
    }

    /// 진단용 안정 이름.
    pub const fn name(self) -> &'static str {
        match self {
            ParserKind::PngDecode => "png-decode",
            ParserKind::FontProbe => "font-probe",
            ParserKind::PngCheck => "png-check",
        }
    }
}

impl fmt::Display for ParserKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// 응답 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReplyStatus {
    /// parser가 결과를 냈습니다. payload는 결과입니다.
    Parsed,
    /// parser가 입력을 typed error로 거부했습니다. payload는 그 오류입니다.
    Rejected,
    /// worker가 요청 payload를 읽지 못했습니다. payload는 UTF-8 설명입니다.
    BadRequest,
}

impl ReplyStatus {
    /// frame code.
    pub const fn code(self) -> u16 {
        match self {
            ReplyStatus::Parsed => 0,
            ReplyStatus::Rejected => 1,
            ReplyStatus::BadRequest => 2,
        }
    }

    /// frame code에서 찾습니다.
    pub fn from_code(code: u16) -> Option<ReplyStatus> {
        [
            ReplyStatus::Parsed,
            ReplyStatus::Rejected,
            ReplyStatus::BadRequest,
        ]
        .into_iter()
        .find(|status| status.code() == code)
    }
}

/// frame·payload 해석 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameError {
    /// 입력이 중간에 끝났습니다.
    Truncated,
    /// magic이 다릅니다.
    BadMagic,
    /// 지원하지 않는 판 번호입니다.
    UnsupportedVersion(u16),
    /// 모르는 parser 종류 code입니다.
    UnknownKind(u16),
    /// 모르는 응답 상태 code입니다.
    UnknownStatus(u16),
    /// 예약 byte가 0이 아닙니다.
    NonZeroReserved,
    /// payload 길이가 상한을 넘습니다.
    PayloadTooLarge {
        /// header가 밝힌 길이.
        len: u64,
        /// 상한.
        limit: u64,
    },
    /// payload 뒤에 남는 byte가 있습니다.
    Trailing,
    /// payload 값이 형식에 어긋납니다.
    Invalid(&'static str),
    /// 읽기 실패.
    Io(io::ErrorKind),
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FrameError::Truncated => f.write_str("frame이 중간에 끝났습니다"),
            FrameError::BadMagic => f.write_str("frame magic이 다릅니다"),
            FrameError::UnsupportedVersion(v) => write!(f, "지원하지 않는 frame 판 {v}"),
            FrameError::UnknownKind(code) => write!(f, "모르는 parser 종류 code {code}"),
            FrameError::UnknownStatus(code) => write!(f, "모르는 응답 상태 code {code}"),
            FrameError::NonZeroReserved => f.write_str("frame 예약 byte가 0이 아닙니다"),
            FrameError::PayloadTooLarge { len, limit } => {
                write!(f, "payload {len} byte가 상한 {limit} byte를 넘습니다")
            }
            FrameError::Trailing => f.write_str("payload 뒤에 남는 byte가 있습니다"),
            FrameError::Invalid(reason) => write!(f, "payload 형식 오류: {reason}"),
            FrameError::Io(kind) => write!(f, "frame 읽기 실패: {kind}"),
        }
    }
}

impl std::error::Error for FrameError {}

/// 요청 frame header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestHeader {
    /// parser 종류.
    pub kind: ParserKind,
    /// worker가 스스로 지킬 메모리 상한(byte, 0 = 상한 없음).
    pub memory_limit: u64,
    /// payload 길이.
    pub payload_len: u64,
}

impl RequestHeader {
    /// header bytes.
    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut out = [0u8; HEADER_LEN];
        out[0..4].copy_from_slice(&REQUEST_MAGIC);
        out[4..6].copy_from_slice(&FRAME_VERSION.to_le_bytes());
        out[6..8].copy_from_slice(&self.kind.code().to_le_bytes());
        out[8..16].copy_from_slice(&self.memory_limit.to_le_bytes());
        out[16..24].copy_from_slice(&self.payload_len.to_le_bytes());
        out
    }

    /// header bytes를 해석합니다.
    pub fn decode(bytes: &[u8; HEADER_LEN]) -> Result<RequestHeader, FrameError> {
        let (kind, rest) = common(bytes, REQUEST_MAGIC)?;
        Ok(RequestHeader {
            kind,
            memory_limit: u64_at(rest, 0),
            payload_len: u64_at(rest, 8),
        })
    }
}

/// 요청 frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestFrame {
    /// parser 종류.
    pub kind: ParserKind,
    /// worker 메모리 상한(byte, 0 = 상한 없음).
    pub memory_limit: u64,
    /// 요청 payload.
    pub payload: Vec<u8>,
}

impl RequestFrame {
    fn header(&self) -> [u8; HEADER_LEN] {
        RequestHeader {
            kind: self.kind,
            memory_limit: self.memory_limit,
            payload_len: self.payload.len() as u64,
        }
        .encode()
    }

    /// header와 payload를 이은 bytes.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_LEN + self.payload.len());
        out.extend_from_slice(&self.header());
        out.extend_from_slice(&self.payload);
        out
    }

    /// payload를 복사하지 않고 header와 payload를 씁니다(host 쪽, 큰 요청). 결과 bytes는 [`RequestFrame::encode`]와 같습니다.
    pub fn write_to(&self, out: &mut impl io::Write) -> io::Result<()> {
        out.write_all(&self.header())?;
        out.write_all(&self.payload)?;
        out.flush()
    }

    /// frame 전체 길이.
    pub fn encoded_len(&self) -> u64 {
        HEADER_LEN as u64 + self.payload.len() as u64
    }
}

/// 응답 frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseFrame {
    /// 요청과 같은 parser 종류.
    pub kind: ParserKind,
    /// 응답 상태.
    pub status: ReplyStatus,
    /// 응답 payload.
    pub payload: Vec<u8>,
}

impl ResponseFrame {
    /// header bytes.
    pub fn header(&self) -> [u8; HEADER_LEN] {
        let mut out = [0u8; HEADER_LEN];
        out[0..4].copy_from_slice(&REPLY_MAGIC);
        out[4..6].copy_from_slice(&FRAME_VERSION.to_le_bytes());
        out[6..8].copy_from_slice(&self.kind.code().to_le_bytes());
        out[8..10].copy_from_slice(&self.status.code().to_le_bytes());
        out[16..24].copy_from_slice(&(self.payload.len() as u64).to_le_bytes());
        out
    }

    /// header와 payload를 이은 bytes.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_LEN + self.payload.len());
        out.extend_from_slice(&self.header());
        out.extend_from_slice(&self.payload);
        out
    }

    /// payload를 복사하지 않고 header와 payload를 씁니다(worker 쪽, 큰 decode 결과).
    pub fn write_to(&self, out: &mut impl io::Write) -> io::Result<()> {
        out.write_all(&self.header())?;
        out.write_all(&self.payload)?;
        out.flush()
    }

    /// worker stdout 전체를 응답 하나로 해석합니다. 뒤에 남는 byte가 있으면 오류입니다.
    pub fn decode(bytes: &[u8]) -> Result<ResponseFrame, FrameError> {
        let (kind, status) = ResponseFrame::check(bytes)?;
        Ok(ResponseFrame {
            kind,
            status,
            payload: bytes[HEADER_LEN..].to_vec(),
        })
    }

    /// [`ResponseFrame::decode`]와 같지만, 받은 buffer에서 header만 떼어 payload를 새로 할당하지 않습니다(host 쪽, 큰 응답).
    pub fn decode_owned(mut bytes: Vec<u8>) -> Result<ResponseFrame, FrameError> {
        let (kind, status) = ResponseFrame::check(&bytes)?;
        bytes.drain(..HEADER_LEN);
        Ok(ResponseFrame {
            kind,
            status,
            payload: bytes,
        })
    }

    /// header를 확인하고 payload 길이가 header와 정확히 같은지 봅니다.
    fn check(bytes: &[u8]) -> Result<(ParserKind, ReplyStatus), FrameError> {
        let header: &[u8; HEADER_LEN] = bytes
            .get(..HEADER_LEN)
            .and_then(|h| h.try_into().ok())
            .ok_or(FrameError::Truncated)?;
        let (kind, rest) = common(header, REPLY_MAGIC)?;
        let status_code = u16::from_le_bytes([rest[0], rest[1]]);
        let status =
            ReplyStatus::from_code(status_code).ok_or(FrameError::UnknownStatus(status_code))?;
        if rest[2..8].iter().any(|b| *b != 0) {
            return Err(FrameError::NonZeroReserved);
        }
        let len = u64_at(rest, 8);
        let body_len = (bytes.len() - HEADER_LEN) as u64;
        match body_len.cmp(&len) {
            std::cmp::Ordering::Less => Err(FrameError::Truncated),
            std::cmp::Ordering::Greater => Err(FrameError::Trailing),
            std::cmp::Ordering::Equal => Ok((kind, status)),
        }
    }
}

/// magic·판·종류를 확인하고 header의 8..24 부분을 돌려줍니다.
fn common(bytes: &[u8; HEADER_LEN], magic: [u8; 4]) -> Result<(ParserKind, &[u8]), FrameError> {
    if bytes[0..4] != magic {
        return Err(FrameError::BadMagic);
    }
    let version = u16::from_le_bytes([bytes[4], bytes[5]]);
    if version != FRAME_VERSION {
        return Err(FrameError::UnsupportedVersion(version));
    }
    let code = u16::from_le_bytes([bytes[6], bytes[7]]);
    let kind = ParserKind::from_code(code).ok_or(FrameError::UnknownKind(code))?;
    Ok((kind, &bytes[8..]))
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    let mut raw = [0u8; 8];
    raw.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(raw)
}

/// 요청 header를 읽습니다(worker 쪽). header만 고정 크기 stack buffer로 읽어 할당이 없습니다.
pub fn read_request_header(input: &mut impl Read) -> Result<RequestHeader, FrameError> {
    let mut header = [0u8; HEADER_LEN];
    read_exact(input, &mut header)?;
    RequestHeader::decode(&header)
}

/// header 뒤 payload를 정확히 `len` byte 읽습니다. `limit`을 넘는 길이는 할당 전에 거부합니다.
pub fn read_payload(input: &mut impl Read, len: u64, limit: u64) -> Result<Vec<u8>, FrameError> {
    if len > limit {
        return Err(FrameError::PayloadTooLarge { len, limit });
    }
    let len = usize::try_from(len).map_err(|_| FrameError::PayloadTooLarge { len, limit })?;
    let mut payload = vec![0u8; len];
    read_exact(input, &mut payload)?;
    Ok(payload)
}

fn read_exact(input: &mut impl Read, buf: &mut [u8]) -> Result<(), FrameError> {
    input.read_exact(buf).map_err(|error| match error.kind() {
        io::ErrorKind::UnexpectedEof => FrameError::Truncated,
        kind => FrameError::Io(kind),
    })
}

/// payload 값 쓰기.
#[derive(Debug, Default)]
pub struct PayloadWriter {
    out: Vec<u8>,
}

impl PayloadWriter {
    /// 빈 writer.
    pub fn new() -> PayloadWriter {
        PayloadWriter::default()
    }

    /// `u8`.
    pub fn u8(&mut self, value: u8) -> &mut PayloadWriter {
        self.out.push(value);
        self
    }

    /// `u16`.
    pub fn u16(&mut self, value: u16) -> &mut PayloadWriter {
        self.out.extend_from_slice(&value.to_le_bytes());
        self
    }

    /// `u32`.
    pub fn u32(&mut self, value: u32) -> &mut PayloadWriter {
        self.out.extend_from_slice(&value.to_le_bytes());
        self
    }

    /// `i32`.
    pub fn i32(&mut self, value: i32) -> &mut PayloadWriter {
        self.out.extend_from_slice(&value.to_le_bytes());
        self
    }

    /// `u64`.
    pub fn u64(&mut self, value: u64) -> &mut PayloadWriter {
        self.out.extend_from_slice(&value.to_le_bytes());
        self
    }

    /// 길이 없는 고정 bytes.
    pub fn raw(&mut self, bytes: &[u8]) -> &mut PayloadWriter {
        self.out.extend_from_slice(bytes);
        self
    }

    /// `u64` 길이를 앞에 둔 bytes.
    pub fn bytes(&mut self, bytes: &[u8]) -> &mut PayloadWriter {
        self.u64(bytes.len() as u64);
        self.raw(bytes)
    }

    /// `u64` 길이를 앞에 둔 UTF-8 문자열.
    pub fn str(&mut self, text: &str) -> &mut PayloadWriter {
        self.bytes(text.as_bytes())
    }

    /// 있으면 1과 값, 없으면 0.
    pub fn option<T>(
        &mut self,
        value: Option<T>,
        write: impl FnOnce(&mut PayloadWriter, T),
    ) -> &mut PayloadWriter {
        match value {
            None => {
                self.u8(0);
            }
            Some(value) => {
                self.u8(1);
                write(self, value);
            }
        }
        self
    }

    /// 쓴 bytes.
    pub fn finish(self) -> Vec<u8> {
        self.out
    }
}

/// payload 값 읽기. 모든 읽기는 남은 길이를 먼저 확인하고 panic하지 않습니다.
#[derive(Debug)]
pub struct PayloadReader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> PayloadReader<'a> {
    /// payload 전체를 읽는 reader.
    pub fn new(bytes: &'a [u8]) -> PayloadReader<'a> {
        PayloadReader { bytes, at: 0 }
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], FrameError> {
        let end = self.at.checked_add(len).ok_or(FrameError::Truncated)?;
        let slice = self.bytes.get(self.at..end).ok_or(FrameError::Truncated)?;
        self.at = end;
        Ok(slice)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], FrameError> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    /// `u8`.
    pub fn u8(&mut self) -> Result<u8, FrameError> {
        Ok(self.array::<1>()?[0])
    }

    /// `u16`.
    pub fn u16(&mut self) -> Result<u16, FrameError> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    /// `u32`.
    pub fn u32(&mut self) -> Result<u32, FrameError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    /// `i32`.
    pub fn i32(&mut self) -> Result<i32, FrameError> {
        Ok(i32::from_le_bytes(self.array()?))
    }

    /// `u64`.
    pub fn u64(&mut self) -> Result<u64, FrameError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    /// 길이 없는 고정 bytes.
    pub fn raw<const N: usize>(&mut self) -> Result<[u8; N], FrameError> {
        self.array()
    }

    /// `u64` 길이를 앞에 둔 bytes. 길이가 남은 bytes보다 길면 할당 전에 거부합니다.
    pub fn bytes(&mut self) -> Result<&'a [u8], FrameError> {
        let len = self.u64()?;
        let len = usize::try_from(len).map_err(|_| FrameError::Truncated)?;
        self.take(len)
    }

    /// `u64` 길이를 앞에 둔 UTF-8 문자열.
    pub fn str(&mut self) -> Result<&'a str, FrameError> {
        std::str::from_utf8(self.bytes()?).map_err(|_| FrameError::Invalid("UTF-8이 아닙니다"))
    }

    /// [`PayloadWriter::option`]으로 쓴 값.
    pub fn option<T>(
        &mut self,
        read: impl FnOnce(&mut PayloadReader<'a>) -> Result<T, FrameError>,
    ) -> Result<Option<T>, FrameError> {
        match self.u8()? {
            0 => Ok(None),
            1 => read(self).map(Some),
            _ => Err(FrameError::Invalid("option 표시가 0·1이 아닙니다")),
        }
    }

    /// 남은 bytes가 없어야 합니다.
    pub fn finish(self) -> Result<(), FrameError> {
        if self.at == self.bytes.len() {
            Ok(())
        } else {
            Err(FrameError::Trailing)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_frame_round_trips_through_header_and_payload_reads() {
        let frame = RequestFrame {
            kind: ParserKind::FontProbe,
            memory_limit: 1 << 30,
            payload: b"abc".to_vec(),
        };
        let bytes = frame.encode();
        assert_eq!(bytes.len() as u64, frame.encoded_len());
        let mut written = Vec::new();
        frame.write_to(&mut written).unwrap();
        assert_eq!(written, bytes);
        let mut input = &bytes[..];
        let header = read_request_header(&mut input).unwrap();
        assert_eq!(header.kind, ParserKind::FontProbe);
        assert_eq!(header.memory_limit, 1 << 30);
        let payload = read_payload(&mut input, header.payload_len, 16).unwrap();
        assert_eq!(payload, b"abc");
        assert!(input.is_empty());
    }

    #[test]
    fn response_frame_round_trips_and_rejects_damage() {
        let frame = ResponseFrame {
            kind: ParserKind::PngDecode,
            status: ReplyStatus::Rejected,
            payload: vec![1, 2, 3, 4],
        };
        let bytes = frame.encode();
        assert_eq!(ResponseFrame::decode(&bytes).unwrap(), frame);
        let mut written = Vec::new();
        frame.write_to(&mut written).unwrap();
        assert_eq!(written, bytes);
        assert_eq!(ResponseFrame::decode_owned(bytes.clone()).unwrap(), frame);
        assert_eq!(
            ResponseFrame::decode_owned(bytes[..bytes.len() - 1].to_vec()),
            Err(FrameError::Truncated)
        );
        assert_eq!(
            ResponseFrame::decode(&bytes[..bytes.len() - 1]),
            Err(FrameError::Truncated)
        );
        let mut longer = bytes.clone();
        longer.push(0);
        assert_eq!(ResponseFrame::decode(&longer), Err(FrameError::Trailing));
        for len in 0..HEADER_LEN {
            assert_eq!(
                ResponseFrame::decode(&bytes[..len]),
                Err(FrameError::Truncated)
            );
        }
        let mut magic = bytes.clone();
        magic[0] = b'X';
        assert_eq!(ResponseFrame::decode(&magic), Err(FrameError::BadMagic));
        let mut version = bytes.clone();
        version[4] = 9;
        assert_eq!(
            ResponseFrame::decode(&version),
            Err(FrameError::UnsupportedVersion(9))
        );
        let mut kind = bytes.clone();
        kind[6] = 77;
        assert_eq!(
            ResponseFrame::decode(&kind),
            Err(FrameError::UnknownKind(77))
        );
        let mut status = bytes.clone();
        status[8] = 9;
        assert_eq!(
            ResponseFrame::decode(&status),
            Err(FrameError::UnknownStatus(9))
        );
        let mut reserved = bytes;
        reserved[12] = 1;
        assert_eq!(
            ResponseFrame::decode(&reserved),
            Err(FrameError::NonZeroReserved)
        );
    }

    #[test]
    fn payload_lengths_beyond_the_limit_or_input_are_rejected_before_allocation() {
        let mut input: &[u8] = &[];
        assert_eq!(
            read_payload(&mut input, u64::MAX, 1024),
            Err(FrameError::PayloadTooLarge {
                len: u64::MAX,
                limit: 1024
            })
        );
        let mut huge = PayloadWriter::new();
        huge.u64(u64::MAX);
        let bytes = huge.finish();
        assert_eq!(
            PayloadReader::new(&bytes).bytes(),
            Err(FrameError::Truncated)
        );
    }

    #[test]
    fn payload_values_round_trip_and_trailing_bytes_fail() {
        let mut writer = PayloadWriter::new();
        writer
            .u8(7)
            .u16(513)
            .u32(70_000)
            .i32(-5)
            .u64(u64::MAX)
            .raw(b"IHDR")
            .str("한글")
            .option(Some(3u32), |w, v| {
                w.u32(v);
            })
            .option(None::<u32>, |w, v| {
                w.u32(v);
            });
        let bytes = writer.finish();
        let mut reader = PayloadReader::new(&bytes);
        assert_eq!(reader.u8().unwrap(), 7);
        assert_eq!(reader.u16().unwrap(), 513);
        assert_eq!(reader.u32().unwrap(), 70_000);
        assert_eq!(reader.i32().unwrap(), -5);
        assert_eq!(reader.u64().unwrap(), u64::MAX);
        assert_eq!(&reader.raw::<4>().unwrap(), b"IHDR");
        assert_eq!(reader.str().unwrap(), "한글");
        assert_eq!(reader.option(|r| r.u32()).unwrap(), Some(3));
        assert_eq!(reader.option(|r| r.u32()).unwrap(), None);
        reader.finish().unwrap();

        let mut extra = bytes.clone();
        extra.push(0);
        let mut reader = PayloadReader::new(&extra);
        reader.u8().unwrap();
        assert_eq!(reader.finish(), Err(FrameError::Trailing));
        let bad_option = [2u8];
        assert!(matches!(
            PayloadReader::new(&bad_option).option(|r| r.u8()),
            Err(FrameError::Invalid(_))
        ));
    }
}
