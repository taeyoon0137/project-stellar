//! 직접 파일 편집 경고 test (XIX.8.2, ADR-0139 결정 3·개정 2026-11-30).
//!
//! terminal의 agent가 MCP 없이 파일을 고친 것을 텍스트 원본 파일 직접 쓰기(편집기·Git과 같은 외부 writer)로 흉내 냅니다. 그
//! 변경은 lease 판정을 거치지 않고 창 session의 외부 변경 반영 경로(`sync_external`)로만 들어오며, 에이전트 출처 색인·승인
//! 경로에는 들어가지 않아야 합니다. `stellar apply`는 쓰기 전에 같은 조정자에서 lease를 읽어 거부하므로(ADR-0146 결정 3)
//! 직접 편집 흉내로 쓰지 않습니다. 창·에이전트·CLI는 같은 잠금 디렉터리를 씁니다(제품 경로는 모두 OS 사용자 데이터의
//! 잠금 디렉터리).

use stellar_agent_edit::agent_history::{EndReason, SessionOrigin};
use stellar_agent_edit::lease::{LeaseState, LeaseTargets};
use stellar_agent_edit::permission::AgentSessionId;
use stellar_commands::id::{CommandId, CommandOrigin};
use stellar_commands::lock::lease::LeaseId;
use stellar_core_types::ids::StableId;
use stellar_ops::apply::{apply, ApplyError, ApplyMode, ApplyRequest, CommandInput};
use stellar_ops::lock::LockPolicy;
use stellar_ops::snapshot::open_snapshot;
use stellar_project::document_io::session::read_source;
use stellar_project::external_change::source::TextSourceSession;

use super::*;
use crate::agent_edit::AgentWindow;
use crate::agent_observe::drain;
use crate::window_session::test_fixtures::{
    open_with_locks, rename, saved_project, sid, window, TempDir,
};
use crate::window_session::{ExternalSync, ProjectWindowSession};

fn ui() -> UserUiAction {
    UserUiAction::from_user_interface()
}

fn session_id() -> AgentSessionId {
    AgentSessionId(sid(720))
}

struct Fixture {
    project: TempDir,
    locks: TempDir,
    session: ProjectWindowSession,
    agent: WindowAgentEdit,
}

fn fixture(tag: &str) -> Fixture {
    let project = saved_project(tag);
    let locks = TempDir::new(&format!("{tag}-locks"));
    // 창을 열면 chunk 프로젝트가 텍스트 원본으로 옮겨집니다(직접 편집 대상 파일이 생김).
    let session = open_with_locks(&project, &locks, 1);
    Fixture {
        project,
        locks,
        session,
        agent: WindowAgentEdit::default(),
    }
}

/// terminal agent의 직접 파일 편집: 텍스트 원본 파일을 고쳐 씁니다. lease 조정자를 보지 않습니다.
fn direct_edit(f: &Fixture, node: u64, name: &str) {
    let mut text = TextSourceSession::open(f.project.path(), window(77)).unwrap();
    let tx = rename(text.document(), 900 + node, node, name);
    text.apply(&tx).unwrap();
    text.save().unwrap();
}

/// 같은 잠금 디렉터리를 쓰는 `stellar apply`(headless) 이름 변경.
fn cli_rename(f: &Fixture, node: u64, name: &str) -> Result<(), ApplyError> {
    let request = ApplyRequest {
        base_revision: open_snapshot(f.project.path()).unwrap().revision(),
        document: sid(1),
        commands: vec![CommandInput::Rename {
            node: sid(node),
            name: name.to_string(),
        }],
    };
    apply(
        f.project.path(),
        &request,
        ApplyMode::Write,
        &LockPolicy::Required {
            dir: f.locks.path().to_path_buf(),
        },
    )
    .map(|_| ())
}

/// 창이 외부 변경을 받아들이고(일반 외부 경로) 상태 게시 앞 관찰을 비웁니다.
fn sync_and_publish(f: &mut Fixture, n: u64) {
    let synced = f
        .session
        .sync_external(CommandId::from_stable_id(StableId::new_v7(n, 0x0e0e, n)));
    assert!(matches!(synced, ExternalSync::Applied { .. }), "{synced:?}");
    drain(&mut AgentWindow::new(&mut f.session, &mut f.agent));
}

fn name(f: &Fixture, node: u64) -> String {
    f.session
        .document()
        .unwrap()
        .model()
        .record(sid(node))
        .unwrap()
        .display_name
}

fn last_origin(f: &Fixture) -> CommandOrigin {
    f.session
        .history()
        .history()
        .entries()
        .last()
        .unwrap()
        .origin
}

fn start(f: &mut Fixture) {
    let mut window = AgentWindow::new(&mut f.session, &mut f.agent);
    window
        .start_session(session_id(), SessionOrigin::ExternalClient, "외부", 1)
        .unwrap();
    drain(&mut window);
}

/// 세션을 시작하고 `node` subtree lease를 승인합니다.
fn start_with_lease(f: &mut Fixture, node: u64) {
    let mut window = AgentWindow::new(&mut f.session, &mut f.agent);
    window
        .start_session(session_id(), SessionOrigin::ExternalClient, "외부", 1)
        .unwrap();
    let lease = LeaseId(sid(920));
    let targets = LeaseTargets {
        document: sid(1),
        targets: vec![sid(node)],
        externals: Vec::new(),
    };
    window.submit_lease(session_id(), lease, &targets).unwrap();
    assert_eq!(
        window.approve_lease(lease, ui()).unwrap(),
        LeaseState::Granted
    );
    drain(&mut window);
}

#[test]
fn no_session_means_no_warning_even_with_external_writes() {
    let mut f = fixture("direct-edit-none");
    assert_eq!(f.agent.direct_edit_warning(), DirectEditWarning::Inactive);
    direct_edit(&f, 12, "외부");
    sync_and_publish(&mut f, 1);
    assert_eq!(name(&f, 12), "외부");
    assert_eq!(f.agent.direct_edit_warning(), DirectEditWarning::Inactive);
}

#[test]
fn direct_edit_during_a_session_takes_the_external_path_and_raises_the_warning() {
    // 검증 기준(XIX.8.2): direct edit fixture가 external path를 씀. 변경은 일반 외부 반영(System 출처 history 항목)으로만
    // 들어오고 에이전트 출처 batch·승인 대기 제안은 0입니다. 경고 상태가 그 사실을 나타냅니다.
    let mut f = fixture("direct-edit-session");
    start(&mut f);
    assert_eq!(
        f.agent.direct_edit_warning(),
        DirectEditWarning::Unprotected { sessions: 1 },
        "활성 세션 동안 상시 안내"
    );
    direct_edit(&f, 12, "터미널");
    sync_and_publish(&mut f, 2);
    assert_eq!(name(&f, 12), "터미널", "외부 변경 반영");
    assert_eq!(
        last_origin(&f),
        CommandOrigin::System,
        "일반 외부 반영 경로"
    );
    assert!(f.agent.provenance().batches().is_empty(), "에이전트 출처 0");
    assert_eq!(f.agent.sessions().pending_proposals(session_id()), 0);
    assert!(
        f.agent.sessions().is_active(session_id()),
        "lease 없는 세션은 유지"
    );
    assert_eq!(
        f.agent.direct_edit_warning(),
        DirectEditWarning::ExternalWriteSeen {
            writes: 1,
            ended_sessions: 0
        }
    );
    // 사용자가 확인하면 상시 안내로 돌아갑니다(문서는 그대로).
    let revision = f.session.revision();
    f.agent.acknowledge_direct_edit(ui());
    assert_eq!(
        f.agent.direct_edit_warning(),
        DirectEditWarning::Unprotected { sessions: 1 }
    );
    assert_eq!(f.session.revision(), revision);
}

#[test]
fn direct_file_edit_inside_a_lease_bypasses_protection_but_stellar_apply_is_rejected() {
    // lease가 지키는 node를 `stellar apply`로 고치면 같은 조정자에서 lease를 읽어 거부합니다(ADR-0146 결정 3). 원본 파일을
    // 직접 고치면 lease 판정을 거치지 않고 반영됩니다(우회). 겹침은 반영 뒤 관찰이 알아채 세션을 LeaseConflict로 끝내고
    // (XIX.7.2), 경고는 세션이 끝난 뒤에도 확인 전까지 남습니다.
    let mut f = fixture("direct-edit-lease");
    start_with_lease(&mut f, 11);
    let before = read_source(f.project.path()).unwrap().unwrap().base;
    match cli_rename(&f, 11, "CLI 쓰기") {
        Err(ApplyError::Rejected { reason, .. }) => assert!(reason.contains("lease"), "{reason}"),
        other => panic!("lease 거부가 아님: {other:?}"),
    }
    assert_eq!(
        read_source(f.project.path()).unwrap().unwrap().base,
        before,
        "거부된 apply는 파일을 쓰지 않음"
    );
    let synced = f
        .session
        .sync_external(CommandId::from_stable_id(StableId::new_v7(3, 0x0e0e, 3)));
    assert!(matches!(synced, ExternalSync::Unchanged), "{synced:?}");

    direct_edit(&f, 11, "lease 밖 쓰기");
    sync_and_publish(&mut f, 3);
    assert_eq!(name(&f, 11), "lease 밖 쓰기", "lease 보호를 우회해 반영");
    assert_eq!(
        f.agent.sessions().end_reason(session_id()),
        Some(EndReason::LeaseConflict)
    );
    assert_eq!(
        f.agent.direct_edit_warning(),
        DirectEditWarning::ExternalWriteSeen {
            writes: 1,
            ended_sessions: 1
        }
    );
    f.agent.acknowledge_direct_edit(ui());
    assert_eq!(f.agent.direct_edit_warning(), DirectEditWarning::Inactive);
}

#[test]
fn another_app_windows_save_is_not_counted_as_a_direct_edit() {
    // 같은 프로세스의 다른 앱 창 저장은 lease 판정을 거친 사용자 편집입니다. 반영해도 직접 파일 편집으로 세지 않습니다
    // (writer 판정, ADR-0142 결정 5·ADR-0139 개정).
    let mut f = fixture("direct-edit-app-window");
    start(&mut f);
    let mut other = open_with_locks(&f.project, &f.locks, 2);
    let tx = rename(other.document().unwrap(), 30, 12, "다른 창");
    other.apply(&tx, 0).unwrap();
    assert!(other.save_now().unwrap().written);
    sync_and_publish(&mut f, 4);
    assert_eq!(name(&f, 12), "다른 창", "다른 창 저장 반영");
    assert_eq!(
        f.agent.direct_edit_warning(),
        DirectEditWarning::Unprotected { sessions: 1 }
    );
}

#[test]
fn the_windows_own_save_that_changes_the_library_is_not_a_direct_edit() {
    // lease를 쥔 세션이 있으면 창은 문서 밖 의미(컴포넌트·token·asset)를 기억해 둡니다. 이 창이 이미지를 배치해 저장하면
    // 원본의 asset 기록이 바뀌지만 외부 writer가 아니므로 세지 않습니다(문서 밖 의미 받기도 같은 writer 기준).
    use stellar_assets::media_type::MediaType;
    use stellar_assets::record::AssetRecord;
    use stellar_commands::command::Command;
    use stellar_commands::node_ops::InsertNode;
    use stellar_commands::transaction::CommandTransaction;
    use stellar_core_types::reference::AssetRef;
    use stellar_core_types::value::Size2;
    use stellar_document::image::ImagePayload;
    use stellar_document::records::{NodePayload, NodeRecord};
    use stellar_storage::hash::ContentHash;

    let mut f = fixture("direct-edit-own-library");
    start_with_lease(&mut f, 12);
    let model = f.session.document().unwrap().model();
    let insert = InsertNode::single(NodeRecord {
        id: sid(701),
        parent: Some(sid(10)),
        order_key: model.next_child_order_key(sid(10)),
        visible: true,
        locked: false,
        display_name: "logo".into(),
        payload: NodePayload::Image(ImagePayload::new(
            AssetRef::new(sid(703)),
            Size2::new(24., 16.).unwrap(),
        )),
    });
    let tx = CommandTransaction::new(
        CommandId::from_stable_id(StableId::new_v7(31, 0x0e0e, 31)),
        CommandOrigin::User,
    )
    .with_command(f.session.revision(), Command::InsertNode(insert));
    f.session.apply(&tx, 0).unwrap();
    std::sync::Arc::make_mut(&mut f.session.image_records).insert(
        sid(703),
        AssetRecord::new(
            ContentHash::compute(b"png"),
            MediaType::new("image/png").unwrap(),
            3,
            None,
        ),
    );
    assert!(f.session.save_now().unwrap().written);
    drain(&mut AgentWindow::new(&mut f.session, &mut f.agent));
    assert!(f.agent.sessions().is_active(session_id()), "세션 유지");
    assert_eq!(
        f.agent.direct_edit_warning(),
        DirectEditWarning::Unprotected { sessions: 1 }
    );
}

#[test]
fn a_direct_edit_of_a_library_file_is_counted_without_a_lease() {
    // 문서 밖 의미 파일(token)만 바뀐 외부 변경도 활성 세션이 있으면 lease와 관계없이 셉니다(반영하는 자리에서 writer로 셈).
    use stellar_core_types::typed_value::TypedValue;
    use stellar_core_types::value::Length;
    use stellar_project::document_io::source_v4::project::{decode, encode};
    use stellar_project::document_io::source_v4::token::{TokenSetSource, TokenSource};

    let mut f = fixture("direct-edit-library");
    start(&mut f);
    let files = read_source(f.project.path()).unwrap().unwrap().files;
    let mut text = decode(&files).unwrap();
    text.token_sets.push(TokenSetSource {
        computed: Vec::new(),
        id: sid(3_000),
        name: "Brand Space".into(),
        tokens: vec![TokenSource {
            id: sid(3_001),
            name: "space/4".into(),
            expression: sid(3_002),
            value: TypedValue::Length(Length::new(16.0).unwrap()),
        }],
    });
    let (path, content) = encode(&text)
        .unwrap()
        .files
        .into_iter()
        .find(|(path, _)| path.starts_with("tokens/"))
        .unwrap();
    let target = f.project.path().join("design").join(path);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(target, content).unwrap();
    let revision = f.session.revision();
    let synced = f
        .session
        .sync_external(CommandId::from_stable_id(StableId::new_v7(5, 0x0e0e, 5)));
    assert!(
        matches!(synced, ExternalSync::Applied { changes: None, .. }),
        "문서 밖 의미만 받음: {synced:?}"
    );
    drain(&mut AgentWindow::new(&mut f.session, &mut f.agent));
    assert_eq!(f.session.revision(), revision, "문서 그대로");
    assert_eq!(
        f.agent.direct_edit_warning(),
        DirectEditWarning::ExternalWriteSeen {
            writes: 1,
            ended_sessions: 0
        }
    );
}
