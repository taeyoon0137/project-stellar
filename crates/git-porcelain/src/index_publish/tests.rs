use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use super::*;
use crate::fixture::{fixture_git, GitFixture};
use crate::object::ObjectId;
use crate::snapshot::read_index_snapshot;

fn test_git() -> PathBuf {
    std::env::var_os("STELLAR_INDEX_PUBLISH_TEST_GIT")
        .map(PathBuf::from)
        .or_else(fixture_git)
        .expect("system Git required")
}

fn quote(path: &Path) -> String {
    format!("'{}'", path.to_str().unwrap().replace('\'', "'\\''"))
}

/// index v2 파일에서 첫 항목의 OID와 flags 위치(header 12 bytes, stat·mode 40 bytes 뒤).
const FIRST_OID: std::ops::Range<usize> = 52..72;
const FIRST_FLAGS: usize = 72;

/// `selected` 하나를 stage한 저장소와, 그 파일 내용을 바꾸는 후보. index 적용은 blob을 읽지 않으므로 후보 OID는
/// 고정값입니다.
fn staged(tag: &str) -> (GitFixture, WrittenCandidate) {
    let fx = GitFixture::new(test_git(), tag).unwrap();
    fx.write("selected", b"working").unwrap();
    fx.git(["add", "selected"]).unwrap();
    let index = std::fs::read(fx.work().join(".git/index")).unwrap();
    let oid: String = index[FIRST_OID]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let path = GitPath::from_bytes(b"selected");
    let base = IndexSnapshot {
        entries: vec![SnapshotEntry {
            path: path.clone(),
            mode: FileMode::REGULAR,
            oid: ObjectId::parse(&oid).unwrap(),
        }],
        unmerged: Vec::new(),
    };
    let change = WrittenFileDelta::Upsert {
        path,
        mode: FileMode::REGULAR,
        oid: ObjectId::parse(&"c".repeat(40)).unwrap(),
    };
    (fx, WrittenCandidate::for_test(base, vec![change]))
}

thread_local! {
    static BEFORE_LOCK: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
}

/// 적용이 기준 index를 읽은 뒤, `update-index`를 실행하기 직전에 이 스레드가 예약한 동작을 한 번 실행합니다.
pub(super) fn run_before_lock() {
    if let Some(action) = BEFORE_LOCK.take() {
        action();
    }
}

/// 기준 index를 읽은 뒤 lock을 잡기 전에 `external`로 고친 index를 끼워 넣습니다.
fn assert_external_change_is_kept(tag: &str, external: fn(&mut Vec<u8>)) {
    let (fx, candidate) = staged(tag);
    let index = fx.work().join(".git/index");
    let mut bytes = std::fs::read(&index).unwrap();
    external(&mut bytes);
    let (path, changed) = (index.clone(), bytes.clone());
    BEFORE_LOCK.set(Some(Box::new(move || {
        std::fs::write(path, changed).unwrap()
    })));
    assert_eq!(
        publish_candidate(&fx.gated(), fx.work(), &candidate, &GitCancelToken::new()),
        Err(PublishError::StaleBase)
    );
    assert!(BEFORE_LOCK.take().is_none(), "외부 변경이 끼어들지 않음");
    assert_eq!(std::fs::read(&index).unwrap(), bytes);
    assert!(!fx.work().join(".git/index.lock").exists());
}

#[test]
fn change_between_snapshot_and_lock_is_rejected_including_flags_only() {
    std::thread::scope(|scope| {
        // 같은 경로를 다른 blob으로 stage.
        scope.spawn(|| {
            assert_external_change_is_kept("publish-race-path", |index| {
                index[FIRST_OID].fill(0xee);
            });
        });
        // `update-index --assume-unchanged`: 항목은 그대로이고 flag만 바뀝니다.
        scope.spawn(|| {
            assert_external_change_is_kept("publish-race-flags", |index| {
                index[FIRST_FLAGS] |= 0x80;
            });
        });
    });
}

#[test]
fn cancel_after_git_commit_rolls_back_to_the_original_index() {
    let (fx, candidate) = staged("publish-after-commit-cancel");
    let hooks = fx.work().join(".git/hooks");
    std::fs::create_dir(&hooks).unwrap();
    let ready = fx.root().join("committed");
    // 첫 적용의 commit 뒤에서만 멈춥니다. 되돌리는 update-index에서도 사용자 hook은 그대로 실행됩니다. exec라
    // 취소의 SIGTERM에 바로 끝납니다.
    let hook = hooks.join("post-index-change");
    let script = format!(
        "#!/bin/sh\n[ -e {0} ] && exit 0\n: > {0}\nexec sleep 30\n",
        quote(&ready)
    );
    std::fs::write(&hook, script).unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let gate = fx.gated();
    let token = GitCancelToken::new();
    let result = std::thread::scope(|scope| {
        let job = scope.spawn(|| publish_with_receipt(&gate, fx.work(), &candidate, &token));
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ready.exists() && !job.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        token.cancel();
        job.join().unwrap()
    });
    assert!(
        ready.exists(),
        "post-index-change hook did not run: {result:?}"
    );
    let Err(PublishError::RolledBack {
        cause: Some(GitOpError::Gate(GatedRunError::Run(error))),
    }) = result
    else {
        panic!("expected rolled back outcome: {result:?}")
    };
    assert_eq!(error, GitRunError::Cancelled);
    assert_eq!(
        &read_index_snapshot(&fx.gated(), fx.work()).unwrap(),
        candidate.base_index()
    );
    assert_eq!(
        std::fs::read(fx.work().join("selected")).unwrap(),
        b"working"
    );
    assert!(!fx.work().join(".git/index.lock").exists());
}
