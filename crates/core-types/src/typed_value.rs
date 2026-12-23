//! `TypedValue` tagged union (III.3.5).
//!
//! 표현식·토큰·속성 값을 담는 타입드 값 union입니다. 각 variant는 **안정적인 numeric
//! type tag**를 가지며, 이 tag는 저장 포맷의 일부이므로 한 번 정한 뒤 절대 바꾸지 않습니다.
//! 모든 variant는 [`TypedValue::to_bytes`] ↔ [`TypedValue::from_bytes`]로 정확히 round-trip
//! 합니다.
//!
//! Typography는 인식 가능한 버전만 구조화해 읽고 기존 blob을 그대로 보존합니다.

use std::fmt;

use crate::color::{Color, ColorError};
use crate::gradient::{Gradient, GradientError};
use crate::ids::StableId;
use crate::shadow::{Shadow, ShadowError};
use crate::value::{Angle, Duration, FiniteF32, Length, Percentage};

/// 리소스 참조 값. resource(컴포넌트·토큰 외 자원)를 `StableId`로 가리킵니다.
///
/// 강한 타입 참조([`crate::reference`])와 달리 `TypedValue` payload로 쓰이는 값 타입입니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ResourceRef(StableId);

impl ResourceRef {
    /// `StableId`로부터 리소스 참조를 만듭니다.
    pub const fn new(id: StableId) -> ResourceRef {
        ResourceRef(id)
    }

    /// 대상 `StableId`.
    pub const fn id(&self) -> StableId {
        self.0
    }
}

/// 열거형 값. 어떤 enum 타입(`enum_type`)의 몇 번째 variant(`variant`)인지 numeric으로
/// 식별합니다. 사람이 읽는 이름은 상위 계층 registry가 보관합니다(문자열을 값에 담지 않음).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EnumValue {
    enum_type: u32,
    variant: u32,
}

impl EnumValue {
    /// enum 타입 ID와 variant ordinal로 enum 값을 만듭니다.
    pub const fn new(enum_type: u32, variant: u32) -> EnumValue {
        EnumValue { enum_type, variant }
    }

    /// enum 타입 ID.
    pub const fn enum_type(&self) -> u32 {
        self.enum_type
    }

    /// variant ordinal.
    pub const fn variant(&self) -> u32 {
        self.variant
    }
}

/// Typography type tag의 원본 bytes. 알 수 없는 기존 형식은 읽기와 저장 동안 그대로 유지합니다.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TypographyValue(Vec<u8>);

/// 해석할 수 있는 CSS initial record(`Typography::default()`)입니다. 빈 bytes는 기본값이 아닙니다.
impl Default for TypographyValue {
    fn default() -> Self {
        Self::from_record(&crate::typography::Typography::default())
            .expect("CSS initial typography는 항상 유효합니다")
    }
}

impl TypographyValue {
    /// 기존 또는 새 payload envelope의 원본 bytes.
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }
    /// bytes를 복사해 보존합니다.
    pub fn from_slice(bytes: &[u8]) -> Self {
        Self::new(bytes.to_vec())
    }
    /// 원본 payload.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
    /// 검증된 longhand로부터 canonical payload를 만듭니다.
    pub fn from_record(
        record: &crate::typography::Typography,
    ) -> Result<Self, crate::typography::TypographyError> {
        Ok(Self::new(record.encode()?))
    }
    /// 인식하는 형식만 해석합니다. 실패해도 원본 bytes는 유지합니다.
    pub fn record(
        &self,
    ) -> Result<crate::typography::Typography, crate::typography::TypographyError> {
        crate::typography::Typography::decode(self.as_bytes())
    }
}

/// 타입드 값 union (III.3.5).
///
/// variant 선언 순서와 type tag(아래 `TAG_*`)는 저장 포맷 계약입니다. 새 variant는 항상
/// 끝에 추가하고 기존 tag는 재사용·변경하지 않습니다.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TypedValue {
    /// 불리언.
    Boolean(bool),
    /// 무차원 수치(유한 float).
    Number(FiniteF32),
    /// UTF-8 문자열.
    String(String),
    /// 열거형 값.
    Enum(EnumValue),
    /// 길이(CSS `px`).
    Length(Length),
    /// 백분율(CSS `%`, 저장 50 = 50%).
    Percentage(Percentage),
    /// 각도(CSS `deg`).
    Angle(Angle),
    /// 지속 시간(CSS `ms`).
    Duration(Duration),
    /// 색상(III.4.1).
    Color(Color),
    /// 그라디언트(III.4.3).
    Gradient(Gradient),
    /// 그림자(III.4.4).
    Shadow(Shadow),
    /// 타이포그래피 원본(IX.11.11).
    Typography(TypographyValue),
    /// 리소스 참조.
    ResourceRef(ResourceRef),
}

/// 안정 type tag. 저장 포맷 계약이므로 값을 변경·재사용하지 않습니다.
impl TypedValue {
    const TAG_BOOLEAN: u8 = 0x01;
    const TAG_NUMBER: u8 = 0x02;
    const TAG_STRING: u8 = 0x03;
    const TAG_ENUM: u8 = 0x04;
    const TAG_LENGTH: u8 = 0x05;
    const TAG_PERCENTAGE: u8 = 0x06;
    const TAG_ANGLE: u8 = 0x07;
    const TAG_DURATION: u8 = 0x08;
    const TAG_COLOR: u8 = 0x09;
    const TAG_GRADIENT: u8 = 0x0A;
    const TAG_SHADOW: u8 = 0x0B;
    const TAG_TYPOGRAPHY: u8 = 0x0C;
    const TAG_RESOURCE_REF: u8 = 0x0D;

    /// 이 값의 안정 type tag.
    pub const fn type_tag(&self) -> u8 {
        match self {
            TypedValue::Boolean(_) => TypedValue::TAG_BOOLEAN,
            TypedValue::Number(_) => TypedValue::TAG_NUMBER,
            TypedValue::String(_) => TypedValue::TAG_STRING,
            TypedValue::Enum(_) => TypedValue::TAG_ENUM,
            TypedValue::Length(_) => TypedValue::TAG_LENGTH,
            TypedValue::Percentage(_) => TypedValue::TAG_PERCENTAGE,
            TypedValue::Angle(_) => TypedValue::TAG_ANGLE,
            TypedValue::Duration(_) => TypedValue::TAG_DURATION,
            TypedValue::Color(_) => TypedValue::TAG_COLOR,
            TypedValue::Gradient(_) => TypedValue::TAG_GRADIENT,
            TypedValue::Shadow(_) => TypedValue::TAG_SHADOW,
            TypedValue::Typography(_) => TypedValue::TAG_TYPOGRAPHY,
            TypedValue::ResourceRef(_) => TypedValue::TAG_RESOURCE_REF,
        }
    }

    /// type tag(1바이트) + payload로 직렬화합니다.
    ///
    /// 레이아웃:
    /// - Boolean: `0x00`/`0x01` 1바이트
    /// - Number/Length/Percentage/Angle/Duration: `FiniteF32` little-endian 4바이트
    /// - String/Color/Gradient/Shadow/Typography: 길이 `u32` big-endian + bytes
    /// - Enum: `enum_type` `u32` BE + `variant` `u32` BE
    /// - ResourceRef: `StableId` 16바이트
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.push(self.type_tag());
        match self {
            TypedValue::Boolean(b) => out.push(u8::from(*b)),
            TypedValue::Number(n) => out.extend_from_slice(&n.to_le_bytes()),
            TypedValue::String(s) => write_len_prefixed(&mut out, s.as_bytes()),
            TypedValue::Enum(e) => {
                out.extend_from_slice(&e.enum_type().to_be_bytes());
                out.extend_from_slice(&e.variant().to_be_bytes());
            }
            TypedValue::Length(v) => out.extend_from_slice(&v.raw().to_le_bytes()),
            TypedValue::Percentage(v) => out.extend_from_slice(&v.raw().to_le_bytes()),
            TypedValue::Angle(v) => out.extend_from_slice(&v.raw().to_le_bytes()),
            TypedValue::Duration(v) => out.extend_from_slice(&v.raw().to_le_bytes()),
            TypedValue::Color(c) => out.extend_from_slice(&c.to_bytes()),
            TypedValue::Gradient(g) => write_len_prefixed(&mut out, &g.to_bytes()),
            TypedValue::Shadow(s) => out.extend_from_slice(&s.to_bytes()),
            TypedValue::Typography(v) => write_len_prefixed(&mut out, v.as_bytes()),
            TypedValue::ResourceRef(r) => out.extend_from_slice(&r.id().to_bytes()),
        }
        out
    }

    /// [`TypedValue::to_bytes`]의 역. 전체 입력을 정확히 소비하지 않으면(trailing) 거부합니다.
    pub fn from_bytes(bytes: &[u8]) -> Result<TypedValue, ValueDecodeError> {
        let mut reader = Reader::new(bytes);
        let tag = reader.take_u8().map_err(|_| ValueDecodeError::Empty)?;
        let value = match tag {
            TypedValue::TAG_BOOLEAN => {
                let raw = reader.take_u8()?;
                let b = match raw {
                    0 => false,
                    1 => true,
                    other => return Err(ValueDecodeError::InvalidBool(other)),
                };
                TypedValue::Boolean(b)
            }
            TypedValue::TAG_NUMBER => TypedValue::Number(reader.take_finite()?),
            TypedValue::TAG_STRING => TypedValue::String(reader.take_string()?),
            TypedValue::TAG_ENUM => {
                let enum_type = reader.take_u32_be()?;
                let variant = reader.take_u32_be()?;
                TypedValue::Enum(EnumValue::new(enum_type, variant))
            }
            TypedValue::TAG_LENGTH => TypedValue::Length(Length::from_raw(reader.take_finite()?)),
            TypedValue::TAG_PERCENTAGE => {
                TypedValue::Percentage(Percentage::from_raw(reader.take_finite()?))
            }
            TypedValue::TAG_ANGLE => TypedValue::Angle(Angle::from_raw(reader.take_finite()?)),
            TypedValue::TAG_DURATION => {
                TypedValue::Duration(Duration::from_raw(reader.take_finite()?))
            }
            TypedValue::TAG_COLOR => {
                let color =
                    Color::from_bytes(reader.take_array()?).map_err(ValueDecodeError::Color)?;
                TypedValue::Color(color)
            }
            TypedValue::TAG_GRADIENT => {
                let blob = reader.take_blob()?;
                let gradient = Gradient::from_bytes(&blob).map_err(ValueDecodeError::Gradient)?;
                TypedValue::Gradient(gradient)
            }
            TypedValue::TAG_SHADOW => {
                let shadow =
                    Shadow::from_bytes(reader.take_array()?).map_err(ValueDecodeError::Shadow)?;
                TypedValue::Shadow(shadow)
            }
            TypedValue::TAG_TYPOGRAPHY => {
                TypedValue::Typography(TypographyValue::new(reader.take_blob()?))
            }
            TypedValue::TAG_RESOURCE_REF => {
                let id = StableId::from_bytes(reader.take_array()?);
                TypedValue::ResourceRef(ResourceRef::new(id))
            }
            other => return Err(ValueDecodeError::UnknownTag(other)),
        };
        reader.finish()?;
        Ok(value)
    }
}

/// 길이(`u32` big-endian) 프리픽스 + bytes를 기록합니다.
fn write_len_prefixed(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(bytes);
}

/// `TypedValue` 디코드 오류(III.3.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValueDecodeError {
    /// 빈 입력(type tag 없음).
    Empty,
    /// 알 수 없는 type tag.
    UnknownTag(u8),
    /// 입력이 payload 도중에 끊김.
    Truncated,
    /// 값을 읽은 뒤 잉여 bytes가 남음.
    TrailingBytes,
    /// float payload가 비유한(NaN·±무한대).
    NonFiniteFloat,
    /// 문자열 payload가 유효한 UTF-8이 아님.
    InvalidUtf8,
    /// Boolean payload가 `0`/`1`이 아님.
    InvalidBool(u8),
    /// 색상 payload 디코드 실패(III.4.1).
    Color(ColorError),
    /// 그라디언트 payload 디코드 실패(III.4.3).
    Gradient(GradientError),
    /// 그림자 payload 디코드 실패(III.4.4).
    Shadow(ShadowError),
}

impl fmt::Display for ValueDecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ValueDecodeError::Empty => f.write_str("빈 입력(type tag 없음)"),
            ValueDecodeError::UnknownTag(tag) => write!(f, "알 수 없는 type tag: 0x{tag:02X}"),
            ValueDecodeError::Truncated => f.write_str("payload 도중에 입력이 끊김"),
            ValueDecodeError::TrailingBytes => f.write_str("값을 읽은 뒤 잉여 bytes가 남음"),
            ValueDecodeError::NonFiniteFloat => f.write_str("float payload가 유한하지 않음"),
            ValueDecodeError::InvalidUtf8 => f.write_str("문자열 payload가 유효한 UTF-8이 아님"),
            ValueDecodeError::InvalidBool(byte) => {
                write!(f, "Boolean payload가 0/1이 아님: 0x{byte:02X}")
            }
            ValueDecodeError::Color(err) => write!(f, "색상 payload 디코드 실패: {err}"),
            ValueDecodeError::Gradient(err) => write!(f, "그라디언트 payload 디코드 실패: {err}"),
            ValueDecodeError::Shadow(err) => write!(f, "그림자 payload 디코드 실패: {err}"),
        }
    }
}

impl std::error::Error for ValueDecodeError {}

/// 슬라이스를 앞에서부터 읽는 커서. 경계를 넘으면 `Truncated`.
struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { bytes, pos: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], ValueDecodeError> {
        let end = self.pos.checked_add(n).ok_or(ValueDecodeError::Truncated)?;
        if end > self.bytes.len() {
            return Err(ValueDecodeError::Truncated);
        }
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn take_u8(&mut self) -> Result<u8, ValueDecodeError> {
        Ok(self.take(1)?[0])
    }

    fn take_u32_be(&mut self) -> Result<u32, ValueDecodeError> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn take_array<const N: usize>(&mut self) -> Result<[u8; N], ValueDecodeError> {
        let b = self.take(N)?;
        let mut out = [0u8; N];
        out.copy_from_slice(b);
        Ok(out)
    }

    fn take_finite(&mut self) -> Result<FiniteF32, ValueDecodeError> {
        let b = self.take(4)?;
        FiniteF32::from_le_bytes([b[0], b[1], b[2], b[3]])
            .map_err(|_| ValueDecodeError::NonFiniteFloat)
    }

    /// 길이 프리픽스 blob을 소유 `Vec<u8>`로 읽습니다.
    fn take_blob(&mut self) -> Result<Vec<u8>, ValueDecodeError> {
        let len = self.take_u32_be()? as usize;
        Ok(self.take(len)?.to_vec())
    }

    /// 길이 프리픽스 UTF-8 문자열을 읽습니다.
    fn take_string(&mut self) -> Result<String, ValueDecodeError> {
        let len = self.take_u32_be()? as usize;
        let bytes = self.take(len)?;
        std::str::from_utf8(bytes)
            .map(str::to_string)
            .map_err(|_| ValueDecodeError::InvalidUtf8)
    }

    fn finish(self) -> Result<(), ValueDecodeError> {
        if self.pos == self.bytes.len() {
            Ok(())
        } else {
            Err(ValueDecodeError::TrailingBytes)
        }
    }
}
