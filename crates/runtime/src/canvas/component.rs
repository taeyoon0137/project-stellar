//! 정의의 Frame을 원본 인스턴스 한 개의 painter 행으로 펼칩니다. 문서에는 복제하지 않습니다.
use super::*;
use stellar_commands::detach::RegistryValues;
use stellar_core_types::value::Size2;
use stellar_document::component::definition::{ComponentEntry, DefinitionNode};
use stellar_document::component::final_values::{apply_patches, definition_patches, PropertyLinks};
use stellar_document::component::instance::{
    frame_instance_transform, free_instance_size, placed_frame, ComponentInstancePayload,
};
use stellar_document::layout_record::LayoutRecord;
use stellar_document::modifier::ModifierStack;
use stellar_document::record_codec::decode_payload;
use stellar_document::records::NodeRecord;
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
    payload: &ComponentInstancePayload,
    entry: &ComponentEntry,
) -> Option<()> {
    let position = frame_instance_transform(stack)?;
    let tree = entry.tree();
    let root = tree.tree_root()?;
    let links = PropertyLinks::from_records(entry.bindings());
    let mut pending = vec![(root, scope.clone(), parent)];
    while let Some((id, parent_scope, parent)) = pending.pop() {
        let mut record = definition_record(tree.node(id)?)?;
        // The same values as exports (ADR-0163). A value that has no place to go keeps the definition value.
        let patches = definition_patches(entry, instance, payload, id, &links);
        apply_patches(&mut record, &patches, &RegistryValues, id == root);
        if !record.visible {
            continue;
        }
        let NodePayload::Frame(frame) = record.payload else {
            return None;
        };
        let mut frame = placed_frame(frame, (id == root).then_some(position))?;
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

/// The definition node as a record that property values can be written to.
fn definition_record(node: &DefinitionNode) -> Option<NodeRecord> {
    Some(NodeRecord {
        id: node.id,
        parent: None,
        order_key: node.order_key.clone(),
        visible: node.visible,
        locked: node.locked,
        display_name: String::new(),
        payload: decode_payload(node.kind, &node.payload).ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window_session::test_fixtures::{sample_document, sid};
    use stellar_core_types::color::ColorSpace;
    use stellar_core_types::order_key::OrderKey;
    use stellar_core_types::property::PropertyPath;
    use stellar_core_types::reference::{ComponentRef, NodeRef};
    use stellar_core_types::typed_value::TypedValue;
    use stellar_document::binding_record::{BindingOwner, BindingRecord};
    use stellar_document::component::definition::{
        ComponentDefinition, ComponentLibrary, ComponentPropertyId, DefinitionTree,
    };
    use stellar_document::component::instance::OverrideKey;
    use stellar_document::component::property::{ComponentProperty, PropertyVisibility};
    use stellar_document::expressions::ast::{
        ExprNode, ExprNodeId, ExpressionAst, ReferenceTarget,
    };
    use stellar_document::expressions::types::{ExpressionType, TypeSpec};
    use stellar_document::frame::{keys::BACKGROUND, FramePayload};
    use stellar_document::node_kind::NodeKind;
    use stellar_document::record_codec::encode_payload;

    /// A changed public colour used to remove the whole instance from the canvas while exports drew it.
    #[test]
    fn an_instance_with_a_changed_property_is_drawn_with_that_value() {
        let color = |r, g| Color::new(ColorSpace::Srgb, r, g, 0., 1.).unwrap();
        let component = ComponentRef::new(sid(500));
        let property = ComponentPropertyId::new(sid(510));
        let mut tree = DefinitionTree::new(component);
        tree.insert(DefinitionNode {
            id: sid(501),
            kind: NodeKind::Frame,
            parent: None,
            order_key: OrderKey::between(None, None),
            visible: true,
            locked: false,
            display_name: "Card".into(),
            payload: encode_payload(&NodePayload::Frame(FramePayload {
                size: Size2::new(80., 40.).unwrap(),
                background: Some(color(1., 0.)),
                ..FramePayload::default()
            })),
        })
        .unwrap();
        let mut definition =
            ComponentDefinition::new(sid(500), "Card".into(), NodeRef::new(sid(501)));
        definition.add_property(property).unwrap();
        let mut library = ComponentLibrary::new();
        library.insert(definition, tree).unwrap();
        let root = ExprNodeId::new(sid(511));
        let red = ExprNode::literal(root, TypedValue::Color(color(1., 0.)));
        let link = ExprNode::reference(root, ReferenceTarget::ComponentProperty(sid(510)));
        let [red, link] = [red, link].map(|node| ExpressionAst::new(root, vec![node]).unwrap());
        let value_type = TypeSpec::required(ExpressionType::Color);
        let public = PropertyVisibility::Public;
        let declared =
            ComponentProperty::new(property, "Color".into(), value_type, red, public).unwrap();
        library.add_property(component, declared).unwrap();
        library
            .set_binding(
                component,
                BindingRecord {
                    id: sid(520),
                    target: PropertyPath::with_keys(sid(501), vec![BACKGROUND]),
                    value_type,
                    owner: BindingOwner::Component(sid(500)),
                    source: link,
                },
            )
            .unwrap();

        let mut instance = ComponentInstancePayload::new(component);
        let green = color(0., 1.);
        instance.set_property_override(OverrideKey::direct(property), TypedValue::Color(green));
        let mut model = sample_document();
        let mut record = model.remove_leaf(sid(11)).unwrap();
        record.payload = NodePayload::ComponentInstance(instance);
        model.insert_node(record).unwrap();

        let scene = CanvasScene::with_library(
            &model,
            sid(10),
            Some(&library),
            &Default::default(),
            None,
            None,
        );
        let row = scene.frames.iter().find(|row| row.id == sid(11)).unwrap();
        assert_eq!(row.background, Some(green));
    }
}
