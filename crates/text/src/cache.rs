//! shaping·줄 레이아웃 cache key (X.10.5).
//!
//! - [`ShapingCacheKey`]: paragraph shaping 결과([`ShapedParagraph`](crate::paragraph::ShapedParagraph))의
//!   key. **text hash**(paragraph 텍스트), **style hash**(span 범위·style index·언어·기준 방향과 style별
//!   글꼴 크기·feature·variation), **font face hash**(style별 fallback chain 항목의 file hash·face index·axes·
//!   사용 가능 여부), **locale**, **target profile**을 담습니다. style hash·font face hash는 style 표 전체가
//!   아니라 그 paragraph가 쓰는 style([`paragraph_styles`])만 담으므로, 다른 paragraph만 쓰는 style이 바뀌어도
//!   key가 그대로입니다.
//! - [`LineLayoutCacheKey`]: 줄 레이아웃 결과(X.10.2 `ParagraphLines`)의 key. shaping key에 **너비 제약**,
//!   paragraph 레이아웃 속성(정렬·줄 높이·wrap), 줄바꿈 옵션(word-break·엄격도)을 더합니다.
//!
//! hash는 [`StableHasher`](FNV-1a 128-bit, 필드 길이 접두)로 계산합니다. 실행·플랫폼과 무관하게 같은
//! 입력은 같은 값입니다. key는 저장하지 않는 런타임 값이며, cache([`LayoutCache`])는 hash가 같아도 원본
//! 입력을 다시 비교해 충돌로 잘못된 결과를 돌려주지 않게 합니다(X.10.6 incremental 엔진).
//!
//! font face hash는 chain 항목이 지금 **사용 가능한지**도 담으므로, 누락 폰트가 설치·등록되면 key가 바뀌어
//! 다시 shaping합니다.

use std::collections::BTreeMap;

use crate::bidi::BaseDirection;
use crate::font::{FontFaceRef, FontSource};
use crate::font_runs::FaceSource;
use crate::itemize::StyleSpan;
use crate::line_break::{LineBreakOptions, LineBreakStrictness, WordBreak};
use crate::line_layout::WrapMode;
use crate::paragraph::{ParagraphInput, TextStyleSpec};
use crate::registry::FontHandle;
use crate::shaping::LanguageTag;
use crate::text_layout::{LineHeight, ParagraphLayoutStyle, TextAlign};
use crate::units::TextUnit;

/// 결정론적 128-bit FNV-1a hasher. 가변 길이 필드는 길이를 먼저 씁니다.
#[derive(Debug, Clone)]
pub struct StableHasher(u128);

impl Default for StableHasher {
    fn default() -> StableHasher {
        StableHasher::new()
    }
}

impl StableHasher {
    const OFFSET: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;

    /// 빈 상태.
    pub fn new() -> StableHasher {
        StableHasher(StableHasher::OFFSET)
    }

    /// bytes를 그대로 씁니다.
    pub fn write_bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u128::from(*byte);
            self.0 = self.0.wrapping_mul(StableHasher::PRIME);
        }
    }

    /// 길이 접두 bytes.
    pub fn write_len_bytes(&mut self, bytes: &[u8]) {
        self.write_u64(bytes.len() as u64);
        self.write_bytes(bytes);
    }

    /// little-endian `u64`.
    pub fn write_u64(&mut self, value: u64) {
        self.write_bytes(&value.to_le_bytes());
    }

    /// little-endian `u32`.
    pub fn write_u32(&mut self, value: u32) {
        self.write_bytes(&value.to_le_bytes());
    }

    /// little-endian `i32`.
    pub fn write_i32(&mut self, value: i32) {
        self.write_bytes(&value.to_le_bytes());
    }

    /// `u8`.
    pub fn write_u8(&mut self, value: u8) {
        self.write_bytes(&[value]);
    }

    /// 결과.
    pub fn finish(&self) -> u128 {
        self.0
    }
}

/// 128-bit 내용 hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hash128(pub u128);

/// 선택된 target profile을 가리키는 호출자 제공 key(profile id와 고정 version의 digest 등, IX.10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct TargetProfileKey(pub u128);

/// paragraph shaping cache key (X.10.5).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ShapingCacheKey {
    /// paragraph 텍스트 hash.
    pub text: Hash128,
    /// span·style 설정 hash.
    pub style: Hash128,
    /// font face(chain 항목·사용 가능 여부) hash.
    pub font_faces: Hash128,
    /// locale.
    pub locale: LanguageTag,
    /// target profile.
    pub target_profile: TargetProfileKey,
}

/// 줄 레이아웃 cache key (X.10.5).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LineLayoutCacheKey {
    /// shaping key.
    pub shaping: ShapingCacheKey,
    /// 너비 제약(없으면 `None`).
    pub width: Option<TextUnit>,
    /// paragraph 레이아웃 속성·줄바꿈 옵션 hash.
    pub layout: Hash128,
}

/// paragraph 텍스트 hash.
pub fn text_hash(text: &str) -> Hash128 {
    let mut h = StableHasher::new();
    h.write_len_bytes(text.as_bytes());
    Hash128(h.finish())
}

fn write_language(h: &mut StableHasher, language: Option<&LanguageTag>) {
    match language {
        Some(tag) => {
            h.write_u8(1);
            h.write_len_bytes(tag.as_str().as_bytes());
        }
        None => h.write_u8(0),
    }
}

fn write_span(h: &mut StableHasher, span: &StyleSpan) {
    h.write_u64(span.range.start as u64);
    h.write_u64(span.range.end as u64);
    h.write_u32(span.style);
    write_language(h, span.language.as_ref());
}

/// paragraph shaping 결과가 읽는 style index(오름차순, 중복 없음).
///
/// span이 가리키는 style과, 빈 paragraph 기본 줄 metric에 쓰는 style입니다. 기본 metric은 첫 span style이
/// 없거나 표 밖이면 첫 style을 씁니다(`shape_paragraph` 규칙). 표 밖 index도 그대로 담습니다(그런 입력은
/// shaping이 오류를 냅니다).
pub fn paragraph_styles(input: &ParagraphInput<'_>, style_count: usize) -> Vec<u32> {
    let mut used: Vec<u32> = input.spans.iter().map(|span| span.style).collect();
    let first_known = input
        .spans
        .first()
        .and_then(|span| usize::try_from(span.style).ok())
        .is_some_and(|style| style < style_count);
    if !first_known && style_count > 0 {
        used.push(0);
    }
    // 문단 root inline box style(strut, IX.11.12)도 결과(기본 metric)를 바꿉니다.
    if let Some(strut) = input
        .strut_style
        .filter(|index| usize::try_from(*index).is_ok_and(|i| i < style_count))
    {
        used.push(strut);
    }
    used.sort_unstable();
    used.dedup();
    used
}

/// style 표의 `index` 항목(표 밖이면 `None`).
pub(crate) fn style_at<'s, 'a>(
    styles: &'s [TextStyleSpec<'a>],
    index: u32,
) -> Option<&'s TextStyleSpec<'a>> {
    usize::try_from(index).ok().and_then(|i| styles.get(i))
}

/// span·기준 방향과 paragraph가 쓰는 style([`paragraph_styles`])별 글꼴 크기·feature·variation hash.
pub fn style_hash(input: &ParagraphInput<'_>, styles: &[TextStyleSpec<'_>]) -> Hash128 {
    let mut h = StableHasher::new();
    h.write_u8(match input.base_direction {
        BaseDirection::LeftToRight => 0,
        BaseDirection::RightToLeft => 1,
        BaseDirection::Auto => 2,
    });
    h.write_u64(input.spans.len() as u64);
    for span in input.spans {
        write_span(&mut h, span);
    }
    match input.strut_style {
        None => h.write_u8(0),
        Some(index) => {
            h.write_u8(1);
            h.write_u32(index);
        }
    }
    let used = paragraph_styles(input, styles.len());
    h.write_u64(used.len() as u64);
    for index in used {
        h.write_u32(index);
        let Some(style) = style_at(styles, index) else {
            h.write_u8(0);
            continue;
        };
        h.write_u8(1);
        h.write_i32(style.font_size.raw());
        h.write_u64(style.shaping.features().len() as u64);
        for feature in style.shaping.features() {
            h.write_bytes(&feature.tag.bytes());
            h.write_u32(feature.value);
        }
        h.write_u64(style.shaping.variations().len() as u64);
        for variation in style.shaping.variations() {
            h.write_bytes(&variation.tag.bytes());
            h.write_bytes(&variation.value.to_le_bytes());
        }
        write_letter_spacing(&mut h, style.letter_spacing);
    }
    Hash128(h.finish())
}

fn write_letter_spacing(
    h: &mut StableHasher,
    spacing: stellar_core_types::typography::LetterSpacing,
) {
    use stellar_core_types::typography::LetterSpacing;
    match spacing {
        LetterSpacing::Normal => h.write_u8(0),
        LetterSpacing::Px(v) => {
            h.write_u8(1);
            h.write_bytes(&v.get().to_bits().to_le_bytes());
        }
        LetterSpacing::Em(v) => {
            h.write_u8(2);
            h.write_bytes(&v.get().to_bits().to_le_bytes());
        }
    }
}

fn write_face_ref(h: &mut StableHasher, face: &FontFaceRef) {
    h.write_u8(match face.source() {
        FontSource::Project => 1,
        FontSource::System => 2,
        FontSource::External => 3,
    });
    h.write_bytes(face.file_hash().sha256_digest());
    h.write_u32(face.face_index());
    h.write_u64(face.variations().len() as u64);
    for variation in face.variations() {
        h.write_bytes(&variation.tag.bytes());
        h.write_bytes(&variation.value.to_le_bytes());
    }
}

/// chain 항목별로 사용 가능한(registry에 있고 face가 로드된) handle. 사용할 수 없으면 `None`.
pub(crate) fn loaded_handles<S: FaceSource + ?Sized>(
    style: &TextStyleSpec<'_>,
    faces: &S,
) -> Vec<Option<FontHandle>> {
    let mut loaded = vec![None; style.chain.chain().faces().len()];
    for (index, handle) in style.chain.available() {
        if faces.face(handle).is_some() {
            if let Some(slot) = loaded.get_mut(index) {
                *slot = Some(handle);
            }
        }
    }
    loaded
}

/// paragraph가 쓰는 style([`paragraph_styles`])별 fallback chain 항목(file hash·face index·axes)과 항목별
/// 사용 가능 여부 hash.
pub fn font_face_hash<S: FaceSource + ?Sized>(
    input: &ParagraphInput<'_>,
    styles: &[TextStyleSpec<'_>],
    faces: &S,
) -> Hash128 {
    let mut h = StableHasher::new();
    let used = paragraph_styles(input, styles.len());
    h.write_u64(used.len() as u64);
    for index in used {
        h.write_u32(index);
        let Some(style) = style_at(styles, index) else {
            h.write_u8(0);
            continue;
        };
        h.write_u8(1);
        let entries = style.chain.chain().faces();
        h.write_u64(entries.len() as u64);
        for (entry, loaded) in entries.iter().zip(loaded_handles(style, faces)) {
            write_face_ref(&mut h, entry);
            h.write_u8(u8::from(loaded.is_some()));
        }
    }
    Hash128(h.finish())
}

impl ShapingCacheKey {
    /// paragraph 입력·style·face 저장소·locale·target profile로 key를 만듭니다.
    pub fn new<S: FaceSource + ?Sized>(
        input: &ParagraphInput<'_>,
        styles: &[TextStyleSpec<'_>],
        faces: &S,
        locale: &LanguageTag,
        target_profile: TargetProfileKey,
    ) -> ShapingCacheKey {
        ShapingCacheKey {
            text: text_hash(input.text),
            style: style_hash(input, styles),
            font_faces: font_face_hash(input, styles, faces),
            locale: locale.clone(),
            target_profile,
        }
    }
}

impl LineLayoutCacheKey {
    /// shaping key에 너비·paragraph 레이아웃 속성·줄바꿈 옵션을 더합니다. 줄바꿈 옵션의 locale은 shaping
    /// key의 locale과 같아야 하며 hash에도 넣습니다.
    pub fn new(
        shaping: ShapingCacheKey,
        style: &ParagraphLayoutStyle,
        breaks: &LineBreakOptions,
        width: Option<TextUnit>,
    ) -> LineLayoutCacheKey {
        let mut h = StableHasher::new();
        h.write_u8(match style.align {
            TextAlign::Start => 0,
            TextAlign::Center => 1,
            TextAlign::End => 2,
            TextAlign::Justify => 3,
        });
        match style.line_height {
            LineHeight::Auto => h.write_u8(0),
            LineHeight::Multiplier(ratio) => {
                h.write_u8(1);
                h.write_u32(ratio.raw());
            }
            LineHeight::Fixed(fixed) => {
                h.write_u8(2);
                h.write_i32(fixed.raw());
            }
        }
        h.write_u8(match style.wrap {
            WrapMode::Wrap => 0,
            WrapMode::NoWrap => 1,
        });
        h.write_u8(match breaks.word_break {
            WordBreak::Normal => 0,
            WordBreak::KeepAll => 1,
        });
        h.write_u8(match breaks.strictness {
            LineBreakStrictness::Strict => 0,
            LineBreakStrictness::Normal => 1,
        });
        h.write_len_bytes(breaks.locale.as_str().as_bytes());
        LineLayoutCacheKey {
            shaping,
            width,
            layout: Hash128(h.finish()),
        }
    }
}

/// hit·miss를 세는 결정론적 cache. 값과 함께 원본 검증 값(`check`)을 보관해, key가 같아도 검증 값이
/// 다르면 miss로 처리합니다(hash 충돌 방어).
#[derive(Debug, Clone)]
pub struct LayoutCache<K: Ord, C: PartialEq, V> {
    entries: BTreeMap<K, (C, V)>,
    hits: u64,
    misses: u64,
}

impl<K: Ord, C: PartialEq, V> Default for LayoutCache<K, C, V> {
    fn default() -> LayoutCache<K, C, V> {
        LayoutCache {
            entries: BTreeMap::new(),
            hits: 0,
            misses: 0,
        }
    }
}

impl<K: Ord, C: PartialEq, V> LayoutCache<K, C, V> {
    /// 빈 cache.
    pub fn new() -> LayoutCache<K, C, V> {
        LayoutCache::default()
    }

    /// key·검증 값이 모두 같은 항목을 찾습니다. hit·miss를 셉니다.
    pub fn get(&mut self, key: &K, check: &C) -> Option<&V> {
        match self.entries.get(key) {
            Some((stored, value)) if stored == check => {
                self.hits += 1;
                Some(value)
            }
            _ => {
                self.misses += 1;
                None
            }
        }
    }

    /// hit·miss를 세지 않고 key의 값을 봅니다.
    pub fn peek(&self, key: &K) -> Option<&V> {
        self.entries.get(key).map(|(_, value)| value)
    }

    /// 항목을 넣습니다(같은 key는 바꿈).
    pub fn insert(&mut self, key: K, check: C, value: V) {
        self.entries.insert(key, (check, value));
    }

    /// hit 수.
    pub fn hits(&self) -> u64 {
        self.hits
    }

    /// miss 수.
    pub fn misses(&self) -> u64 {
        self.misses
    }

    /// 항목 수.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// 비어 있는지.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 조건을 만족하지 않는 항목을 지웁니다(메모리 회수용).
    pub fn retain(&mut self, mut keep: impl FnMut(&K) -> bool) {
        self.entries.retain(|k, _| keep(k));
    }
}
