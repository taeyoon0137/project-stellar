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
use stellar_project::document_io::session::{read_source, read_stamp};
use stellar_project::external_change::source::TextSourceSession;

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

fn command(n: u64) -> CommandId {
    CommandId::from_stable_id(StableId::new_v7(80_000 + n, 0x0f0f, n))
}

/// 원본 파일 digest.
fn source_digest(root: &Path) -> ContentHash {
    read_source(root).unwrap().unwrap().base.digest()
}

/// 원본과 cache가 stamp 짝인지.
fn stamped(root: &Path) -> bool {
    let current = stellar_storage::generation::current::read_current_pointer(root).unwrap();
    read_stamp(root)
        == Some(Stamp {
            source: source_digest(root),
            manifest: current,
        })
}

/// 원본만 바꾸는 외부 writer(Git pull·편집기·엔진 session): 텍스트 원본 session으로 이름을 바꿔 저장합니다.
fn text_rename(project: &TempDir, node: u64, name: &str) {
    let mut text = TextSourceSession::open(project.path(), window(77)).unwrap();
    let tx = rename(text.document(), 900 + node, node, name);
    text.apply(&tx).unwrap();
    text.save().unwrap();
}

#[test]
fn opening_a_chunk_project_migrates_it_to_the_text_source_once() {
    let project = saved_project("source-migrate");
    let locks = TempDir::new("source-migrate-locks");
    assert!(
        read_source(project.path()).unwrap().is_none(),
        "처음에는 원본 없음"
    );
    let a = open(&project, &locks, 1);
    assert_eq!(a.open_plan(), OpenPlan::Migrate);
    assert_eq!(a.chunk_only_reason(), None);
    assert_eq!(a.generation_number(), 1, "옮기기는 cache를 새로 쓰지 않음");
    let files = read_source(project.path()).unwrap().unwrap();
    assert!(files.files.contains_key("document.stellar.yaml"));
    assert_eq!(a.source_base(), Some(&files.base));
    assert!(stamped(project.path()));
    assert_eq!(
        read_stamp(project.path()).map(|_| ()),
        Some(()),
        "stamp는 .stellar/cache에 있음"
    );
    assert_eq!(
        std::fs::read(project.path().join(".stellar/cache/.gitignore")).unwrap(),
        b"*\n"
    );

    // 다시 열면 원본과 cache가 짝이라 cache에서 엽니다(빠른 열기). 의미는 같습니다.
    let b = open(&project, &locks, 2);
    assert_eq!(b.open_plan(), OpenPlan::Cache);
    assert_eq!(json(&a), json(&b));
    // 원본만으로 읽은 의미도 같습니다.
    let text = TextSourceSession::open(project.path(), window(3)).unwrap();
    assert_eq!(
        model_snapshot_json(text.document().model()).unwrap(),
        json(&a)
    );
}

#[test]
fn save_writes_the_changed_source_file_then_the_cache_and_the_stamp() {
    let project = saved_project("source-save");
    let locks = TempDir::new("source-save-locks");
    let mut a = open(&project, &locks, 1);
    let before = read_source(project.path()).unwrap().unwrap();
    a.apply(&rename(a.document().unwrap(), 10, 11, "원본 저장"), 0)
        .unwrap();
    let outcome = a.save_now().unwrap();
    assert!(outcome.written);
    assert_eq!(outcome.source_files, 1, "바뀐 View 파일 하나만");
    assert!(!outcome.cache_stale);
    assert_eq!(a.generation_number(), 2);
    let after = read_source(project.path()).unwrap().unwrap();
    assert_eq!(before.base.changed_paths(&after.base).len(), 1);
    assert!(stamped(project.path()));
    assert!(!a.has_unsaved_changes());
    assert!(
        a.stale_state().unwrap().is_none(),
        "자기 저장은 stale이 아님"
    );

    let b = open(&project, &locks, 2);
    assert_eq!(b.open_plan(), OpenPlan::Cache);
    assert_eq!(name_of(&b, 11), "원본 저장");
    // 바뀐 것이 없으면 아무것도 쓰지 않습니다.
    let mut b = b;
    assert!(!b.save_now().unwrap().wrote_anything());
}

#[test]
fn a_source_edit_while_closed_reopens_from_the_text_and_rebuilds_the_cache() {
    let project = saved_project("source-from-text");
    let locks = TempDir::new("source-from-text-locks");
    drop(open(&project, &locks, 1));
    text_rename(&project, 11, "Git pull");
    assert!(!stamped(project.path()), "원본이 stamp와 다름");
    let a = open(&project, &locks, 2);
    assert_eq!(a.open_plan(), OpenPlan::FromText);
    assert_eq!(name_of(&a, 11), "Git pull");
    assert_eq!(a.generation_number(), 2, "cache를 원본에서 다시 만듦");
    assert!(stamped(project.path()));
    // cache도 원본과 같은 의미입니다(CLI가 읽는 generation).
    let snapshot = open_snapshot(project.path()).unwrap();
    let model = snapshot.document_model(sid(1)).unwrap();
    assert_eq!(model.record(sid(11)).unwrap().display_name, "Git pull");
    assert!(!a.has_unsaved_changes());
}

#[test]
fn a_cache_only_write_moves_forward_into_the_source() {
    let project = saved_project("source-forward");
    let locks = TempDir::new("source-forward-locks");
    drop(open(&project, &locks, 1));
    cache_only_rename(&project, 12, "CLI 편집");
    let a = open(&project, &locks, 2);
    assert_eq!(a.open_plan(), OpenPlan::Forward);
    assert_eq!(name_of(&a, 12), "CLI 편집");
    assert!(stamped(project.path()), "원본을 cache에 맞춰 씀");
    let text = TextSourceSession::open(project.path(), window(3)).unwrap();
    assert_eq!(
        text.document()
            .model()
            .record(sid(12))
            .unwrap()
            .display_name,
        "CLI 편집"
    );
}

#[test]
fn a_clean_window_applies_an_external_source_edit_as_one_undo_and_rebuilds_the_cache() {
    let project = saved_project("source-sync-clean");
    let locks = TempDir::new("source-sync-clean-locks");
    let mut a = open(&project, &locks, 1);
    text_rename(&project, 11, "외부 원본");
    assert_eq!(
        a.stale_state().unwrap(),
        Some((
            WriterProvenance::External,
            StaleResolution::ReconciliationPending
        ))
    );
    match a.sync_external(command(1)) {
        ExternalSync::Applied { changes, .. } => assert!(changes.is_some()),
        other => panic!("{other:?}"),
    }
    assert_eq!(name_of(&a, 11), "외부 원본");
    assert!(!a.has_unsaved_changes());
    // cache 맞춤 쓰기는 document thread가 아니라 다음 저장이 합니다.
    assert!(a.reconcile_pending() && a.needs_write());
    assert!(!stamped(project.path()));
    assert!(a.save_now().unwrap().written);
    assert!(!a.reconcile_pending());
    assert!(stamped(project.path()), "cache를 원본에 맞춤");
    assert_eq!(a.generation_number(), 2);
    assert!(matches!(
        a.sync_external(command(2)),
        ExternalSync::Unchanged
    ));
    // Undo 한 번이 외부 변경을 되돌리고(디스크와 달라 dirty), 저장하면 원본에 되돌린 이름이 씁니다.
    assert!(a.undo().unwrap());
    assert_eq!(name_of(&a, 11), "n11");
    assert!(a.has_unsaved_changes());
    assert!(a.save_now().unwrap().source_files > 0);
    let text = TextSourceSession::open(project.path(), window(5)).unwrap();
    assert_eq!(
        text.document()
            .model()
            .record(sid(11))
            .unwrap()
            .display_name,
        "n11"
    );
}

#[test]
fn a_clean_window_applies_a_cache_only_write_and_moves_it_into_the_source() {
    let project = saved_project("source-sync-forward");
    let locks = TempDir::new("source-sync-forward-locks");
    let mut a = open(&project, &locks, 1);
    cache_only_rename(&project, 12, "CLI 반영");
    assert!(matches!(
        a.sync_external(command(1)),
        ExternalSync::Applied { .. }
    ));
    assert_eq!(name_of(&a, 12), "CLI 반영");
    assert!(a.reconcile_pending());
    let outcome = a.save_now().unwrap();
    assert!(!outcome.written, "cache는 이미 최신");
    assert_eq!(outcome.source_files, 1, "원본을 cache에 맞춤");
    assert!(stamped(project.path()));
    let text = TextSourceSession::open(project.path(), window(3)).unwrap();
    assert_eq!(
        text.document()
            .model()
            .record(sid(12))
            .unwrap()
            .display_name,
        "CLI 반영"
    );
}

#[test]
fn a_dirty_window_merges_a_non_overlapping_external_source_edit_and_keeps_its_edits() {
    // XIII.3.4(ADR-0110 결정 1): 텍스트 원본을 외부(Git·편집기)가 바꾸고 창도 다른 node를 편집했으면 자동 병합합니다.
    // 병합 결과를 저장하면 원본은 두 변경을 모두 담습니다(외부 변경을 덮어쓰지 않음).
    let project = saved_project("source-sync-dirty");
    let locks = TempDir::new("source-sync-dirty-locks");
    let mut a = open(&project, &locks, 1);
    a.apply(&rename(a.document().unwrap(), 10, 12, "창 편집"), 0)
        .unwrap();
    text_rename(&project, 11, "외부 원본");
    match a.sync_external(command(1)) {
        ExternalSync::Applied { .. } => {}
        other => panic!("{other:?}"),
    }
    assert_eq!(name_of(&a, 12), "창 편집", "편집 보존");
    assert_eq!(name_of(&a, 11), "외부 원본", "외부 변경 반영");
    assert!(a.has_unsaved_changes());
    a.save_now().unwrap();
    let text = TextSourceSession::open(project.path(), window(3)).unwrap();
    let saved = |node: u64| {
        text.document()
            .model()
            .record(sid(node))
            .unwrap()
            .display_name
    };
    assert_eq!(saved(11), "외부 원본");
    assert_eq!(saved(12), "창 편집");
}

#[test]
fn two_app_windows_resolve_a_source_stale_with_the_two_choices() {
    let project = saved_project("source-two-windows");
    let locks = TempDir::new("source-two-windows-locks");
    let mut a = open(&project, &locks, 1);
    let mut b = open(&project, &locks, 2);
    a.apply(&rename(a.document().unwrap(), 1, 11, "A 편집"), 0)
        .unwrap();
    b.apply(&rename(b.document().unwrap(), 2, 12, "B 편집"), 0)
        .unwrap();
    assert!(a.save_now().unwrap().written);
    assert_eq!(
        b.stale_state().unwrap(),
        Some((WriterProvenance::AppWindow, StaleResolution::Choose))
    );
    assert!(b.save_now().unwrap_err().is_stale());
    match b.resolve_stale(StaleSaveChoice::UseCurrentWindow).unwrap() {
        StaleResolved::Saved(outcome) => assert!(outcome.wrote_anything()),
        other => panic!("{other:?}"),
    }
    assert!(stamped(project.path()));
    let c = open(&project, &locks, 3);
    assert_eq!(c.open_plan(), OpenPlan::Cache);
    assert_eq!(name_of(&c, 11), "n11", "B 창의 버전");
    assert_eq!(name_of(&c, 12), "B 편집");
    let text = TextSourceSession::open(project.path(), window(4)).unwrap();
    assert_eq!(
        model_snapshot_json(text.document().model()).unwrap(),
        json(&c),
        "원본과 cache가 같은 의미"
    );

    // UseLatestDisk: A가 다시 편집하고 B가 저장하면 A는 디스크로 돌아갑니다.
    a.apply(&rename(a.document().unwrap(), 3, 20, "A 버림"), 0)
        .unwrap();
    b.apply(&rename(b.document().unwrap(), 4, 20, "B 둘째"), 0)
        .unwrap();
    assert!(b.save_now().unwrap().wrote_anything());
    match a.resolve_stale(StaleSaveChoice::UseLatestDisk).unwrap() {
        StaleResolved::Reloaded { .. } => {}
        other => panic!("{other:?}"),
    }
    assert_eq!(name_of(&a, 20), "B 둘째");
    assert!(!a.has_unsaved_changes());
    assert!(!a.reconcile_pending(), "앱 창 저장은 원본·cache가 짝");
    assert_eq!(a.source_base(), b.source_base());
}

#[test]
fn a_broken_source_is_not_opened_and_names_the_file_and_line() {
    let project = saved_project("source-broken");
    let locks = TempDir::new("source-broken-locks");
    drop(open(&project, &locks, 1));
    let document = project.path().join("design/document.stellar.yaml");
    let mut text = std::fs::read_to_string(&document).unwrap();
    text.push_str("  : [깨짐\n");
    std::fs::write(&document, text).unwrap();
    match ProjectWindowSession::load_with_lock_dir(
        identity(project.path()),
        window(2),
        locks_of(&locks),
    ) {
        Err(WindowSessionLoadError::Source(diagnostic)) => {
            assert_eq!(diagnostic.path.as_deref(), Some("document.stellar.yaml"));
            assert!(diagnostic.line.is_some(), "{diagnostic}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_generation_the_text_source_cannot_hold_stays_chunk_only() {
    let project = saved_project_with(
        "source-chunk-only",
        &[&sample_document(), &other_document()],
    );
    let locks = TempDir::new("source-chunk-only-locks");
    let mut a = open(&project, &locks, 1);
    assert!(a.chunk_only_reason().is_some());
    assert_eq!(a.source_base(), None);
    assert!(
        read_source(project.path()).unwrap().is_none(),
        "원본을 만들지 않음"
    );
    a.apply(&rename(a.document().unwrap(), 1, 11, "chunk"), 0)
        .unwrap();
    let outcome = a.save_now().unwrap();
    assert!(outcome.written);
    assert_eq!(outcome.source_files, 0);
    assert!(read_source(project.path()).unwrap().is_none());
}

#[test]
fn a_window_save_of_only_a_style_defaults_change_changes_one_manifest_line() {
    // 검증 기준(IX.11.27 "세트 변경 뒤 저장 diff가 한 줄"의 앱 창 경로): 세트만 바꾼 창 저장은 `stellar.yaml` 한 줄만
    // 바꾸고 문서 원본·cache를 쓰지 않습니다(`stellar apply` 경로는 ops `a_style_defaults_only_transaction_...`).
    use stellar_ops::test_support::file_digest;
    let project = saved_project("source-style-defaults-line");
    let locks = TempDir::new("source-style-defaults-line-locks");
    let mut a = open(&project, &locks, 1);
    // 열기가 원본 전환을 끝낸 상태를 기준으로 봅니다.
    a.save_now().unwrap();
    let manifest = project.path().join("stellar.yaml");
    let original = std::fs::read_to_string(&manifest).unwrap();
    let before = file_digest(project.path());
    let tx = CommandTransaction::new(command(7), stellar_commands::id::CommandOrigin::User)
        .with_command(
            a.revision(),
            stellar_commands::command::Command::SetStyleDefaults(
                stellar_commands::style_defaults::SetStyleDefaults {
                    name: stellar_document::css::style_defaults::REACT_NATIVE.into(),
                },
            ),
        );
    a.apply(&tx, 0).unwrap();
    a.save_now().unwrap();
    let after = file_digest(project.path());
    let changed: Vec<&String> = before
        .keys()
        .chain(after.keys())
        .filter(|name| before.get(*name) != after.get(*name))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    assert_eq!(
        changed,
        ["stellar.yaml"],
        "세트만 바꾼 저장은 stellar.yaml 하나"
    );
    assert_eq!(
        std::fs::read_to_string(&manifest).unwrap(),
        format!("{original}style_defaults: react-native\n")
    );
}

#[test]
fn the_active_style_defaults_set_is_mirrored_on_open_and_written_back_on_save() {
    let project = saved_project("source-style-defaults");
    let locks = TempDir::new("source-style-defaults-locks");
    let mut a = open(&project, &locks, 1);
    assert_eq!(
        a.document().unwrap().model().style_defaults(),
        stellar_document::css::style_defaults::CSS
    );
    let tx = CommandTransaction::new(command(5), stellar_commands::id::CommandOrigin::User)
        .with_command(
            a.revision(),
            stellar_commands::command::Command::SetStyleDefaults(
                stellar_commands::style_defaults::SetStyleDefaults {
                    name: stellar_document::css::style_defaults::REACT_NATIVE.into(),
                },
            ),
        );
    a.apply(&tx, 0).unwrap();
    assert!(a.has_unsaved_changes());
    a.save_now().unwrap();
    assert_eq!(
        stellar_project::document_io::session::active_style_defaults(project.path()).unwrap(),
        stellar_document::css::style_defaults::REACT_NATIVE
    );
    let b = open(&project, &locks, 2);
    assert_eq!(
        b.document().unwrap().model().style_defaults(),
        stellar_document::css::style_defaults::REACT_NATIVE
    );
    // 바꾸지 않은 창의 저장은 다른 쓰기가 바꾼 stellar.yaml을 되돌리지 않습니다.
    let mut c = open(&project, &locks, 3);
    stellar_project::manifest_style_defaults::set_active(
        project.path(),
        stellar_document::css::style_defaults::CSS,
    )
    .unwrap();
    c.apply(&rename(c.document().unwrap(), 6, 11, "다른 편집"), 0)
        .unwrap();
    c.save_now().unwrap();
    assert_eq!(
        stellar_project::document_io::session::active_style_defaults(project.path()).unwrap(),
        stellar_document::css::style_defaults::CSS
    );
}

#[test]
fn a_save_that_fails_on_the_source_does_not_leave_the_style_defaults_choice_written() {
    let project = saved_project("source-style-rollback");
    let locks = TempDir::new("source-style-rollback-locks");
    let mut a = open(&project, &locks, 1);
    let tx = CommandTransaction::new(command(6), stellar_commands::id::CommandOrigin::User)
        .with_command(
            a.revision(),
            stellar_commands::command::Command::SetStyleDefaults(
                stellar_commands::style_defaults::SetStyleDefaults {
                    name: stellar_document::css::style_defaults::REACT_NATIVE.into(),
                },
            ),
        );
    a.apply(&tx, 0).unwrap();
    a.apply(&rename(a.document().unwrap(), 7, 11, "창 편집"), 0)
        .unwrap();
    // 같은 문서 파일을 외부(Git pull·편집기)가 먼저 바꿉니다. 창 저장은 원본 journal에서 stale입니다.
    text_rename(&project, 11, "외부 원본");
    let manifest_before = std::fs::read(project.path().join("stellar.yaml")).unwrap();
    let error = a.save_now().unwrap_err();
    assert!(error.is_stale(), "{error}");
    // 실패한 저장은 아무것도 쓰지 않았다는 뜻이므로 먼저 되쓴 stellar.yaml도 되돌립니다.
    assert_eq!(
        stellar_project::document_io::session::active_style_defaults(project.path()).unwrap(),
        stellar_document::css::style_defaults::CSS
    );
    assert_eq!(
        std::fs::read(project.path().join("stellar.yaml")).unwrap(),
        manifest_before
    );
    assert!(a.has_unsaved_changes(), "창 편집은 그대로 dirty");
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

fn git(repo: &Path, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .current_dir(repo)
        .output()
        .ok()?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Some(String::from_utf8(out.stdout).unwrap())
}

#[test]
fn cli_dry_run_then_window_save_and_reopen_show_one_view_file_in_git_diff() {
    // V.10.6 검증 열: CLI dry-run → 저장 → 재열기 → Git diff.
    let project = saved_project("source-git-diff");
    let locks = TempDir::new("source-git-diff-locks");
    std::fs::remove_dir(project.path().join(".git")).unwrap();
    drop(open(&project, &locks, 1));
    if git(project.path(), &["init", "-q", "-b", "main"]).is_none() {
        eprintln!("시스템 Git이 없어 Git diff 단계를 건너뜁니다");
        return;
    }
    git(project.path(), &["add", "."]);
    git(project.path(), &["commit", "-qm", "base"]);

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
    assert_eq!(
        git(project.path(), &["status", "--porcelain"]).unwrap(),
        "",
        "dry-run은 쓰지 않음"
    );

    let mut a = open(&project, &locks, 2);
    assert_eq!(a.open_plan(), OpenPlan::Cache);
    a.apply(&rename(a.document().unwrap(), 30, 11, "Git에 보일 이름"), 0)
        .unwrap();
    assert_eq!(a.save_now().unwrap().source_files, 1);
    let reopened = open(&project, &locks, 3);
    assert_eq!(reopened.open_plan(), OpenPlan::Cache);
    assert_eq!(name_of(&reopened, 11), "Git에 보일 이름");

    let names = git(project.path(), &["diff", "--name-only"]).unwrap();
    let sources: Vec<&str> = names
        .lines()
        .filter(|name| name.ends_with(".stellar.yaml"))
        .collect();
    assert_eq!(sources.len(), 1, "{names}");
    assert!(sources[0].starts_with("design/pages/"), "{names}");
    let diff = git(project.path(), &["diff", "--", sources[0]]).unwrap();
    assert!(diff.contains("Git에 보일 이름"), "{diff}");
    let untracked = git(
        project.path(),
        &["status", "--porcelain", "--untracked-files=all"],
    )
    .unwrap();
    assert!(
        !untracked.contains(".stellar/"),
        "stamp·journal은 Git 밖: {untracked}"
    );
}

/// 지금 원본에 token set 하나를 더한 파일 집합에서 새 token 파일 경로와 내용(외부 편집기·CLI가 token 파일을 씀).
fn token_file(project: &TempDir) -> (String, String) {
    use stellar_core_types::typed_value::TypedValue;
    use stellar_core_types::value::Length;
    use stellar_project::document_io::source_v4::project::{decode, encode};
    use stellar_project::document_io::source_v4::token::{TokenSetSource, TokenSource};
    let files = read_source(project.path()).unwrap().unwrap().files;
    let mut text = decode(&files).unwrap();
    text.token_sets.push(TokenSetSource {
        id: sid(3_000),
        name: "Brand Space".into(),
        tokens: vec![TokenSource {
            id: sid(3_001),
            name: "space/4".into(),
            expression: sid(3_002),
            value: TypedValue::Length(Length::new(16.0).unwrap()),
        }],
        computed: Vec::new(),
    });
    let encoded = encode(&text).unwrap().files;
    let (path, content) = encoded
        .into_iter()
        .find(|(path, _)| path.starts_with("tokens/"))
        .unwrap();
    (path, content)
}

#[test]
fn a_library_only_source_change_is_taken_even_by_a_dirty_window() {
    // ADR-0088 결정 5: 컴포넌트·token 파일만 바뀌면 문서 stale이 아니며, dirty 창도 그 의미를 받고 저장을 계속합니다.
    let project = saved_project("source-library-only");
    let locks = TempDir::new("source-library-only-locks");
    let mut a = open(&project, &locks, 1);
    a.apply(&rename(a.document().unwrap(), 40, 12, "dirty 편집"), 0)
        .unwrap();
    let (path, content) = token_file(&project);
    let target = project.path().join("design").join(&path);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, &content).unwrap();
    assert_eq!(a.stale_state().unwrap(), None, "문서 stale이 아님");
    match a.sync_external(command(9)) {
        ExternalSync::Applied { changes: None, .. } => {}
        other => panic!("{other:?}"),
    }
    assert!(a.has_unsaved_changes(), "편집 보존");
    assert_eq!(name_of(&a, 12), "dirty 편집");
    let outcome = a.save_now().unwrap();
    assert_eq!(outcome.source_files, 1, "View 파일 하나만 씀");
    assert_eq!(
        std::fs::read_to_string(&target).unwrap(),
        content,
        "token 파일 그대로"
    );
    assert!(stamped(project.path()));
    let text = TextSourceSession::open(project.path(), window(5)).unwrap();
    assert_eq!(
        text.document()
            .model()
            .record(sid(12))
            .unwrap()
            .display_name,
        "dirty 편집"
    );
    let reopened = open(&project, &locks, 2);
    assert_eq!(reopened.open_plan(), OpenPlan::Cache);
}

#[test]
fn a_cache_opened_window_saving_over_a_library_only_change_keeps_its_own_save() {
    // cache로 연 창은 문서 밖 의미를 모릅니다. writer는 원본 전체를 읽지 않고 컴포넌트·token 파일을 건드리지 않으므로
    // (ADR-0150 결정 4), 그 사이 token 파일만 바뀌어도 저장은 성공하고 그 파일은 그대로입니다. 창은 그 저장을 자기
    // 저장으로 받고(다음 저장이 자기 저장을 stale로 보지 않음), token 변화는 외부 변경 반영이 받습니다.
    let project = saved_project("source-cache-library");
    let locks = TempDir::new("source-cache-library-locks");
    drop(open(&project, &locks, 1));
    let mut a = open(&project, &locks, 2);
    assert_eq!(a.open_plan(), OpenPlan::Cache);
    a.apply(&rename(a.document().unwrap(), 41, 12, "cache 창 편집"), 0)
        .unwrap();
    let (path, content) = token_file(&project);
    let target = project.path().join("design").join(&path);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, &content).unwrap();
    // 감시 event가 오기 전에 저장합니다.
    let outcome = a.save_now().unwrap();
    assert_eq!(outcome.source_files, 1, "View 파일 하나만 씀");
    assert!(!a.has_unsaved_changes(), "저장을 반영함");
    let disk = read_source(project.path()).unwrap().unwrap().base;
    assert_eq!(
        a.source_base()
            .unwrap()
            .changed_paths(&disk)
            .into_iter()
            .collect::<Vec<_>>(),
        vec![path.clone()],
        "창의 원본 base는 token 파일만 디스크와 다름"
    );
    assert_eq!(a.stale_state().unwrap(), None, "자기 저장은 stale이 아님");
    match a.sync_external(command(43)) {
        ExternalSync::Applied { changes: None, .. } => {}
        other => panic!("{other:?}"),
    }
    assert_eq!(a.source_base(), Some(&disk), "반영 뒤 base가 디스크와 같음");
    a.apply(&rename(a.document().unwrap(), 42, 12, "다음 편집"), 0)
        .unwrap();
    assert!(a.save_now().unwrap().wrote_anything(), "다음 저장도 성공");
    assert_eq!(
        std::fs::read_to_string(&target).unwrap(),
        content,
        "token 파일 그대로"
    );
}

/// 앱 저장이 문서 Context(레코드 밖 요소)를 잃지 않습니다(ADR-0099). 이전에는 저장 snapshot이 레코드만 담아
/// `design/context.stellar.yaml`을 삭제로 계획하고 context-set chunk도 빠뜨렸습니다.
#[test]
fn save_keeps_the_document_context_in_the_source_and_the_cache() {
    use stellar_commands::command::Command;
    use stellar_commands::context::{ContextCommand, ContextEdit};
    use stellar_commands::id::CommandOrigin;
    use stellar_document::context::fixtures::{number, number_type};
    use stellar_document::context::key::{ContextKey, ContextScope};

    let project = saved_project("source-context");
    let locks = TempDir::new("source-context-locks");
    let mut a = open(&project, &locks, 1);
    let key = ContextKey::new(
        StableId::new_v7(70_001, 0x0c0c, 1),
        "spacing",
        ContextScope::Document(sid(1)),
        number_type(),
        number(1, 8.0),
    )
    .unwrap();
    let doc = a.document().unwrap();
    let tx = CommandTransaction::new(command(1), CommandOrigin::User).with_command(
        doc.revision(),
        Command::EditContext(Box::new(ContextCommand {
            edit: ContextEdit::CreateKey(key.clone()),
        })),
    );
    a.apply(&tx, 0).unwrap();
    assert!(a.save_now().unwrap().written);
    let context_file = project.path().join("design/context.stellar.yaml");
    assert!(context_file.is_file(), "Context 원본 파일");

    // 다른 편집을 저장해도 Context 원본이 남고, 다시 열면 원본·cache 어느 쪽에서도 key가 있습니다.
    a.apply(&rename(a.document().unwrap(), 10, 11, "다시 저장"), 0)
        .unwrap();
    assert!(a.save_now().unwrap().written);
    assert!(
        context_file.is_file(),
        "두 번째 저장 뒤에도 Context 원본 파일"
    );
    let b = open(&project, &locks, 2);
    assert!(b
        .document()
        .unwrap()
        .model()
        .context()
        .key(key.id())
        .is_some());
    let cache = open_snapshot(project.path()).unwrap();
    let cached = cache.document_model(sid(1)).unwrap();
    assert!(
        cached.context().key(key.id()).is_some(),
        "cache generation의 Context"
    );
}

/// Context 편집 transaction 하나.
fn context_edit(
    doc: &stellar_commands::state::DocumentState,
    n: u64,
    edit: stellar_commands::context::ContextEdit,
) -> CommandTransaction {
    use stellar_commands::command::Command;
    use stellar_commands::context::ContextCommand;
    use stellar_commands::id::CommandOrigin;
    CommandTransaction::new(command(n), CommandOrigin::User).with_command(
        doc.revision(),
        Command::EditContext(Box::new(ContextCommand { edit })),
    )
}

/// 밖에서 바꾼 `design/context.stellar.yaml`이 열린 창에 반영되고, 그 창의 다음 저장이 외부 Context를 덮어쓰지
/// 않습니다(ADR-0114 결정 1). clean 창은 외부 변경을 한 번의 Undo로 되돌릴 수 있고, dirty 창은 겹치지 않는 편집과
/// 함께 병합합니다.
#[test]
fn an_external_context_source_edit_reaches_the_open_window_and_is_not_overwritten() {
    use stellar_commands::context::ContextEdit;
    use stellar_document::context::fixtures::{number, number_type};
    use stellar_document::context::key::{ContextKey, ContextScope};

    let project = saved_project("source-context-sync");
    let locks = TempDir::new("source-context-sync-locks");
    let key = |n: u64, name: &str| {
        ContextKey::new(
            StableId::new_v7(70_100 + n, 0x0c0d, n),
            name,
            ContextScope::Document(sid(1)),
            number_type(),
            number(n, 8.0),
        )
        .unwrap()
    };
    let mut a = open(&project, &locks, 1);
    let spacing = key(1, "spacing");
    a.apply(
        &context_edit(
            a.document().unwrap(),
            1,
            ContextEdit::CreateKey(spacing.clone()),
        ),
        0,
    )
    .unwrap();
    assert!(a.save_now().unwrap().written);

    // 외부 writer(편집기·Git)가 원본의 key 이름을 바꿉니다.
    let mut text = TextSourceSession::open(project.path(), window(77)).unwrap();
    let tx = context_edit(
        text.document(),
        2,
        ContextEdit::RenameKey {
            key: spacing.id(),
            name: "gap".into(),
        },
    );
    text.apply(&tx).unwrap();
    text.save().unwrap();
    match a.sync_external(command(3)) {
        ExternalSync::Applied { changes, .. } => assert!(changes.is_some(), "변경 반영"),
        other => panic!("{other:?}"),
    }
    let name = |s: &ProjectWindowSession, id: StableId| {
        s.document()
            .unwrap()
            .model()
            .context()
            .key(id)
            .map(|k| k.name().to_owned())
    };
    assert_eq!(name(&a, spacing.id()).as_deref(), Some("gap"));
    assert!(!a.has_unsaved_changes());
    // cache를 원본에 맞춥니다(다음 병합의 base). 저장은 외부가 바꾼 Context 원본을 덮어쓰지 않습니다.
    a.save_now().unwrap();
    let reopened = TextSourceSession::open(project.path(), window(80)).unwrap();
    assert_eq!(
        reopened
            .document()
            .model()
            .context()
            .key(spacing.id())
            .map(|k| k.name()),
        Some("gap")
    );
    let cache = open_snapshot(project.path()).unwrap();
    assert_eq!(
        cache
            .document_model(sid(1))
            .unwrap()
            .context()
            .key(spacing.id())
            .map(|k| k.name().to_owned())
            .as_deref(),
        Some("gap"),
        "cache generation도 외부 Context"
    );

    // dirty 창: 창은 새 key를, 외부는 다시 이름을 바꿉니다. 겹치지 않으므로 병합되고 저장이 둘 다 남깁니다.
    let radius = key(2, "radius");
    a.apply(
        &context_edit(
            a.document().unwrap(),
            4,
            ContextEdit::CreateKey(radius.clone()),
        ),
        0,
    )
    .unwrap();
    let mut text = TextSourceSession::open(project.path(), window(78)).unwrap();
    let tx = context_edit(
        text.document(),
        5,
        ContextEdit::RenameKey {
            key: spacing.id(),
            name: "space".into(),
        },
    );
    text.apply(&tx).unwrap();
    text.save().unwrap();
    match a.sync_external(command(6)) {
        ExternalSync::Applied { .. } => {}
        other => panic!("{other:?}"),
    }
    assert_eq!(
        name(&a, spacing.id()).as_deref(),
        Some("space"),
        "외부 반영"
    );
    assert_eq!(
        name(&a, radius.id()).as_deref(),
        Some("radius"),
        "창 편집 보존"
    );
    a.save_now().unwrap();
    let text = TextSourceSession::open(project.path(), window(79)).unwrap();
    let saved = text.document().model().context();
    assert_eq!(saved.key(spacing.id()).map(|k| k.name()), Some("space"));
    assert_eq!(saved.key(radius.id()).map(|k| k.name()), Some("radius"));
}

/// 원본 파일(`design/` 기준) 전체 내용.
fn design_files(root: &Path) -> std::collections::BTreeMap<String, String> {
    stellar_project::document_io::session::read_source_dir(&root.join("design")).unwrap()
}

/// `prefix`로 시작하는 원본 파일 하나에 손 편집(맨 위 주석, 첫 줄 plain 값을 따옴표 표기로)을 넣고 그 경로를
/// 돌려줍니다. 읽은 값은 같습니다.
fn hand_edit(root: &Path, prefix: &str) -> String {
    let files = design_files(root);
    let (path, text) = files
        .iter()
        .find(|(path, _)| path.starts_with(prefix))
        .unwrap_or_else(|| panic!("{prefix} 파일"));
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let value = lines[0]
        .strip_prefix("format: ")
        .expect("첫 줄은 format")
        .to_owned();
    lines[0] = format!("format: \"{value}\"");
    let edited = format!("# 메모: 손으로 적은 설명\n{}\n", lines.join("\n"));
    std::fs::write(root.join("design").join(path), edited).unwrap();
    path.clone()
}

/// 두 원본 파일 집합에서 내용이 다른 경로.
fn changed(
    before: &std::collections::BTreeMap<String, String>,
    after: &std::collections::BTreeMap<String, String>,
) -> Vec<String> {
    before
        .keys()
        .chain(after.keys())
        .filter(|path| before.get(*path) != after.get(*path))
        .cloned()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

#[test]
fn a_window_keeps_hand_edited_files_on_open_and_on_an_unrelated_save() {
    // 손으로 주석·따옴표를 단 다른 View 파일과 catalog는 열기의 맞춤 쓰기와 관계없는 저장이 다시 쓰지 않습니다
    // (ADR-0150 결정 2).
    let project = saved_project("source-hand");
    let locks = TempDir::new("source-hand-locks");
    drop(open(&project, &locks, 1));
    let view_of_20 = design_files(project.path())
        .iter()
        .find(|(path, text)| path.starts_with("pages/") && text.contains("둘째 화면"))
        .map(|(path, _)| path.clone())
        .unwrap();
    let edited = [
        hand_edit(project.path(), &view_of_20),
        hand_edit(project.path(), "assets/catalog"),
    ];
    let before = design_files(project.path());

    // 원본이 바뀌었으므로 원본에서 열고 cache를 다시 만듭니다. 원본 파일은 쓰지 않습니다.
    let mut a = open(&project, &locks, 2);
    assert_eq!(a.open_plan(), OpenPlan::FromText);
    assert_eq!(
        changed(&before, &design_files(project.path())),
        Vec::<String>::new(),
        "열기가 손 편집 파일을 다시 쓰지 않음"
    );
    assert!(stamped(project.path()));

    a.apply(&rename(a.document().unwrap(), 50, 11, "창 편집"), 0)
        .unwrap();
    assert_eq!(a.save_now().unwrap().source_files, 1);
    let after = design_files(project.path());
    let paths = changed(&before, &after);
    assert_eq!(paths.len(), 1, "편집한 View 파일만: {paths:?}");
    assert!(!edited.contains(&paths[0]));
    for path in &edited {
        assert_eq!(before[path], after[path], "{path}: 손 편집 그대로");
    }
    assert!(stamped(project.path()));
    let b = open(&project, &locks, 3);
    assert_eq!(b.open_plan(), OpenPlan::Cache);
    assert_eq!(name_of(&b, 11), "창 편집");
}

/// 원본에 추가 root 문서(`documents/`, [`other_document`])를 더하고 cache를 원본의 모든 root 문서로 다시 만듭니다.
fn add_other_document(project: &TempDir) {
    let files =
        stellar_project::document_io::source_v4::documents::encode(sid(1), &[other_document()])
            .unwrap();
    for (path, text) in files {
        let target = project.path().join("design").join(path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, text).unwrap();
    }
    stellar_project::cache::rebuild_from_text(project.path()).unwrap();
}

#[test]
fn a_window_save_in_a_multi_root_source_pairs_the_stamp_with_the_whole_source() {
    // 저장 뒤 base는 저장 전 base에 변경을 적용한 것이라 쓰지 않은 추가 root 문서 파일도 담습니다. 그래서 stamp가 실제
    // 원본과 짝이고 다음 열기가 cache입니다(ADR-0151 결정 1).
    let project = saved_project("source-multi");
    let locks = TempDir::new("source-multi-locks");
    drop(open(&project, &locks, 1));
    add_other_document(&project);
    let mut a = open(&project, &locks, 2);
    assert_eq!(a.open_plan(), OpenPlan::Cache);
    a.apply(&rename(a.document().unwrap(), 51, 11, "여러 문서 원본"), 0)
        .unwrap();
    a.save_now().unwrap();
    assert!(
        stamped(project.path()),
        "stamp가 추가 root 문서까지 포함한 원본과 짝"
    );
    assert_eq!(
        a.source_base(),
        Some(&read_source(project.path()).unwrap().unwrap().base)
    );
    let b = open(&project, &locks, 3);
    assert_eq!(b.open_plan(), OpenPlan::Cache);
}

#[test]
fn a_window_opened_from_text_rebuilds_the_cache_with_the_sources_other_root_documents() {
    // 원본에서 연 창의 맞춤 쓰기는 cache를 원본의 모든 root 문서로 새로 만듭니다. 옛 cache의 추가 root 문서가 원본보다
    // 뒤처졌어도 stamp가 그 cache를 원본과 짝짓지 않습니다(ADR-0151 결정 3).
    let project = saved_project("source-multi-text");
    let locks = TempDir::new("source-multi-text-locks");
    drop(open(&project, &locks, 1));
    add_other_document(&project);
    // Git pull 흉내: 추가 root 문서의 node 이름을 원본에서만 바꿉니다.
    let files = design_files(project.path());
    let (path, text) = files
        .iter()
        .find(|(path, text)| path.starts_with("documents/") && text.contains("display_name: n511"))
        .unwrap();
    std::fs::write(
        project.path().join("design").join(path),
        text.replace("display_name: n511", "display_name: pulled"),
    )
    .unwrap();
    let a = open(&project, &locks, 2);
    assert_eq!(a.open_plan(), OpenPlan::FromText);
    assert!(stamped(project.path()));
    let snapshot = open_snapshot(project.path()).unwrap();
    assert_eq!(snapshot.open_plan(), OpenPlan::Cache);
    assert_eq!(snapshot.documents().len(), 2);
    let other = snapshot.document_model(sid(500)).unwrap();
    assert_eq!(
        other.record(sid(511)).unwrap().display_name,
        "pulled",
        "cache의 추가 root 문서가 원본과 같음"
    );
}

#[test]
fn sync_external_reads_the_source_once_and_only_the_hinted_files_after_an_own_save() {
    // 외부 변경 반영은 원본을 한 번만 읽고(문서 밖 의미 판정과 문서 판정이 나눠 씀), 디스크가 base와 같았던 뒤 감시가
    // 알린 파일만 바뀌었으면 그 파일만 읽습니다(ADR-0151 결정 4).
    use super::source::SOURCE_READS;
    let reads = || SOURCE_READS.with(std::cell::Cell::get);
    let project = saved_project("source-sync-reads");
    let locks = TempDir::new("source-sync-reads-locks");
    let mut a = open(&project, &locks, 1);
    a.apply(&rename(a.document().unwrap(), 52, 11, "자기 저장"), 0)
        .unwrap();
    let before = design_files(project.path());
    a.save_now().unwrap();
    let written: std::collections::BTreeSet<String> =
        changed(&before, &design_files(project.path()))
            .into_iter()
            .collect();
    assert_eq!(written.len(), 1);

    let start = reads();
    assert!(matches!(
        a.sync_external(command(20)),
        ExternalSync::Unchanged
    ));
    assert_eq!(reads() - start, 1, "원본을 한 번만 읽음");

    let start = reads();
    assert!(matches!(
        a.sync_external_hinted(command(21), Some(&written)),
        ExternalSync::Unchanged
    ));
    assert_eq!(reads() - start, 0, "알린 파일만 읽음");

    // 다른 writer가 다른 파일을 바꾸면 알린 파일이 base와 달라 원본 전체로 판정합니다.
    text_rename(&project, 20, "외부 편집");
    let moved: std::collections::BTreeSet<String> = changed(&before, &design_files(project.path()))
        .into_iter()
        .filter(|path| !written.contains(path))
        .collect();
    assert!(!moved.is_empty());
    let start = reads();
    assert!(matches!(
        a.sync_external_hinted(command(22), Some(&moved)),
        ExternalSync::Applied { .. }
    ));
    assert_eq!(reads() - start, 1);
    assert_eq!(name_of(&a, 20), "외부 편집");
}

#[test]
fn a_hint_is_not_trusted_while_the_disk_is_known_to_differ_from_the_base() {
    // dirty 창이 외부 변경을 stale로 남긴 뒤에는, 다음 job이 알린 파일이 base와 같아도 원본 전체로 판정합니다.
    let project = saved_project("source-sync-stale");
    let locks = TempDir::new("source-sync-stale-locks");
    let mut a = open(&project, &locks, 1);
    let mut b = open(&project, &locks, 2);
    b.apply(&rename(b.document().unwrap(), 53, 12, "다른 창"), 0)
        .unwrap();
    b.save_now().unwrap();
    a.apply(&rename(a.document().unwrap(), 54, 11, "이 창"), 0)
        .unwrap();
    assert!(matches!(
        a.sync_external(command(23)),
        ExternalSync::Stale { .. }
    ));
    let unrelated: std::collections::BTreeSet<String> =
        ["assets/catalog.stellar.yaml".to_owned()].into();
    assert!(matches!(
        a.sync_external_hinted(command(24), Some(&unrelated)),
        ExternalSync::Stale { .. }
    ));
}
