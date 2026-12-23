//! command 검증용 문서 조회 helper (VII.2, XVI.4.7).
//!
//! [`DocumentModel`]의 공개 조회 API만으로 부모·깊이·자식·사용 중 id를 조회합니다. 자식·inbound 참조·영속 id
//! 공간은 [`DocumentModel`]이 편집과 함께 증분 유지하는 index(부모별 형제 집합, [`DocumentModel::references`],
//! 영속 id 소유 수)를 그대로 읽으므로, command 검증이 호출마다 문서 전체를 훑지 않습니다(ADR-0108 결정 1).

use stellar_core_types::ids::StableId;
use stellar_core_types::order_key::OrderKey;
use stellar_document::model::DocumentModel;
use stellar_document::node_kind::NodeKind;
use stellar_document::records::NodePayload;

/// node의 부모. 바깥 `None`은 node 없음, 안쪽 `None`은 View root.
pub(crate) fn parent_of(model: &DocumentModel, id: StableId) -> Option<Option<StableId>> {
    let handle = model.runtime_id(id)?;
    let fields = model.columns().get(handle)?;
    Some(match fields.parent {
        None => None,
        Some(parent) => Some(model.stable_id(parent)?),
    })
}

/// node의 OrderKey.
pub(crate) fn order_key_of(model: &DocumentModel, id: StableId) -> Option<OrderKey> {
    let handle = model.runtime_id(id)?;
    model.columns().get(handle).map(|fields| fields.order_key)
}

/// View root depth 0 기준 깊이.
pub(crate) fn depth_of(model: &DocumentModel, id: StableId) -> Option<u32> {
    let mut depth = 0u32;
    let mut current = id;
    loop {
        match parent_of(model, current)? {
            None => return Some(depth),
            Some(parent) => {
                depth = depth.checked_add(1)?;
                current = parent;
            }
        }
    }
}

/// node 종류.
pub(crate) fn kind_of(model: &DocumentModel, id: StableId) -> Option<NodeKind> {
    model.payload(id).map(NodePayload::kind)
}

/// 모든 live node id(StableId 순). 문서 전체를 훑으므로(O(N)) command 검증 경로에서는 쓰지 않습니다.
pub(crate) fn node_ids(model: &DocumentModel) -> Vec<StableId> {
    let mut ids: Vec<StableId> = model
        .columns()
        .iter_live()
        .filter_map(|handle| model.stable_id(handle))
        .collect();
    ids.sort_unstable();
    ids
}

/// 부모 → 자식(OrderKey, StableId 순) 조회(XVI.4.7).
///
/// [`DocumentModel`]이 편집과 함께 증분 유지하는 부모별 형제 index(`children_in_order`)를 읽는 view입니다.
/// 만들 때 문서를 훑지 않으므로(O(1)) command 검증에서 호출마다 만들어도 비용이 문서 크기에 비례하지 않습니다.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ChildIndex<'a> {
    model: &'a DocumentModel,
}

impl<'a> ChildIndex<'a> {
    /// 모델의 증분 자식 index view.
    pub(crate) fn build(model: &'a DocumentModel) -> ChildIndex<'a> {
        ChildIndex { model }
    }

    /// 자식(순서대로).
    pub(crate) fn children(&self, parent: StableId) -> Vec<StableId> {
        self.model.children_in_order(parent)
    }

    /// `root`부터 pre-order(형제는 OrderKey 순) subtree.
    pub(crate) fn subtree(&self, root: StableId) -> Vec<StableId> {
        let mut out = Vec::new();
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            out.push(id);
            stack.extend(self.children(id).into_iter().rev());
        }
        out
    }
}

/// path payload의 point·handle id.
pub(crate) fn path_element_ids(payload: &NodePayload) -> Vec<StableId> {
    let NodePayload::Path(path) = payload else {
        return Vec::new();
    };
    path.element_ids().collect()
}

/// 문서 영속 id 공간에서 id를 쓰는 쪽(참조 대상 종류 검사용, XVI.4.7).
///
/// command 검증은 "node이고 종류가 무엇인가"와 "node가 아닌 영속 id(문서·페이지·View·typography·modifier·path
/// element)인가"만 구분하므로, node가 아닌 쪽은 한 값으로 묶습니다. 그래서 모델이 증분 유지하는 영속 id 소유
/// 수만으로 O(log N)에 답할 수 있습니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IdUse {
    /// node.
    Node(NodeKind),
    /// node가 아닌 영속 id(문서·페이지·View·typography resource·modifier·path point·handle).
    Other,
}

/// `id`를 쓰는 쪽. 문서에 없는 id면 `None`입니다(문서 validator VI.10.1의 id 공간과 같음).
///
/// node id면 그 종류를 돌려줍니다. 같은 id를 node와 다른 영속 id가 함께 쓰는 문서(validator가 이미 거부하는
/// `DuplicateId`)에서는 node를 우선합니다.
pub(crate) fn id_use(model: &DocumentModel, id: StableId) -> Option<IdUse> {
    if let Some(payload) = model.payload(id) {
        return Some(IdUse::Node(payload.kind()));
    }
    model.contains_persistent_id(id).then_some(IdUse::Other)
}
