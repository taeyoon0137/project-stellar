//! Sparse overrides shared by a full layout and the edited boxes in a layout session.

use std::collections::HashMap;

use stellar_commands::change::node_keys;
use stellar_commands::detach::RegistryValues;
use stellar_core_types::ids::StableId;
use stellar_document::component::final_values::{SceneValueIndex, ValueRegistry};
use stellar_document::model::DocumentModel;
use stellar_document::records::NodePayload;

use super::ValueState;

/// Only store changes to inputs read by layout. The converter also needs paint, locks and diagnostics
/// and reads them from the same final value index.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct LayoutValues {
    pub(super) visibility: HashMap<StableId, bool>,
    pub(super) payloads: HashMap<StableId, NodePayload>,
}

impl LayoutValues {
    pub(super) fn new(model: &DocumentModel, values: &ValueState) -> Self {
        let mut resolved = Self::default();
        for &id in values.marks.keys() {
            resolved.refresh(model, &values.index, id);
        }
        resolved
    }

    pub(super) fn payload<'a>(
        &'a self,
        model: &'a DocumentModel,
        id: StableId,
    ) -> Option<&'a NodePayload> {
        self.payloads.get(&id).or_else(|| model.payload(id))
    }

    /// Revisit a node when either its record or its resolved values change, including removal of a binding.
    /// A change in visibility travels separately so the layout session can reuse the existing child order.
    pub(super) fn refresh(
        &mut self,
        model: &DocumentModel,
        index: &SceneValueIndex,
        id: StableId,
    ) -> Option<(StableId, Option<NodePayload>)> {
        let (visible, next) = resolve(model, index, id).unwrap_or_default();
        if let Some(value) = visible {
            self.visibility.insert(id, value);
        } else {
            self.visibility.remove(&id);
        }
        match next {
            Some(payload) if self.payloads.get(&id) == Some(&payload) => None,
            Some(payload) => Some((id, self.payloads.insert(id, payload))),
            None => self.payloads.remove(&id).map(|old| (id, Some(old))),
        }
    }
}

fn resolve(
    model: &DocumentModel,
    index: &SceneValueIndex,
    id: StableId,
) -> Option<(Option<bool>, Option<NodePayload>)> {
    let values = index.node(id)?;
    let stored = model.payload(id)?;
    let mut record = None;
    let mut visible = None;
    for patch in &values.patches {
        if patch.key != node_keys::VISIBLE && !RegistryValues.layout_input(stored, patch.key) {
            continue;
        }
        let input = match &mut record {
            Some(input) => input,
            None => record.insert(model.record(id)?),
        };
        if RegistryValues.write(input, patch.key, &patch.value) && patch.key == node_keys::VISIBLE {
            visible = Some(input.visible);
        }
    }
    let payload = record.map(|r| r.payload).filter(|next| next != stored);
    Some((visible, payload))
}
