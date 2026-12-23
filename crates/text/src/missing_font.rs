//! missing font 진단 (X.8.4).
//!
//! [`collect_missing_fonts`]는 Text node별 fallback chain([`TextFontUsage`])을 registry에 대해
//! 해석하고, 등록되지 않은 face마다 [`MissingFontDiagnostic`] 하나를 만듭니다. 진단은 요청 face
//! (file hash, face index, variation axes), 출처, 영향받는 Text node `StableId`만 담습니다.
//!
//! **텍스트 내용 미포함**: 입력과 진단 어디에도 Text 내용 필드가 없습니다. 진단 문자열은 hash,
//! index, axis tag·값, 출처 이름, StableId로만 구성되므로 비민감 진단(II.3.2)으로 다룰 수 있습니다.
//! 사용자 텍스트·경로가 필요한 detail은 상위 계층이 민감 타입으로 따로 붙입니다.
//!
//! 결과는 결정론적입니다: 진단은 (face key, 출처, axes) 오름차순, 영향 Text ID는 오름차순·중복
//! 없음입니다. 입력 순서와 무관하게 같은 결과를 냅니다.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use stellar_core_types::ids::StableId;

use crate::fallback::FontFallbackChain;
use crate::font::{FontFaceRef, FontSource};
use crate::registry::{FontFaceKey, FontRegistry};

/// Text node 하나가 사용하는 fallback chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextFontUsage<'a> {
    /// Text node 영속 ID.
    pub text_id: StableId,
    /// 그 Text가 쓰는 fallback chain.
    pub chain: &'a FontFallbackChain,
}

/// 등록되지 않은 face 하나에 대한 진단 (X.8.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingFontDiagnostic {
    requested: FontFaceRef,
    affected_text_ids: Vec<StableId>,
}

impl MissingFontDiagnostic {
    /// 안정 진단 코드.
    pub const CODE: &'static str = "missing-font";

    /// 요청된 face(file hash, face index, variation axes, 출처).
    pub fn requested(&self) -> &FontFaceRef {
        &self.requested
    }

    /// 요청 face의 출처.
    pub fn source(&self) -> FontSource {
        self.requested.source()
    }

    /// 영향받는 Text node ID(오름차순, 중복 없음).
    pub fn affected_text_ids(&self) -> &[StableId] {
        &self.affected_text_ids
    }
}

impl fmt::Display for MissingFontDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: face {} (출처 {}",
            MissingFontDiagnostic::CODE,
            FontFaceKey::from(&self.requested),
            self.requested.source()
        )?;
        if !self.requested.variations().is_empty() {
            f.write_str(", axes")?;
            for variation in self.requested.variations() {
                write!(f, " {}={}", variation.tag, variation.value.get())?;
            }
        }
        write!(f, ") 누락, 영향 Text {}개:", self.affected_text_ids.len())?;
        for id in &self.affected_text_ids {
            write!(f, " {id}")?;
        }
        Ok(())
    }
}

/// 각 Text의 fallback chain에서 registry에 없는 face를 찾아 face별 진단으로 모읍니다.
///
/// primary뿐 아니라 fallback 항목의 누락도 보고합니다(누락된 fallback은 줄바꿈·glyph 결과를
/// 바꿀 수 있기 때문입니다). 누락이 없으면 빈 목록입니다.
pub fn collect_missing_fonts<R: FontRegistry + ?Sized>(
    usages: &[TextFontUsage<'_>],
    registry: &R,
) -> Vec<MissingFontDiagnostic> {
    type GroupKey<'a> = (FontFaceKey, FontSource, &'a FontFaceRef);
    let mut groups: BTreeMap<GroupKey<'_>, BTreeSet<StableId>> = BTreeMap::new();
    for usage in usages {
        for (_, face) in usage.chain.resolve(registry).missing() {
            groups
                .entry((FontFaceKey::from(face), face.source(), face))
                .or_default()
                .insert(usage.text_id);
        }
    }
    groups
        .into_iter()
        .map(|((_, _, face), ids)| MissingFontDiagnostic {
            requested: face.clone(),
            affected_text_ids: ids.into_iter().collect(),
        })
        .collect()
}
