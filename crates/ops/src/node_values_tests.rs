//! 저장한 Binding 값이 모든 내보내기와 조회에 같은 값으로 나오는지 보는 시험 (ADR-0163).

use std::path::Path;

use stellar_document::binding_record::{BindingOwner, BindingRecord};
use stellar_document::expressions::ast::{
    EnvironmentKey, ExprNode, ExprNodeId, ExpressionAst, ReferenceTarget,
};
use stellar_document::expressions::types::{ExpressionType, TypeSpec};
use stellar_document::frame::keys as frame_keys;
use stellar_export::request::ExportFormat;
use stellar_scene::document::{document_scene_source, SceneSourceOptions};
use stellar_scene::source::{SceneKey, SourceKind};
use stellar_target_profile::manifest::ProjectTargetProfiles;
use stellar_target_profile::profile::TargetProfileId;
use stellar_target_profile::registry::ProfileRegistryVersion;
use stellar_target_profile::spec::{AndroidApiLevel, AndroidProfile, DottedVersion, ProfileSpec};

use super::*;
use crate::core_types::value::FiniteF32;
use crate::export_native::{export_native, NativeTarget};
use crate::export_view::{prepare_view, ViewExportRequest};
use crate::query::node_values;
use crate::snapshot::open_snapshot;
use crate::test_support::{save_documents, scaffold_project, web_frame as fixture, TempDir};
use crate::web_frame::export_web_frame;

/// `node`의 왼쪽 위 radius를 환경 `api_level`로 정하는 binding.
fn radius_binding(node: u64) -> BindingRecord {
    let expr = ExprNodeId::new(fixture::id(900));
    BindingRecord {
        id: fixture::id(901),
        target: PropertyPath::with_keys(
            fixture::id(node),
            vec![frame_keys::BORDER_TOP_LEFT_RADIUS],
        ),
        value_type: TypeSpec::required(ExpressionType::Number),
        owner: BindingOwner::Node(fixture::id(node)),
        source: ExpressionAst::new(
            expr,
            vec![ExprNode::reference(
                expr,
                ReferenceTarget::Environment(EnvironmentKey::new(3)),
            )],
        )
        .unwrap(),
    }
}

/// 기본 Target Profile을 Android `api`로 둡니다.
fn set_android_api(root: &Path, api: u16) {
    use stellar_project::manifest::Manifest;
    let path = root.join("stellar.yaml");
    let text = std::fs::read_to_string(&path).unwrap();
    let mut manifest =
        Manifest::from_yaml(&stellar_project::yaml::load_restricted(&text).unwrap()).unwrap();
    let id = TargetProfileId::new("android").unwrap();
    manifest.target_profiles = ProjectTargetProfiles::new(
        vec![stellar_target_profile::spec::TargetProfile::new(
            id.clone(),
            ProfileRegistryVersion::new(1).unwrap(),
            ProfileSpec::Android(AndroidProfile {
                api_level: AndroidApiLevel::new(api).unwrap(),
                ui_system_version: DottedVersion::new(1, 7, 0),
            }),
        )],
        Some(id),
    )
    .unwrap();
    std::fs::write(&path, manifest.write().unwrap()).unwrap();
}

fn view_request(dir: &TempDir, view: u64, accept: bool) -> ViewExportRequest {
    ViewExportRequest {
        document: fixture::id(1),
        view: fixture::id(view),
        scale: 1.0,
        background: None,
        output: dir.path.join("out.png"),
        accept_issues: accept,
        omit_skipped: false,
    }
}

fn number(value: f32) -> crate::query::OpsValue {
    let value = TypedValue::Number(FiniteF32::new(value).unwrap());
    crate::query::OpsValue::Typed {
        type_tag: value.type_tag(),
        bytes: value.to_bytes(),
    }
}

#[test]
fn binding_values_follow_the_default_target_profile_in_every_path() {
    // 저장된 Binding 값이 render·web·조회에 같은 값으로 반영되고, 그 환경은 기본 Target Profile입니다(ADR-0163 결정 5,
    // ADR-0159 결정 4 개정). 이전에는 profile이 하나라도 있으면 web은 거부, render는 확인 필요였습니다.
    let dir = TempDir::new("final-values-profile");
    scaffold_project(&dir.path);
    let mut model = fixture::document();
    model.set_binding(radius_binding(13)).unwrap();
    save_documents(&dir.path, &[&model]);

    // profile 없음: api_level은 0입니다.
    let snapshot = open_snapshot(&dir.path).unwrap();
    let web = export_web_frame(&snapshot, fixture::id(1), fixture::id(3)).unwrap();
    assert!(web.html.is_some(), "{:?}", web.diagnostics);
    let detail = node_values(&snapshot, fixture::id(1), fixture::id(13)).unwrap();
    assert_eq!(detail.profile, None);
    assert_eq!(detail.values.len(), 1);
    assert_eq!(detail.values[0].source, "binding");
    assert_eq!(detail.values[0].value, number(0.0));

    // 기본 profile Android API 35: 모든 경로가 35입니다.
    set_android_api(&dir.path, 35);
    let snapshot = open_snapshot(&dir.path).unwrap();
    let web = export_web_frame(&snapshot, fixture::id(1), fixture::id(3)).unwrap();
    let html = web
        .html
        .as_deref()
        .unwrap_or_else(|| panic!("{:?}", web.diagnostics));
    assert!(html.contains("border-top-left-radius: 35px"), "{html}");
    assert!(web
        .diagnostics
        .iter()
        .any(|d| d.code == "target-profile" && !d.error));
    let detail = node_values(&snapshot, fixture::id(1), fixture::id(13)).unwrap();
    assert_eq!(detail.profile.as_deref(), Some("android"));
    assert_eq!(detail.values[0].value, number(35.0));
    // render: 확인 없이 준비되고(검사한 profile), scene 변환 입력은 같은 값입니다.
    let parsers = crate::parser_isolation::snapshot_parser_isolation(&snapshot);
    let prepared = prepare_view(
        &snapshot,
        &view_request(&dir, 3, false),
        ExportFormat::Png,
        &parsers,
    );
    assert!(prepared.is_ok(), "{:?}", prepared.err());
    let model = snapshot.document_model(fixture::id(1)).unwrap();
    let profile = project_profile(&snapshot).unwrap();
    let values = view_values(&model, None, fixture::id(10), profile.as_ref()).unwrap();
    let built = document_scene_source(
        &model,
        fixture::id(10),
        SceneSourceOptions {
            values: values.inputs(),
            ..SceneSourceOptions::default()
        },
    )
    .unwrap();
    match &built
        .source
        .get(SceneKey::node(fixture::id(13)))
        .unwrap()
        .kind
    {
        SourceKind::Frame(input) => {
            assert_eq!(input.corner_radii.components().0, 35.0)
        }
        other => panic!("{other:?}"),
    }
    // native는 대상 profile(Compose: API 35, iOS: api_level 0) 환경입니다.
    let compose = export_native(
        &snapshot,
        fixture::id(1),
        fixture::id(3),
        None,
        NativeTarget::Compose,
    )
    .unwrap();
    assert!(compose.source.is_some(), "{:?}", compose.diagnostics);
}

/// 컴포넌트 정의에 저장한 연결이 값 계산에 전달됩니다(ADR-0165 저장과 ADR-0163 계산의 이음매).
#[test]
fn stored_definition_bindings_reach_the_view_values() {
    use crate::core_types::order_key::OrderKey;
    use crate::core_types::property::PropertyKey;
    use crate::core_types::reference::{ComponentRef, NodeRef};
    use stellar_document::component::definition::{
        ComponentDefinition, ComponentPropertyId, DefinitionNode, DefinitionTree,
    };
    let component = ComponentRef::new(fixture::id(70));
    let mut tree = DefinitionTree::new(component);
    tree.insert(DefinitionNode {
        id: fixture::id(71),
        kind: stellar_document::node_kind::NodeKind::Frame,
        parent: None,
        order_key: OrderKey::from_bytes(vec![0x80]).unwrap(),
        visible: true,
        locked: false,
        display_name: "root".into(),
        payload: stellar_document::record_codec::encode_payload(
            &stellar_document::records::NodePayload::Frame(Default::default()),
        ),
    })
    .unwrap();
    let mut definition = ComponentDefinition::new(
        fixture::id(70),
        "Card".into(),
        NodeRef::new(fixture::id(71)),
    );
    definition
        .add_property(ComponentPropertyId::new(fixture::id(89)))
        .unwrap();
    let mut library = ComponentLibrary::new();
    library.insert(definition, tree).unwrap();
    let expr = ExprNodeId::new(fixture::id(95));
    library
        .set_binding(
            component,
            BindingRecord {
                id: fixture::id(94),
                target: PropertyPath::with_keys(fixture::id(71), vec![PropertyKey(0x0001)]),
                value_type: TypeSpec::required(ExpressionType::Boolean),
                owner: BindingOwner::Component(fixture::id(70)),
                source: ExpressionAst::new(
                    expr,
                    vec![ExprNode::reference(
                        expr,
                        ReferenceTarget::ComponentProperty(fixture::id(89)),
                    )],
                )
                .unwrap(),
            },
        )
        .unwrap();
    let values = view_values(&fixture::document(), Some(&library), fixture::id(10), None).unwrap();
    assert_eq!(values.links.for_node(fixture::id(71)).len(), 1);
}
