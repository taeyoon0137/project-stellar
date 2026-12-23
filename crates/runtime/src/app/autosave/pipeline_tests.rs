//! 앱 runtime의 stale 알림·선택(XII.7.7), 외부 변경 감시 반영(UX.4.1·UX.4.4), 닫기·Git UI flush(XIII.1.6·XIV.2.8),
//! 자동 저장 trace(XIII.1.7) 시험.

use super::*;
use crate::app_window_tests::{next_event, open_project, open_window};
use crate::window_session::test_fixtures::{rename, saved_project, sid, TempDir};
use stellar_ops::apply::{apply, ApplyMode, ApplyRequest, CommandInput};
use stellar_ops::lock::LockPolicy;
use stellar_ops::snapshot::open_snapshot;
use stellar_project::autosave::FlushPolicy;
use stellar_storage::generation::current::current_pointer_path;

fn policy(debounce_ms: u64, max_delay_ms: u64) -> AutosavePolicy {
    AutosavePolicy {
        debounce: Duration::from_millis(debounce_ms),
        max_delay: Duration::from_millis(max_delay_ms),
        app_deactivate_flush: FlushPolicy {
            timeout: Duration::from_millis(500),
        },
        window_close_flush: FlushPolicy {
            timeout: Duration::from_millis(5_000),
        },
    }
}

fn edit(app: &AppRuntime, session: WindowSessionHandle, command: u64, node: u64, name: &str) {
    let name = name.to_string();
    let request = app
        .submit(move |ctx, request| {
            let window = window_mut(ctx, session)?;
            let tx = rename(window.document().unwrap(), command, node, &name);
            window.apply(&tx, 0).unwrap();
            Ok(RuntimeEvent::WindowViewChanged { request, session })
        })
        .unwrap();
    assert!(matches!(
        next_event(app),
        RuntimeEvent::WindowViewChanged { request: got, .. } if got == request
    ));
}

fn name_of(app: &AppRuntime, session: WindowSessionHandle, node: u64) -> String {
    app.job(move |ctx: &mut DocumentContext| {
        ctx.app_sessions().windows[&session]
            .session
            .document()
            .unwrap()
            .model()
            .record(sid(node))
            .unwrap()
            .display_name
    })
    .unwrap()
    .wait()
    .unwrap()
}

fn generation(app: &AppRuntime, session: WindowSessionHandle) -> u64 {
    app.state().window(session).unwrap().generation
}

fn dirty(app: &AppRuntime, session: WindowSessionHandle) -> bool {
    app.state().window(session).unwrap().has_unsaved_changes
}

fn status(app: &AppRuntime, session: WindowSessionHandle) -> AutosaveStatus {
    app.state().window(session).unwrap().autosave
}

fn current(project: &TempDir) -> Vec<u8> {
    std::fs::read(current_pointer_path(project.path())).unwrap()
}

/// `until`이 참이 될 때까지 최대 10초 기다립니다.
fn wait_for(mut until: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if until() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    until()
}

/// 감시 thread가 감시기를 시작하고 첫 반영 job을 보낼 때까지 기다립니다. FSEvents stream 시작(`FSEventStreamStart`)은
/// fseventsd 왕복이라 기계가 바쁘면 오래 걸립니다(2026-12-01, 코드 서명 검사 시험과 runtime 시험을 함께 돌린 부하에서
/// 12.7초). 시작 전의 외부 변경은 감시기가 시작 직후 한 번 반영하지만, 그러면 반영을 기다리는 시간([`wait_for`]의 10초)에
/// OS 시작 지연이 섞여 시험이 실패했습니다. 그래서 외부 변경 전에 시작을 기다립니다. 상한은 멈춤을 막는 값입니다.
fn wait_until_watching(app: &AppRuntime) {
    let deadline = Instant::now() + Duration::from_secs(120);
    while app.shared.external_watch_jobs.load(Ordering::SeqCst) == 0 {
        assert!(
            Instant::now() < deadline,
            "외부 변경 감시기가 시작되지 않음"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn alerts(app: &AppRuntime) -> Vec<StaleAlert> {
    app.take_stale_alerts().unwrap().wait().unwrap()
}

/// 외부 writer(`stellar apply`)로 node 이름을 바꿉니다.
fn cli_rename(project: &TempDir, locks: &TempDir, node: u64, name: &str) {
    let snapshot = open_snapshot(project.path()).unwrap();
    apply(
        project.path(),
        &ApplyRequest {
            base_revision: snapshot.revision(),
            document: sid(1),
            commands: vec![CommandInput::Rename {
                node: sid(node),
                name: name.to_string(),
            }],
        },
        ApplyMode::Write,
        &LockPolicy::Required {
            dir: locks.path().to_path_buf(),
        },
    )
    .unwrap();
}

#[test]
fn watcher_applies_an_external_text_source_edit_and_rebuilds_the_cache() {
    // V.10.6·V.10.7(ADR-0088): 원본 파일 event가 반영 job을 만들고, clean 창은 Undo 가능한 항목 하나로 받으며 cache
    // generation을 원본에 맞춥니다. 자기 저장 event는 걸러집니다.
    let project = saved_project("pipeline-watch-source");
    let mut app = AppRuntime::start().unwrap();
    app.enable_autosave_with(policy(60_000, 60_000));
    let owner = open_project(&app, project.path());
    let (a, _, _) = open_window(&app, owner);
    assert!(
        stellar_project::document_io::session::read_source(project.path())
            .unwrap()
            .is_some(),
        "열기가 원본으로 옮김"
    );
    wait_until_watching(&app);
    // 시작 직후의 반영 job이 끝나야 아래 변경은 파일 event로만 반영됩니다.
    app.job(|_: &mut DocumentContext| ())
        .unwrap()
        .wait()
        .unwrap();
    let mut text = stellar_project::external_change::source::TextSourceSession::open(
        project.path(),
        crate::window_session::test_fixtures::window(77),
    )
    .unwrap();
    let tx = rename(text.document(), 900, 11, "Git pull");
    text.apply(&tx).unwrap();
    text.save().unwrap();
    assert!(
        wait_for(|| name_of(&app, a, 11) == "Git pull"),
        "감시 thread가 외부 원본을 반영"
    );
    assert!(!dirty(&app, a));
    // cache 맞춤 쓰기는 자동 저장 writer가 합니다(debounce 없이 flush).
    app.flush_autosave().unwrap();
    assert!(wait_for(|| generation(&app, a) == 2), "cache를 원본에 맞춤");
    let request = app.undo(a).unwrap();
    assert!(matches!(
        next_event(&app),
        RuntimeEvent::HistoryReplayed { request: got, applied: true, .. } if got == request
    ));
    assert_eq!(name_of(&app, a, 11), "n11");
    assert!(dirty(&app, a));
    app.shutdown().unwrap();
}

/// The last outside change arrives even when the document queue was full at that moment.
#[test]
fn a_full_document_queue_does_not_lose_the_last_external_change() {
    let project = saved_project("pipeline-watch-full");
    let locks = TempDir::new("pipeline-watch-full-locks");
    let mut app = AppRuntime::start().unwrap();
    app.enable_autosave_with(policy(60_000, 60_000));
    let owner = open_project(&app, project.path());
    let (a, _, _) = open_window(&app, owner);
    wait_until_watching(&app);
    let (release, blocked) = mpsc::channel::<()>();
    let submit = |job: Box<dyn FnOnce() + Send>| {
        app.sender
            .try_submit(SubmitOptions::command(), move |_: &mut DocumentContext| {
                job()
            })
            .is_ok()
    };
    assert!(submit(Box::new(move || blocked.recv().unwrap())));
    while submit(Box::new(|| ())) {}
    cli_rename(&project, &locks, 11, "CLI 편집");
    // Every file event has to arrive while the queue is still full. A later one would send the change anyway.
    std::thread::sleep(Duration::from_millis(300));
    release.send(()).unwrap();
    // The queue has to drain before the check below can use it.
    assert!(wait_for(|| {
        app.job(|_: &mut DocumentContext| ())
            .is_ok_and(|job| job.wait().is_ok())
    }));
    assert!(wait_for(|| name_of(&app, a, 11) == "CLI 편집"));
    app.shutdown().unwrap();
}

#[test]
fn external_change_over_a_dirty_window_is_reconciled_and_autosave_resumes() {
    // XIII.3.4(ADR-0110 결정 2): 외부 writer와 dirty가 겹쳐도 겹치지 않는 변경이면 자동 병합하고, stale 알림 없이
    // 자동 저장이 병합 결과를 씁니다.
    let project = saved_project("pipeline-reconcile");
    let locks = TempDir::new("pipeline-reconcile-locks");
    let mut app = AppRuntime::start().unwrap();
    app.enable_autosave_with(policy(60_000, 60_000));
    let owner = open_project(&app, project.path());
    let (a, _, _) = open_window(&app, owner);
    edit(&app, a, 700, 12, "로컬");
    cli_rename(&project, &locks, 11, "CLI 편집");
    app.sync_external_changes(owner).unwrap().wait().unwrap();
    assert_eq!(alerts(&app), Vec::new(), "두 선택지 alert 0");
    assert_eq!(name_of(&app, a, 12), "로컬", "편집 보존");
    assert_eq!(name_of(&app, a, 11), "CLI 편집", "외부 변경 반영");
    assert!(dirty(&app, a));
    app.flush_autosave().unwrap();
    assert!(wait_for(|| !dirty(&app, a)), "자동 저장 재개");
    let saved = open_snapshot(project.path())
        .unwrap()
        .document_records(sid(1))
        .unwrap();
    let saved_name = |node: u64| {
        saved
            .nodes
            .iter()
            .find(|n| n.id == sid(node))
            .unwrap()
            .display_name
            .clone()
    };
    assert_eq!(saved_name(11), "CLI 편집");
    assert_eq!(saved_name(12), "로컬");
    app.shutdown().unwrap();
}

#[test]
fn overlapping_external_change_leaves_the_two_choices_without_writing() {
    // XIII.3.4: 같은 속성을 외부 writer와 창이 다르게 바꾸면 자동 적용하지 않고 두 선택지 상태로 둡니다.
    let project = saved_project("pipeline-reconcile-overlap");
    let locks = TempDir::new("pipeline-reconcile-overlap-locks");
    let mut app = AppRuntime::start().unwrap();
    app.enable_autosave_with(policy(60_000, 60_000));
    let owner = open_project(&app, project.path());
    let (a, _, _) = open_window(&app, owner);
    edit(&app, a, 700, 12, "로컬");
    cli_rename(&project, &locks, 12, "CLI 편집");
    app.sync_external_changes(owner).unwrap().wait().unwrap();
    assert_eq!(
        alerts(&app),
        vec![StaleAlert {
            session: a,
            resolution: StaleResolution::Choose,
        }]
    );
    let before = current(&project);
    app.flush_autosave().unwrap();
    // flush job이 끝난 뒤 진행 중인 쓰기가 없으면 flush가 쓴 것도 없습니다.
    let flushed = app
        .job(|ctx: &mut DocumentContext| any_in_flight(ctx.app_sessions()))
        .unwrap();
    if flushed.wait().unwrap() {
        assert!(wait_for(|| !app
            .shared
            .autosave_writing
            .load(Ordering::SeqCst)));
    }
    assert_eq!(current(&project), before);
    assert_eq!(status(&app, a), AutosaveStatus::Stale);
    assert_eq!(name_of(&app, a, 12), "로컬", "편집 보존");
    // 두 선택지 가운데 UseCurrentWindow가 이 창 문서를 씁니다.
    assert!(matches!(
        app.resolve_stale(a, StaleSaveChoice::UseCurrentWindow)
            .unwrap()
            .wait()
            .unwrap(),
        Ok(StaleResolved::Saved(_))
    ));
    assert_ne!(current(&project), before);
    app.shutdown().unwrap();
}

/// While the document files are gone, the window keeps its document and does not go back to the older cache.
#[test]
fn a_missing_document_keeps_the_window_until_the_files_return() {
    let project = saved_project("pipeline-missing-document");
    let mut app = AppRuntime::start().unwrap();
    app.enable_autosave_with(policy(60_000, 60_000));
    let owner = open_project(&app, project.path());
    let (a, _, _) = open_window(&app, owner);
    edit(&app, a, 700, 12, "로컬");
    let (design, away) = (project.path().join("design"), project.path().join("away"));
    assert!(wait_for(|| design.join("document.stellar.yaml").exists()));
    let names: Vec<_> = std::fs::read_dir(&design)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name != "generations" && name != "objects")
        .collect();
    let sync = || {
        app.sync_external_changes(owner).unwrap().wait().unwrap();
        let status = app.external_status(a).unwrap().wait().unwrap().unwrap();
        assert_eq!(name_of(&app, a, 12), "로컬");
        assert!(dirty(&app, a));
        status.rejection
    };
    std::fs::create_dir(&away).unwrap();
    for name in &names {
        std::fs::rename(design.join(name), away.join(name)).unwrap();
    }
    assert!(sync().unwrap().contains("document.stellar.yaml"));
    // A save that meets the missing files stops. It must not stay stopped once they are back.
    assert!(matches!(
        app.flush_for_close(a, Duration::from_secs(5)),
        FlushOutcome::Blocked(FlushBlock::Stale(_))
    ));
    for name in &names {
        std::fs::rename(away.join(name), design.join(name)).unwrap();
    }
    assert_eq!(sync(), None);
    assert_eq!(status(&app, a), AutosaveStatus::Pending);
    app.shutdown().unwrap();
}

/// `.stellar/journal`을 파일로 막은 상태. [`BlockedJournal::restore`]가 되돌립니다.
pub(crate) struct BlockedJournal {
    journal: std::path::PathBuf,
    backup: Option<std::path::PathBuf>,
}

impl BlockedJournal {
    pub(crate) fn restore(self) {
        std::fs::remove_file(&self.journal).unwrap();
        if let Some(backup) = &self.backup {
            match std::fs::rename(backup, &self.journal) {
                Ok(()) => {}
                // 막은 파일을 지운 뒤 옮기기 전에 다시 시도한 자동 저장이 journal 폴더를 새로 만들 수 있습니다(병렬 시험
                // 부하에서 rename이 DirectoryNotEmpty로 실패). 옛 폴더에 남은 거래가 없으면 버리고 새 폴더를 씁니다.
                Err(_) if self.journal.is_dir() => {
                    let leftover = std::fs::read_dir(backup)
                        .unwrap()
                        .filter_map(Result::ok)
                        .any(|entry| entry.file_name().to_string_lossy().starts_with("tx-"));
                    assert!(!leftover, "옛 journal에 남은 거래가 없어야 함");
                    std::fs::remove_dir_all(backup).unwrap();
                }
                Err(error) => panic!("journal 되돌리기: {error}"),
            }
        }
    }
}

/// 텍스트 원본 저장 journal 자리를 파일로 막아 원본 쓰기가 실패하게 합니다.
pub(crate) fn block_journal(root: &std::path::Path) -> BlockedJournal {
    let journal = root.join(".stellar").join("journal");
    let backup = root.join("journal-backup");
    let moved = std::fs::rename(&journal, &backup).is_ok();
    std::fs::create_dir_all(journal.parent().unwrap()).unwrap();
    std::fs::write(&journal, b"blocked").unwrap();
    BlockedJournal {
        journal,
        backup: moved.then_some(backup),
    }
}

/// 이어진 편집은 마지막 편집에서 지연 시간이 지난 뒤 한 번에 저장됩니다.
#[test]
fn edits_are_saved_once_after_the_debounce() {
    let project = saved_project("autosave-debounce");
    let mut app = AppRuntime::start().unwrap();
    let debounce = Duration::from_millis(60);
    app.enable_autosave_with(policy(60, 60_000));
    let (a, _, _) = open_window(&app, open_project(&app, project.path()));
    let first = Instant::now();
    edit(&app, a, 700, 12, "하나");
    edit(&app, a, 701, 12, "둘");
    let last = Instant::now();
    edit(&app, a, 702, 12, "셋");
    let editing = first.elapsed();
    assert!(wait_for(|| !dirty(&app, a)));
    assert!(last.elapsed() >= debounce, "지연 전에 저장함");
    // 바쁜 기계에서 편집 사이가 지연 시간보다 길었으면 저장 횟수는 판단하지 않습니다.
    assert!(generation(&app, a) == 2 || editing >= debounce);
    app.shutdown().unwrap();
}

#[test]
fn close_flush_returns_a_decision_state_and_never_discards_edits() {
    // XIII.1.6: timeout·failure fixture.
    let project = saved_project("pipeline-close");
    let app = AppRuntime::start().unwrap();
    let owner = open_project(&app, project.path());
    let (a, _, _) = open_window(&app, owner);
    assert_eq!(
        app.flush_for_close(a, Duration::from_secs(5)),
        FlushOutcome::Clean
    );

    // 실패: 텍스트 원본 저장 journal(.stellar/journal)을 파일로 막습니다(원본이 Git 원본, ADR-0088).
    edit(&app, a, 700, 11, "닫기 전 편집");
    let blocked = block_journal(project.path());
    let outcome = app.flush_for_close(a, Duration::from_secs(5));
    assert!(
        matches!(&outcome, FlushOutcome::Blocked(FlushBlock::Failed(code)) if code == "source"),
        "{outcome:?}"
    );
    assert!(!outcome.may_close());
    assert!(dirty(&app, a), "실패해도 편집은 메모리에 남음");
    blocked.restore();

    // 시간 초과: document thread가 바쁘면 제한 시간 안에 끝나지 않습니다. 넘긴 flush는 취소하지 않고 끝까지
    // 실행되어 편집을 저장합니다(버리지 않음).
    let (release, busy) = mpsc::channel::<()>();
    let _busy = app
        .job(move |_: &mut DocumentContext| busy.recv().is_ok())
        .unwrap();
    assert_eq!(
        app.flush_for_close(a, Duration::from_millis(5)),
        FlushOutcome::Blocked(FlushBlock::TimedOut)
    );
    release.send(()).unwrap();
    assert!(wait_for(|| generation(&app, a) == 2));
    assert_eq!(name_of(&app, a, 11), "닫기 전 편집");

    // 정상 저장.
    edit(&app, a, 701, 11, "다시");
    assert_eq!(
        app.flush_for_close(a, Duration::from_secs(5)),
        FlushOutcome::Saved { generation: 3 }
    );
    let outcomes = app.flush_for_deactivate(Duration::from_secs(5));
    assert_eq!(outcomes, vec![(a, FlushOutcome::Clean)]);
    app.shutdown().unwrap();
}
