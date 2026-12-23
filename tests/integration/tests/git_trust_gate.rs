//! 프로젝트 신뢰 gate(XIV.1.1) 종단 시나리오.
//!
//! 신뢰 상태의 원본은 project trust store(XVI.7.2)이고, capability matrix(XVI.7.1)의 `RunGit` 행이
//! git-porcelain gate 상태를 정합니다. 신뢰되지 않은 저장소에서는 snapshot provider·materializer·conflict
//! 열기·status·commit이 모두 **프로세스 생성 없이** 거부되고(저장소가 지정한 fsmonitor hook도 실행되지
//! 않음), 임시 디렉터리도 남지 않습니다. 문서는 Git 없이 열립니다. 신뢰를 부여하면 status가 동작하고, 철회하거나 다른
//! 폴더·다른 project id면 다시 막힙니다.

use std::path::Path;

use stellar_core_types::ids::StableId;
use stellar_git_porcelain::commit::{commit_with_message, CommitError};
use stellar_git_porcelain::conflict_snapshot::ConflictSnapshotError;
use stellar_git_porcelain::decode::GitPath;
use stellar_git_porcelain::object::{FileMode, ObjectId};
use stellar_git_porcelain::ops::GitOpError;
use stellar_git_porcelain::repo_status::read_repository_status;
use stellar_git_porcelain::snapshot::{
    materialize_snapshot, read_index_snapshot, read_tree_snapshot, BlobError, MaterializeError,
    SnapshotEntry, SnapshotError, SnapshotSource,
};
use stellar_git_porcelain::status::{read_status, StatusOptions};
use stellar_git_porcelain::trust::{GatedGitRunner, GatedRunError, GitTrust};
use stellar_ops::git::system_git_runner;
use stellar_project::capability::{
    check_capability, git_trust, CapabilityDenied, CapabilityLevel, ProjectCapability,
};
use stellar_project::conflict_open::{open_conflict_projects, ConflictOpenError};
use stellar_project::identity::ProjectIdentity;
use stellar_project::saved_project::read_working_tree_project;
use stellar_project::trust::TrustStatus;
use stellar_project::trust_store::FileTrustStore;

use crate::e2e_common::{project_id_of, ready_project, reopen, TempDir};

/// 실행되면 marker 파일을 만들고 실패하는 fsmonitor 명령을 저장소 설정에 넣습니다. 새 실행 파일을 만들면 macOS가 첫 실행
/// 때 서명을 검사해 느리므로 shell 명령으로 씁니다.
fn install_fsmonitor(work: &Path, marker: &Path) {
    let config = work.join(".git/config");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str(&format!(
        "\tfsmonitor = \"touch '{}'; false\"\n",
        marker.display()
    ));
    std::fs::write(config, text).unwrap();
}

/// 디렉터리 안 항목 수(정리 확인용).
fn entry_count(dir: &Path) -> usize {
    std::fs::read_dir(dir).unwrap().count()
}

/// untrusted gate가 모든 Git 경로를 프로세스 생성 없이 거부하는지 확인합니다.
fn assert_all_git_paths_refused(gate: &GatedGitRunner, work: &Path, scratch: &Path) {
    let refused = GitOpError::Gate(GatedRunError::ProjectNotTrusted);
    assert_eq!(
        read_tree_snapshot(gate, work, &SnapshotSource::Head).map(|_| ()),
        Err(SnapshotError::Op(refused.clone())),
        "HEAD"
    );
    assert_eq!(
        read_index_snapshot(gate, work).map(|_| ()),
        Err(refused.clone()),
        "Index"
    );
    assert_eq!(
        read_working_tree_project(gate, work).map(|_| ()),
        Err(refused.clone()),
        "WorkingTree"
    );
    assert_eq!(
        read_status(gate, work, StatusOptions::default()).map(|_| ()),
        Err(refused.clone()),
        "status"
    );
    assert_eq!(
        read_repository_status(gate, work).map(|_| ()),
        Err(refused.clone()),
        "repository status"
    );
    assert_eq!(
        open_conflict_projects(gate, work, scratch).map(|_| ()),
        Err(ConflictOpenError::Snapshot(ConflictSnapshotError::Op(
            refused.clone()
        ))),
        "conflict 열기"
    );
    assert_eq!(
        commit_with_message(gate, work, "untrusted commit"),
        Err(CommitError::Gate(GatedRunError::ProjectNotTrusted)),
        "commit"
    );
}

#[test]
fn untrusted_repository_blocks_git_until_trust_is_granted() {
    let dir = TempDir::new("trust-gate");
    let work = ready_project(&dir);
    let runner = system_git_runner().expect("시스템 Git이 필요합니다");

    // 저장소가 지정한 프로그램: status가 실행하면 marker를 만드는 fsmonitor hook.
    let marker = dir.path.join("PWNED_fsmonitor");
    install_fsmonitor(&work, &marker);

    // 1) 처음 여는 저장소는 신뢰되지 않음 → capability matrix → gate 비활성.
    let data = dir.path.join("user-data");
    let identity = ProjectIdentity::new(project_id_of(&work), &work).unwrap();
    let mut store = FileTrustStore::open(&data).unwrap();
    assert_eq!(store.status(&identity), TrustStatus::NotTrusted);
    assert!(
        !store.file_path().exists(),
        "열기만으로 신뢰 파일을 만들지 않음"
    );
    let trust = git_trust(store.status(&identity));
    assert_eq!(trust, GitTrust::NotTrusted);
    assert_eq!(
        check_capability(ProjectCapability::RunGit, TrustStatus::NotTrusted),
        Err(CapabilityDenied {
            capability: ProjectCapability::RunGit
        })
    );
    let mut gate = GatedGitRunner::new(runner.clone(), trust);

    // 2) 모든 Git 경로가 프로세스 생성 없이 거부되고 임시 디렉터리·hook 실행 흔적이 남지 않음.
    let snapshots = dir.path.join("snapshots");
    let conflicts = dir.path.join("conflicts");
    std::fs::create_dir(&snapshots).unwrap();
    std::fs::create_dir(&conflicts).unwrap();
    assert_all_git_paths_refused(&gate, &work, &conflicts);
    let entry = SnapshotEntry {
        path: GitPath::from_bytes(b"stellar.yaml"),
        mode: FileMode::from_octal_bytes(b"100644").unwrap(),
        oid: ObjectId::from_hex_bytes(&[b'a'; 40]).unwrap(),
    };
    assert_eq!(
        materialize_snapshot(&gate, &work, &[entry], &snapshots).map(|_| ()),
        Err(MaterializeError::Blob(BlobError::Op(GitOpError::Gate(
            GatedRunError::ProjectNotTrusted
        )))),
        "materialize"
    );
    assert_eq!(entry_count(&snapshots), 0, "실패한 materialize 정리");
    assert_eq!(entry_count(&conflicts), 0, "실패한 conflict session 정리");

    // 3) 문서 읽기는 제한 모드로 허용: 앱의 창 열기 경로가 Git 없이 문서를 엽니다.
    assert_eq!(
        check_capability(ProjectCapability::ReadDocument, TrustStatus::NotTrusted),
        Ok(CapabilityLevel::Restricted)
    );
    assert!(reopen(&work).document().is_some());
    assert_eq!(runner.spawn_count(), 0, "untrusted에서 프로세스 생성 0");
    assert!(!marker.exists(), "저장소 지정 fsmonitor가 실행됨");

    // 4) 신뢰 부여(영속) → 같은 gate가 Git을 실행합니다. 대조군: 이때는 저장소 지정 fsmonitor가 실제로 실행됩니다
    //    (2·3의 marker 부재가 gate 덕분임).
    store.grant(&identity).unwrap();
    let reopened = FileTrustStore::open(&data).unwrap();
    assert_eq!(reopened.status(&identity), TrustStatus::Trusted);
    gate.set_trust(git_trust(reopened.status(&identity)));
    assert!(gate.is_enabled());
    read_status(&gate, &work, StatusOptions::default()).unwrap();
    assert!(marker.exists(), "대조군 fsmonitor 미실행");
    std::fs::remove_file(&marker).unwrap();
    let spawned = runner.spawn_count();
    assert!(spawned > 0, "trusted는 Git 실행");

    // 5) 신뢰는 경로·project id 단위: 같은 프로젝트의 다른 폴더나 다른 project id는 신뢰되지 않음.
    let peer = dir.path.join("peer");
    std::fs::create_dir(&peer).unwrap();
    let peer = ProjectIdentity::new(identity.project_id(), &peer).unwrap();
    assert_eq!(reopened.status(&peer), TrustStatus::NotTrusted);
    let foreign = ProjectIdentity::new(StableId::new_v7(1_700_000_999_999, 1, 1), &work).unwrap();
    assert_eq!(reopened.status(&foreign), TrustStatus::NotTrusted);

    // 6) 신뢰 철회 → 다시 거부.
    store.revoke(&identity).unwrap();
    let revoked = FileTrustStore::open(&data).unwrap();
    assert_eq!(revoked.status(&identity), TrustStatus::NotTrusted);
    gate.set_trust(git_trust(revoked.status(&identity)));
    assert_all_git_paths_refused(&gate, &work, &conflicts);
    assert_eq!(runner.spawn_count(), spawned, "철회 뒤 프로세스 생성 0");
    assert!(!marker.exists());
    assert_eq!(entry_count(&conflicts), 0);
}
