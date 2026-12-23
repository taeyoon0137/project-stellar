//! texture cache key (XI.7.3).
//!
//! decode된 이미지 texture를 공유하는 cache의 key입니다.
//!
//! **key = [`AssetContentHash`] + [`DecodeSettings`] + [`ColorTransform`]**
//!
//! - **asset content hash**: asset 원본 bytes의 content hash(V.1.5, ADR-0004: SHA-256, 문자열
//!   `sha256:<64자리 소문자 16진수>`). 프로젝트는 asset을 `assets/`에 ContentHash 기반으로
//!   저장하므로(아키텍처 §29.1) 같은 bytes는 어떤 프로젝트 경로·`AssetRef`(III.2.3)·외부 원본
//!   경로로 들어와도 같은 hash를 갖습니다. key에는 경로·`AssetRef`·파일 이름을 **넣지 않으므로**
//!   같은 content는 하나의 entry를 공유합니다(source path가 달라도 dedup).
//!   crate 의존 정책(II.2.8)상 renderer-core는 storage를 import할 수 없어, algorithm tag +
//!   32-byte digest를 같은 의미로 담는 [`AssetContentHash`]를 둡니다. asset 계층은 storage
//!   `ContentHash`의 algorithm과 digest를 그대로 넘기거나, 같은 ADR-0004 문자열을
//!   [`AssetContentHash`]의 `FromStr`로 읽습니다(두 타입이 같은 문자열 형식을 공유).
//! - **decode settings**: texture bytes를 바꾸는 decode 선택 — pixel format(XI.7.1)과 mipmap
//!   여부(XI.7.2). sampling mode(Linear/Nearest, VI.8.1)는 sampler state라 texture bytes를
//!   바꾸지 않으므로 제외합니다. decode 상한([`DecodeLimits`])은 성공 여부만 바꾸고 출력은
//!   바꾸지 않으며, 실패한 decode는 cache하지 않으므로 역시 제외합니다.
//! - **color transform**: decode된 RGB를 어떤 색공간으로 해석하는지([`SourceColorSpace`]: asset
//!   embedded 또는 Image node의 `color_space_override`, VI.8.1)와 texture를 저장할 working
//!   색공간(target: sRGB 또는 Display P3, 아키텍처 §10.3)입니다. 같은 content라도 해석·target이
//!   다르면 texture bytes가 다르므로 다른 entry입니다. asset의 embedded 색공간을 알면
//!   [`TextureCacheKey::canonical_for_embedded`]로 `Override(embedded)`를 `Embedded`로 정규화해
//!   같은 texture가 두 entry로 나뉘지 않게 합니다.
//!
//! key는 모두 고정 크기 `Copy` 값이라 `Eq`/`Hash`가 정확합니다(digest 충돌 개념 없음).
//! [`TextureCacheKey::canonical_bytes`]는 고정 37 bytes 배치로 fixture·진단에 씁니다.
//!
//! [`DecodeLimits`]: crate::image_decode::DecodeLimits

use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;
use std::sync::Arc;

use stellar_scene::ColorSpace;

use crate::digest::fnv1a64;
use crate::image_decode::DecodedPixelFormat;
use crate::tessellation::{CacheOutcome, CacheStats};

/// content hash 알고리즘(ADR-0004 registry와 같은 이름).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ContentHashAlgorithm {
    /// SHA-256 (FIPS 180-4). 문자열 prefix `sha256`.
    Sha256,
}

impl ContentHashAlgorithm {
    /// 문자열 형식에 쓰는 안정 이름(ADR-0004).
    pub const fn name(self) -> &'static str {
        match self {
            ContentHashAlgorithm::Sha256 => "sha256",
        }
    }

    /// canonical bytes tag.
    const fn tag(self) -> u8 {
        match self {
            ContentHashAlgorithm::Sha256 => 1,
        }
    }
}

/// asset 원본 bytes의 content hash(V.1.5 `ContentHash`와 같은 의미).
///
/// 경로·`AssetRef`와 무관하게 bytes만으로 정해지는 값입니다. renderer는 hash를 계산하지 않고
/// asset 계층이 저장 시 계산한 값을 받습니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AssetContentHash {
    algorithm: ContentHashAlgorithm,
    digest: [u8; 32],
}

impl AssetContentHash {
    /// SHA-256 digest로 만듭니다.
    pub const fn sha256(digest: [u8; 32]) -> AssetContentHash {
        AssetContentHash {
            algorithm: ContentHashAlgorithm::Sha256,
            digest,
        }
    }

    /// 알고리즘.
    pub const fn algorithm(&self) -> ContentHashAlgorithm {
        self.algorithm
    }

    /// digest bytes.
    pub const fn digest(&self) -> &[u8; 32] {
        &self.digest
    }
}

impl fmt::Display for AssetContentHash {
    /// ADR-0004 문자열 형식 `sha256:<64자리 소문자 16진수>`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.algorithm.name())?;
        f.write_str(":")?;
        for byte in &self.digest {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

/// [`AssetContentHash`] 문자열 파싱 실패. storage `ParseContentHashError`와 같은 규칙입니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseAssetContentHashError {
    /// `<algorithm>:<hex>` 형태가 아닙니다.
    MissingSeparator,
    /// ADR-0004 registry에 없는 알고리즘입니다.
    UnknownAlgorithm,
    /// hex 길이가 64가 아닙니다.
    InvalidLength {
        /// 실제 hex 길이(bytes).
        actual: usize,
    },
    /// 소문자 16진수가 아닌 문자가 있습니다.
    InvalidHexDigit {
        /// 위반 문자.
        found: char,
    },
}

impl fmt::Display for ParseAssetContentHashError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseAssetContentHashError::MissingSeparator => {
                f.write_str("content hash는 '<algorithm>:<hex>' 형태여야 합니다")
            }
            ParseAssetContentHashError::UnknownAlgorithm => {
                f.write_str("알 수 없는 hash 알고리즘입니다")
            }
            ParseAssetContentHashError::InvalidLength { actual } => {
                write!(f, "hex 길이가 잘못되었습니다: 기대 64, 실제 {actual}")
            }
            ParseAssetContentHashError::InvalidHexDigit { found } => {
                write!(f, "소문자 16진수가 아닌 문자입니다: {found:?}")
            }
        }
    }
}

impl std::error::Error for ParseAssetContentHashError {}

impl FromStr for AssetContentHash {
    type Err = ParseAssetContentHashError;

    /// ADR-0004 문자열(`sha256:<64자리 소문자 16진수>`)을 읽습니다.
    ///
    /// asset 계층은 storage `ContentHash`의 `Display` 문자열을 그대로 넘길 수 있습니다. 두 타입이
    /// 같은 문자열 형식을 공유하므로 변환 경로가 표현 차이로 어긋나지 않습니다. 대문자·다중 byte
    /// 문자·길이 위반은 거부합니다.
    fn from_str(s: &str) -> Result<AssetContentHash, ParseAssetContentHashError> {
        let (name, hex) = s
            .split_once(':')
            .ok_or(ParseAssetContentHashError::MissingSeparator)?;
        let algorithm = match name {
            "sha256" => ContentHashAlgorithm::Sha256,
            _ => return Err(ParseAssetContentHashError::UnknownAlgorithm),
        };
        if hex.len() != 64 {
            return Err(ParseAssetContentHashError::InvalidLength { actual: hex.len() });
        }
        // byte 길이가 맞아도 다중 byte 문자가 섞일 수 있으므로 slice 전에 모든 문자를 검사합니다.
        if let Some(found) = hex
            .chars()
            .find(|c| !(c.is_ascii_digit() || ('a'..='f').contains(c)))
        {
            return Err(ParseAssetContentHashError::InvalidHexDigit { found });
        }
        let mut digest = [0u8; 32];
        for (byte, pair) in digest.iter_mut().zip(hex.as_bytes().chunks_exact(2)) {
            *byte = (hex_value(pair[0]) << 4) | hex_value(pair[1]);
        }
        Ok(AssetContentHash { algorithm, digest })
    }
}

/// 검증된 소문자 hex 문자 하나의 값.
const fn hex_value(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        _ => 0,
    }
}

/// mipmap 생성 여부(생성은 XI.7.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MipmapMode {
    /// base level만.
    None,
    /// 1×1까지 전체 mip chain(기본).
    #[default]
    Full,
}

impl MipmapMode {
    const fn tag(self) -> u8 {
        match self {
            MipmapMode::None => 0,
            MipmapMode::Full => 1,
        }
    }
}

/// texture bytes를 바꾸는 decode 설정.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DecodeSettings {
    /// decode 출력 pixel format(XI.7.1).
    pub format: DecodedPixelFormat,
    /// mipmap 여부.
    pub mipmaps: MipmapMode,
}

impl DecodeSettings {
    /// 기본: RGBA8 unorm + 전체 mip chain.
    pub const DEFAULT: DecodeSettings = DecodeSettings {
        format: DecodedPixelFormat::Rgba8Unorm,
        mipmaps: MipmapMode::Full,
    };
}

impl Default for DecodeSettings {
    fn default() -> DecodeSettings {
        DecodeSettings::DEFAULT
    }
}

/// decoded pixel format의 canonical tag.
const fn format_tag(format: DecodedPixelFormat) -> u8 {
    match format {
        DecodedPixelFormat::Rgba8Unorm => 1,
    }
}

/// decode된 RGB를 해석할 색공간.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SourceColorSpace {
    /// asset 자체 색공간(decoder header, 정보가 없으면 sRGB — XI.7.1).
    #[default]
    Embedded,
    /// Image node의 `color_space_override`(VI.8.1).
    Override(ColorSpace),
}

impl SourceColorSpace {
    /// Image payload의 `color_space_override` 값으로 만듭니다.
    pub const fn from_override(color_space_override: Option<ColorSpace>) -> SourceColorSpace {
        match color_space_override {
            Some(space) => SourceColorSpace::Override(space),
            None => SourceColorSpace::Embedded,
        }
    }

    /// 실제 해석 색공간. `embedded`는 decoder header의 색공간입니다.
    pub const fn resolve(self, embedded: ColorSpace) -> ColorSpace {
        match self {
            SourceColorSpace::Embedded => embedded,
            SourceColorSpace::Override(space) => space,
        }
    }

    /// canonical tag: Embedded는 0, Override는 core-types `ColorSpace::tag()`(0이 아님).
    const fn tag(self) -> u8 {
        match self {
            SourceColorSpace::Embedded => 0,
            SourceColorSpace::Override(space) => space.tag(),
        }
    }
}

/// 원본 해석 색공간 → texture 저장 working 색공간 변환.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ColorTransform {
    /// 원본 RGB 해석.
    pub source: SourceColorSpace,
    /// texture를 저장할 working 색공간.
    pub target: ColorSpace,
}

impl ColorTransform {
    /// 변환을 만듭니다.
    pub const fn new(source: SourceColorSpace, target: ColorSpace) -> ColorTransform {
        ColorTransform { source, target }
    }

    /// `embedded` 색공간 asset에 적용할 때 색공간 변환이 없으면 참입니다.
    pub const fn is_identity_for(&self, embedded: ColorSpace) -> bool {
        matches!(
            (self.source.resolve(embedded), self.target),
            (ColorSpace::Srgb, ColorSpace::Srgb) | (ColorSpace::DisplayP3, ColorSpace::DisplayP3)
        )
    }

    /// asset의 embedded 색공간을 알 때 쓰는 정규형.
    ///
    /// `Override(X)`인데 X가 `embedded`와 같으면 해석 결과가 `Embedded`와 같으므로 `Embedded`로
    /// 바꿉니다. 그 외에는 그대로입니다. embedded 색공간은 decoder header(색공간 정보가 없으면
    /// sRGB, XI.7.1)나 asset metadata에서 얻습니다. 모르는 상태에서는 정규화하지 않고 원래
    /// key를 쓰며, 이때는 같은 texture가 두 entry로 나뉠 수 있습니다(보수적 miss).
    pub const fn canonical_for(&self, embedded: ColorSpace) -> ColorTransform {
        let source = match self.source {
            SourceColorSpace::Override(space) if space.tag() == embedded.tag() => {
                SourceColorSpace::Embedded
            }
            other => other,
        };
        ColorTransform {
            source,
            target: self.target,
        }
    }
}

/// texture cache key 길이(bytes).
pub const TEXTURE_KEY_BYTES: usize = 1 + 32 + 1 + 1 + 1 + 1;

/// texture cache key = asset content hash + decode settings + color transform.
///
/// 경로·`AssetRef`·sampling·decode 상한은 key가 아닙니다(모듈 문서).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextureCacheKey {
    content: AssetContentHash,
    settings: DecodeSettings,
    color: ColorTransform,
}

impl TextureCacheKey {
    /// key를 만듭니다.
    pub const fn new(
        content: AssetContentHash,
        settings: DecodeSettings,
        color: ColorTransform,
    ) -> TextureCacheKey {
        TextureCacheKey {
            content,
            settings,
            color,
        }
    }

    /// asset content hash.
    pub const fn content(&self) -> AssetContentHash {
        self.content
    }

    /// decode settings.
    pub const fn settings(&self) -> DecodeSettings {
        self.settings
    }

    /// color transform.
    pub const fn color(&self) -> ColorTransform {
        self.color
    }

    /// embedded 색공간을 알 때의 정규 key([`ColorTransform::canonical_for`]).
    ///
    /// `Override(embedded)`와 `Embedded`가 같은 entry를 공유하게 합니다.
    pub const fn canonical_for_embedded(&self, embedded: ColorSpace) -> TextureCacheKey {
        TextureCacheKey {
            content: self.content,
            settings: self.settings,
            color: self.color.canonical_for(embedded),
        }
    }

    /// 고정 배치 canonical bytes.
    ///
    /// `[0]` algorithm tag, `[1..33]` digest, `[33]` pixel format tag, `[34]` mipmap tag,
    /// `[35]` source 색공간 tag(Embedded 0, Override는 `ColorSpace::tag()`), `[36]` target
    /// `ColorSpace::tag()`.
    pub fn canonical_bytes(&self) -> [u8; TEXTURE_KEY_BYTES] {
        let mut out = [0u8; TEXTURE_KEY_BYTES];
        out[0] = self.content.algorithm.tag();
        out[1..33].copy_from_slice(&self.content.digest);
        out[33] = format_tag(self.settings.format);
        out[34] = self.settings.mipmaps.tag();
        out[35] = self.color.source.tag();
        out[36] = self.color.target.tag();
        out
    }

    /// canonical bytes의 FNV-1a 64 digest(로그·fixture용, 동등성 판정에는 쓰지 않음).
    pub fn digest(&self) -> u64 {
        fnv1a64(&self.canonical_bytes())
    }
}

/// cache에서 얻은 texture와 조회 결과.
#[derive(Debug)]
pub struct CachedTexture<T> {
    /// 공유 texture.
    pub texture: Arc<T>,
    /// hit/miss.
    pub outcome: CacheOutcome,
}

/// content 기반 texture cache.
///
/// value 타입은 backend 중립입니다(CPU decode 결과, 이후 GPU handle 등). 실패한 생성은
/// 저장하지 않습니다(다음 조회에서 재시도). 예산·eviction은 XVI.5 범위입니다.
#[derive(Debug)]
pub struct TextureCache<T> {
    entries: HashMap<TextureCacheKey, Arc<T>>,
    hits: u64,
    misses: u64,
}

impl<T> Default for TextureCache<T> {
    fn default() -> TextureCache<T> {
        TextureCache {
            entries: HashMap::new(),
            hits: 0,
            misses: 0,
        }
    }
}

impl<T> TextureCache<T> {
    /// 빈 cache.
    pub fn new() -> TextureCache<T> {
        TextureCache::default()
    }

    /// key로 조회하고 hit/miss를 기록합니다.
    pub fn lookup(&mut self, key: &TextureCacheKey) -> Option<Arc<T>> {
        match self.entries.get(key) {
            Some(texture) => {
                self.hits = self.hits.saturating_add(1);
                Some(Arc::clone(texture))
            }
            None => {
                self.misses = self.misses.saturating_add(1);
                None
            }
        }
    }

    /// texture를 저장하고 공유 handle을 반환합니다. 같은 key가 있으면 교체합니다.
    pub fn insert(&mut self, key: TextureCacheKey, texture: T) -> Arc<T> {
        let texture = Arc::new(texture);
        self.entries.insert(key, Arc::clone(&texture));
        texture
    }

    /// 조회하고, 없으면 `create`로 만들어 저장합니다. `create` 실패는 저장하지 않습니다.
    pub fn get_or_create<E>(
        &mut self,
        key: TextureCacheKey,
        create: impl FnOnce(&TextureCacheKey) -> Result<T, E>,
    ) -> Result<CachedTexture<T>, E> {
        if let Some(texture) = self.lookup(&key) {
            return Ok(CachedTexture {
                texture,
                outcome: CacheOutcome::Hit,
            });
        }
        let texture = create(&key)?;
        Ok(CachedTexture {
            texture: self.insert(key, texture),
            outcome: CacheOutcome::Miss,
        })
    }

    /// entry를 제거합니다.
    pub fn remove(&mut self, key: &TextureCacheKey) -> Option<Arc<T>> {
        self.entries.remove(key)
    }

    /// 모든 entry를 제거합니다(통계는 유지).
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// entry 수.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// entry가 없으면 참입니다.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 통계.
    pub fn stats(&self) -> CacheStats {
        CacheStats {
            hits: self.hits,
            misses: self.misses,
            entries: self.entries.len(),
        }
    }
}
