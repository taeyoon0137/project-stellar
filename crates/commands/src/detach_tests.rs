//! 인스턴스 구조 command fixture (XII.10.34, ADR-0129 결정 4).
#![cfg(test)]

use super::*;
use crate::command::test_fixtures::{frame, sid, small_model};
use crate::state::DocumentState;
use stellar_core_types::reference::ComponentRef;
use stellar_document::component::definition::ComponentSlotId;
use stellar_document::component::instance::{ComponentInstancePayload, SlotOverride};
use stellar_document::text::TextPayload;

fn body() -> ComponentSlotId {
    ComponentSlotId::new(sid(940))
}

fn card_ref() -> ComponentRef {
    ComponentRef::new(sid(900))
}

/// root(10) 아래 Card 인스턴스 30(배치 (200, 100), width 320px)과 그 body slot에 투영한 소유 Text 31.
pub(super) fn modal_state() -> DocumentState {
    let mut model = small_model();
    let mut payload = ComponentInstancePayload::new(card_ref());
    payload.set_slot_override(body(), SlotOverride::new(vec![sid(31)]).unwrap());
    let mut instance = frame(30, Some(10), 0x30);
    instance.display_name = "확인 창".into();
    instance.payload = NodePayload::ComponentInstance(payload);
    model.insert_node(instance).unwrap();
    let mut text = frame(31, Some(30), 0x10);
    text.payload = NodePayload::Text(TextPayload::empty(0));
    model.insert_node(text).unwrap();
    let mut stack = ModifierStack::new(sid(30));
    stack
        .insert(stellar_document::modifier::ModifierEntry {
            id: stellar_document::modifier::ModifierId::new(sid(130)),
            order: OrderKey::between(None, None),
            kind: stellar_document::modifier::ModifierKind::Transform,
            enabled: true,
            payload: stellar_document::modifier::ModifierPayload::Transform(
                Transform2D::new(1., 0., 0., 1., 200., 100.).unwrap(),
            ),
        })
        .unwrap();
    // 합성 효과 modifier(Opacity)는 Detach 뒤에도 Frame에 남습니다.
    stack
        .insert(stellar_document::modifier::ModifierEntry {
            id: stellar_document::modifier::ModifierId::new(sid(131)),
            order: OrderKey::between(stack.entries().last().map(|e| &e.order), None),
            kind: stellar_document::modifier::ModifierKind::Opacity,
            enabled: true,
            payload: stellar_document::modifier::ModifierPayload::default_for(
                stellar_document::modifier::ModifierKind::Opacity,
            ),
        })
        .unwrap();
    model.set_modifier_stack(stack).unwrap();
    let mut layout = LayoutRecord::new(sid(30));
    layout
        .set(LayoutLonghand::Width, LayoutValue::Length(320.))
        .unwrap();
    model.set_layout_record(layout).unwrap();
    DocumentState::new(model)
}
