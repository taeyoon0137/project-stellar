//! 런타임 문서 모델 (VI.10.2·VI.10.3).
//!
//! 한 문서의 영속 내용을 runtime 구조로 보관합니다:
//!
//! - 공통 node 필드: SoA [`NodeColumns`](III.6.2). 부모는 runtime 핸들입니다.
//! - StableId ↔ [`RuntimeEntityId`] 양방향 [`IdRegistry`](III.1.4).
//! - 종류별 payload와 modifier stack: StableId 키 `BTreeMap`(순회 결정론).
//!
//! **runtime 핸들은 이 모델 밖으로 영속되지 않습니다.** [`DocumentModel::to_records`]가 부모
//! 핸들을 StableId로 바꾼 영속 레코드(VI.10)를 만들고, 직렬화는 그 레코드만 사용합니다.
//! 핸들 값(slot·generation)은 삽입·삭제 이력에 따라 달라지지만 레코드는 같습니다.
//! 로드는 [`DocumentModel::from_records`]가 레코드를 검증한 뒤 핸들을 새로 할당하며 ID
//! registry와 부모·자식 순서를 재구축합니다(VI.10.3).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use stellar_core_types::ids::{IdRegistry, RuntimeEntityId, StableId};
use stellar_core_types::order_key::OrderKey;

use crate::definitions::DocumentDefinition;
use crate::frame::Clipping;
use crate::layout_record::{record_violations, LayoutRecord};
use crate::modifier::{validate_modifier_owner, ModifierError, ModifierStack};
use crate::node_columns::{NodeColumns, NodeFields};
use crate::records::{DocumentRecords, NodePayload, NodeRecord};
use crate::reference_index::ReferenceIndex;
use crate::validate::{validate_document, DocumentDiagnostics, DocumentValidationError};

/// 단일 레이어의 같은 부모 안에서의 이동 방향. 큰 OrderKey가 앞에 그려집니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiblingOrder {
    /// 바로 앞 형제와 순서를 바꿉니다.
    Forward,
    /// 바로 뒤 형제와 순서를 바꿉니다.
    Backward,
    /// 가장 앞에 놓습니다.
    Front,
    /// 가장 뒤에 놓습니다.
    Back,
}

/// 런타임 모델 조작 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    /// NIL은 node id로 쓸 수 없습니다.
    NilNodeId,
    /// 같은 StableId node가 이미 있습니다.
    DuplicateNode {
        /// 중복 id.
        id: StableId,
    },
    /// 부모 node가 없습니다.
    MissingParent {
        /// 삽입하려던 node.
        id: StableId,
        /// 없는 부모.
        parent: StableId,
    },
    /// 대상 node가 없습니다.
    UnknownNode {
        /// 요청 id.
        id: StableId,
    },
    /// 자식이 있는 node는 leaf 삭제로 지울 수 없습니다.
    HasChildren {
        /// 대상 node.
        id: StableId,
    },
    /// 새 payload의 종류가 기존 node 종류와 다릅니다(종류 변경은 변환 command의 몫).
    PayloadKindChange {
        /// 대상 node.
        id: StableId,
    },
    /// modifier stack 제약 위반(예: Fragment modifier, VI.9.6).
    Modifier {
        /// 소유 node.
        owner: StableId,
        /// 원인.
        error: ModifierError,
    },
    /// layout record 제약 위반(IX.11.6): node 종류에 붙지 않는 longhand 등.
    Layout {
        /// 소유 node.
        id: StableId,
        /// 원인.
        reason: String,
    },
    /// 내부 불일치: 살아 있지 않은 부모 핸들이나 payload 누락(버그 신호).
    Inconsistent {
        /// 관련 node.
        id: StableId,
        /// 원인.
        reason: &'static str,
    },
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ModelError::NilNodeId => f.write_str("NIL은 node id로 쓸 수 없습니다"),
            ModelError::DuplicateNode { id } => write!(f, "node {id}가 이미 있습니다"),
            ModelError::MissingParent { id, parent } => {
                write!(f, "node {id}의 부모 {parent}가 없습니다")
            }
            ModelError::UnknownNode { id } => write!(f, "node {id}가 없습니다"),
            ModelError::HasChildren { id } => write!(f, "node {id}에 자식이 있습니다"),
            ModelError::PayloadKindChange { id } => {
                write!(f, "node {id}의 종류를 payload 교체로 바꿀 수 없습니다")
            }
            ModelError::Modifier { owner, error } => {
                write!(f, "node {owner}의 modifier stack: {error}")
            }
            ModelError::Layout { id, reason } => write!(f, "node {id}의 layout record: {reason}"),
            ModelError::Inconsistent { id, reason } => {
                write!(f, "모델 내부 불일치(node {id}): {reason}")
            }
        }
    }
}

impl std::error::Error for ModelError {}

/// 레코드 → 런타임 모델 로드 오류(VI.10.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadModelError {
    /// 레코드가 문서 불변식을 위반합니다(모델을 만들지 않음).
    Invalid(DocumentValidationError),
    /// 검증을 통과한 레코드를 모델에 넣지 못했습니다(버그 신호).
    Model(ModelError),
}

impl fmt::Display for LoadModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadModelError::Invalid(e) => write!(f, "{e}"),
            LoadModelError::Model(e) => write!(f, "문서 모델 재구축 실패: {e}"),
        }
    }
}

impl std::error::Error for LoadModelError {}

/// 한 문서의 런타임 모델.
#[derive(Debug)]
pub struct DocumentModel {
    definition: DocumentDefinition,
    columns: NodeColumns,
    ids: IdRegistry,
    payloads: BTreeMap<StableId, NodePayload>,
    modifiers: BTreeMap<StableId, ModifierStack>,
    references: ReferenceIndex,
    /// 정의·path element·modifier ID별 소유 수. 직접 만든 레코드는 전체 검증 전에 ID가 겹칠 수 있습니다.
    non_node_ids: BTreeMap<StableId, usize>,
    /// 부모별 (OrderKey, StableId) 순서. 직접 삽입한 동순위 형제도 모두 보관합니다.
    children: BTreeMap<StableId, BTreeSet<(OrderKey, StableId)>>,
    /// node별 명시 layout longhand(IX.11.6, ADR-0086). node를 지워도 record는 StableId로 남아 있다가 같은 id의
    /// node가 되돌아오면(삭제 undo) 다시 보입니다. 조회·영속 레코드에는 살아 있는 node의 record만 나옵니다.
    layouts: BTreeMap<StableId, LayoutRecord>,
    /// 활성 기본값 세트(ADR-0082 결정 4, ADR-0086 결정 10, ADR-0154 결정 2). 원본은 `stellar.yaml`의 `style_defaults`와
    /// 사용자 세트 파일이고, 모델은 연 쪽이 넣어 준 이름·사용자 세트와 그 평탄화 결과를 거울로 들고 있어
    /// `SetStyleDefaults` command가 undo 한 번으로 되돌아갑니다. 영속 레코드([`DocumentModel::to_records`])에는 나오지
    /// 않습니다.
    style_defaults: crate::css::style_defaults::ActiveStyleDefaults,
    /// 문서의 Component Context 요소(XXX.7, ADR-0099 결정 1). 영속 레코드([`DocumentModel::to_records`])에는 나오지 않고
    /// 저장 경로가 `context-set` chunk·텍스트 원본으로 따로 씁니다.
    context: crate::context::set::ContextSet,
    /// Frame별 눈금자 가이드·레이아웃 그리드(XII.10.19·XII.10.20, ADR-0126). layout record처럼 node를 지워도 StableId로
    /// 남아 있다가 같은 id의 node가 되돌아오면(삭제 undo) 다시 보입니다. 조회·영속 레코드에는 살아 있는 Frame의 기록만
    /// 나옵니다.
    guides: BTreeMap<StableId, crate::guides::NodeGuides>,
    /// View별 변수·Variant(XVI.11.1, ADR-0126). View를 지워도 남아 있다가 같은 View가 되돌아오면 다시 보입니다. 조회·영속
    /// 레코드에는 문서 정의에 있는 View의 model만 나옵니다.
    view_variants: BTreeMap<StableId, crate::view_variant::commands::ViewVariantModel>,
    /// node 속성 Binding(ADR-0162, binding StableId → record). 가이드처럼 target node를 지워도 남아 있다가 같은 id의
    /// node가 되돌아오면 다시 보입니다. 조회·영속 레코드에는 target root가 살아 있는 binding만 나옵니다.
    bindings: BTreeMap<StableId, crate::binding_record::BindingRecord>,
}

fn remove_non_node_id(ids: &mut BTreeMap<StableId, usize>, id: StableId) {
    let count = ids.get_mut(&id).expect("registered persistent id");
    *count -= 1;
    if *count == 0 {
        ids.remove(&id);
    }
}

impl DocumentModel {
    /// node가 없는 모델.
    pub fn new(definition: DocumentDefinition) -> DocumentModel {
        let mut non_node_ids = BTreeMap::new();
        non_node_ids.insert(definition.id, 1);
        for page in &definition.pages {
            *non_node_ids.entry(page.id).or_default() += 1;
            for view in &page.views {
                *non_node_ids.entry(view.id).or_default() += 1;
            }
        }
        for id in definition.text_styles.typography.keys() {
            *non_node_ids.entry(*id).or_default() += 1;
        }
        DocumentModel {
            non_node_ids,
            children: BTreeMap::new(),
            definition,
            columns: NodeColumns::new(),
            ids: IdRegistry::new(),
            payloads: BTreeMap::new(),
            modifiers: BTreeMap::new(),
            references: ReferenceIndex::new(),
            layouts: BTreeMap::new(),
            style_defaults: crate::css::style_defaults::ActiveStyleDefaults::default(),
            context: crate::context::set::ContextSet::new(),
            guides: BTreeMap::new(),
            view_variants: BTreeMap::new(),
            bindings: BTreeMap::new(),
        }
    }

    /// target root가 살아 있는 Binding 하나(ADR-0162).
    pub fn binding(&self, id: StableId) -> Option<&crate::binding_record::BindingRecord> {
        self.bindings
            .get(&id)
            .filter(|binding| self.payloads.contains_key(&binding.node()))
    }

    /// target root가 살아 있는 Binding 전체(binding StableId 순).
    pub fn all_bindings(&self) -> impl Iterator<Item = &crate::binding_record::BindingRecord> + '_ {
        self.bindings
            .values()
            .filter(|binding| self.payloads.contains_key(&binding.node()))
    }

    /// node `node`가 target root인 Binding(binding StableId 순).
    pub fn node_bindings(
        &self,
        node: StableId,
    ) -> impl Iterator<Item = &crate::binding_record::BindingRecord> + '_ {
        self.all_bindings()
            .filter(move |binding| binding.node() == node)
    }

    /// Binding을 넣거나 바꾸고 이전 record를 돌려줍니다. target root가 살아 있는 node가 아니거나, node owner가 target root가
    /// 아니거나, 다른 살아 있는 binding이 같은 target 속성을 가지면 거부합니다. 문서 전체 id 유일성은
    /// validator(`validate_document`)가 봅니다.
    pub fn set_binding(
        &mut self,
        record: crate::binding_record::BindingRecord,
    ) -> Result<Option<crate::binding_record::BindingRecord>, ModelError> {
        let node = record.node();
        if !self.payloads.contains_key(&node) {
            return Err(ModelError::UnknownNode { id: node });
        }
        if record.target.keys().is_empty() {
            return Err(ModelError::Inconsistent {
                id: record.id,
                reason: "binding target 경로에 key가 없습니다",
            });
        }
        if matches!(record.owner, crate::binding_record::BindingOwner::Node(owner) if owner != node)
        {
            return Err(ModelError::Inconsistent {
                id: record.id,
                reason: "binding의 소유 node가 target node가 아닙니다",
            });
        }
        if self
            .all_bindings()
            .any(|other| other.id != record.id && other.target == record.target)
        {
            return Err(ModelError::Inconsistent {
                id: record.id,
                reason: "같은 target 속성에 binding이 이미 있습니다",
            });
        }
        Ok(self.bindings.insert(record.id, record))
    }

    /// Binding을 지우고 돌려줍니다(없으면 `None`).
    pub fn remove_binding(&mut self, id: StableId) -> Option<crate::binding_record::BindingRecord> {
        self.bindings.remove(&id)
    }

    /// 살아 있는 Frame의 가이드·레이아웃 그리드 기록(ADR-0126). 기록이 없으면 `None`입니다.
    pub fn node_guides(&self, owner: StableId) -> Option<&crate::guides::NodeGuides> {
        if self.payloads.contains_key(&owner) {
            self.guides.get(&owner)
        } else {
            None
        }
    }

    /// 살아 있는 Frame의 가이드 기록 전체(소유 node StableId 순).
    pub fn all_node_guides(&self) -> impl Iterator<Item = &crate::guides::NodeGuides> + '_ {
        self.guides
            .values()
            .filter(|record| self.payloads.contains_key(&record.owner()))
    }

    /// Frame의 가이드 기록을 바꾸고 이전 기록을 돌려줍니다. 빈 기록은 기록을 지웁니다. 비어 있지 않은 기록은 소유 node가
    /// 없거나 Frame이 아니면 거부합니다. 지우기는 종류와 무관하게 받습니다: 외부 원본에서 가이드가 있던 Frame이 같은 id의
    /// 다른 종류가 되면 node를 바꾼 뒤 남은 기록을 지워야 합니다.
    pub fn set_node_guides(
        &mut self,
        record: crate::guides::NodeGuides,
    ) -> Result<Option<crate::guides::NodeGuides>, ModelError> {
        let id = record.owner();
        if record.is_empty() {
            if !self.payloads.contains_key(&id) {
                return Err(ModelError::UnknownNode { id });
            }
            return Ok(self.guides.remove(&id));
        }
        match self.payloads.get(&id) {
            None => return Err(ModelError::UnknownNode { id }),
            Some(NodePayload::Frame(_)) => {}
            Some(_) => {
                return Err(ModelError::Inconsistent {
                    id,
                    reason: "가이드·레이아웃 그리드는 Frame에만 둡니다",
                })
            }
        }
        Ok(self.guides.insert(id, record))
    }

    /// 문서 정의에 있는 View의 변수·Variant model(ADR-0126). model이 없으면 `None`입니다.
    pub fn view_variants(
        &self,
        view: StableId,
    ) -> Option<&crate::view_variant::commands::ViewVariantModel> {
        self.definition.view_position(view)?;
        self.view_variants.get(&view)
    }

    /// 어느 View model(지운 View의 model 포함)이 이 id의 변수나 Variant를 가지면 참입니다. 새 변수·Variant id가 문서의
    /// 다른 View 변수·Variant id와 겹치는지 볼 때 씁니다(ADR-0126 결정 1.4).
    pub fn has_view_variant_item(&self, id: StableId) -> bool {
        self.view_variants.values().any(|model| {
            model
                .variables()
                .iter()
                .any(|variable| variable.id().stable_id() == id)
                || model.variants().any(|variant| variant.id.stable_id() == id)
        })
    }

    /// View의 변수·Variant model을 바꾸고 이전 model을 돌려줍니다. 빈 model은 model을 지웁니다. View가 없으면 거부합니다.
    pub fn set_view_variants(
        &mut self,
        model: crate::view_variant::commands::ViewVariantModel,
    ) -> Result<Option<crate::view_variant::commands::ViewVariantModel>, ModelError> {
        let view = model.variables().view();
        if self.definition.view_position(view).is_none() {
            return Err(ModelError::Inconsistent {
                id: view,
                reason: "View 변수 model의 View가 문서에 없습니다",
            });
        }
        Ok(if crate::view_variables::is_empty_model(&model) {
            self.view_variants.remove(&view)
        } else {
            self.view_variants.insert(view, model)
        })
    }

    /// 문서의 Context 요소(XXX.7). 삭제된 scene node에 붙은 View provision도 남아 있습니다(영속 출력은
    /// [`crate::context::set::ContextSet::live`]).
    pub fn context(&self) -> &crate::context::set::ContextSet {
        &self.context
    }

    /// Context 요소(가변). command(XXX.7.8)와 로더만 씁니다.
    pub fn context_mut(&mut self) -> &mut crate::context::set::ContextSet {
        &mut self.context
    }

    /// Context 요소 전체를 바꾸고 이전 값을 돌려줍니다(로더·외부 원본 반영).
    pub fn replace_context(
        &mut self,
        context: crate::context::set::ContextSet,
    ) -> crate::context::set::ContextSet {
        std::mem::replace(&mut self.context, context)
    }

    /// 활성 기본값 세트 이름(모델의 거울 값).
    pub fn style_defaults(&self) -> &str {
        self.style_defaults.name()
    }

    /// 활성 기본값 세트 이름을 바꾸고 이전 이름을 돌려줍니다. 모델이 든 사용자 세트로 다시 평탄화합니다. 세트가
    /// 있는지는 호출자가 확인하고, 풀지 못하면 [`Self::style_set`]이 그 오류입니다.
    pub fn set_style_defaults(&mut self, name: impl Into<String>) -> String {
        self.style_defaults.rename(name)
    }

    /// 활성 기본값 세트(이름·사용자 세트·평탄화 결과).
    pub fn style_defaults_state(&self) -> &crate::css::style_defaults::ActiveStyleDefaults {
        &self.style_defaults
    }

    /// 활성 기본값 세트 전체(이름과 사용자 세트)를 바꾸고 이전 값을 돌려줍니다. 문서를 연 쪽이 씁니다.
    pub fn replace_style_defaults(
        &mut self,
        state: crate::css::style_defaults::ActiveStyleDefaults,
    ) -> crate::css::style_defaults::ActiveStyleDefaults {
        std::mem::replace(&mut self.style_defaults, state)
    }

    /// 평탄화한 활성 기본값 세트. 풀지 못했으면(사용자 세트가 없거나 순환) 그 이유입니다. layout·scene·배치 판정은
    /// 이 값 하나를 씁니다(ADR-0082 결정 1).
    pub fn style_set(
        &self,
    ) -> Result<&crate::css::style_defaults::FlatSet, &crate::css::style_defaults::StyleDefaultsError>
    {
        self.style_defaults.set()
    }

    /// 살아 있는 node의 명시 layout record(IX.11.6). 명시 값이 없으면 `None`입니다.
    pub fn layout_record(&self, id: StableId) -> Option<&LayoutRecord> {
        if self.payloads.contains_key(&id) {
            self.layouts.get(&id)
        } else {
            None
        }
    }

    /// node의 명시 layout record를 바꾸고 이전 record를 돌려줍니다. 빈 record는 record를 지웁니다.
    /// node 종류에 붙지 않는 longhand는 거부합니다.
    pub fn set_layout_record(
        &mut self,
        record: LayoutRecord,
    ) -> Result<Option<LayoutRecord>, ModelError> {
        let id = record.node;
        let payload = self
            .payloads
            .get(&id)
            .ok_or(ModelError::UnknownNode { id })?;
        if let Some(violation) = record_violations(&record, payload).into_iter().next() {
            return Err(ModelError::Layout {
                id,
                reason: violation.to_string(),
            });
        }
        let previous = if record.is_empty() {
            self.layouts.remove(&id)
        } else {
            self.layouts.insert(id, record)
        };
        Ok(previous)
    }

    /// 문서 스타일 표와 문서에서 점유하는 resource ID를 한 번에 바꿉니다.
    pub fn replace_text_styles(
        &mut self,
        styles: crate::text_styles::DocumentTextStyles,
    ) -> crate::text_styles::DocumentTextStyles {
        for id in self.definition.text_styles.typography.keys() {
            remove_non_node_id(&mut self.non_node_ids, *id);
        }
        for id in styles.typography.keys() {
            *self.non_node_ids.entry(*id).or_default() += 1;
        }
        std::mem::replace(&mut self.definition.text_styles, styles)
    }

    /// 문서·페이지·View 정의 전체(Text style 표 포함)를 바꾸고 이전 정의를 반환합니다(ADR-0079).
    ///
    /// 정의가 점유하는 영속 ID(문서·페이지·View·typography resource)의 소유 수를 함께 갱신합니다.
    /// View root node의 존재·종류 같은 문서 수준 불변식은 command 검증과 validator(VI.10.1)의 몫입니다.
    pub fn replace_definition(&mut self, definition: DocumentDefinition) -> DocumentDefinition {
        fn owned_ids(definition: &DocumentDefinition) -> Vec<StableId> {
            let mut ids = vec![definition.id];
            for page in &definition.pages {
                ids.push(page.id);
                ids.extend(page.views.iter().map(|view| view.id));
            }
            ids.extend(definition.text_styles.typography.keys().copied());
            ids
        }
        for id in owned_ids(&self.definition) {
            remove_non_node_id(&mut self.non_node_ids, id);
        }
        for id in owned_ids(&definition) {
            *self.non_node_ids.entry(id).or_default() += 1;
        }
        std::mem::replace(&mut self.definition, definition)
    }

    /// 문서 정의.
    pub fn definition(&self) -> &DocumentDefinition {
        &self.definition
    }

    /// 문서 StableId.
    pub fn document_id(&self) -> StableId {
        self.definition.id
    }

    /// node 수.
    pub fn node_count(&self) -> usize {
        self.columns.len()
    }

    /// node가 있는지.
    pub fn contains(&self, id: StableId) -> bool {
        self.ids.runtime_for(id).is_some()
    }

    /// node의 runtime 핸들(런타임 전용, 영속 금지).
    pub fn runtime_id(&self, id: StableId) -> Option<RuntimeEntityId> {
        self.ids.runtime_for(id)
    }

    /// runtime 핸들의 StableId.
    pub fn stable_id(&self, handle: RuntimeEntityId) -> Option<StableId> {
        self.ids.stable_for(handle)
    }

    /// 읽기 전용 공통 field column(VI.2 helper 용).
    pub fn columns(&self) -> &NodeColumns {
        &self.columns
    }

    /// node payload.
    pub fn payload(&self, id: StableId) -> Option<&NodePayload> {
        self.payloads.get(&id)
    }

    /// node의 modifier stack(없으면 `None` — 빈 stack은 보관하지 않음).
    pub fn modifier_stack(&self, id: StableId) -> Option<&ModifierStack> {
        self.modifiers.get(&id)
    }

    /// Frame clip·modifier가 참조하는 node와 인스턴스가 참조하는 정의. 미해결 대상과 비활성 modifier도 포함합니다.
    pub fn references(&self) -> &ReferenceIndex {
        &self.references
    }

    fn sync_references(&mut self, owner: StableId) {
        if let Some(stack) = self.modifiers.get(&owner) {
            stack.sync_references(&mut self.references);
        } else {
            self.references.remove_all_from(owner);
        }
        if let Some(NodePayload::ComponentInstance(payload)) = self.payloads.get(&owner) {
            self.references
                .add_reference(owner, payload.component().id());
        }
        if let Some(NodePayload::Frame(frame)) = self.payloads.get(&owner) {
            if let Clipping::Path(target) = frame.clipping {
                if target.id() != StableId::NIL {
                    self.references.add_reference(owner, target.id());
                }
            }
        }
    }

    /// 부모의 자식 StableId를 OrderKey 순서로(VI.2.4).
    pub fn children_in_order(&self, parent: StableId) -> Vec<StableId> {
        self.children
            .get(&parent)
            .into_iter()
            .flatten()
            .map(|(_, child)| *child)
            .collect()
    }

    /// 위에 그린 자식부터 최대 `limit`개 조회합니다. 다음 페이지는 직전 마지막 자식 바로 뒤부터 읽습니다.
    pub fn children_front_to_back(
        &self,
        parent: StableId,
        after: Option<StableId>,
        limit: usize,
    ) -> Option<Vec<StableId>> {
        let Some(children) = self.children.get(&parent) else {
            return after.is_none().then(Vec::new);
        };
        let upper = if let Some(after) = after {
            let fields = self.columns.get(self.runtime_id(after)?)?;
            if fields.parent.and_then(|id| self.stable_id(id)) != Some(parent) {
                return None;
            }
            std::ops::Bound::Excluded((fields.order_key, after))
        } else {
            std::ops::Bound::Unbounded
        };
        Some(
            children
                .range((std::ops::Bound::Unbounded, upper))
                .rev()
                .take(limit)
                .map(|(_, child)| *child)
                .collect(),
        )
    }

    /// 뒤와 앞 끝에 있는 형제의 ID를 반환합니다.
    pub fn child_order_ends(&self, parent: StableId) -> Option<(StableId, StableId)> {
        let children = self.children.get(&parent)?;
        Some((children.first()?.1, children.last()?.1))
    }

    /// 최대 두 이웃만 조회하여 목표 순서의 새 키를 만듭니다. 경계에 있으면 변경할 수 없습니다.
    pub fn reordered_child_key(
        &self,
        parent: StableId,
        node: StableId,
        direction: SiblingOrder,
    ) -> Option<OrderKey> {
        use std::ops::Bound::{Excluded, Unbounded};
        let children = self.children.get(&parent)?;
        let fields = self.columns.get(self.runtime_id(node)?)?;
        if self.stable_id(fields.parent?)? != parent {
            return None;
        }
        let current = (fields.order_key, node);
        let (left, right) = match direction {
            SiblingOrder::Forward => {
                let mut above = children.range((Excluded(current), Unbounded));
                (Some(above.next()?), above.next())
            }
            SiblingOrder::Backward => {
                let mut below = children.range((Unbounded, Excluded(current))).rev();
                let right = below.next()?;
                (below.next(), Some(right))
            }
            SiblingOrder::Front => (Some(children.last().filter(|last| last.1 != node)?), None),
            SiblingOrder::Back => (
                None,
                Some(children.first().filter(|first| first.1 != node)?),
            ),
        };
        let left = left.map(|pair| &pair.0);
        let right = right.map(|pair| &pair.0);
        if matches!((left,right), (Some(l),Some(r)) if l >= r) {
            return None;
        }
        Some(OrderKey::between(left, right))
    }

    /// 같은 부모 안에서 순서 열과 형제 인덱스만 바꾸고 이전 키를 반환합니다.
    pub fn replace_child_order(
        &mut self,
        node: StableId,
        order: OrderKey,
    ) -> Result<OrderKey, ModelError> {
        let unknown = || ModelError::UnknownNode { id: node };
        let handle = self.runtime_id(node).ok_or_else(unknown)?;
        let fields = self.columns.get(handle).ok_or_else(unknown)?;
        let parent =
            fields
                .parent
                .and_then(|h| self.stable_id(h))
                .ok_or(ModelError::Inconsistent {
                    id: node,
                    reason: "형제 순서에는 부모가 필요함",
                })?;
        let children = self.children.get_mut(&parent).ok_or_else(unknown)?;
        let old = (fields.order_key, node);
        if !children.remove(&old) {
            return Err(ModelError::Inconsistent {
                id: node,
                reason: "부모의 형제 인덱스에 없음",
            });
        }
        children.insert((order.clone(), node));
        self.columns.set_order_key(handle, order);
        Ok(old.0)
    }

    /// `node` 바로 위(다음으로 앞에 그리는 형제와의 사이)에 넣을 순서 키. 이웃 하나만 조회합니다.
    ///
    /// `node`가 `parent`의 직계 자식이 아니거나 바로 위 형제와 키가 같으면 `None`입니다.
    pub fn order_key_above(&self, parent: StableId, node: StableId) -> Option<OrderKey> {
        use std::ops::Bound::{Excluded, Unbounded};
        let children = self.children.get(&parent)?;
        let fields = self.columns.get(self.runtime_id(node)?)?;
        if self.stable_id(fields.parent?)? != parent {
            return None;
        }
        let current = (fields.order_key, node);
        let above = children
            .range((Excluded(current.clone()), Unbounded))
            .next()
            .map(|pair| &pair.0);
        if above.is_some_and(|key| *key <= current.0) {
            return None;
        }
        Some(OrderKey::between(Some(&current.0), above))
    }

    /// 마지막 직계 자식 뒤에 삽입할 순서 키. 전체 형제 목록을 복사하지 않습니다.
    pub fn next_child_order_key(&self, parent: StableId) -> OrderKey {
        let last = self
            .children
            .get(&parent)
            .and_then(|children| children.last());
        OrderKey::between(last.map(|(key, _)| key), None)
    }

    /// 부모의 직계 자식 중 같은 OrderKey가 있는지 확인합니다.
    pub fn has_child_order_key(&self, parent: StableId, key: &OrderKey) -> bool {
        self.children.get(&parent).is_some_and(|children| {
            children
                .range((key.clone(), StableId::NIL)..)
                .next()
                .is_some_and(|(first, _)| first == key)
        })
    }

    /// 문서·페이지·View·node·path element·modifier의 영속 ID 공간에서 중복을 검사합니다.
    pub fn contains_persistent_id(&self, id: StableId) -> bool {
        self.contains(id) || self.non_node_ids.contains_key(&id)
    }

    /// node를 추가합니다. 부모(있다면)가 먼저 있어야 하고 id는 유일해야 합니다.
    /// 문서 수준 불변식(root·순서·참조 등)은 저장 전 validator(VI.10.1)가 검사합니다.
    pub fn insert_node(&mut self, record: NodeRecord) -> Result<RuntimeEntityId, ModelError> {
        if record.id == StableId::NIL {
            return Err(ModelError::NilNodeId);
        }
        if self.contains(record.id) {
            return Err(ModelError::DuplicateNode { id: record.id });
        }
        let parent = match record.parent {
            None => None,
            Some(parent) => Some(self.ids.runtime_for(parent).ok_or(
                ModelError::MissingParent {
                    id: record.id,
                    parent,
                },
            )?),
        };
        let kind = record.kind();
        let child_key = record
            .parent
            .map(|parent| (parent, (record.order_key.clone(), record.id)));
        let handle = self.columns.insert(NodeFields {
            stable_id: record.id,
            kind,
            parent,
            order_key: record.order_key,
            visible: record.visible,
            locked: record.locked,
            display_name: record.display_name,
        });
        if self.ids.insert(record.id, handle).is_err() {
            self.columns.remove(handle);
            return Err(ModelError::DuplicateNode { id: record.id });
        }
        if let Some((parent, key)) = child_key {
            self.children.entry(parent).or_default().insert(key);
        }
        if let NodePayload::Path(path) = &record.payload {
            for id in path.element_ids() {
                *self.non_node_ids.entry(id).or_default() += 1;
            }
        }
        self.payloads.insert(record.id, record.payload);
        self.sync_references(record.id);
        Ok(handle)
    }

    /// 자식이 없는 node를 지우고 그 레코드를 반환합니다. modifier stack도 함께 지웁니다.
    /// 다른 node가 이 node를 참조하는지는 command 단계의 정책입니다(VI.2.5).
    ///
    /// 자식 확인은 column의 자식 수([`NodeColumns::child_count`], O(1))로 합니다 — 전체 column을
    /// 훑으면 subtree 삭제·되돌리기가 O(subtree × N)이 됩니다(posthoc CMD-DELETE-QUADRATIC).
    pub fn remove_leaf(&mut self, id: StableId) -> Result<NodeRecord, ModelError> {
        let record = self.record(id).ok_or(ModelError::UnknownNode { id })?;
        let has_children = self
            .ids
            .runtime_for(id)
            .and_then(|handle| self.columns.child_count(handle))
            .is_some_and(|count| count > 0);
        if has_children {
            return Err(ModelError::HasChildren { id });
        }
        let handle = self
            .ids
            .remove_by_stable(id)
            .ok_or(ModelError::UnknownNode { id })?;
        self.columns.remove(handle);
        if let Some(parent) = record.parent {
            let children = self.children.get_mut(&parent).expect("registered parent");
            children.remove(&(record.order_key.clone(), id));
            if children.is_empty() {
                self.children.remove(&parent);
            }
        }
        if let Some(NodePayload::Path(path)) = self.payloads.remove(&id) {
            for element in path.element_ids() {
                remove_non_node_id(&mut self.non_node_ids, element);
            }
        }
        if let Some(stack) = self.modifiers.remove(&id) {
            for entry in stack.entries() {
                remove_non_node_id(&mut self.non_node_ids, entry.id.stable_id());
            }
        }
        self.references.remove_all_from(id);
        Ok(record)
    }

    /// payload를 교체합니다. node 종류는 바꿀 수 없습니다.
    pub fn set_payload(&mut self, id: StableId, payload: NodePayload) -> Result<(), ModelError> {
        let current = self
            .payloads
            .get_mut(&id)
            .ok_or(ModelError::UnknownNode { id })?;
        if current.kind() != payload.kind() {
            return Err(ModelError::PayloadKindChange { id });
        }
        if let NodePayload::Path(path) = current {
            for element in path.element_ids() {
                remove_non_node_id(&mut self.non_node_ids, element);
            }
        }
        if let NodePayload::Path(path) = &payload {
            for element in path.element_ids() {
                *self.non_node_ids.entry(element).or_default() += 1;
            }
        }
        *current = payload;
        self.sync_references(id);
        Ok(())
    }

    /// node의 표시·잠금 필드를 바꾸고 이전 (표시, 잠금)을 반환합니다.
    pub fn replace_flags(
        &mut self,
        id: StableId,
        visible: bool,
        locked: bool,
    ) -> Result<(bool, bool), ModelError> {
        let handle = self.runtime_id(id).ok_or(ModelError::UnknownNode { id })?;
        self.columns
            .replace_flags(handle, visible, locked)
            .ok_or(ModelError::Inconsistent {
                id,
                reason: "registry 핸들이 살아 있지 않음",
            })
    }

    /// 표시 이름을 바꿉니다.
    pub fn set_display_name(&mut self, id: StableId, name: String) -> Result<(), ModelError> {
        let handle = self
            .ids
            .runtime_for(id)
            .ok_or(ModelError::UnknownNode { id })?;
        if self.columns.set_display_name(handle, name) {
            Ok(())
        } else {
            Err(ModelError::Inconsistent {
                id,
                reason: "registry 핸들이 살아 있지 않음",
            })
        }
    }

    /// node의 modifier stack을 설정합니다. 소유 node가 있어야 하고 Fragment는 modifier를
    /// 가질 수 없습니다(VI.9.6). 빈 stack은 stack 제거와 같습니다.
    pub fn set_modifier_stack(&mut self, stack: ModifierStack) -> Result<(), ModelError> {
        let owner = stack.node;
        let kind = self
            .payloads
            .get(&owner)
            .map(NodePayload::kind)
            .ok_or(ModelError::UnknownNode { id: owner })?;
        for entry in stack.entries() {
            validate_modifier_owner(kind, entry.kind)
                .map_err(|error| ModelError::Modifier { owner, error })?;
        }
        if let Some(previous) = self.modifiers.remove(&owner) {
            for entry in previous.entries() {
                remove_non_node_id(&mut self.non_node_ids, entry.id.stable_id());
            }
        }
        if !stack.entries().is_empty() {
            for entry in stack.entries() {
                *self.non_node_ids.entry(entry.id.stable_id()).or_default() += 1;
            }
            self.modifiers.insert(owner, stack);
        }
        self.sync_references(owner);
        Ok(())
    }

    /// node 하나의 영속 레코드(부모는 StableId).
    pub fn record(&self, id: StableId) -> Option<NodeRecord> {
        let handle = self.ids.runtime_for(id)?;
        let fields = self.columns.get(handle)?;
        let parent = match fields.parent {
            None => None,
            Some(parent) => Some(self.ids.stable_for(parent)?),
        };
        Some(NodeRecord {
            id,
            parent,
            order_key: fields.order_key,
            visible: fields.visible,
            locked: fields.locked,
            display_name: fields.display_name,
            payload: self.payloads.get(&id)?.clone(),
        })
    }

    /// 영속 레코드에서 런타임 모델을 만듭니다(VI.10.3).
    ///
    /// 1. 전체 validator(VI.10.1)를 먼저 실행해 위반이 있으면 모델을 만들지 않습니다.
    /// 2. View 정의 순서로 각 root부터 pre-order(형제는 OrderKey, StableId 순)로 node를 넣어
    ///    부모가 항상 먼저 할당되게 합니다 — 새 runtime 핸들, ID registry, 부모·자식 순서가
    ///    입력 레코드 순서와 무관하게 결정론적으로 재구축됩니다.
    /// 3. modifier stack을 소유 node에 붙입니다.
    ///
    /// 유효한 문서의 미해결 참조 진단을 함께 반환합니다.
    pub fn from_records(
        records: DocumentRecords,
    ) -> Result<(DocumentModel, DocumentDiagnostics), LoadModelError> {
        let diagnostics = validate_document(&records).map_err(LoadModelError::Invalid)?;
        let DocumentRecords {
            definition,
            nodes,
            modifier_stacks,
            layout_records,
            node_guides,
            view_variants,
            bindings,
        } = records;
        let roots: Vec<StableId> = definition
            .pages
            .iter()
            .flat_map(|p| p.views.iter().map(|v| v.root_frame))
            .collect();
        let mut model = DocumentModel::new(definition);

        let mut by_id: BTreeMap<StableId, NodeRecord> = BTreeMap::new();
        let mut children: BTreeMap<StableId, Vec<NodeRecord>> = BTreeMap::new();
        for node in nodes {
            match node.parent {
                Some(parent) => children.entry(parent).or_default().push(node),
                None => {
                    by_id.insert(node.id, node);
                }
            }
        }
        for kids in children.values_mut() {
            kids.sort_by(|a, b| (&a.order_key, a.id).cmp(&(&b.order_key, b.id)));
        }
        for root in roots {
            let Some(record) = by_id.remove(&root) else {
                continue;
            };
            let mut stack: Vec<NodeRecord> = vec![record];
            while let Some(record) = stack.pop() {
                let id = record.id;
                model.insert_node(record).map_err(LoadModelError::Model)?;
                if let Some(kids) = children.remove(&id) {
                    stack.extend(kids.into_iter().rev());
                }
            }
        }
        if let Some((id, _)) = by_id.into_iter().next() {
            return Err(LoadModelError::Model(ModelError::Inconsistent {
                id,
                reason: "View root가 아닌 부모 없는 node",
            }));
        }
        if let Some((parent, _)) = children.into_iter().next() {
            return Err(LoadModelError::Model(ModelError::Inconsistent {
                id: parent,
                reason: "root에서 닿지 않는 자식",
            }));
        }
        for stack in modifier_stacks {
            model
                .set_modifier_stack(stack)
                .map_err(LoadModelError::Model)?;
        }
        for record in layout_records {
            model
                .set_layout_record(record)
                .map_err(LoadModelError::Model)?;
        }
        for record in node_guides {
            model
                .set_node_guides(record)
                .map_err(LoadModelError::Model)?;
        }
        for variants in view_variants {
            model
                .set_view_variants(variants)
                .map_err(LoadModelError::Model)?;
        }
        for binding in bindings {
            model.set_binding(binding).map_err(LoadModelError::Model)?;
        }
        Ok((model, diagnostics))
    }

    /// 전체 영속 레코드를 만듭니다(VI.10.2). runtime 핸들은 StableId로 바뀌어 결과에
    /// 남지 않으며, 결과는 canonical 순서(node·stack 모두 StableId 순)입니다.
    pub fn to_records(&self) -> Result<DocumentRecords, ModelError> {
        let mut records = DocumentRecords::new(self.definition.clone());
        for handle in self.columns.iter_live() {
            let id = self
                .ids
                .stable_for(handle)
                .ok_or(ModelError::Inconsistent {
                    id: StableId::NIL,
                    reason: "registry에 없는 live 핸들",
                })?;
            let record = self.record(id).ok_or(ModelError::Inconsistent {
                id,
                reason: "부모 핸들 또는 payload가 없음",
            })?;
            records.nodes.push(record);
        }
        records.modifier_stacks = self.modifiers.values().cloned().collect();
        records.layout_records = self
            .layouts
            .values()
            .filter(|record| self.payloads.contains_key(&record.node))
            .cloned()
            .collect();
        records.node_guides = self.all_node_guides().cloned().collect();
        records.view_variants = self
            .view_variants
            .iter()
            .filter(|(view, _)| self.definition.view_position(**view).is_some())
            .map(|(_, model)| model.clone())
            .collect();
        records.bindings = self.all_bindings().cloned().collect();
        records.sort_canonical();
        Ok(records)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::definitions::{PageDefinition, ViewDefinition};
    use crate::fragment::FragmentPayload;
    use crate::frame::FramePayload;
    use crate::modifier::{ModifierId, ModifierKind};
    use crate::node_kind::NodeKind;
    use crate::text::TextPayload;

    fn sid(n: u64) -> StableId {
        StableId::new_v7(n, 0, n)
    }

    fn definition() -> DocumentDefinition {
        let mut definition = DocumentDefinition::new(sid(1), String::new());
        let mut page = PageDefinition::new(sid(2), String::new());
        page.add_view(ViewDefinition::new(sid(3), String::new(), sid(10)))
            .unwrap();
        definition.add_page(page).unwrap();
        definition
    }

    fn record(id: u64, parent: Option<u64>, key: u8, payload: NodePayload) -> NodeRecord {
        NodeRecord {
            id: sid(id),
            parent: parent.map(sid),
            order_key: OrderKey::from_bytes(vec![key]).unwrap(),
            visible: true,
            locked: false,
            display_name: format!("n{id}"),
            payload,
        }
    }

    fn frame() -> NodePayload {
        NodePayload::Frame(FramePayload::default())
    }

    #[test]
    fn reference_edges_follow_payload_stack_and_owner_lifetime() {
        use crate::modifier::ModifierPayload;
        use stellar_core_types::reference::NodeRef;

        let clip = |id| {
            NodePayload::Frame(FramePayload {
                clipping: Clipping::Path(NodeRef::new(id)),
                ..FramePayload::default()
            })
        };
        let owner = sid(11);
        let first = sid(50);
        let second = sid(51);
        let mut model = DocumentModel::new(definition());
        model.insert_node(record(10, None, 1, frame())).unwrap();
        model
            .insert_node(record(11, Some(10), 1, clip(first)))
            .unwrap();
        let mut stack = ModifierStack::new(owner);
        let modifier = ModifierId::new(sid(20));
        stack.push_back(modifier, ModifierKind::Mask).unwrap();
        stack
            .set_payload(
                modifier,
                ModifierPayload::Mask {
                    source: NodeRef::new(first),
                },
            )
            .unwrap();
        stack.set_enabled(modifier, false).unwrap();
        model.set_modifier_stack(stack).unwrap();
        assert_eq!(model.references().edge_count(), 1);
        model.set_payload(owner, clip(second)).unwrap();
        assert_eq!(model.references().outbound(owner), vec![first, second]);
        let (loaded, _) = DocumentModel::from_records(model.to_records().unwrap()).unwrap();
        assert_eq!(loaded.references(), model.references());
        model.set_modifier_stack(ModifierStack::new(owner)).unwrap();
        assert!(!model.references().has_inbound(first));
        assert_eq!(model.references().inbound(second), vec![owner]);
        assert!(model
            .set_payload(owner, NodePayload::Fragment(FragmentPayload))
            .is_err());
        assert_eq!(model.references().inbound(second), vec![owner]);
        model.remove_leaf(owner).unwrap();
        model
            .insert_node(record(11, Some(10), 1, clip(StableId::NIL)))
            .unwrap();
        assert_eq!(model.references().edge_count(), 0);
    }

    #[test]
    fn to_records_replaces_parent_handles_with_stable_ids() {
        let mut model = DocumentModel::new(definition());
        model.insert_node(record(10, None, 0x10, frame())).unwrap();
        model
            .insert_node(record(12, Some(10), 0x20, frame()))
            .unwrap();
        model
            .insert_node(record(
                11,
                Some(10),
                0x10,
                NodePayload::Text(TextPayload::empty(0)),
            ))
            .unwrap();
        let records = model.to_records().unwrap();
        let ids: Vec<StableId> = records.nodes.iter().map(|n| n.id).collect();
        assert_eq!(ids, vec![sid(10), sid(11), sid(12)], "canonical 순서");
        assert_eq!(records.nodes[0].parent, None);
        assert_eq!(records.nodes[1].parent, Some(sid(10)));
        assert_eq!(records.nodes[1].kind(), NodeKind::Text);
        assert_eq!(model.children_in_order(sid(10)), vec![sid(11), sid(12)]);
        assert_eq!(
            model.stable_id(model.runtime_id(sid(12)).unwrap()),
            Some(sid(12))
        );
    }

    #[test]
    fn runtime_history_does_not_change_records() {
        // 같은 의미 문서를 다른 삽입 순서·삭제 이력으로 만들면 runtime 핸들은 다르지만
        // 레코드는 같습니다.
        let mut a = DocumentModel::new(definition());
        a.insert_node(record(10, None, 0x10, frame())).unwrap();
        a.insert_node(record(11, Some(10), 0x10, frame())).unwrap();
        a.insert_node(record(12, Some(10), 0x20, frame())).unwrap();

        let mut b = DocumentModel::new(definition());
        for _ in 0..5 {
            b.insert_node(record(99, None, 0x10, frame())).unwrap();
            b.remove_leaf(sid(99)).unwrap();
        }
        b.insert_node(record(10, None, 0x10, frame())).unwrap();
        b.insert_node(record(12, Some(10), 0x20, frame())).unwrap();
        b.insert_node(record(11, Some(10), 0x10, frame())).unwrap();

        assert_ne!(a.runtime_id(sid(10)), b.runtime_id(sid(10)), "핸들은 다름");
        assert_eq!(a.to_records().unwrap(), b.to_records().unwrap());
    }

    #[test]
    fn insert_and_remove_errors() {
        let mut model = DocumentModel::new(definition());
        assert_eq!(
            model.insert_node(record(11, Some(10), 0x10, frame())),
            Err(ModelError::MissingParent {
                id: sid(11),
                parent: sid(10)
            })
        );
        model.insert_node(record(10, None, 0x10, frame())).unwrap();
        assert_eq!(
            model.insert_node(record(10, None, 0x20, frame())),
            Err(ModelError::DuplicateNode { id: sid(10) })
        );
        let mut nil = record(10, None, 0x10, frame());
        nil.id = StableId::NIL;
        assert_eq!(model.insert_node(nil), Err(ModelError::NilNodeId));
        model
            .insert_node(record(11, Some(10), 0x10, frame()))
            .unwrap();
        assert_eq!(
            model.remove_leaf(sid(10)),
            Err(ModelError::HasChildren { id: sid(10) })
        );
        assert_eq!(model.remove_leaf(sid(11)).unwrap().id, sid(11));
        assert_eq!(
            model.remove_leaf(sid(11)),
            Err(ModelError::UnknownNode { id: sid(11) })
        );
        assert_eq!(
            model.set_payload(sid(10), NodePayload::Fragment(FragmentPayload)),
            Err(ModelError::PayloadKindChange { id: sid(10) })
        );
        model.set_display_name(sid(10), "새 이름".into()).unwrap();
        assert_eq!(model.record(sid(10)).unwrap().display_name, "새 이름");
    }

    #[test]
    fn modifier_stack_rules() {
        let mut model = DocumentModel::new(definition());
        model.insert_node(record(10, None, 0x10, frame())).unwrap();
        model
            .insert_node(record(
                11,
                Some(10),
                0x10,
                NodePayload::Fragment(FragmentPayload),
            ))
            .unwrap();
        // Fragment modifier 거부(VI.9.6).
        let mut stack = ModifierStack::new(sid(11));
        stack
            .push_back(ModifierId::new(sid(50)), ModifierKind::Opacity)
            .unwrap();
        assert_eq!(
            model.set_modifier_stack(stack),
            Err(ModelError::Modifier {
                owner: sid(11),
                error: ModifierError::FragmentOwner {
                    kind: ModifierKind::Opacity
                }
            })
        );
        // Frame은 허용, 빈 stack은 제거.
        let mut stack = ModifierStack::new(sid(10));
        stack
            .push_back(ModifierId::new(sid(51)), ModifierKind::Blur)
            .unwrap();
        model.set_modifier_stack(stack).unwrap();
        assert!(model.modifier_stack(sid(10)).is_some());
        assert_eq!(model.to_records().unwrap().modifier_stacks.len(), 1);
        model
            .set_modifier_stack(ModifierStack::new(sid(10)))
            .unwrap();
        assert!(model.modifier_stack(sid(10)).is_none());
        assert_eq!(
            model.set_modifier_stack(ModifierStack::new(sid(77))),
            Err(ModelError::UnknownNode { id: sid(77) })
        );
    }

    #[test]
    fn from_records_rebuilds_registry_and_child_order() {
        // VI.10.3: ID registry와 parent order 재구축.
        let mut model = DocumentModel::new(definition());
        model.insert_node(record(10, None, 0x10, frame())).unwrap();
        model
            .insert_node(record(13, Some(10), 0x30, frame()))
            .unwrap();
        model
            .insert_node(record(11, Some(10), 0x10, frame()))
            .unwrap();
        model
            .insert_node(record(
                12,
                Some(13),
                0x20,
                NodePayload::Fragment(FragmentPayload),
            ))
            .unwrap();
        let mut stack = ModifierStack::new(sid(11));
        stack
            .push_back(ModifierId::new(sid(60)), ModifierKind::Opacity)
            .unwrap();
        model.set_modifier_stack(stack).unwrap();
        let records = model.to_records().unwrap();

        // 입력 레코드 순서를 뒤집어도 같은 결과.
        let mut reversed = records.clone();
        reversed.nodes.reverse();
        let (loaded, diagnostics) = DocumentModel::from_records(reversed).unwrap();
        assert!(diagnostics.unresolved.is_empty());
        assert_eq!(loaded.to_records().unwrap(), records);
        assert_eq!(loaded.node_count(), 4);
        for id in [10, 11, 12, 13] {
            let handle = loaded.runtime_id(sid(id)).expect("registry 재구축");
            assert_eq!(loaded.stable_id(handle), Some(sid(id)));
        }
        assert_eq!(loaded.children_in_order(sid(10)), vec![sid(11), sid(13)]);
        assert_eq!(loaded.children_in_order(sid(13)), vec![sid(12)]);
        assert!(loaded.modifier_stack(sid(11)).is_some());
    }

    #[test]
    fn from_records_rejects_invalid_documents() {
        let mut model = DocumentModel::new(definition());
        model.insert_node(record(10, None, 0x10, frame())).unwrap();
        model
            .insert_node(record(11, Some(10), 0x10, frame()))
            .unwrap();
        let mut records = model.to_records().unwrap();
        records.nodes[1].order_key = records.nodes[0].order_key.clone();
        records.nodes.push(record(12, Some(10), 0x10, frame()));
        match DocumentModel::from_records(records) {
            Err(LoadModelError::Invalid(err)) => assert_eq!(err.violations.len(), 1),
            other => panic!("검증 실패여야 함: {other:?}"),
        }
    }
}
