//! 컴포넌트 interface·추가 root 문서 원본 병합 시험(ADR-0145 결정 4).

use stellar_document::component::definition::{ComponentLibrary, ComponentPropertyId};
use stellar_document::component::property::{ComponentProperty, PropertyVisibility};
use stellar_document::context::fixtures::{ComponentBuilder, SceneBuilder};
use stellar_document::expressions::ast::{ExprNode, ExprNodeId, ExpressionAst};
use stellar_document::expressions::types::{ExpressionType, TypeSpec};
use stellar_document::model::DocumentModel;
use stellar_project::document_io::source_v4::project::{encode, TextProject};

use super::*;
use crate::core_types::typed_value::TypedValue;

fn sid(n: u64) -> StableId {
    StableId::new_v7(1_790_000_000_000 + n, 0x0145, n)
}

fn named(base: u64, title: &str, frames: [&str; 2]) -> DocumentModel {
    let mut model = SceneBuilder::new(sid(base + 1), sid(base + 2), sid(base + 3), sid(base + 10))
        .frame(sid(base + 11), sid(base + 10))
        .frame(sid(base + 12), sid(base + 10))
        .build();
    model
        .set_display_name(sid(base + 11), frames[0].into())
        .unwrap();
    model
        .set_display_name(sid(base + 12), frames[1].into())
        .unwrap();
    let mut records = model.to_records().unwrap();
    records.definition.rename(title.into());
    DocumentModel::from_records(records).unwrap().0
}

/// Property 목록(id 번호, 이름, 기본값)을 선언 순서대로 가진 컴포넌트 `Toggle`.
fn toggle(properties: &[(u64, &str, bool)]) -> ComponentLibrary {
    let component = ComponentRef::new(sid(500));
    let mut declared = ComponentLibrary::new();
    ComponentBuilder::new(sid(500), "Toggle", sid(501))
        .frame(sid(502), sid(501))
        .register(&mut declared);
    let entry = declared.get(component).unwrap();
    let mut definition = entry.definition().clone();
    for (id, _, _) in properties {
        definition
            .add_property(ComponentPropertyId::new(sid(*id)))
            .unwrap();
    }
    let mut library = ComponentLibrary::new();
    library.insert(definition, entry.tree().clone()).unwrap();
    for (id, name, on) in properties {
        let root = ExprNodeId::new(sid(id + 1000));
        library
            .add_property(
                component,
                ComponentProperty::new(
                    ComponentPropertyId::new(sid(*id)),
                    (*name).into(),
                    TypeSpec::required(ExpressionType::Boolean),
                    ExpressionAst::new(
                        root,
                        vec![ExprNode::literal(root, TypedValue::Boolean(*on))],
                    )
                    .unwrap(),
                    PropertyVisibility::Public,
                )
                .unwrap(),
            )
            .unwrap();
    }
    library
}

/// 첫 문서와 컴포넌트, 추가 root 문서의 원본 파일 집합(`design/` 기준).
fn files(components: &ComponentLibrary, extra: &[DocumentModel]) -> Files {
    let first = named(0, "main", ["a", "b"]);
    let primary = first.document_id();
    let mut files = encode(&TextProject {
        document: first,
        components: components.clone(),
        token_sets: Vec::new(),
        images: Default::default(),
    })
    .unwrap()
    .files;
    files.extend(documents::encode(primary, extra).unwrap());
    files
}

fn bytes<'a>(files: &'a Files, path: &str) -> &'a [u8] {
    files.get(path).map_or(&[], |text| text.as_bytes())
}

fn interface_path(files: &Files) -> String {
    files
        .keys()
        .find(|path| interface::is_interface_path(path))
        .expect("interface 파일")
        .clone()
}

#[test]
fn paths_and_patterns_cover_interfaces_and_extra_documents() {
    for (path, expected) in [
        ("design/interfaces/Toggle-0123456789ab.stellar.yaml", true),
        ("design/documents.stellar.yaml", true),
        ("design/documents/about/document.stellar.yaml", true),
        ("design/documents/about/pages/home/main.stellar.yaml", true),
        ("design/document.stellar.yaml", false),
        ("design/components/Toggle-0123456789ab.stellar.yaml", false),
        ("design/interfaces/x.yaml", false),
    ] {
        assert_eq!(is_unit_source_path(Path::new(path)), expected, "{path}");
    }
    let lines = crate::candidate::install::attributes_lines();
    for pattern in ATTRIBUTE_PATTERNS {
        assert!(
            lines.contains(&format!("{pattern} merge=stellar")),
            "{lines:?}"
        );
    }
    assert!(
        lines.last().unwrap().starts_with("design/components/"),
        "컴포넌트 줄이 마지막"
    );
}

/// 추가 root 문서 목록: 한쪽이 더한 문서는 더하고 한쪽이 지운 문서는 뺍니다. 두 쪽이 서로 다르게 순서를 바꾸면
/// 병합하지 않습니다.
#[test]
fn the_extra_document_list_merges_additions_and_removals() {
    let (about, help, faq) = (
        named(100, "about", ["x", "y"]),
        named(200, "help", ["x", "y"]),
        named(300, "faq", ["x", "y"]),
    );
    let list = |docs: &[&DocumentModel]| -> Vec<u8> {
        let models: Vec<DocumentModel> = docs
            .iter()
            .map(|d| {
                DocumentModel::from_records(d.to_records().unwrap())
                    .unwrap()
                    .0
            })
            .collect();
        files(&ComponentLibrary::new(), &models)
            .get(documents::DOCUMENTS_PATH)
            .map(|t| t.clone().into_bytes())
            .unwrap_or_default()
    };
    let path = documents::DOCUMENTS_PATH;
    let merged = merge_source_file(
        &Files::new(),
        path,
        &list(&[&about]),
        &list(&[&about, &help]),
        &list(&[&about, &faq]),
    )
    .unwrap();
    assert_eq!(
        merged,
        FileMergeOutcome::Merged(list(&[&about, &help, &faq])),
        "양쪽 추가를 모두 담음"
    );
    let merged = merge_source_file(
        &Files::new(),
        path,
        &list(&[&about, &help]),
        &list(&[&about]),
        &list(&[&about, &help, &faq]),
    )
    .unwrap();
    assert_eq!(merged, FileMergeOutcome::Merged(list(&[&about, &faq])));
    // 마지막 추가 문서를 양쪽이 지우면 목록 파일도 없습니다.
    assert_eq!(
        merge_source_file(
            &Files::new(),
            path,
            &list(&[&about, &help]),
            &list(&[&help]),
            &list(&[&about]),
        )
        .unwrap(),
        FileMergeOutcome::Deleted
    );
    // 서로 다른 순서 바꾸기는 병합하지 않습니다.
    assert!(merge_source_file(
        &Files::new(),
        path,
        &list(&[&about, &help, &faq]),
        &list(&[&help, &about, &faq]),
        &list(&[&about, &faq, &help]),
    )
    .is_err());
}

/// 추가 root 문서 폴더 파일은 그 문서만의 의미 병합입니다: 같은 View 파일에서 서로 다른 node를 바꾼 두 쪽이 함께
/// 들어갑니다.
#[test]
fn an_extra_document_file_merges_semantically_within_its_folder() {
    let library = ComponentLibrary::new();
    let base = files(&library, &[named(100, "about", ["x", "y"])]);
    let ours = files(&library, &[named(100, "about", ["x2", "y"])]);
    let theirs = files(&library, &[named(100, "about", ["x", "y2"])]);
    let expected = files(&library, &[named(100, "about", ["x2", "y2"])]);
    let changed: Vec<&String> = ours
        .keys()
        .filter(|path| ours.get(*path) != base.get(*path))
        .collect();
    assert_eq!(changed.len(), 1, "{changed:?}");
    let relative = changed[0].as_str();
    assert!(relative.starts_with("documents/about/"), "{relative}");
    assert_ne!(theirs.get(relative), base.get(relative));
    let merged = merge_source_file(
        &ours,
        relative,
        bytes(&base, relative),
        bytes(&ours, relative),
        bytes(&theirs, relative),
    )
    .unwrap();
    assert_eq!(
        merged,
        FileMergeOutcome::Merged(expected[relative].clone().into_bytes())
    );
    // 첫 문서 파일 병합은 추가 문서 파일을 "다른 파일"로 보지 않습니다.
    let first =
        documents::DOCUMENTS_PATH.replace("documents.stellar.yaml", "document.stellar.yaml");
    let same = merge_source_file(
        &ours,
        &first,
        bytes(&base, &first),
        bytes(&ours, &first),
        bytes(&theirs, &first),
    )
    .unwrap();
    assert_eq!(
        same,
        FileMergeOutcome::Merged(bytes(&ours, &first).to_vec())
    );
}

/// interface는 member 단위로 병합합니다: 한쪽이 기존 Property 기본값을, 다른 쪽이 새 Property를 더하면 둘 다 담은
/// canonical interface입니다. 같은 Property를 서로 다르게 바꾸면 병합하지 않습니다.
#[test]
fn interfaces_merge_member_by_member() {
    let base = files(&toggle(&[(510, "on", true)]), &[]);
    let ours = files(&toggle(&[(510, "on", false)]), &[]);
    let theirs = files(&toggle(&[(510, "on", true), (520, "loud", true)]), &[]);
    let relative = interface_path(&base);
    assert_eq!(interface_path(&theirs), relative);
    // Property 선언은 interface 파일에만 있습니다(정의 파일은 같음).
    let definition = |files: &Files| -> Vec<String> {
        files
            .iter()
            .filter(|(path, _)| path.starts_with("components/"))
            .map(|(_, text)| text.clone())
            .collect()
    };
    assert_eq!(definition(&ours), definition(&theirs));
    let context = ours.clone();
    let expected = files(&toggle(&[(510, "on", false), (520, "loud", true)]), &[]);
    let merged = merge_source_file(
        &context,
        &relative,
        bytes(&base, &relative),
        bytes(&ours, &relative),
        bytes(&theirs, &relative),
    )
    .unwrap();
    assert_eq!(
        merged,
        FileMergeOutcome::Merged(expected[&relative].clone().into_bytes())
    );

    // 같은 Property의 서로 다른 줄(ours 기본값, theirs 이름)을 두 쪽이 바꿈. member 단위로는 겹치지만 줄 단위로는 겹치지
    // 않아 driver가 없을 때 Git이 깨끗이 합칩니다. driver도 그 줄 병합 결과를 받습니다(ADR-0153 결정 1).
    let renamed = files(&toggle(&[(510, "enabled", true)]), &[]);
    let both = files(&toggle(&[(510, "enabled", false)]), &[]);
    assert_eq!(
        merge_source_file(
            &ours,
            &relative,
            bytes(&base, &relative),
            bytes(&ours, &relative),
            bytes(&renamed, &relative),
        )
        .unwrap(),
        FileMergeOutcome::Merged(both[&relative].clone().into_bytes())
    );
    // 같은 줄(이름)을 두 쪽이 다르게 바꾸면 병합하지 않습니다.
    let other_name = files(&toggle(&[(510, "active", true)]), &[]);
    assert!(matches!(
        merge_source_file(
            &renamed,
            &relative,
            bytes(&base, &relative),
            bytes(&renamed, &relative),
            bytes(&other_name, &relative),
        ),
        Err(TextMergeError::Library { unit: "interface" })
    ));

    // id별로는 겹치지 않아도 결과가 원본 reader(library 검증)를 통과하지 못하면(두 쪽이 같은 이름의 새 Property를
    // 더함) 병합하지 않습니다.
    let ours_added = files(&toggle(&[(510, "on", true), (520, "loud", true)]), &[]);
    let theirs_added = files(&toggle(&[(510, "on", true), (530, "loud", false)]), &[]);
    assert!(matches!(
        merge_source_file(
            &ours_added,
            &relative,
            bytes(&base, &relative),
            bytes(&ours_added, &relative),
            bytes(&theirs_added, &relative),
        ),
        Err(TextMergeError::Encode(_))
    ));
    // 두 쪽이 모든 Property를 지우면 interface 파일이 없습니다.
    let none = files(&toggle(&[]), &[]);
    assert!(none.keys().all(|path| !interface::is_interface_path(path)));
    assert_eq!(
        merge_source_file(&none, &relative, bytes(&base, &relative), b"", b"").unwrap(),
        FileMergeOutcome::Deleted
    );
}
