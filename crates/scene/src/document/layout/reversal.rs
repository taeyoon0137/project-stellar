//! Bind the layout engine's last reversible batch to its exact document inputs.

use super::*;

#[derive(Debug, Clone)]
pub(super) struct Previous {
    visibility: HashMap<StableId, bool>,
    payloads: Vec<(StableId, Option<NodePayload>)>,
    text_sizes: Vec<(StableId, Option<Size2>)>,
    pub(super) moved: BTreeSet<StableId>,
}

impl Previous {
    pub(super) fn capture(
        layout: &DocumentLayout,
        model: &DocumentModel,
        inputs: &LayoutInputs<'_>,
        delta: LayoutDelta<'_>,
        changes: &ChangeSet,
    ) -> Option<Self> {
        if delta.changed.is_empty()
            || delta.changed.len() > 256
            || !inputs.operands.is_empty()
            || !layout.operands.is_empty()
            || inputs.visibility.len().max(layout.visibility.len()) > 1024
            || !changes.inserted_nodes().is_empty()
            || !changes.removed_nodes().is_empty()
        {
            return None;
        }
        // Only direct frame visibility may change outside the payload delta.
        // A Fragment also changes how descendant display is flattened.
        for &id in layout.visibility.keys().chain(inputs.visibility.keys()) {
            if layout.visibility.get(&id) != inputs.visibility.get(&id)
                && !matches!(model.payload(id), Some(NodePayload::Frame(_)))
            {
                return None;
            }
        }
        if changes
            .changed_nodes()
            .iter()
            .any(|id| layout.visibility.get(id) == inputs.visibility.get(id))
        {
            return None;
        }
        let session = layout.session.as_ref()?;
        let mut text_sizes = Vec::new();
        let mut budget = 65_536usize;
        for (id, old) in delta.changed {
            match model.payload(*id)? {
                NodePayload::Frame(_) => {}
                NodePayload::Text(_) => {
                    if let Some(NodePayload::Text(text)) = old {
                        budget = budget.checked_sub(text.content().len())?;
                        budget = budget.checked_sub(text.style_runs().len().saturating_mul(32))?;
                        budget = budget.checked_sub(text.paragraphs().len().saturating_mul(16))?;
                    }
                    let size = match session.node(*id)?.content {
                        LayoutContent::Intrinsic(content) => {
                            Some(Size2::new(content.width.get(), content.height.get()).ok()?)
                        }
                        // The full string, style resources, constraints and
                        // measurement revision determine all line breaks.
                        LayoutContent::Measured(MeasuredContent::Text(_))
                            if inputs.text_measure.is_some() =>
                        {
                            continue
                        }
                        LayoutContent::None => None,
                        _ => return None,
                    };
                    text_sizes.push((*id, size));
                }
                _ => return None,
            }
        }
        Some(Self {
            visibility: layout.visibility.clone(),
            payloads: delta.changed.to_vec(),
            text_sizes,
            moved: BTreeSet::new(),
        })
    }

    pub(super) fn matches(
        &self,
        inputs: &LayoutInputs<'_>,
        delta: LayoutDelta<'_>,
        texts: &mut TextSizes<'_>,
    ) -> bool {
        self.visibility == *inputs.visibility
            && self.payloads.len() == delta.changed.len()
            && self
                .payloads
                .iter()
                .zip(delta.changed)
                .all(|((id, old), (next, _))| {
                    id == next && old.as_ref() == delta.values.payloads.get(id)
                })
            && self
                .text_sizes
                .iter()
                .all(|(id, prior)| texts(*id) == *prior)
    }
}

impl DocumentLayout {
    pub(super) fn restore_values(
        &mut self,
        previous: &Previous,
        inputs: &LayoutInputs<'_>,
        values: &LayoutValues,
    ) -> Option<BTreeSet<StableId>> {
        let session = self.session.as_mut()?;
        self.last = session.reverse_values(&Measurer(inputs.text_measure, values))?;
        // Positions and sizes changed in exactly the opposite direction.
        // The rect invalidation flags are symmetric. Restore baselines and
        // overflow as well, even on boxes with an unchanged border.
        for &id in session
            .last_arranged()
            .iter()
            .chain(session.last_overflow_changed())
        {
            match session.layout_box(id) {
                Some(rect) => {
                    self.boxes.insert(id, rect);
                }
                None => {
                    self.boxes.remove(&id);
                }
            }
        }
        self.visibility.clone_from(inputs.visibility);
        Some(previous.moved.clone())
    }
}
