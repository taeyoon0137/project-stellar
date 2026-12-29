//! Last reversible batch of scalar edits within independently positioned subtrees.
//! Retain the displaced inputs and outputs, never a second copy of the whole layout.

use super::*;

const MAX_INPUTS: usize = 1024;
const MAX_BOXES: usize = 4096;

#[derive(Debug, Clone)]
pub(super) struct Transition {
    inputs: Vec<(usize, LayoutNode, Prepared, LayoutInputHash)>,
    remeasure: Vec<StableId>,
    hidden: Vec<(usize, Display, LayoutInputHash)>,
    outputs: Vec<(usize, LayoutInputHash, Option<Final>)>,
}

impl Transition {
    pub(super) fn capture(
        layout: &IncrementalLayout,
        staged: &Staged,
        remeasure: &[StableId],
    ) -> Option<Self> {
        let count = staged
            .changed
            .len()
            .checked_add(remeasure.len())?
            .checked_add(staged.hidden.len())?;
        if !layout.valid || staged.structural || !(2..=MAX_INPUTS).contains(&count) {
            return None;
        }
        let tree = &layout.tree;
        let root = tree.root;
        // The root's placements are retained by Arc. Cap their size too.
        if tree.children[root].len() > 32_768 {
            return None;
        }
        let mut branches = FastSet::default();
        let mut include = |index: usize, prepared: &Prepared| -> Option<()> {
            let mut branch = index;
            while tree.parent[branch]? != root {
                branch = tree.parent[branch]?;
            }
            // A changed direct child must remain outside the root's flow.
            if !fixed_absolute(&layout.prepared[branch])
                || (index == branch && !fixed_absolute(prepared))
            {
                return None;
            }
            branches.insert(branch);
            Some(())
        };
        for (index, _, prepared) in &staged.changed {
            include(*index, prepared)?;
        }
        for id in remeasure {
            let index = *tree.index.get(id)?;
            include(index, &layout.prepared[index])?;
        }
        let mut hidden = Vec::with_capacity(staged.hidden.len());
        for &index in &staged.hidden {
            include(index, &layout.prepared[index])?;
            hidden.push((
                index,
                layout.prepared[index].display,
                layout.own_hash[index],
            ));
        }
        let mut pending = Vec::from_iter(branches);
        let mut outputs = Vec::with_capacity(count + 1);
        let save = |index: usize| (index, layout.subtree[index], layout.finals[index].clone());
        outputs.push(save(root));
        while let Some(index) = pending.pop() {
            outputs.push(save(index));
            let children = &tree.children[index];
            if outputs.len() + pending.len() + children.len() > MAX_BOXES {
                return None;
            }
            pending.extend_from_slice(children);
        }
        Some(Self {
            inputs: Vec::with_capacity(staged.changed.len()),
            remeasure: remeasure.to_vec(),
            hidden,
            outputs,
        })
    }

    pub(super) fn save_input(
        &mut self,
        index: usize,
        input: LayoutNode,
        prepared: Prepared,
        hash: LayoutInputHash,
    ) {
        self.inputs.push((index, input, prepared, hash));
    }

    pub(super) fn matches(&self, edits: &[LayoutEdit]) -> bool {
        // A LayoutEdit cannot prove the identity of external text inputs.
        self.hidden.is_empty() && self.remeasure.is_empty() && self.inputs.len() == edits.len()
            && self.inputs.iter().zip(edits).all(|((_, before, ..), edit)| {
                matches!(edit, LayoutEdit::Upsert(next) if next.as_ref() == before)
            })
    }

    fn swap(&mut self, layout: &mut IncrementalLayout) -> UpdateStats {
        if !self.remeasure.is_empty() {
            layout.evict_measurements(&self.remeasure);
        }
        layout.last_arranged.clear();
        layout.last_overflow.clear();
        for (index, display, hash) in &mut self.hidden {
            layout.prepared[*index].display = *display;
            std::mem::swap(&mut layout.input.nodes[*index].style.display, display);
            std::mem::swap(&mut layout.own_hash[*index], hash);
        }
        for (index, node, prepared, hash) in &mut self.inputs {
            std::mem::swap(&mut layout.input.nodes[*index], node);
            std::mem::swap(&mut layout.prepared[*index], prepared);
            std::mem::swap(&mut layout.own_hash[*index], hash);
        }
        for (index, hash, output) in &mut self.outputs {
            let before = &mut layout.finals[*index];
            let id = layout.input.nodes[*index].id;
            if *index == layout.tree.root {
                if before.as_ref().map(|f| f.overflow) != output.as_ref().map(|f| f.overflow) {
                    layout.last_overflow.push(id);
                }
            } else {
                // Includes children that moved inside a flow and boxes omitted on hide.
                layout.last_arranged.push(id);
            }
            std::mem::swap(&mut layout.subtree[*index], hash);
            std::mem::swap(before, output);
        }
        UpdateStats {
            layout_dirty: (self.inputs.len() + self.hidden.len()) as u64,
            reused: self.outputs.len() as u64,
            ..UpdateStats::default()
        }
    }
}

impl IncrementalLayout {
    /// Restore the previous batch of scalar values, when its entire placement
    /// scope is available. Callers must request that exact batch in reverse,
    /// including any text supplied outside the layout nodes.
    pub fn reverse_values(&mut self, measurer: &dyn ContentMeasurer) -> Option<UpdateStats> {
        if !self.valid || measurer.revision() != self.measurer_revision {
            return None;
        }
        let mut transition = self.transition.take()?;
        let stats = transition.swap(self);
        self.transition = Some(transition);
        self.metrics.updates = self.metrics.updates.saturating_add(1);
        Some(stats)
    }
}
