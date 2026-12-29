//! Where a saved component and its public properties are used.

use crate::core_types::ids::StableId;
use crate::core_types::reference::ComponentRef;
use crate::revision::ProjectRevision;
use crate::snapshot::ProjectSnapshot;
use crate::text_source::TextSourceOperationError as Error;
use stellar_document::component::definition::{
    ComponentDefinitionError, ComponentEntry, ComponentLibrary,
};
use stellar_document::component::instance::ComponentInstancePayload;
use stellar_document::component::override_rules::{check_override, PropertyOverrideError};
use stellar_document::node_kind::NodeKind;
use stellar_document::records::NodePayload;
use stellar_project::document_io::session::{
    decode_extra_documents, decode_source_with_extras, OpenPlan, SourceFiles,
};
use stellar_project::document_io::source_v4::{
    context, documents, interface, project,
    span::{node_spans, SpanTable},
};
use stellar_project::yaml::{
    load_restricted, load_restricted_located, Located, YamlValue as Value,
};
use stellar_storage::hash::ContentHash;

/// Public declarations and direct instance sites in a single saved source set.
#[derive(Debug)]
pub struct ComponentUses {
    /// Project owning the lookup and its cursors.
    pub project: StableId,
    /// Revision pinned by the read snapshot.
    pub revision: ProjectRevision,
    /// Includes interface files, component trees and all saved documents.
    pub source_digest: ContentHash,
    /// Selected definition ID, independent of its display name.
    pub component: StableId,
    /// Definition, public properties in declaration order, then direct uses.
    pub entries: Vec<Value>,
}

fn record(fields: Vec<(&str, Value)>) -> Value {
    Value::Mapping(
        fields
            .into_iter()
            .map(|(key, value)| (Value::scalar(key), value))
            .collect(),
    )
}

// Node IDs are scoped to their owner. An additional root may reuse a primary
// document's node ID. Look up positions only in the corresponding source subtree.
fn sites(source: &SourceFiles, folder: &str) -> SpanTable {
    source
        .files
        .range(folder.to_owned()..)
        .take_while(|(path, _)| path.starts_with(folder))
        .flat_map(|(path, text)| node_spans(path, text))
        .collect()
}

fn document_folders(source: &SourceFiles) -> Result<Vec<String>, Error> {
    let mut folders = vec!["pages/".to_string()];
    if let Some(index) = source.files.get(documents::DOCUMENTS_PATH) {
        let invalid = || Error::Invalid("Cannot locate saved document roots".into());
        let value = load_restricted(index).map_err(|_| invalid())?;
        for item in value
            .get("documents")
            .and_then(Value::as_sequence)
            .ok_or_else(invalid)?
        {
            let root = item
                .as_scalar()
                .and_then(|path| path.strip_suffix(project::DOCUMENT_PATH))
                .ok_or_else(invalid)?;
            folders.push(format!("{root}pages/"));
        }
    }
    Ok(folders)
}

fn site(spans: &SpanTable, node: StableId, mut fields: Vec<(&str, Value)>) -> Value {
    fields.push(("node", Value::scalar(node.to_string())));
    if let Some(span) = spans.get(&node) {
        fields.push(("file", Value::scalar(&span.file)));
        fields.push(("line", Value::scalar(span.start_line.to_string())));
    }
    record(fields)
}

// The interface decoder validates the IDs and types. Locate the original declaration
// in those same bytes so formulas, literal spellings and the line all refer to this edit.
fn public_properties(
    source: &SourceFiles,
    entry: &ComponentEntry,
    entries: &mut Vec<Value>,
) -> Result<(), Error> {
    let definition = entry.definition();
    if definition.properties().is_empty() {
        return Ok(());
    }
    let file = interface::interface_path(definition)?;
    let invalid = || Error::Invalid("Cannot locate saved component properties".into());
    let text = source.files.get(&file).ok_or_else(invalid)?;
    let (value, locations) = load_restricted_located(text).map_err(|_| invalid())?;
    let Located::Mapping {
        entries: fields, ..
    } = locations
    else {
        return Err(invalid());
    };
    let (properties, locations) = value
        .as_mapping()
        .ok_or_else(invalid)?
        .iter()
        .zip(fields)
        .find_map(|((key, value), (_, at))| {
            (key.as_scalar() == Some("properties")).then_some((value, at))
        })
        .ok_or_else(invalid)?;
    let Located::Sequence { items, .. } = locations else {
        return Err(invalid());
    };
    let properties = properties.as_sequence().ok_or_else(invalid)?;
    if properties.len() != definition.properties().len() || properties.len() != items.len() {
        return Err(invalid());
    }
    for ((id, value), location) in definition.properties().iter().zip(properties).zip(items) {
        let saved_id = value
            .get("id")
            .and_then(Value::as_scalar)
            .and_then(|text| text.parse::<StableId>().ok())
            .ok_or_else(invalid)?;
        if saved_id != id.stable_id() {
            return Err(invalid());
        }
        if entry.property(*id).ok_or_else(invalid)?.is_public() {
            entries.push(record(vec![
                ("kind", Value::scalar("public-property")),
                ("property", Value::scalar(id.stable_id().to_string())),
                ("declaration", value.clone()),
                ("file", Value::scalar(&file)),
                ("line", Value::scalar(location.first().line.to_string())),
            ]));
        }
    }
    Ok(())
}

fn override_diagnostic(error: &PropertyOverrideError) -> Option<&'static str> {
    match error {
        PropertyOverrideError::NestedAccess { .. } => Some("nested-access"),
        PropertyOverrideError::UnknownProperty { .. } => Some("unknown-property"),
        PropertyOverrideError::PrivateProperty { .. } => Some("private-property"),
        PropertyOverrideError::ValueTypeMismatch { .. } => Some("value-type-mismatch"),
        _ => None,
    }
}

// Keep an orphan override at its recorded site. Never resolve it by property name.
fn collect_instance(
    entry: &ComponentEntry,
    spans: &SpanTable,
    owner: (&'static str, StableId),
    node: StableId,
    instance: &ComponentInstancePayload,
    entries: &mut Vec<Value>,
) -> Result<(), Error> {
    if instance.component() != entry.definition().reference() {
        return Ok(());
    }
    let mut overrides = Vec::new();
    for (key, value) in instance.property_overrides() {
        let saved = context::value_text(value)
            .ok_or_else(|| Error::Unsupported("Unsupported saved override type".into()))?;
        let mut fields = vec![
            (
                "property",
                Value::scalar(key.property().stable_id().to_string()),
            ),
            ("value", Value::scalar(saved)),
        ];
        if let Err(error) = check_override(entry, node, key, value) {
            let code =
                override_diagnostic(&error).ok_or_else(|| Error::Invalid(error.to_string()))?;
            fields.push(("diagnostic", Value::scalar(code)));
        }
        if !key.is_direct() {
            fields.push((
                "path",
                Value::Sequence(
                    key.path()
                        .iter()
                        .map(|id| Value::scalar(id.to_string()))
                        .collect(),
                ),
            ));
        }
        overrides.push(record(fields));
    }
    entries.push(site(
        spans,
        node,
        vec![
            ("kind", Value::scalar("instance")),
            (owner.0, Value::scalar(owner.1.to_string())),
            ("overrides", Value::Sequence(overrides)),
        ],
    ));
    Ok(())
}

// A property can become private or disappear while a saved nested
// instance still references it. Keep this projection local to inspection.
// Never hand it to the editor, renderer, or snapshot cache.
fn inspect_broken_overrides(source: &SourceFiles) -> Option<project::TextProject> {
    // The document and catalog do not depend on interface declarations.
    // Parse those declarations separately from the very same pinned bytes.
    let files = source
        .files
        .iter()
        .filter(|(path, _)| !interface::is_interface_path(path))
        .map(|(path, text)| (path.clone(), text.clone()))
        .collect();
    let mut project = project::decode(&files).ok()?;
    drop(files);
    let library = &mut project.components;
    for (path, text) in &source.files {
        if interface::is_interface_path(path) {
            interface::apply(library, path, text).ok()?;
        }
    }
    // Only recover errors that collect_instance can report at the use site.
    // The strict decoder checks state encapsulation after nested overrides.
    let Err(ComponentDefinitionError::PropertyOverride(error)) =
        ComponentLibrary::decode(&library.encode())
    else {
        return None;
    };
    override_diagnostic(&error)?;
    for entry in library.iter() {
        for transition in entry.state_machine().transitions() {
            library
                .check_state_encapsulation(entry.definition().reference(), &transition.to_spec())
                .ok()?;
        }
    }
    Some(project)
}

/// Read declaration sites and direct reverse references from one saved text snapshot.
/// A newer cache cannot safely supply uses for an older interface file.
pub fn component_uses(
    snapshot: &ProjectSnapshot,
    component: StableId,
) -> Result<Option<ComponentUses>, Error> {
    if snapshot.open_plan() == OpenPlan::Forward {
        return Err(Error::Unsupported(
            "The saved source is behind the cache".into(),
        ));
    }
    let diagnostic = snapshot.source_diagnostic();
    if let Some(problem) = diagnostic {
        if problem.code != "invalid-source" || snapshot.source_files().is_none() {
            return Err(Error::Invalid(problem.to_string()));
        }
    }
    let source = snapshot
        .source_files()
        .ok_or_else(|| Error::Unsupported("Component uses require a saved text project".into()))?;
    // A FromText snapshot exposes only its primary document. Reuse that model
    // and library, but still include every extra root from the pinned files.
    let decoded;
    let (library, primary, extras) = if let Some(problem) = diagnostic {
        let project =
            inspect_broken_overrides(source).ok_or_else(|| Error::Invalid(problem.to_string()))?;
        let extras = decode_extra_documents(source, project.document.document_id())?;
        decoded = project.components;
        (&decoded, project.document, extras)
    } else if let Some(existing) = snapshot.decoded_library() {
        let document = snapshot
            .documents()
            .first()
            .ok_or_else(|| Error::Invalid("Missing primary document".into()))?;
        let primary = snapshot
            .document_model(document.id)
            .map_err(Error::Document)?;
        (
            &existing.components,
            primary,
            decode_extra_documents(source, document.id)?,
        )
    } else {
        let (project, extras) = decode_source_with_extras(source)?;
        decoded = project.components;
        (&decoded, project.document, extras)
    };
    let Some(entry) = library.get(ComponentRef::new(component)) else {
        return Ok(None);
    };
    let spans = sites(source, "components/");
    let definition = entry.definition();
    let mut entries = vec![site(
        &spans,
        definition.root.id(),
        vec![
            ("kind", Value::scalar("definition")),
            ("name", Value::scalar(definition.display_name())),
        ],
    )];
    public_properties(source, entry, &mut entries)?;
    let folders = document_folders(source)?;
    if folders.len() != extras.len() + 1 {
        return Err(Error::Invalid("Inconsistent document roots".into()));
    }
    for (document, folder) in std::iter::once(&primary).chain(&extras).zip(folders) {
        let inbound = document.references().inbound(component);
        if inbound.is_empty() {
            continue;
        }
        let document_sites = sites(source, &folder);
        for node in inbound {
            if let Some(NodePayload::ComponentInstance(instance)) = document.payload(node) {
                collect_instance(
                    entry,
                    &document_sites,
                    ("document", document.document_id()),
                    node,
                    instance,
                    &mut entries,
                )?;
            }
        }
    }
    for owner in library.iter() {
        for node in owner
            .tree()
            .iter()
            .filter(|node| node.kind == NodeKind::ComponentInstance)
        {
            let instance = ComponentInstancePayload::decode(&node.payload)
                .map_err(|error| Error::Invalid(error.to_string()))?;
            collect_instance(
                entry,
                &spans,
                ("owner_component", owner.definition().id),
                node.id,
                &instance,
                &mut entries,
            )?;
        }
    }
    Ok(Some(ComponentUses {
        project: snapshot.project_id(),
        revision: snapshot.revision(),
        component,
        source_digest: source.base.digest(),
        entries,
    }))
}
