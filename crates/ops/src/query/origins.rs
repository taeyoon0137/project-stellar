//! Saved property values and the exact record or rule that supplied each one.
//! Runtime values use the same registry and expansion rules as the scene.
//! No file is reopened to look up a displayed name.

use super::{final_value, property_key_label, property_path_label, NodeFinalValues, QueryError};
use crate::core_types::ids::StableId;
use crate::core_types::property::PropertyPath;
use crate::core_types::typed_value::TypedValue;
use crate::snapshot::ProjectSnapshot;
use stellar_commands::change::node_keys;
use stellar_commands::detach::RegistryValues;
use stellar_document::component::definition::ComponentLibrary;
use stellar_document::component::expansion::{ExpandedNodeId, InstanceExpansion, SceneIndex};
use stellar_document::component::final_values::{
    apply_expanded_values, apply_scene_values, expanded_record, instance_unapplied, AppliedValues,
    ValueRegistry, ValueSource,
};
use stellar_document::model::DocumentModel;
use stellar_document::records::{NodePayload, NodeRecord};
use stellar_document::view_variant::resolver::{PatchKey, VariantResolution};
use stellar_project::document_io::source_v4::context::value_text;
use stellar_semantic_diff::{build::project_document_node, keys, value::SemanticValue};

mod inputs;
use inputs::Inputs;

/// One value, input reference or unapplied change at a particular use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValueOrigin {
    /// Node that declares the field. May be a virtual definition node.
    pub target: StableId,
    /// Outermost scene instance through the innermost definition instance.
    pub chain: Vec<StableId>,
    /// Component that owns a definition node, if any.
    pub component: Option<StableId>,
    /// Property name, including a nested path if present.
    pub path: String,
    /// Numeric property path or Slot ID.
    pub key: String,
    /// Final value, input to an expression, or diagnostic.
    pub kind: &'static str,
    /// Typed source notation or an explicit lossless fallback.
    pub value: Option<String>,
    /// Layer that supplied the value or the rejected edit.
    pub source: &'static str,
    /// Source node, winning rule, binding, property or token.
    pub origin: StableId,
    /// Instance holding an override or set declaring a token.
    pub owner: Option<StableId>,
    /// Binding, provision or computed token that refers to this input.
    pub via: Option<StableId>,
    /// Machine-readable diagnostic for an unresolved input or ignored edit.
    pub issue: Option<&'static str>,
    /// Reason, or a human-readable declaration name.
    pub detail: Option<String>,
}

/// Applied patches, matched Variant rules in application order and property origins.
#[derive(Debug, Clone, PartialEq)]
pub struct ValueOrigins {
    /// Compatibility view of non-stored values and diagnostics.
    pub summary: NodeFinalValues,
    /// Rules matching the selected assignment. The winner can differ per property.
    pub matched: Vec<StableId>,
    /// Scene node first, followed by expanded content in projection order.
    pub rows: Vec<ValueOrigin>,
    /// Independent component sources used by this projection. Recheck before serving another page.
    pub component_source_hash: Option<stellar_storage::hash::ContentHash>,
    /// Text-source locations captured at the same revision. Missing for a
    /// cache ahead of its source, external packages or ambiguous IDs.
    pub spans: stellar_project::document_io::source_v4::span::SpanTable,
}

/// Inspect a node of a particular saved View at its base or a named Variant.
pub fn value_origins(
    snapshot: &ProjectSnapshot,
    document: StableId,
    view: StableId,
    node: StableId,
    variant: Option<StableId>,
) -> Result<ValueOrigins, QueryError> {
    use stellar_project::document_io::{session::OpenPlan, source_v4::span::declaration_spans};
    let mut report = resolve(snapshot, document, node, Some((view, variant)))?;
    if matches!(snapshot.open_plan(), OpenPlan::Cache | OpenPlan::FromText) {
        if let Some(files) = snapshot.source_files() {
            let ids = std::iter::once(node)
                .chain(report.rows.iter().map(ValueOrigin::declaration))
                .collect();
            report.spans = declaration_spans(&files.files, &ids);
        }
    }
    Ok(report)
}

pub(super) fn resolve(
    snapshot: &ProjectSnapshot,
    document: StableId,
    node: StableId,
    selection: Option<(StableId, Option<StableId>)>,
) -> Result<ValueOrigins, QueryError> {
    let mut model = snapshot.document_model(document)?;
    let mut record = model
        .record(node)
        .ok_or(QueryError::UnknownNode { document, node })?;
    let index = SceneIndex::from_model(&model);
    let mut root = node;
    while let Some(parent) = index.parent(root) {
        root = parent;
    }
    let (resolution, overrides) = if let Some((view, variant)) = selection {
        if !model
            .definition()
            .pages
            .iter()
            .flat_map(|p| &p.views)
            .any(|v| v.id == view && v.root_frame == root)
        {
            return Err(QueryError::UnknownNode { document, node });
        }
        crate::export_view::apply_variant(&mut model, view, variant)
            .map_err(|e| QueryError::Projection(e.to_string()))?
    } else {
        Default::default()
    };
    let (profile, profile_issue) = match crate::node_values::project_profile(snapshot) {
        Ok(profile) => (profile, None),
        Err(issue) => (None, Some(issue.to_string())),
    };
    let (library, component_source_hash) = match crate::component_source::resolved_library(snapshot)
    {
        Ok((library, files)) => {
            let hash = selection.and_then(|_| {
                stellar_project::document_io::component_source::source_set_hash(files.into_values())
                    .ok()
            });
            (Some(library), hash)
        }
        Err(_) => (None, None),
    };
    let (inputs, sets, tokens) = crate::node_values::evaluated_snapshot(
        snapshot,
        &model,
        library.as_ref(),
        root,
        profile.as_ref(),
    )
    .map_err(QueryError::Projection)?;
    let mut result = ValueOrigins {
        summary: NodeFinalValues {
            revision: snapshot.revision(),
            document,
            node,
            profile: profile.map(|p| p.id.as_str().to_owned()),
            profile_issue,
            values: Vec::new(),
            unapplied: Vec::new(),
        },
        matched: resolution.matched.iter().map(|id| id.stable_id()).collect(),
        rows: Vec::new(),
        component_source_hash,
        spans: Default::default(),
    };
    let empty = ComponentLibrary::new();
    let sources = Sources {
        model: &model,
        library: library.as_ref().unwrap_or(&empty),
        resolution: &resolution,
        inputs: selection
            .is_some()
            .then(|| Inputs::new(&sets, &tokens, &inputs.bindings)),
    };
    let (visibility, scene) = crate::node_values::scene_inputs(&overrides, &inputs.bindings);
    if let Some(&visible) = visibility.get(&node) {
        record.visible = visible;
    }
    let mut applied = apply_scene_values(&mut record, scene.node(node), &RegistryValues);
    applied.unapplied.extend(inputs.unreadable_on(&model, node));
    for (target, _) in overrides.structure_patches() {
        if target == node || root == node {
            let mut row = sources.row(target, &[], None, ValueSource::Variant);
            row.path = "structure".into();
            row.origin = sources
                .winner(&PatchKey::Structure(target))
                .unwrap_or(target);
            row.reject("unsupported-structure", None);
            result.rows.push(row);
        }
    }
    if !matches!(record.payload, NodePayload::ComponentInstance(_)) {
        sources.collect(
            &mut result,
            &record,
            &[],
            applied,
            visibility.contains_key(&node),
        )?;
        return Ok(result);
    }
    let slots = crate::node_values::slot_projection(&model, library.as_ref(), root, &overrides);
    let rejected: std::collections::BTreeMap<_, _> = slots
        .rejected()
        .iter()
        .map(|group| (group.instance, group.reason.clone()))
        .collect();
    let index = SceneIndex::projected_model(&model, &slots);
    if let Some(payload) = index.payload_value(node) {
        record.payload = payload.into_owned();
    }
    let expansion = match InstanceExpansion::new(sources.library, &index, node) {
        Ok(expansion) => expansion,
        Err(error) => {
            sources.collect(
                &mut result,
                &record,
                &[],
                applied,
                visibility.contains_key(&node),
            )?;
            sources.expansion_issue(&mut result, node, &[], error.to_string());
            return Ok(result);
        }
    };
    applied.unapplied.extend(instance_unapplied(
        expansion.entry(),
        node,
        expansion.payload(),
        &inputs.links,
        node,
    ));
    sources.collect(
        &mut result,
        &record,
        &[],
        applied,
        visibility.contains_key(&node),
    )?;
    sources.slots(&mut result, &record, &[], rejected.get(&node));
    let ids = match expansion.walk() {
        Ok(ids) => ids,
        Err(error) => {
            sources.expansion_issue(&mut result, node, &[], error.to_string());
            return Ok(result);
        }
    };
    for id in ids {
        let (target, chain): (_, &[_]) = match &id {
            ExpandedNodeId::Owned(id) if selection.is_some() => (*id, &[]),
            ExpandedNodeId::Owned(_) => continue,
            ExpandedNodeId::Virtual { instances, source } => (*source, instances),
        };
        let expanded = match expansion.node(&id) {
            Ok(value) => value,
            Err(error) => {
                sources.expansion_issue(&mut result, target, chain, error.to_string());
                continue;
            }
        };
        let Some(payload) = expanded.payload_value() else {
            sources.expansion_issue(
                &mut result,
                target,
                chain,
                "Invalid component payload".into(),
            );
            continue;
        };
        let mut value = expanded_record(&expanded, payload.into_owned());
        value.display_name = expanded.display_name().to_owned();
        let visible = visibility.get(&target).filter(|_| chain.is_empty());
        if let Some(&flag) = visible {
            value.visible = flag;
        }
        let mut applied = apply_expanded_values(
            &expansion,
            &id,
            &mut value,
            &inputs.links,
            Some(&scene),
            &RegistryValues,
        );
        if chain.is_empty() {
            applied
                .unapplied
                .extend(inputs.unreadable_on(&model, target));
        }
        sources.collect(&mut result, &value, chain, applied, visible.is_some())?;
        sources.slots(&mut result, &value, chain, rejected.get(&target));
    }
    Ok(result)
}

struct Sources<'a> {
    model: &'a DocumentModel,
    library: &'a ComponentLibrary,
    resolution: &'a VariantResolution,
    inputs: Option<Inputs<'a>>,
}

impl ValueOrigin {
    /// The override is written on the instance. Its property ID refers to the
    /// interface, which can live in another component file.
    pub fn declaration(&self) -> StableId {
        if self.source == "override" {
            self.owner.unwrap_or(self.origin)
        } else {
            self.origin
        }
    }

    fn reject(&mut self, issue: &'static str, detail: Option<String>) {
        self.kind = "diagnostic";
        self.issue = Some(issue);
        self.detail = detail.filter(|text| !text.is_empty());
        self.value = None;
    }
}

impl Sources<'_> {
    fn winner(&self, patch: &PatchKey) -> Option<StableId> {
        self.resolution
            .applied
            .get(patch)
            .map(|(rule, _)| rule.stable_id())
    }

    fn row(
        &self,
        target: StableId,
        chain: &[StableId],
        path: Option<&PropertyPath>,
        source: ValueSource,
    ) -> ValueOrigin {
        let component = (!chain.is_empty())
            .then(|| self.library.owner_of(target).map(|id| id.id()))
            .flatten();
        let (source, origin, owner) = match source {
            ValueSource::Stored if chain.is_empty() => ("stored", target, None),
            ValueSource::Stored => ("definition", target, None),
            ValueSource::Variant => (
                "variant",
                path.and_then(|p| self.winner(&PatchKey::Property(p.clone())))
                    .unwrap_or(target),
                None,
            ),
            ValueSource::Override { instance, property } => {
                ("override", property.stable_id(), Some(instance))
            }
            ValueSource::Binding { binding } => ("binding", binding, None),
        };
        ValueOrigin {
            target,
            chain: chain.to_vec(),
            component,
            path: path.map(name).unwrap_or_default(),
            key: path.map(property_key_label).unwrap_or_default(),
            kind: "value",
            value: None,
            source,
            origin,
            owner,
            via: None,
            issue: None,
            detail: None,
        }
    }

    fn expansion_issue(
        &self,
        result: &mut ValueOrigins,
        target: StableId,
        chain: &[StableId],
        detail: String,
    ) {
        let mut row = self.row(target, chain, None, ValueSource::Stored);
        row.reject("unavailable-component", Some(detail));
        result.rows.push(row);
    }

    fn slots(
        &self,
        result: &mut ValueOrigins,
        record: &NodeRecord,
        chain: &[StableId],
        rejected: Option<&String>,
    ) {
        if self.inputs.is_none() {
            return;
        }
        let NodePayload::ComponentInstance(payload) = &record.payload else {
            return;
        };
        let mut slots: std::collections::BTreeSet<_> =
            payload.slot_overrides().map(|(slot, _)| slot).collect();
        for key in self.resolution.applied.keys() {
            if let PatchKey::Slot(instance, slot) = key {
                if *instance == record.id {
                    slots.insert(*slot);
                }
            }
        }
        for slot in slots {
            let mut row = self.row(record.id, chain, None, ValueSource::Stored);
            row.path = "slot".into();
            row.key = slot.stable_id().to_string();
            if let Some(origin) = self.winner(&PatchKey::Slot(record.id, slot)) {
                if let Some(reason) = rejected {
                    let mut issue = row.clone();
                    issue.source = "variant";
                    issue.origin = origin;
                    issue.reject("rejected-slot-change", Some(reason.clone()));
                    result.rows.push(issue);
                } else {
                    row.source = "variant";
                    row.origin = origin;
                }
            }
            row.value = Some(
                payload
                    .slot_override(slot)
                    .map_or_else(|| "default".into(), |value| ids(value.content())),
            );
            result.rows.push(row);
        }
    }

    fn collect(
        &self,
        result: &mut ValueOrigins,
        record: &NodeRecord,
        chain: &[StableId],
        applied: AppliedValues,
        visible: bool,
    ) -> Result<(), QueryError> {
        let node = record.id;
        let definition = (!chain.is_empty()).then_some(node);
        result
            .summary
            .values
            .extend(applied.applied.iter().map(|patch| {
                let mut field = final_value(node, chain, definition, patch);
                if patch.source == ValueSource::Variant {
                    field.origin = self
                        .winner(&PatchKey::Property(PropertyPath::with_keys(
                            node,
                            vec![patch.key],
                        )))
                        .unwrap_or(node);
                }
                field
            }));
        if let Some(inputs) = &self.inputs {
            let fields = project_document_node(result.summary.document, record)
                .map_err(|e| QueryError::Projection(e.to_string()))?;
            let mut rows = std::collections::BTreeMap::new();
            for (path, value) in fields.properties() {
                let key = match path.keys() {
                    [keys::VISIBLE] => node_keys::VISIBLE,
                    [keys::LOCKED] => node_keys::LOCKED,
                    [keys::DISPLAY_NAME] => node_keys::DISPLAY_NAME,
                    [keys::instance::SLOT_OVERRIDES] => continue,
                    [key] if path.tail().is_none() => *key,
                    _ => {
                        rows.insert(path.clone(), (semantic(value), ValueSource::Stored));
                        continue;
                    }
                };
                let value = RegistryValues
                    .read(record, key)
                    .as_ref()
                    .map(typed)
                    .unwrap_or_else(|| semantic(value));
                let source = if visible && key == node_keys::VISIBLE {
                    ValueSource::Variant
                } else {
                    ValueSource::Stored
                };
                rows.insert(PropertyPath::with_keys(node, vec![key]), (value, source));
            }
            for patch in &applied.applied {
                let value = RegistryValues
                    .read(record, patch.key)
                    .as_ref()
                    .map(typed)
                    .unwrap_or_else(|| typed(&patch.value));
                rows.insert(
                    PropertyPath::with_keys(node, vec![patch.key]),
                    (value, patch.source),
                );
            }
            let mut seen = std::collections::BTreeSet::new();
            for (path, (value, source)) in rows {
                let mut row = self.row(node, chain, Some(&path), source);
                row.value = Some(value);
                if let ValueSource::Binding { binding } = source {
                    seen.insert(binding);
                    inputs.trace(self, &row, &mut result.rows);
                }
                result.rows.push(row);
            }
            let mut nested = self.resolution.applied.keys().filter_map(|key| match key {
                PatchKey::Property(path)
                    if path.root() == node
                        && (path.keys().len() != 1 || path.tail().is_some())
                        && inputs
                            .bindings
                            .get(path)
                            .is_none_or(|outcome| outcome.value.is_none()) =>
                {
                    Some(path)
                }
                _ => None,
            });
            for issue in &applied.unapplied {
                let target = issue.definition.unwrap_or(issue.node);
                let path = match issue.source {
                    ValueSource::Binding{binding} => self.model.binding(binding).map(|r| r.target.clone()),
                    ValueSource::Variant if issue.reason == stellar_document::component::final_values::UnappliedReason::NestedPath => nested.next().cloned(),
                    _ => None,
                }.or_else(|| issue.key.map(|key| PropertyPath::with_keys(target,vec![key])));
                let mut row = self.row(target, chain, path.as_ref(), issue.source);
                row.reject(issue.reason.code(), Some(issue.detail.clone()));
                if let ValueSource::Binding { binding } = issue.source {
                    if seen.insert(binding) {
                        inputs.trace(self, &row, &mut result.rows);
                    }
                }
                result.rows.push(row);
            }
        }
        result.summary.unapplied.extend(applied.unapplied);
        Ok(())
    }
}

fn name(path: &PropertyPath) -> String {
    match path.keys() {
        [node_keys::VISIBLE] if path.tail().is_none() => "visible".into(),
        [node_keys::LOCKED] if path.tail().is_none() => "locked".into(),
        [node_keys::DISPLAY_NAME] if path.tail().is_none() => "display-name".into(),
        _ => property_path_label(path),
    }
}

fn ids(values: &[StableId]) -> String {
    format!(
        "ids [{}]",
        values
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

fn typed(value: &TypedValue) -> String {
    value_text(value).unwrap_or_else(|| format!("typed {}", hex(&value.to_bytes())))
}

fn semantic(value: &SemanticValue) -> String {
    match value {
        SemanticValue::Bool(v) => format!("boolean {v}"),
        SemanticValue::Uint(v) => format!("uint {v}"),
        SemanticValue::Text(v) => format!("string {v}"),
        SemanticValue::Id(v) => format!("id {v}"),
        SemanticValue::Ids(v) => ids(v),
        SemanticValue::Floats(v) => format!(
            "numbers [{}]",
            v.iter()
                .map(|n| n.get().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ),
        SemanticValue::Typed(v) => typed(v),
        SemanticValue::Bytes(v) => format!("bytes {}", hex(v)),
    }
}
