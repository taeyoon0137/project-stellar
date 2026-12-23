//! 텍스트 원본 기본 열기·저장·외부 변경 시험(V.10.6·V.10.7, ADR-0088).
//!
//! 기존 chunk 프로젝트를 열면 원본으로 옮기고, 저장은 원본(journal)과 cache generation·stamp를 함께 맞추며, 원본·
//! cache 어느 쪽이 따로 움직여도 다음 읽기가 계획([`OpenPlan`])대로 맞춥니다.

use super::test_fixtures::*;
use super::*;
use std::path::Path;
use stellar_commands::document::test_support::semantic_snapshot::model_snapshot_json;
use stellar_ops::apply::{apply, ApplyMode, ApplyRequest, CommandInput};
use stellar_ops::lock::LockPolicy;
use stellar_ops::snapshot::open_snapshot;

fn locks_of(locks: &TempDir) -> LockDir {
    let dir = locks.path().to_path_buf();
    LockDir::new(move || Ok(dir.clone()))
}

fn open(project: &TempDir, locks: &TempDir, n: u64) -> ProjectWindowSession {
    ProjectWindowSession::load_with_lock_dir(identity(project.path()), window(n), locks_of(locks))
        .unwrap()
}

fn json(session: &ProjectWindowSession) -> String {
    model_snapshot_json(session.document().unwrap().model()).unwrap()
}

fn name_of(session: &ProjectWindowSession, node: u64) -> String {
    session
        .document()
        .unwrap()
        .model()
        .record(sid(node))
        .unwrap()
        .display_name
}

#[test]
fn opening_recovers_an_interrupted_source_save_before_reading_the_source() {
    let project = saved_project("source-recover");
    let locks = TempDir::new("source-recover-locks");
    let a = open(&project, &locks, 1);
    let expected = json(&a);
    drop(a);
    // 저장 journal 거래가 대상 하나를 바꾼 뒤 commit marker 전에 멈춘 상태를 만듭니다(ADR-0078 복구 대상).
    let target = "design/document.stellar.yaml";
    let path = project.path().join(target);
    let old = std::fs::read(&path).unwrap();
    let new = b"half written: [".to_vec();
    let tx = project.path().join(".stellar/journal/tx-0abc");
    std::fs::create_dir_all(tx.join("orig")).unwrap();
    std::fs::create_dir_all(tx.join("new")).unwrap();
    std::fs::write(tx.join("orig/0"), &old).unwrap();
    std::fs::write(tx.join("new/0"), &new).unwrap();
    std::fs::write(
        tx.join("manifest"),
        format!(
            "stellar-journal 1\ntx 0abc\nwrite {} {} {} {} {target}\n",
            ContentHash::compute(&old),
            old.len(),
            ContentHash::compute(&new),
            new.len()
        ),
    )
    .unwrap();
    std::fs::write(&path, &new).unwrap();
    // 열기는 원본을 읽기 전에 거래를 앞 세대로 되돌립니다. 반쯤 쓴 원본을 읽지 않습니다.
    let b = open(&project, &locks, 2);
    assert_eq!(std::fs::read(&path).unwrap(), old);
    assert!(!tx.exists(), "복구한 거래는 남지 않음");
    assert_eq!(b.open_plan(), OpenPlan::Cache);
    assert_eq!(json(&b), expected);
}

/// A shared component changed outside does not take effect in the middle of a drag.
#[test]
fn an_outside_component_change_waits_for_the_end_of_an_edit() {
    use stellar_project::document_io::component_source::{create, ComponentSource};
    let project = saved_project("source-component-in-drag");
    let locks = TempDir::new("source-component-in-drag-locks");
    let mut a = open(&project, &locks, 1);
    a.history.begin_scrub(1).unwrap();
    let source = ComponentSource::new(sid(70), "Card".into(), sid(71)).unwrap();
    create(&project.path().join("design/components"), &source).unwrap();
    let before = a.source.base().unwrap().digest();
    let command = CommandId::from_bytes([9; 16]);
    assert!(matches!(a.sync_external(command), ExternalSync::Deferred));
    assert_eq!(a.source.base().unwrap().digest(), before);
    let document = a.document.as_mut().unwrap();
    a.history.cancel_preview(&mut document.state).unwrap();
    assert!(matches!(
        a.sync_external(command),
        ExternalSync::Applied { .. }
    ));
    assert_ne!(a.source.base().unwrap().digest(), before);
}

/// `git init`과 같은 빈 저장소를 파일로 만듭니다(프로세스 없이).
fn init_repository(root: &Path) {
    let git = root.join(".git");
    std::fs::create_dir_all(git.join("objects")).unwrap();
    std::fs::create_dir_all(git.join("refs/heads")).unwrap();
    std::fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(
        git.join("config"),
        "[core]\n\trepositoryformatversion = 0\n\tbare = false\n",
    )
    .unwrap();
}

fn git(repo: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(args)
        .current_dir(repo)
        .output()
        .expect("시스템 Git이 필요합니다");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// `.git`을 뺀 프로젝트 파일 전체(경로 → bytes).
fn tree(root: &Path) -> BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if !path.ends_with(".git") {
                    dirs.push(path);
                }
            } else {
                out.insert(path.clone(), std::fs::read(&path).unwrap());
            }
        }
    }
    out
}

#[test]
fn cli_dry_run_then_window_save_and_reopen_show_one_view_file_in_git_diff() {
    // V.10.6 검증 열: CLI dry-run → 저장 → 재열기 → Git diff.
    let project = saved_project("source-git-diff");
    let locks = TempDir::new("source-git-diff-locks");
    drop(open(&project, &locks, 1));
    init_repository(project.path());
    git(project.path(), &["add", "."]);

    let before = tree(project.path());
    let snapshot = open_snapshot(project.path()).unwrap();
    let request = ApplyRequest {
        base_revision: snapshot.revision(),
        document: sid(1),
        commands: vec![CommandInput::Rename {
            node: sid(11),
            name: "dry".into(),
        }],
    };
    apply(
        project.path(),
        &request,
        ApplyMode::DryRun,
        &LockPolicy::Required {
            dir: locks.path().to_path_buf(),
        },
    )
    .unwrap();
    assert!(tree(project.path()) == before, "dry-run은 쓰지 않음");

    let mut a = open(&project, &locks, 2);
    assert_eq!(a.open_plan(), OpenPlan::Cache);
    a.apply(&rename(a.document().unwrap(), 30, 11, "Git에 보일 이름"), 0)
        .unwrap();
    assert_eq!(a.save_now().unwrap().source_files, 1);
    let reopened = open(&project, &locks, 3);
    assert_eq!(reopened.open_plan(), OpenPlan::Cache);
    assert_eq!(name_of(&reopened, 11), "Git에 보일 이름");

    // index가 기준입니다. 작업 트리에서 바뀐 파일은 둘째 글자가 `M`, 추적하지 않는 파일은 `??`입니다.
    let status = git(
        project.path(),
        &["status", "--porcelain", "--untracked-files=all"],
    );
    let changed: Vec<&str> = status.lines().filter(|l| !l.starts_with("A  ")).collect();
    assert_eq!(changed.len(), 1, "View 파일 하나만 바뀜: {status}");
    let source = changed[0].strip_prefix("AM ").expect("작업 트리 변경");
    assert!(
        source.starts_with("design/pages/") && source.ends_with(".stellar.yaml"),
        "{status}"
    );
    let text = std::fs::read_to_string(project.path().join(source)).unwrap();
    assert!(text.contains("Git에 보일 이름"), "{text}");
    assert!(
        !status.contains(".stellar/"),
        "stamp·journal은 Git 밖: {status}"
    );
}
