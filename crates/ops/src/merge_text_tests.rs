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

/// 검토가 찾은 경우: theirs가 잎 node 하나를 지우고 새 node를 목록 끝에 더했고, ours가 지운 node를 숨겼습니다. node
/// 항목은 id·순서 키 줄만 다르고 나머지 줄이 반복되므로, 최소 편집 거리(Myers) 줄 병합은 지운 항목을 이웃 항목이 한 칸씩
/// 당겨진 것으로 맞춰 ours의 변경을 이웃 node에 붙였고 그 결과도 원본으로 읽혔습니다. 이제 줄 병합(histogram)은 충돌이고,
/// 의미 병합이 삭제 대 수정 conflict를 냅니다(옛 driver와 같음).
#[test]
fn a_change_inside_a_node_deleted_on_the_other_side_is_not_moved_to_a_neighbor() {
    use crate::test_support::{edited_first_leaf, large_document, replaced_first_leaf};
    let project = |document| {
        encode(&TextProject {
            document,
            components: ComponentLibrary::new(),
            token_sets: Vec::new(),
            images: Default::default(),
        })
        .unwrap()
        .files
    };
    let base = project(large_document(6));
    let ours = project(edited_first_leaf(&large_document(6), |node| {
        node.visible = false
    }));
    let theirs = project(replaced_first_leaf(&large_document(6)));
    let path = base
        .keys()
        .find(|path| path.starts_with("pages/") && base[*path] != theirs[*path])
        .cloned()
        .unwrap();
    let (b, o, t) = (
        base[&path].as_bytes(),
        ours[&path].as_bytes(),
        theirs[&path].as_bytes(),
    );
    assert_eq!(checked_line_merge(b, o, t), None);
    let outcome = merge_text_file(&ours, &path, b, o, t).unwrap();
    let FileMergeOutcome::Conflicts(conflicts) = outcome else {
        panic!("conflict가 아님: {outcome:?}");
    };
    assert_eq!(conflicts.len(), 1);
}

// ── token set의 token 단위 병합(ADR-0153 결정 3) ──

use crate::core_types::typed_value::TypedValue;
use crate::core_types::value::Length;
use stellar_project::document_io::source_v4::token::{TokenSetSource, TokenSource};

fn token(id: u64, name: &str, px: f32) -> TokenSource {
    TokenSource {
        id: sid(id),
        name: name.into(),
        expression: sid(id + 1000),
        value: TypedValue::Length(Length::new(px).unwrap()),
    }
}

fn token_set(name: &str, tokens: Vec<TokenSource>) -> TokenSetSource {
    TokenSetSource {
        id: sid(700),
        name: name.into(),
        tokens,
        computed: Vec::new(),
    }
}

fn token_files(sets: Vec<TokenSetSource>) -> Files {
    let document = SceneBuilder::new(sid(1), sid(2), sid(3), sid(10))
        .frame(sid(11), sid(10))
        .build();
    encode(&TextProject {
        document,
        components: ComponentLibrary::new(),
        token_sets: sets,
        images: Default::default(),
    })
    .unwrap()
    .files
}

fn token_path(files: &Files) -> String {
    files
        .keys()
        .find(|path| path.starts_with("tokens/"))
        .cloned()
        .unwrap()
}

#[test]
fn tokens_added_to_one_set_on_both_sides_are_both_kept() {
    let base = token_files(vec![token_set("Brand", vec![token(710, "space/4", 4.0)])]);
    let ours = token_files(vec![token_set(
        "Brand",
        vec![token(710, "space/4", 4.0), token(720, "space/8", 8.0)],
    )]);
    let theirs = token_files(vec![token_set(
        "Brand",
        vec![token(710, "space/4", 4.0), token(730, "space/16", 16.0)],
    )]);
    let sides = TextSides {
        base: base.clone(),
        ours: ours.clone(),
        theirs: theirs.clone(),
    };
    let TextMerge::Merged(result) = merge_text(&sides).unwrap() else {
        panic!("병합되지 않음");
    };
    let merged = decode(&result).unwrap();
    assert_eq!(
        merged.token_sets,
        vec![token_set(
            "Brand",
            vec![
                token(710, "space/4", 4.0),
                token(720, "space/8", 8.0),
                token(730, "space/16", 16.0)
            ]
        )]
    );
    // driver 한 경로(token 파일)도 같은 결과입니다. 두 쪽 모두 목록 끝에 더해 줄 병합은 충돌입니다.
    let path = token_path(&base);
    assert_eq!(
        merge_lines(
            base[&path].as_bytes(),
            ours[&path].as_bytes(),
            theirs[&path].as_bytes()
        ),
        LineMerge::Conflict
    );
    let outcome = merge_text_file(
        &ours,
        &path,
        base[&path].as_bytes(),
        ours[&path].as_bytes(),
        theirs[&path].as_bytes(),
    )
    .unwrap();
    assert_eq!(
        outcome,
        FileMergeOutcome::Merged(result[&path].clone().into_bytes())
    );
}

#[test]
fn token_level_conflicts_are_still_refused() {
    let base = token_files(vec![token_set("Brand", vec![token(710, "space/4", 4.0)])]);
    let merge = |ours: Vec<TokenSetSource>, theirs: Vec<TokenSetSource>| {
        merge_text(&TextSides {
            base: base.clone(),
            ours: token_files(ours),
            theirs: token_files(theirs),
        })
    };
    // 같은 token 값을 다르게.
    assert_eq!(
        merge(
            vec![token_set("Brand", vec![token(710, "space/4", 5.0)])],
            vec![token_set("Brand", vec![token(710, "space/4", 6.0)])],
        ),
        Err(TextMergeError::Library { unit: "token" })
    );
    // 다른 token에 같은 이름(set 안 이름 유일).
    assert_eq!(
        merge(
            vec![token_set(
                "Brand",
                vec![token(710, "space/4", 4.0), token(720, "gap", 8.0)]
            )],
            vec![token_set(
                "Brand",
                vec![token(710, "space/4", 4.0), token(730, "gap", 9.0)]
            )],
        ),
        Err(TextMergeError::Library { unit: "token" })
    );
    // set 이름을 다르게.
    assert_eq!(
        merge(
            vec![token_set("Brand A", vec![token(710, "space/4", 4.0)])],
            vec![token_set("Brand B", vec![token(710, "space/4", 4.0)])],
        ),
        Err(TextMergeError::Library { unit: "token-set" })
    );
    // 한쪽이 지운 set에 다른 쪽이 token을 더함.
    assert_eq!(
        merge(
            Vec::new(),
            vec![token_set(
                "Brand",
                vec![token(710, "space/4", 4.0), token(720, "gap", 8.0)]
            )],
        ),
        Err(TextMergeError::Library { unit: "token-set" })
    );
    // 한쪽은 set 이름, 다른 쪽은 token 추가: 둘 다 받습니다.
    let TextMerge::Merged(result) = merge(
        vec![token_set("Brand 2", vec![token(710, "space/4", 4.0)])],
        vec![token_set(
            "Brand",
            vec![token(710, "space/4", 4.0), token(720, "gap", 8.0)],
        )],
    )
    .unwrap() else {
        panic!("병합되지 않음");
    };
    assert_eq!(
        decode(&result).unwrap().token_sets,
        vec![token_set(
            "Brand 2",
            vec![token(710, "space/4", 4.0), token(720, "gap", 8.0)]
        )]
    );
}

use stellar_document::binding_record::{BindingOwner, BindingRecord};
use stellar_document::expressions::ast::{ExprNode, ExprNodeId, ExpressionAst};

/// root Frame `sid(10)`의 속성 `key`에 리터럴 Boolean을 둔 Binding `sid(id)`.
fn root_binding(id: u64, key: u32, value: bool) -> BindingRecord {
    let root = ExprNodeId::new(sid(id + 100));
    BindingRecord {
        id: sid(id),
        target: crate::core_types::property::PropertyPath::with_keys(
            sid(10),
            vec![crate::core_types::property::PropertyKey(key)],
        ),
        value_type: TypeSpec::required(ExpressionType::Boolean),
        owner: BindingOwner::Node(sid(10)),
        source: ExpressionAst::new(
            root,
            vec![ExprNode::literal(root, TypedValue::Boolean(value))],
        )
        .unwrap(),
    }
}

/// root Frame에 `bindings`를 둔 View 하나짜리 문서 원본.
fn binding_files(bindings: Vec<BindingRecord>) -> Files {
    let document = SceneBuilder::new(sid(1), sid(2), sid(3), sid(10))
        .frame(sid(11), sid(10))
        .build();
    let mut records = document.to_records().unwrap();
    records.bindings = bindings;
    let document = stellar_document::model::DocumentModel::from_records(records)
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

/// 두 쪽이 같은 속성에 서로 다른 Binding을 더하되 하나는 기존 목록 앞(작은 id), 하나는 뒤(큰 id)에 들어가면 줄 병합은
/// 충돌이 없지만 결과가 "속성 하나에 Binding 하나"(ADR-0162 결정 5)를 어깁니다. driver는 그 줄 병합 결과를 받지 않고
/// 병합하지 않습니다.
#[test]
fn bindings_added_to_one_property_before_and_after_the_list_are_not_merged() {
    let base = binding_files(vec![root_binding(500, 0x0105, true)]);
    let ours = binding_files(vec![
        root_binding(400, 0x0104, true),
        root_binding(500, 0x0105, true),
    ]);
    let theirs = binding_files(vec![
        root_binding(500, 0x0105, true),
        root_binding(600, 0x0104, false),
    ]);
    let view = base
        .iter()
        .find(|(_, text)| text.contains("bindings:"))
        .map(|(path, _)| path.clone())
        .expect("binding을 담은 View 파일");
    let LineMerge::Clean(lines) = merge_lines(
        base[&view].as_bytes(),
        ours[&view].as_bytes(),
        theirs[&view].as_bytes(),
    ) else {
        panic!("줄 병합은 충돌이 없어야 이 시험의 경우입니다");
    };
    // 줄 병합 결과는 원본 reader가 거부합니다(같은 속성에 binding 둘).
    let mut merged = ours.clone();
    merged.insert(view.clone(), String::from_utf8(lines).unwrap());
    let error = decode(&merged).unwrap_err().to_string();
    assert!(error.contains("이미 있습니다"), "{error}");
    // driver는 줄 병합을 받지 않고, 의미 병합이 결과 검증(DuplicateBindingTarget)의 conflict를 냅니다.
    let outcome = merge_text_file(
        &ours,
        &view,
        base[&view].as_bytes(),
        ours[&view].as_bytes(),
        theirs[&view].as_bytes(),
    )
    .unwrap();
    let FileMergeOutcome::Conflicts(conflicts) = outcome else {
        panic!("병합하면 안 됨: {outcome:?}");
    };
    assert!(
        conflicts.iter().all(|c| c.kind == "invalid-result") && !conflicts.is_empty(),
        "{conflicts:?}"
    );
}

/// 한쪽은 Binding의 속성을, 다른 쪽은 같은 Binding의 값을 바꾸면 두 줄이 떨어져 있어 줄 병합은 충돌이 없지만 결과는
/// 어느 쪽도 쓰지 않은 조합입니다. 의미 병합은 같은 binding을 두 쪽이 다르게 바꾼 conflict로 보므로(ADR-0162 결정 5)
/// driver도 그 줄 병합을 받지 않습니다(ADR-0153 개정 2: `bindings` 항목은 통째 한 값).
#[test]
fn one_binding_changed_on_different_lines_by_both_sides_is_not_line_merged() {
    let base = binding_files(vec![root_binding(500, 0x0105, true)]);
    let ours = binding_files(vec![root_binding(500, 0x0106, true)]);
    let theirs = binding_files(vec![root_binding(500, 0x0105, false)]);
    let view = base
        .iter()
        .find(|(_, text)| text.contains("bindings:"))
        .map(|(path, _)| path.clone())
        .expect("binding을 담은 View 파일");
    let (b, o, t) = (
        base[&view].as_bytes(),
        ours[&view].as_bytes(),
        theirs[&view].as_bytes(),
    );
    assert!(
        matches!(merge_lines(b, o, t), LineMerge::Clean(_)),
        "줄 병합은 충돌이 없어야 이 시험의 경우입니다"
    );
    assert_eq!(checked_line_merge(b, o, t), None);
    let outcome = merge_text_file(&ours, &view, b, o, t).unwrap();
    assert!(
        matches!(&outcome, FileMergeOutcome::Conflicts(c) if !c.is_empty()),
        "{outcome:?}"
    );
}

/// 의미 병합이 한쪽을 문맥과 함께 읽지 못해 줄 병합으로 물러설 때도, 줄 병합 결과 자체가 원본 reader의 검증을 어기면
/// (같은 속성에 binding 둘) 받지 않습니다(ADR-0153 개정 2). 문맥에 없는 하위 파일 참조만 건너뛰고 읽어 봅니다.
#[test]
fn the_fallback_line_merge_is_refused_when_the_result_itself_is_invalid() {
    use crate::test_support::{wide_document, with_child_names};
    let with_bindings = |model: &stellar_document::model::DocumentModel,
                         bindings: Vec<BindingRecord>| {
        let mut records = model.to_records().unwrap();
        let root = records.definition.pages[0].views[0].root_frame;
        records.bindings = bindings
            .into_iter()
            .map(|mut binding| {
                binding.target = crate::core_types::property::PropertyPath::with_keys(
                    root,
                    binding.target.keys().to_vec(),
                );
                binding.owner = BindingOwner::Node(root);
                binding
            })
            .collect();
        let document = stellar_document::model::DocumentModel::from_records(records)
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
    };
    let plain = wide_document(240, true);
    let grown = with_child_names(&plain, 1, 9_000);
    let base = with_bindings(&plain, vec![root_binding(500, 0x0105, true)]);
    let ours = with_bindings(
        &plain,
        vec![
            root_binding(400, 0x0104, true),
            root_binding(500, 0x0105, true),
        ],
    );
    let theirs = with_bindings(
        &grown,
        vec![
            root_binding(500, 0x0105, true),
            root_binding(600, 0x0104, false),
        ],
    );
    assert!(
        theirs.len() > ours.len(),
        "theirs는 Frame 하위 파일이 생겨야 함"
    );
    let view = base
        .keys()
        .find(|path| path.starts_with("pages/") && path.matches('/').count() == 2)
        .cloned()
        .unwrap();
    let (b, o, t) = (
        base[&view].as_bytes(),
        ours[&view].as_bytes(),
        theirs[&view].as_bytes(),
    );
    let lines = checked_line_merge(b, o, t).expect("구조 확인을 통과하는 줄 병합");
    assert!(!reads_with(&ours, &view, &lines));
    assert!(!reads_leniently_with(&ours, &view, &lines));
    let outcome = merge_text_file(&ours, &view, b, o, t);
    assert!(
        matches!(outcome, Err(TextMergeError::Decode { .. })),
        "{outcome:?}"
    );
    // 결과가 문맥에 없는 하위 파일만 빼고 읽히면 받습니다(Git과 같은 bytes).
    let ours_plain = with_bindings(&plain, vec![root_binding(500, 0x0105, true)]);
    let theirs_ok = with_bindings(
        &grown,
        vec![
            root_binding(500, 0x0105, true),
            root_binding(600, 0x0104, false),
        ],
    );
    let renamed = ours_plain[&view].replacen("display_name: \"\"", "display_name: Renamed", 1);
    let mut ours_renamed = ours_plain.clone();
    ours_renamed.insert(view.clone(), renamed.clone());
    let outcome = merge_text_file(
        &ours_renamed,
        &view,
        b,
        renamed.as_bytes(),
        theirs_ok[&view].as_bytes(),
    )
    .unwrap();
    let FileMergeOutcome::Merged(bytes) = outcome else {
        panic!("받아야 함: {outcome:?}");
    };
    assert!(String::from_utf8(bytes).unwrap().contains("Renamed"));
}

/// 같은 token의 이름과 값을 두 쪽이 나눠 바꾸면 의미 병합은 conflict입니다(ADR-0153 결정 3). 줄 병합 빠른 길도 token
/// 항목을 통째 한 값으로 보므로 두 줄을 섞은 결과를 받지 않습니다(개정 2).
#[test]
fn one_token_changed_on_different_lines_by_both_sides_is_not_line_merged() {
    let base = token_files(vec![token_set("Brand", vec![token(710, "space/4", 4.0)])]);
    let ours = token_files(vec![token_set(
        "Brand",
        vec![token(710, "space/four", 4.0)],
    )]);
    let theirs = token_files(vec![token_set("Brand", vec![token(710, "space/4", 6.0)])]);
    let path = token_path(&base);
    let (b, o, t) = (
        base[&path].as_bytes(),
        ours[&path].as_bytes(),
        theirs[&path].as_bytes(),
    );
    assert_eq!(checked_line_merge(b, o, t), None);
    assert_eq!(
        merge_text_file(&ours, &path, b, o, t),
        Err(TextMergeError::Library { unit: "token" })
    );
}
