//! Fragment payload (VI.4).
//!
//! Fragment는 자식을 묶는 **zero-size marker**입니다. 렌더·layout 필드가 없고
//! 좌표계도 만들지 않습니다(VI.3.2). 공통 node column(VI.2.2: id, kind, parent,
//! order, visible, locked, 표시 이름) 외에 어떤 필드도 저장하지 않습니다.

use std::fmt;

use stellar_core_types::ids::{RuntimeEntityId, StableId};
use stellar_core_types::value::{Rect, Size2, Transform2D, Vec2};

use crate::frame::{Clipping, FramePayload};

use crate::node_columns::NodeColumns;
use crate::node_kind::NodeKind;
use crate::tree_ops::children_in_order;

/// Fragment payload 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FragmentError {
    /// payload bytes가 비어 있지 않습니다(Fragment는 필드가 없음).
    UnexpectedPayload {
        /// 발견된 byte 수.
        len: usize,
    },
    /// Fragment에는 설정할 수 없는 시각·layout 속성입니다(VI.4.2).
    ForbiddenProperty {
        /// 시도한 속성 종류.
        class: VisualPropertyClass,
    },
}

/// 렌더·layout에 영향을 주는 속성 분류 (VI.4.2).
///
/// Fragment는 이 중 어떤 것도 가질 수 없습니다 — 필요하면 Frame으로 변환합니다
/// (VI.4.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VisualPropertyClass {
    /// local transform.
    Transform,
    /// 불투명도.
    Opacity,
    /// blend mode.
    Blend,
    /// mask.
    Mask,
    /// filter(blur·shadow 등).
    Filter,
    /// fill(배경·채우기).
    Fill,
    /// border·stroke.
    Border,
    /// padding(layout inset).
    Padding,
}

impl VisualPropertyClass {
    /// 정의된 모든 분류.
    pub const ALL: [VisualPropertyClass; 8] = [
        VisualPropertyClass::Transform,
        VisualPropertyClass::Opacity,
        VisualPropertyClass::Blend,
        VisualPropertyClass::Mask,
        VisualPropertyClass::Filter,
        VisualPropertyClass::Fill,
        VisualPropertyClass::Border,
        VisualPropertyClass::Padding,
    ];

    /// 진단용 이름.
    pub fn name(self) -> &'static str {
        match self {
            VisualPropertyClass::Transform => "transform",
            VisualPropertyClass::Opacity => "opacity",
            VisualPropertyClass::Blend => "blend",
            VisualPropertyClass::Mask => "mask",
            VisualPropertyClass::Filter => "filter",
            VisualPropertyClass::Fill => "fill",
            VisualPropertyClass::Border => "border",
            VisualPropertyClass::Padding => "padding",
        }
    }
}

/// node 종류에 시각 속성을 설정할 수 있는지 검증합니다(VI.4.2).
///
/// Fragment는 모든 [`VisualPropertyClass`]를 거부합니다. 다른 종류의 세부 허용
/// 규칙은 각 종류의 property registry(VI.3.5 등)가 담당하며 여기서는 통과시킵니다.
pub fn validate_visual_property(
    kind: NodeKind,
    class: VisualPropertyClass,
) -> Result<(), FragmentError> {
    if kind == NodeKind::Fragment {
        return Err(FragmentError::ForbiddenProperty { class });
    }
    Ok(())
}

impl fmt::Display for FragmentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FragmentError::UnexpectedPayload { len } => {
                write!(f, "Fragment payload는 비어 있어야 합니다({len} bytes 발견)")
            }
            FragmentError::ForbiddenProperty { class } => write!(
                f,
                "Fragment에는 {}를 설정할 수 없습니다. Frame으로 변환한 뒤 설정하세요",
                class.name()
            ),
        }
    }
}

impl std::error::Error for FragmentError {}

/// Fragment node payload: 필드 없는 marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FragmentPayload;

impl FragmentPayload {
    /// canonical bytes: 항상 빈 bytes(공통 metadata 외 추가 필드 없음).
    pub fn encode(&self) -> Vec<u8> {
        Vec::new()
    }

    /// bytes에서 복원합니다. 비어 있지 않으면 거부합니다.
    pub fn decode(bytes: &[u8]) -> Result<FragmentPayload, FragmentError> {
        if bytes.is_empty() {
            Ok(FragmentPayload)
        } else {
            Err(FragmentError::UnexpectedPayload { len: bytes.len() })
        }
    }
}

// --- visual bounds (VI.4.3) ---

fn union_rect(a: Rect, b: Rect) -> Rect {
    let min_x = a.origin().x().min(b.origin().x());
    let min_y = a.origin().y().min(b.origin().y());
    let max_x = (a.origin().x() + a.size().width()).max(b.origin().x() + b.size().width());
    let max_y = (a.origin().y() + a.size().height()).max(b.origin().y() + b.size().height());
    // 입력이 finite이면 합집합 경계도 finite(오버플로 시 원래 a를 유지).
    match (
        Vec2::new(min_x, min_y),
        Size2::new(max_x - min_x, max_y - min_y),
    ) {
        (Ok(origin), Ok(size)) => Rect::new(origin, size),
        _ => a,
    }
}

/// Fragment의 visual bounds: **가시 자식 bounds의 합집합**(read-only helper).
///
/// - Fragment는 좌표계를 만들지 않으므로 자식 bounds는 containing Frame
///   좌표계에서 받습니다(`leaf_bounds`가 제공).
/// - 숨김(`visible == false`) 자식은 제외합니다.
/// - 중첩 Fragment는 재귀적으로 그 가시 자식들의 합집합을 사용합니다.
/// - 가시 자식이 없으면(빈 Fragment) `None`입니다.
pub fn fragment_visual_bounds(
    columns: &NodeColumns,
    fragment: RuntimeEntityId,
    leaf_bounds: &dyn Fn(RuntimeEntityId) -> Option<Rect>,
) -> Option<Rect> {
    let mut union: Option<Rect> = None;
    for child in children_in_order(columns, fragment) {
        let Some(fields) = columns.get(child) else {
            continue;
        };
        if !fields.visible {
            continue;
        }
        let bounds = if fields.kind == NodeKind::Fragment {
            fragment_visual_bounds(columns, child, leaf_bounds)
        } else {
            leaf_bounds(child)
        };
        if let Some(rect) = bounds {
            union = Some(match union {
                None => rect,
                Some(current) => union_rect(current, rect),
            });
        }
    }
    union
}

// --- Fragment → Frame 변환 계획 (VI.4.4) ---

/// 변환 계획 오류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConvertError {
    /// 핸들이 유효하지 않습니다.
    StaleHandle,
    /// 대상이 Fragment가 아닙니다.
    NotAFragment {
        /// 실제 종류.
        kind: NodeKind,
    },
}

impl fmt::Display for ConvertError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConvertError::StaleHandle => f.write_str("유효하지 않은 핸들"),
            ConvertError::NotAFragment { kind } => {
                write!(f, "Fragment가 아닌 {}는 변환할 수 없습니다", kind.name())
            }
        }
    }
}

impl std::error::Error for ConvertError {}

/// Fragment → Frame 순수 변환 계획. 문서를 바꾸지 않으며 command(VII.2.7)가
/// 적용합니다.
#[derive(Debug, Clone, PartialEq)]
pub struct FragmentToFramePlan {
    /// 유지되는 StableId — 외부 참조(ReferenceIndex 등)가 그대로 유효합니다.
    pub stable_id: StableId,
    /// 새 Frame payload: 가시 자식 bounds를 감싸는 크기와 위치, clip 없음
    /// (Fragment는 clip하지 않았으므로 시각 결과가 같도록).
    pub frame_payload: FramePayload,
    /// 새 Frame이 좌표계를 만들므로 자식 local 위치에 더해야 하는 offset
    /// (= −bounds origin).
    pub child_offset: Vec2,
    /// 자식 StableId(OrderKey 순서 유지).
    pub children: Vec<StableId>,
}

/// Fragment를 Frame으로 바꾸는 계획을 만듭니다.
pub fn plan_fragment_to_frame(
    columns: &NodeColumns,
    fragment: RuntimeEntityId,
    leaf_bounds: &dyn Fn(RuntimeEntityId) -> Option<Rect>,
) -> Result<FragmentToFramePlan, ConvertError> {
    let fields = columns.get(fragment).ok_or(ConvertError::StaleHandle)?;
    if fields.kind != NodeKind::Fragment {
        return Err(ConvertError::NotAFragment { kind: fields.kind });
    }
    let bounds = fragment_visual_bounds(columns, fragment, leaf_bounds);
    let mut frame_payload = FramePayload {
        clipping: Clipping::Disabled,
        ..FramePayload::default()
    };
    let mut child_offset = Vec2::ZERO;
    if let Some(rect) = bounds {
        frame_payload.size = rect.size();
        frame_payload.transform =
            Transform2D::new(1.0, 0.0, 0.0, 1.0, rect.origin().x(), rect.origin().y())
                .expect("finite bounds origin");
        child_offset =
            Vec2::new(-rect.origin().x(), -rect.origin().y()).expect("finite bounds origin");
    }
    let children = children_in_order(columns, fragment)
        .into_iter()
        .filter_map(|child| columns.get(child).map(|f| f.stable_id))
        .collect();
    Ok(FragmentToFramePlan {
        stable_id: fields.stable_id,
        frame_payload,
        child_offset,
        children,
    })
}
