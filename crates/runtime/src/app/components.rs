//! 독립 컴포넌트 파일은 창 문서의 undo/history에 속하지 않습니다.
//!
//! 원본 읽기와 감시는 신뢰와 무관합니다(D1, ADR-0061 결정 8). 신뢰 상태는 symlink 정책
//! ([`ExternalAccess::from_trust`])만 정합니다. 신뢰하지 않은 프로젝트는 프로젝트 안 원본을 읽고, 프로젝트 밖
//! target의 내용은 읽지 않습니다.
//!
//! 컴포넌트 원본 감시(XIII.2): 프로젝트 session마다 [`FsEventsWatcher`] 하나를 둡니다. 감시는 그 프로젝트 창의
//! 첫 원본 읽기에서 시작하고, 프로젝트가 닫히거나 창이 모두 닫히면 끝납니다.
//! 컴포넌트 원본 변경([`FileWatchEvent::affects_component_sources`])을 보면 그 프로젝트의 모든 창에 원본
//! 다시 읽기를 예약합니다. 정의가 실제로 바뀐 창에는 요청 없는 `WINDOW_VIEW_CHANGED`(request 0)를 보내고
//! event 준비 신호를 깨웁니다(모듈 [`super`]의 [`AppRuntime::event_ready_fd`]).
//!
//! [`FsEventsWatcher`]: stellar_project::watcher::fsevents::FsEventsWatcher
//! [`FileWatchEvent::affects_component_sources`]: stellar_project::watcher::FileWatchEvent::affects_component_sources
//! [`ExternalAccess::from_trust`]: stellar_ops::component_source::ExternalAccess::from_trust
use super::*;
use crate::canvas::{CanvasComponentLibrary, LibraryOrder};
use crate::document_thread::DocumentSender;
use std::sync::atomic::AtomicBool;
use stellar_ops::component_source::ExternalAccess;

/// 감시 thread가 프로젝트·창 상태를 다시 확인하는 주기.
#[cfg(target_os = "macos")]
const COMPONENT_WATCH_POLL: Duration = Duration::from_millis(250);

impl AppShared {
    /// 원본 읽기 하나의 시작 순서를 정합니다.
    pub(super) fn next_library_order(&self) -> LibraryOrder {
        LibraryOrder(self.library_reads.fetch_add(1, Ordering::Relaxed) + 1)
    }
}

/// 문서 thread 밖(호출 thread)에서 창 하나의 컴포넌트 원본을 읽고, document thread에서 장면 정의를 바꿉니다.
///
/// `request`가 있으면 그 완료 event를 보냅니다. 없으면(감시가 예약한 읽기) 정의가 바뀐 경우에만 요청 없는
/// `WINDOW_VIEW_CHANGED`를 보냅니다. 신뢰한 정책(외부 target 읽기 허용)으로 읽은 결과는 반영 시점에 신뢰가
/// 철회됐으면 버립니다. 철회 뒤 셸이 다시 요청한 읽기는 외부 target을 읽지 않는 정책으로 정의를 채웁니다.
///
/// A drag or edit must not change what it shows, so a watched change that arrives meanwhile sets `retry` instead. So does
/// one that the full document queue refused.
///
/// A source file that cannot be read keeps the last good definitions. The request then fails with
/// [`RequestFailure::WindowSessionLoadFailed`]. A project whose trust or location cannot be verified loses its definitions.
fn reload_window_components(
    shared: &Arc<AppShared>,
    sender: &DocumentSender,
    session: WindowSessionHandle,
    request: Option<RequestId>,
    retry: &Arc<AtomicBool>,
) {
    let order = shared.next_library_order();
    let state = shared.current_state();
    let read = std::panic::catch_unwind(|| {
        let window = state.window(session)?;
        state
            .project(window.project)?
            .read_canvas_components(window.component_library.as_ref())
    })
    .unwrap_or(None);
    let publish = Arc::clone(shared);
    let held = Arc::clone(retry);
    let submitted = sender.submit(move |ctx| {
        let sessions = ctx.app_sessions_mut();
        let Some(entry) = sessions.windows.get_mut(&session) else {
            if let Some(request) = request {
                publish.outbox().push_back(RuntimeEvent::RequestFailed {
                    request,
                    failure: RequestFailure::UnknownWindowSession,
                    message: "창이 닫혔습니다".into(),
                });
            }
            return;
        };
        if request.is_none() && entry.session.edit_in_progress() {
            held.store(true, Ordering::SeqCst);
            return;
        }
        let trusted = sessions
            .projects
            .get(&entry.project)
            .is_some_and(|p| p.trust == TrustStatus::Trusted);
        let allowed = |access| trusted || access != ExternalAccess::Allowed;
        let (changed, failure) = match read {
            Some(Ok(library)) => {
                let library = Some(library).filter(|library| allowed(library.access));
                (entry.canvas.update_library(order, library), None)
            }
            Some(Err((access, reason))) if allowed(access) => (
                entry.canvas.library_read_failed(order, access),
                Some(format!("컴포넌트 원본을 읽지 못했습니다: {reason}")),
            ),
            _ => (
                entry.canvas.update_library(order, None),
                Some("프로젝트 위치나 신뢰를 확인하지 못해 컴포넌트 원본을 읽지 않았습니다".into()),
            ),
        };
        if changed || request.is_some() {
            publish.publish_state(build_state(ctx));
        }
        // A failed request does not tell the shell to redraw, so a dropped library sends its own change.
        if changed && (request.is_none() || failure.is_some()) {
            publish.push_unsolicited_view_change(session);
        }
        if let Some(request) = request {
            publish.outbox().push_back(match failure {
                Some(message) => RuntimeEvent::RequestFailed {
                    request,
                    failure: RequestFailure::WindowSessionLoadFailed,
                    message,
                },
                None => RuntimeEvent::WindowViewChanged { request, session },
            });
        }
    });
    if submitted.is_err() {
        if let Some(request) = request {
            shared.outbox().push_back(RuntimeEvent::RequestFailed {
                request,
                failure: RequestFailure::SaveFailed,
                message: "컴포넌트 캔버스 갱신을 접수하지 못했습니다".into(),
            });
        } else {
            retry.store(true, Ordering::SeqCst);
        }
    }
}

/// 프로젝트에 컴포넌트 원본 감시가 없으면 시작합니다(프로젝트 session마다 하나, 신뢰와 무관).
#[cfg(target_os = "macos")]
fn ensure_component_watch(
    shared: &Arc<AppShared>,
    sender: &DocumentSender,
    project: ProjectSessionId,
) {
    use stellar_project::watcher::fsevents::FsEventsWatcher;
    use stellar_project::watcher::{FileWatchEvent, ProjectFileWatcher};

    let state = shared.current_state();
    let Some(summary) = state.project(project) else {
        return;
    };
    let mut watches = shared
        .component_watches
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if watches.contains_key(&project) {
        return;
    }
    let Ok(mut watcher) = FsEventsWatcher::start(&summary.canonical_root, &[]) else {
        return;
    };
    let token = Arc::new(());
    watches.insert(project, Arc::clone(&token));
    drop(watches);
    // runtime이 끝나면 AppShared가 사라지므로 약한 참조로 감시를 끝냅니다.
    let weak = Arc::downgrade(shared);
    let sender = sender.clone();
    let retry = Arc::new(AtomicBool::new(false));
    let live_windows = move |shared: &AppShared| -> Option<Vec<WindowSessionHandle>> {
        let state = shared.current_state();
        state.project(project)?;
        let windows: Vec<_> = state
            .windows
            .iter()
            .filter(|w| w.project == project)
            .map(|w| w.session)
            .collect();
        (!windows.is_empty()).then_some(windows)
    };
    let spawned = std::thread::Builder::new()
        .name("stellar-component-watch".into())
        .spawn(move || loop {
            let events = watcher.wait(COMPONENT_WATCH_POLL);
            let Some(shared) = weak.upgrade() else {
                break;
            };
            let Some(windows) = live_windows(&shared) else {
                // 새 창이 감시를 찾는 동안 끝내지 않도록 표를 잠근 채 다시 확인합니다.
                let mut watches = shared
                    .component_watches
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if live_windows(&shared).is_some() {
                    continue;
                }
                if watches
                    .get(&project)
                    .is_some_and(|own| Arc::ptr_eq(own, &token))
                {
                    watches.remove(&project);
                }
                break;
            };
            if retry.swap(false, Ordering::SeqCst)
                || events.iter().any(FileWatchEvent::affects_component_sources)
            {
                for session in windows {
                    reload_window_components(&shared, &sender, session, None, &retry);
                }
            }
        });
    if spawned.is_err() {
        shared
            .component_watches
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&project);
    }
}

/// 프로젝트 범위 디스크 작업은 document thread 밖에서 실행합니다.
impl AppRuntime {
    /// 파일 읽기는 별도 worker, 메모리 장면 교체는 document thread에서 수행합니다. 그 프로젝트의 컴포넌트
    /// 원본 감시도 시작합니다(이미 있으면 그대로).
    pub fn reload_canvas_components(
        &self,
        session: WindowSessionHandle,
    ) -> Result<RequestId, RequestError> {
        let request = self.reserve_request()?;
        let sender = self.sender.clone();
        let shared = Arc::clone(&self.shared);
        let spawned = std::thread::Builder::new()
            .name("stellar-canvas-components".into())
            .spawn(move || {
                reload_window_components(&shared, &sender, session, Some(request), &Arc::default());
                #[cfg(target_os = "macos")]
                if let Some(window) = shared.current_state().window(session) {
                    ensure_component_watch(&shared, &sender, window.project);
                }
            });
        if spawned.is_err() {
            self.shared.release_one();
            return Err(RequestError::Stopped);
        }
        Ok(request)
    }
}

impl ProjectSummary {
    /// 원본 파일과 라이브러리의 조회는 worker에서 수행합니다. 신뢰와 무관하게 읽고, 창 세션의 신뢰 상태로
    /// symlink 읽기 정책만 정합니다(ADR-0061 결정 8). 외부 target을 읽는 정책이면 OS 신뢰 저장소도 다시
    /// 확인합니다.
    ///
    /// `None` means that the location or trust could not be verified. `Some(Err)` is a source that could not be read in a
    /// verified project, with the policy used and the reason.
    fn read_canvas_components(
        &self,
        previous: Option<&Arc<CanvasComponentLibrary>>,
    ) -> Option<Result<Arc<CanvasComponentLibrary>, (ExternalAccess, String)>> {
        let access = ExternalAccess::from_trust(self.trust);
        let verify = || match access {
            ExternalAccess::Allowed => self.verify_trust(),
            ExternalAccess::MetadataOnly => self.verify_location(),
        };
        verify().ok()?;
        let read = self.read_component_library(previous, access);
        verify().ok()?;
        Some(read.map_err(|reason| (access, reason)))
    }

    fn read_component_library(
        &self,
        previous: Option<&Arc<CanvasComponentLibrary>>,
        access: ExternalAccess,
    ) -> Result<Arc<CanvasComponentLibrary>, String> {
        let snapshot = stellar_ops::snapshot::open_snapshot(&self.canonical_root)
            .map_err(|error| error.to_string())?;
        if snapshot.project_id() != self.project_id {
            return Err("열린 프로젝트 ID가 바뀌었습니다".into());
        }
        let revision = snapshot.revision();
        if let Some(cached) =
            previous.filter(|cached| cached.revision == revision && cached.access == access)
        {
            let observed = stellar_ops::compare::working_component_hash(&snapshot)
                .map_err(|error| error.to_string())?;
            if observed == cached.source_hash {
                return Ok(Arc::clone(cached));
            }
        }
        let (definitions, files) =
            stellar_ops::component_source::project_library_with(&snapshot, access)
                .map_err(|error| error.to_string())?;
        let source_hash =
            stellar_project::document_io::component_source::source_set_hash(files.into_values())
                .map_err(|error| error.to_string())?;
        Ok(Arc::new(CanvasComponentLibrary {
            revision,
            source_hash,
            access,
            definitions,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_window_tests::{next_event, open_project, open_window};
    use crate::window_session::test_fixtures::saved_project;
    use stellar_project::document_io::component_source::{create, ComponentSource};

    #[test]
    fn broken_component_file_keeps_the_last_definitions() {
        let dir = saved_project("component-broken-file");
        let folder = dir.path().canonicalize().unwrap().join("design/components");
        std::fs::create_dir_all(&folder).unwrap();
        let [component, root] = [1, 2].map(|n| StableId::new_v7(7, 0, n));
        let source = ComponentSource::new(component, "Card".into(), root).unwrap();
        create(&folder, &source).unwrap();
        let app = AppRuntime::start().unwrap();
        let (session, _, _) = open_window(&app, open_project(&app, dir.path()));
        let library = || {
            let state = app.state();
            state.window(session).unwrap().component_library.clone()
        };
        let request = app.reload_canvas_components(session).unwrap();
        assert_eq!(
            next_event(&app),
            RuntimeEvent::WindowViewChanged { request, session }
        );
        let good = library().unwrap();
        assert_eq!(good.definitions.len(), 1);

        let file = std::fs::read_dir(&folder).unwrap().next().unwrap();
        std::fs::write(file.unwrap().path(), "component: [").unwrap();
        let request = app.reload_canvas_components(session).unwrap();
        let event = next_event(&app);
        assert!(
            matches!(
                event,
                RuntimeEvent::RequestFailed {
                    request: got,
                    failure: RequestFailure::WindowSessionLoadFailed,
                    ..
                } if got == request
            ),
            "{event:?}"
        );
        assert_eq!(library(), Some(good));
        // Only a change of trust drops them.
        app.sender
            .submit(move |ctx| {
                let window = ctx.app_sessions_mut().windows.get_mut(&session).unwrap();
                let order = LibraryOrder(u64::MAX);
                assert!(window
                    .canvas
                    .library_read_failed(order, ExternalAccess::Allowed));
                assert!(window.canvas.library.is_none());
            })
            .unwrap()
            .wait()
            .unwrap();
        app.shutdown().unwrap();
    }
}
