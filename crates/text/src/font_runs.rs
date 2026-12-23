//! grapheme 단위 font fallback과 missing glyph cluster 보존 (X.9.5).
//!
//! - [`assign_fonts`]: itemization 결과(X.9.2)의 각 item 안에서 **grapheme cluster마다** style의
//!   fallback chain(X.8.3)을 기록 순서대로 검사해, cluster의 모든 비무시 문자를 cmap에 가진 첫 face를
//!   고릅니다. 같은 face가 이어지는 cluster는 하나의 [`FontRun`]으로 합칩니다. item(=script·방향·언어
//!   run) 경계는 넘지 않으므로 결과 run은 grapheme·script run 단위입니다.
//! - 체인 안 어느 face도 cluster를 덮지 못하면 체인 밖 font로 바꾸지 않고(X.8.3), 체인의 첫 사용 가능
//!   face로 shaping해 `.notdef`로 표시하며 [`MissingGlyphCluster`]로 기록합니다. 사용 가능한 face가
//!   하나도 없으면 run은 face 없이 남습니다.
//! - [`shape_font_runs`]: run마다 shaping하고, shaping 결과 `.notdef` glyph가 나온 cluster도 missing
//!   으로 보존합니다(cmap에는 있지만 glyph가 없는 경우 등).
//! - **feature·variation (X.9.6)**: style의 [`ShapingStyle`] feature를 run shaping에 넘기고, variation은
//!   선택된 chain 항목([`crate::font::FontFaceRef`])의 axes 위에 style axes를 덮어(같은 tag는 style 우선)
//!   face instance를 만듭니다.
//! - Default_Ignorable 문자(ZWJ, variation selector, BiDi 제어 등)는 coverage 판단에서 제외합니다.
//!   무시 문자만으로 된 cluster는 앞 cluster의 face를 따릅니다.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use crate::fallback::{FallbackSelection, ResolvedFallbackChain};
use crate::font::FontVariation;
use crate::itemize::TextItem;
use crate::registry::FontHandle;
use crate::shaping::{
    canonical_features, canonical_variations, shape, FontFace, FontFeature, GlyphId, ShapeError,
    ShapeRequest, ShapedRun,
};

/// style 하나의 OpenType feature·variation 설정 (X.9.6). 문서 style run(VI.7.2)의 feature·variation을
/// 옮긴 값이며 canonical 형식(tag 오름차순, tag당 하나, 마지막 값 우선)입니다.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct ShapingStyle {
    features: Vec<FontFeature>,
    variations: Vec<FontVariation>,
}

impl ShapingStyle {
    /// canonical 형식으로 만듭니다.
    pub fn new(features: Vec<FontFeature>, variations: Vec<FontVariation>) -> ShapingStyle {
        ShapingStyle {
            features: canonical_features(features),
            variations: canonical_variations(variations),
        }
    }

    pub(crate) fn effective_axes(&self, face: &crate::font::FontFaceRef) -> Vec<FontVariation> {
        canonical_variations(face.variations().iter().chain(self.variations()).copied())
    }

    /// feature(정렬됨).
    pub fn features(&self) -> &[FontFeature] {
        &self.features
    }

    /// variation(정렬됨).
    pub fn variations(&self) -> &[FontVariation] {
        &self.variations
    }
}

/// registry handle에 대응하는 로드된 face를 주는 저장소.
pub trait FaceSource {
    /// handle의 face. 로드되지 않았으면 `None`.
    fn face(&self, handle: FontHandle) -> Option<&FontFace>;
}

/// 결정론적 메모리 face 저장소(handle 오름차순).
#[derive(Debug, Clone, Default)]
pub struct LoadedFaces {
    faces: BTreeMap<FontHandle, FontFace>,
}

impl LoadedFaces {
    /// 빈 저장소.
    pub fn new() -> LoadedFaces {
        LoadedFaces::default()
    }

    /// handle에 face를 연결합니다. 이미 있으면 바꿉니다.
    pub fn insert(&mut self, handle: FontHandle, face: FontFace) {
        self.faces.insert(handle, face);
    }

    /// 연결된 face 수.
    pub fn len(&self) -> usize {
        self.faces.len()
    }

    /// 비어 있는지.
    pub fn is_empty(&self) -> bool {
        self.faces.is_empty()
    }
}

impl FaceSource for LoadedFaces {
    fn face(&self, handle: FontHandle) -> Option<&FontFace> {
        self.faces.get(&handle)
    }
}

/// font run이 쓰는 face.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RunFace {
    /// fallback chain `chain_index`번 항목.
    Face {
        /// chain 안 위치(variation axes는 이 항목의 것).
        chain_index: usize,
        /// 등록 handle.
        handle: FontHandle,
    },
    /// 사용 가능한 face가 없습니다(shaping하지 않음, 폭 0).
    None,
}

/// 같은 item 안에서 같은 face를 쓰는 연속 구간.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FontRun {
    /// paragraph 안 byte 범위.
    pub range: Range<usize>,
    /// itemization item index.
    pub item: usize,
    /// face.
    pub face: RunFace,
}

/// glyph가 없는 cluster의 원인.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MissingReason {
    /// 체인 안 어느 face도 cluster의 문자를 모두 갖지 않습니다.
    NoCoveringFace,
    /// shaping 결과가 `.notdef` glyph입니다.
    NotdefAfterShaping,
}

/// glyph가 없는 cluster(missing glyph cluster) 하나.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MissingGlyphCluster {
    /// paragraph 안 byte 범위.
    pub range: Range<usize>,
    /// itemization item index.
    pub item: usize,
    /// 원인.
    pub reason: MissingReason,
}

/// font 할당 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontAssignment {
    /// 논리 순서 font run.
    pub runs: Vec<FontRun>,
    /// missing glyph cluster(시작 offset 오름차순).
    pub missing: Vec<MissingGlyphCluster>,
}

/// font 할당·shaping 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontRunError {
    /// item의 style index에 해당하는 fallback chain이 없습니다.
    UnknownStyle {
        /// item index.
        item: usize,
        /// style index.
        style: u32,
    },
    /// item 범위가 텍스트와 맞지 않습니다.
    InvalidItem {
        /// item index.
        item: usize,
    },
    /// font 할당과 fallback chain의 index 또는 handle이 일치하지 않습니다.
    InvalidFace {
        /// 할당된 chain index.
        chain_index: usize,
    },
    /// shaping 실패.
    Shape(ShapeError),
}

impl fmt::Display for FontRunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FontRunError::UnknownStyle { item, style } => {
                write!(f, "item {item}의 style {style}에 fallback chain이 없습니다")
            }
            FontRunError::InvalidItem { item } => {
                write!(f, "item {item}의 범위가 텍스트 문자 경계와 맞지 않습니다")
            }
            FontRunError::InvalidFace { chain_index } => write!(
                f,
                "font run이 fallback chain 항목 {chain_index}와 일치하지 않습니다"
            ),
            FontRunError::Shape(err) => write!(f, "font run shaping 실패: {err}"),
        }
    }
}

impl std::error::Error for FontRunError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            FontRunError::Shape(err) => Some(err),
            _ => None,
        }
    }
}

impl From<ShapeError> for FontRunError {
    fn from(err: ShapeError) -> FontRunError {
        FontRunError::Shape(err)
    }
}

/// Default_Ignorable_Code_Point(Unicode DerivedCoreProperties)인지. coverage 판단에서 제외합니다.
pub fn is_default_ignorable(c: char) -> bool {
    matches!(
        u32::from(c),
        0x00AD
            | 0x034F
            | 0x061C
            | 0x115F..=0x1160
            | 0x17B4..=0x17B5
            | 0x180B..=0x180F
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x206F
            | 0x3164
            | 0xFE00..=0xFE0F
            | 0xFEFF
            | 0xFFA0
            | 0xFFF0..=0xFFF8
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0000..=0xE0FFF
    )
}

/// face가 cluster의 모든 비무시 문자를 cmap에 갖는지.
fn covers(face: &FontFace, cluster: &str) -> bool {
    cluster
        .chars()
        .filter(|c| !is_default_ignorable(*c))
        .all(|c| face.nominal_glyph(c).is_some())
}

/// item마다 grapheme 단위로 fallback face를 고릅니다 (X.9.5).
///
/// `chains[style]`이 style의 해석된 fallback chain입니다.
pub fn assign_fonts<S: FaceSource + ?Sized>(
    text: &str,
    items: &[TextItem],
    chains: &[ResolvedFallbackChain<'_>],
    faces: &S,
) -> Result<FontAssignment, FontRunError> {
    let mut runs: Vec<FontRun> = Vec::new();
    let mut missing = Vec::new();
    for (item_index, item) in items.iter().enumerate() {
        let chain = usize::try_from(item.style)
            .ok()
            .and_then(|s| chains.get(s))
            .ok_or(FontRunError::UnknownStyle {
                item: item_index,
                style: item.style,
            })?;
        let segment = text
            .get(item.range.clone())
            .ok_or(FontRunError::InvalidItem { item: item_index })?;
        // 체인 순서상 첫 로드된 face(아무도 덮지 못할 때 .notdef 표시용).
        let fallback = chain
            .available()
            .find(|(_, h)| faces.face(*h).is_some())
            .map_or(RunFace::None, |(chain_index, handle)| RunFace::Face {
                chain_index,
                handle,
            });
        let mut previous: Option<RunFace> = None;
        for (offset, cluster) in segment.grapheme_indices(true) {
            let range = item.range.start + offset..item.range.start + offset + cluster.len();
            let face = if cluster.chars().all(is_default_ignorable) {
                // 무시 문자만으로 된 cluster는 coverage를 판단할 문자가 없어 앞 cluster face를 따릅니다.
                previous.unwrap_or(fallback)
            } else {
                match chain.select(|h| faces.face(h).is_some_and(|f| covers(f, cluster))) {
                    FallbackSelection::Face {
                        chain_index,
                        handle,
                    } => RunFace::Face {
                        chain_index,
                        handle,
                    },
                    FallbackSelection::NoFace => {
                        missing.push(MissingGlyphCluster {
                            range: range.clone(),
                            item: item_index,
                            reason: MissingReason::NoCoveringFace,
                        });
                        fallback
                    }
                }
            };
            previous = Some(face);
            match runs.last_mut() {
                Some(run)
                    if run.item == item_index
                        && run.face == face
                        && run.range.end == range.start =>
                {
                    run.range.end = range.end;
                }
                _ => runs.push(FontRun {
                    range,
                    item: item_index,
                    face,
                }),
            }
        }
    }
    Ok(FontAssignment { runs, missing })
}

/// shaping된 font run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapedFontRun {
    /// 실제 shaping에 선택한 face와 style을 적용한 최종 variation 좌표.
    pub instance: Option<crate::font::FontFaceRef>,
    /// font run.
    pub run: FontRun,
    /// shaping 결과. face가 없으면 `None`.
    pub shaped: Option<ShapedRun>,
}

/// font run마다 item의 script·방향·언어와 style feature·variation으로 shaping하고, `.notdef` cluster를
/// missing에 더합니다.
///
/// `chains[style]`·`styles[style]`이 item style의 fallback chain과 shaping 설정입니다. 반환하는 missing
/// 목록은 할당 단계 missing과 shaping 단계 missing을 합쳐 시작 offset 오름차순으로 정렬하고, 같은
/// 범위는 할당 단계 원인 하나만 남깁니다.
pub fn shape_font_runs<S: FaceSource + ?Sized>(
    text: &str,
    items: &[TextItem],
    assignment: &FontAssignment,
    chains: &[ResolvedFallbackChain<'_>],
    styles: &[ShapingStyle],
    faces: &S,
) -> Result<(Vec<ShapedFontRun>, Vec<MissingGlyphCluster>), FontRunError> {
    let mut missing = assignment.missing.clone();
    // 이미 기록한 missing 범위(할당 단계 + 앞 run의 shaping 단계). 중복 확인을 선형 검색 대신 집합으로 해
    // missing 수 m에 대해 O(m log m)입니다.
    let mut recorded: BTreeSet<(usize, usize)> = missing
        .iter()
        .map(|m| (m.range.start, m.range.end))
        .collect();
    let mut shaped_runs = Vec::with_capacity(assignment.runs.len());
    // 같은 (face, axes) instance는 한 번만 만듭니다.
    let mut instances: BTreeMap<(FontHandle, Vec<FontVariation>), FontFace> = BTreeMap::new();
    for run in &assignment.runs {
        let item = items
            .get(run.item)
            .ok_or(FontRunError::InvalidItem { item: run.item })?;
        let style_index = usize::try_from(item.style).ok();
        let unknown_style = FontRunError::UnknownStyle {
            item: run.item,
            style: item.style,
        };
        let style = style_index
            .and_then(|s| styles.get(s))
            .ok_or(unknown_style.clone())?;
        let chain = style_index
            .and_then(|s| chains.get(s))
            .ok_or(unknown_style)?;
        let RunFace::Face {
            chain_index,
            handle,
        } = run.face
        else {
            shaped_runs.push(ShapedFontRun {
                run: run.clone(),
                shaped: None,
                instance: None,
            });
            continue;
        };
        let Some(base) = faces.face(handle) else {
            shaped_runs.push(ShapedFontRun {
                run: run.clone(),
                shaped: None,
                instance: None,
            });
            continue;
        };
        let entry = chain
            .face_for_handle(chain_index, handle)
            .ok_or(FontRunError::InvalidFace { chain_index })?;
        let axes = style.effective_axes(entry);
        let face = instances
            .entry((handle, axes))
            .or_insert_with_key(|(_, axes)| {
                if base.variations() == axes {
                    base.clone()
                } else {
                    base.with_variations(axes)
                }
            });
        let shaped = shape(
            face,
            &ShapeRequest {
                text,
                range: run.range.clone(),
                direction: item.direction(),
                script: item.script,
                language: item.language.as_ref(),
                features: style.features(),
            },
        )?;
        for range in notdef_clusters(&shaped) {
            if recorded.insert((range.start, range.end)) {
                missing.push(MissingGlyphCluster {
                    range,
                    item: run.item,
                    reason: MissingReason::NotdefAfterShaping,
                });
            }
        }
        shaped_runs.push(ShapedFontRun {
            run: run.clone(),
            shaped: Some(shaped),
            instance: Some(crate::font::FontFaceRef::new(
                entry.source(),
                entry.file_hash(),
                entry.face_index(),
                face.variations().to_vec(),
            )),
        });
    }
    missing.sort_by_key(|m| (m.range.start, m.reason));
    Ok((shaped_runs, missing))
}

/// run 안에서 `.notdef` glyph를 가진 shaping cluster 범위(오름차순, cluster 시작마다 하나).
///
/// `.notdef` glyph의 cluster 시작을 정렬해 중복을 지운 뒤 범위로 바꿉니다. 이미 넣은 범위를 선형 검색하지
/// 않으므로 비용은 glyph 수 n에 대해 O(n log n)입니다.
pub fn notdef_clusters(run: &ShapedRun) -> Vec<Range<usize>> {
    let mut starts: Vec<usize> = run.glyphs.iter().map(|g| g.cluster as usize).collect();
    starts.sort_unstable();
    starts.dedup();
    let mut notdef: Vec<usize> = run
        .glyphs
        .iter()
        .filter(|g| g.glyph == GlyphId::NOTDEF)
        .map(|g| g.cluster as usize)
        .collect();
    notdef.sort_unstable();
    notdef.dedup();
    notdef
        .into_iter()
        .map(|start| {
            let next = starts.partition_point(|s| *s <= start);
            let end = starts.get(next).copied().unwrap_or(run.range.end);
            start..end
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fallback::FontFallbackChain;
    use crate::font::{FontFaceRef, FontSource};
    use crate::registry::{FontFaceKey, FontRegistry, InMemoryFontRegistry};
    use crate::test_fonts::FontSpec;

    /// 테스트 font 집합: 이름별 (registry handle, face ref).
    pub(crate) struct FontSet {
        pub registry: InMemoryFontRegistry,
        pub faces: LoadedFaces,
        pub refs: Vec<FontFaceRef>,
    }

    impl FontSet {
        /// spec마다 `hash(fill = i + 1)`로 등록하고 로드합니다.
        pub(crate) fn new(specs: &[FontSpec]) -> FontSet {
            let mut registry = InMemoryFontRegistry::new();
            let mut faces = LoadedFaces::new();
            let mut refs = Vec::new();
            for (i, spec) in specs.iter().enumerate() {
                let hash = crate::font::tests::hash(u8::try_from(i + 1).expect("작은 수"));
                let handle = registry
                    .register(FontSource::Project, FontFaceKey::new(hash, 0))
                    .expect("등록");
                faces.insert(handle, FontFace::from_bytes(spec.build(), 0).expect("로드"));
                refs.push(FontFaceRef::new(FontSource::Project, hash, 0, vec![]));
            }
            FontSet {
                registry,
                faces,
                refs,
            }
        }

        pub(crate) fn chain(&self, order: &[usize]) -> FontFallbackChain {
            FontFallbackChain::new(order.iter().map(|i| self.refs[*i].clone()).collect())
                .expect("chain")
        }
    }
}
