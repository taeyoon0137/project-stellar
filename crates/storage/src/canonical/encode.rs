//! canonical encoder (V.1.2).
//!
//! 규칙(R1~R4):
//! - R1: 모든 다중 바이트 값은 little-endian.
//! - R2: 정수는 타입별 고정 폭(varint 아님). `bool`은 1바이트(0x00/0x01).
//! - R3: 문자열·바이트열은 `u32` LE 길이 프리픽스 + payload(UTF-8).
//! - R4: map은 key의 canonical byte 순서로 정렬해 기록합니다. 입력 삽입 순서와
//!   무관하게 동일 bytes를 만들고, 중복 key는 거부합니다.
//!
//! - R5(V.1.4): float은 유한 값만 기록합니다. NaN·±Infinity는 거부하고 `-0.0`은
//!   `+0.0`으로 정규화합니다. f32 규칙은 core의 [`FiniteF32`](III.3.1)를 그대로
//!   사용하고, f64는 같은 규칙을 적용합니다.

use std::fmt;

use stellar_core_types::value::FiniteF32;

use super::MapEntry;

/// canonical 인코딩 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncodeError {
    /// 길이 프리픽스가 `u32` 범위를 초과합니다(R3).
    LengthOverflow {
        /// 초과한 payload 길이(byte).
        len: usize,
    },
    /// map에 동일한 key가 두 번 이상 나타납니다(R4).
    DuplicateKey {
        /// 중복된 key bytes.
        key: Vec<u8>,
    },
    /// 레코드에 동일한 field tag가 두 번 이상 나타납니다(R6).
    DuplicateTag {
        /// 중복된 tag.
        tag: u32,
    },
    /// float 값이 유한하지 않습니다(NaN 또는 ±Infinity, R5).
    NonFiniteFloat {
        /// 원본 IEEE-754 비트 패턴(f32는 하위 32bit).
        bits: u64,
    },
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EncodeError::LengthOverflow { len } => {
                write!(f, "길이 프리픽스가 u32 범위를 초과합니다: {len} bytes")
            }
            EncodeError::DuplicateKey { key } => {
                write!(f, "map key가 중복됩니다: {}", hex(key))
            }
            EncodeError::DuplicateTag { tag } => {
                write!(f, "field tag가 중복됩니다: {tag}")
            }
            EncodeError::NonFiniteFloat { bits } => {
                write!(
                    f,
                    "float 값이 유한하지 않습니다(NaN 또는 ±Infinity): bits=0x{bits:016x}"
                )
            }
        }
    }
}

/// 레코드의 tagged field (R6).
///
/// wire 형식: `u32` LE tag + `u8` flags(bit0 = mandatory) + 길이 프리픽스 payload.
/// 레코드는 `u32` LE field 수 + tag 오름차순으로 정렬된 field들입니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// field 식별 tag. 레코드 안에서 유일해야 합니다.
    pub tag: u32,
    /// 디코더가 모르는 tag일 때 거부해야 하면 true(R6 mandatory), skip 가능하면 false.
    pub mandatory: bool,
    /// canonical 인코딩된 payload bytes.
    pub payload: Vec<u8>,
}

/// field flags bit0: mandatory.
pub(crate) const FIELD_FLAG_MANDATORY: u8 = 0b0000_0001;

impl std::error::Error for EncodeError {}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 길이 프리픽스로 기록 가능한 길이인지 검사합니다(R3).
fn check_len(len: usize) -> Result<u32, EncodeError> {
    u32::try_from(len).map_err(|_| EncodeError::LengthOverflow { len })
}

/// canonical binary encoder.
///
/// 같은 논리 값 입력은 항상 같은 bytes를 만듭니다. map은 입력 순서와 무관하게
/// key byte 순서로 기록합니다(R4).
#[derive(Debug, Default)]
pub struct CanonicalEncoder {
    buf: Vec<u8>,
}

impl CanonicalEncoder {
    /// 빈 encoder를 만듭니다.
    pub fn new() -> CanonicalEncoder {
        CanonicalEncoder { buf: Vec::new() }
    }

    /// 지금까지 기록된 bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.buf
    }

    /// encoder를 소비하고 기록된 bytes를 반환합니다.
    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    /// `u8` 1바이트를 기록합니다(R2).
    pub fn put_u8(&mut self, value: u8) {
        self.buf.extend_from_slice(&value.to_le_bytes());
    }

    /// `u16` LE 2바이트를 기록합니다(R1, R2).
    pub fn put_u16(&mut self, value: u16) {
        self.buf.extend_from_slice(&value.to_le_bytes());
    }

    /// `u32` LE 4바이트를 기록합니다(R1, R2).
    pub fn put_u32(&mut self, value: u32) {
        self.buf.extend_from_slice(&value.to_le_bytes());
    }

    /// `u64` LE 8바이트를 기록합니다(R1, R2).
    pub fn put_u64(&mut self, value: u64) {
        self.buf.extend_from_slice(&value.to_le_bytes());
    }

    /// `i8` 1바이트(2의 보수)를 기록합니다(R2).
    pub fn put_i8(&mut self, value: i8) {
        self.buf.extend_from_slice(&value.to_le_bytes());
    }

    /// `i16` LE 2바이트(2의 보수)를 기록합니다(R1, R2).
    pub fn put_i16(&mut self, value: i16) {
        self.buf.extend_from_slice(&value.to_le_bytes());
    }

    /// `i32` LE 4바이트(2의 보수)를 기록합니다(R1, R2).
    pub fn put_i32(&mut self, value: i32) {
        self.buf.extend_from_slice(&value.to_le_bytes());
    }

    /// `i64` LE 8바이트(2의 보수)를 기록합니다(R1, R2).
    pub fn put_i64(&mut self, value: i64) {
        self.buf.extend_from_slice(&value.to_le_bytes());
    }

    /// `bool` 1바이트를 기록합니다: `0x00`=false, `0x01`=true(R2).
    pub fn put_bool(&mut self, value: bool) {
        self.buf.push(u8::from(value));
    }

    /// `f32`를 LE 4바이트로 기록합니다(R1, R5).
    ///
    /// core 규칙(III.3.1, [`FiniteF32`])을 그대로 적용합니다:
    /// NaN·±Infinity는 거부하고 `-0.0`은 `+0.0`으로 정규화합니다.
    pub fn put_f32(&mut self, value: f32) -> Result<(), EncodeError> {
        let finite = FiniteF32::new(value).map_err(|_| EncodeError::NonFiniteFloat {
            bits: u64::from(value.to_bits()),
        })?;
        self.buf.extend_from_slice(&finite.to_le_bytes());
        Ok(())
    }

    /// 이미 검증된 [`FiniteF32`]를 LE 4바이트로 기록합니다(R1, R5).
    pub fn put_finite_f32(&mut self, value: FiniteF32) {
        self.buf.extend_from_slice(&value.to_le_bytes());
    }

    /// `f64`를 LE 8바이트로 기록합니다(R1, R5).
    ///
    /// f32와 같은 규칙: NaN·±Infinity는 거부하고 `-0.0`은 `+0.0`으로 정규화합니다.
    pub fn put_f64(&mut self, value: f64) -> Result<(), EncodeError> {
        if !value.is_finite() {
            return Err(EncodeError::NonFiniteFloat {
                bits: value.to_bits(),
            });
        }
        // value == 0.0 은 +0.0 과 -0.0 모두에 참 → 항상 +0.0 으로 정규화.
        let normalized = if value == 0.0 { 0.0 } else { value };
        self.buf.extend_from_slice(&normalized.to_le_bytes());
        Ok(())
    }

    /// 고정 폭 raw bytes를 길이 프리픽스 없이 기록합니다.
    ///
    /// magic처럼 폭이 형식으로 고정된 필드 전용입니다. 가변 길이 데이터는
    /// [`CanonicalEncoder::put_bytes`](R3)를 사용해야 합니다.
    pub fn put_fixed_raw(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// 바이트열을 `u32` LE 길이 프리픽스 + payload로 기록합니다(R3).
    pub fn put_bytes(&mut self, payload: &[u8]) -> Result<(), EncodeError> {
        let len = check_len(payload.len())?;
        self.put_u32(len);
        self.buf.extend_from_slice(payload);
        Ok(())
    }

    /// UTF-8 문자열을 `u32` LE 길이 프리픽스 + payload로 기록합니다(R3).
    ///
    /// 유니코드 정규화는 상위 계층 책임입니다(III.3.4).
    pub fn put_string(&mut self, value: &str) -> Result<(), EncodeError> {
        self.put_bytes(value.as_bytes())
    }

    /// map을 key byte 순서로 정렬해 기록합니다(R4).
    ///
    /// 형식: `u32` LE entry 수, 이어서 정렬된 각 entry의
    /// 길이 프리픽스 key bytes + 길이 프리픽스 value bytes.
    /// value bytes는 호출자가 미리 canonical 인코딩한 결과입니다.
    /// 입력 삽입 순서는 결과에 영향을 주지 않으며 중복 key는 거부합니다.
    pub fn put_map(&mut self, entries: &[MapEntry]) -> Result<(), EncodeError> {
        let count = check_len(entries.len())?;
        let mut sorted: Vec<&MapEntry> = entries.iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        for pair in sorted.windows(2) {
            if pair[0].0 == pair[1].0 {
                return Err(EncodeError::DuplicateKey {
                    key: pair[0].0.clone(),
                });
            }
        }
        self.put_u32(count);
        for (key, value) in sorted {
            self.put_bytes(key)?;
            self.put_bytes(value)?;
        }
        Ok(())
    }

    /// 레코드를 tag 오름차순으로 정렬해 기록합니다(R6).
    ///
    /// 형식: `u32` LE field 수 + 정렬된 각 field(`u32` LE tag, `u8` flags,
    /// 길이 프리픽스 payload). 입력 순서는 결과에 영향을 주지 않으며
    /// 중복 tag는 거부합니다.
    pub fn put_fields(&mut self, fields: &[Field]) -> Result<(), EncodeError> {
        let count = check_len(fields.len())?;
        let mut sorted: Vec<&Field> = fields.iter().collect();
        sorted.sort_by_key(|f| f.tag);
        for pair in sorted.windows(2) {
            if pair[0].tag == pair[1].tag {
                return Err(EncodeError::DuplicateTag { tag: pair[0].tag });
            }
        }
        self.put_u32(count);
        for field in sorted {
            self.put_u32(field.tag);
            self.put_u8(if field.mandatory {
                FIELD_FLAG_MANDATORY
            } else {
                0
            });
            self.put_bytes(&field.payload)?;
        }
        Ok(())
    }
}
