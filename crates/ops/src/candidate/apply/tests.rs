use super::*;

use super::super::file_merge::tests::{card, resized};
use super::super::session::tests::MemoryGit;
use crate::test_support::TempDir;
use stellar_semantic_merge::candidate::Resolution;

/// 컴포넌트 폭 conflict와 텍스트 원본(서로 다른 node 이름 변경) 단위가 함께 있는 작업 트리. chunk cache는 Git 밖이라
/// (ADR-0122) 텍스트 원본 파일만 conflict입니다. 돌려주는 값은 Git 대역과 프로젝트 root입니다.
fn two_unit_session(dir: &TempDir) -> (MemoryGit, PathBuf) {
    use crate::test_support::{large_document, scaffold_project};
    use stellar_document::model::DocumentModel;
    use stellar_project::document_io::source_v4::project::{encode, TextProject};
    // root 아래 node 둘 가운데 ours는 하나, theirs는 다른 하나의 이름을 바꿉니다.
    let records = large_document(3).to_records().unwrap();
    let root_frame = records.definition.pages[0].views[0].root_frame;
    let source = |rename: Option<(usize, &str)>| {
        let mut records = records.clone();
        if let Some((index, name)) = rename {
            let mut kids = records.nodes.iter_mut().filter(|n| n.id != root_frame);
            kids.nth(index).unwrap().display_name = name.into();
        }
        let project = TextProject {
            document: DocumentModel::from_records(records).unwrap().0,
            components: Default::default(),
            token_sets: Vec::new(),
            images: Default::default(),
        };
        encode(&project).unwrap().files
    };
    let [base, ours, theirs] = [None, Some((0, "ours")), Some((1, "theirs"))].map(source);
    // 작업 트리는 ours 원본(병합 중 Git이 놓는 ours 쪽)입니다. cache는 없습니다(Git checkout처럼).
    let root = dir.path.join("project");
    scaffold_project(&root);
    let git = MemoryGit::default();
    let (component, path) = card(&root);
    assert!(component.starts_with("design/components"));
    let sides = [
        std::fs::read(&path).unwrap(),
        resized(&path, 144.0, 60.0),
        resized(&path, 128.0, 60.0),
    ];
    std::fs::write(&path, &sides[1]).unwrap();
    git.conflict(
        component.to_str().unwrap(),
        [&sides[0], &sides[1], &sides[2]],
    );
    let mut conflicted = 0;
    for (relative, text) in &ours {
        let relative_path = format!("design/{relative}");
        let path = root.join(&relative_path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        let (base, theirs) = (&base[relative], &theirs[relative]);
        if base != text || theirs != text {
            git.conflict(
                &relative_path,
                [base.as_bytes(), text.as_bytes(), theirs.as_bytes()],
            );
            conflicted += 1;
        }
    }
    assert!(conflicted > 0, "두 이름 변경이 텍스트 원본 conflict여야 함");
    (git, root)
}

/// 이름 변경 두 개가 모두 반영됐는지(원본에서 읽음).
fn merged_names(root: &Path) -> Vec<String> {
    let snapshot = crate::snapshot::open_snapshot(root).unwrap();
    let id = snapshot.documents()[0].id;
    let mut names: Vec<String> = snapshot
        .document_records(id)
        .unwrap()
        .nodes
        .into_iter()
        .map(|n| n.display_name)
        .filter(|n| n == "ours" || n == "theirs")
        .collect();
    names.sort();
    names
}

/// journal 작업 디렉터리(`.stellar/journal/`)를 뺀 작업 트리 digest.
fn tree(root: &Path) -> std::collections::BTreeMap<String, String> {
    let mut digest = crate::test_support::file_digest(root);
    digest.retain(|path, _| !path.starts_with(".stellar/journal"));
    digest
}

/// `dir`을 읽기 전용으로 바꾸고, 실제로 쓰기가 막히는지(root 권한이 아닌지) 돌려줍니다.
#[cfg(unix)]
fn make_read_only(dir: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let probe = dir.join(".probe");
    let blocked = std::fs::write(&probe, b"x").is_err();
    let _ = std::fs::remove_file(&probe);
    blocked
}

#[cfg(unix)]
fn make_writable(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
#[test]
fn journal_fault_rolls_back_every_target_and_retry_succeeds() {
    let dir = TempDir::new("apply-journal-fault");
    let (git, root) = two_unit_session(&dir);
    let mut session = ConflictSession::open(&git, &root).unwrap();
    session.resolve(0, Resolution::ChooseTheirs).unwrap();
    let before = tree(&root);
    let entries = git.entries.borrow().clone();
    // 텍스트 원본 반영 단계에서 실패합니다(컴포넌트 원본은 경로 순서로 이미 반영된 뒤).
    let text_path = entries
        .iter()
        .map(|e| e.path.clone())
        .find(|p| !p.starts_with("design/components"))
        .unwrap();
    let generations = root.join(text_path.parent().unwrap());
    let blocked = make_read_only(&generations);
    if !blocked {
        make_writable(&generations);
    }
    assert!(
        blocked,
        "권한으로 쓰기를 막을 수 없는 환경(root)에서는 확인할 수 없음"
    );
    let outcome = apply_session(&git, &session);
    make_writable(&generations);
    match outcome {
        Err(error @ ApplyError::Write { .. }) => {
            let ApplyError::Write { unrestored, .. } = &error else {
                unreachable!()
            };
            assert!(unrestored.is_empty(), "{error}");
            assert!(error.guidance().contains("unresolved"));
        }
        other => panic!("journal 쓰기 실패 기대: {other:?}"),
    }
    // journal이 모든 대상을 앞 세대로 되돌렸고 add는 부르지 않았습니다.
    assert_eq!(tree(&root), before);
    assert_eq!(*git.entries.borrow(), entries);
    assert!(!git.calls.borrow().iter().any(|c| c.starts_with("add")));
    // 원인을 없애고 다시 적용하면 두 단위를 모두 씁니다.
    let report = apply_session(&git, &session).unwrap();
    assert!(git.entries.borrow().is_empty(), "{:?}", report.added);
    assert_eq!(merged_names(&root), ["ours", "theirs"]);
}
