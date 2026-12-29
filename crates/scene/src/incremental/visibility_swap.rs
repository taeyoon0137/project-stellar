//! Reversing an unchanged set of visibility overrides can reuse the exact
//! immutable roots. Save edited inputs and their ancestor paths. Unedited
//! descendants can use their existing record only when the inherited scope
//! and z order match, as on any other visit.
use super::*;
use crate::node::Visibility;

// Bound extra builder records, including ancestors and inherited visibility.
// Larger or structural edits follow the regular incremental builder.
const MAX_SAVED_RECORDS: usize = 4096;

#[derive(Debug)]
pub(super) struct VisibilitySwap {
    inverse: Vec<crate::source::FrameAppearance>,
    built: Vec<(SceneKey, Built)>,
    roots: Vec<Arc<SceneNode>>,
    dirty: SceneDirtySet,
    counts: [u64; 3],
}

impl IncrementalScene {
    // A frame color change shares the complete child list. For visibility
    // changes, reuse leaf geometry and paint when the input still maps 1:1
    // to non-Boolean leaves. Keep their individual build records at the old
    // scope. A later visit must check inherited state before using them.
    pub(super) fn refresh_appearance(
        &mut self,
        key: SceneKey,
        parent: &mut SceneScope,
        builder: &mut SceneBuilder,
        pass: &mut Pass<'_>,
        scope: &ScopeKey,
    ) -> Result<bool, IncrementalError> {
        let Some(previous) = self.built.get_mut(&key) else {
            return Ok(false);
        };
        let Some(SourceNode {
            kind: SourceKind::Frame(input),
            children,
            ..
        }) = self.source.get(key)
        else {
            return Ok(false);
        };
        let BuiltNodes::One(node) = &mut previous.output else {
            return Ok(false);
        };
        if previous.first_z != builder.next_z() || previous.scope != *scope {
            return Ok(false);
        }
        let hidden = parent.hidden || !input.node.visible;
        let changed = hidden != (node.hit().visibility == Visibility::Hidden);
        let mut leaves = Vec::new();
        let mut rebuilt = 1;
        if changed {
            if !previous.direct || children.len() != node.child_count() {
                return Ok(false);
            }
            leaves.reserve(children.len());
            for (child, old) in children.iter().zip(node.children()) {
                let Some(leaf) = self.source.get(*child) else {
                    return Ok(false);
                };
                if old.child_count() != 0 || leaf.boolean.is_some() || leaf.kind.allows_children() {
                    return Ok(false);
                }
                let Some(local) = leaf.kind.node_input() else {
                    return Ok(false);
                };
                let visibility = if hidden || !local.visible {
                    Visibility::Hidden
                } else {
                    Visibility::Visible
                };
                if old.hit().visibility == visibility {
                    leaves.push(Arc::clone(old));
                } else {
                    rebuilt += 1;
                    let mut spec = old.spec();
                    spec.hit.visibility = visibility;
                    let mut leaf = SceneNode::leaf(spec);
                    leaf.prepare_motion(local.transform);
                    leaves.push(Arc::new(leaf));
                }
            }
        }
        let frame = builder.begin_frame(parent, input)?;
        let mut next = if changed {
            SceneNode::new(frame.spec().clone(), leaves)?
        } else {
            node.with_spec(frame.spec().clone())?
        };
        next.prepare_motion(input.node.transform);
        builder.skip(previous.count - 1)?;
        *node = Arc::new(next);
        parent.nodes.push(Arc::clone(node));
        pass.stats.rebuilt += rebuilt;
        pass.stats.shared += previous.count - rebuilt;
        pass.stats.shared_subtrees += node.child_count() as u64 - (rebuilt - 1);
        Ok(true)
    }
}

impl VisibilitySwap {
    pub(super) fn capture(
        scene: &IncrementalScene,
        edits: &[SourceEdit],
        dirty: &SceneDirtySet,
    ) -> Option<Self> {
        if edits.is_empty()
            || edits.len() > MAX_SAVED_RECORDS
            || dirty.len() > MAX_SAVED_RECORDS
            || scene.snapshot.root_count() > MAX_SAVED_RECORDS
        {
            return None;
        }
        let mut inverse = Vec::with_capacity(edits.len());
        let mut keys = FastSet::with_capacity_and_hasher(edits.len(), Default::default());
        let mut inherited = 0u64;
        let mut counts = dirty.counts();
        // Both streams are ordered by stable ID. Reject any invalidated
        // source record absent from the edit stream before changing the tree.
        let mut missing = dirty.iter().peekable();
        let mut edges = 0;
        let mut previous = None;
        let mut visibility_changed = false;
        for edit in edits {
            let SourceEdit::Upsert(key, next) = edit else {
                return None;
            };
            if previous.is_some_and(|id| id >= *key) {
                return None;
            }
            previous = Some(*key);
            edges += next.children.len();
            if edges > MAX_SAVED_RECORDS {
                return None;
            }
            let change = scene.source.frame_change(edit)?;
            let changed = change.visibility_changed;
            while let Some((id, _)) = missing.next_if(|(id, _)| *id < key.id()) {
                if scene.source.get(SceneKey::node(id)).is_some() {
                    return None;
                }
            }
            let kind = missing
                .next_if(|(id, _)| *id == key.id())
                .map(|(_, kind)| kind);
            if changed && kind != Some(SceneDirtyKind::Subtree) {
                return None;
            }
            if kind.is_none() {
                counts[SceneDirtyKind::Geometry as usize] += 1;
            }
            visibility_changed |= changed;
            inverse.push(change);
            if changed {
                inherited = inherited.saturating_add(scene.built.get(key)?.count);
                if inherited > MAX_SAVED_RECORDS as u64 {
                    return None;
                }
            }
        }
        if !visibility_changed
            || missing.any(|(id, _)| scene.source.get(SceneKey::node(id)).is_some())
        {
            return None;
        }
        // Save each edited frame and shared ancestor once. Preserve input
        // order to visit the same siblings together during a later restore.
        let mut built = Vec::with_capacity(edits.len() + 1);
        for change in &inverse {
            let mut current = Some(change.key);
            while let Some(key) = current {
                if !keys.insert(key) {
                    break;
                }
                if keys.len() > MAX_SAVED_RECORDS {
                    return None;
                }
                let record = scene.built.get(&key)?;
                if !matches!(record.output, BuiltNodes::One(_)) {
                    return None;
                }
                built.push((key, record.clone()));
                current = scene.source.parent(key);
            }
        }
        Some(Self {
            inverse,
            built,
            roots: scene.snapshot.roots().cloned().collect(),
            dirty: dirty.clone(),
            counts,
        })
    }

    pub(super) fn apply(
        mut self,
        scene: &mut IncrementalScene,
        document: DocumentRevision,
        clock: &dyn MonotonicClock,
    ) -> Result<SceneBuildTrace, IncrementalError> {
        // Capture has validated every changed field and child list. Geometry
        // invalidation lets inherited visibility flow through ScopeKey while
        // preserving unchanged content and paint on descendant leaves.
        let affected = SceneDirtySet::from_unique(self.inverse.iter().map(|change| {
            let kind = if change.visibility_changed {
                SceneDirtyKind::Geometry
            } else {
                SceneDirtyKind::Paint
            };
            (change.key.id(), kind)
        }));
        scene.source.swap_visibility(&mut self.inverse);
        let mut trace = scene.run(document, &affected, BuildMode::Visibility, None, clock)?;
        trace.stats.dirty = self.counts;
        if trace.stats.boolean_failures == 0 {
            scene.visibility_swap = Some(self);
        }
        Ok(trace)
    }

    pub(super) fn matches(
        &self,
        scene: &IncrementalScene,
        edits: &[SourceEdit],
        dirty: &SceneDirtySet,
    ) -> bool {
        self.dirty == *dirty
            && self.inverse.len() == edits.len()
            && self
                .inverse
                .iter()
                .zip(edits)
                .all(|(change, edit)| scene.source.frame_change(edit) == Some(*change))
            && self
                .built
                .iter()
                .all(|(key, _)| scene.built.contains_key(key))
    }

    pub(super) fn restore(
        mut self,
        scene: &mut IncrementalScene,
        document: DocumentRevision,
        clock: &dyn MonotonicClock,
    ) -> Result<SceneBuildTrace, IncrementalError> {
        let start = clock.now_nanos();
        let snapshot = scene.generate(document, std::mem::take(&mut self.roots))?;
        // A visibility override may also change bound background colors.
        // Neither change affects the child lists or the parent index.
        scene.source.swap_visibility(&mut self.inverse);
        for (key, previous) in &mut self.built {
            let current = scene.built.get_mut(key).expect("validated visibility swap");
            std::mem::swap(previous, current);
        }
        self.roots = scene.snapshot.roots().cloned().collect();
        let stats = SceneBuildStats {
            nodes: snapshot.node_count(),
            shared: snapshot.node_count(),
            shared_subtrees: snapshot.root_count() as u64,
            dirty: self.counts,
            ..SceneBuildStats::default()
        };
        scene.snapshot = snapshot;
        scene.visibility_swap = Some(self);
        Ok(SceneBuildTrace {
            scene_revision: scene.snapshot.scene_revision().0,
            start_nanos: start,
            end_nanos: clock.now_nanos(),
            stats,
        })
    }
}
