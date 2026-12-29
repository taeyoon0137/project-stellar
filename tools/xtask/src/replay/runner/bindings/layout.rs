//! Layout workload for Variant replays. One source feeds repeated flex rows and
//! nested component instances. Choose portable metrics or the local font chain.

use std::collections::BTreeMap;

use stellar_bindings::binding::{BindingId, BindingSet, ScopeOwner, ValueBinding};
use stellar_core_types::ids::StableId;
use stellar_core_types::order_key::OrderKey;
use stellar_core_types::property::PropertyPath;
use stellar_core_types::reference::{ComponentRef, NodeRef};
use stellar_core_types::typed_value::TypedValue;
use stellar_core_types::value::{Length, Size2, Transform2D};
use stellar_document::component::definition::{
    ComponentDefinition, ComponentLibrary, ComponentSlotId, DefinitionNode, DefinitionTree,
};
use stellar_document::component::instance::{ComponentInstancePayload, SlotOverride};
use stellar_document::component::slot::{ComponentSlot, SlotCardinality};
use stellar_document::component::variant_override::{SlotChange, VariantOverrideSet};
use stellar_document::frame::FramePayload;
use stellar_document::layout_record::{LayoutLonghand, LayoutRecord};
use stellar_document::model::DocumentModel;
use stellar_document::modifier::ModifierStack;
use stellar_document::node_kind::NodeKind;
use stellar_document::payload_metadata::text_keys;
use stellar_document::records::{NodePayload, NodeRecord};
use stellar_document::text::TextPayload;
use stellar_expressions::types::{ExpressionType, TypeSpec};
use stellar_scene::builder::{NodeInput, TextInput};
use stellar_scene::document::DocumentSceneSource;
use stellar_scene::node::TextLayoutKey;
use stellar_scene::source::{SceneKey, SourceKind};

use super::{frame_keys, node_keys};

const ROWS: u64 = 16;

fn id(i: u64) -> StableId {
    StableId::new_v7(7, 0, i)
}

fn frame(width: f32) -> Result<FramePayload, String> {
    Ok(FramePayload {
        size: Size2::new(width, 20.0).map_err(|e| e.to_string())?,
        ..FramePayload::default()
    })
}

fn component(
    component: ComponentRef,
    host: StableId,
    slot: ComponentSlotId,
) -> Result<ComponentLibrary, String> {
    let root = id(2);
    let mut tree = DefinitionTree::new(component);
    for (node, parent) in [(root, None), (host, Some(root))] {
        tree.insert(DefinitionNode {
            id: node,
            parent,
            order_key: OrderKey::between(None, None),
            kind: NodeKind::Frame,
            visible: true,
            locked: false,
            display_name: "Stack".into(),
            payload: frame(64.0)?.encode(),
        })
        .map_err(|e| e.to_string())?;
    }
    let mut definition =
        ComponentDefinition::new(component.id(), "Stack".into(), NodeRef::new(root));
    definition.add_slot(slot).map_err(|e| e.to_string())?;
    let mut library = ComponentLibrary::new();
    library
        .insert(definition, tree)
        .map_err(|e| e.to_string())?;
    library
        .add_slot(
            component,
            ComponentSlot::new(
                slot,
                NodeRef::new(host),
                [NodeKind::Frame, NodeKind::ComponentInstance],
                SlotCardinality::unbounded(),
                Vec::new(),
            ),
        )
        .map_err(|e| e.to_string())?;
    Ok(library)
}

struct Row {
    label: StableId,
    badge: StableId,
    indicator: StableId,
    instance: StableId,
}

pub(crate) struct Workload {
    pub(super) library: ComponentLibrary,
    pub(super) fonts: Option<std::cell::RefCell<stellar_runtime::canvas::CanvasCache>>,
    slot: ComponentSlotId,
    host: StableId,
    rows: Vec<Row>,
    orders: Vec<(StableId, [StableId; 2])>,
}

impl Workload {
    pub(super) fn install(
        model: &mut DocumentModel,
        root: StableId,
        set: &mut BindingSet,
        source: &PropertyPath,
        typeset: bool,
    ) -> Result<Self, String> {
        if typeset {
            if !cfg!(target_os = "macos") {
                return Err("typeset requires the macOS system font chain".into());
            }
            model.replace_text_styles(stellar_document::text_styles::DocumentTextStyles::initial(
                id(5),
            ));
        }
        let component_id = ComponentRef::new(id(1));
        let host = id(3);
        let slot = ComponentSlotId::new(id(4));
        let mut work = Self {
            library: component(component_id, host, slot)?,
            fonts: typeset.then(|| {
                std::cell::RefCell::new(stellar_runtime::canvas::CanvasCache::for_offline_layout())
            }),
            slot,
            host,
            rows: Vec::new(),
            orders: Vec::new(),
        };
        let mut last = model
            .children_in_order(root)
            .last()
            .and_then(|id| model.record(*id))
            .map(|r| r.order_key);
        for i in 0..ROWS {
            let [container, label, badge, indicator, instance, first, nested, a, b] =
                std::array::from_fn(|k| id(100 + i * 10 + k as u64));
            let mut parent = frame(320.0)?;
            parent.transform = Transform2D::new(1.0, 0.0, 0.0, 1.0, 320.0, 64.0 + 30.0 * i as f32)
                .map_err(|e| e.to_string())?;
            let key = OrderKey::between(last.as_ref(), None);
            model
                .insert_node(NodeRecord {
                    id: container,
                    parent: Some(root),
                    order_key: key.clone(),
                    visible: true,
                    locked: false,
                    display_name: "Status".into(),
                    payload: NodePayload::Frame(parent),
                })
                .map_err(|e| e.to_string())?;
            last = Some(key);
            let mut layout = LayoutRecord::new(container);
            for (name, value) in [
                (LayoutLonghand::Display, "flex"),
                (LayoutLonghand::FlexDirection, "row"),
                (LayoutLonghand::ColumnGap, "6px"),
                (LayoutLonghand::AlignItems, "start"),
            ] {
                layout
                    .set(name, name.parse(value).map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
            }
            model.set_layout_record(layout).map_err(|e| e.to_string())?;
            let mut stack = |owner, nodes: [StableId; 2]| -> Result<NodePayload, String> {
                let mut payload = ComponentInstancePayload::new(component_id);
                payload.set_slot_override(
                    slot,
                    SlotOverride::new(nodes.to_vec()).map_err(|e| e.to_string())?,
                );
                work.orders.push((owner, nodes));
                Ok(NodePayload::ComponentInstance(payload))
            };
            let nodes = [
                (label, container, NodePayload::Text(TextPayload::empty(0))),
                (badge, container, NodePayload::Frame(frame(32.0)?)),
                (indicator, container, NodePayload::Frame(frame(12.0)?)),
                (instance, container, stack(instance, [first, nested])?),
                (first, instance, NodePayload::Frame(frame(32.0)?)),
                (nested, instance, stack(nested, [a, b])?),
                (a, nested, NodePayload::Frame(frame(16.0)?)),
                (b, nested, NodePayload::Frame(frame(24.0)?)),
            ];
            for ((id, parent, payload), order_key) in
                nodes.into_iter().zip(OrderKey::evenly_spaced(8))
            {
                model
                    .insert_node(NodeRecord {
                        id,
                        parent: Some(parent),
                        order_key,
                        visible: true,
                        locked: false,
                        display_name: "Value".into(),
                        payload,
                    })
                    .map_err(|e| e.to_string())?;
            }
            let (full, short) = if typeset && i % 2 != 0 {
                let mut label_layout = LayoutRecord::new(label);
                let name = LayoutLonghand::Width;
                label_layout
                    .set(name, name.parse("48px").map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
                model
                    .set_layout_record(label_layout)
                    .map_err(|e| e.to_string())?;
                if i % 4 == 1 {
                    ("Ready now", "Draft")
                } else {
                    ("게시 완료", "초안")
                }
            } else {
                ("Published", "Draft")
            };
            let length = |n| {
                Length::new(n)
                    .map(TypedValue::Length)
                    .map_err(|e| e.to_string())
            };
            for (target, key, on, off) in [
                (
                    label,
                    text_keys::TEXT_CONTENT,
                    TypedValue::String(full.into()),
                    TypedValue::String(short.into()),
                ),
                (badge, frame_keys::WIDTH, length(70.0)?, length(42.0)?),
                (
                    indicator,
                    node_keys::VISIBLE,
                    TypedValue::Boolean(true),
                    TypedValue::Boolean(false),
                ),
                (a, frame_keys::WIDTH, length(16.0)?, length(28.0)?),
            ] {
                let ty = ExpressionType::of(&on);
                set.insert(ValueBinding::new(
                    BindingId::new(StableId::new_v7(8, 0, set.len() as u64)),
                    PropertyPath::with_keys(target, vec![key]),
                    super::expression(source.clone(), on, off)?,
                    TypeSpec::required(ty),
                    ScopeOwner::Node(NodeRef::new(target)),
                ))
                .map_err(|e| e.to_string())?;
            }
            work.rows.push(Row {
                label,
                badge,
                indicator,
                instance,
            });
        }
        Ok(work)
    }

    pub(crate) fn project(&self, variant: &mut VariantOverrideSet) -> Result<(), String> {
        for &(id, [first, second]) in &self.orders {
            let content = SlotOverride::new(vec![second, first]).map_err(|e| e.to_string())?;
            variant.set_slot(id, self.slot, SlotChange::Set(content));
        }
        Ok(())
    }

    pub(crate) fn describe(&self, source: &DocumentSceneSource) -> Result<String, String> {
        let mut rows = BTreeMap::new();
        let mut orders = BTreeMap::new();
        for row in &self.rows {
            let node = |id| {
                source
                    .source
                    .get(SceneKey::node(id))
                    .ok_or_else(|| format!("missing node {id}"))
            };
            let SourceKind::Text(label) = &node(row.label)?.kind else {
                return Err("missing label".into());
            };
            let content = label.layout.to_bytes();
            let text = std::str::from_utf8(&content)
                .map_err(|e| e.to_string())?
                .trim_end_matches('\0');
            let rect = |id| source.layout().layout_box(id).map(|b| b.local_rect());
            let badge = rect(row.badge).ok_or("missing badge box")?;
            let instance = rect(row.instance).ok_or("missing instance box")?;
            let key = format!(
                "{text} {}×{}px, badge {}px at x={}, indicator {}, stack x={}",
                label.size.width(),
                label.size.height(),
                badge.width().to_px_f32().get(),
                badge.x().to_px_f32().get(),
                rect(row.indicator).is_some(),
                instance.x().to_px_f32().get()
            );
            *rows.entry(key).or_insert(0usize) += 1;
        }
        for &(instance, pair) in &self.orders {
            let key = SceneKey::virtual_node(&[instance], self.host);
            let host = source
                .source
                .get(key)
                .ok_or_else(|| format!("missing Slot host for {instance}"))?;
            let order = host
                .children
                .iter()
                .map(|child| {
                    pair.iter()
                        .position(|id| child.id() == *id)
                        .ok_or("unknown Slot content")
                })
                .collect::<Result<Vec<_>, _>>()?;
            *orders.entry(order).or_insert(0usize) += 1;
        }
        Ok(format!(
            "rows {rows:?}, slot orders {orders:?}, unapplied {}",
            source.unapplied_variant_patches
        ))
    }
}

/// A trace label carries the complete UTF-8 string separately from its measured geometry.
pub(super) fn label_key(payload: &TextPayload) -> Option<TextLayoutKey> {
    let mut bytes = [0; 16];
    let content = payload.content().as_bytes();
    bytes.get_mut(..content.len())?.copy_from_slice(content);
    Some(TextLayoutKey::from_bytes(bytes))
}

/// Fixed, single-line ASCII labels for the portable run.
pub(super) fn text(
    id: StableId,
    payload: &TextPayload,
    _: Option<&ModifierStack>,
    locked: bool,
    _: Option<f32>,
) -> Option<TextInput> {
    let mut node = NodeInput::new(id, Transform2D::identity());
    node.locked = locked;
    Some(TextInput {
        node,
        layout: label_key(payload)?,
        size: Size2::new(payload.content().len() as f32 * 8.0, 16.0).ok()?,
    })
}
