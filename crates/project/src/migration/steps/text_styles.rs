//! 옛 Text 문서의 기본 style 표 (IX.11.11, ADR-0075 개정 결정 11).
//!
//! Text payload는 내용과 문단·run의 style index만 저장하고, style 정의는 문서 Text style 표
//! (`DocumentTextStyles`, 문서 manifest)에 있습니다. 표 저장 형식이 생기기 전 schema 1 문서는 표가 비어 있어 모든
//! Text가 미해결 style을 가리킵니다. 이 step은 그런 문서에 **기본 style 표**를 만듭니다.
//!
//! - 문서 기본 typography 하나(CSS initial value의 Typography record)를 둡니다. resource id는 문서 id에서 결정론적으로
//!   만듭니다([`default_typography_id`]): 같은 입력은 같은 결과입니다.
//! - Text node가 쓰는 문단 style index마다 기본 `ParagraphStyle`(typography 없음 → 문서 기본 상속, `line-height: normal`),
//!   run style index마다 기본 `TextStyle`(typography·색·letter-spacing 없음 → 상속)을 둡니다.
//! - 표가 이미 있는 문서는 바꾸지 않습니다. 표에 없는 index는 다른 style로 대체하지 않는다는 규칙(`resolve`)을 그대로
//!   두고 보고합니다.
//! - Text payload bytes는 바꾸지 않습니다(index는 그대로).
//!
//! 1→2 묶음 step으로 [`super::super::PRODUCT_STEPS`]에 등록합니다(IX.11.9·IX.11.10과 같은 시점).

use std::collections::BTreeSet;

use stellar_core_types::ids::StableId;
use stellar_document::records::{DocumentRecords, NodePayload};
use stellar_document::text::{ParagraphStyle, TextStyle};
use stellar_document::text_styles::DocumentTextStyles;

/// 변환 보고서.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TextStylesReport {
    /// 기본 표를 만들었으면 그 문서 기본 typography id.
    pub created: Option<StableId>,
    /// 기본 문단 style을 둔 index.
    pub paragraphs: Vec<u32>,
    /// 기본 문자 style을 둔 index.
    pub runs: Vec<u32>,
    /// 표가 이미 있는데 표에 없는 index를 가리키는 Text(node, 문단 index 또는 run index 표기).
    pub unresolved: Vec<(StableId, String)>,
}

/// 문서 id에서 만든 기본 typography resource id(UUIDv7 형식, 결정론적).
pub fn default_typography_id(document: StableId) -> StableId {
    let bytes = document.to_bytes();
    let tail = u64::from_be_bytes(bytes[8..16].try_into().expect("8 bytes"));
    // 문서 id와 같은 timestamp, 고정 rand_a, 문서 id 꼬리와 상수의 xor. 같은 문서 안 다른 id와 겹치지 않게 상수를 섞습니다.
    StableId::new_v7(
        document.timestamp_ms(),
        0x0575,
        tail ^ 0x5459_504f_4752_4150,
    )
}

/// 표가 비어 있는 문서에 기본 style 표를 만듭니다.
pub fn default_text_styles(mut records: DocumentRecords) -> (DocumentRecords, TextStylesReport) {
    let mut report = TextStylesReport::default();
    let mut paragraphs = BTreeSet::new();
    let mut runs = BTreeSet::new();
    let mut users: Vec<(StableId, BTreeSet<u32>, BTreeSet<u32>)> = Vec::new();
    for node in &records.nodes {
        if let NodePayload::Text(text) = &node.payload {
            let p: BTreeSet<u32> = text.paragraphs().iter().map(|p| p.style).collect();
            let r: BTreeSet<u32> = text.style_runs().iter().map(|r| r.style).collect();
            paragraphs.extend(&p);
            runs.extend(&r);
            users.push((node.id, p, r));
        }
    }
    let styles = &mut records.definition.text_styles;
    if !styles.is_empty() {
        for (node, p, r) in users {
            for index in p.iter().filter(|i| !styles.paragraphs.contains_key(i)) {
                report.unresolved.push((node, format!("paragraph {index}")));
            }
            for index in r.iter().filter(|i| !styles.runs.contains_key(i)) {
                report.unresolved.push((node, format!("run {index}")));
            }
        }
        return (records, report);
    }
    if paragraphs.is_empty() && runs.is_empty() {
        // Text가 없는 문서는 표가 필요 없습니다.
        return (records, report);
    }
    let resource = default_typography_id(records.definition.id);
    let mut table = DocumentTextStyles::initial(resource);
    table.paragraphs.clear();
    table.runs.clear();
    for index in &paragraphs {
        table.paragraphs.insert(*index, ParagraphStyle::default());
    }
    for index in &runs {
        table
            .runs
            .insert(*index, TextStyle::new(None, None, vec![], vec![]));
    }
    *styles = table;
    report.created = Some(resource);
    report.paragraphs = paragraphs.into_iter().collect();
    report.runs = runs.into_iter().collect();
    (records, report)
}
