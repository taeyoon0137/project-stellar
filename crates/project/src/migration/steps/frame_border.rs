//! Frame 테두리 4변 longhand와 padding box 보정 (IX.11.10, ADR-0075 개정 결정 10, ADR-0024 결정 14).
//!
//! 제품 schema 1의 Frame 테두리는 묶음 값 `Border{color, thickness}`(key 0x0105) 하나이고, 레이아웃 공간을 차지하지
//! 않았습니다(scene이 border box 안쪽에 그림, 자식 좌표는 border box 원점 기준). schema 2부터 테두리는 CSS longhand
//! 열두 개(`stellar_document::css::border`)이고, CSS처럼 border box 안쪽이 padding box입니다. 그래서 테두리가 있는
//! 부모의 자식 화면 위치와 부모의 내용 기반 크기가 바뀌지 않도록 이 step이 layout record를 보정합니다.
//!
//! - **값**: 옛 묶음 값은 값 변환 없이 longhand로 읽힙니다(`BorderSides::from_payload`: 있으면 네 변 같은 두께·`solid`·
//!   색, 없으면 `medium none currentcolor`). 테두리 값 bytes는 바꾸지 않습니다(바뀌는 payload 필드는 아래 content-box
//!   크기 보정뿐입니다).
//! - **해석 기준**: `display`·`position`·`box-sizing`·`padding-*`·inset은 명시 값이 없으면 문서의 활성 기본값 세트
//!   (ADR-0082) 값입니다(`style_defaults::resolve`). `css` 세트의 Frame은 `display: block`, `react-native` 세트는
//!   `display: flex`이고 둘 다 flow 컨테이너입니다(block도 in-flow 자식을 content box에 놓음, ADR-0076).
//! - **Free 자식**(`position: absolute`): containing block이 부모 padding box가 되므로 길이 inset에서 그 변의 computed
//!   border 두께를 뺍니다(`left`·`top`·`right`·`bottom`). IX.11.6 이전 schema에는 layout record가 없어 모든 Frame
//!   자식이 Free 자식이고, IX.11.9 step([`super::frame_position`])이 위치를 `left`·`top`으로 옮긴 뒤 이 step을
//!   적용합니다. 백분율 inset·크기는 기준(padding box)이 줄어 길이 보정으로 보존할 수 없으므로 보고서에 남깁니다.
//! - **테두리가 있는 Frame 자신**: 각 변 `padding-*`(길이)이 그 변 두께를 흡수합니다(padding − 두께, 0 아래로 가지
//!   않음). 그래서 in-flow 자식 위치(content box 원점)와 내용 기반 크기가 보존됩니다. padding이 두께보다 작은 변은
//!   in-flow 자식이 있으면 보존하지 못한 차이를 노드·변별로 보고합니다. 백분율 padding은 보고합니다.
//!   `box-sizing: content-box`(`css` 세트 기본)이면 border box = `width` + padding + border이므로, padding이 흡수하지
//!   못한 두께만큼 payload 크기(`width`·`height`, ADR-0086 결정 2)를 줄여 schema 1 border box 크기를 지킵니다.
//!   `border-box`이면 크기는 그대로입니다.
//! - **위치가 payload에 있는 자식**: layout record가 없는 Frame이 아닌 in-flow 자식(IX.11.9가 옮기지 않는 node의
//!   bounds 원점 등)은 위치가 레이아웃 입력이 아니므로(ADR-0086 결정 3) 보정하지 않고 보고합니다.
//! - **0x0105 참조**: schema 2에서 0x0105는 묶음 key입니다. 저장 참조(ValueBinding target, Variant property patch)는
//!   IX.11.9·IX.11.22와 같은 규칙으로 값 변환 없이 보존하고 보고합니다([`border_bundle_references`]).
//!
//! 이 step은 schema 1 → 2에서 한 번만 실행되는 변환입니다(같은 입력에 두 번 적용하면 두께를 두 번 뺍니다).
//! [`super::super::PRODUCT_STEPS`]에는 IX.11.9와 같은 시점(scene·layout이 border longhand와 layout 결과로 그리게 된 뒤)에
//! 1→2 묶음 step으로 등록합니다.

use std::collections::BTreeMap;

use stellar_core_types::ids::StableId;
use stellar_core_types::property::{PropertyKey, PropertyPath};
use stellar_core_types::value::Size2;
use stellar_document::css::border::{self as border_css, BorderSide, BorderSides};
use stellar_document::css::style_defaults::{self, FlatSet, ResolvedLayout};
use stellar_document::layout_record::{LayoutLonghand, LayoutRecord, LayoutValue};
use stellar_document::records::{DocumentRecords, NodePayload};

/// padding이 border 두께보다 작아 보존하지 못한 변.
#[derive(Debug, Clone, PartialEq)]
pub struct PaddingShortfall {
    /// flow 부모 Frame.
    pub node: StableId,
    /// 변.
    pub side: BorderSide,
    /// 그 변 border 두께(px).
    pub border: f32,
    /// 원래 padding(px, 미설정은 0).
    pub padding: f32,
    /// 보존하지 못한 차이(px) = border − padding.
    pub lost: f32,
}

/// 길이 보정으로 보존할 수 없는 값.
#[derive(Debug, Clone, PartialEq)]
pub struct Unpreserved {
    /// 값을 가진 node.
    pub node: StableId,
    /// longhand.
    pub longhand: LayoutLonghand,
    /// 이유.
    pub reason: &'static str,
}

/// 저장 참조가 schema 2의 묶음 key 0x0105를 가리킵니다(값 변환 없이 보존).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BorderBundleReference {
    /// 참조 경로(그대로).
    pub path: PropertyPath,
    /// 대신 써야 할 longhand key.
    pub longhands: [PropertyKey; 12],
}

/// 변환 보고서.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FrameBorderReport {
    /// computed 두께가 0보다 큰 테두리를 가진 Frame.
    pub bordered: Vec<StableId>,
    /// inset을 보정한 Free 자식.
    pub insets_adjusted: Vec<StableId>,
    /// padding을 보정한 flow 부모.
    pub padding_adjusted: Vec<StableId>,
    /// 보존하지 못한 padding 차이(노드·변별).
    pub padding_shortfall: Vec<PaddingShortfall>,
    /// 백분율 inset·크기·padding처럼 보정하지 못한 값.
    pub unpreserved: Vec<Unpreserved>,
    /// 위치가 payload에 있어 보정하지 않은 자식.
    pub payload_positioned: Vec<StableId>,
    /// content-box라 padding이 흡수하지 못한 두께만큼 payload 크기(`width`·`height`)를 줄인 Frame.
    pub size_adjusted: Vec<StableId>,
}

/// 변환 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameBorderError {
    /// 대상 node.
    pub node: StableId,
    /// 원인.
    pub reason: String,
}

const INSETS: [(LayoutLonghand, BorderSide); 4] = [
    (LayoutLonghand::Top, BorderSide::Top),
    (LayoutLonghand::Right, BorderSide::Right),
    (LayoutLonghand::Bottom, BorderSide::Bottom),
    (LayoutLonghand::Left, BorderSide::Left),
];

const PADDINGS: [(LayoutLonghand, BorderSide); 4] = [
    (LayoutLonghand::PaddingTop, BorderSide::Top),
    (LayoutLonghand::PaddingRight, BorderSide::Right),
    (LayoutLonghand::PaddingBottom, BorderSide::Bottom),
    (LayoutLonghand::PaddingLeft, BorderSide::Left),
];

fn side_index(side: BorderSide) -> usize {
    BorderSide::ALL.iter().position(|s| *s == side).expect("변")
}

fn resolved(
    set: &FlatSet,
    payload: &NodePayload,
    layout: &BTreeMap<StableId, LayoutRecord>,
    id: StableId,
) -> Option<ResolvedLayout> {
    style_defaults::resolve(set, payload, layout.get(&id))
}

fn keyword(resolved: &ResolvedLayout, longhand: LayoutLonghand) -> Option<&'static str> {
    match resolved.get(longhand).value {
        LayoutValue::Keyword(k) => Some(k),
        _ => None,
    }
}

/// 레코드의 테두리를 CSS longhand 의미로 옮기고 padding box 보정을 적용합니다. IX.11.9 step 뒤에 적용합니다.
///
/// `set`은 문서의 활성 기본값 세트(ADR-0082, ADR-0086 결정 7)입니다. `display`·`position`·`box-sizing`·`padding-*`·
/// inset은 명시 값이 없으면 이 세트 값으로 풉니다(`style_defaults::resolve`). 그래서 `css` 세트의 `display: block`
/// 부모와 `react-native` 세트의 `display: flex` 부모도 flow 부모입니다.
pub fn split_frame_border(
    mut records: DocumentRecords,
    set: &FlatSet,
) -> Result<(DocumentRecords, FrameBorderReport), FrameBorderError> {
    let mut report = FrameBorderReport::default();
    // 테두리가 있는 Frame → 변별 computed 두께.
    let mut widths: BTreeMap<StableId, [f32; 4]> = BTreeMap::new();
    for node in &records.nodes {
        if let NodePayload::Frame(frame) = &node.payload {
            let computed = BorderSides::from_payload(frame.border).computed_widths();
            if computed.iter().any(|w| *w > 0.0) {
                widths.insert(node.id, computed);
                report.bordered.push(node.id);
            }
        }
    }
    let mut layout: BTreeMap<StableId, LayoutRecord> = records
        .layout_records
        .drain(..)
        .map(|r| (r.node, r))
        .collect();
    let error = |node: StableId, reason: String| FrameBorderError { node, reason };

    // 자식 분류(보정 전 값 기준): Free 자식(`position: absolute`)과 in-flow 자식.
    let mut free_children: Vec<usize> = Vec::new();
    let mut has_in_flow: BTreeMap<StableId, bool> = BTreeMap::new();
    for (index, node) in records.nodes.iter().enumerate() {
        let Some(parent) = node.parent else {
            continue;
        };
        if !widths.contains_key(&parent) {
            continue;
        }
        // Fragment는 상자가 없습니다.
        let Some(child) = resolved(set, &node.payload, &layout, node.id) else {
            continue;
        };
        if keyword(&child, LayoutLonghand::Position) == Some("absolute") {
            free_children.push(index);
            continue;
        }
        has_in_flow.insert(parent, true);
        if !layout.contains_key(&node.id) && !matches!(node.payload, NodePayload::Frame(_)) {
            // layout record가 없는 Frame이 아닌 자식: schema 1 위치가 payload에 있습니다(ADR-0086 결정 3).
            report.payload_positioned.push(node.id);
        }
    }

    // 테두리가 있는 Frame 자신: padding이 두께를 흡수하고, content-box면 흡수하지 못한 두께만큼 크기를 줄입니다.
    let mut sizes: BTreeMap<StableId, (f32, f32)> = BTreeMap::new();
    for node in &records.nodes {
        let Some(w) = widths.get(&node.id) else {
            continue;
        };
        let own = resolved(set, &node.payload, &layout, node.id).expect("Frame은 상자가 있습니다");
        let content_box = keyword(&own, LayoutLonghand::BoxSizing) == Some("content-box");
        let in_flow = has_in_flow.get(&node.id).copied().unwrap_or(false);
        let mut residual = [0.0_f32; 4];
        let mut changed = false;
        for (longhand, side) in PADDINGS {
            let border = w[side_index(side)];
            if border <= 0.0 {
                continue;
            }
            let padding = match own.get(longhand).value {
                LayoutValue::Length(value) => value,
                _ => {
                    report.unpreserved.push(Unpreserved {
                        node: node.id,
                        longhand,
                        reason: "백분율 padding은 border 두께를 길이로 뺄 수 없습니다",
                    });
                    residual[side_index(side)] = border;
                    continue;
                }
            };
            let absorbed = padding.min(border).max(0.0);
            residual[side_index(side)] = border - absorbed;
            if absorbed > 0.0 {
                layout
                    .entry(node.id)
                    .or_insert_with(|| LayoutRecord::new(node.id))
                    .set(longhand, LayoutValue::Length(padding - absorbed + 0.0))
                    .map_err(|e| error(node.id, e.to_string()))?;
                changed = true;
            }
            if padding < border && in_flow {
                // content box 원점이 이 차이만큼 옮겨져 in-flow 자식 위치를 보존하지 못합니다.
                report.padding_shortfall.push(PaddingShortfall {
                    node: node.id,
                    side,
                    border,
                    padding,
                    lost: border - padding,
                });
            }
        }
        if changed {
            report.padding_adjusted.push(node.id);
        }
        if content_box {
            // content-box의 border box = width + padding + border. schema 1(border가 공간을 차지하지 않음)의
            // border box를 지키려면 padding이 흡수하지 못한 두께만큼 width·height(payload 크기)를 줄입니다.
            let NodePayload::Frame(frame) = &node.payload else {
                continue;
            };
            let horizontal =
                residual[side_index(BorderSide::Left)] + residual[side_index(BorderSide::Right)];
            let vertical =
                residual[side_index(BorderSide::Top)] + residual[side_index(BorderSide::Bottom)];
            if horizontal > 0.0 || vertical > 0.0 {
                let width = frame.size.width() - horizontal;
                let height = frame.size.height() - vertical;
                for (value, longhand) in [
                    (width, LayoutLonghand::Width),
                    (height, LayoutLonghand::Height),
                ] {
                    if value < 0.0 {
                        report.unpreserved.push(Unpreserved {
                            node: node.id,
                            longhand,
                            reason: "content-box 크기가 border 두께보다 작아 border box 크기를 보존할 수 없습니다",
                        });
                    }
                }
                sizes.insert(node.id, (width.max(0.0) + 0.0, height.max(0.0) + 0.0));
            }
        }
    }
    for node in &mut records.nodes {
        if let (Some((width, height)), NodePayload::Frame(frame)) =
            (sizes.get(&node.id), &mut node.payload)
        {
            frame.size = Size2::new(*width, *height).map_err(|e| error(node.id, e.to_string()))?;
            report.size_adjusted.push(node.id);
        }
    }

    // Free 자식의 inset 보정: containing block이 부모 padding box(border box 안쪽)가 됩니다.
    for index in free_children {
        let node = &records.nodes[index];
        let parent = node.parent.expect("자식");
        let w = widths[&parent];
        let child = resolved(set, &node.payload, &layout, node.id).expect("상자가 있는 자식");
        let mut changed = false;
        for (longhand, side) in INSETS {
            let border = w[side_index(side)];
            match child.get(longhand).value {
                LayoutValue::Length(value) if border > 0.0 => {
                    layout
                        .entry(node.id)
                        .or_insert_with(|| LayoutRecord::new(node.id))
                        .set(longhand, LayoutValue::Length(value - border + 0.0))
                        .map_err(|e| error(node.id, e.to_string()))?;
                    changed = true;
                }
                LayoutValue::Percentage(_) => report.unpreserved.push(Unpreserved {
                    node: node.id,
                    longhand,
                    reason: "백분율 inset의 기준(padding box)이 border 두께만큼 줄어듭니다",
                }),
                _ => {}
            }
        }
        for longhand in [
            LayoutLonghand::Width,
            LayoutLonghand::Height,
            LayoutLonghand::MinWidth,
            LayoutLonghand::MinHeight,
            LayoutLonghand::MaxWidth,
            LayoutLonghand::MaxHeight,
        ] {
            if matches!(child.get(longhand).value, LayoutValue::Percentage(_)) {
                report.unpreserved.push(Unpreserved {
                    node: node.id,
                    longhand,
                    reason: "백분율 크기의 기준(padding box)이 border 두께만큼 줄어듭니다",
                });
            }
        }
        if changed {
            report.insets_adjusted.push(node.id);
        }
    }

    records.layout_records = layout.into_values().filter(|r| !r.is_empty()).collect();
    records.sort_canonical();
    Ok((records, report))
}

/// 저장 참조 경로 중 schema 2의 묶음 key 0x0105를 가리키는 것. 경로는 바꾸지 않습니다(값 변환 없이 보존).
pub fn border_bundle_references<'a>(
    paths: impl IntoIterator<Item = &'a PropertyPath>,
) -> Vec<BorderBundleReference> {
    paths
        .into_iter()
        .filter(|path| path.keys().contains(&stellar_document::frame::keys::BORDER))
        .map(|path| BorderBundleReference {
            path: path.clone(),
            longhands: border_css::keys::LONGHANDS,
        })
        .collect()
}
