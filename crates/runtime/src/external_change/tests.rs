//! 창 base 이후 generation 사슬 writer 판정 시험 (XXIV.4.6, ADR-0142 결정 5).
//!
//! CLI writer generation(`stellar apply`와 같은 `stellar_ops::apply`)이 창 base와 current 사이에 끼어 있으면 current가 앱 창
//! 저장이어도 두 선택지가 아니라 reconciliation입니다. 사슬이 모두 앱 창 저장이면 두 선택지를 그대로 둡니다.

use std::path::Path;

use stellar_commands::document::test_support::semantic_snapshot::model_snapshot_json;
use stellar_commands::id::CommandId;
use stellar_core_types::ids::StableId;
use stellar_ops::apply::{apply, ApplyMode, ApplyRequest, CommandInput};
use stellar_ops::lock::LockPolicy;
use stellar_ops::snapshot::open_snapshot;
use stellar_project::window_session::{StaleResolution, StaleSaveChoice, WriterProvenance};
use stellar_storage::generation::current::read_current_pointer;
use stellar_storage::generation::loader::{manifest_path, read_manifest_file, write_manifest_file};

use super::*;
use crate::window_session::test_fixtures::{identity, rename, saved_project, sid, window, TempDir};
use crate::window_session::{ExternalSync, ProjectWindowSession, SaveOutcome, StaleResolveError};

fn name_of(session: &ProjectWindowSession, node: u64) -> String {
    session
        .document()
        .unwrap()
        .model()
        .record(sid(node))
        .unwrap()
        .display_name
}

fn json(session: &ProjectWindowSession) -> String {
    model_snapshot_json(session.document().unwrap().model()).unwrap()
}

fn command(n: u64) -> CommandId {
    CommandId::from_stable_id(StableId::new_v7(80_000 + n, 0x0e0e, n))
}

fn save(session: &mut ProjectWindowSession, locks: &TempDir) -> SaveOutcome {
    let dir = locks.path().to_path_buf();
    session.save_with_lock_dir(move || Ok(dir)).unwrap()
}

/// `stellar apply`(headless ops, 외부 writer)로 node 이름을 바꿉니다.
fn cli_rename(project: &Path, locks: &TempDir, node: u64, name: &str) {
    let snapshot = open_snapshot(project).unwrap();
    let request = ApplyRequest {
        base_revision: snapshot.revision(),
        document: sid(1),
        commands: vec![CommandInput::Rename {
            node: sid(node),
            name: name.to_string(),
        }],
    };
    apply(
        project,
        &request,
        ApplyMode::Write,
        &LockPolicy::Required {
            dir: locks.path().to_path_buf(),
        },
    )
    .unwrap();
}

fn base_of(session: &ProjectWindowSession) -> Option<BaseGeneration> {
    session
        .loaded_generation()
        .map(|loaded| (loaded.manifest.generation, loaded.manifest_hash))
}

/// 창 B(base g1, node 12 편집) → CLI g2(node 11) → 창 A가 g2를 받아 node 10을 바꿔 g3 저장. B는 아직 g2를 받지 못했습니다.
fn cli_between_app_saves(
    tag: &str,
) -> (TempDir, TempDir, ProjectWindowSession, ProjectWindowSession) {
    let project = saved_project(tag);
    let locks = TempDir::new(&format!("{tag}-locks"));
    let mut a = ProjectWindowSession::load(identity(project.path()), window(1)).unwrap();
    let mut b = ProjectWindowSession::load(identity(project.path()), window(2)).unwrap();
    b.apply(&rename(b.document().unwrap(), 2, 12, "B 편집"), 0)
        .unwrap();
    cli_rename(project.path(), &locks, 11, "CLI 편집");
    assert!(matches!(
        a.sync_external(command(1)),
        ExternalSync::Applied { generation: 2, .. }
    ));
    a.apply(&rename(a.document().unwrap(), 3, 10, "A 편집"), 0)
        .unwrap();
    assert_eq!(save(&mut a, &locks).generation, 3);
    (project, locks, a, b)
}

#[test]
fn cli_generation_hidden_behind_an_app_save_is_reconciled_not_two_choices() {
    let (_project, locks, _a, mut b) = cli_between_app_saves("chain-cli-hidden");
    let root = &b.identity().canonical_target().to_path_buf();
    let current = read_current_pointer(root).unwrap();
    assert_eq!(
        writer_provenance(root, &current),
        WriterProvenance::AppWindow,
        "current 하나만 보면 앱 창 저장"
    );
    assert_eq!(
        generation_writer(root, base_of(&b), &current),
        WriterProvenance::External,
        "사슬 안 CLI generation"
    );
    // 창 판정: 두 선택지 alert 대상이 아니라 reconciliation 대기이고, 두 선택지를 실행할 수 없습니다.
    assert_eq!(
        b.stale_state().unwrap(),
        Some((
            WriterProvenance::External,
            StaleResolution::ReconciliationPending
        ))
    );
    for choice in StaleSaveChoice::ALL {
        assert!(matches!(
            b.resolve_stale(choice),
            Err(StaleResolveError::ReconciliationRequired)
        ));
    }
    // reconciliation: 세 변경이 모두 남고, 결과는 새 base(g3) 위의 미저장 편집입니다.
    assert!(matches!(
        b.sync_external(command(2)),
        ExternalSync::Applied {
            generation: 3,
            changes: Some(_)
        }
    ));
    assert_eq!(b.stale_state().unwrap(), None);
    assert!(b.external_conflict().is_none());
    assert_eq!(
        [name_of(&b, 10), name_of(&b, 11), name_of(&b, 12)],
        ["A 편집", "CLI 편집", "B 편집"]
    );
    assert!(b.has_unsaved_changes());
    // 결과 snapshot: 저장 뒤 디스크에서 새로 연 창과 같습니다.
    assert_eq!(save(&mut b, &locks).generation, 4);
    let reopened = ProjectWindowSession::load(identity(root), window(99)).unwrap();
    assert_eq!(json(&reopened), json(&b));
    assert_eq!(name_of(&reopened, 11), "CLI 편집", "CLI 변경을 덮지 않음");
}

#[test]
fn chain_of_app_window_saves_keeps_the_two_choices() {
    // 창 A가 두 번 저장(g2·g3), 창 B(base g1)는 dirty: 사슬이 모두 앱 창이라 두 선택지(XII.7.5)입니다.
    let project = saved_project("chain-app-only");
    let locks = TempDir::new("chain-app-only-locks");
    let mut a = ProjectWindowSession::load(identity(project.path()), window(1)).unwrap();
    let mut b = ProjectWindowSession::load(identity(project.path()), window(2)).unwrap();
    b.apply(&rename(b.document().unwrap(), 2, 12, "B 편집"), 0)
        .unwrap();
    a.apply(&rename(a.document().unwrap(), 3, 11, "A 하나"), 0)
        .unwrap();
    assert_eq!(save(&mut a, &locks).generation, 2);
    a.apply(&rename(a.document().unwrap(), 4, 11, "A 둘"), 0)
        .unwrap();
    assert_eq!(save(&mut a, &locks).generation, 3);
    let root = b.identity().canonical_target();
    let current = read_current_pointer(root).unwrap();
    assert_eq!(
        generation_writer(root, base_of(&b), &current),
        WriterProvenance::AppWindow
    );
    assert_eq!(
        b.stale_state().unwrap(),
        Some((WriterProvenance::AppWindow, StaleResolution::Choose))
    );
}

#[test]
fn unknown_or_ambiguous_intermediate_generations_are_external() {
    // 사슬 중간 generation을 확신할 수 없으면 외부입니다(fail closed → reconciliation).
    let project = saved_project("chain-ambiguous");
    let locks = TempDir::new("chain-ambiguous-locks");
    let mut a = ProjectWindowSession::load(identity(project.path()), window(1)).unwrap();
    let b = ProjectWindowSession::load(identity(project.path()), window(2)).unwrap();
    let root = &b.identity().canonical_target().to_path_buf();
    a.apply(&rename(a.document().unwrap(), 3, 11, "A 하나"), 0)
        .unwrap();
    save(&mut a, &locks);
    let g2 = read_current_pointer(root).unwrap();
    a.apply(&rename(a.document().unwrap(), 4, 11, "A 둘"), 0)
        .unwrap();
    save(&mut a, &locks);
    let current = read_current_pointer(root).unwrap();
    assert_eq!(
        generation_writer(root, base_of(&b), &current),
        WriterProvenance::AppWindow
    );
    // 같은 번호(2)의 다른 manifest(실패한 저장의 고아 등)가 있으면 어느 것이 사슬인지 모릅니다.
    let mut orphan = read_manifest_file(root, &g2).unwrap();
    orphan.root_document_ids.reverse();
    orphan.root_document_ids.push(sid(777));
    let orphan_hash = write_manifest_file(root, &orphan).unwrap();
    assert_ne!(orphan_hash, g2);
    assert_eq!(
        generation_writer(root, base_of(&b), &current),
        WriterProvenance::External
    );
    // 중간 manifest가 지워져도(GC) 외부입니다.
    std::fs::remove_file(manifest_path(root, &orphan_hash)).unwrap();
    std::fs::remove_file(manifest_path(root, &g2)).unwrap();
    assert_eq!(
        generation_writer(root, base_of(&b), &current),
        WriterProvenance::External
    );
    // base가 없는 창(저장한 적 없음)에서 부모가 있는 사슬은 끝까지 따라가야 하는데 g2가 없으므로 외부입니다.
    assert_eq!(
        generation_writer(root, None, &current),
        WriterProvenance::External
    );
}
