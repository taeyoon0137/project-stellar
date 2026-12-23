//! missing font의 명시 fallback 적용과 줄바꿈 변경 진단 (XIII.6.7).
//!
//! Text node마다 기록된 **명시 fallback chain**(X.8.3)만 registry에 대해 해석합니다
//! ([`resolve_text_fonts`]).
//!
//! - chain 첫 항목(primary)이 registry에 있으면 그 face를 씁니다([`TextFaceResolution::Primary`]).
//! - primary가 없으면 chain **안에서** 기록 순서상 다음으로 등록된 항목을 씁니다
//!   ([`TextFaceResolution::Fallback`]). chain 밖의 face는 registry에 있어도(같은 family 이름의 시스템
//!   font 포함) 쓰지 않습니다. face 정체성은 이름이 아니라 file hash + face index(X.8.2)이기 때문입니다.
//! - chain 안에 등록된 항목이 하나도 없으면 [`TextFaceResolution::NoFace`]입니다. 임의 font로 대체하지
//!   않으며 렌더링은 missing glyph 경로(X.9.5)를 탑니다.
//!
//! 누락된 face 자체는 X.8.4 [`MissingFontDiagnostic`](요청 face·출처·영향 Text)으로 함께 보고합니다.
//!
//! # 줄바꿈 변경 진단
//!
//! primary가 아닌 face로 배치하면 advance·metric이 달라 줄바꿈이 바뀔 수 있습니다. 대체가 일어난 Text마다
//! [`LineBreakChangeDiagnostic`]을 만듭니다.
//!
//! - 호출자가 [`LineBreakEvidence`]로 의도 face로 마지막에 계산한 줄바꿈(기준)과 대체 결과로 다시 계산한
//!   줄바꿈을 주면 둘을 비교합니다. 같으면 진단을 만들지 않고, 다르면 [`LineBreakChange::Changed`]입니다.
//! - 어느 한쪽이라도 없으면 대체가 일어났다는 사실만으로 [`LineBreakChange::MayChange`]입니다.
//!
//! 진단에는 Text 내용이 없습니다. Text StableId, face key·출처, chain 위치, 줄 수와 줄 경계(byte offset)의
//! digest만 담습니다([`LineBreakSignature`]). 결과는 Text id 오름차순으로 결정론적입니다.
//!
//! # Text id 중복
//!
//! Text node 하나는 chain 하나를 가지므로 입력의 Text id는 고유해야 합니다. 같은 id가 **같은 chain**으로
//! 여러 번 오면 하나로 합칩니다. **다른 chain**으로 오면 어느 쪽을 쓸지가 입력 순서에 달리므로
//! [`ConflictingTextUsage`]로 거부합니다(해석과 누락 진단이 서로 다른 chain에서 나오지 않음). 따라서 같은
//! 입력 집합은 순서와 무관하게 같은 결과입니다.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Range;

use stellar_core_types::ids::StableId;
use stellar_storage::hash::ContentHash;
use stellar_text::fallback::FallbackSelection;
use stellar_text::font::FontFaceRef;
use stellar_text::line_layout::LineBreak;
use stellar_text::missing_font::{collect_missing_fonts, MissingFontDiagnostic, TextFontUsage};
use stellar_text::registry::{FontFaceKey, FontHandle, FontRegistry};

/// Text 하나의 face 해석 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextFaceResolution {
    /// chain primary(0번)가 등록되어 있음.
    Primary {
        /// 등록 face handle.
        handle: FontHandle,
    },
    /// primary가 없어 chain 안의 다음 등록 항목을 씀.
    Fallback {
        /// chain 안 위치(1 이상).
        chain_index: usize,
        /// 등록 face handle.
        handle: FontHandle,
    },
    /// chain 안에 등록된 face가 없음(임의 font로 대체하지 않음).
    NoFace,
}

impl TextFaceResolution {
    /// primary가 아닌 결과(대체 또는 face 없음)인지.
    pub fn is_substituted(&self) -> bool {
        !matches!(self, TextFaceResolution::Primary { .. })
    }
}

/// Text 하나의 해석.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextFontResolution {
    /// Text node 영속 ID.
    pub text_id: StableId,
    /// 요청한 primary face.
    pub requested: FontFaceRef,
    /// 해석 결과.
    pub resolution: TextFaceResolution,
}

/// Text 하나의 줄 경계 요약(내용 없음). 같은 텍스트·폭에서 줄 경계가 같으면 같은 값입니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LineBreakSignature {
    line_count: u64,
    digest: ContentHash,
}

impl LineBreakSignature {
    /// 줄 범위(paragraph byte 범위)와 강제 줄바꿈 여부 목록에서 만듭니다.
    pub fn from_ranges(
        lines: impl IntoIterator<Item = (Range<usize>, bool)>,
    ) -> LineBreakSignature {
        let mut bytes = Vec::new();
        let mut line_count: u64 = 0;
        for (range, hard_break) in lines {
            line_count = line_count.saturating_add(1);
            bytes.extend_from_slice(&(range.start as u64).to_le_bytes());
            bytes.extend_from_slice(&(range.end as u64).to_le_bytes());
            bytes.push(u8::from(hard_break));
        }
        LineBreakSignature {
            line_count,
            digest: ContentHash::compute(&bytes),
        }
    }

    /// 텍스트 엔진(X.10.1) 줄바꿈 결과에서 만듭니다. 줄 폭은 넣지 않습니다(face마다 달라도 줄 경계가 같으면
    /// 줄바꿈은 같음).
    pub fn from_line_breaks(lines: &[LineBreak]) -> LineBreakSignature {
        LineBreakSignature::from_ranges(
            lines
                .iter()
                .map(|line| (line.range.clone(), line.hard_break)),
        )
    }

    /// 줄 수.
    pub fn line_count(&self) -> u64 {
        self.line_count
    }
}

/// 줄바꿈 변경 판정.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineBreakChange {
    /// 기준과 대체 결과의 줄 경계가 다름.
    Changed {
        /// 기준(의도 face) 줄 수.
        before_lines: u64,
        /// 대체 결과 줄 수.
        after_lines: u64,
    },
    /// 비교할 기준·대체 결과가 없어 대체 사실만으로 변경 가능성을 알림.
    MayChange,
}

/// 줄바꿈 변경 진단.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineBreakChangeDiagnostic {
    /// 영향받는 Text node ID.
    pub text_id: StableId,
    /// 요청한 primary face.
    pub requested: FontFaceRef,
    /// 실제 해석 결과(대체 또는 face 없음).
    pub resolution: TextFaceResolution,
    /// 판정.
    pub change: LineBreakChange,
}

impl LineBreakChangeDiagnostic {
    /// 안정 진단 코드.
    pub const CODE: &'static str = "font-fallback-line-break";
}

impl fmt::Display for LineBreakChangeDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: Text {} 요청 face {} (출처 {}) ",
            LineBreakChangeDiagnostic::CODE,
            self.text_id,
            FontFaceKey::from(&self.requested),
            self.requested.source()
        )?;
        match self.resolution {
            TextFaceResolution::Fallback { chain_index, .. } => {
                write!(f, "누락, fallback chain {chain_index}번 face로 대체")?;
            }
            TextFaceResolution::NoFace => f.write_str("누락, chain 안에 사용 가능한 face 없음")?,
            TextFaceResolution::Primary { .. } => f.write_str("사용")?,
        }
        match self.change {
            LineBreakChange::Changed {
                before_lines,
                after_lines,
            } => write!(f, ", 줄바꿈 변경({before_lines}줄 → {after_lines}줄)"),
            LineBreakChange::MayChange => f.write_str(", 줄바꿈이 바뀔 수 있음"),
        }
    }
}

/// 줄바꿈 비교 입력. Text 내용은 이 trait 밖(텍스트 엔진)에 있고 결과 요약만 넘깁니다.
pub trait LineBreakEvidence {
    /// `text_id`를 의도 face로 마지막에 계산한 줄바꿈. 없으면 `None`.
    fn baseline(&self, text_id: StableId) -> Option<LineBreakSignature>;

    /// `text_id`를 `resolution`(대체 또는 face 없음)으로 다시 계산한 줄바꿈. 계산할 수 없으면 `None`.
    fn relaid(
        &self,
        text_id: StableId,
        resolution: TextFaceResolution,
    ) -> Option<LineBreakSignature>;
}

/// 비교 입력이 없음(대체가 일어나면 항상 [`LineBreakChange::MayChange`]).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoLineBreakEvidence;

impl LineBreakEvidence for NoLineBreakEvidence {
    fn baseline(&self, _text_id: StableId) -> Option<LineBreakSignature> {
        None
    }

    fn relaid(
        &self,
        _text_id: StableId,
        _resolution: TextFaceResolution,
    ) -> Option<LineBreakSignature> {
        None
    }
}

/// 같은 Text id가 서로 다른 chain으로 두 번 이상 들어옴(모듈 문서 "Text id 중복").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictingTextUsage {
    /// 충돌한 Text id(오름차순, 중복 없음, 1개 이상).
    pub text_ids: Vec<StableId>,
}

impl fmt::Display for ConflictingTextUsage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("같은 Text에 서로 다른 fallback chain이 들어왔습니다:")?;
        for text_id in &self.text_ids {
            write!(f, " {text_id}")?;
        }
        Ok(())
    }
}

impl std::error::Error for ConflictingTextUsage {}

/// [`resolve_text_fonts`] 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingFontReport {
    /// Text별 해석(Text id 오름차순, Text마다 하나).
    pub resolutions: Vec<TextFontResolution>,
    /// 누락 face 진단(X.8.4, face key 순).
    pub missing: Vec<MissingFontDiagnostic>,
    /// 줄바꿈 변경 진단(Text id 오름차순).
    pub line_breaks: Vec<LineBreakChangeDiagnostic>,
}

impl MissingFontReport {
    /// `text_id`의 해석.
    pub fn resolution(&self, text_id: StableId) -> Option<&TextFontResolution> {
        self.resolutions
            .binary_search_by_key(&text_id, |r| r.text_id)
            .ok()
            .map(|index| &self.resolutions[index])
    }
}

/// Text별 명시 fallback chain을 registry에 대해 해석하고 누락·줄바꿈 변경 진단을 만듭니다.
///
/// 같은 Text id가 서로 다른 chain으로 오면 [`ConflictingTextUsage`]입니다(같은 chain 중복은 하나로 합침).
pub fn resolve_text_fonts<R: FontRegistry + ?Sized, E: LineBreakEvidence + ?Sized>(
    usages: &[TextFontUsage<'_>],
    registry: &R,
    evidence: &E,
) -> Result<MissingFontReport, ConflictingTextUsage> {
    let usages = unique_usages(usages)?;
    let mut by_text: BTreeMap<StableId, TextFontResolution> = BTreeMap::new();
    for usage in &usages {
        let resolved = usage.chain.resolve(registry);
        let resolution = match resolved.select(|_| true) {
            FallbackSelection::Face {
                chain_index: 0,
                handle,
            } => TextFaceResolution::Primary { handle },
            FallbackSelection::Face {
                chain_index,
                handle,
            } => TextFaceResolution::Fallback {
                chain_index,
                handle,
            },
            FallbackSelection::NoFace => TextFaceResolution::NoFace,
        };
        by_text.insert(
            usage.text_id,
            TextFontResolution {
                text_id: usage.text_id,
                requested: usage.chain.primary().clone(),
                resolution,
            },
        );
    }
    let line_breaks = by_text
        .values()
        .filter(|r| r.resolution.is_substituted())
        .filter_map(|r| {
            let change = match (
                evidence.baseline(r.text_id),
                evidence.relaid(r.text_id, r.resolution),
            ) {
                (Some(before), Some(after)) if before == after => return None,
                (Some(before), Some(after)) => LineBreakChange::Changed {
                    before_lines: before.line_count(),
                    after_lines: after.line_count(),
                },
                _ => LineBreakChange::MayChange,
            };
            Some(LineBreakChangeDiagnostic {
                text_id: r.text_id,
                requested: r.requested.clone(),
                resolution: r.resolution,
                change,
            })
        })
        .collect();
    Ok(MissingFontReport {
        resolutions: by_text.into_values().collect(),
        missing: collect_missing_fonts(&usages, registry),
        line_breaks,
    })
}

/// Text id마다 usage 하나(id 오름차순). 같은 chain 중복은 합치고, 다른 chain이면 충돌 id를 모두 보고합니다.
fn unique_usages<'a>(
    usages: &[TextFontUsage<'a>],
) -> Result<Vec<TextFontUsage<'a>>, ConflictingTextUsage> {
    let mut by_text: BTreeMap<StableId, TextFontUsage<'a>> = BTreeMap::new();
    let mut conflicts: BTreeSet<StableId> = BTreeSet::new();
    for usage in usages {
        match by_text.entry(usage.text_id) {
            Entry::Vacant(entry) => {
                entry.insert(*usage);
            }
            Entry::Occupied(entry) => {
                if entry.get().chain != usage.chain {
                    conflicts.insert(usage.text_id);
                }
            }
        }
    }
    if !conflicts.is_empty() {
        return Err(ConflictingTextUsage {
            text_ids: conflicts.into_iter().collect(),
        });
    }
    Ok(by_text.into_values().collect())
}
