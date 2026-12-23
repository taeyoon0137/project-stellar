//! V.10.4 다중 파일 텍스트 원본: 전체 의미 corpus 왕복과 거부 규칙.

#[path = "common/golden.rs"]
mod golden;

use std::collections::BTreeMap;

use golden::golden_document;
use stellar_assets::media_type::MediaType;
use stellar_assets::record::{AssetRecord, SourceMetadata};
use stellar_core_types::ids::StableId;
use stellar_core_types::order_key::OrderKey;
use stellar_core_types::reference::{ComponentRef, NodeRef};
use stellar_core_types::typed_value::TypedValue;
use stellar_core_types::value::Length;
use stellar_document::component::definition::{
    ComponentDefinition, ComponentLibrary, ComponentPropertyId, DefinitionNode, DefinitionTree,
};
use stellar_document::component::instance::{ComponentInstancePayload, OverrideKey};
use stellar_document::frame::FramePayload;
use stellar_document::model::DocumentModel;
use stellar_document::modifier::ModifierKind;
use stellar_document::node_kind::NodeKind;
use stellar_document::record_codec::encode_payload;
use stellar_document::records::{NodePayload, NodeRecord};
use stellar_document::shape::ShapeKind;
use stellar_document::text::TextPayload;
use stellar_document::text_styles::DocumentTextStyles;
use stellar_project::document_io::source_v4::project::{decode, encode, TextProject};
use stellar_project::document_io::source_v4::token::{TokenSetSource, TokenSource};
use stellar_storage::hash::ContentHash;

fn sid(n: u64) -> StableId {
    StableId::new_v7(9_000_000 + n, 0, n)
}

fn library() -> ComponentLibrary {
    let mut library = ComponentLibrary::new();
    let component = sid(1);
    let root = sid(2);
    let mut definition = ComponentDefinition::new(component, "Card".into(), NodeRef::new(root));
    definition
        .local_tokens_mut()
        .insert(stellar_core_types::reference::TokenRef::new(sid(40)));
    let mut tree = DefinitionTree::new(definition.reference());
    let node = |id, kind, parent, payload: &NodePayload| DefinitionNode {
        id,
        kind,
        parent,
        order_key: OrderKey::between(None, None),
        visible: true,
        locked: false,
        display_name: "Part".into(),
        payload: encode_payload(payload),
    };
    tree.insert(node(
        root,
        NodeKind::Frame,
        None,
        &NodePayload::Frame(FramePayload::default()),
    ))
    .unwrap();
    tree.insert(node(
        sid(3),
        NodeKind::Text,
        Some(root),
        &NodePayload::Text(TextPayload::empty(0)),
    ))
    .unwrap();
    library.insert(definition, tree).unwrap();
    library
}

fn tokens() -> Vec<TokenSetSource> {
    vec![TokenSetSource {
        id: sid(30),
        name: "Brand Space".into(),
        tokens: vec![TokenSource {
            id: sid(40),
            name: "space/4".into(),
            expression: sid(41),
            value: TypedValue::Length(Length::new(16.0).unwrap()),
        }],
        computed: Vec::new(),
    }]
}

fn images() -> BTreeMap<StableId, AssetRecord> {
    BTreeMap::from([(
        sid(50),
        AssetRecord::new(
            ContentHash::compute(b"png"),
            MediaType::new("image/png").unwrap(),
            3,
            Some(SourceMetadata::project("assets/hero.png").unwrap()),
        ),
    )])
}

fn project(document: DocumentModel) -> TextProject {
    TextProject {
        document,
        components: library(),
        token_sets: tokens(),
        images: images(),
    }
}

fn assert_round_trip(project: &TextProject) -> BTreeMap<String, String> {
    let encoded = encode(project).unwrap();
    let decoded = decode(&encoded.files).unwrap();
    assert_eq!(
        decoded.semantic_key().unwrap(),
        project.semantic_key().unwrap()
    );
    // 같은 의미는 같은 파일 집합·bytes입니다.
    assert_eq!(encode(&decoded).unwrap(), encoded);
    encoded.files
}

/// golden 문서 `i`에 컴포넌트 instance node 하나와 명시한 Text style 표를 더합니다.
fn document_with_instance_and_styles(i: u64) -> DocumentModel {
    let mut document = golden_document(i);
    let nodes = document.to_records().unwrap().nodes;
    let root = nodes[0].clone();
    let last = nodes.iter().map(|n| &n.order_key).max();
    let mut instance = ComponentInstancePayload::new(ComponentRef::new(sid(1)));
    instance.set_property_override(
        OverrideKey::direct(ComponentPropertyId::new(sid(61))),
        TypedValue::Boolean(true),
    );
    document
        .insert_node(NodeRecord {
            id: sid(60),
            parent: Some(root.id),
            order_key: OrderKey::between(last, None),
            payload: NodePayload::ComponentInstance(instance),
            ..root
        })
        .unwrap();
    document.replace_text_styles(DocumentTextStyles::initial(sid(100)));
    document
}

#[test]
fn full_semantic_corpus_round_trips_through_text_files() {
    // 두 문서가 함께 모든 node·도형·modifier 종류, 여러 페이지·View, 기본·명시 Text style 표를 담습니다.
    let documents = [golden_document(11), document_with_instance_and_styles(4)];
    let records = documents.each_ref().map(|d| d.to_records().unwrap());
    let nodes = || records.iter().flat_map(|r| &r.nodes);
    for kind in NodeKind::ALL {
        assert!(nodes().any(|n| n.payload.kind() == kind), "{kind:?}");
    }
    for kind in ShapeKind::ALL {
        assert!(
            nodes().any(|n| matches!(&n.payload, NodePayload::Shape(s) if s.kind() == kind)),
            "{kind:?}"
        );
    }
    for kind in ModifierKind::ALL {
        assert!(
            records
                .iter()
                .flat_map(|r| &r.modifier_stacks)
                .any(|stack| stack.entries().iter().any(|entry| entry.kind == kind)),
            "{kind:?}"
        );
    }
    assert_eq!(records[0].definition.pages.len(), 2);
    assert!(records[0].definition.pages[0].views.len() > 1);
    assert_ne!(
        records[0].definition.text_styles.is_empty(),
        records[1].definition.text_styles.is_empty()
    );

    for document in documents {
        assert_round_trip(&project(document));
    }
}

#[test]
fn unreferenced_duplicate_or_unknown_files_and_fields_are_rejected() {
    let files = encode(&project(golden_document(1))).unwrap().files;
    let view = files
        .keys()
        .find(|p| p.starts_with("pages/"))
        .unwrap()
        .clone();
    let mut extra = files.clone();
    extra.insert("pages/stale/old.stellar.yaml".into(), files[&view].clone());
    let mut unknown = files.clone();
    unknown.insert("notes/readme.stellar.yaml".into(), "x: y\n".into());
    let mut missing = files.clone();
    missing.remove(&view);
    let mut no_catalog = files.clone();
    no_catalog.remove("assets/catalog.stellar.yaml");
    let mut field = files.clone();
    field.insert(
        view.clone(),
        files[&view].replacen("    kind: frame\n", "    kind: frame\n    future: x\n", 1),
    );
    let mut version = files.clone();
    version.insert(
        "document.stellar.yaml".into(),
        files["document.stellar.yaml"].replacen("\"4\"", "\"5\"", 1),
    );
    for (case, broken) in [
        ("extra", extra),
        ("unknown", unknown),
        ("missing", missing),
        ("no-catalog", no_catalog),
        ("field", field),
        ("version", version),
    ] {
        assert!(decode(&broken).is_err(), "{case}");
    }
}
