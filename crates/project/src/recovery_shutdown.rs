//! 정상 종료 marker와 스냅샷 cleanup (V.9.4).
//!
//! 창 세션 수명주기:
//!
//! - [`begin_window_session`]: 세션 시작 — 이전 정상 종료 marker를 제거합니다
//!   (실행 중 crash가 나면 marker 없음 = 비정상 종료로 판정).
//! - [`end_window_session_clean`]: 정상 종료 — 스냅샷을 삭제하고 정상 종료
//!   marker를 기록합니다.
//! - **비정상 종료(crash)에서는 아무 것도 호출되지 않으므로** 스냅샷이 그대로
//!   남고 marker가 없습니다 — 다음 실행에서 복구 제안(V.9.3) 대상이 됩니다.
//! - [`discard_snapshot`]: 정상 저장·정상 닫기·사용자 폐기로 스냅샷을 지웁니다. 먼저 지울 bytes의 hash를
//!   폐기 표식에 쓰고 스냅샷을 지운 뒤 표식을 지웁니다. 삭제가 실패하면 표식이 남고, 다음 시작의 probe는
//!   같은 bytes의 스냅샷을 stale([`StaleReason::Discarded`](crate::recovery_probe::StaleReason))로
//!   무시합니다(XIII.8.7). 같은 창이 뒤에 새 bytes를 기록하면 hash가 달라 다시 제안 대상입니다.

use std::path::PathBuf;

use stellar_core_types::ids::WindowSessionId;
use stellar_storage::atomic_file::write_file_atomic;
use stellar_storage::hash::ContentHash;

use crate::identity::ProjectIdentity;
use crate::recovery::{RecoverySnapshotStore, RecoveryStoreError};

/// 정상 종료 marker 파일 확장자.
const CLEAN_MARKER_EXTENSION: &str = "clean-exit";

fn marker_path(
    store: &RecoverySnapshotStore,
    identity: &ProjectIdentity,
    window_session: WindowSessionId,
) -> PathBuf {
    store
        .project_dir(identity)
        .join(format!("{window_session}.{CLEAN_MARKER_EXTENSION}"))
}

/// 세션 시작: 이전 정상 종료 marker를 제거합니다.
pub fn begin_window_session(
    store: &RecoverySnapshotStore,
    identity: &ProjectIdentity,
    window_session: WindowSessionId,
) -> Result<(), RecoveryStoreError> {
    let path = marker_path(store, identity, window_session);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(RecoveryStoreError::Io { path, source }),
    }
}

/// 정상 종료: 스냅샷을 폐기하고([`discard_snapshot`]) 정상 종료 marker를 기록합니다.
pub fn end_window_session_clean(
    store: &RecoverySnapshotStore,
    identity: &ProjectIdentity,
    window_session: WindowSessionId,
) -> Result<(), RecoveryStoreError> {
    discard_snapshot(store, identity, window_session)?;
    let path = marker_path(store, identity, window_session);
    let parent = path.parent().expect("marker 경로는 항상 부모가 있음");
    std::fs::create_dir_all(parent).map_err(|source| RecoveryStoreError::Io {
        path: parent.to_path_buf(),
        source,
    })?;
    write_file_atomic(&path, b"clean\n").map_err(|source| RecoveryStoreError::Io {
        path: path.clone(),
        source,
    })
}

/// 스냅샷을 폐기합니다(정상 저장·정상 닫기·사용자 폐기, XIII.8.7).
///
/// 순서: 지금 스냅샷 bytes의 hash를 폐기 표식에 기록 → 스냅샷 삭제 → 표식 삭제. 스냅샷이 없으면 남은 표식만
/// 지웁니다. 삭제가 실패하면 오류를 돌려주지만 표식은 남아, 다음 시작에서 그 스냅샷을 제안하지 않습니다.
/// 표식 기록이 실패해도 삭제는 시도합니다.
///
/// 결과는 스냅샷 삭제의 결과입니다. 스냅샷을 지웠으면 표식 기록·정리 실패는 오류로 돌려주지 않습니다. 가리킬
/// 스냅샷이 없어 표식은 판정에 영향이 없고, 남은 표식은 다음 폐기가 지웁니다.
pub fn discard_snapshot(
    store: &RecoverySnapshotStore,
    identity: &ProjectIdentity,
    window_session: WindowSessionId,
) -> Result<(), RecoveryStoreError> {
    let marker = store.discarded_marker_path(identity, window_session);
    let Some(bytes) = store.read_snapshot(identity, window_session)? else {
        // 지울 스냅샷이 없으면 남은 표식만 정리합니다(없으면 그대로).
        let _ = std::fs::remove_file(&marker);
        return Ok(());
    };
    let hash = ContentHash::compute(&bytes).to_string();
    // 표식 기록 실패는 삭제를 막지 않습니다. 삭제까지 실패하면 그 삭제 오류를 돌려줍니다.
    let _ = write_file_atomic(&marker, hash.as_bytes());
    store.remove_snapshot(identity, window_session)?;
    let _ = std::fs::remove_file(&marker);
    Ok(())
}

/// `bytes`가 폐기 표식이 가리키는(지우려다 남은) 스냅샷인지 판정합니다.
pub fn is_discarded(
    store: &RecoverySnapshotStore,
    identity: &ProjectIdentity,
    window_session: WindowSessionId,
    bytes: &[u8],
) -> bool {
    std::fs::read(store.discarded_marker_path(identity, window_session))
        .ok()
        .and_then(|text| String::from_utf8(text).ok())
        .and_then(|text| text.trim().parse::<ContentHash>().ok())
        .is_some_and(|hash| hash == ContentHash::compute(bytes))
}

/// 마지막 종료가 정상이었는지 판정합니다(marker 존재 여부).
pub fn was_clean_shutdown(
    store: &RecoverySnapshotStore,
    identity: &ProjectIdentity,
    window_session: WindowSessionId,
) -> bool {
    marker_path(store, identity, window_session).is_file()
}
