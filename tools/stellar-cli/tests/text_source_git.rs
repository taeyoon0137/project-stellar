//! 텍스트 원본(Git 원본)을 CLI 편집·merge driver·conflict 세션이 함께 쓰는 시나리오(ADR-0113).
//!
//! `stellar apply`는 원본과 로컬 cache를 함께 쓰고, 원본만 바뀐 상태(Git pull)는 `stellar query`가 원본에서 읽습니다. 두
//! branch가 같은 View 파일의 이웃한 줄을 바꾸면 Git 텍스트 merge는 충돌하지만 driver는 의미 단위로 병합합니다. 실제
//! 충돌은 `merge-driver resolve --apply`가 고른 쪽으로 다시 써서 unmerged가 0이 됩니다.
use std::{
    fs,
    path::{Path, PathBuf},
};

use stellar_cli::json::JsonValue;
use stellar_ops::candidate::install::attributes_lines;
use stellar_ops::test_support::{
    edited_first_leaf, file_digest, large_document, replaced_first_leaf, scaffold_project,
    FixtureDocument, TempDir,
};

use crate::support::{envelope, node, revision_token, save_text_document, string, Repo};

/// 첫 잎 node(`edited_first_leaf`가 고치는 node)의 id.
fn first_leaf() -> String {
    let mut leaf = None;
    edited_first_leaf(&large_document(4), |node| leaf = Some(node.id));
    leaf.unwrap().to_string()
}

fn document() -> String {
    large_document(4).document_id().to_string()
}

fn view_file(root: &Path) -> PathBuf {
    let mut views = file_digest(&root.join("design/pages")).into_keys();
    let view = views.next().unwrap();
    assert_eq!(views.next(), None, "View 파일 하나");
    root.join("design/pages").join(view)
}

/// base(`large_document(4)`)에서 갈라진 두 branch를 driver가 등록된 저장소에 두고, `ours`에서 `theirs`를 병합합니다.
/// 결과는 저장소와 `git merge`의 (종료 코드, stdout)입니다.
fn merged(label: &str, ours: &FixtureDocument, theirs: &FixtureDocument) -> (Repo, i32, String) {
    // `merge-driver install`이 쓰는 것과 같은 driver 명령과 `.gitattributes` 줄입니다.
    let driver = format!(
        "[merge \"stellar\"]\n\tdriver = \"'{}' merge-driver %O %A %B %P\"\n",
        env!("CARGO_BIN_EXE_stellar")
    );
    let repo = Repo::new(label, &driver);
    fs::write(
        repo.root.join(".gitattributes"),
        attributes_lines().join("\n") + "\n",
    )
    .unwrap();
    let side = |model: &FixtureDocument| {
        save_text_document(&repo.root, model);
        repo.files()
    };
    let (base, theirs, ours) = (side(&large_document(4)), side(theirs), side(ours));
    repo.commit(
        &[("main", &base), ("theirs", &theirs), ("ours", &ours)],
        "ours",
    );
    let merge = repo.git_output(&["merge", "--no-edit", "theirs"]);
    let stdout = String::from_utf8(merge.stdout).unwrap();
    (repo, merge.status.code().unwrap(), stdout)
}

/// Git이 conflict로 남긴 경로(`git merge` 출력).
fn conflicts(stdout: &str) -> Vec<&str> {
    stdout
        .lines()
        .filter(|line| line.starts_with("CONFLICT "))
        .collect()
}

#[test]
fn cli_edits_write_the_text_source_and_a_pulled_source_is_read_from_text() {
    let dir = TempDir::new("text-cli");
    let root = dir.path.join("project");
    scaffold_project(&root);
    save_text_document(&root, &large_document(4));
    let (kid, view) = (first_leaf(), view_file(&root));
    let base = revision_token(&root);
    let transaction = dir.path.join("rename.json");
    fs::write(
        &transaction,
        format!(
            r#"{{"format":"stellar-apply","format_version":1,"base_revision":"{base}","document":"{}","commands":[{{"kind":"rename","node":"{kid}","name":"from-cli"}}]}}"#,
            document()
        ),
    )
    .unwrap();
    let apply = [
        "apply",
        root.to_str().unwrap(),
        transaction.to_str().unwrap(),
    ];
    // dry-run은 semantic diff만 내고 원본·cache를 쓰지 않습니다.
    let (files, text) = (file_digest(&root), fs::read_to_string(&view).unwrap());
    let dry = envelope(&[&apply[..], &["--dry-run"]].concat(), 0);
    assert_eq!(string(dry.get("result").unwrap(), "mode"), "dry-run");
    assert_eq!(file_digest(&root), files);

    envelope(&apply, 0);
    assert_eq!(string(&node(&root, &document(), &kid), "name"), "from-cli");
    // commit할 원본에서 바뀐 것은 View 파일의 이름 줄 하나입니다.
    let written = fs::read_to_string(&view).unwrap();
    let changed: Vec<_> = text
        .lines()
        .zip(written.lines())
        .filter(|(before, after)| before != after)
        .collect();
    assert_eq!(text.lines().count(), written.lines().count(), "{written}");
    assert_eq!(changed.len(), 1, "{changed:?}");
    assert!(
        changed[0].1.contains("display_name: from-cli"),
        "{changed:?}"
    );
    let changed_files: Vec<_> = file_digest(&root)
        .into_iter()
        .filter(|(path, digest)| path.starts_with("design/") && files.get(path) != Some(digest))
        .map(|(path, _)| root.join(path))
        .collect();
    assert_eq!(changed_files, std::slice::from_ref(&view));

    // Git pull처럼 원본만 바뀌면 조회는 원본을 읽고 revision이 바뀝니다.
    let before = revision_token(&root);
    fs::write(&view, written.replace("from-cli", "pulled")).unwrap();
    assert_eq!(string(&node(&root, &document(), &kid), "name"), "pulled");
    assert_ne!(revision_token(&root), before);
}

#[test]
fn adjacent_line_edits_in_one_view_file_merge_through_the_driver_and_resolve_clears_the_cache_conflict(
) {
    // 이웃한 두 줄(locked·display_name)이라 driver 없는 Git 텍스트 merge는 충돌로 남깁니다.
    let base = large_document(4);
    let (repo, code, stdout) = merged(
        "text-driver",
        &edited_first_leaf(&base, |node| node.display_name = "renamed".into()),
        &edited_first_leaf(&base, |node| node.locked = true),
    );
    assert_eq!(code, 0, "{stdout}");
    // 병합 뒤 로컬 cache는 원본과 짝이 아니고, 열기는 원본에서 읽습니다.
    let node = node(&repo.root, &document(), &first_leaf());
    assert_eq!(string(&node, "name"), "renamed");
    assert_eq!(node.get("locked"), Some(&JsonValue::Bool(true)));
    // 남은 conflict도, Git에 보이는 cache 파일도 없습니다(ADR-0122).
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}

#[test]
fn a_real_text_source_conflict_is_listed_and_resolved_to_theirs() {
    let base = large_document(4);
    // 이름은 충돌하고, 같은 node의 다른 속성은 각자 한 쪽만 바꿉니다.
    let (repo, code, stdout) = merged(
        "text-conflict",
        &edited_first_leaf(&base, |node| {
            node.display_name = "ours-name".into();
            node.locked = true;
        }),
        &edited_first_leaf(&base, |node| {
            node.display_name = "theirs-name".into();
            node.visible = false;
        }),
    );
    assert_eq!(code, 1, "{stdout}");
    let conflicts = conflicts(&stdout);
    assert!(
        conflicts.len() == 1 && conflicts[0].contains(" design/pages/"),
        "{stdout}"
    );

    repo.stellar(
        &[
            "merge-driver",
            "resolve",
            ".",
            "--resolve",
            "0=theirs",
            "--apply",
        ],
        0,
    );
    // 해결한 결과는 stage됐고 merge를 끝내는 commit은 사용자에게 남깁니다.
    let status = repo.git(&["status", "--porcelain=v2"]);
    assert!(!status.is_empty());
    assert!(
        status.lines().all(|line| line.starts_with("1 M. ")),
        "{status}"
    );
    assert!(repo.root.join(".git/MERGE_HEAD").is_file());
    let node = node(&repo.root, &document(), &first_leaf());
    assert_eq!(string(&node, "name"), "theirs-name");
    assert_eq!(node.get("locked"), Some(&JsonValue::Bool(true)));
    assert_eq!(node.get("visible"), Some(&JsonValue::Bool(false)));
}

/// 한 branch가 잎 node를 지우고 새 node를 더했고 다른 branch가 지운 node를 숨기면, driver 없는 Git(histogram)은 충돌로
/// 남깁니다. driver도 그 변경을 이웃 node에 붙여 깨끗이 합치지 않고 conflict로 남겨야 합니다(ADR-0153 개정 1). 옛 줄 병합
/// (Myers)은 같은 줄이 반복되는 node 항목을 한 칸씩 당겨 맞춰, 숨김이 이웃 node로 옮겨진 결과를 받았습니다.
#[test]
fn a_change_to_a_node_deleted_on_the_other_branch_stays_a_conflict_with_the_driver() {
    let model = large_document(6);
    let (repo, code, stdout) = merged(
        "text-driver-delete-modify",
        &edited_first_leaf(&model, |node| node.visible = false),
        &replaced_first_leaf(&model),
    );
    assert_eq!(code, 1, "{stdout}");
    assert_eq!(conflicts(&stdout).len(), 1, "{stdout}");
    let listed = repo.stellar(&["merge-driver", "resolve", "."], 0);
    let units = listed.get("result").unwrap().get("units").unwrap();
    let [unit] = units.as_array().unwrap() else {
        panic!("단위 하나: {listed:?}");
    };
    assert_eq!(string(unit, "kind"), "text-source");
    assert_eq!(unit.get("conflicts").unwrap().as_array().unwrap().len(), 1);
    assert_eq!(unit.get("writable"), Some(&JsonValue::Bool(false)));
}
