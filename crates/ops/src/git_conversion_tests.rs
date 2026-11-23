//! 옛 배치 변환 표시와 semantic Git stage·unstage 시험(실제 Git, ADR-0131 결정 4, ADR-0145 결정 5).

use stellar_git_porcelain::fixture::GitFixture;

use super::*;
use crate::test_support::{save_documents, scaffold_project, text_document};

fn tracked(fx: &GitFixture) -> Vec<String> {
    let out = fx.git(["ls-files"]).unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::to_owned)
        .collect()
}

/// 원본 없는 옛 chunk 프로젝트를 commit하고 열기 관찰로 텍스트 원본으로 바꿉니다(변환 표시가 남음).
fn converted_legacy(tag: &str) -> GitFixture {
    let fx = GitFixture::with_system_git(tag)
        .unwrap()
        .expect("system Git required");
    let root = fx.work();
    scaffold_project(root);
    save_documents(root, &[&text_document()]);
    let cache = stellar_project::cache::cache_dir(root);
    std::fs::create_dir_all(root.join("design")).unwrap();
    for name in ["current", "generations", "objects"] {
        std::fs::rename(cache.join(name), root.join("design").join(name)).unwrap();
    }
    std::fs::remove_dir_all(root.join(".stellar")).unwrap();
    fx.commit_all("legacy").unwrap();
    stellar_project::document_io::session::observe(root).unwrap();
    assert!(
        stellar_project::cache::converted_marker(root).is_some(),
        "변환 표시"
    );
    fx
}

/// unstage는 변환 표시를 보고도 바꾼 원본을 `git add`하지 않고 옛 배치도 index에서 빼지 않습니다. 변경 ID unstage는
/// 이유를 알리고 거부합니다. 다음 stage가 원본을 넣고 옛 배치를 빼는 전환을 합니다.
#[test]
fn unstage_leaves_the_conversion_to_the_next_stage() {
    let fx = converted_legacy("ops-unstage-converted");
    let root = fx.work();
    let session = GitSession::open(fx.gated(), root).unwrap();
    let before = tracked(&fx);
    assert!(before.iter().any(|p| p == "design/current"), "{before:?}");

    let change = GitItem::Change(ChangeId::add(StableId::new_v7(1, 0, 1)));
    assert!(matches!(
        session.unstage(vec![change], Vec::new()),
        Err(GitError::ConvertedSourceNotStaged)
    ));
    // 원본 단위 unstage(옛 배치 generation 묶음)도 index를 원본으로 바꾸지 않습니다. 옛 배치 HEAD는 후보 tree를 열 때
    // 옛 배치 경로가 cache 위치로 옮겨져(`prepare_snapshot`) 후보를 만들 수 없으므로 이 unstage는 실패하고 index는
    // 그대로입니다(fail closed, 기존 한계).
    let unstaged = session.unstage(vec![GitItem::Unit(SourceUnit::Generation)], Vec::new());
    assert!(
        matches!(unstaged, Err(GitError::Prepare(_) | GitError::Apply(_))),
        "옛 배치 generation 묶음 unstage: {unstaged:?}"
    );
    assert_eq!(
        tracked(&fx),
        before,
        "unstage가 index에 원본을 넣거나 옛 배치를 뺌"
    );
    assert!(
        stellar_project::cache::converted_marker(root).is_some(),
        "변환 표시가 남음"
    );
    assert!(
        root.join("design/current").is_file(),
        "옛 배치는 작업 트리에 남음"
    );

    // stage는 전환합니다: 원본이 index에 들어가고 옛 배치가 빠집니다.
    let staged = session.stage(vec![GitItem::Unit(SourceUnit::Generation)], Vec::new());
    assert!(staged.is_ok(), "stage 전환: {staged:?}");
    let after = tracked(&fx);
    assert!(
        after.iter().any(|p| p == "design/document.stellar.yaml"),
        "{after:?}"
    );
    assert!(
        after
            .iter()
            .all(|p| !stellar_project::cache::is_legacy_cache_path(p.as_bytes())),
        "{after:?}"
    );
    assert!(stellar_project::cache::converted_marker(root).is_none());
}
