//! 원문 보기 버퍼 (XXIX.2.12, ADR-0005 §4.4·§6, ADR-0092 결정 9).
//!
//! CLI stdout·stderr를 받은 순서 그대로 담는 세션별 메모리 버퍼입니다.
//!
//! - 상한([`DEFAULT_RAW_CAP_BYTES`], 실측 근거는 XXIX.2.12 보고서)을 넘으면 오래된 byte부터 버리고 버린
//!   byte 수와 잘림 사실([`RawBuffer::truncated`])을 남깁니다. 메모리는 상한 + block 두 개(첫 block의 버린 부분,
//!   덜 찬 마지막 block) + stream 전환 bookkeeping(전환 하나당 위치 하나)으로 제한됩니다.
//! - byte는 고정 크기 block([`BLOCK_BYTES`])에 담고, 다 찬 block은 바꾸지 않습니다. [`RawBuffer::snapshot`]은 block을
//!   `Arc`로 공유하는 사본이라, 만드는 비용이 담은 byte 수가 아니라 block 수(상한 / block 크기)에 비례합니다. 그래서
//!   수신처는 lock 안에서 snapshot만 만들고 표시 텍스트 변환은 lock 밖에서 합니다([`crate::output`], ADR-0092 개정).
//!   snapshot이 공유하는 마지막 block에 더 쓸 때는 그 block 하나만 복사합니다. snapshot이 잡은 block은 버퍼가 버려도
//!   snapshot을 놓을 때 돌아갑니다(표시 텍스트를 준비하는 동안 최대 상한만큼 더).
//! - 제어 문자를 해석하지 않습니다. PTY·terminal emulation을 쓰지 않습니다. 저장은 받은 byte 그대로이고,
//!   읽기 전용 표시 텍스트([`RawSnapshot::display_text`])는 C0·C1 제어 문자와 DEL을 보이는 기호로 바꿔
//!   escape sequence가 실행되지 않게 합니다(줄바꿈·탭만 유지).
//! - 디코더 성공·실패와 관계없이 보존합니다([`crate::output`]).
//! - 세션 메모리에만 둡니다. 직렬화 수단이 없고 `Debug`는 크기만 씁니다(진단·recovery snapshot에 내용 0).
//!   [`RawSnapshot`]도 같은 메모리를 공유하는 사본일 뿐이고 직렬화 수단이 없습니다.

use std::collections::VecDeque;
use std::fmt;
use std::sync::Arc;

/// 세션당 기본 상한(8 MiB).
pub const DEFAULT_RAW_CAP_BYTES: usize = 8 * 1024 * 1024;

/// block 하나의 크기(64 KiB). 상한이 더 작으면 상한 크기입니다.
pub const BLOCK_BYTES: usize = 64 * 1024;

/// 출력 stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawStream {
    /// 표준 출력.
    Stdout,
    /// 표준 오류.
    Stderr,
}

/// 같은 stream으로 이어 받은 byte 구간 하나.
#[derive(Clone, PartialEq, Eq)]
pub struct RawSegment {
    /// stream.
    pub stream: RawStream,
    /// 받은 byte(앞부분이 상한으로 잘렸을 수 있음).
    pub bytes: Vec<u8>,
}

/// 고정 크기 block에 담은 byte. 마지막 block만 덜 찼을 수 있고, 첫 block의 앞 `head` byte는 이미 버린 부분입니다.
#[derive(Clone)]
struct Blocks {
    blocks: VecDeque<Arc<Vec<u8>>>,
    size: usize,
    head: usize,
    len: usize,
}

impl Blocks {
    fn new(size: usize) -> Blocks {
        Blocks {
            blocks: VecDeque::new(),
            size,
            head: 0,
            len: 0,
        }
    }

    /// 뒤에 더합니다. 마지막 block을 snapshot이 공유하면 그 block 하나만 복사해 씁니다.
    fn append(&mut self, mut bytes: &[u8]) {
        self.len += bytes.len();
        while !bytes.is_empty() {
            let size = self.size;
            if self.blocks.back().is_none_or(|b| b.len() == size) {
                self.blocks.push_back(Arc::new(Vec::with_capacity(size)));
            }
            let tail = self.blocks.back_mut().expect("방금 더함");
            if Arc::get_mut(tail).is_none() {
                let mut copy = Vec::with_capacity(size);
                copy.extend_from_slice(tail);
                *tail = Arc::new(copy);
            }
            let tail = Arc::get_mut(tail).expect("복사한 block은 공유하지 않음");
            let n = (size - tail.len()).min(bytes.len());
            tail.extend_from_slice(&bytes[..n]);
            bytes = &bytes[n..];
        }
    }

    /// 앞에서 `n` byte를 버립니다. byte를 옮기지 않고, 다 버린 block만 놓습니다.
    fn drop_front(&mut self, n: usize) {
        self.head += n;
        self.len -= n;
        while let Some(front) = self.blocks.front() {
            // 덜 찬 block은 마지막 block뿐입니다.
            if self.head < front.len() || front.len() < self.size {
                break;
            }
            self.head -= front.len();
            self.blocks.pop_front();
        }
    }

    /// 담은 byte의 `[from, to)` 구간을 `out`에 복사합니다.
    fn copy_into(&self, from: usize, to: usize, out: &mut Vec<u8>) {
        let mut at = self.head + from;
        let end = self.head + to;
        while at < end {
            let block = &self.blocks[at / self.size];
            let offset = at % self.size;
            let n = (block.len() - offset).min(end - at);
            out.extend_from_slice(&block[offset..offset + n]);
            at += n;
        }
    }
}

/// 세션별 원문 버퍼.
#[derive(Clone)]
pub struct RawBuffer {
    cap: usize,
    bytes: Blocks,
    /// stream이 바뀐 곳: (받은 byte 기준 시작 위치, 그 뒤 stream). 첫 구간은 앞부분이 잘렸을 수 있습니다.
    runs: VecDeque<(u64, RawStream)>,
    received: u64,
    dropped: u64,
}

impl fmt::Debug for RawBuffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RawBuffer")
            .field("cap", &self.cap)
            .field("len", &self.bytes.len)
            .field("received", &self.received)
            .field("dropped", &self.dropped)
            .finish()
    }
}

impl Default for RawBuffer {
    fn default() -> Self {
        RawBuffer::with_cap(DEFAULT_RAW_CAP_BYTES)
    }
}

impl RawBuffer {
    /// 상한을 정해 만듭니다(0이면 1 byte).
    pub fn with_cap(cap: usize) -> RawBuffer {
        let cap = cap.max(1);
        RawBuffer {
            cap,
            bytes: Blocks::new(BLOCK_BYTES.min(cap)),
            runs: VecDeque::new(),
            received: 0,
            dropped: 0,
        }
    }

    /// 받은 byte를 그대로 더합니다.
    pub fn push(&mut self, stream: RawStream, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let at = self.received;
        self.received += bytes.len() as u64;
        // 상한보다 큰 입력은 뒷부분만 남깁니다.
        let skip = bytes.len().saturating_sub(self.cap);
        self.dropped += skip as u64;
        let bytes = &bytes[skip..];
        if self.runs.back().is_none_or(|&(_, last)| last != stream) {
            self.runs.push_back((at + skip as u64, stream));
        }
        self.bytes.append(bytes);
        if self.bytes.len > self.cap {
            let excess = self.bytes.len - self.cap;
            self.bytes.drop_front(excess);
            self.dropped += excess as u64;
            // 다 버린 구간은 놓습니다(다음 구간 시작이 버린 위치 이하).
            while self
                .runs
                .get(1)
                .is_some_and(|&(next, _)| next <= self.dropped)
            {
                self.runs.pop_front();
            }
        }
    }

    /// 상한.
    pub fn cap(&self) -> usize {
        self.cap
    }

    /// 지금 담은 byte 수(≤ 상한).
    pub fn len(&self) -> usize {
        self.bytes.len
    }

    /// 비었는지.
    pub fn is_empty(&self) -> bool {
        self.bytes.len == 0
    }

    /// 지금까지 받은 byte 수.
    pub fn received(&self) -> u64 {
        self.received
    }

    /// 상한 때문에 버린 byte 수.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// 앞부분이 잘렸는지(원문 보기의 잘림 표시).
    pub fn truncated(&self) -> bool {
        self.dropped > 0
    }

    /// 담은 byte를 같은 stream 구간마다 받은 순서로 복사해 돌려줍니다.
    pub fn segments(&self) -> impl Iterator<Item = RawSegment> + '_ {
        self.runs
            .iter()
            .enumerate()
            .map(move |(i, &(start, stream))| {
                let end = self
                    .runs
                    .get(i + 1)
                    .map_or(self.received, |&(next, _)| next);
                let from = (start.max(self.dropped) - self.dropped) as usize;
                let to = (end - self.dropped) as usize;
                let mut bytes = Vec::with_capacity(to - from);
                self.bytes.copy_into(from, to, &mut bytes);
                RawSegment { stream, bytes }
            })
    }

    /// 지금 내용의 snapshot. block `Arc`만 복사하므로 비용은 block 수에 비례하고 담은 byte를 복사하지 않습니다. 표시
    /// 텍스트([`RawSnapshot::display_text`])와 byte 복사는 snapshot에서 합니다(버퍼를 감싼 lock 밖에서).
    pub fn snapshot(&self) -> RawSnapshot {
        RawSnapshot {
            bytes: self.bytes.clone(),
            received: self.received,
            dropped: self.dropped,
        }
    }
}

/// 원문 버퍼의 한 시점 사본([`RawBuffer::snapshot`]). block을 버퍼와 공유하고, 버퍼가 그 뒤 받은 byte는 보지 않습니다.
#[derive(Clone)]
pub struct RawSnapshot {
    bytes: Blocks,
    received: u64,
    dropped: u64,
}

impl fmt::Debug for RawSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RawSnapshot")
            .field("len", &self.bytes.len)
            .field("received", &self.received)
            .field("dropped", &self.dropped)
            .finish()
    }
}

impl RawSnapshot {
    /// 담은 byte 수.
    pub fn len(&self) -> usize {
        self.bytes.len
    }

    /// 비었는지.
    pub fn is_empty(&self) -> bool {
        self.bytes.len == 0
    }

    /// snapshot 때까지 받은 byte 수. 같으면 내용도 같습니다.
    pub fn received(&self) -> u64 {
        self.received
    }

    /// snapshot 때까지 상한 때문에 버린 byte 수.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// 앞부분이 잘렸는지.
    pub fn truncated(&self) -> bool {
        self.dropped > 0
    }

    /// 담은 byte(받은 순서 그대로).
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.bytes.len);
        self.bytes.copy_into(0, self.bytes.len, &mut out);
        out
    }

    /// 읽기 전용 표시 텍스트. 잘렸으면 첫 줄에 잘림 표시를 넣고, 제어 문자를 무력화합니다.
    pub fn display_text(&self) -> String {
        let bytes = self.bytes();
        let mut out = String::with_capacity(bytes.len() + 64);
        if self.truncated() {
            out.push_str(&format!("[앞부분 {} byte 잘림]\n", self.dropped));
        }
        out.push_str(&neutralize_controls(&String::from_utf8_lossy(&bytes)));
        out
    }
}

/// C0(줄바꿈·탭 제외)·DEL·C1 제어 문자를 Unicode Control Pictures(U+2400~)나 U+FFFD로 바꿉니다.
pub fn neutralize_controls(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\n' | '\t' => c,
            '\u{0}'..='\u{1f}' => char::from_u32(0x2400 + c as u32).unwrap_or('\u{fffd}'),
            '\u{7f}' => '\u{2421}',
            '\u{80}'..='\u{9f}' => '\u{fffd}',
            _ => c,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_tail_within_cap_and_marks_truncation() {
        let mut b = RawBuffer::with_cap(10);
        b.push(RawStream::Stdout, b"0123456789");
        assert!(!b.truncated());
        b.push(RawStream::Stderr, b"abc");
        assert_eq!(b.len(), 10);
        assert_eq!(b.dropped(), 3);
        assert!(b.snapshot().display_text().ends_with("3456789abc"));
        assert!(b
            .snapshot()
            .display_text()
            .starts_with("[앞부분 3 byte 잘림]"));
        b.push(RawStream::Stdout, &[b'z'; 25]);
        assert_eq!(b.len(), 10);
        assert_eq!(b.received(), 38);
        assert_eq!(b.dropped(), 28);
    }

    #[test]
    fn controls_are_neutralized_but_stored_raw() {
        let mut b = RawBuffer::with_cap(1024);
        let hostile = b"\x1b]0;title\x07\x1b[2J\rok\n\ttab\x7f\xc2\x9b";
        b.push(RawStream::Stdout, hostile);
        let stored: Vec<u8> = b.segments().flat_map(|s| s.bytes).collect();
        assert_eq!(stored, hostile);
        let shown = b.snapshot().display_text();
        assert!(!shown
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t'));
        assert!(shown.contains('\u{241b}'));
        assert!(shown.contains("ok\n\ttab"));
        assert!(!format!("{b:?}").contains("title"));
        assert!(!format!("{:?}", b.snapshot()).contains("title"));
    }

    /// block에 담은 내용과 stream 구간이, byte마다 stream을 적은 단순 모형(상한만큼 뒷부분)과 같습니다. block 경계,
    /// 상한보다 큰 입력, stream이 바뀌는 곳, 상한이 block보다 작거나 큰 경우를 지납니다.
    #[test]
    fn blocks_match_a_plain_tail_model() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move |bound: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % bound as u64) as usize
        };
        for cap in [
            1,
            7,
            1000,
            BLOCK_BYTES - 1,
            BLOCK_BYTES,
            3 * BLOCK_BYTES + 5,
        ] {
            let mut buffer = RawBuffer::with_cap(cap);
            let mut model: VecDeque<(RawStream, u8)> = VecDeque::new();
            let mut received = 0u64;
            for step in 0..300 {
                let stream = if next(3) == 0 {
                    RawStream::Stderr
                } else {
                    RawStream::Stdout
                };
                let len = match next(4) {
                    0 => next(4),
                    1 => next(BLOCK_BYTES / 4) + 1,
                    2 => next(cap) + 1,
                    _ => next(2 * cap + 3) + 1,
                };
                let bytes: Vec<u8> = (0..len).map(|i| (step * 31 + i) as u8).collect();
                buffer.push(stream, &bytes);
                received += len as u64;
                model.extend(bytes.iter().map(|&b| (stream, b)));
                while model.len() > cap {
                    model.pop_front();
                }
                assert_eq!(buffer.len(), model.len(), "cap {cap} step {step}");
                assert_eq!(buffer.received(), received);
                assert_eq!(buffer.dropped() + buffer.len() as u64, received);
                let expected: Vec<u8> = model.iter().map(|&(_, b)| b).collect();
                assert_eq!(buffer.snapshot().bytes(), expected, "cap {cap} step {step}");
                let mut runs: Vec<RawSegment> = Vec::new();
                for &(s, b) in &model {
                    match runs.last_mut() {
                        Some(last) if last.stream == s => last.bytes.push(b),
                        _ => runs.push(RawSegment {
                            stream: s,
                            bytes: vec![b],
                        }),
                    }
                }
                let segments: Vec<RawSegment> = buffer.segments().collect();
                assert!(segments == runs, "cap {cap} step {step}");
                assert!(buffer.bytes.blocks.len() <= cap / buffer.bytes.size + 2);
            }
        }
    }

    /// snapshot은 만든 때의 내용을 유지합니다. 버퍼가 그 뒤 공유 block에 더 쓰거나 앞을 버려도 바뀌지 않습니다.
    #[test]
    fn snapshot_keeps_its_content_while_the_buffer_moves_on() {
        let mut b = RawBuffer::with_cap(3 * BLOCK_BYTES);
        b.push(RawStream::Stdout, &vec![b'a'; BLOCK_BYTES + 10]);
        let before = b.snapshot();
        b.push(RawStream::Stdout, &[b'b'; 5]);
        b.push(RawStream::Stderr, &vec![b'c'; 4 * BLOCK_BYTES]);
        assert_eq!(before.bytes(), vec![b'a'; BLOCK_BYTES + 10]);
        assert_eq!(before.received(), (BLOCK_BYTES + 10) as u64);
        assert!(!before.truncated());
        assert_eq!(b.snapshot().bytes(), vec![b'c'; 3 * BLOCK_BYTES]);
        assert_eq!(b.segments().count(), 1);
        assert!(b.snapshot().display_text().starts_with("[앞부분 "));
    }
}
