//! 그림자와 blur parameter (III.4.4).
//!
//! [`BlurRadius`]는 blur·확산 등에 쓰이는 radius parameter로, **음수와 비유한 값을 거부**하고
//! `0`은 허용합니다(`-0.0`은 `0.0`으로 정규화). [`Shadow`]는 offset([`Vec2`], 음수 허용) +
//! [`BlurRadius`] + [`Color`]로 구성되며 고정 29바이트로 round-trip 합니다.

use std::fmt;

use crate::color::{Color, ColorError};
use crate::value::{FiniteF32, Vec2};

/// blur radius parameter 생성 오류(III.4.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlurError {
    /// 비유한(NaN·±무한대).
    NonFinite,
    /// 음수 radius(정책상 불허).
    Negative,
}

impl fmt::Display for BlurError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BlurError::NonFinite => f.write_str("radius가 유한하지 않습니다"),
            BlurError::Negative => f.write_str("radius는 음수일 수 없습니다"),
        }
    }
}

impl std::error::Error for BlurError {}

/// blur·확산 radius parameter. 유한·비음수만 허용합니다. (III.4.4)
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlurRadius(FiniteF32);

impl BlurRadius {
    /// 0 radius.
    pub const ZERO: BlurRadius = BlurRadius(FiniteF32::ZERO);

    /// 유한·비음수 radius를 만듭니다. 비유한은 `NonFinite`, 음수는 `Negative`로 거부합니다.
    pub fn new(value: f32) -> Result<BlurRadius, BlurError> {
        let v = FiniteF32::new(value).map_err(|_| BlurError::NonFinite)?;
        if v.get() < 0.0 {
            return Err(BlurError::Negative);
        }
        Ok(BlurRadius(v))
    }

    /// radius 값.
    pub const fn get(&self) -> f32 {
        self.0.get()
    }

    /// little-endian 4바이트.
    pub fn to_le_bytes(&self) -> [u8; 4] {
        self.0.to_le_bytes()
    }
}

/// 그림자 생성·디코드 오류(III.4.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShadowError {
    /// blur radius 오류.
    Blur(BlurError),
    /// offset이 비유한.
    NonFiniteOffset,
    /// 색상 디코드 실패.
    Color(ColorError),
}

impl fmt::Display for ShadowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ShadowError::Blur(err) => write!(f, "blur radius 오류: {err}"),
            ShadowError::NonFiniteOffset => f.write_str("offset이 유한하지 않습니다"),
            ShadowError::Color(err) => write!(f, "그림자 색상 디코드 실패: {err}"),
        }
    }
}

impl std::error::Error for ShadowError {}

/// 그림자: offset + blur radius + 색상. (III.4.4)
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Shadow {
    offset: Vec2,
    blur: BlurRadius,
    color: Color,
}

impl Shadow {
    /// 직렬화 길이(바이트): offset 8 + blur 4 + color 17.
    pub const BYTE_LEN: usize = 8 + 4 + Color::BYTE_LEN;

    /// 검증된 구성요소로 그림자를 만듭니다. offset은 음수 허용, blur는 비음수입니다.
    pub const fn new(offset: Vec2, blur: BlurRadius, color: Color) -> Shadow {
        Shadow {
            offset,
            blur,
            color,
        }
    }

    /// offset(음수 허용).
    pub const fn offset(&self) -> Vec2 {
        self.offset
    }

    /// blur radius.
    pub const fn blur(&self) -> BlurRadius {
        self.blur
    }

    /// 색상.
    pub const fn color(&self) -> Color {
        self.color
    }

    /// 고정 29바이트 직렬화: offset.x(LE 4) ++ offset.y(LE 4) ++ blur(LE 4) ++ color(17).
    pub fn to_bytes(&self) -> [u8; Shadow::BYTE_LEN] {
        let mut out = [0u8; Shadow::BYTE_LEN];
        out[0..4].copy_from_slice(&self.offset.x().to_le_bytes());
        out[4..8].copy_from_slice(&self.offset.y().to_le_bytes());
        out[8..12].copy_from_slice(&self.blur.to_le_bytes());
        out[12..29].copy_from_slice(&self.color.to_bytes());
        out
    }

    /// [`Shadow::to_bytes`]의 역. 비유한 offset, 음수·비유한 blur, 잘못된 색상을 거부합니다.
    pub fn from_bytes(bytes: [u8; Shadow::BYTE_LEN]) -> Result<Shadow, ShadowError> {
        let x = read_finite(&bytes[0..4]).ok_or(ShadowError::NonFiniteOffset)?;
        let y = read_finite(&bytes[4..8]).ok_or(ShadowError::NonFiniteOffset)?;
        let offset = Vec2::new(x, y).map_err(|_| ShadowError::NonFiniteOffset)?;

        let blur_value =
            read_finite(&bytes[8..12]).ok_or(ShadowError::Blur(BlurError::NonFinite))?;
        let blur = BlurRadius::new(blur_value).map_err(ShadowError::Blur)?;

        let mut color_bytes = [0u8; Color::BYTE_LEN];
        color_bytes.copy_from_slice(&bytes[12..29]);
        let color = Color::from_bytes(color_bytes).map_err(ShadowError::Color)?;

        Ok(Shadow {
            offset,
            blur,
            color,
        })
    }
}

/// little-endian 4바이트를 유한 `f32`로 읽습니다(비유한은 `None`).
fn read_finite(slice: &[u8]) -> Option<f32> {
    let arr = [slice[0], slice[1], slice[2], slice[3]];
    FiniteF32::from_le_bytes(arr).ok().map(|v| v.get())
}
