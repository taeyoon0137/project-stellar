//! 공개 포맷 동결 전 검증(V.10.4, ADR-0131 결정 5).
//!
//! 텍스트 원본이 쓰는 모든 파일 종류(문서·View·Frame 하위 파일·catalog·Context·컴포넌트 정의·interface·리터럴·계산
//! token·추가 root 문서)를 한 프로젝트에 담아 다음을 고정합니다.
//!
//! 1. 새로 더한 파일 종류(interface·계산 token·추가 root 문서 목록)의 golden bytes. 바꾸려면
//!    `STELLAR_TEXT_SOURCE_BLESS=1`로 다시 쓰고 diff를 검토합니다.
//! 2. 같은 프로젝트는 같은 파일 집합·bytes이고, 다시 읽은 의미가 같습니다.
//! 3. 어느 파일의 어느 한 줄을 지워도 읽기가 거부하거나 의미가 달라집니다. 같은 의미로 읽히는 줄은 생략하면 기본값으로
//!    읽는 줄(ADR-0082·ADR-0086)뿐이고, 그 입력을 다시 쓰면 원래 canonical bytes로 돌아옵니다(의미 하나 = 정규형 하나).

use std::collections::BTreeMap;

use stellar_core_types::ids::StableId;
use stellar_core_types::reference::{ComponentRef, TokenRef};
use stellar_core_types::typed_value::TypedValue;
use stellar_core_types::value::Length;
use stellar_document::component::definition::{ComponentLibrary, ComponentPropertyId};
use stellar_document::component::event::EventKind;
use stellar_document::component::property::{ComponentProperty, PropertyVisibility};
use stellar_document::component::state_machine::{
    ActionSpec, PropertyScope, SemanticAction, SemanticActionId, StateMachine, StateVariable,
    StateVariableId, TransitionId, TransitionSpec, Trigger,
};
use stellar_document::context::fixtures::{ComponentBuilder, SceneBuilder};
use stellar_document::expressions::ast::{ExprNode, ExprNodeId, ExpressionAst, ReferenceTarget};
use stellar_document::expressions::types::{ExpressionType, TypeSpec};

use super::documents;
use super::project::{decode, encode, TextProject};
use super::tests::{golden_model, sid};
use super::token::{ComputedTokenSource, TokenSetSource, TokenSource};

/// Property(public Boolean)·Slot·상태 머신(action·Property 참조 초기값 변수·transition)을 가진 컴포넌트 library.
pub(crate) fn interface_library(sid: fn(u64) -> StableId) -> ComponentLibrary {
    let literal = |seed: u64, value: TypedValue| {
        let root = ExprNodeId::new(sid(seed));
        ExpressionAst::new(root, vec![ExprNode::literal(root, value)]).unwrap()
    };
    let component = ComponentRef::new(sid(500));
    let mut library = ComponentLibrary::new();
    let property = ComponentPropertyId::new(sid(510));
    // 정의 Property 선언은 builder 밖에서 합니다(builder는 Slot만 선언).
    let mut declared = ComponentLibrary::new();
    ComponentBuilder::new(sid(500), "Toggle", sid(501))
        .frame(sid(502), sid(501))
        .frame(sid(503), sid(502))
        .slot(sid(520), sid(502))
        .register(&mut declared);
    let entry = declared.get(component).unwrap();
    let mut definition = entry.definition().clone();
    definition.add_property(property).unwrap();
    let tree = entry.tree().clone();
    let slots: Vec<_> = entry.slots().cloned().collect();
    library.insert(definition, tree).unwrap();
    library
        .add_property(
            component,
            ComponentProperty::new(
                property,
                "initiallyOn".into(),
                TypeSpec::required(ExpressionType::Boolean),
                literal(511, TypedValue::Boolean(true)),
                PropertyVisibility::Public,
            )
            .unwrap(),
        )
        .unwrap();
    for slot in slots {
        library.add_slot(component, slot).unwrap();
    }
    let entry = library.get(component).unwrap();
    let scope = PropertyScope::new(entry);
    let mut machine = StateMachine::new();
    machine
        .add_action(SemanticAction::new(SemanticActionId::new(sid(530)), "pressed".into()).unwrap())
        .unwrap();
    let initial = {
        let root = ExprNodeId::new(sid(541));
        ExpressionAst::new(
            root,
            vec![ExprNode::reference(
                root,
                ReferenceTarget::ComponentProperty(sid(510)),
            )],
        )
        .unwrap()
    };
    machine
        .add_variable(
            StateVariable::new(
                StateVariableId::new(sid(540)),
                "on".into(),
                TypeSpec::required(ExpressionType::Boolean),
                initial,
                &scope,
            )
            .unwrap(),
        )
        .unwrap();
    machine
        .add_transition(
            entry,
            TransitionSpec {
                id: TransitionId::new(sid(550)),
                trigger: Trigger::Event {
                    kind: EventKind::Activate,
                    source: sid(501),
                },
                condition: None,
                actions: vec![
                    ActionSpec::SetState {
                        variable: StateVariableId::new(sid(540)),
                        value: literal(551, TypedValue::Boolean(false)),
                    },
                    ActionSpec::Emit {
                        action: SemanticActionId::new(sid(530)),
                    },
                ],
            },
        )
        .unwrap();
    library.set_state_machine(component, machine).unwrap();
    library
}

fn tokens() -> Vec<TokenSetSource> {
    let reference = {
        let root = ExprNodeId::new(sid(613));
        ExpressionAst::new(
            root,
            vec![ExprNode::reference(
                root,
                ReferenceTarget::Token(TokenRef::new(sid(602))),
            )],
        )
        .unwrap()
    };
    vec![TokenSetSource {
        id: sid(600),
        name: "Brand".into(),
        tokens: vec![TokenSource {
            id: sid(602),
            name: "space/4".into(),
            expression: sid(612),
            value: TypedValue::Length(Length::new(16.0).unwrap()),
        }],
        computed: vec![ComputedTokenSource {
            id: sid(603),
            name: "space/gutter".into(),
            value_type: TypeSpec::required(ExpressionType::Length),
            default: reference,
        }],
    }]
}

fn extra_document() -> stellar_document::model::DocumentModel {
    SceneBuilder::new(sid(701), sid(702), sid(703), sid(710))
        .frame(sid(711), sid(710))
        .build()
}

/// 모든 파일 종류를 담은 프로젝트의 파일 집합.
fn full_project_files() -> (TextProject, BTreeMap<String, String>) {
    let project = TextProject {
        document: golden_model(),
        components: interface_library(sid),
        token_sets: tokens(),
        images: Default::default(),
    };
    let mut files = encode(&project).unwrap().files;
    files.extend(documents::encode(project.document.document_id(), &[extra_document()]).unwrap());
    (project, files)
}

fn golden(name: &str, actual: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/document_io/source_v4/golden")
        .join(name);
    if std::env::var_os("STELLAR_TEXT_SOURCE_BLESS").is_some() {
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "{}: {e} (STELLAR_TEXT_SOURCE_BLESS=1로 만듦)",
            path.display()
        )
    });
    assert_eq!(actual, expected, "{name} golden bytes");
}

#[test]
fn new_file_kinds_have_fixed_golden_bytes() {
    let (_, files) = full_project_files();
    let pick = |prefix: &str| {
        files
            .iter()
            .find(|(path, _)| path.starts_with(prefix))
            .map(|(_, text)| text.as_str())
            .unwrap_or_else(|| panic!("{prefix} 파일이 없음"))
    };
    // 식 문장을 쓰는 파일은 schema 5입니다(ADR-0161). `*-v4` golden은 옛 hex 표기의 읽기 fixture로 남깁니다.
    golden("interface-v5.stellar.yaml", pick("interfaces/"));
    golden("tokens-v5.stellar.yaml", pick("tokens/"));
    golden("documents-v4.stellar.yaml", pick(documents::DOCUMENTS_PATH));
}

/// 검증 기준(ADR-0161 결정 4): ADR-0161 이전에 쓴 schema 4 파일(식을 `ast` hex로 씀)은 그대로 읽히고 의미가 같으며,
/// 다시 쓰면 식 문장을 쓴 schema 5 파일입니다. 새 파일에는 canonical bytes hex 줄이 없습니다.
#[test]
fn schema_four_hex_files_still_read_and_rewrite_as_formulas() {
    let (project, files) = full_project_files();
    let fixture = |name: &str| {
        std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("src/document_io/source_v4/golden")
                .join(name),
        )
        .unwrap()
    };
    let mut old = files.clone();
    for (prefix, name) in [
        ("interfaces/", "interface-v4.stellar.yaml"),
        ("tokens/", "tokens-v4.stellar.yaml"),
    ] {
        let path = files
            .keys()
            .find(|p| p.starts_with(prefix))
            .unwrap()
            .clone();
        let text = fixture(name);
        assert!(
            text.contains("schema_version: \"4\"") && text.contains("_ast: ")
                || text.contains("ast: ")
        );
        old.insert(path, text);
    }
    assert_ne!(old, files);
    let decoded = decode(&old).unwrap();
    assert_eq!(
        decoded.semantic_key().unwrap(),
        project.semantic_key().unwrap()
    );
    let rewritten = encode(&decoded).unwrap().files;
    for (path, text) in &rewritten {
        assert_eq!(files.get(path), Some(text), "{path}");
    }
    for (path, text) in &files {
        for line in text.lines() {
            let longest_hex = line
                .split(|c: char| !c.is_ascii_hexdigit())
                .map(str::len)
                .max()
                .unwrap_or(0);
            assert!(longest_hex < 40, "{path}: hex 줄 {line}");
        }
    }
}
