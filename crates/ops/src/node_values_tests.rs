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
use crate::test_support::{
    save_documents, save_text_document, scaffold_project, web_frame as fixture, TempDir,
};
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
        variant: None,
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

/// An alias takes the value at its end, also through a Context value. A cycle or an ID defined in two sets affects only the
/// bindings that read it.
#[test]
fn token_aliases_resolve_and_broken_tokens_stay_local() {
    use crate::core_types::color::{Color, ColorSpace};
    use stellar_document::context::key::{ContextKey, ContextScope};
    use stellar_document::context::provision::{ContextOwner, ContextProvision};
    use stellar_project::document_io::source_v4::token::TokenSource;
    let read = |at: u64, token: u64| {
        let expr = ExprNodeId::new(fixture::id(at));
        let target = ReferenceTarget::Token(TokenRef::new(fixture::id(token)));
        ExpressionAst::new(expr, vec![ExprNode::reference(expr, target)]).unwrap()
    };
    let color = TypeSpec::required(ExpressionType::Color);
    let alias = |id: u64, to: u64| ComputedTokenSource {
        id: fixture::id(id),
        name: format!("alias {id}"),
        value_type: color,
        default: read(id + 100, to),
    };
    let red = TypedValue::Color(Color::new(ColorSpace::Srgb, 1.0, 0.0, 0.0, 1.0).unwrap());
    let literal = |id: u64| TokenSource {
        id: fixture::id(id),
        name: format!("color {id}"),
        expression: fixture::id(id + 100),
        value: red.clone(),
    };
    let set = |id: u64, tokens, computed| TokenSetSource {
        id: fixture::id(id),
        name: format!("set {id}"),
        tokens,
        computed,
    };
    // 501 -> 502 -> 503 (red), 504 <-> 505, and 506 in both sets.
    let sets = [
        set(
            590,
            vec![literal(503), literal(506)],
            vec![alias(501, 502), alias(502, 503), alias(504, 505)],
        ),
        set(591, vec![literal(506)], vec![alias(505, 504)]),
    ];
    let mut model = fixture::document();
    // Context key 700 is white by default. Element 10 provides token 501 for it, and element 11 reads the key.
    let white = TypedValue::Color(Color::new(ColorSpace::Srgb, 1.0, 1.0, 1.0, 1.0).unwrap());
    let default = ExprNodeId::new(fixture::id(701));
    let default = ExpressionAst::new(default, vec![ExprNode::literal(default, white)]).unwrap();
    let key = ContextKey::new(
        fixture::id(700),
        "ink",
        ContextScope::Project,
        color,
        default,
    );
    let owner = ContextOwner::View(fixture::id(3));
    let (provider, value) = (fixture::id(10), read(703, 501));
    let provision =
        ContextProvision::new(fixture::id(702), owner, provider, fixture::id(700), value);
    let mut context = model.context().clone();
    context.insert_key(key.unwrap()).unwrap();
    context.insert_provision(provision.unwrap()).unwrap();
    model.replace_context(context);
    let ink = PropertyPath::with_keys(fixture::id(11), vec![frame_keys::BACKGROUND]);
    let expr = ExprNodeId::new(fixture::id(704));
    let source = ReferenceTarget::Context(fixture::id(700));
    model
        .set_binding(BindingRecord {
            id: fixture::id(705),
            target: ink.clone(),
            value_type: color,
            owner: BindingOwner::Node(fixture::id(11)),
            source: ExpressionAst::new(expr, vec![ExprNode::reference(expr, source)]).unwrap(),
        })
        .unwrap();
    let mut paths = Vec::new();
    for (at, (node, token)) in [(10, 501), (12, 504), (13, 506)].into_iter().enumerate() {
        let target = PropertyPath::with_keys(fixture::id(node), vec![frame_keys::BACKGROUND]);
        model
            .set_binding(BindingRecord {
                id: fixture::id(900 + at as u64),
                target: target.clone(),
                value_type: color,
                owner: BindingOwner::Node(fixture::id(node)),
                source: read(950 + at as u64, token),
            })
            .unwrap();
        paths.push(target);
    }
    let dir = TempDir::new("token-values");
    scaffold_project(&dir.path);
    save_text_document(&dir.path, &model);
    std::fs::create_dir_all(dir.path.join("design/tokens")).unwrap();
    for set in &sets {
        let path = format!("design/tokens/{}.stellar.yaml", set.id);
        std::fs::write(dir.path.join(path), token::encode(set).unwrap()).unwrap();
    }
    let snapshot = open_snapshot(&dir.path).unwrap();
    assert_eq!(project_token_sets(&snapshot).len(), 2);
    let model = snapshot.document_model(fixture::id(1)).unwrap();
    let values = snapshot_values(&snapshot, &model, None, fixture::id(10), None).unwrap();
    let outcome = |path: &PropertyPath| values.bindings.get(path).unwrap();
    assert_eq!(outcome(&ink).value, Some(Some(red.clone())));
    assert_eq!(outcome(&paths[0]).value, Some(Some(red.clone())));
    assert!(outcome(&paths[1]).failure.is_some());
    assert!(outcome(&paths[2]).failure.is_some());
    let site = crate::context::ContextSite::scene(fixture::id(11));
    let report = crate::context::read_snapshot_context(&snapshot, fixture::id(1), Some(&site));
    let resolved = report.unwrap().site.unwrap().resolutions.remove(0);
    let text = stellar_project::document_io::source_v4::context::value_text(&red);
    assert_eq!((resolved.value, resolved.error), (text, None));
}

/// A Variant export draws the Variant's color, next to a binding the Variant does not touch, without a confirmation.
#[test]
fn a_named_variant_changes_the_export_and_the_preview() {
    use crate::core_types::color::{Color, ColorSpace};
    use crate::export_png::view::{prepare_view_png, ViewPngRequest};
    use crate::export_view::preview_node;
    use stellar_commands::change::node_keys;
    use stellar_document::component::variant_override::VariantOverrideSet;
    use stellar_document::view_variables::model_from_parts;
    use stellar_document::view_variant::condition::VariantCondition;
    use stellar_document::view_variant::resolver::{ViewVariant, ViewVariantId};
    use stellar_document::view_variant::variable::{VariableValue, ViewVariable, ViewVariableId};
    let (variable, variant) = (ViewVariableId::new(fixture::id(600)), fixture::id(601));
    let flag = |value| VariableValue::Value(TypedValue::Boolean(value));
    let boolean = TypeSpec::required(ExpressionType::Boolean);
    let compact = ViewVariable::new(variable, "compact".into(), boolean, flag(false), []).unwrap();
    let blue = Color::new(ColorSpace::Srgb, 0.0, 0.0, 1.0, 1.0).unwrap();
    let mut patches = VariantOverrideSet::new();
    let path = |node, key| PropertyPath::with_keys(fixture::id(node), vec![key]);
    patches.set_property(path(13, frame_keys::BACKGROUND), TypedValue::Color(blue));
    patches.set_property(path(12, node_keys::VISIBLE), TypedValue::Boolean(false));
    let rule = ViewVariant::new(
        ViewVariantId::new(variant),
        VariantCondition::new().equals(variable, flag(true)),
        patches,
    );
    let mut model = fixture::document();
    model.set_binding(radius_binding(10)).unwrap();
    let view = fixture::id(3);
    model
        .set_view_variants(model_from_parts(view, [compact], [rule]).unwrap())
        .unwrap();
    let dir = TempDir::new("variant-export");
    scaffold_project(&dir.path);
    save_text_document(&dir.path, &model);
    let snapshot = open_snapshot(&dir.path).unwrap();

    let background = |variant| {
        let base = view_request(&dir, 3, false);
        let request = ViewPngRequest {
            document: base.document,
            view: base.view,
            variant,
            scale: base.scale,
            profile: "srgb".into(),
            background: None,
            output: base.output,
            accept_issues: false,
            omit_skipped: false,
        };
        let prepared = prepare_view_png(&snapshot, &request).unwrap();
        let mut stack: Vec<_> = prepared
            .export
            .capture()
            .roots()
            .iter()
            .map(|r| r.node().clone())
            .collect();
        while let Some(node) = stack.pop() {
            if node.source() == fixture::id(13) {
                return format!("{:?}", node.paint().get().layers);
            }
            stack.extend(node.children().cloned());
        }
        panic!("missing node");
    };
    assert_ne!(background(None), background(Some(variant)));
    let shown = |variant| preview_node(&snapshot, fixture::id(1), view, fixture::id(12), variant);
    assert!(shown(None).unwrap().visible);
    let hidden = shown(Some(variant)).unwrap();
    assert!(!hidden.visible && hidden.issues.is_empty());
    assert_eq!(hidden.matched, [variant]);
    assert!(shown(Some(fixture::id(999))).is_err());
}
