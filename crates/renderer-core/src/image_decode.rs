//! 이미지 decoder interface (XI.7.1).
//!
//! ## worker 전용
//!
//! decode는 [`ThreadRole::Worker`]로 bind된 thread에서만 실행합니다. [`ImageDecoder`]의 모든
//! 메서드는 [`DecodeWorkerScope`]를 인자로 받습니다. scope는 worker thread에서만
//! [`DecodeWorkerScope::current`]로 얻을 수 있고 `!Send`라 다른 thread로 옮길 수 없으므로,
//! UI·Document·Render thread에는 decoder를 호출할 수단이 없습니다. 실제 decoder(platform
//! codec 등)는 이 trait를 구현하고, worker pool은 [`decode_on_worker`]로 실행합니다.
//!
//! scope는 만들 때 thread의 Worker 역할을 pin하므로(`thread_role` 역할 pin), scope를 든 채 역할
//! guard를 놓고 같은 thread를 UI·Document·Render로 다시 bind할 수 없습니다. 역할 해제는 마지막
//! scope가 drop될 때까지 미뤄집니다.
//!
//! ## decoded pixel format
//!
//! 출력은 [`DecodedPixelFormat::Rgba8Unorm`] 하나로 고정합니다.
//!
//! - 채널 순서 R, G, B, A. 채널당 8-bit unsigned normalized(`0..=255` → `0.0..=1.0`).
//! - RGB는 이미지 색공간([`ColorSpace`]: sRGB 또는 Display P3)의 **비선형 전달 함수로 인코딩된**
//!   값입니다. 선형화는 GPU sampling(sRGB texture format) 또는 upload 단계가 담당합니다.
//! - 알파는 선형이며 **비연관(straight) 알파**입니다(core-types `Color`와 같은 규약).
//!   premultiply는 mip 생성·upload(XI.7.2)에서 선형 공간으로 수행합니다.
//! - row-major, 원점은 좌상단, 행 사이 padding 없음(stride = width × 4 bytes).
//! - 그 밖의 색공간(embedded ICC 등)은 decoder가 sRGB 또는 Display P3로 변환해 반환합니다.
//!   색공간 정보가 없는 이미지는 sRGB로 간주합니다.
//! - HDR·채널당 8-bit 초과 정밀도는 초기 범위에서 제외합니다(아키텍처 §10.3).
//!
//! ## 손상 입력
//!
//! decoder 입력은 신뢰되지 않은 bytes입니다(아키텍처 §37.2).
//!
//! - 구현은 어떤 입력에도 panic하지 않고 [`ImageDecodeError`]를 반환해야 합니다. release
//!   profile은 `panic = "abort"`라 `catch_unwind`로 복구할 수 없습니다.
//! - [`decode_on_worker`]는 입력 크기 상한 → header probe → 크기 상한([`DecodeLimits`]) →
//!   decode → header와 출력 일치 검증 순서로 실행해, 거대한 header는 pixel buffer 할당 전에
//!   거부됩니다.
//! - [`DecodedImage`]는 생성 시 buffer 길이를 검증하므로 잘못된 출력이 upload·mip 단계로
//!   넘어가지 않습니다.

use std::fmt;

use stellar_scene::ColorSpace;

use crate::thread_role::{pin_current_role, RolePin, ThreadRole};

/// decoded pixel format. 모듈 문서의 규약을 따릅니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DecodedPixelFormat {
    /// RGBA, 채널당 8-bit unorm, RGB 비선형 인코딩, straight alpha, 좌상단 원점, padding 없음.
    Rgba8Unorm,
}

impl DecodedPixelFormat {
    /// pixel당 byte 수.
    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            DecodedPixelFormat::Rgba8Unorm => 4,
        }
    }
}

/// 이미지 decode 오류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageDecodeError {
    /// worker thread가 아닌 곳에서 decode를 시도했습니다.
    NotOnWorkerThread {
        /// 현재 thread 역할(bind되지 않았으면 `None`).
        role: Option<ThreadRole>,
    },
    /// 입력이 크기 상한을 넘습니다.
    InputTooLarge {
        /// 입력 길이.
        len: usize,
        /// 상한.
        limit: usize,
    },
    /// decoder가 지원하지 않는 형식입니다.
    UnsupportedFormat,
    /// 입력이 손상되었습니다.
    Malformed {
        /// 원인.
        reason: &'static str,
    },
    /// 너비 또는 높이가 0입니다.
    ZeroDimension,
    /// 크기가 decode 상한을 넘습니다.
    DimensionLimit {
        /// 너비.
        width: u32,
        /// 높이.
        height: u32,
    },
    /// pixel buffer가 크기·format과 맞지 않습니다.
    InvalidBuffer {
        /// 원인.
        reason: &'static str,
    },
    /// decoder 출력이 probe header와 다릅니다.
    OutputMismatch {
        /// 원인.
        reason: &'static str,
    },
}

impl fmt::Display for ImageDecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImageDecodeError::NotOnWorkerThread { role } => {
                write!(
                    f,
                    "이미지 decode는 worker thread 전용입니다(현재: {role:?})"
                )
            }
            ImageDecodeError::InputTooLarge { len, limit } => {
                write!(f, "이미지 입력이 너무 큽니다: {len} bytes (상한 {limit})")
            }
            ImageDecodeError::UnsupportedFormat => f.write_str("지원하지 않는 이미지 형식입니다"),
            ImageDecodeError::Malformed { reason } => write!(f, "손상된 이미지: {reason}"),
            ImageDecodeError::ZeroDimension => f.write_str("이미지 너비·높이는 0일 수 없습니다"),
            ImageDecodeError::DimensionLimit { width, height } => {
                write!(f, "이미지 크기가 decode 상한을 넘습니다: {width}x{height}")
            }
            ImageDecodeError::InvalidBuffer { reason } => {
                write!(f, "decoded pixel buffer 오류: {reason}")
            }
            ImageDecodeError::OutputMismatch { reason } => {
                write!(f, "decoder 출력이 header와 다릅니다: {reason}")
            }
        }
    }
}

impl std::error::Error for ImageDecodeError {}

/// decode된 이미지. pixel은 [`DecodedPixelFormat::Rgba8Unorm`]입니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedImage {
    width: u32,
    height: u32,
    color_space: ColorSpace,
    pixels: Vec<u8>,
}

/// `width × height × bytes_per_pixel`. 넘침이면 `None`.
fn buffer_len(width: u32, height: u32) -> Option<usize> {
    let width = usize::try_from(width).ok()?;
    let height = usize::try_from(height).ok()?;
    width
        .checked_mul(height)?
        .checked_mul(DecodedPixelFormat::Rgba8Unorm.bytes_per_pixel())
}

impl DecodedImage {
    /// buffer를 검증해 만듭니다. 크기는 0이 아니어야 하고 길이는 정확히 `width × height × 4`
    /// 여야 합니다.
    pub fn new(
        width: u32,
        height: u32,
        color_space: ColorSpace,
        pixels: Vec<u8>,
    ) -> Result<DecodedImage, ImageDecodeError> {
        if width == 0 || height == 0 {
            return Err(ImageDecodeError::ZeroDimension);
        }
        let expected = buffer_len(width, height).ok_or(ImageDecodeError::InvalidBuffer {
            reason: "buffer 크기 계산 넘침",
        })?;
        if pixels.len() != expected {
            return Err(ImageDecodeError::InvalidBuffer {
                reason: "buffer 길이가 width × height × 4와 다릅니다",
            });
        }
        Ok(DecodedImage {
            width,
            height,
            color_space,
            pixels,
        })
    }

    /// pixel format.
    pub fn format(&self) -> DecodedPixelFormat {
        DecodedPixelFormat::Rgba8Unorm
    }

    /// 너비(pixel).
    pub fn width(&self) -> u32 {
        self.width
    }

    /// 높이(pixel).
    pub fn height(&self) -> u32 {
        self.height
    }

    /// RGB 인코딩 색공간.
    pub fn color_space(&self) -> ColorSpace {
        self.color_space
    }

    /// 행 간격(bytes) = width × 4.
    pub fn stride(&self) -> usize {
        self.pixels.len() / self.height as usize
    }

    /// 전체 pixel bytes(row-major, 좌상단 원점).
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// pixel buffer를 소유권과 함께 꺼냅니다.
    pub fn into_pixels(self) -> Vec<u8> {
        self.pixels
    }

    /// `(x, y)` pixel의 RGBA. 범위 밖이면 `None`.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let offset = y as usize * self.stride() + x as usize * 4;
        let bytes = self.pixels.get(offset..offset + 4)?;
        Some([bytes[0], bytes[1], bytes[2], bytes[3]])
    }
}

/// decode 전 header 정보.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageHeader {
    /// 너비(pixel).
    pub width: u32,
    /// 높이(pixel).
    pub height: u32,
    /// decode 결과 RGB 인코딩 색공간.
    pub color_space: ColorSpace,
}

/// decode 자원 상한. 초기값이며 실제 값은 메모리 벤치마크(XVI) 후 조정합니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodeLimits {
    /// 입력 bytes 상한.
    pub max_input_bytes: usize,
    /// 너비·높이 각각의 상한(양 backend 공통 최대 2D texture 크기).
    pub max_dimension: u32,
    /// 전체 pixel 수 상한.
    pub max_pixels: u64,
}

impl DecodeLimits {
    /// 기본 상한: 입력 256 MiB, 변 16384 px, 64 Mi pixel(RGBA8 256 MiB).
    pub const DEFAULT: DecodeLimits = DecodeLimits {
        max_input_bytes: 256 * 1024 * 1024,
        max_dimension: 16_384,
        max_pixels: 64 * 1024 * 1024,
    };

    /// 입력 길이를 검사합니다.
    pub fn check_input(&self, len: usize) -> Result<(), ImageDecodeError> {
        if len > self.max_input_bytes {
            return Err(ImageDecodeError::InputTooLarge {
                len,
                limit: self.max_input_bytes,
            });
        }
        Ok(())
    }

    /// header 크기를 검사합니다(0 크기·변 상한·pixel 수 상한).
    pub fn check_header(&self, header: &ImageHeader) -> Result<(), ImageDecodeError> {
        if header.width == 0 || header.height == 0 {
            return Err(ImageDecodeError::ZeroDimension);
        }
        let pixels = u64::from(header.width) * u64::from(header.height);
        if header.width > self.max_dimension
            || header.height > self.max_dimension
            || pixels > self.max_pixels
            || buffer_len(header.width, header.height).is_none()
        {
            return Err(ImageDecodeError::DimensionLimit {
                width: header.width,
                height: header.height,
            });
        }
        Ok(())
    }
}

impl Default for DecodeLimits {
    fn default() -> DecodeLimits {
        DecodeLimits::DEFAULT
    }
}

/// worker thread에서만 얻을 수 있는 decode 권한 표식. `!Send`·`!Sync`입니다.
///
/// 살아 있는 동안 현재 thread의 [`ThreadRole::Worker`] 역할을 pin합니다. 역할 guard가 먼저
/// drop되어도 마지막 scope가 drop될 때까지 역할이 해제되지 않으므로, scope가 있는 thread는
/// 항상 worker입니다.
///
/// ```compile_fail
/// use stellar_renderer_core::image_decode::DecodeWorkerScope;
/// fn assert_send<T: Send>() {}
/// assert_send::<DecodeWorkerScope>();
/// ```
#[derive(Debug)]
pub struct DecodeWorkerScope {
    _pin: RolePin,
}

impl DecodeWorkerScope {
    /// 현재 thread가 [`ThreadRole::Worker`]면 역할을 pin한 scope를 반환합니다.
    pub fn current() -> Result<DecodeWorkerScope, ImageDecodeError> {
        pin_current_role(ThreadRole::Worker)
            .map(|pin| DecodeWorkerScope { _pin: pin })
            .map_err(|role| ImageDecodeError::NotOnWorkerThread { role })
    }
}

/// 이미지 decoder interface(worker 전용).
///
/// 구현은 손상 입력에 panic하지 않고 오류를 반환해야 하며, [`ImageDecoder::decode`]는
/// [`ImageDecoder::probe`]가 반환한 header와 같은 크기·색공간의 이미지를 반환해야 합니다.
pub trait ImageDecoder: Send + Sync {
    /// pixel을 decode하지 않고 header만 읽습니다.
    fn probe(
        &self,
        encoded: &[u8],
        scope: &DecodeWorkerScope,
    ) -> Result<ImageHeader, ImageDecodeError>;

    /// header 검사를 통과한 입력을 decode합니다.
    fn decode(
        &self,
        encoded: &[u8],
        header: &ImageHeader,
        scope: &DecodeWorkerScope,
    ) -> Result<DecodedImage, ImageDecodeError>;
}

/// worker thread에서 상한 검사와 출력 검증을 포함해 decode합니다.
///
/// 순서: worker 확인 → 입력 크기 → probe → header 상한 → decode → header와 출력 일치.
pub fn decode_on_worker(
    decoder: &dyn ImageDecoder,
    encoded: &[u8],
    limits: &DecodeLimits,
) -> Result<DecodedImage, ImageDecodeError> {
    let scope = DecodeWorkerScope::current()?;
    limits.check_input(encoded.len())?;
    let header = decoder.probe(encoded, &scope)?;
    limits.check_header(&header)?;
    let image = decoder.decode(encoded, &header, &scope)?;
    if image.width() != header.width || image.height() != header.height {
        return Err(ImageDecodeError::OutputMismatch {
            reason: "크기가 header와 다릅니다",
        });
    }
    if image.color_space() != header.color_space {
        return Err(ImageDecodeError::OutputMismatch {
            reason: "색공간이 header와 다릅니다",
        });
    }
    Ok(image)
}
