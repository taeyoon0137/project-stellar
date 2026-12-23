//! lock 기록과 cache 손상 판정 종단 시험 (XV.4.2, XV.4.4, ADR-0119).
//!
//! 제품 resolver·materialize로 만든 lock을 제품 lock parser(`read_lock`)로 확인하고, cache entry bytes를 변조한 뒤 제품
//! 무결성 검사(`verify_lock_against_cache`)와 제품 열기(`open_project_libraries`)가 손상으로 판정하며 같은 library의 다른
//! commit을 고르지 않는지 봅니다.

use std::collections::BTreeMap;

use stellar_dependencies::cache_entry::recompute_entry_hash;
use stellar_dependencies::library_load::UnavailableReason;
use stellar_dependencies::library_snapshot::SnapshotLimits;
use stellar_dependencies::lock_integrity::{verify_lock_against_cache, LockIntegrityError};
use stellar_document::component::definition::ComponentLibrary;
use stellar_ops::library::LibraryCache;
use stellar_project::library_git::StorageSha256;
use stellar_project::library_open::{open_project_libraries, read_lock};

use crate::e2e_common::TempDir;
use crate::library_common::*;

#[test]
fn lock_records_entry_hash_and_tampered_cache_is_corruption_without_other_commit() {
    let dir = TempDir::new("library-lock-integrity");
    let project = dir.path.join("app-project");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(
        project.join("stellar.yaml"),
        manifest_text(
            4,
            library_id(99),
            "사용 프로젝트",
            &[("c", library_id(13), "v1")],
        ),
    )
    .unwrap();
    let mut cache = LibraryCache::create_in_app_data(&dir.path.join("app-data")).unwrap();
    let mut libraries = Libraries::default();
    let v1 = libraries.release(
        "c",
        library_id(13),
        "v1",
        component(sid(2, 1), sid(2, 2), "Card"),
    );
    let v2 = libraries.release("c", library_id(13), "v2", ComponentLibrary::new());
    let (hash, v1_dir) = libraries.materialize(&mut cache, "c", &v1);
    let lock = libraries.lock(&project, &BTreeMap::from([(v1.clone(), hash)]));

    // XV.4.2: lock entry는 exact commit과 cache entry bytes의 content hash를 기록합니다.
    assert_eq!(read_lock(&project).unwrap().expect("lock 파일"), lock);
    let [entry] = lock.entries() else {
        panic!("entry 하나: {:?}", lock.entries());
    };
    assert_eq!(entry.key(), v1);
    let recomputed = recompute_entry_hash(&v1_dir, &StorageSha256).unwrap().0;
    assert_eq!(entry.content_hash, recomputed);

    // v2도 cache에 둡니다(같은 library의 다른 commit). 변조된 v1 대신 고르면 안 됩니다.
    let (_, v2_dir) = libraries.materialize(&mut cache, "c", &v2);
    assert_ne!(v1_dir, v2_dir);
    let limits = SnapshotLimits::default();
    let opened = open_project_libraries(&project, cache.store(), &limits, 5);
    assert!(opened.is_complete(), "정상 cache는 모두 엽니다");
    assert!(opened.loaded().unwrap().instance().snapshot(&v1).is_some());

    // XV.4.4: v1 entry 파일을 변조합니다(읽기 전용 파일이라 새 파일로 바꿉니다).
    let victim = v1_dir.join("design/document.stellar.yaml");
    let mut bytes = std::fs::read(&victim).unwrap();
    bytes.extend_from_slice(b"# tampered\n");
    std::fs::remove_file(&victim).unwrap();
    std::fs::write(&victim, bytes).unwrap();

    let integrity = verify_lock_against_cache(&lock, cache.store_mut());
    assert!(
        matches!(integrity, Err(LockIntegrityError::Corrupted { ref node, .. }) if *node == v1),
        "{integrity:?}"
    );
    let opened = open_project_libraries(&project, cache.store(), &limits, 7);
    let loaded = opened.loaded().expect("lock은 정상");
    let reasons: Vec<_> = loaded
        .unavailable()
        .map(|d| (d.node.clone(), d.reason.clone()))
        .collect();
    assert_eq!(
        reasons,
        [(v1.clone(), UnavailableReason::ContentHashMismatch)]
    );
    // 변조된 v1도, 다른 commit(v2)도 쓰지 않습니다.
    assert!(loaded.instance().snapshot(&v1).is_none());
    assert!(loaded.instance().snapshot(&v2).is_none());
}
