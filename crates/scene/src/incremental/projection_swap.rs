//! Exact inverse of a projection that preserves the source tree and can
//! reorder siblings. All changed positions are confined to the edited
//! subtrees. Save those builder records and the paths back to the roots.

use super::*;

const MAX_EDITS: usize = 1024;
const MAX_NODES: usize = 8192;

#[derive(Debug)]
pub(super) struct ProjectionSwap {
    inverse: Vec<SourceEdit>,
    roots: Vec<Arc<SceneNode>>,
    records: Vec<(SceneKey, Built)>,
    dirty: SceneDirtySet,
    counts: [u64; 3],
}

impl ProjectionSwap {
    pub(super) fn capture(
        scene: &IncrementalScene,
        edits: &[SourceEdit],
        dirty: &SceneDirtySet,
    ) -> Option<Self> {
        if !(2..=MAX_EDITS).contains(&edits.len())
            || dirty.len() > MAX_NODES
            || scene.snapshot.root_count() > MAX_EDITS
        {
            return None;
        }
        let mut previous = None;
        let mut edges = 0;
        let mut visibility = false;
        for edit in edits {
            let SourceEdit::Upsert(key, next) = edit else {
                return None;
            };
            if previous.is_some_and(|id| id >= *key) {
                return None;
            }
            previous = Some(*key);
            let old = scene.source.get(*key)?;
            edges += next.children.len();
            if edges > MAX_NODES
                || old.boolean.is_some()
                || next.boolean.is_some()
                || !matches!(
                    old.kind,
                    SourceKind::Frame(_) | SourceKind::Text(_) | SourceKind::Fragment(_)
                )
                || std::mem::discriminant(&old.kind) != std::mem::discriminant(&next.kind)
                || !old.has_same_children(next)
            {
                return None;
            }
            visibility |= old.kind.node_input().map(|n| n.visible)
                != next.kind.node_input().map(|n| n.visible);
        }
        if !visibility {
            return None;
        }
        let mut saved = FastSet::default();
        let mut pending: Vec<_> = edits.iter().filter_map(SourceEdit::key).collect();
        let mut records = Vec::new();
        let mut retained = 0;
        while let Some(key) = pending.pop() {
            if !saved.insert(key) {
                continue;
            }
            let record = scene.built.get(&key)?;
            retained += record.output.as_slice().len().max(1);
            let node = scene.source.get(key)?;
            if retained + node.children.len() > MAX_NODES || node.boolean.is_some() {
                return None;
            }
            records.push((key, record.clone()));
            pending.extend_from_slice(&node.children);
        }
        for edit in edits {
            let mut current = scene.source.parent(edit.key()?);
            while let Some(key) = current {
                if !saved.insert(key) {
                    break;
                }
                let record = scene.built.get(&key)?;
                retained += record.output.as_slice().len().max(1);
                if retained > MAX_NODES {
                    return None;
                }
                records.push((key, record.clone()));
                current = scene.source.parent(key);
            }
        }
        Some(Self {
            inverse: edits.to_vec(),
            roots: scene.snapshot.roots().cloned().collect(),
            records,
            dirty: dirty.clone(),
            counts: dirty.counts(),
        })
    }

    pub(super) fn apply(
        mut self,
        scene: &mut IncrementalScene,
        document: DocumentRevision,
        clock: &dyn MonotonicClock,
    ) -> Result<SceneBuildTrace, IncrementalError> {
        let mut dirty = self.dirty.clone();
        let mut appearance = FastSet::default();
        for edit in &self.inverse {
            let key = edit.key().expect("validated upsert");
            if dirty.get(key.id()).is_none() {
                dirty.insert(key.id(), SceneDirtyKind::Geometry);
            }
            if scene.source.frame_change(edit).is_some() {
                appearance.insert(key);
            }
        }
        // Exchange the validated batch in place. The displaced inputs become
        // the inverse, so neither side needs a second copy of the children.
        scene.source.swap_projection(&mut self.inverse);
        let trace = scene.run(
            document,
            &dirty,
            BuildMode::Projection(&appearance),
            None,
            clock,
        )?;

        if trace.stats.boolean_failures == 0 && trace.stats.nodes <= 262_144 {
            self.counts = trace.stats.dirty;
            scene.projection_swap = Some(self);
        }
        Ok(trace)
    }

    pub(super) fn matches(&self, edits: &[SourceEdit], dirty: &SceneDirtySet) -> bool {
        self.inverse == edits && self.dirty == *dirty
    }

    pub(super) fn restore(
        mut self,
        scene: &mut IncrementalScene,
        document: DocumentRevision,
        clock: &dyn MonotonicClock,
    ) -> Result<SceneBuildTrace, IncrementalError> {
        let start_nanos = clock.now_nanos();
        let snapshot = scene.generate(document, std::mem::take(&mut self.roots))?;
        scene.source.swap_projection(&mut self.inverse);
        for (key, old) in &mut self.records {
            std::mem::swap(
                old,
                scene
                    .built
                    .get_mut(key)
                    .expect("unchanged source membership"),
            );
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
        scene.projection_swap = Some(self);
        Ok(SceneBuildTrace {
            scene_revision: scene.snapshot.scene_revision().0,
            start_nanos,
            end_nanos: clock.now_nanos(),
            stats,
        })
    }
}
