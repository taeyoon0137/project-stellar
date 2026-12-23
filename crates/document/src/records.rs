//! 영속 문서 레코드 (VI.10).
//!
//! runtime 핸들([`RuntimeEntityId`](stellar_core_types::ids::RuntimeEntityId)) 없이
//! [`StableId`]만으로 표현한 문서의 영속 의미 모델입니다. 부모도 StableId로 가리킵니다.
//!
//! - 문서 validator(VI.10.1)의 입력입니다.
//! - chunk serializer(VI.10.2)와 loader(VI.10.3)가 이 형태로 주고받습니다.
//! - modifier stack은 node payload와 **분리**되어 별도 목록으로 저장됩니다(VI.9.1).
//! - 명시 layout longhand도 node별 희소 record로 **분리**해 별도 목록에 둡니다(IX.11.6, ADR-0086).
//! - Frame의 가이드·레이아웃 그리드와 View의 변수·Variant도 별도 목록입니다(ADR-0126).
//!
//! node 종류는 payload variant에서 유도하므로 kind와 payload가 어긋난 레코드는 표현할 수
//! 없습니다. 컴포넌트 인스턴스는 정의와 희소 override만 보관합니다.

use std::collections::BTreeMap;

use stellar_core_types::ids::StableId;
use stellar_core_types::order_key::OrderKey;

use crate::component::instance::ComponentInstancePayload;
use crate::definitions::{DocumentDefinition, ViewDefinition};
use crate::fragment::FragmentPayload;
use crate::frame::FramePayload;
use crate::image::ImagePayload;
use crate::layout_record::LayoutRecord;
use crate::modifier::ModifierStack;
use crate::node_kind::NodeKind;
use crate::path::IdentifiedPath;
use crate::shape::ShapeGeometry;
use crate::text::TextPayload;

/// node 종류별 payload.
#[derive(Debug, Clone, PartialEq)]
pub enum NodePayload {
    /// Frame(VI.3).
    Frame(FramePayload),
    /// Fragment(VI.4) — 필드 없음.
    Fragment(FragmentPayload),
    /// 파라메트릭 도형(VI.5).
    Shape(ShapeGeometry),
    /// point·handle id가 붙은 path(VI.6).
    Path(IdentifiedPath),
    /// 텍스트(VI.7).
    Text(TextPayload),
    /// 이미지(VI.8).
    Image(ImagePayload),
    /// 컴포넌트 정의에 대한 참조와 희소 override(IX.2.1).
    ComponentInstance(ComponentInstancePayload),
}

impl NodePayload {
    /// payload가 나타내는 node 종류.
    pub fn kind(&self) -> NodeKind {
        match self {
            NodePayload::Frame(_) => NodeKind::Frame,
            NodePayload::Fragment(_) => NodeKind::Fragment,
            NodePayload::Shape(_) => NodeKind::Shape,
            NodePayload::Path(_) => NodeKind::Path,
            NodePayload::Text(_) => NodeKind::Text,
            NodePayload::Image(_) => NodeKind::Image,
            NodePayload::ComponentInstance(_) => NodeKind::ComponentInstance,
        }
    }
}

/// node 하나의 영속 레코드: 공통 필드(VI.2.2) + payload.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeRecord {
    /// 안정 식별자.
    pub id: StableId,
    /// 부모 node StableId. `None`이면 View root.
    pub parent: Option<StableId>,
    /// 형제 순서 키.
    pub order_key: OrderKey,
    /// 표시 여부.
    pub visible: bool,
    /// 잠금 여부.
    pub locked: bool,
    /// 표시 이름(식별에 사용 금지).
    pub display_name: String,
    /// 종류별 payload.
    pub payload: NodePayload,
}

impl NodeRecord {
    /// node 종류(payload에서 유도).
    pub fn kind(&self) -> NodeKind {
        self.payload.kind()
    }
}

/// 한 문서의 영속 레코드 전체.
#[derive(Debug, Clone, PartialEq)]
pub struct DocumentRecords {
    /// 문서·페이지·View 정의(VI.1).
    pub definition: DocumentDefinition,
    /// 모든 View의 node 레코드.
    pub nodes: Vec<NodeRecord>,
    /// node별 modifier stack(빈 stack은 저장하지 않음).
    pub modifier_stacks: Vec<ModifierStack>,
    /// node별 명시 layout longhand(빈 record는 저장하지 않음, IX.11.6).
    pub layout_records: Vec<LayoutRecord>,
    /// Frame별 눈금자 가이드·레이아웃 그리드(빈 기록은 저장하지 않음, XII.10.19·XII.10.20, ADR-0126).
    pub node_guides: Vec<crate::guides::NodeGuides>,
    /// View별 변수·Variant(빈 model은 저장하지 않음, XVI.11.1, ADR-0126).
    pub view_variants: Vec<crate::view_variant::commands::ViewVariantModel>,
    /// node 속성 Binding(target root가 살아 있는 node, binding StableId 순, ADR-0162).
    pub bindings: Vec<crate::binding_record::BindingRecord>,
}

impl DocumentRecords {
    /// node가 없는 레코드.
    pub fn new(definition: DocumentDefinition) -> DocumentRecords {
        DocumentRecords {
            definition,
            nodes: Vec::new(),
            modifier_stacks: Vec::new(),
            layout_records: Vec::new(),
            node_guides: Vec::new(),
            view_variants: Vec::new(),
            bindings: Vec::new(),
        }
    }

    /// 정의 순서(페이지 → View)로 모든 View를 순회합니다.
    pub fn views(&self) -> impl Iterator<Item = &ViewDefinition> {
        self.definition.pages.iter().flat_map(|p| p.views.iter())
    }

    /// canonical 순서로 정렬합니다: node는 StableId 오름차순, stack·layout record·가이드 기록은 소유 node
    /// StableId 오름차순, View model은 View StableId 오름차순(안정 정렬). 같은 의미의 레코드는 정렬 후 `==`로 비교할 수 있습니다.
    pub fn sort_canonical(&mut self) {
        self.nodes.sort_by_key(|n| n.id);
        self.modifier_stacks.sort_by_key(|s| s.node);
        self.layout_records.sort_by_key(|r| r.node);
        self.node_guides.sort_by_key(|r| r.owner());
        self.view_variants.sort_by_key(|m| m.variables().view());
        self.bindings.sort_by_key(|b| b.id);
    }

    /// canonical 순서 레코드(`self`)에 `delta`를 합친 레코드(ADR-0172). 바뀐 단위는 `delta`의 값으로 바꾸거나(`Some`)
    /// 빼고(`None`), 나머지는 그대로 복사합니다. 결과도 canonical 순서입니다. 비용은 레코드 전체 복사라, 앱 창은
    /// document thread가 아니라 저장 writer에서 부릅니다.
    pub fn with_delta(&self, delta: &RecordDelta) -> DocumentRecords {
        DocumentRecords {
            definition: delta
                .definition
                .clone()
                .unwrap_or_else(|| self.definition.clone()),
            nodes: merge_sorted(&self.nodes, |n| n.id, &delta.nodes),
            modifier_stacks: merge_sorted(
                &self.modifier_stacks,
                |s| s.node,
                &delta.modifier_stacks,
            ),
            layout_records: merge_sorted(&self.layout_records, |r| r.node, &delta.layout_records),
            node_guides: merge_sorted(&self.node_guides, |r| r.owner(), &delta.node_guides),
            view_variants: delta
                .view_variants
                .clone()
                .unwrap_or_else(|| self.view_variants.clone()),
            bindings: merge_sorted(&self.bindings, |b| b.id, &delta.bindings),
        }
    }
}

/// 한 시점의 영속 레코드 뒤에 바뀐 단위의 지금 값([`DocumentModel::record_delta_since`], ADR-0172). 지도마다 key는 그
/// 목록의 canonical 정렬 key(node·소유 node·binding StableId)이고, 값이 `None`이면 그 key의 항목이 지금 레코드에
/// 없습니다.
///
/// [`DocumentModel::record_delta_since`]: crate::model::DocumentModel::record_delta_since
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RecordDelta {
    /// 바뀐 문서 정의(바뀌지 않았으면 `None`).
    pub definition: Option<crate::definitions::DocumentDefinition>,
    /// 바뀐 node 레코드.
    pub nodes: BTreeMap<StableId, Option<NodeRecord>>,
    /// 바뀐 node의 modifier stack.
    pub modifier_stacks: BTreeMap<StableId, Option<ModifierStack>>,
    /// 바뀐 node의 명시 layout record.
    pub layout_records: BTreeMap<StableId, Option<LayoutRecord>>,
    /// 바뀐 node의 가이드·레이아웃 그리드 기록.
    pub node_guides: BTreeMap<StableId, Option<crate::guides::NodeGuides>>,
    /// View 변수·Variant 전체 목록(문서 정의나 View model이 바뀌었을 때만 `Some`).
    pub view_variants: Option<Vec<crate::view_variant::commands::ViewVariantModel>>,
    /// 바뀐 Binding(지워졌거나 target root가 없어진 것은 `None`).
    pub bindings: BTreeMap<StableId, Option<crate::binding_record::BindingRecord>>,
}

impl RecordDelta {
    /// 바뀐 단위가 없는지.
    pub fn is_empty(&self) -> bool {
        self.definition.is_none()
            && self.nodes.is_empty()
            && self.modifier_stacks.is_empty()
            && self.layout_records.is_empty()
            && self.node_guides.is_empty()
            && self.view_variants.is_none()
            && self.bindings.is_empty()
    }
}

/// key 오름차순 목록 `base`에 `changes`를 합칩니다. `changes`의 key는 `base`에서 빼고, 값이 있으면 그 자리에 넣습니다.
fn merge_sorted<T: Clone>(
    base: &[T],
    key: impl Fn(&T) -> StableId,
    changes: &BTreeMap<StableId, Option<T>>,
) -> Vec<T> {
    let mut out = Vec::with_capacity(base.len() + changes.len());
    let mut pending = changes.iter().peekable();
    for item in base {
        let id = key(item);
        // key가 겹치지 않으므로 마지막으로 꺼낸 변경이 이 항목의 것일 때만 바뀐 항목입니다.
        let mut replaced = false;
        while let Some((changed, value)) = pending.next_if(|(changed, _)| **changed <= id) {
            out.extend(value.iter().cloned());
            replaced = *changed == id;
        }
        if !replaced {
            out.push(item.clone());
        }
    }
    for (_, value) in pending {
        out.extend(value.iter().cloned());
    }
    out
}
