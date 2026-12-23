//! lease 조정자 test (XIX.4.5, XIX.4.6, XIX.4.7).

use super::*;
use crate::command::test_fixtures::{definition, frame, sid};
use stellar_document::model::DocumentModel;

const CHILD_DIR_ENV: &str = "STELLAR_TEST_LEASE_CHILD_DIR";
const CHILD_MODE_ENV: &str = "STELLAR_TEST_LEASE_CHILD_MODE";
const KEY: &str = "0123456789abcdef0123456789abcdef";

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "stellar-lease-{name}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// root(10) ─ 11 ─ 13 ─ 14, root ─ 12.
fn model() -> DocumentModel {
    let mut model = DocumentModel::new(definition());
    for (id, parent, key) in [
        (10, None, 0x10),
        (11, Some(10), 0x10),
        (12, Some(10), 0x20),
        (13, Some(11), 0x10),
        (14, Some(13), 0x10),
    ] {
        model.insert_node(frame(id, parent, key)).expect("node");
    }
    model
}

fn lease(id: u64, roots: &[u64]) -> Lease {
    let model = model();
    Lease {
        id: LeaseId(sid(id)),
        subtrees: roots
            .iter()
            .map(|root| SubtreeLock::capture(&model, sid(*root)).unwrap())
            .collect(),
        externals: Vec::new(),
    }
}

/// 다른 프로세스가 쥔 lease를 봅니다. 자식 프로세스는 이 test binary의 [`child_process_holds_lease`]입니다.
#[test]
fn other_process_lease_is_shared_and_freed_when_it_exits() {
    // 검증 기준(XIX.4.5): 다른 프로세스와도 lease를 공유하고, 그 프로세스가 비정상 종료해도 남지 않습니다.
    for mode in ["release", "crash"] {
        let temp = TempDir::new(&format!("process-{mode}"));
        let ready = temp.0.join("ready");
        let release = temp.0.join("release");
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "lock::coordinator::tests::child_process_holds_lease",
                "--ignored",
                "--test-threads=1",
            ])
            .env(CHILD_DIR_ENV, &temp.0)
            .env(CHILD_MODE_ENV, mode)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !ready.exists() {
            assert!(std::time::Instant::now() < deadline, "자식 준비 시간 초과");
            if let Some(status) = child.try_wait().unwrap() {
                panic!("자식이 먼저 끝남: {status}");
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let coordinator = ProjectLockCoordinator::open(&temp.0, KEY).unwrap();
        assert!(
            coordinator
                .leases()
                .unwrap()
                .get(LeaseId(sid(950)))
                .is_some(),
            "{mode}"
        );
        assert!(matches!(
            coordinator.try_acquire(lease(900, &[14])),
            Err(AcquireError::Conflict(Conflict::Subtree { holder, .. })) if holder == LeaseId(sid(950))
        ));
        std::fs::write(&release, b"").unwrap();
        let status = child.wait().unwrap();
        assert_eq!(
            status.code(),
            Some(if mode == "crash" { 3 } else { 0 }),
            "{mode}"
        );
        assert!(coordinator.leases().unwrap().is_empty(), "{mode}");
        let _held = coordinator.try_acquire(lease(900, &[14])).unwrap();
    }
}

/// [`other_process_lease_is_shared_and_freed_when_it_exits`]의 자식 프로세스. 환경 변수가 없으면 아무것도 하지
/// 않습니다.
#[test]
#[ignore = "자식 프로세스 전용"]
fn child_process_holds_lease() {
    let Some(dir) = std::env::var_os(CHILD_DIR_ENV).map(PathBuf::from) else {
        return;
    };
    let mode = std::env::var(CHILD_MODE_ENV).unwrap_or_default();
    let coordinator = ProjectLockCoordinator::open(&dir, KEY).unwrap();
    let held = coordinator.try_acquire(lease(950, &[13])).unwrap();
    std::fs::write(dir.join("ready"), b"").unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !dir.join("release").exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    if mode == "crash" {
        // 소멸자를 부르지 않고 끝냅니다(비정상 종료와 같이 파일이 남고 잠금만 OS가 풉니다).
        std::process::exit(3);
    }
    held.release().unwrap();
}
