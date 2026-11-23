//! 열린 창의 lock·cache 변경 재로드 시험(실제 Git library, 시험 cache 위치, ADR-0137 결정 5).

use std::collections::BTreeSet;

use stellar_core_types::reference::ComponentRef;
use stellar_ops::library_fixture::*;
use stellar_ops::library_materialize::{
    add, fetch, import, update, AddRequest, DependencyName as LogicalName, LibraryTools, RefName,
    Repository as RepositoryUrl, Selector as VersionSelector, UpdateRequest,
};
use stellar_ops::test_support::TempDir;

use super::*;

const SPACE: u64 = 8;

fn tag(text: &str) -> VersionSelector {
    VersionSelector::Tag(RefName::new(text).unwrap())
}

fn locked_commit(libraries: &WindowLibraries) -> String {
    libraries
        .instance()
        .snapshots()
        .next()
        .expect("snapshot")
        .commit()
        .to_string()
}

#[test]
fn open_window_reloads_when_lock_manifest_or_cache_changes() {
    if !has_git() {
        eprintln!("시스템 Git 없음: 건너뜀");
        return;
    }
    let dir = TempDir::new("runtime-library-reload");
    let card = sid(SPACE, 1);
    let badge = sid(SPACE, 2);
    let project = using_project(
        &dir.path,
        document(SPACE, &[(sid(SPACE, 100), instance_of(card))]),
    );
    let repo = LibraryRepo::init(&dir.path.join("libraries"), "ds", 91);
    let v1 = repo.release(SPACE, components(&[(card, sid(SPACE, 501), "Card")]), "v1");
    let v2 = repo.release(
        SPACE,
        components(&[
            (card, sid(SPACE, 501), "Card"),
            (badge, sid(SPACE, 502), "Badge"),
        ]),
        "v2",
    );
    let app = dir.path.join("app-data");
    let mut tools = LibraryTools::in_app_data(&app).unwrap();
    let name = LogicalName::new("ds").unwrap();
    add(
        &project,
        &mut tools,
        &AddRequest {
            name: name.clone(),
            repository: RepositoryUrl::new(&repo.url).unwrap(),
            version: tag("v1"),
            components: [ComponentRef::new(card)].into(),
        },
        1,
    )
    .unwrap();

    let window = WindowLibraries::open_in_app_data(&project, &app);
    assert_eq!(locked_commit(&window), v1);
    assert!(window.state().is_complete());
    // 바뀐 것이 없으면(다른 사용이 cache index 최근 사용 시각만 바꿔도) 다시 로드하지 않습니다.
    assert!(!window.refresh());
    let _ = WindowLibraries::open_in_app_data(&project, &app);
    assert!(!window.refresh());
    assert_eq!(window.reloads(), 0);

    // 다른 프로세스가 update하면 다음 사용 때 새 snapshot입니다.
    update(
        &project,
        &mut tools,
        &UpdateRequest {
            name: name.clone(),
            version: Some(tag("v2")),
            allow_orphans: false,
            dry_run: false,
        },
        2,
    )
    .unwrap();
    assert_eq!(locked_commit(&window), v2, "lock 변경을 보고 다시 로드");
    assert_eq!(window.reloads(), 1);

    // 저장된 참조(stellar.yaml)가 바뀌어도 다시 로드합니다.
    let badge_only: BTreeSet<ComponentRef> = [ComponentRef::new(badge)].into();
    import(&project, tools.cache(), &name, &badge_only, 3).unwrap();
    assert_eq!(
        window
            .instance()
            .imports()
            .get(ComponentRef::new(badge))
            .len(),
        1,
        "새 저장 참조"
    );
    assert_eq!(window.reloads(), 2);

    // 받지 못한 기기: 처음에는 사용할 수 없고, 같은 기기에서 fetch하면 cache 변경을 보고 다시 로드합니다.
    let fresh = dir.path.join("fresh-app");
    let offline = WindowLibraries::open_in_app_data(&project, &fresh);
    assert!(!offline.state().is_complete());
    assert_eq!(offline.instance().snapshots().count(), 0);
    let mut fresh_tools = LibraryTools::in_app_data(&fresh).unwrap();
    fetch(&project, &mut fresh_tools, 4).unwrap();
    assert!(offline.refresh());
    assert!(offline.state().is_complete());
    assert_eq!(locked_commit(&offline), v2);

    // 위치를 모르는 library는 다시 로드하지 않습니다.
    assert!(!WindowLibraries::none().refresh());
    let fixed = WindowLibraries::fixed(window.state().clone());
    assert!(!fixed.refresh());
}

/// 창 session은 외부 library 열기 진단(프로젝트 단위)과 작업 문서의 참조 진단(문서 단위)을 진단 index 하나에 넣고, 그
/// 내용은 같은 library 상태로 CLI·MCP 수집 함수가 만드는 진단과 같습니다(ADR-0145 결정 8).
#[test]
fn window_session_submits_project_and_document_library_diagnostics_to_the_index() {
    use crate::window_session::test_fixtures::window;
    use crate::window_session::ProjectWindowSession;
    use stellar_ops::integrity::incremental::origins;
    use stellar_project::identity::{parse_project_id, ProjectIdentity};

    if !has_git() {
        eprintln!("시스템 Git 없음: 건너뜀");
        return;
    }
    let dir = TempDir::new("runtime-library-index");
    let card = sid(SPACE, 1);
    let project = using_project(
        &dir.path,
        document(SPACE, &[(sid(SPACE, 100), instance_of(card))]),
    );
    let repo = LibraryRepo::init(&dir.path.join("libraries"), "ds", 92);
    repo.release(SPACE, components(&[(card, sid(SPACE, 501), "Card")]), "v1");
    let app = dir.path.join("app-data");
    let mut tools = LibraryTools::in_app_data(&app).unwrap();
    add(
        &project,
        &mut tools,
        &AddRequest {
            name: LogicalName::new("ds").unwrap(),
            repository: RepositoryUrl::new(&repo.url).unwrap(),
            version: tag("v1"),
            components: [ComponentRef::new(card)].into(),
        },
        1,
    )
    .unwrap();
    let identity =
        ProjectIdentity::new(parse_project_id(&library_id_text(93)).unwrap(), &project).unwrap();
    let mut session = ProjectWindowSession::load(identity, window(1)).unwrap();
    // 받지 않은 기기(빈 cache): 프로젝트 단위 MissingCacheEntry와 문서 단위 사용할 수 없는 참조가 함께 나옵니다.
    let offline = dir.path.join("offline-app");
    session.set_libraries(WindowLibraries::open_in_app_data(&project, &offline));
    let mut engine = IntegrityEngine::new();
    assert!(session.submit_library_diagnostics(&mut engine));
    let found: Vec<Diagnostic> = engine.index().iter().collect();
    let document_id = session.document_id().unwrap();
    assert!(
        found
            .iter()
            .any(|d| d.key.origin == origins::LIBRARIES && d.key.document.is_none()),
        "{found:?}"
    );
    assert!(
        found.iter().any(|d| d.key.origin == origins::LIBRARY_REFS
            && d.key.document == Some(document_id)
            && d.key.code == "library-resource-unavailable"),
        "{found:?}"
    );
    // CLI·MCP와 같은 함수로 같은 상태를 넣은 index와 같습니다.
    let mut expected = IntegrityEngine::new();
    let opened = session.libraries().state();
    opened.submit_to(&mut expected);
    let model = session.document().unwrap().model();
    opened.submit_document(&mut expected, document_id, model, &session.own_components());
    let mut want: Vec<Diagnostic> = expected.index().iter().collect();
    let mut got = found;
    let key = |d: &Diagnostic| format!("{:?}", d.key);
    want.sort_by_key(key);
    got.sort_by_key(key);
    assert_eq!(got, want);
    // 다시 넣어도 같은 내용이면 index가 바뀌지 않습니다.
    assert!(!session.submit_library_diagnostics(&mut engine));
}
