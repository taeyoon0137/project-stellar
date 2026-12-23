//! 외부에서 바뀐 문서 원본을 command 하나로 반영합니다 (UX.4.1, ADR-0079).
//!
//! 다른 프로세스(`stellar apply`, 편집기, Git checkout)가 디스크의 문서를 바꾸면, 창은 새 원본을 다시 읽어
//! [`ApplyExternalSnapshot`] **하나**로 적용합니다. Undo 한 번이 외부 변경 전체를 되돌립니다.
//!
//! - 전체 snapshot을 담지 않습니다. 현재 문서와 새 원본의 **레코드 변경 집합**([`RecordChange`] 목록)만
//!   담습니다. 각 변경은 이전 값과 새 값을 함께 가지므로 역은 두 값을 바꾼 같은 command입니다(역집합이
//!   Undo).
//! - 레코드 단위는 문서 모델이 소유하는 것입니다: 문서 이름, 페이지, View, node, modifier stack, node의 명시
//!   layout record(ADR-0086), 문서 Text style resource 표, 문서 Component Context(ADR-0099, 한 단위), Frame의 가이드·
//!   레이아웃 그리드 기록과 View의 변수·Variant model(ADR-0126, 각각 기록 하나가 한 단위), node 속성 Binding(ADR-0162,
//!   binding 하나가 한 단위). 레코드는
//!   StableId로만 짝지으며 이름·geometry 유사도는 쓰지 않습니다(semantic diff XIV.3.3과 같은 식별 규칙). 컴포넌트
//!   정의·token은 문서 모델 밖(project library)이라 이 command의 대상이 아닙니다(ADR-0079 결정 2).
//! - Context는 레코드 밖 거울이라 [`ApplyExternalSnapshot::between_with_context`]가 외부 원본의 영속 Context
//!   (`ContextSet::live`)를 따로 받습니다. 변경의 이전 값은 모델 거울 전체(삭제한 provider의 provision 포함)라 Undo가
//!   그 거울을 그대로 되살립니다(ADR-0114 결정 1).
//! - 검증: 각 변경의 이전 값이 현재 문서와 같아야 하고(낡은 변경 집합 거부), 적용 결과가 전체 validator
//!   (VI.10.1)에서 새 위반을 만들지 않아야 합니다.
//! - 출처: [`ApplyExternalSnapshot::ORIGIN`]([`CommandOrigin::System`])입니다. 외부 출처는 command 종류
//!   자체가 나타내고, Undo 메뉴 이름은 [`CommandKind::action_name`](crate::kind::CommandKind::action_name)
//!   ("외부 변경 반영")이 정합니다.
//!
//! 적용 순서: 지울 node와 부모·순서·종류가 바뀌는 node를 (현재 자손과 함께) 자손부터 떼어 내고, 문서 정의를
//! 한 번에 바꾼 뒤, 새 tree의 부모부터 다시 넣고, 제자리 변경(표시·잠금·이름·payload)과 modifier stack,
//! layout record, Context를 적용합니다.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use stellar_core_types::ids::StableId;
use stellar_core_types::property::PropertyPath;
use stellar_core_types::revision::DocumentRevision;
use stellar_document::binding_record::BindingRecord;
use stellar_document::context::set::ContextSet;
use stellar_document::definitions::{DocumentDefinition, PageDefinition, ViewDefinition};
use stellar_document::guides::NodeGuides;
use stellar_document::layout_record::LayoutRecord;
use stellar_document::model::DocumentModel;
use stellar_document::modifier::ModifierStack;
use stellar_document::modifier_metadata::InvalidationSet;
use stellar_document::record_codec::{decode_node_record, encode_node_record};
use stellar_document::records::{DocumentRecords, NodePayload, NodeRecord};
use stellar_document::text_styles::DocumentTextStyles;
use stellar_document::view_variant::commands::ViewVariantModel;

use crate::change::node_keys;
use crate::codec::{CommandCodecError, Reader, Writer};
use crate::command::{Command, CommandError};
use crate::edit::EditContext;
use crate::id::{CommandId, CommandOrigin};
use crate::page_view::ensure_valid_result;
use crate::transaction::CommandTransaction;
use crate::tree::ChildIndex;

/// 페이지의 문서 안 위치와 이름.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageSlot {
    /// 표시 순 위치.
    pub index: u32,
    /// 표시 이름.
    pub name: String,
}

/// View의 소속 페이지·위치·이름·root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewSlot {
    /// 소속 페이지.
    pub page: StableId,
    /// 페이지 안 표시 순 위치.
    pub index: u32,
    /// 표시 이름.
    pub name: String,
    /// root Frame node.
    pub root_frame: StableId,
}

/// 레코드 하나의 변경(이전 값 → 새 값). `None`은 그 시점에 레코드가 없음을 뜻합니다.
///
/// 변경 집합은 외부 반영 한 번에 한 번 만들고 대부분 node 변경이라, 작은 variant를 위해 node 레코드를
/// box로 감싸지 않습니다.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum RecordChange {
    /// 문서 표시 이름.
    DocumentName {
        /// 이전 이름.
        before: String,
        /// 새 이름.
        after: String,
    },
    /// 페이지 추가·삭제·위치·이름 변경.
    Page {
        /// 페이지 id.
        id: StableId,
        /// 이전 값.
        before: Option<PageSlot>,
        /// 새 값.
        after: Option<PageSlot>,
    },
    /// View 추가·삭제·위치·이름·root 변경.
    View {
        /// View id.
        id: StableId,
        /// 이전 값.
        before: Option<ViewSlot>,
        /// 새 값.
        after: Option<ViewSlot>,
    },
    /// node 레코드 추가·삭제·교체.
    Node {
        /// node id.
        id: StableId,
        /// 이전 레코드.
        before: Option<NodeRecord>,
        /// 새 레코드.
        after: Option<NodeRecord>,
    },
    /// node의 modifier stack 교체(빈 stack은 `None`).
    ModifierStack {
        /// 소유 node.
        node: StableId,
        /// 이전 stack.
        before: Option<ModifierStack>,
        /// 새 stack.
        after: Option<ModifierStack>,
    },
    /// node의 명시 layout record 교체(빈 record는 `None`, ADR-0086).
    Layout {
        /// 소유 node.
        node: StableId,
        /// 이전 record.
        before: Option<LayoutRecord>,
        /// 새 record.
        after: Option<LayoutRecord>,
    },
    /// 문서 Text style resource 표 교체.
    TextStyles {
        /// 이전 표.
        before: Box<DocumentTextStyles>,
        /// 새 표.
        after: Box<DocumentTextStyles>,
    },
    /// 문서 Component Context 교체(ADR-0099·ADR-0114). 이전 값은 모델 거울 전체입니다.
    Context {
        /// 이전 Context.
        before: Box<ContextSet>,
        /// 새 Context.
        after: Box<ContextSet>,
    },
    /// Frame의 가이드·레이아웃 그리드 기록 교체(빈 기록은 `None`, ADR-0126).
    Guides {
        /// 소유 Frame.
        node: StableId,
        /// 이전 기록.
        before: Option<NodeGuides>,
        /// 새 기록.
        after: Option<NodeGuides>,
    },
    /// View의 변수·Variant model 교체(빈 model은 `None`, ADR-0126).
    ViewVariants {
        /// View.
        view: StableId,
        /// 이전 model.
        before: Option<Box<ViewVariantModel>>,
        /// 새 model.
        after: Option<Box<ViewVariantModel>>,
    },
    /// node 속성 Binding 하나의 추가·교체·삭제(ADR-0162).
    Binding {
        /// binding.
        id: StableId,
        /// 이전 record.
        before: Option<Box<BindingRecord>>,
        /// 새 record.
        after: Option<Box<BindingRecord>>,
    },
}

impl RecordChange {
    /// 이전 값과 새 값을 바꾼 변경(역).
    pub fn inverse(&self) -> RecordChange {
        match self.clone() {
            RecordChange::DocumentName { before, after } => RecordChange::DocumentName {
                before: after,
                after: before,
            },
            RecordChange::Page { id, before, after } => RecordChange::Page {
                id,
                before: after,
                after: before,
            },
            RecordChange::View { id, before, after } => RecordChange::View {
                id,
                before: after,
                after: before,
            },
            RecordChange::Node { id, before, after } => RecordChange::Node {
                id,
                before: after,
                after: before,
            },
            RecordChange::ModifierStack {
                node,
                before,
                after,
            } => RecordChange::ModifierStack {
                node,
                before: after,
                after: before,
            },
            RecordChange::Layout {
                node,
                before,
                after,
            } => RecordChange::Layout {
                node,
                before: after,
                after: before,
            },
            RecordChange::TextStyles { before, after } => RecordChange::TextStyles {
                before: after,
                after: before,
            },
            RecordChange::Context { before, after } => RecordChange::Context {
                before: after,
                after: before,
            },
            RecordChange::Guides {
                node,
                before,
                after,
            } => RecordChange::Guides {
                node,
                before: after,
                after: before,
            },
            RecordChange::ViewVariants {
                view,
                before,
                after,
            } => RecordChange::ViewVariants {
                view,
                before: after,
                after: before,
            },
            RecordChange::Binding { id, before, after } => RecordChange::Binding {
                id,
                before: after,
                after: before,
            },
        }
    }

    /// 변경 대상 key(같은 대상의 중복 변경 검사용).
    fn target(&self) -> (u8, StableId) {
        match self {
            RecordChange::DocumentName { .. } => (TAG_DOCUMENT_NAME, StableId::NIL),
            RecordChange::Page { id, .. } => (TAG_PAGE, *id),
            RecordChange::View { id, .. } => (TAG_VIEW, *id),
            RecordChange::Node { id, .. } => (TAG_NODE, *id),
            RecordChange::ModifierStack { node, .. } => (TAG_STACK, *node),
            RecordChange::Layout { node, .. } => (TAG_LAYOUT, *node),
            RecordChange::TextStyles { .. } => (TAG_TEXT_STYLES, StableId::NIL),
            RecordChange::Context { .. } => (TAG_CONTEXT, StableId::NIL),
            RecordChange::Guides { node, .. } => (TAG_GUIDES, *node),
            RecordChange::ViewVariants { view, .. } => (TAG_VIEW_VARIANTS, *view),
            RecordChange::Binding { id, .. } => (TAG_BINDING, *id),
        }
    }
}

// 변경 tag. 저장 계약이라 바꾸거나 재사용하지 않습니다.
const TAG_DOCUMENT_NAME: u8 = 1;
const TAG_PAGE: u8 = 2;
const TAG_VIEW: u8 = 3;
const TAG_NODE: u8 = 4;
const TAG_STACK: u8 = 5;
const TAG_TEXT_STYLES: u8 = 6;
/// command codec version 4(ADR-0086 개정).
const TAG_LAYOUT: u8 = 7;
/// command codec version 6(ADR-0114).
const TAG_CONTEXT: u8 = 8;
/// command codec version 7(ADR-0126).
const TAG_GUIDES: u8 = 9;
/// command codec version 7(ADR-0126).
const TAG_VIEW_VARIANTS: u8 = 10;
/// command codec version 10(ADR-0162).
const TAG_BINDING: u8 = 11;

/// 외부에서 바뀐 문서 원본을 반영하는 command.
#[derive(Debug, Clone, PartialEq)]
pub struct ApplyExternalSnapshot {
    /// 레코드 변경 집합(대상마다 하나).
    pub changes: Vec<RecordChange>,
}

fn page_slots(definition: &DocumentDefinition) -> BTreeMap<StableId, PageSlot> {
    definition
        .pages
        .iter()
        .enumerate()
        .map(|(index, page)| {
            (
                page.id,
                PageSlot {
                    index: index as u32,
                    name: page.display_name().to_string(),
                },
            )
        })
        .collect()
}

fn view_slots(definition: &DocumentDefinition) -> BTreeMap<StableId, ViewSlot> {
    let mut out = BTreeMap::new();
    for page in &definition.pages {
        for (index, view) in page.views.iter().enumerate() {
            out.insert(
                view.id,
                ViewSlot {
                    page: page.id,
                    index: index as u32,
                    name: view.display_name().to_string(),
                    root_frame: view.root_frame,
                },
            );
        }
    }
    out
}

fn diff_maps<T: Clone + PartialEq>(
    before: &BTreeMap<StableId, T>,
    after: &BTreeMap<StableId, T>,
    mut push: impl FnMut(StableId, Option<T>, Option<T>),
) {
    let ids: BTreeSet<StableId> = before.keys().chain(after.keys()).copied().collect();
    for id in ids {
        let (old, new) = (before.get(&id), after.get(&id));
        if old != new {
            push(id, old.cloned(), new.cloned());
        }
    }
}

/// Context 교체가 바꾼 key·provision·requirement·Slot 공개 목록 항목마다 무효화를 보고합니다(key는 key 경로,
/// provision은 이전·새 provider의 값 경로, 목록 항목은 소유자의 key 경로).
fn report_context_changes(ctx: &mut EditContext<'_>, before: &ContextSet, after: &ContextSet) {
    use crate::context::{CONTEXT_INVALIDATION, CONTEXT_KEY_PATH};
    let keys: BTreeSet<StableId> = before.keys().chain(after.keys()).map(|k| k.id()).collect();
    for key in keys {
        if before.key(key) != after.key(key) {
            ctx.changes().property(
                key,
                PropertyPath::with_keys(key, vec![CONTEXT_KEY_PATH]),
                CONTEXT_INVALIDATION,
            );
        }
    }
    let provisions: BTreeSet<StableId> = before
        .provisions()
        .chain(after.provisions())
        .map(|p| p.id())
        .collect();
    for id in provisions {
        let (old, new) = (before.provision(id), after.provision(id));
        if old == new {
            continue;
        }
        for provision in old.into_iter().chain(new) {
            ctx.changes().property(
                provision.provider(),
                provision.value_path(),
                CONTEXT_INVALIDATION,
            );
        }
    }
    let members = |set: &ContextSet| -> BTreeSet<(StableId, StableId)> {
        set.all_requirements()
            .chain(set.all_slot_keys())
            .flat_map(|(owner, keys)| keys.iter().map(move |key| (owner, *key)))
            .collect()
    };
    for (owner, key) in members(before).symmetric_difference(&members(after)) {
        ctx.changes().property(
            *owner,
            PropertyPath::with_keys(*owner, vec![CONTEXT_KEY_PATH])
                .with_key_segment(&key.to_string()),
            CONTEXT_INVALIDATION,
        );
    }
}

fn stale() -> CommandError {
    CommandError::InvalidRequest {
        reason: "외부 변경의 이전 값이 현재 문서와 다릅니다",
    }
}

fn malformed_definition() -> CommandError {
    CommandError::InvalidRequest {
        reason: "외부 변경 결과의 페이지·View 위치가 연속되지 않습니다",
    }
}

impl ApplyExternalSnapshot {
    /// 이 command를 담는 transaction의 출처(ADR-0079).
    pub const ORIGIN: CommandOrigin = CommandOrigin::System;

    /// 현재 문서 `model`과 새 원본 레코드 `incoming`의 레코드 변경 집합을 계산합니다. 같은 문서여야 합니다.
    /// 바뀐 것이 없으면 빈 command입니다([`ApplyExternalSnapshot::is_empty`]).
    ///
    /// Context는 비교하지 않습니다(현재 Context 그대로). 외부 원본 전체를 반영하는 제품 경로는
    /// [`ApplyExternalSnapshot::between_with_context`]나 [`ApplyExternalSnapshot::between_models`]를 씁니다.
    pub fn between(
        model: &DocumentModel,
        incoming: &DocumentRecords,
    ) -> Result<ApplyExternalSnapshot, CommandError> {
        ApplyExternalSnapshot::between_records(model, incoming)
    }

    /// 현재 문서와 외부 원본 문서 모델(레코드 + 영속 Context)의 변경 집합입니다.
    pub fn between_models(
        model: &DocumentModel,
        incoming: &DocumentModel,
    ) -> Result<ApplyExternalSnapshot, CommandError> {
        ApplyExternalSnapshot::between_with_context(
            model,
            &incoming.to_records()?,
            &incoming.context().live(incoming),
        )
    }

    /// 레코드 변경 집합에 Context 변경을 더합니다. `context`는 외부 원본의 영속 Context(`ContextSet::live` 결과)이고,
    /// 현재 모델의 영속 Context와 다를 때만 변경 하나(이전 값 = 모델 거울 전체)를 더합니다(ADR-0114 결정 1).
    pub fn between_with_context(
        model: &DocumentModel,
        incoming: &DocumentRecords,
        context: &ContextSet,
    ) -> Result<ApplyExternalSnapshot, CommandError> {
        let mut command = ApplyExternalSnapshot::between_records(model, incoming)?;
        if model.context().live(model) != *context {
            command.changes.push(RecordChange::Context {
                before: Box::new(model.context().clone()),
                after: Box::new(context.clone()),
            });
        }
        Ok(command)
    }

    fn between_records(
        model: &DocumentModel,
        incoming: &DocumentRecords,
    ) -> Result<ApplyExternalSnapshot, CommandError> {
        let current = model.definition();
        let next = &incoming.definition;
        if current.id != next.id {
            return Err(CommandError::InvalidRequest {
                reason: "외부 원본이 다른 문서입니다",
            });
        }
        let mut changes = Vec::new();
        if current.display_name() != next.display_name() {
            changes.push(RecordChange::DocumentName {
                before: current.display_name().to_string(),
                after: next.display_name().to_string(),
            });
        }
        diff_maps(
            &page_slots(current),
            &page_slots(next),
            |id, before, after| changes.push(RecordChange::Page { id, before, after }),
        );
        diff_maps(
            &view_slots(current),
            &view_slots(next),
            |id, before, after| changes.push(RecordChange::View { id, before, after }),
        );
        let records = model.to_records()?;
        let by_id = |nodes: &[NodeRecord]| -> BTreeMap<StableId, NodeRecord> {
            nodes.iter().map(|n| (n.id, n.clone())).collect()
        };
        diff_maps(
            &by_id(&records.nodes),
            &by_id(&incoming.nodes),
            |id, before, after| changes.push(RecordChange::Node { id, before, after }),
        );
        let stacks = |stacks: &[ModifierStack]| -> BTreeMap<StableId, ModifierStack> {
            stacks
                .iter()
                .filter(|s| !s.entries().is_empty())
                .map(|s| (s.node, s.clone()))
                .collect()
        };
        diff_maps(
            &stacks(&records.modifier_stacks),
            &stacks(&incoming.modifier_stacks),
            |node, before, after| {
                changes.push(RecordChange::ModifierStack {
                    node,
                    before,
                    after,
                })
            },
        );
        let layouts = |records: &[LayoutRecord]| -> BTreeMap<StableId, LayoutRecord> {
            records
                .iter()
                .filter(|r| !r.is_empty())
                .map(|r| (r.node, r.clone()))
                .collect()
        };
        diff_maps(
            &layouts(&records.layout_records),
            &layouts(&incoming.layout_records),
            |node, before, after| {
                changes.push(RecordChange::Layout {
                    node,
                    before,
                    after,
                })
            },
        );
        let guides = |records: &[NodeGuides]| -> BTreeMap<StableId, NodeGuides> {
            records
                .iter()
                .filter(|r| !r.is_empty())
                .map(|r| (r.owner(), r.clone()))
                .collect()
        };
        diff_maps(
            &guides(&records.node_guides),
            &guides(&incoming.node_guides),
            |node, before, after| {
                changes.push(RecordChange::Guides {
                    node,
                    before,
                    after,
                })
            },
        );
        let variants = |models: &[ViewVariantModel]| -> BTreeMap<StableId, Box<ViewVariantModel>> {
            models
                .iter()
                .filter(|m| !stellar_document::view_variables::is_empty_model(m))
                .map(|m| (m.variables().view(), Box::new(m.clone())))
                .collect()
        };
        diff_maps(
            &variants(&records.view_variants),
            &variants(&incoming.view_variants),
            |view, before, after| {
                changes.push(RecordChange::ViewVariants {
                    view,
                    before,
                    after,
                })
            },
        );
        let bindings = |records: &[BindingRecord]| -> BTreeMap<StableId, Box<BindingRecord>> {
            records
                .iter()
                .map(|b| (b.id, Box::new(b.clone())))
                .collect()
        };
        diff_maps(
            &bindings(&records.bindings),
            &bindings(&incoming.bindings),
            |id, before, after| changes.push(RecordChange::Binding { id, before, after }),
        );
        if current.text_styles != next.text_styles {
            changes.push(RecordChange::TextStyles {
                before: Box::new(current.text_styles.clone()),
                after: Box::new(next.text_styles.clone()),
            });
        }
        Ok(ApplyExternalSnapshot { changes })
    }

    /// 바뀐 것이 없는지.
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// 이 command 하나를 담은 transaction(출처 [`ApplyExternalSnapshot::ORIGIN`]).
    pub fn into_transaction(self, id: CommandId, base: DocumentRevision) -> CommandTransaction {
        CommandTransaction::new(id, Self::ORIGIN)
            .with_command(base, Command::ApplyExternalSnapshot(self))
    }

    fn definition_changed(&self) -> bool {
        self.changes.iter().any(|change| {
            matches!(
                change,
                RecordChange::DocumentName { .. }
                    | RecordChange::Page { .. }
                    | RecordChange::View { .. }
                    | RecordChange::TextStyles { .. }
            )
        })
    }

    /// 현재 정의에 정의 변경을 적용한 결과. 이전 값이 현재와 다르거나 위치가 연속되지 않으면 오류입니다.
    fn next_definition(
        &self,
        current: &DocumentDefinition,
    ) -> Result<DocumentDefinition, CommandError> {
        let mut pages = page_slots(current);
        let mut views = view_slots(current);
        let mut name = current.display_name().to_string();
        let mut text_styles = current.text_styles.clone();
        for change in &self.changes {
            match change {
                RecordChange::DocumentName { before, after } => {
                    if *before != name {
                        return Err(stale());
                    }
                    name = after.clone();
                }
                RecordChange::Page { id, before, after } => {
                    if pages.get(id) != before.as_ref() {
                        return Err(stale());
                    }
                    match after {
                        Some(slot) => pages.insert(*id, slot.clone()),
                        None => pages.remove(id),
                    };
                }
                RecordChange::View { id, before, after } => {
                    if views.get(id) != before.as_ref() {
                        return Err(stale());
                    }
                    match after {
                        Some(slot) => views.insert(*id, slot.clone()),
                        None => views.remove(id),
                    };
                }
                RecordChange::TextStyles { before, after } => {
                    if **before != text_styles {
                        return Err(stale());
                    }
                    text_styles = (**after).clone();
                }
                RecordChange::Node { .. }
                | RecordChange::ModifierStack { .. }
                | RecordChange::Layout { .. }
                | RecordChange::Context { .. }
                | RecordChange::Guides { .. }
                | RecordChange::ViewVariants { .. }
                | RecordChange::Binding { .. } => {}
            }
        }
        let mut ordered: Vec<(u32, StableId, String)> = pages
            .into_iter()
            .map(|(id, slot)| (slot.index, id, slot.name))
            .collect();
        ordered.sort();
        let mut definition = DocumentDefinition::new(current.id, name);
        definition.text_styles = text_styles;
        for (position, (index, id, page_name)) in ordered.into_iter().enumerate() {
            if index as usize != position {
                return Err(malformed_definition());
            }
            definition
                .add_page(PageDefinition::new(id, page_name))
                .map_err(|_| malformed_definition())?;
        }
        let mut placed: Vec<(StableId, u32, StableId, ViewSlot)> = views
            .into_iter()
            .map(|(id, slot)| (slot.page, slot.index, id, slot))
            .collect();
        placed.sort_by_key(|a| (a.0, a.1, a.2));
        for (page, index, id, slot) in placed {
            let page = definition.page_mut(page).ok_or_else(malformed_definition)?;
            if index as usize != page.views.len() {
                return Err(malformed_definition());
            }
            page.add_view(ViewDefinition::new(id, slot.name, slot.root_frame))
                .map_err(|_| malformed_definition())?;
        }
        Ok(definition)
    }

    fn check_shape(&self) -> Result<(), CommandError> {
        if self.changes.is_empty() {
            return Err(CommandError::InvalidRequest {
                reason: "외부 변경 집합이 비어 있습니다",
            });
        }
        let mut targets = BTreeSet::new();
        for change in &self.changes {
            if !targets.insert(change.target()) {
                return Err(CommandError::InvalidRequest {
                    reason: "외부 변경 집합에 같은 대상이 두 번 있습니다",
                });
            }
            let consistent = match change {
                RecordChange::Node { id, before, after } => {
                    before.as_ref().is_none_or(|r| r.id == *id)
                        && after.as_ref().is_none_or(|r| r.id == *id)
                        && (before.is_some() || after.is_some())
                }
                RecordChange::ModifierStack {
                    node,
                    before,
                    after,
                } => {
                    let ok = |s: &Option<ModifierStack>| {
                        s.as_ref()
                            .is_none_or(|s| s.node == *node && !s.entries().is_empty())
                    };
                    ok(before) && ok(after) && (before.is_some() || after.is_some())
                }
                RecordChange::Layout {
                    node,
                    before,
                    after,
                } => {
                    let ok = |r: &Option<LayoutRecord>| {
                        r.as_ref().is_none_or(|r| r.node == *node && !r.is_empty())
                    };
                    ok(before) && ok(after) && (before.is_some() || after.is_some())
                }
                RecordChange::Guides {
                    node,
                    before,
                    after,
                } => {
                    let ok = |r: &Option<NodeGuides>| {
                        r.as_ref()
                            .is_none_or(|r| r.owner() == *node && !r.is_empty())
                    };
                    ok(before) && ok(after) && (before.is_some() || after.is_some())
                }
                RecordChange::ViewVariants {
                    view,
                    before,
                    after,
                } => {
                    let ok = |m: &Option<Box<ViewVariantModel>>| {
                        m.as_ref().is_none_or(|m| {
                            m.variables().view() == *view
                                && !stellar_document::view_variables::is_empty_model(m)
                        })
                    };
                    ok(before) && ok(after) && (before.is_some() || after.is_some())
                }
                RecordChange::Binding { id, before, after } => {
                    let ok =
                        |b: &Option<Box<BindingRecord>>| b.as_ref().is_none_or(|b| b.id == *id);
                    ok(before) && ok(after) && (before.is_some() || after.is_some())
                }
                RecordChange::Page { before, after, .. } => before.is_some() || after.is_some(),
                RecordChange::View { before, after, .. } => before.is_some() || after.is_some(),
                RecordChange::DocumentName { .. }
                | RecordChange::TextStyles { .. }
                | RecordChange::Context { .. } => true,
            };
            if !consistent {
                return Err(CommandError::InvalidRequest {
                    reason: "외부 변경 항목의 형식이 맞지 않습니다",
                });
            }
        }
        Ok(())
    }

    /// 형식과 이전 값 일치만 확인하고 결과 정의를 돌려줍니다(전체 결과 검사 없음).
    fn check_preconditions(
        &self,
        model: &DocumentModel,
    ) -> Result<DocumentDefinition, CommandError> {
        self.check_shape()?;
        let definition = self.next_definition(model.definition())?;
        for change in &self.changes {
            let current = match change {
                RecordChange::Node { id, before, .. } => model.record(*id) == *before,
                RecordChange::ModifierStack { node, before, .. } => {
                    model.modifier_stack(*node) == before.as_ref()
                }
                RecordChange::Layout { node, before, .. } => {
                    model.layout_record(*node) == before.as_ref()
                }
                RecordChange::Context { before, .. } => model.context() == before.as_ref(),
                RecordChange::Guides { node, before, .. } => {
                    model.node_guides(*node) == before.as_ref()
                }
                RecordChange::ViewVariants { view, before, .. } => {
                    model.view_variants(*view) == before.as_deref()
                }
                RecordChange::Binding { id, before, .. } => model.binding(*id) == before.as_deref(),
                _ => true,
            };
            if !current {
                return Err(stale());
            }
        }
        Ok(definition)
    }

    pub(crate) fn validate(&self, model: &DocumentModel) -> Result<(), CommandError> {
        let definition = self.check_preconditions(model)?;
        ensure_valid_result(model, |records| {
            records.definition = definition;
            let mut nodes: BTreeMap<StableId, NodeRecord> =
                records.nodes.drain(..).map(|n| (n.id, n)).collect();
            let mut stacks: BTreeMap<StableId, ModifierStack> = records
                .modifier_stacks
                .drain(..)
                .map(|s| (s.node, s))
                .collect();
            let mut layouts: BTreeMap<StableId, LayoutRecord> = records
                .layout_records
                .drain(..)
                .map(|r| (r.node, r))
                .collect();
            let mut guides: BTreeMap<StableId, NodeGuides> = records
                .node_guides
                .drain(..)
                .map(|r| (r.owner(), r))
                .collect();
            let mut variants: BTreeMap<StableId, ViewVariantModel> = records
                .view_variants
                .drain(..)
                .map(|m| (m.variables().view(), m))
                .collect();
            let mut bindings: BTreeMap<StableId, BindingRecord> =
                records.bindings.drain(..).map(|b| (b.id, b)).collect();
            for change in &self.changes {
                match change {
                    RecordChange::Node { id, after, .. } => match after {
                        Some(record) => {
                            nodes.insert(*id, record.clone());
                        }
                        None => {
                            nodes.remove(id);
                        }
                    },
                    RecordChange::ModifierStack { node, after, .. } => match after {
                        Some(stack) => {
                            stacks.insert(*node, stack.clone());
                        }
                        None => {
                            stacks.remove(node);
                        }
                    },
                    RecordChange::Layout { node, after, .. } => match after {
                        Some(record) => {
                            layouts.insert(*node, record.clone());
                        }
                        None => {
                            layouts.remove(node);
                        }
                    },
                    RecordChange::Guides { node, after, .. } => match after {
                        Some(record) => {
                            guides.insert(*node, record.clone());
                        }
                        None => {
                            guides.remove(node);
                        }
                    },
                    RecordChange::ViewVariants { view, after, .. } => match after {
                        Some(model) => {
                            variants.insert(*view, (**model).clone());
                        }
                        None => {
                            variants.remove(view);
                        }
                    },
                    RecordChange::Binding { id, after, .. } => match after {
                        Some(binding) => {
                            bindings.insert(*id, (**binding).clone());
                        }
                        None => {
                            bindings.remove(id);
                        }
                    },
                    _ => {}
                }
            }
            // 지운 node의 stack이 남으면 validator가 소유자 없는 stack으로 거부합니다.
            records.nodes = nodes.into_values().collect();
            records.modifier_stacks = stacks.into_values().collect();
            // 지운 node의 record가 남으면 validator가 소유자 없는 record로 거부합니다.
            records.layout_records = layouts.into_values().collect();
            // 지운 Frame의 가이드·지운 View의 model이 남으면 validator가 거부합니다(ADR-0126).
            records.node_guides = guides.into_values().collect();
            records.view_variants = variants.into_values().collect();
            // target node를 지운 binding이 남으면 validator가 거부합니다(ADR-0162).
            records.bindings = bindings.into_values().collect();
            Ok(())
        })
    }

    pub(crate) fn invert(&self) -> ApplyExternalSnapshot {
        ApplyExternalSnapshot {
            changes: self.changes.iter().map(RecordChange::inverse).collect(),
        }
    }

    pub(crate) fn apply(&self, ctx: &mut EditContext<'_>) -> Result<(), CommandError> {
        // 실행기가 apply 전에 validate(전체 결과 검사 포함)를 부르므로 여기서는 이전 값만 다시 봅니다.
        self.check_preconditions(ctx.model())?;
        let mut node_after: BTreeMap<StableId, Option<&NodeRecord>> = BTreeMap::new();
        let mut stack_after: BTreeMap<StableId, Option<&ModifierStack>> = BTreeMap::new();
        let mut layout_after: BTreeMap<StableId, Option<&LayoutRecord>> = BTreeMap::new();
        let mut guides_after: BTreeMap<StableId, Option<&NodeGuides>> = BTreeMap::new();
        for change in &self.changes {
            match change {
                RecordChange::Node { id, after, .. } => {
                    node_after.insert(*id, after.as_ref());
                }
                RecordChange::ModifierStack { node, after, .. } => {
                    stack_after.insert(*node, after.as_ref());
                }
                RecordChange::Layout { node, after, .. } => {
                    layout_after.insert(*node, after.as_ref());
                }
                RecordChange::Guides { node, after, .. } => {
                    guides_after.insert(*node, after.as_ref());
                }
                _ => {}
            }
        }

        // 1. 떼어 낼 node: 지우거나 부모·순서·종류가 바뀌는 node와 그 현재 자손.
        let index = ChildIndex::build(ctx.model());
        let mut detach: BTreeSet<StableId> = BTreeSet::new();
        let mut order: Vec<StableId> = Vec::new();
        for (id, after) in &node_after {
            let Some(current) = ctx.model().record(*id) else {
                continue;
            };
            let structural = match after {
                None => true,
                Some(next) => {
                    next.parent != current.parent
                        || next.order_key != current.order_key
                        || next.kind() != current.kind()
                }
            };
            if structural && !detach.contains(id) {
                for node in index.subtree(*id) {
                    if detach.insert(node) {
                        order.push(node);
                    }
                }
            }
        }
        // 자손부터 떼어 냅니다(깊은 node 먼저). 깊이가 같으면 순서는 결과에 영향이 없습니다.
        let depth = |id: StableId| crate::tree::depth_of(ctx.model(), id).unwrap_or(0);
        let mut by_depth: Vec<(u32, StableId)> = order.iter().map(|id| (depth(*id), *id)).collect();
        by_depth.sort_by(|a, b| b.cmp(a));
        let mut detached: BTreeMap<StableId, (NodeRecord, Option<ModifierStack>)> = BTreeMap::new();
        for (_, id) in by_depth {
            let removed = ctx.remove_leaf(id)?;
            detached.insert(id, removed);
        }

        // 2. 문서 정의.
        if self.definition_changed() {
            let definition = self.next_definition(ctx.model().definition())?;
            ctx.replace_definition(definition)?;
            for change in &self.changes {
                let (id, key) = match change {
                    RecordChange::DocumentName { .. } => {
                        (ctx.model().document_id(), node_keys::DISPLAY_NAME)
                    }
                    RecordChange::Page { id, .. } | RecordChange::View { id, .. } => {
                        (*id, node_keys::ORDER_KEY)
                    }
                    // Text style 표 변경의 무효화는 끝에서 Text node마다 보고합니다.
                    _ => continue,
                };
                ctx.changes().property(
                    id,
                    PropertyPath::with_keys(id, vec![key]),
                    InvalidationSet::EMPTY,
                );
            }
        }

        // 3. 새 tree의 부모부터 넣습니다: 떼어 낸 node 중 남는 것 + 새 node.
        let mut pending: BTreeMap<StableId, NodeRecord> = BTreeMap::new();
        for (id, (record, _)) in &detached {
            match node_after.get(id) {
                Some(None) => {}
                Some(Some(next)) => {
                    pending.insert(*id, (*next).clone());
                }
                None => {
                    pending.insert(*id, record.clone());
                }
            }
        }
        for (id, after) in &node_after {
            if let Some(next) = after {
                if !ctx.model().contains(*id) && !detached.contains_key(id) {
                    pending.insert(*id, (*next).clone());
                }
            }
        }
        let mut children: BTreeMap<StableId, Vec<StableId>> = BTreeMap::new();
        let mut queue: VecDeque<StableId> = VecDeque::new();
        for (id, record) in &pending {
            match record.parent {
                Some(parent) if pending.contains_key(&parent) => {
                    children.entry(parent).or_default().push(*id)
                }
                _ => queue.push_back(*id),
            }
        }
        let mut inserted: Vec<StableId> = Vec::with_capacity(pending.len());
        let mut inserted_set: BTreeSet<StableId> = BTreeSet::new();
        while let Some(id) = queue.pop_front() {
            let record = pending
                .remove(&id)
                .ok_or(CommandError::UnknownNode { id })?;
            ctx.insert_node(record)?;
            inserted.push(id);
            inserted_set.insert(id);
            if let Some(next) = children.remove(&id) {
                queue.extend(next);
            }
        }
        if !pending.is_empty() {
            return Err(CommandError::InvalidRequest {
                reason: "외부 변경 결과의 node tree에 순환이 있습니다",
            });
        }
        for id in &inserted {
            match detached.get(id) {
                Some(_) => ctx.changes().structure(*id),
                None => ctx.changes().inserted(*id),
            }
            let stack = match stack_after.get(id) {
                Some(after) => after.cloned(),
                None => detached.get(id).and_then(|(_, stack)| stack.clone()),
            };
            if let Some(stack) = stack {
                ctx.set_modifier_stack(stack)?;
            }
        }
        for id in detached.keys() {
            if matches!(node_after.get(id), Some(None)) {
                ctx.changes().removed(*id);
            }
        }

        // 4. 제자리 변경(떼어 내지 않은 node).
        for (id, after) in &node_after {
            if let Some(next) = after {
                if !detached.contains_key(id) && !inserted_set.contains(id) {
                    ctx.replace_record((*next).clone())?;
                    ctx.changes().structure(*id);
                }
            }
        }

        // 5. 떼어 내지 않은 node의 modifier stack.
        for (node, after) in &stack_after {
            if detached.contains_key(node) || inserted_set.contains(node) {
                continue;
            }
            let stack = after.cloned().unwrap_or_else(|| ModifierStack::new(*node));
            ctx.set_modifier_stack(stack)?;
            ctx.changes().structure(*node);
        }

        // 6. layout record. 떼어 냈다 다시 넣은 node는 모델이 StableId로 들고 있던 record를 그대로 되찾습니다
        //    (ADR-0086 결정 5). 새로 넣은 node에 이 session에서 지운 같은 id의 record가 남아 있으면, 외부 원본에
        //    없는 값이므로 지웁니다. 변경 집합에 있는 record는 그 값으로 바꿉니다. 지운 node의 record는 모델에만
        //    남고 영속 레코드에는 나오지 않습니다.
        for id in &inserted {
            if !detached.contains_key(id)
                && !layout_after.contains_key(id)
                && ctx.model().layout_record(*id).is_some()
            {
                ctx.set_layout_record(LayoutRecord::new(*id))?;
            }
        }
        for (node, after) in &layout_after {
            if !ctx.model().contains(*node) {
                // validate가 소유자 없는 record를 거부하므로 여기 오는 변경의 새 값은 언제나 `None`입니다.
                continue;
            }
            let record = after.cloned().unwrap_or_else(|| LayoutRecord::new(*node));
            ctx.set_layout_record(record)?;
            ctx.changes().structure(*node);
        }

        // 6b. 가이드·레이아웃 그리드(ADR-0126). layout record와 같은 규칙입니다: 다시 넣은 node는 모델이 들고 있던 기록을
        //     되찾고, 새로 넣은 node에 남은 같은 id 기록은 외부 원본에 없으므로 지우며, 변경 집합의 기록은 그 값으로 바꿉니다.
        for id in &inserted {
            if !detached.contains_key(id)
                && !guides_after.contains_key(id)
                && ctx.model().node_guides(*id).is_some()
            {
                ctx.set_node_guides(NodeGuides::new(*id))?;
            }
        }
        for (node, after) in &guides_after {
            if !ctx.model().contains(*node) {
                continue;
            }
            let record = after.cloned().unwrap_or_else(|| NodeGuides::new(*node));
            ctx.set_node_guides(record)?;
            ctx.changes().property(
                *node,
                PropertyPath::with_keys(*node, vec![crate::guides::GUIDE_PATH]),
                InvalidationSet::EMPTY,
            );
        }
        // 6c. View 변수·Variant(ADR-0126). 정의 변경 뒤라 새 View에도 둘 수 있습니다. 지운 View의 변경은 새 값이 언제나
        //     `None`이고(validate), 모델에는 이전 값이 남아 있어도 영속 레코드에 나오지 않습니다.
        for change in &self.changes {
            if let RecordChange::ViewVariants { view, after, .. } = change {
                if ctx.model().definition().view_position(*view).is_none() {
                    continue;
                }
                let model = after
                    .as_deref()
                    .cloned()
                    .unwrap_or_else(|| ViewVariantModel::new(*view));
                ctx.set_view_variants(model)?;
                ctx.changes().property(
                    *view,
                    PropertyPath::with_keys(*view, vec![crate::guides::VIEW_VARIABLE_PATH]),
                    InvalidationSet::EMPTY,
                );
            }
        }

        // 6d. Binding(ADR-0162). 가이드와 같은 규칙입니다: 새로 넣은 node에 이 session에서 지운 같은 id의 binding이 모델에
        //     남아 있으면 외부 원본에 없는 값이므로 지우고, 변경 집합의 binding은 그 값으로 바꿉니다.
        let changed: BTreeSet<StableId> = self
            .changes
            .iter()
            .filter_map(|change| match change {
                RecordChange::Binding { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
        for id in &inserted {
            if detached.contains_key(id) {
                continue;
            }
            let lingering: Vec<StableId> = ctx
                .model()
                .node_bindings(*id)
                .map(|binding| binding.id)
                .filter(|binding| !changed.contains(binding))
                .collect();
            for binding in lingering {
                ctx.remove_binding(binding)?;
            }
        }
        // 모델은 같은 target 속성에 살아 있는 binding을 둘 두지 않으므로(`set_binding`), 바뀌는 binding의 현재 record를
        // 모두 먼저 지운 뒤 새 값을 넣습니다. 그래야 같은 속성의 binding을 다른 id의 binding으로 바꾼 변경(과 그 undo)이
        // id 순서와 관계없이 반영됩니다. 결과의 target 유일성은 validate가 이미 확인했습니다.
        let mut touched: BTreeSet<StableId> = BTreeSet::new();
        for change in &self.changes {
            if let RecordChange::Binding { id, .. } = change {
                if let Some(previous) = ctx.remove_binding(*id)? {
                    touched.insert(previous.node());
                }
            }
        }
        for change in &self.changes {
            if let RecordChange::Binding {
                after: Some(binding),
                ..
            } = change
            {
                touched.insert(binding.node());
                ctx.set_binding((**binding).clone())?;
            }
        }
        for node in touched {
            if ctx.model().contains(node) {
                ctx.changes()
                    .property(node, PropertyPath::new(node), InvalidationSet::EMPTY);
            }
        }

        // 7. 문서 Text style 표(글꼴 등록·문자·문단 style)가 바뀌면 모든 Text node의 layout·그리기가
        //    달라질 수 있으므로 Text node마다 구조 무효화를 보고합니다(외부 반영은 드문 동작이라 O(N) 허용).
        if self
            .changes
            .iter()
            .any(|change| matches!(change, RecordChange::TextStyles { .. }))
        {
            for id in crate::tree::node_ids(ctx.model()) {
                if matches!(ctx.model().payload(id), Some(NodePayload::Text(_))) {
                    ctx.changes().structure(id);
                }
            }
        }

        // 8. Context. 바뀐 key·provision·requirement·Slot 공개 목록마다 Context 편집 command와 같은 무효화를
        //    보고합니다.
        for change in &self.changes {
            if let RecordChange::Context { before, after } = change {
                ctx.replace_context((**after).clone())?;
                report_context_changes(ctx, before, after);
            }
        }
        Ok(())
    }

    pub(crate) fn encode_into(&self, out: &mut Writer) {
        fn opt<T>(out: &mut Writer, value: &Option<T>, write: impl FnOnce(&mut Writer, &T)) {
            match value {
                None => out.u8(0),
                Some(value) => {
                    out.u8(1);
                    write(out, value);
                }
            }
        }
        let page = |out: &mut Writer, slot: &PageSlot| {
            out.u32(slot.index);
            out.str(&slot.name);
        };
        let view = |out: &mut Writer, slot: &ViewSlot| {
            out.id(slot.page);
            out.u32(slot.index);
            out.str(&slot.name);
            out.id(slot.root_frame);
        };
        let node = |out: &mut Writer, record: &NodeRecord| out.bytes(&encode_node_record(record));
        let stack = |out: &mut Writer, stack: &ModifierStack| out.bytes(&stack.encode());
        let layout = |out: &mut Writer, record: &LayoutRecord| out.bytes(&record.encode());
        let guides = |out: &mut Writer, record: &NodeGuides| out.bytes(&record.encode());
        let variants = |out: &mut Writer, model: &&ViewVariantModel| out.bytes(&model.encode());
        let binding = |out: &mut Writer, record: &&BindingRecord| out.bytes(&record.encode());
        out.len(self.changes.len());
        for change in &self.changes {
            match change {
                RecordChange::DocumentName { before, after } => {
                    out.u8(TAG_DOCUMENT_NAME);
                    out.str(before);
                    out.str(after);
                }
                RecordChange::Page { id, before, after } => {
                    out.u8(TAG_PAGE);
                    out.id(*id);
                    opt(out, before, page);
                    opt(out, after, page);
                }
                RecordChange::View { id, before, after } => {
                    out.u8(TAG_VIEW);
                    out.id(*id);
                    opt(out, before, view);
                    opt(out, after, view);
                }
                RecordChange::Node { id, before, after } => {
                    out.u8(TAG_NODE);
                    out.id(*id);
                    opt(out, before, node);
                    opt(out, after, node);
                }
                RecordChange::ModifierStack {
                    node: owner,
                    before,
                    after,
                } => {
                    out.u8(TAG_STACK);
                    out.id(*owner);
                    opt(out, before, stack);
                    opt(out, after, stack);
                }
                RecordChange::Layout {
                    node: owner,
                    before,
                    after,
                } => {
                    out.u8(TAG_LAYOUT);
                    out.id(*owner);
                    opt(out, before, layout);
                    opt(out, after, layout);
                }
                RecordChange::TextStyles { before, after } => {
                    out.u8(TAG_TEXT_STYLES);
                    out.bytes(&before.encode());
                    out.bytes(&after.encode());
                }
                RecordChange::Context { before, after } => {
                    out.u8(TAG_CONTEXT);
                    out.bytes(&before.encode());
                    out.bytes(&after.encode());
                }
                RecordChange::Guides {
                    node: owner,
                    before,
                    after,
                } => {
                    out.u8(TAG_GUIDES);
                    out.id(*owner);
                    opt(out, before, guides);
                    opt(out, after, guides);
                }
                RecordChange::ViewVariants {
                    view: owner,
                    before,
                    after,
                } => {
                    out.u8(TAG_VIEW_VARIANTS);
                    out.id(*owner);
                    opt(out, &before.as_deref(), variants);
                    opt(out, &after.as_deref(), variants);
                }
                RecordChange::Binding { id, before, after } => {
                    out.u8(TAG_BINDING);
                    out.id(*id);
                    opt(out, &before.as_deref(), binding);
                    opt(out, &after.as_deref(), binding);
                }
            }
        }
    }

    pub(crate) fn decode_from(
        input: &mut Reader<'_>,
    ) -> Result<ApplyExternalSnapshot, CommandCodecError> {
        fn opt<T>(
            input: &mut Reader<'_>,
            read: impl FnOnce(&mut Reader<'_>) -> Result<T, CommandCodecError>,
        ) -> Result<Option<T>, CommandCodecError> {
            if input.bool()? {
                read(input).map(Some)
            } else {
                Ok(None)
            }
        }
        fn page(input: &mut Reader<'_>) -> Result<PageSlot, CommandCodecError> {
            Ok(PageSlot {
                index: input.u32()?,
                name: input.string()?,
            })
        }
        fn view(input: &mut Reader<'_>) -> Result<ViewSlot, CommandCodecError> {
            Ok(ViewSlot {
                page: input.id()?,
                index: input.u32()?,
                name: input.string()?,
                root_frame: input.id()?,
            })
        }
        fn node(input: &mut Reader<'_>) -> Result<NodeRecord, CommandCodecError> {
            decode_node_record(input.bytes()?).map_err(|_| CommandCodecError::Malformed {
                reason: "잘못된 node 레코드",
            })
        }
        fn stack(input: &mut Reader<'_>) -> Result<ModifierStack, CommandCodecError> {
            ModifierStack::decode(input.bytes()?).map_err(|_| CommandCodecError::Malformed {
                reason: "잘못된 modifier stack",
            })
        }
        fn layout(input: &mut Reader<'_>) -> Result<LayoutRecord, CommandCodecError> {
            LayoutRecord::decode(input.bytes()?).map_err(|_| CommandCodecError::Malformed {
                reason: "잘못된 layout record",
            })
        }
        fn styles(input: &mut Reader<'_>) -> Result<Box<DocumentTextStyles>, CommandCodecError> {
            DocumentTextStyles::decode(input.bytes()?)
                .map(Box::new)
                .map_err(|_| CommandCodecError::Malformed {
                    reason: "잘못된 Text style 표",
                })
        }
        fn context(input: &mut Reader<'_>) -> Result<Box<ContextSet>, CommandCodecError> {
            ContextSet::decode(input.bytes()?)
                .map(Box::new)
                .map_err(|_| CommandCodecError::Malformed {
                    reason: "잘못된 Context",
                })
        }
        fn binding(input: &mut Reader<'_>) -> Result<Box<BindingRecord>, CommandCodecError> {
            BindingRecord::decode(input.bytes()?)
                .map(Box::new)
                .map_err(|_| CommandCodecError::Malformed {
                    reason: "잘못된 Binding record",
                })
        }
        fn guides(input: &mut Reader<'_>) -> Result<NodeGuides, CommandCodecError> {
            NodeGuides::decode(input.bytes()?).map_err(|_| CommandCodecError::Malformed {
                reason: "잘못된 가이드 기록",
            })
        }
        fn variants(input: &mut Reader<'_>) -> Result<Box<ViewVariantModel>, CommandCodecError> {
            ViewVariantModel::decode(input.bytes()?)
                .map(Box::new)
                .map_err(|_| CommandCodecError::Malformed {
                    reason: "잘못된 View 변수 model",
                })
        }
        let count = input.len()?;
        let mut changes = Vec::with_capacity(count);
        for _ in 0..count {
            changes.push(match input.u8()? {
                TAG_DOCUMENT_NAME => RecordChange::DocumentName {
                    before: input.string()?,
                    after: input.string()?,
                },
                TAG_PAGE => RecordChange::Page {
                    id: input.id()?,
                    before: opt(input, page)?,
                    after: opt(input, page)?,
                },
                TAG_VIEW => RecordChange::View {
                    id: input.id()?,
                    before: opt(input, view)?,
                    after: opt(input, view)?,
                },
                TAG_NODE => RecordChange::Node {
                    id: input.id()?,
                    before: opt(input, node)?,
                    after: opt(input, node)?,
                },
                TAG_STACK => RecordChange::ModifierStack {
                    node: input.id()?,
                    before: opt(input, stack)?,
                    after: opt(input, stack)?,
                },
                TAG_LAYOUT => RecordChange::Layout {
                    node: input.id()?,
                    before: opt(input, layout)?,
                    after: opt(input, layout)?,
                },
                TAG_TEXT_STYLES => RecordChange::TextStyles {
                    before: styles(input)?,
                    after: styles(input)?,
                },
                TAG_CONTEXT => RecordChange::Context {
                    before: context(input)?,
                    after: context(input)?,
                },
                TAG_GUIDES => RecordChange::Guides {
                    node: input.id()?,
                    before: opt(input, guides)?,
                    after: opt(input, guides)?,
                },
                TAG_VIEW_VARIANTS => RecordChange::ViewVariants {
                    view: input.id()?,
                    before: opt(input, variants)?,
                    after: opt(input, variants)?,
                },
                TAG_BINDING => RecordChange::Binding {
                    id: input.id()?,
                    before: opt(input, binding)?,
                    after: opt(input, binding)?,
                },
                _ => {
                    return Err(CommandCodecError::Malformed {
                        reason: "알 수 없는 외부 변경 tag",
                    })
                }
            });
        }
        Ok(ApplyExternalSnapshot { changes })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::test_fixtures::{definition, frame, sid, small_model};
    use crate::id::CommandId;
    use crate::state::DocumentState;
    use stellar_core_types::order_key::OrderKey;
    use stellar_document::modifier::{ModifierEntry, ModifierId, ModifierKind, ModifierPayload};
    use stellar_document::test_support::semantic_snapshot::model_snapshot_json;
    use stellar_document::validate::validate_document;

    fn snapshot(model: &DocumentModel) -> String {
        model_snapshot_json(model).unwrap()
    }

    /// 다른 프로세스가 쓴 새 원본: 이름·삭제·이동·추가·modifier·페이지/View 변경을 섞습니다.
    fn external_version() -> DocumentRecords {
        let mut records = small_model().to_records().unwrap();
        // 페이지·View 이름 변경, 새 View.
        let mut def = definition();
        def.rename("외부 문서".into());
        def.pages[0].rename("페이지".into());
        def.pages[0].views[0].rename("홈".into());
        def.pages[0]
            .add_view(ViewDefinition::new(sid(30), "새 View".into(), sid(31)))
            .unwrap();
        records.definition = def;
        // 12 삭제, 13을 11 아래에서 root 아래로 이동, 11 이름 변경, 새 View root 31과 자식 32.
        records.nodes.retain(|n| n.id != sid(12));
        for node in &mut records.nodes {
            if node.id == sid(13) {
                node.parent = Some(sid(10));
                node.order_key = OrderKey::from_bytes(vec![0x30]).unwrap();
            }
            if node.id == sid(11) {
                node.display_name = "바뀐 이름".into();
                node.visible = false;
            }
        }
        records.nodes.push(frame(31, None, 0x10));
        records.nodes.push(frame(32, Some(31), 0x10));
        let mut stack = ModifierStack::new(sid(11));
        stack
            .insert(ModifierEntry {
                id: ModifierId::new(sid(40)),
                order: OrderKey::between(None, None),
                kind: ModifierKind::Opacity,
                enabled: true,
                payload: ModifierPayload::default_for(ModifierKind::Opacity),
            })
            .unwrap();
        records.modifier_stacks.push(stack);
        records.sort_canonical();
        records
    }

    fn reload(records: &DocumentRecords) -> DocumentModel {
        DocumentModel::from_records(records.clone()).unwrap().0
    }

    #[test]
    fn external_change_is_one_undoable_command() {
        let incoming = external_version();
        validate_document(&incoming).unwrap();
        let mut state = DocumentState::new(small_model());
        let original = snapshot(state.model());
        let command = ApplyExternalSnapshot::between(state.model(), &incoming).unwrap();
        assert!(!command.is_empty());
        // 전체 snapshot이 아니라 바뀐 레코드만 담습니다(10·13 이외의 node 10은 그대로).
        assert!(!command
            .changes
            .iter()
            .any(|c| matches!(c, RecordChange::Node { id, .. } if *id == sid(10))));
        let transaction = command
            .clone()
            .into_transaction(CommandId::from_stable_id(sid(900)), state.revision());
        assert_eq!(transaction.origin, ApplyExternalSnapshot::ORIGIN);
        let applied = state.execute_transaction(&transaction).unwrap();
        assert_eq!(snapshot(state.model()), snapshot(&reload(&incoming)));
        let changes = &applied.changes;
        assert!(changes.removed_nodes().contains(&sid(12)));
        assert!(changes.inserted_nodes().contains(&sid(31)));
        // Undo 한 번(역 transaction)으로 원래 문서.
        state.execute_transaction(&applied.inverse).unwrap();
        assert_eq!(snapshot(state.model()), original);
        // Redo.
        let again = transaction.rebased(state.revision());
        state.execute_transaction(&again).unwrap();
        assert_eq!(snapshot(state.model()), snapshot(&reload(&incoming)));
    }
}
