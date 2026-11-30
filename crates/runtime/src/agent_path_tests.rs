//! XIX.5.4: 승인된 에이전트 command가 사용자 command와 같은 창 경로(document thread `Command` lane job, 사전 검사,
//! revision으로 무효화하는 scene·layout, 자동 저장)를 타는지 봅니다(ADR-0139 결정 1).

use std::time::{Duration, Instant};

use stellar_agent_edit::agent_history::SessionOrigin;
use stellar_agent_edit::attached::edit::agent_transaction;
use stellar_agent_edit::lease::{LeaseState, LeaseTargets};
use stellar_agent_edit::permission::AgentSessionId;
use stellar_agent_edit::provenance::UserUiAction;
use stellar_commands::command::Command;
use stellar_commands::id::CommandId;
use stellar_commands::lock::lease::LeaseId;
use stellar_core_types::ids::StableId;
use stellar_project::autosave::trace::{AutosaveTrace, AutosaveTraceResult};
use stellar_project::autosave::{AutosavePolicy, FlushPolicy};

use super::*;
use crate::app::{AppRuntime, RuntimeEvent, WindowSessionHandle};
use crate::app_window_tests::{next_solicited, open_project, open_window};
use crate::canvas::{CanvasCache, SharedScenes};
use crate::window_session::test_fixtures::{identity, rename, saved_project, sid, window, TempDir};
use crate::window_session::ProjectWindowSession;

const WAIT: Duration = Duration::from_secs(10);

fn ui() -> UserUiAction {
    UserUiAction::from_user_interface()
}

fn session_id() -> AgentSessionId {
    AgentSessionId(sid(710))
}

fn lease() -> LeaseId {
    LeaseId(sid(910))
}

fn id(n: u64) -> CommandId {
    CommandId::from_stable_id(StableId::new_v7(n, 0x0d0d, n))
}

/// 세션 시작·첫 연결 승인·node 11 lease 승인까지(앱 UI 경로).
fn grant(window: &mut AgentWindow<'_>) {
    window
        .start_session(session_id(), SessionOrigin::ExternalClient, "외부", 1)
        .unwrap();
    let key = window.permission_key(session_id());
    window
        .agent
        .permissions_mut(ui())
        .respond_connection(&key, true)
        .unwrap();
    let targets = LeaseTargets {
        document: sid(1),
        targets: vec![sid(11)],
        externals: Vec::new(),
    };
    window
        .submit_lease(session_id(), lease(), &targets)
        .unwrap();
    assert_eq!(
        window.approve_lease(lease(), ui()).unwrap(),
        LeaseState::Granted
    );
}

/// 이름 변경 제안 하나를 승인 대기로 둡니다.
fn queue_rename(window: &mut AgentWindow<'_>, command: u64, name: &str) -> ProposalId {
    let state = window.session().document().unwrap();
    let transaction = agent_transaction(
        state.revision(),
        lease(),
        id(command),
        vec![Command::rename_node(sid(11), name.to_string())],
    );
    window.queue_proposal(session_id(), transaction).unwrap()
}

#[test]
fn approved_batch_and_user_command_invalidate_the_scene_the_same_way() {
    // scene·layout 무효화는 작업 문서 revision key 하나입니다. 사용자 command와 승인 batch 모두 revision을 올려 같은
    // 창 cache가 새 scene을 만들고, 바뀌지 않으면 같은 scene을 다시 씁니다.
    let project = saved_project("agent-path-scene");
    let locks = TempDir::new("agent-path-scene-locks");
    let mut session = ProjectWindowSession::load(identity(project.path()), window(1)).unwrap();
    let mut agent = WindowAgentEdit::with_lock_dir(locks.path().to_path_buf());
    let mut cache = CanvasCache::default();
    let mut shared = SharedScenes::default();
    let first = cache.current(&session, None, &mut shared).unwrap();
    assert!(std::sync::Arc::ptr_eq(
        &first,
        &cache.current(&session, None, &mut shared).unwrap()
    ));

    // 사용자 command.
    let before = session.revision();
    let tx = rename(session.document().unwrap(), 50, 12, "사용자");
    session.apply(&tx, 0).unwrap();
    let user_scene = cache.current(&session, None, &mut shared).unwrap();
    let user_step = (
        session.revision() != before,
        !std::sync::Arc::ptr_eq(&first, &user_scene),
    );

    // 승인 batch.
    let mut agent_window = AgentWindow::new(&mut session, &mut agent);
    grant(&mut agent_window);
    let proposal = queue_rename(&mut agent_window, 51, "에이전트");
    let before = agent_window.session().revision();
    agent_window
        .apply_proposal(session_id(), proposal, ui())
        .unwrap();
    let after = agent_window.session().revision();
    let agent_scene = cache.current(&session, None, &mut shared).unwrap();
    let agent_step = (
        after != before,
        !std::sync::Arc::ptr_eq(&user_scene, &agent_scene),
    );

    assert_eq!(
        user_step,
        (true, true),
        "사용자 command: revision·scene 갱신"
    );
    assert_eq!(agent_step, user_step, "승인 batch도 같은 무효화");
    assert!(session.has_unsaved_changes(), "자동 저장 대상(dirty)");
}

#[test]
fn library_guard_is_the_same_pre_check_for_both_paths() {
    // 사전 검사는 창 session의 `check_libraries` 하나입니다. 외부 library가 없는 창에서는 두 경로 모두 통과하고, 승인 batch
    // 경로가 검사를 거친 뒤에도 제안은 그대로 적용됩니다(검사 실패 경로는 `AgentEditError::Window`).
    let project = saved_project("agent-path-guard");
    let locks = TempDir::new("agent-path-guard-locks");
    let mut session = ProjectWindowSession::load(identity(project.path()), window(1)).unwrap();
    let mut agent = WindowAgentEdit::with_lock_dir(locks.path().to_path_buf());
    let tx = rename(session.document().unwrap(), 60, 12, "사용자");
    assert_eq!(session.check_libraries(&tx), Ok(()));
    let mut agent_window = AgentWindow::new(&mut session, &mut agent);
    grant(&mut agent_window);
    let proposal = queue_rename(&mut agent_window, 61, "에이전트");
    let pending = agent_window
        .agent()
        .sessions()
        .proposal(session_id(), proposal)
        .cloned()
        .unwrap();
    assert_eq!(agent_window.session().check_libraries(&pending), Ok(()));
    assert!(agent_window
        .apply_proposal(session_id(), proposal, ui())
        .is_ok());
}

fn policy() -> AutosavePolicy {
    AutosavePolicy {
        debounce: Duration::from_millis(20),
        max_delay: Duration::from_millis(200),
        app_deactivate_flush: FlushPolicy {
            timeout: Duration::from_millis(500),
        },
        window_close_flush: FlushPolicy {
            timeout: Duration::from_millis(5_000),
        },
    }
}

fn traces(app: &AppRuntime, window: WindowSessionHandle) -> Vec<AutosaveTrace> {
    app.autosave_traces(window).unwrap().wait().unwrap()
}

fn wait_for(mut until: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + WAIT;
    while Instant::now() < deadline {
        if until() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    until()
}

fn disk_name(project: &TempDir, node: u64) -> String {
    let snapshot = stellar_ops::snapshot::open_snapshot(project.path()).unwrap();
    snapshot
        .document_model(sid(1))
        .unwrap()
        .record(sid(node))
        .unwrap()
        .display_name
}

/// 창 요약(상태 snapshot)과 자동 저장 trace로 본 경로 하나의 흔적.
#[derive(Debug, PartialEq, Eq)]
struct PathTrace {
    /// 상태 snapshot이 dirty를 게시함.
    published_dirty: bool,
    /// 자동 저장 trace 하나가 늘었고 결과.
    autosave: Option<AutosaveTraceResult>,
    /// 저장 generation이 하나 늘었음.
    generation_step: u64,
}

fn settle(
    app: &AppRuntime,
    window: WindowSessionHandle,
    traces_before: usize,
    generation: u64,
) -> PathTrace {
    // 완료 신호와 상태 게시 사이의 순서는 정해져 있지 않으므로 게시를 기다립니다.
    let published_dirty = wait_for(|| {
        let summary = app.state().window(window).unwrap().clone();
        summary.has_unsaved_changes || summary.generation > generation
    });
    assert!(
        wait_for(|| traces(app, window).len() > traces_before),
        "자동 저장 trace"
    );
    let autosave = traces(app, window).last().map(|t| t.result);
    assert!(wait_for(
        || app.state().window(window).unwrap().generation > generation
    ));
    PathTrace {
        published_dirty,
        autosave,
        generation_step: app.state().window(window).unwrap().generation - generation,
    }
}

#[test]
fn approved_batch_reaches_autosave_like_a_user_command() {
    // 검증 기준(XIX.5.4): user command와 trace 경로 동일. 두 편집 모두 document thread `Command` lane job으로 적용되고,
    // 상태 게시가 dirty를 알리며, 자동 저장 trace 하나(`saved`)와 저장 generation 하나를 남깁니다.
    let project = saved_project("agent-path-autosave");
    let locks = TempDir::new("agent-path-autosave-locks");
    let mut app = AppRuntime::start().unwrap();
    app.enable_autosave_with(policy());
    let owner = open_project(&app, project.path());
    let (window, _, _) = open_window(&app, owner);
    let dir = locks.path().to_path_buf();
    app.with_agent_edit(window, move |agent| {
        *agent.agent = WindowAgentEdit::with_lock_dir(dir);
    })
    .unwrap()
    .wait()
    .unwrap()
    .unwrap();

    // 사용자 command(일반 요청 경로).
    let before = traces(&app, window).len();
    let generation = app.state().window(window).unwrap().generation;
    let request = app
        .submit(move |ctx, request| {
            let entry = ctx.app_sessions_mut().windows.get_mut(&window).unwrap();
            let tx = rename(entry.session.document().unwrap(), 70, 12, "사용자");
            entry.session.apply(&tx, 0).unwrap();
            Ok(RuntimeEvent::WindowViewChanged {
                request,
                session: window,
            })
        })
        .unwrap();
    assert!(matches!(
        next_solicited(&app),
        RuntimeEvent::WindowViewChanged { request: got, .. } if got == request
    ));
    let user = settle(&app, window, before, generation);

    // 승인 batch(앱 UI 승인 → batch job).
    let proposal = app
        .with_agent_edit(window, |agent| {
            grant(agent);
            queue_rename(agent, 71, "에이전트")
        })
        .unwrap()
        .wait()
        .unwrap()
        .unwrap();
    let before = traces(&app, window).len();
    let generation = app.state().window(window).unwrap().generation;
    let applied = app
        .apply_agent_proposal(window, session_id(), proposal, ui())
        .unwrap()
        .recv_timeout(WAIT)
        .unwrap();
    assert_eq!(applied.error, None);
    assert_eq!(applied.applied.len(), 1);
    let agent = settle(&app, window, before, generation);

    assert_eq!(
        user,
        PathTrace {
            published_dirty: true,
            autosave: Some(AutosaveTraceResult::Saved),
            generation_step: 1,
        }
    );
    assert_eq!(
        agent, user,
        "승인 batch의 경로 흔적이 사용자 command와 같음"
    );
    assert_eq!(disk_name(&project, 12), "사용자");
    assert_eq!(
        disk_name(&project, 11),
        "에이전트",
        "자동 저장이 승인 batch를 씀"
    );
}

#[test]
fn ten_approved_batches_are_one_window_history_entry() {
    // 검증 기준(XIX.5.5, 창 history): 한 lease 동안 승인 batch 10개를 적용해도 완료 전 창 history 항목은 늘지 않고, 정상
    // 완료가 "에이전트 편집" 항목 하나를 만듭니다. 창 Undo 한 번이 10개를 모두 되돌립니다.
    let project = saved_project("agent-path-group");
    let locks = TempDir::new("agent-path-group-locks");
    let mut session = ProjectWindowSession::load(identity(project.path()), window(1)).unwrap();
    let mut agent = WindowAgentEdit::with_lock_dir(locks.path().to_path_buf());
    let mut window = AgentWindow::new(&mut session, &mut agent);
    grant(&mut window);
    let entries = |w: &AgentWindow<'_>| w.session().history().history().entries().len();
    let before = entries(&window);
    let original = window
        .session()
        .document()
        .unwrap()
        .model()
        .record(sid(11))
        .unwrap()
        .display_name;
    for n in 0..10u64 {
        let proposal = queue_rename(&mut window, 80 + n, &format!("batch {n}"));
        window.apply_proposal(session_id(), proposal, ui()).unwrap();
        assert_eq!(entries(&window), before, "완료 전 창 history 항목 그대로");
    }
    let completed = window.complete(session_id(), id(99)).unwrap();
    assert_eq!(completed.batches, 10);
    assert_eq!(entries(&window), before + 1, "10 batch → history 1 entry");
    assert_eq!(window.history_names().undo, Some("에이전트 편집"));
    assert!(window.replay(false).unwrap());
    let name = window
        .session()
        .document()
        .unwrap()
        .model()
        .record(sid(11))
        .unwrap()
        .display_name;
    assert_eq!(name, original, "Undo 한 번이 10개 batch 전체를 되돌림");
}

#[test]
fn library_read_only_refusal_is_the_same_for_user_command_and_approved_batch() {
    // 검증 기준(XIX.5.4): 사전 검사 거부도 사용자 command와 같습니다. 저장된 참조의 외부 library에 없는 property override를
    // 같은 instance에 거는 편집은 사용자 경로(`ProjectWindowSession::apply`)와 승인 batch 경로 모두 같은 `check_libraries`
    // 거부이고, 승인 batch는 문서를 바꾸지 않고 제안을 `library-read-only` 판정으로 닫습니다.
    use stellar_core_types::reference::ComponentRef;
    use stellar_core_types::typed_value::TypedValue;
    use stellar_document::component::definition::ComponentPropertyId;
    use stellar_document::component::instance::OverrideKey;
    use stellar_ops::commands::swap::SwapInstance;
    use stellar_ops::library_fixture as lib;
    use stellar_ops::library_materialize::{
        add, AddRequest, DependencyName, LibraryTools, RefName, Repository, Selector,
    };
    use stellar_project::identity::{parse_project_id, ProjectIdentity};

    if !lib::has_git() {
        eprintln!("시스템 Git 없음: 건너뜀");
        return;
    }
    const SPACE: u64 = 9;
    let dir = stellar_ops::test_support::TempDir::new("agent-path-library-refusal");
    let card = lib::sid(SPACE, 1);
    let instance = lib::sid(SPACE, 100);
    let document = lib::sid(SPACE, 900);
    let project = lib::using_project(
        &dir.path,
        lib::document(SPACE, &[(instance, lib::instance_of(card))]),
    );
    let repo = lib::LibraryRepo::init(&dir.path.join("libraries"), "ds", 92);
    repo.release(
        SPACE,
        lib::components(&[(card, lib::sid(SPACE, 501), "Card")]),
        "v1",
    );
    let app_data = dir.path.join("app-data");
    let mut tools = LibraryTools::in_app_data(&app_data).unwrap();
    add(
        &project,
        &mut tools,
        &AddRequest {
            name: DependencyName::new("ds").unwrap(),
            repository: Repository::new(&repo.url).unwrap(),
            version: Selector::Tag(RefName::new("v1").unwrap()),
            components: [ComponentRef::new(card)].into(),
        },
        1,
    )
    .unwrap();

    let id = parse_project_id(&lib::library_id_text(93)).unwrap();
    let mut session =
        ProjectWindowSession::load(ProjectIdentity::new(id, &project).unwrap(), window(1)).unwrap();
    session.set_libraries(crate::library::WindowLibraries::open_in_app_data(
        &project, &app_data,
    ));
    let mut payload = lib::instance_of(card);
    payload.set_property_override(
        OverrideKey::direct(ComponentPropertyId::new(lib::sid(SPACE, 77))),
        TypedValue::String("x".into()),
    );
    let swap = Command::SwapInstance(SwapInstance {
        node: instance,
        payload,
    });

    // 사용자 command 경로의 거부.
    let state = session.document().unwrap();
    let user = CommandTransaction::new(id_n(120), stellar_commands::id::CommandOrigin::User)
        .with_command(state.revision(), swap.clone());
    let user_refusal = session.apply(&user, 0).unwrap_err();
    assert!(
        matches!(
            user_refusal,
            crate::window_session::WindowSessionEditError::Library(_)
        ),
        "{user_refusal:?}"
    );

    // 승인 batch 경로의 거부.
    let locks = TempDir::new("agent-path-library-refusal-locks");
    let mut agent = WindowAgentEdit::with_lock_dir(locks.path().to_path_buf());
    let mut w = AgentWindow::new(&mut session, &mut agent);
    w.start_session(session_id(), SessionOrigin::ExternalClient, "외부", 1)
        .unwrap();
    let key = w.permission_key(session_id());
    w.agent
        .permissions_mut(ui())
        .respond_connection(&key, true)
        .unwrap();
    let targets = LeaseTargets {
        document,
        targets: vec![instance],
        externals: Vec::new(),
    };
    w.submit_lease(session_id(), lease(), &targets).unwrap();
    assert_eq!(w.approve_lease(lease(), ui()).unwrap(), LeaseState::Granted);
    let revision = w.session().revision();
    let transaction = agent_transaction(
        w.session().document().unwrap().revision(),
        lease(),
        id_n(121),
        vec![swap],
    );
    let proposal = w.queue_proposal(session_id(), transaction).unwrap();
    let refused = w.apply_proposal(session_id(), proposal, ui()).unwrap_err();
    match &refused {
        AgentEditError::Window(error) => assert_eq!(error, &user_refusal, "같은 판정"),
        other => panic!("{other:?}"),
    }
    assert_eq!(w.session().revision(), revision, "문서 그대로");
    assert!(w.agent().provenance().batches().is_empty(), "적용 batch 0");
    assert_eq!(
        w.agent().sessions().proposal_status(session_id(), proposal),
        stellar_agent_edit::agent_history::ProposalStatus::Closed(
            stellar_agent_edit::verdict::Verdict::LibraryReadOnly
        )
    );
    assert_eq!(
        crate::agent_attached::refusal(&crate::agent_io::AgentIoError::Edit(refused)).code,
        "library-read-only"
    );
}

fn id_n(n: u64) -> CommandId {
    id(n)
}
