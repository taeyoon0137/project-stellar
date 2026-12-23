//! Frame 위치와 transform 분리 (IX.11.9, ADR-0024 결정 8, ADR-0086 결정 3, ADR-0134 결정 4).
//!
//! - 부모가 있는 Free 자식 Frame: transform 이동 성분(tx, ty)을 layout record `left`·`top`(px)으로 옮기고
//!   `position: absolute`를 명시합니다. 옛 schema에는 layout 정의가 없어 모든 자식이 Free 자식이기 때문입니다. 선형
//!   부분(a, b, c, d)은 `matrix(a, b, c, d, 0, 0)`으로 bit 그대로 둡니다. 회전·확대로 분해하지 않습니다.
//! - 흐름 부모(활성 기본값 세트로 푼 `display`가 `flex`·`grid`인 컨테이너, `commands::arrange::align::flow_parent`)의
//!   자식: 위치 원본은 layout 결과이고, 저장 transform 이동 성분은 scene 합성에서 CSS `translate`처럼 layout 위치 뒤에
//!   더해집니다(ADR-0125 결정 3). `translate` longhand가 아직 없어 이동 성분을 transform에 그대로 두고(같은 뜻)
//!   [`FramePositionReport::flow_children`]에 남깁니다. `position: absolute`로 옮기면 흐름에서 빠져 형제 배치가 바뀝니다.
//! - Frame transform은 border box 좌상단 원점 기준이므로 `transform-origin: 0 0`과 같은 뜻입니다. `transform-origin`
//!   longhand key가 아직 없어 따로 저장하지 않고, scene 합성 origin도 `0 0`입니다(ADR-0134 결정 4).
//! - 부모가 없는 Frame(View root `ViewDefinition.root_frame`)의 이동 성분은 페이지 캔버스 배치입니다. 캔버스 배치 속성
//!   longhand가 아직 없어 그대로 두고 보고서에 남깁니다. ComponentDefinition root도 같은 규칙입니다
//!   ([`component_root_placement`]).
//! - 이미 `left`·`top`·`position`을 명시한 Frame은 건드리지 않고 보고서에 남깁니다(이미 옮긴 문서).
//! - 0x0102(`transform` 묶음)를 가리키는 저장 참조(View Variant property patch, ValueBinding target, Component variant
//!   override)는 값 변환 없이 보존하고 [`transform_bundle_references`]로 보고합니다(`TypedValue`·`ExpressionType`에
//!   Transform 타입이 없음). 문서 레코드 안의 View Variant patch 경로는 [`stored_reference_paths`]가 모읍니다. ValueBinding
//!   target·Component variant override는 문서 레코드 밖(binding·컴포넌트 원본)에 있어 호출자가 그 경로를 같은 함수에
//!   넘깁니다.

use stellar_commands::arrange::align::{flow_parent, FlowParent};
use stellar_core_types::ids::StableId;
use stellar_core_types::property::PropertyPath;
use stellar_core_types::value::Transform2D;
use stellar_document::component::definition::DefinitionTree;
use stellar_document::css::style_defaults::FlatSet;
use stellar_document::frame::keys as frame_keys;
use stellar_document::layout_record::{LayoutLonghand, LayoutRecord, LayoutValue};
use stellar_document::model::DocumentModel;
use stellar_document::record_codec::decode_payload;
use stellar_document::records::{DocumentRecords, NodePayload};

/// 변환 보고서.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FramePositionReport {
    /// 위치를 옮긴 Frame.
    pub moved: Vec<StableId>,
    /// 캔버스 배치로 남긴 root Frame(이동 성분이 0이 아닌 것).
    pub canvas_roots: Vec<StableId>,
    /// 이미 위치 longhand가 있어 건너뛴 Frame.
    pub skipped: Vec<StableId>,
    /// 흐름 부모의 자식이라 이동 성분을 `translate`와 같은 뜻으로 transform에 남긴 Frame(이동 성분이 0이 아닌 것).
    pub flow_children: Vec<StableId>,
}

/// 0x0102(`transform` 묶음 key)를 가리키는 저장 참조(값 변환 없이 보존).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransformBundleReference {
    /// 참조 경로(그대로).
    pub path: PropertyPath,
}

/// ComponentDefinition root의 캔버스 배치(이동 성분). 인스턴스 배치는 이 값을 쓰지 않습니다(`placed_free_frame`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanvasPlacement {
    /// root Frame.
    pub node: StableId,
    /// 캔버스 x(px).
    pub x: f32,
    /// 캔버스 y(px).
    pub y: f32,
}

/// 변환 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FramePositionError {
    /// 대상 Frame.
    pub node: StableId,
    /// 원인.
    pub reason: String,
}

/// 레코드의 Frame 위치를 layout record로 옮깁니다. `set`은 활성 기본값 세트입니다(흐름 부모 판정, ADR-0154 결정 2).
/// 레코드에는 세트 선택이 없으므로 [`super::frame_border::split_frame_border`]처럼 호출자가 넘깁니다.
pub fn split_frame_position(
    mut records: DocumentRecords,
    set: &FlatSet,
) -> Result<(DocumentRecords, FramePositionReport), FramePositionError> {
    let mut report = FramePositionReport::default();
    // 흐름 부모 판정은 편집 경로와 같은 함수(`flow_parent`)로, 변환 전 레코드에서 합니다.
    let (model, _) =
        DocumentModel::from_records(records.clone()).map_err(|e| FramePositionError {
            node: StableId::NIL,
            reason: format!("문서를 읽지 못했습니다: {e:?}"),
        })?;
    for node in &mut records.nodes {
        let NodePayload::Frame(frame) = &mut node.payload else {
            continue;
        };
        let (a, b, c, d, tx, ty) = frame.transform.components();
        if node.parent.is_none() {
            if (tx, ty) != (0.0, 0.0) {
                report.canvas_roots.push(node.id);
            }
            continue;
        }
        if matches!(
            flow_parent(&model, set, node.id),
            FlowParent::Flex { .. } | FlowParent::Grid
        ) {
            if (tx, ty) != (0.0, 0.0) {
                report.flow_children.push(node.id);
            }
            continue;
        }
        let index = records
            .layout_records
            .iter()
            .position(|r| r.node == node.id);
        let mut layout = index
            .map(|i| records.layout_records[i].clone())
            .unwrap_or_else(|| LayoutRecord::new(node.id));
        if [
            LayoutLonghand::Left,
            LayoutLonghand::Top,
            LayoutLonghand::Position,
        ]
        .iter()
        .any(|l| layout.get(*l).is_some())
        {
            report.skipped.push(node.id);
            continue;
        }
        let error = |reason: String| FramePositionError {
            node: node.id,
            reason,
        };
        for (longhand, value) in [
            (LayoutLonghand::Position, LayoutValue::Keyword("absolute")),
            (LayoutLonghand::Left, LayoutValue::Length(tx + 0.0)),
            (LayoutLonghand::Top, LayoutValue::Length(ty + 0.0)),
        ] {
            layout
                .set(longhand, value)
                .map_err(|e| error(e.to_string()))?;
        }
        frame.transform =
            Transform2D::new(a, b, c, d, 0.0, 0.0).map_err(|e| error(e.to_string()))?;
        match index {
            Some(i) => records.layout_records[i] = layout,
            None => records.layout_records.push(layout),
        }
        report.moved.push(node.id);
    }
    records.sort_canonical();
    Ok((records, report))
}

/// 저장 참조 경로 중 0x0102(`transform` 묶음 key)를 가리키는 것(입력 순서). 경로는 바꾸지 않습니다.
pub fn transform_bundle_references<'a>(
    paths: impl IntoIterator<Item = &'a PropertyPath>,
) -> Vec<TransformBundleReference> {
    paths
        .into_iter()
        .filter(|path| path.keys().contains(&frame_keys::TRANSFORM))
        .map(|path| TransformBundleReference { path: path.clone() })
        .collect()
}

/// 문서 레코드가 담은 저장 참조 경로(View Variant property patch, View 순서·Variant 순서).
pub fn stored_reference_paths(records: &DocumentRecords) -> Vec<PropertyPath> {
    records
        .view_variants
        .iter()
        .flat_map(|model| model.variants())
        .flat_map(|variant| {
            variant
                .overrides
                .property_patches()
                .map(|(path, _)| path.clone())
        })
        .collect()
}

/// ComponentDefinition root Frame의 캔버스 배치. 이동 성분이 0이거나 root가 Frame이 아니면 `None`입니다.
pub fn component_root_placement(tree: &DefinitionTree) -> Option<CanvasPlacement> {
    let root = tree.node(tree.tree_root()?)?;
    let NodePayload::Frame(frame) = decode_payload(root.kind, &root.payload).ok()? else {
        return None;
    };
    let (_, _, _, _, x, y) = frame.transform.components();
    ((x, y) != (0.0, 0.0)).then_some(CanvasPlacement {
        node: root.id,
        x,
        y,
    })
}
