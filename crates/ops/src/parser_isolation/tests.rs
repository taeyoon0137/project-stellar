//! 정책 결정과 글꼴 검사 시험 (ADR-0160).

use super::*;
use crate::test_support::{project_id, scaffold_project, TempDir};

/// `auto`는 신뢰 저장소가 신뢰한 프로젝트만 in-process이고, 저장소·identity를 확인하지 못하면 worker입니다. 다른
/// 설정은 신뢰 저장소를 읽지 않습니다.
#[test]
fn auto_policy_follows_the_trust_store_and_fails_closed() {
    let project = TempDir::new("isolation-trust-project");
    scaffold_project(&project.path);
    let data = TempDir::new("isolation-trust-data");
    let identity = ProjectIdentity::new(project_id(), &project.path).unwrap();
    let trusted = || project_trusted(&project.path, project_id(), Some(data.path.clone()));

    assert!(!trusted(), "등록 전에는 신뢰하지 않음");
    FileTrustStore::open(&data.path)
        .unwrap()
        .grant(&identity)
        .unwrap();
    assert!(trusted());
    // 다른 프로젝트 id·없는 경로·없는 저장소는 신뢰하지 않음입니다.
    let other = crate::export_png::fixture::id(77);
    assert!(!project_trusted(
        &project.path,
        other,
        Some(data.path.clone())
    ));
    assert!(!project_trusted(
        &project.path.join("missing"),
        project_id(),
        Some(data.path.clone())
    ));
    assert!(!project_trusted(&project.path, project_id(), None));

    let worker = || WorkerProcess::new("/opt/worker");
    assert_eq!(
        resolve(IsolationSetting::Auto, trusted, worker),
        ParserIsolation::InProcess
    );
    assert_eq!(
        resolve(IsolationSetting::Auto, || false, worker),
        ParserIsolation::Worker(worker())
    );
    let asked = std::cell::Cell::new(false);
    for (setting, expected) in [
        (IsolationSetting::Worker, ParserIsolation::Worker(worker())),
        (IsolationSetting::InProcess, ParserIsolation::InProcess),
    ] {
        let policy = resolve(
            setting,
            || {
                asked.set(true);
                true
            },
            worker,
        );
        assert_eq!(policy, expected);
    }
    assert!(!asked.get(), "auto가 아니면 신뢰 저장소를 읽지 않습니다");
}
