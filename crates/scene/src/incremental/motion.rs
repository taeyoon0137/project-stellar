//! A single previous position for a translated Frame. A move followed by
//! its inverse can use the same immutable nodes, including materialized
//! descendants. Keep the builder's output path in sync with the snapshot.
use super::{Arc, IncrementalScene, SceneDirtyKind, SceneDirtySet, SceneKey, SceneNode};

#[derive(Debug)]
pub(super) struct MotionPath {
    // From the translated frame up to the only scene root.
    path: Vec<(SceneKey, Arc<SceneNode>)>,
}

fn origin(node: &Arc<SceneNode>) -> &Arc<SceneNode> {
    node.translation().map_or(node, |(base, ..)| base)
}

impl MotionPath {
    pub(super) fn capture(
        scene: &IncrementalScene,
        key: SceneKey,
        dirty: &SceneDirtySet,
    ) -> Option<Self> {
        // A visual transform invalidates paint without requesting layout.
        // translation_edit has already verified that only the transform changed.
        if dirty.len() != 1
            || !matches!(
                dirty.get(key.id()),
                Some(SceneDirtyKind::Paint | SceneDirtyKind::Geometry)
            )
            || !scene.preview.is_empty()
            || scene.snapshot.root_count() != 1
            || scene.snapshot.node_count() > 262_144
        {
            return None;
        }
        let mut path = Vec::new();
        let mut current = Some(key);
        while let Some(key) = current {
            let record = scene.built.get(&key)?;
            let [node] = record.output.as_slice() else {
                return None;
            };
            if !record.direct || !node.known_effect_free() && path.is_empty() {
                return None;
            }
            // A previous move of an ancestor can leave a lazy projection
            // between this builder entry and the current scene.
            if let Some((child, output)) = path.last() {
                let (owner, index) = scene.source.position(*child)?;
                if owner != key || !Arc::ptr_eq(node.child(index)?, output) {
                    return None;
                }
            }
            path.push((key, Arc::clone(node)));
            current = scene.source.parent(key);
        }
        Arc::ptr_eq(scene.snapshot.roots().next()?, &path.last()?.1).then_some(Self { path })
    }

    pub(super) fn finish(
        self,
        scene: &mut IncrementalScene,
        previous: Option<Self>,
        roots: &mut [Arc<SceneNode>],
    ) -> Option<Self> {
        let [root] = roots else { return None };
        let (key, old) = self.path.first()?;
        let [current] = scene.built.get(key)?.output.as_slice() else {
            return None;
        };
        // The ordinary builder can also handle a transform edit. Only keep
        // this path when the translation really shared the old subtree.
        if !Arc::ptr_eq(origin(old), origin(current)) {
            return None;
        }
        if let Some(previous) = previous {
            let (other, saved) = previous.path.first()?;
            if key == other
                && saved.world_transform() == current.world_transform()
                && Arc::ptr_eq(origin(saved), origin(current))
            {
                *root = Arc::clone(&previous.path.last()?.1);
                for (id, node) in previous.path {
                    // Both transitions changed this one transform, so the
                    // path, scopes, child counts and z ranges are identical.
                    scene
                        .built
                        .get_mut(&id)
                        .expect("unchanged motion path")
                        .output
                        .as_mut_slice()[0] = node;
                }
            }
        }
        Some(self)
    }
}
