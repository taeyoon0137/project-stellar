//! Public properties of a component placed from another library (ADR-0221).
//!
//! Only what the library's author made public is listed. The library itself is never changed: an override belongs to the
//! placed instance in this project's document.

use stellar_commands::command::Command;
use stellar_commands::swap::SwapInstance;
use stellar_dependencies::library_snapshot::ExportVisibility;
use stellar_dependencies::ref_resolution::{LibraryGraphInstance, RefScope};
use stellar_document::component::definition::{ComponentLibrary, ComponentPropertyId};
use stellar_document::component::instance::OverrideKey;
use stellar_document::model::DocumentModel;
use stellar_document::records::NodePayload;
use stellar_project::library_refs::classify_component;

use crate::core_types::color::Color;
use crate::core_types::ids::StableId;
use crate::core_types::typed_value::TypedValue;

/// One property that the library's author made public.
#[derive(Debug, Clone, PartialEq)]
pub struct PublicProperty {
    /// Property ID in the library's definition.
    pub id: StableId,
    /// Display name.
    pub name: String,
    /// Declared type, such as `Color` or `Optional<String>`.
    pub value_type: String,
    /// The value that this instance sets, if any.
    pub override_value: Option<TypedValue>,
}

/// The public properties of `node` in the order of its definition. `None` when it is not an instance of a component from
/// exactly one library that is locked and available on this computer.
pub fn public_properties(
    own: &ComponentLibrary,
    libraries: &LibraryGraphInstance,
    model: &DocumentModel,
    node: StableId,
) -> Option<Vec<PublicProperty>> {
    let NodePayload::ComponentInstance(payload) = model.payload(node)? else {
        return None;
    };
    let origin = classify_component(own, libraries, payload.component());
    let component = libraries
        .component(&RefScope::Project, origin.external()?)
        .ok()?;
    let public = component
        .export()
        .properties
        .iter()
        .filter(|property| property.visibility == ExportVisibility::Public);
    Some(
        public
            .map(|property| PublicProperty {
                id: property.id,
                name: property.name.clone(),
                value_type: property.type_signature.clone(),
                override_value: payload.property_override(&direct(property.id)).cloned(),
            })
            .collect(),
    )
}

/// The command that sets a public color of `node`, or removes the instance's own value when `color` is `None`. `None`
/// when `property` is not a public color or already has this state. The usual library check still runs when the command
/// is applied.
pub fn set_public_color(
    own: &ComponentLibrary,
    libraries: &LibraryGraphInstance,
    model: &DocumentModel,
    node: StableId,
    property: StableId,
    color: Option<Color>,
) -> Option<Command> {
    public_properties(own, libraries, model, node)?
        .iter()
        .find(|shown| {
            shown.id == property && matches!(shown.value_type.as_str(), "Color" | "Optional<Color>")
        })?;
    let NodePayload::ComponentInstance(payload) = model.payload(node)? else {
        return None;
    };
    let (key, value) = (direct(property), color.map(TypedValue::Color));
    if payload.property_override(&key) == value.as_ref() {
        return None;
    }
    let mut payload = payload.clone();
    match value {
        Some(value) => payload.set_property_override(key, value),
        None => payload.remove_property_override(&key),
    };
    Some(Command::SwapInstance(SwapInstance { node, payload }))
}

fn direct(property: StableId) -> OverrideKey {
    OverrideKey::direct(ComponentPropertyId::new(property))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core_types::color::ColorSpace;
    use crate::core_types::order_key::OrderKey;
    use crate::core_types::reference::ComponentRef;
    use crate::export_png::fixture::{document, id, Variant};
    use stellar_dependencies::component_imports::ComponentImports;
    use stellar_dependencies::content_hash::ContentHashText;
    use stellar_dependencies::declaration::{
        DependencyDeclaration, LibraryId, LogicalName, RepositoryUrl, SourceKind, VersionSelector,
    };
    use stellar_dependencies::graph::DependencyPath;
    use stellar_dependencies::library_snapshot::{
        ExportFingerprint, ExportedComponent, ExportedProperty, LibraryExports, LibrarySnapshot,
        SnapshotLimits,
    };
    use stellar_dependencies::lock::{LockDocument, LockEntry};
    use stellar_dependencies::node::DeclNode;
    use stellar_dependencies::ref_resolution::DependencyScopes;
    use stellar_document::component::instance::ComponentInstancePayload;
    use stellar_document::records::NodeRecord;

    fn library() -> LibraryGraphInstance {
        let library_id = LibraryId::from_stable_id(id(900));
        let (name, repository) = (
            LogicalName::new("kit").unwrap(),
            RepositoryUrl::new("https://example.com/kit.git").unwrap(),
        );
        let commit = "a1".repeat(20).parse().unwrap();
        let hash = ContentHashText::from_sha256_digest([1; 32]);
        let entry = LockEntry {
            library_id,
            source: SourceKind::Git,
            repository: repository.clone(),
            requested: VersionSelector::Commit(commit),
            exact_commit: "a1".repeat(20).parse().unwrap(),
            content_hash: hash.clone(),
            schema_version: 1,
            dependency_path: DependencyPath::from_names(vec![name.clone()]),
            dependencies: Vec::new(),
        };
        let lock = LockDocument::from_node(&DeclNode::Mapping(vec![
            ("schema_version".into(), DeclNode::scalar("1")),
            ("resolved".into(), DeclNode::Sequence(vec![entry.to_node()])),
        ]))
        .unwrap();
        let property = |n, visibility| ExportedProperty {
            id: id(n),
            name: format!("p{n}"),
            type_signature: "Color".into(),
            visibility,
            default: ExportFingerprint::new(Vec::new()),
        };
        let button = ExportedComponent {
            id: ComponentRef::new(id(901)),
            name: "Button".into(),
            properties: vec![
                property(902, ExportVisibility::Public),
                property(903, ExportVisibility::Private),
            ],
            slots: Vec::new(),
            references: Vec::new(),
            context: ExportFingerprint::new(Vec::new()),
        };
        let exports = LibraryExports {
            components: vec![button],
            token_sets: Vec::new(),
        };
        let snapshot =
            LibrarySnapshot::new(entry.key(), hash, exports, &SnapshotLimits::default()).unwrap();
        let declaration = DependencyDeclaration {
            name,
            library_id,
            source: SourceKind::Git,
            repository,
            version: entry.requested,
            local_override: None,
            components: [ComponentRef::new(id(901))].into(),
        };
        LibraryGraphInstance::new(DependencyScopes::from_lock(&lock).unwrap(), [snapshot])
            .with_imports(ComponentImports::from_declarations(&[declaration]))
    }

    #[test]
    fn only_a_public_color_of_a_placed_library_component_can_change() {
        let (own, libraries) = (ComponentLibrary::new(), library());
        let mut model = document(Variant::Plain);
        model
            .insert_node(NodeRecord {
                id: id(20),
                parent: Some(id(10)),
                order_key: OrderKey::from_bytes(vec![0x20]).unwrap(),
                visible: true,
                locked: false,
                display_name: "Button".into(),
                payload: NodePayload::ComponentInstance(ComponentInstancePayload::new(
                    ComponentRef::new(id(901)),
                )),
            })
            .unwrap();
        let shown = public_properties(&own, &libraries, &model, id(20)).unwrap();
        assert_eq!(shown.len(), 1);
        assert_eq!((shown[0].id, &shown[0].override_value), (id(902), &None));

        let red = Color::new(ColorSpace::Srgb, 1.0, 0.0, 0.0, 1.0).unwrap();
        let change = |property, color| {
            set_public_color(&own, &libraries, &model, id(20), id(property), color)
        };
        assert!(change(903, Some(red)).is_none(), "private");
        assert!(change(902, None).is_none(), "nothing to reset");
        let command = change(902, Some(red)).unwrap();
        super::super::check_commands(&own, &libraries, &model, std::slice::from_ref(&command))
            .unwrap();
        let Command::SwapInstance(swap) = command else {
            panic!("unexpected command");
        };
        let value = swap.payload.property_override(&direct(id(902)));
        assert_eq!(value, Some(&TypedValue::Color(red)));
        assert!(public_properties(&own, &libraries, &model, id(11)).is_none());
    }
}
