//! 창 session을 [`AppRuntime`] 경계로 여닫는 테스트(XII.2.2 이후 창 session 행 공용).

use std::path::Path;
use std::time::{Duration, Instant};

use stellar_core_types::ids::StableId;

use crate::app::{AppRuntime, ProjectSessionId, RequestId, RuntimeEvent, WindowSessionHandle};

/// 요청 없는 표시 변경까지 포함해 다음 event를 최대 5초 기다립니다.
pub(crate) fn next_any_event(app: &AppRuntime) -> RuntimeEvent {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(event) = app.pop_event() {
            return event;
        }
        assert!(Instant::now() < deadline, "완료 event가 오지 않았습니다");
        std::thread::yield_now();
    }
}

/// 다음 요청 완료 event를 기다립니다. 글꼴 읽기 완료 같은 요청 없는 표시 변경은 언제든 올 수 있으므로(ADR-0067 §5)
/// 건너뜁니다.
pub(crate) fn next_event(app: &AppRuntime) -> RuntimeEvent {
    loop {
        let event = next_any_event(app);
        if event.request() != RequestId(0) {
            return event;
        }
    }
}

pub(crate) fn open_project(app: &AppRuntime, root: &Path) -> ProjectSessionId {
    let request = app.open_project(root).unwrap();
    match next_event(app) {
        RuntimeEvent::ProjectOpened {
            request: got,
            project,
            ..
        } => {
            assert_eq!(got, request);
            project
        }
        other => panic!("프로젝트 열기 실패: {other:?}"),
    }
}

/// 창 session을 열고 (handle, 작업 문서 id, generation)을 돌려줍니다.
pub(crate) fn open_window(
    app: &AppRuntime,
    project: ProjectSessionId,
) -> (WindowSessionHandle, StableId, u64) {
    let request = app.open_window_session(project).unwrap();
    match next_event(app) {
        RuntimeEvent::WindowSessionOpened {
            request: got,
            project: owner,
            session,
            document_id,
            generation,
            ..
        } => {
            assert_eq!(got, request);
            assert_eq!(owner, project);
            (session, document_id, generation)
        }
        other => panic!("창 session 열기 실패: {other:?}"),
    }
}
