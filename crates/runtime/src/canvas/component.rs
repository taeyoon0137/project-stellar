//! 정의의 Frame을 원본 인스턴스 한 개의 painter 행으로 펼칩니다. 문서에는 복제하지 않습니다.
use super::*;
use stellar_core_types::value::Size2;
use stellar_document::component::definition::ComponentEntry;
use stellar_document::component::instance::{
    frame_instance_transform, free_instance_size, placed_free_frame,
};
use stellar_document::layout_record::LayoutRecord;
use stellar_document::modifier::ModifierStack;
use stellar_scene::builder::SceneScope;

#[allow(clippy::too_many_arguments)]
pub(super) fn project(
    scene: &mut CanvasScene,
    builder: &mut SceneBuilder,
    scope: &SceneScope,
    parent: Option<u32>,
    instance: StableId,
    locked: bool,
    stack: Option<&ModifierStack>,
    free_layout: Option<&LayoutRecord>,
    entry: &ComponentEntry,
) -> Option<()> {
    let position = frame_instance_transform(stack)?;
    let tree = entry.tree();
    let root = tree.tree_root()?;
    let mut pending = vec![(root, scope.clone(), parent)];
    while let Some((id, parent_scope, parent)) = pending.pop() {
        let node = tree.node(id)?;
        if !node.visible {
            continue;
        }
        let mut frame = placed_free_frame(node, (id == root).then_some(position))?;
        if id == root {
            // The instance size belongs to the root box. Children keep their definition coordinates.
            let [width, height] = free_instance_size(free_layout).map(|axis| axis.ok().flatten());
            frame.size = Size2::new(
                width.unwrap_or(frame.size.width()),
                height.unwrap_or(frame.size.height()),
            )
            .ok()?;
        }
        let (scope, index) =
            scene.push_frame(builder, &parent_scope, parent, instance, &frame, locked)?;
        scene.frames[index as usize].instance_frame = true;
        pending.extend(
            tree.children(id)
                .iter()
                .rev()
                .map(|child| (*child, scope.clone(), Some(index))),
        );
    }
    Some(())
}
