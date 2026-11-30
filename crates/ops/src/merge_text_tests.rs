//! 텍스트 원본 merge의 Component Context 병합 test (ADR-0123 결정 2).
//!
//! Context는 창 reconciliation과 같은 semantic snapshot 경로로 병합됩니다. 파일 통째 3-way였던 옛 규칙이 거부하던
//! "두 쪽이 서로 다른 Context 항목을 바꿈"이 병합되고, 같은 항목을 다르게 바꾸면 엔진 conflict입니다.

use stellar_document::component::definition::ComponentLibrary;
use stellar_document::context::fixtures::{literal, rgb, sid, SceneBuilder};
use stellar_document::context::key::{ContextKey, ContextScope};
use stellar_document::context::provision::{ContextOwner, ContextProvision};
use stellar_document::context::set::ContextSet;
use stellar_document::expressions::types::{ExpressionType, TypeSpec};
use stellar_project::document_io::source_v4::project::{decode, encode, TextProject};

use super::*;

const CONTEXT: &str = "context.stellar.yaml";

fn key(id: u64, name: &str) -> ContextKey {
    ContextKey::new(
        sid(id),
        name,
        ContextScope::Document(sid(1)),
        TypeSpec::required(ExpressionType::Color),
        literal(id + 1, rgb(1.0, 1.0, 1.0)),
    )
    .unwrap()
}

fn provision(value: f32, seed: u64) -> ContextProvision {
    ContextProvision::new(
        sid(910),
        ContextOwner::View(sid(3)),
        sid(11),
        sid(900),
        literal(seed, rgb(value, 0.0, 1.0)),
    )
    .unwrap()
}

fn base_context() -> ContextSet {
    let mut set = ContextSet::new();
    set.insert_key(key(900, "theme")).unwrap();
    set.insert_provision(provision(0.0, 911)).unwrap();
    set.add_requirement(sid(950), sid(900));
    set
}

fn files(context: &ContextSet) -> Files {
    let mut document = SceneBuilder::new(sid(1), sid(2), sid(3), sid(10))
        .frame(sid(11), sid(10))
        .build();
    document.replace_context(context.clone());
    encode(&TextProject {
        document,
        components: ComponentLibrary::new(),
        token_sets: Vec::new(),
        images: Default::default(),
    })
    .unwrap()
    .files
}

fn context_of(files: &Files) -> ContextSet {
    let project = decode(files).unwrap();
    project.document.context().live(&project.document)
}

fn renamed(set: &ContextSet, name: &str) -> ContextSet {
    let mut out = set.clone();
    let _ = out.remove_key(sid(900));
    out.insert_key(key(900, name)).unwrap();
    out
}

#[test]
fn different_context_items_from_both_sides_merge_through_the_snapshot() {
    // 검증 기준(ADR-0123 결정 2): 옛 파일 통째 3-way가 거부하던 서로 다른 항목 변경이 병합됩니다.
    let base = base_context();
    // ours: 새 key와 Slot 공개 목록, theirs: provision 값 변경과 다른 컴포넌트 requirement.
    let mut ours = base.clone();
    ours.insert_key(key(920, "gap")).unwrap();
    ours.add_slot_key(sid(960), sid(900));
    let mut theirs = base.clone();
    let _ = theirs.remove_provision(sid(910));
    theirs.insert_provision(provision(1.0, 912)).unwrap();
    theirs.add_requirement(sid(970), sid(900));
    let sides = TextSides {
        base: files(&base),
        ours: files(&ours),
        theirs: files(&theirs),
    };
    let TextMerge::Merged(result) = merge_text(&sides).unwrap() else {
        panic!("병합되지 않음");
    };
    let mut expected = theirs.clone();
    expected.insert_key(key(920, "gap")).unwrap();
    expected.add_slot_key(sid(960), sid(900));
    assert_eq!(context_of(&result), expected);
    // driver 한 경로(Context 파일)도 같은 결과입니다.
    let outcome = merge_text_file(
        &sides.ours,
        CONTEXT,
        sides.base[CONTEXT].as_bytes(),
        sides.ours[CONTEXT].as_bytes(),
        sides.theirs[CONTEXT].as_bytes(),
    )
    .unwrap();
    assert_eq!(
        outcome,
        FileMergeOutcome::Merged(result[CONTEXT].clone().into_bytes())
    );
}

#[test]
fn the_same_context_item_changed_differently_is_an_engine_conflict() {
    let base = base_context();
    let TextMerge::Conflicts(conflicts) = merge_text(&TextSides {
        base: files(&base),
        ours: files(&renamed(&base, "brand")),
        theirs: files(&renamed(&base, "accent")),
    })
    .unwrap() else {
        panic!("conflict가 아님");
    };
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].object, sid(900));
}

// ── driver 한 경로: 줄 병합 우선과 문맥 불일치(ADR-0153 결정 1) ──

use stellar_document::definitions::ViewDefinition;
use stellar_document::frame::FramePayload;
use stellar_document::records::{NodePayload, NodeRecord};

/// View 하나(`sid(3)`)짜리 문서에 View `view`(root `root`)를 더한 원본. `name`은 문서 이름입니다.
fn view_files(name: &str, extra_views: &[(u64, u64)]) -> Files {
    let mut document = SceneBuilder::new(sid(1), sid(2), sid(3), sid(10))
        .frame(sid(11), sid(10))
        .build();
    let mut records = document.to_records().unwrap();
    records.definition.rename(name.into());
    for (view, root) in extra_views {
        records.definition.pages[0]
            .add_view(ViewDefinition::new(
                sid(*view),
                format!("View {view}"),
                sid(*root),
            ))
            .unwrap();
        records.nodes.push(NodeRecord {
            id: sid(*root),
            parent: None,
            order_key: crate::core_types::order_key::OrderKey::between(None, None),
            visible: true,
            locked: false,
            display_name: format!("root {root}"),
            payload: NodePayload::Frame(FramePayload::default()),
        });
    }
    document = stellar_document::model::DocumentModel::from_records(records)
        .unwrap()
        .0;
    encode(&TextProject {
        document,
        components: ComponentLibrary::new(),
        token_sets: Vec::new(),
        images: Default::default(),
    })
    .unwrap()
    .files
}

const DOCUMENT: &str = "document.stellar.yaml";

#[test]
fn a_view_added_on_the_other_side_merges_as_the_clean_line_merge() {
    // theirs가 View 파일을 더하고 ours가 문서 이름을 바꿨습니다. driver 문맥(작업 트리 = ours)에는 theirs의 새 View 파일이
    // 없어 theirs 문서를 읽을 수 없습니다. 줄 병합은 충돌이 없으므로 그 결과(Git과 같은 bytes)를 받습니다.
    let base = view_files("Doc", &[]);
    let ours = view_files("New Name", &[]);
    let theirs = view_files("Doc", &[(30, 40)]);
    let new_file = theirs
        .keys()
        .find(|path| !base.contains_key(*path))
        .cloned()
        .unwrap();
    let lines = merge_lines(
        base[DOCUMENT].as_bytes(),
        ours[DOCUMENT].as_bytes(),
        theirs[DOCUMENT].as_bytes(),
    );
    let LineMerge::Clean(expected) = lines else {
        panic!("줄 병합이 충돌");
    };
    let outcome = merge_text_file(
        &ours,
        DOCUMENT,
        base[DOCUMENT].as_bytes(),
        ours[DOCUMENT].as_bytes(),
        theirs[DOCUMENT].as_bytes(),
    )
    .unwrap();
    assert_eq!(outcome, FileMergeOutcome::Merged(expected.clone()));
    // Git이 theirs의 새 View 파일을 함께 놓으면 결과 프로젝트는 두 변경을 모두 담고 읽힙니다.
    let mut merged = ours.clone();
    merged.insert(DOCUMENT.into(), String::from_utf8(expected).unwrap());
    merged.insert(new_file.clone(), theirs[&new_file].clone());
    let project = decode(&merged).unwrap();
    assert_eq!(project.document.definition().display_name(), "New Name");
    assert_eq!(project.document.definition().pages[0].views.len(), 2);
}

#[test]
fn views_added_on_both_sides_stay_a_conflict_for_the_session() {
    // 두 쪽이 View를 하나씩 더하면 문서 파일의 View 목록 끝에 같은 자리 삽입이라 줄 병합도 충돌입니다. 문맥으로는 의미
    // 병합도 못 하므로(일반 Git과 같이) 병합하지 않고 conflict 세션에 맡깁니다.
    let base = view_files("Doc", &[]);
    let ours = view_files("Doc", &[(30, 40)]);
    let theirs = view_files("Doc", &[(50, 60)]);
    let error = merge_text_file(
        &ours,
        DOCUMENT,
        base[DOCUMENT].as_bytes(),
        ours[DOCUMENT].as_bytes(),
        theirs[DOCUMENT].as_bytes(),
    )
    .unwrap_err();
    assert!(matches!(error, TextMergeError::Decode { .. }), "{error}");
    // 세 쪽 원본 집합 전체(conflict 세션의 입력)로는 병합됩니다.
    let TextMerge::Merged(result) = merge_text(&TextSides { base, ours, theirs }).unwrap() else {
        panic!("병합되지 않음");
    };
    assert_eq!(
        decode(&result).unwrap().document.definition().pages[0]
            .views
            .len(),
        3
    );
}
