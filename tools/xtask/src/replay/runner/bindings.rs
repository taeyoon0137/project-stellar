//! Optional workload on the ordinary Variant replay. Each card after the
//! first two reads one visibility input. Every tenth target depends on a
//! changed input. The others read a stable one. No binding is persisted.

pub(super) mod layout;

use stellar_bindings::binding::{BindingId, BindingSet, ScopeOwner, ValueBinding};
use stellar_bindings::graph::{DependencyNode, NodeIndex, Producer};
use stellar_bindings::registry::TokenRegistry;
use stellar_bindings::scheduler::{BindingEvaluator, StaticSources, UpdateReport};
use stellar_core_types::reference::NodeRef;
use stellar_document::component::final_values::{BindingOutcome, BindingValues, ValueInputs};
use stellar_expressions::ast::{ExprNode, ExprNodeId, ExpressionAst, ReferenceTarget};
use stellar_expressions::types::{ExpressionType, TypeSpec};

use super::{
    frame_keys, node_keys, Color, ColorSpace, PropertyPath, StableId, TypedValue,
    VariantOverrideSet,
};

pub(super) struct Bindings {
    pub(super) layout: Option<layout::Workload>,
    set: BindingSet,
    sources: StaticSources,
    active: DependencyNode,
    evaluator: BindingEvaluator,
    values: BindingValues,
}

fn color(r: f32, g: f32, b: f32) -> Result<TypedValue, String> {
    Color::new(ColorSpace::Srgb, r, g, b, 1.0)
        .map(TypedValue::Color)
        .map_err(|e| e.to_string())
}

fn expression(
    source: PropertyPath,
    yes: TypedValue,
    no: TypedValue,
) -> Result<ExpressionAst, String> {
    let [root, input, on, off] = [1, 2, 3, 4].map(|n| ExprNodeId::new(StableId::new_v7(1, 0, n)));
    ExpressionAst::new(
        root,
        vec![
            ExprNode::if_else(root, input, on, off),
            ExprNode::reference(input, ReferenceTarget::Property(source)),
            ExprNode::literal(on, yes),
            ExprNode::literal(off, no),
        ],
    )
    .map_err(|e| e.to_string())
}

fn evaluate(set: &BindingSet, sources: &StaticSources) -> Result<BindingEvaluator, String> {
    BindingEvaluator::new(&TokenRegistry::new(), set, sources).map_err(|e| e.to_string())
}

fn collect(
    graph: &BindingEvaluator,
    order: &[NodeIndex],
    out: &mut BindingValues,
) -> Result<(), String> {
    for &index in order {
        let Some(Producer::Binding(id)) = graph.graph().producer(index) else {
            continue;
        };
        let DependencyNode::Property(path) = graph.graph().node(index) else {
            return Err("binding target is not a property".into());
        };
        let value = graph.value_at(index).as_ref().map_err(|e| e.to_string())?;
        if value.is_none() || graph.failure(graph.graph().node(index)).is_some() {
            return Err(format!("binding did not resolve at {path:?}"));
        }
        out.insert(
            path.clone(),
            BindingOutcome {
                binding: id.stable_id(),
                value: Some(value.clone()),
                failure: None,
            },
        );
    }
    Ok(())
}

impl Bindings {
    pub(super) fn new(
        cards: &[StableId],
        flow: Option<(&mut super::DocumentModel, StableId, bool)>,
    ) -> Result<Self, String> {
        if cards.len() < 3 {
            return Err("binding replay needs at least three visible cards".into());
        }
        let [active, stable] =
            [cards[0], cards[1]].map(|id| PropertyPath::with_keys(id, vec![node_keys::VISIBLE]));
        let colors = |path| expression(path, color(0.10, 0.25, 0.90)?, color(0.80, 0.30, 0.10)?);
        let affected = colors(active.clone())?;
        let unaffected = colors(stable.clone())?;
        let mut set = BindingSet::new();
        for (i, &card) in cards[2..].iter().enumerate() {
            let source = if i.is_multiple_of(10) {
                &affected
            } else {
                &unaffected
            };
            set.insert(ValueBinding::new(
                BindingId::new(StableId::new_v7(2, 0, i as u64)),
                PropertyPath::with_keys(card, vec![frame_keys::BACKGROUND]),
                source.clone(),
                TypeSpec::required(ExpressionType::Color),
                ScopeOwner::Node(NodeRef::new(card)),
            ))
            .map_err(|e| e.to_string())?;
        }
        let layout = flow
            .map(|(model, root, typeset)| {
                layout::Workload::install(model, root, &mut set, &active, typeset)
            })
            .transpose()?;
        let active = DependencyNode::Property(active);
        let sources = [active.clone(), DependencyNode::Property(stable)]
            .map(|node| {
                (
                    node,
                    (
                        TypeSpec::required(ExpressionType::Boolean),
                        Some(TypedValue::Boolean(true)),
                    ),
                )
            })
            .into_iter()
            .collect();
        let evaluator = evaluate(&set, &sources)?;
        let mut values = BindingValues::new();
        collect(&evaluator, evaluator.topological_order(), &mut values)?;
        Ok(Self {
            layout,
            set,
            sources,
            active,
            evaluator,
            values,
        })
    }

    pub(super) fn switch(
        &mut self,
        variant: Option<&VariantOverrideSet>,
    ) -> Result<UpdateReport, String> {
        let value = input(variant, &self.active);
        let report = self
            .evaluator
            .update_sources(vec![(self.active.clone(), Some(value))])
            .map_err(|e| e.to_string())?;
        collect(&self.evaluator, &report.order, &mut self.values)?;
        Ok(report)
    }

    pub(super) fn verify(
        &self,
        variant: Option<&VariantOverrideSet>,
        source: &super::DocumentSceneSource,
    ) -> Result<(), String> {
        let mut current = self.sources.clone();
        for (node, (_, value)) in &mut current {
            *value = Some(input(variant, node));
        }
        let full = evaluate(&self.set, &current)?;
        let mut expected = BindingValues::new();
        collect(&full, full.topological_order(), &mut expected)?;
        if expected != self.values {
            return Err("binding results differ from a new dependency graph".into());
        }
        // A matching expression result does not prove the scene consumed it.
        for (target, result) in expected.iter() {
            let id = target.root();
            let key = super::SceneKey::node(id);
            use super::SourceKind;
            let node = source
                .source
                .get(key)
                .ok_or_else(|| format!("missing binding target {id}"))?;
            let matched = match (&node.kind, result.value.as_ref().and_then(Option::as_ref)) {
                (SourceKind::Frame(frame), Some(TypedValue::Color(color))) => {
                    frame.background.as_ref() == Some(color)
                }
                (SourceKind::Frame(frame), Some(TypedValue::Length(width))) => {
                    frame.size.width() == width.get()
                }
                (SourceKind::Frame(frame), Some(TypedValue::Boolean(visible))) => {
                    frame.node.visible == *visible
                }
                (SourceKind::Text(text), Some(TypedValue::String(value))) => {
                    let content = text.layout.to_bytes();
                    std::str::from_utf8(&content).is_ok_and(|s| s.trim_end_matches('\0') == value)
                }
                _ => false,
            };
            if source.skipped.contains_key(&key) || !matched {
                return Err(format!(
                    "unapplied binding at {id} for {:?}, requested {:?}, got {:?}",
                    target.keys(),
                    result.value,
                    node.kind
                ));
            }
        }
        Ok(())
    }
}

fn input(variant: Option<&VariantOverrideSet>, source: &DependencyNode) -> TypedValue {
    variant
        .into_iter()
        .flat_map(|v| v.property_patches())
        .find(|(path, _)| matches!(source, DependencyNode::Property(key) if key == *path))
        .map(|(_, value)| value.clone())
        .unwrap_or(TypedValue::Boolean(true))
}

pub(super) fn with_options<R>(
    model: &super::DocumentModel,
    bindings: &Option<Bindings>,
    variant: Option<&VariantOverrideSet>,
    fresh: bool,
    use_options: impl for<'a> FnOnce(&'a super::DocumentModel, super::SceneSourceOptions<'a>) -> R,
) -> R {
    let layout = bindings.as_ref().and_then(|b| b.layout.as_ref());
    let Some(cache) = layout.and_then(|l| l.fonts.as_ref()) else {
        let mut text = layout::text;
        return use_options(
            model,
            super::SceneSourceOptions {
                variant,
                values: values(bindings),
                library: layout.map(|work| &work.library),
                text: layout.map(|_| &mut text as &mut stellar_scene::document::TextHook<'_>),
                ..super::SceneSourceOptions::default()
            },
        );
    };
    // A replay uses only the system chain, with no project font registrations.
    // The independent computation must not inherit any text metrics from
    // the incremental path. The read-only process font chain is shared.
    let separate = fresh.then(|| {
        std::cell::RefCell::new(stellar_runtime::canvas::CanvasCache::for_offline_layout())
    });
    let mut cache = separate.as_ref().unwrap_or(cache).borrow_mut();
    cache.with_layout_inputs(std::path::Path::new("."), model, |inputs| {
        let mut draw = |id,
                        payload: &stellar_document::text::TextPayload,
                        _: Option<&stellar_document::modifier::ModifierStack>,
                        locked,
                        width| {
            let mut input = inputs.text?.resolved_input(id, payload, locked, width)?;
            input.layout = layout::label_key(payload)?;
            Some(input)
        };
        use_options(
            model,
            super::SceneSourceOptions {
                variant,
                values: values(bindings),
                library: layout.map(|work| &work.library),
                text: Some(&mut draw),
                text_measure: inputs.text.map(|t| {
                    t as &dyn stellar_scene::document::layout::engine::intrinsic::TextLayoutHook
                }),
            },
        )
    })
}

pub(super) fn values(bindings: &Option<Bindings>) -> ValueInputs<'_> {
    ValueInputs {
        bindings: bindings.as_ref().map(|b| &b.values),
        links: None,
    }
}
