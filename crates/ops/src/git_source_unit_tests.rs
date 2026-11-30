//! 컴포넌트 interface·추가 root 문서의 원본 단위 stage 시험(실제 Git, ADR-0145 결정 2).

use std::collections::BTreeMap;
use std::path::Path;

use stellar_document::component::definition::{ComponentLibrary, ComponentPropertyId};
use stellar_document::component::property::{ComponentProperty, PropertyVisibility};
use stellar_document::context::fixtures::{ComponentBuilder, SceneBuilder};
use stellar_document::expressions::ast::{ExprNode, ExprNodeId, ExpressionAst};
use stellar_document::expressions::types::{ExpressionType, TypeSpec};
use stellar_document::model::DocumentModel;
use stellar_git_porcelain::fixture::GitFixture;
use stellar_project::document_io::session::{
    decode_extra_documents, decode_source, read_source, SourceLibrary,
};
use stellar_project::document_io::source_v4::documents;
use stellar_project::document_io::source_v4::project::{encode, TextProject};

use super::*;
use crate::core_types::reference::ComponentRef;
use crate::core_types::typed_value::TypedValue;
use crate::test_support::scaffold_project;

fn sid(n: u64) -> StableId {
    StableId::new_v7(1_780_000_000_000 + n, 0x0145, n)
}

/// 문서 이름(`title`, 추가 문서 폴더 slug의 바탕)과 Frame 이름(`frame`)을 정한 문서.
fn named(base: u64, title: &str, frame: &str) -> DocumentModel {
    let mut model = SceneBuilder::new(sid(base + 1), sid(base + 2), sid(base + 3), sid(base + 10))
        .frame(sid(base + 11), sid(base + 10))
        .build();
    model
        .set_display_name(sid(base + 11), frame.into())
        .unwrap();
    let mut records = model.to_records().unwrap();
    records.definition.rename(title.into());
    DocumentModel::from_records(records).unwrap().0
}

fn document(base: u64, frame: &str) -> DocumentModel {
    let title = match base {
        0 => "main",
        100 => "about",
        _ => "help",
    };
    named(base, title, frame)
}

fn same(a: &DocumentModel, b: &DocumentModel) -> bool {
    documents::semantic(a).unwrap() == documents::semantic(b).unwrap()
}

/// Property 하나(public Boolean, 기본값 `on`)를 가진 컴포넌트 `Toggle`.
pub(super) fn toggle_library(on: bool) -> ComponentLibrary {
    let component = ComponentRef::new(sid(500));
    let property = ComponentPropertyId::new(sid(510));
    let mut declared = ComponentLibrary::new();
    ComponentBuilder::new(sid(500), "Toggle", sid(501))
        .frame(sid(502), sid(501))
        .register(&mut declared);
    let entry = declared.get(component).unwrap();
    let mut definition = entry.definition().clone();
    definition.add_property(property).unwrap();
    let mut library = ComponentLibrary::new();
    library.insert(definition, entry.tree().clone()).unwrap();
    let root = ExprNodeId::new(sid(511));
    library
        .add_property(
            component,
            ComponentProperty::new(
                property,
                "initiallyOn".into(),
                TypeSpec::required(ExpressionType::Boolean),
                ExpressionAst::new(root, vec![ExprNode::literal(root, TypedValue::Boolean(on))])
                    .unwrap(),
                PropertyVisibility::Public,
            )
            .unwrap(),
        )
        .unwrap();
    library
}

/// 첫 문서·컴포넌트(interface 포함)·추가 root 문서 원본을 `design/`에 씁니다(원본 집합 전체를 바꿈).
fn write_source(root: &Path, components: &ComponentLibrary, extra: &[DocumentModel]) {
    let first = document(0, "Main");
    let primary = first.document_id();
    let project = TextProject {
        document: first,
        components: components.clone(),
        token_sets: Vec::new(),
        images: Default::default(),
    };
    let mut files: BTreeMap<String, String> = encode(&project).unwrap().files;
    files.extend(documents::encode(primary, extra).unwrap());
    let design = root.join("design");
    let _ = std::fs::remove_dir_all(&design);
    for (relative, text) in files {
        let path = design.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

fn unit(path: &str) -> SourceUnit {
    SourceUnit::File(GitPath::from_bytes(path.as_bytes()))
}

fn design_files(root: &Path, prefix: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![root.join(prefix)];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push(
                    path.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    out.sort();
    out
}

/// index tree의 원본 파일 집합(`design/` 기준).
fn index_source(session: &GitSession) -> stellar_project::document_io::session::SourceFiles {
    let index = read_index_snapshot(session.git(), session.root()).unwrap();
    let temp = session.temp().unwrap();
    let tree =
        materialize_snapshot(session.git(), session.root(), &index.entries, temp.path()).unwrap();
    read_source(tree.root()).unwrap().expect("index 원본")
}

#[test]
fn interface_files_belong_to_their_component_unit_and_document_folders_are_units() {
    for (path, expected) in [
        (
            "design/interfaces/Toggle-0123456789ab.stellar.yaml",
            Some(unit("design/components/Toggle-0123456789ab.stellar.yaml")),
        ),
        (
            "design/documents.stellar.yaml",
            Some(unit("design/documents.stellar.yaml")),
        ),
        (
            "design/documents/about/document.stellar.yaml",
            Some(unit("design/documents/about/document.stellar.yaml")),
        ),
        (
            "design/documents/about/pages/home/main.stellar.yaml",
            Some(unit("design/documents/about/document.stellar.yaml")),
        ),
        (
            "design/documents/about/pages/home/main/hero.stellar.yaml",
            Some(unit("design/documents/about/document.stellar.yaml")),
        ),
        (
            "design/interfaces/nested/x.stellar.yaml",
            Some(SourceUnit::Generation),
        ),
        (
            "design/documents/.stellar.yaml",
            Some(SourceUnit::Generation),
        ),
    ] {
        assert_eq!(SourceUnit::of_path(path.as_bytes()), expected, "{path}");
    }
    // 단위 이름은 묶음의 대표 경로만 받습니다.
    for bad in [
        "file:design/interfaces/Toggle-0123456789ab.stellar.yaml",
        "file:design/documents/about/pages/home/main.stellar.yaml",
    ] {
        assert!(bad.parse::<GitItem>().is_err(), "{bad}");
    }
    for good in [
        "file:design/documents.stellar.yaml",
        "file:design/documents/about/document.stellar.yaml",
    ] {
        assert!(good.parse::<GitItem>().is_ok(), "{good}");
    }
}

/// 컴포넌트 단위는 interface 파일을 함께 stage합니다. 새 추가 root 문서 폴더만 고르면 목록 파일을 동반으로
/// 요구하고, 승인하면 둘이 함께 들어갑니다. 이미 있는 추가 문서 폴더 하나만 바꾼 단위는 목록을 요구하지 않고 그
/// 폴더만 바꿉니다.
#[test]
fn component_interfaces_and_extra_documents_stage_as_their_own_units() {
    let Some(fx) = GitFixture::with_system_git("ops-stage-interface-documents").unwrap() else {
        panic!("system Git required");
    };
    scaffold_project(fx.work());
    let about = document(100, "About");
    write_source(
        fx.work(),
        &toggle_library(true),
        std::slice::from_ref(&about),
    );
    fx.commit_all("base").unwrap();
    let interfaces = design_files(fx.work(), "design/interfaces");
    assert_eq!(interfaces.len(), 1, "{interfaces:?}");
    let component = interfaces[0].replacen("design/interfaces/", "design/components/", 1);

    // 작업 트리: interface 기본값 변경, About 문서 이름 변경, 새 Help 문서.
    let renamed = document(100, "About us");
    let help = document(200, "Help");
    write_source(
        fx.work(),
        &toggle_library(false),
        &[document(100, "About us"), document(200, "Help")],
    );
    let session = GitSession::open(fx.gated(), fx.work()).unwrap();
    let status = session.status(&StatusRequest::default()).unwrap();
    let units: Vec<&SourceUnit> = status.units.iter().map(|u| &u.unit).collect();
    for expected in [
        unit(&component),
        unit("design/documents.stellar.yaml"),
        unit("design/documents/about/document.stellar.yaml"),
        unit("design/documents/help/document.stellar.yaml"),
    ] {
        assert!(units.contains(&&expected), "{expected} 없음: {units:?}");
    }
    assert!(
        !units.contains(&&SourceUnit::Generation),
        "원본 파일 변경이 generation 묶음으로 보이면 안 됨: {units:?}"
    );

    // 컴포넌트 단위 = 정의 + interface.
    session
        .stage(vec![GitItem::Unit(unit(&component))], Vec::new())
        .unwrap();
    let staged = index_source(&session);
    let (_, library) = SourceLibrary::split(decode_source(&staged).unwrap());
    let entry = library.components.get(ComponentRef::new(sid(500))).unwrap();
    let property = entry.property(ComponentPropertyId::new(sid(510))).unwrap();
    assert_eq!(
        property.default_expression(),
        toggle_library(false)
            .get(ComponentRef::new(sid(500)))
            .unwrap()
            .property(ComponentPropertyId::new(sid(510)))
            .unwrap()
            .default_expression(),
        "interface 변경이 컴포넌트 단위로 들어감"
    );
    assert!(session.validate_staged().unwrap().is_valid());

    // 새 문서 폴더만: 목록 파일 동반 요구, index는 그대로.
    let help_unit = unit("design/documents/help/document.stellar.yaml");
    let list_unit = unit("design/documents.stellar.yaml");
    let before = read_index_snapshot(session.git(), session.root()).unwrap();
    match session.stage(vec![GitItem::Unit(help_unit.clone())], Vec::new()) {
        Err(GitError::CompanionRequired { units, .. }) => {
            assert_eq!(units, BTreeSet::from([list_unit.clone()]));
        }
        other => panic!("동반 요구여야 함: {other:?}"),
    }
    assert_eq!(
        read_index_snapshot(session.git(), session.root()).unwrap(),
        before
    );
    session
        .stage(
            vec![GitItem::Unit(help_unit)],
            vec![GitItem::Unit(list_unit)],
        )
        .unwrap();
    let staged = index_source(&session);
    let primary = decode_source(&staged).unwrap().document.document_id();
    let extra = decode_extra_documents(&staged, primary).unwrap();
    assert_eq!(extra.len(), 2);
    assert!(same(&extra[0], &about), "About 변경은 아직 작업 트리에만");
    assert!(same(&extra[1], &help));
    assert!(session.validate_staged().unwrap().is_valid());

    // 이미 있는 문서 폴더 하나: 목록을 요구하지 않습니다.
    session
        .stage(
            vec![GitItem::Unit(unit(
                "design/documents/about/document.stellar.yaml",
            ))],
            Vec::new(),
        )
        .unwrap();
    let staged = index_source(&session);
    let extra = decode_extra_documents(&staged, primary).unwrap();
    assert!(same(&extra[0], &renamed));
    assert!(same(&extra[1], &help));
    assert!(session.validate_staged().unwrap().is_valid());

    // 추가 문서 폴더 unstage는 HEAD에 없는 Help의 목록 항목을 동반으로 요구합니다.
    match session.unstage(
        vec![GitItem::Unit(unit(
            "design/documents/help/document.stellar.yaml",
        ))],
        Vec::new(),
    ) {
        Err(GitError::CompanionRequired { units, .. }) => {
            assert!(units.contains(&unit("design/documents.stellar.yaml")))
        }
        other => panic!("동반 요구여야 함: {other:?}"),
    }
}

/// 추가 root 문서가 있는 프로젝트에서 첫 문서의 변경 하나를 stage해도 index의 추가 문서 원본은 그대로 남습니다(첫 문서
/// 인코딩 결과에 없다고 지우지 않음).
#[test]
fn staging_a_first_document_change_keeps_extra_documents_in_the_index() {
    let Some(fx) = GitFixture::with_system_git("ops-stage-first-keeps-extra").unwrap() else {
        panic!("system Git required");
    };
    scaffold_project(fx.work());
    let about = document(100, "About");
    write_source(
        fx.work(),
        &ComponentLibrary::new(),
        std::slice::from_ref(&about),
    );
    fx.commit_all("base").unwrap();
    // 첫 문서만 바꿉니다(문서 이름).
    let first = document(0, "Main renamed");
    let project = TextProject {
        document: document(0, "Main renamed"),
        components: ComponentLibrary::new(),
        token_sets: Vec::new(),
        images: Default::default(),
    };
    for (relative, text) in encode(&project).unwrap().files {
        std::fs::write(fx.work().join("design").join(relative), text).unwrap();
    }
    let session = GitSession::open(fx.gated(), fx.work()).unwrap();
    let status = session.status(&StatusRequest::default()).unwrap();
    let ids: Vec<ChangeId> = status
        .semantic
        .unwrap()
        .entries
        .into_iter()
        .filter(|entry| entry.area == StatusArea::Unstaged)
        .map(|entry| entry.id)
        .collect();
    assert!(!ids.is_empty(), "첫 문서 변경이 보여야 함");
    session
        .stage(ids.into_iter().map(GitItem::Change).collect(), Vec::new())
        .unwrap();
    let staged = index_source(&session);
    assert!(
        staged.files.keys().any(|p| p == "documents.stellar.yaml"),
        "추가 문서 목록이 index에 남음: {:?}",
        staged.files.keys().collect::<Vec<_>>()
    );
    let project = decode_source(&staged).unwrap();
    assert!(same(&project.document, &first));
    let extra = decode_extra_documents(&staged, project.document.document_id()).unwrap();
    assert_eq!(extra.len(), 1);
    assert!(session.validate_staged().unwrap().is_valid());
}

/// 추가 root 문서 안 변경도 변경 단위로 stage합니다. index의 그 문서 폴더 원본만 바뀝니다(ADR-0145 결정 2).
#[test]
fn a_change_inside_an_extra_document_stages_into_that_document_folder() {
    let Some(fx) = GitFixture::with_system_git("ops-stage-extra-change").unwrap() else {
        panic!("system Git required");
    };
    scaffold_project(fx.work());
    write_source(
        fx.work(),
        &ComponentLibrary::new(),
        &[document(100, "About")],
    );
    fx.commit_all("base").unwrap();
    write_source(
        fx.work(),
        &ComponentLibrary::new(),
        &[document(100, "About us")],
    );
    let session = GitSession::open(fx.gated(), fx.work()).unwrap();
    let ids: Vec<ChangeId> = session
        .status(&StatusRequest::default())
        .unwrap()
        .semantic
        .unwrap()
        .entries
        .into_iter()
        .filter(|entry| entry.area == StatusArea::Unstaged)
        .map(|entry| entry.id)
        .collect();
    assert_eq!(ids.len(), 1, "{ids:?}");
    let before = index_source(&session);
    session
        .stage(ids.into_iter().map(GitItem::Change).collect(), Vec::new())
        .unwrap();
    let staged = index_source(&session);
    let changed: Vec<&String> = staged
        .files
        .iter()
        .filter(|(path, text)| before.files.get(*path) != Some(*text))
        .map(|(path, _)| path)
        .collect();
    assert!(
        !changed.is_empty() && changed.iter().all(|p| p.starts_with("documents/about/")),
        "{changed:?}"
    );
    let primary = decode_source(&staged).unwrap().document.document_id();
    let extra = decode_extra_documents(&staged, primary).unwrap();
    assert!(same(&extra[0], &document(100, "About us")));
    assert!(session.validate_staged().unwrap().is_valid());
}
