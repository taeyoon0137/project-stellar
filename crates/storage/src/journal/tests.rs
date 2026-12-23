//! journal 검사와 fault matrix (V.10.5, ADR-0078).
//!
//! fault matrix는 성공 실행의 모든 단계를 기록한 뒤, 각 단계 직전에 프로세스 중단(crash)과 오류(일반·디스크
//! 가득 참·권한을 단계마다 돌아가며)를 하나씩 주입합니다. 중단 뒤에는 [`recover`]로 다시 엽니다. 매번 프로젝트 파일
//! 전체가 앞 세대나 새 세대 중 하나와 bytes 단위로 같은지, 그리고 marker 전 중단은 앞 세대·marker 뒤 중단은 새
//! 세대인지 확인합니다. 복구 자체가 중단되는 경우도 복구 단계마다 주입합니다.
//!
//! 거래는 교체·삭제·새 폴더에 생성 하나씩입니다. 항목 수만 늘린 단계는 같은 코드를 다시 지나므로 넣지 않습니다.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use super::*;
use crate::fs_guard::test_support::TempDir;

const LIMIT: u64 = 1 << 20;

type Tree = BTreeMap<String, Vec<u8>>;

fn h(bytes: &[u8]) -> ContentHash {
    ContentHash::compute(bytes)
}

/// 프로젝트 파일 전체(`.stellar/` 제외, symlink는 `->대상`으로 기록).
fn snapshot(root: &Path) -> Tree {
    fn walk(root: &Path, dir: &Path, out: &mut Tree) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap())
            .collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if rel == ".stellar" {
                continue;
            }
            let kind = entry.file_type().unwrap();
            if kind.is_symlink() {
                let to = std::fs::read_link(&path).unwrap();
                out.insert(rel, format!("->{}", to.display()).into_bytes());
            } else if kind.is_dir() {
                walk(root, &path, out);
            } else {
                out.insert(rel, std::fs::read(&path).unwrap());
            }
        }
    }
    let mut out = Tree::new();
    walk(root, root, &mut out);
    out
}

fn tree(files: &[(&str, &str)]) -> Tree {
    files
        .iter()
        .map(|(p, b)| (p.to_string(), b.as_bytes().to_vec()))
        .collect()
}

fn old_tree() -> Tree {
    tree(&[
        ("design/views/home.yaml", "home v1\n"),
        ("design/components/button.yaml", "button v1\n"),
        ("README.md", "keep\n"),
    ])
}

fn new_tree() -> Tree {
    tree(&[
        ("design/views/home.yaml", "home v2 longer\n"),
        ("design/components/new/confirm.yaml", "confirm v2\n"),
        ("README.md", "keep\n"),
    ])
}

fn write_tree(root: &Path, files: &Tree) {
    for (path, bytes) in files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
}

/// 항목 0은 교체, 1은 삭제, 2는 생성입니다.
fn changes() -> Vec<JournalChange> {
    let [delete_button, create_confirm] = JournalChange::rename(
        "design/components/button.yaml",
        "design/components/new/confirm.yaml",
        b"confirm v2\n".to_vec(),
        h(b"button v1\n"),
    );
    vec![
        JournalChange::write(
            "design/views/home.yaml",
            b"home v2 longer\n".to_vec(),
            Some(h(b"home v1\n")),
        ),
        delete_button,
        create_confirm,
        // 같은 내용: 거래에서 빠집니다.
        JournalChange::write("README.md", b"keep\n".to_vec(), Some(h(b"keep\n"))),
    ]
}

fn fixture(name: &str) -> TempDir {
    let dir = TempDir::new(name);
    write_tree(&dir.path, &old_tree());
    dir
}

/// journal 디렉터리에 `.gitignore` 말고 아무것도 남지 않았는지.
fn journal_names(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(root.join(".stellar/journal"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n != ".gitignore")
        .collect();
    names.sort();
    names
}

/// 성공 실행의 단계를 기록합니다.
struct Recorder(Vec<Step>);

impl Observer for Recorder {
    fn before(&mut self, step: Step) -> Result<(), Interrupt> {
        self.0.push(step);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    Crash,
    Fail(io::ErrorKind),
}

/// 단계 `at` 직전에 `fault`를 주입합니다. 한 실행에서 같은 단계는 한 번뿐입니다([`recorded_steps`]가 확인).
struct FaultAt {
    at: Step,
    fault: Fault,
}

impl Observer for FaultAt {
    fn before(&mut self, step: Step) -> Result<(), Interrupt> {
        if step != self.at {
            return Ok(());
        }
        match self.fault {
            Fault::Crash => Err(Interrupt::Crash),
            Fault::Fail(kind) => Err(Interrupt::Fail(io::Error::new(kind, "주입된 오류"))),
        }
    }
}

fn assert_distinct(steps: &[Step]) {
    for (index, step) in steps.iter().enumerate() {
        assert!(!steps[..index].contains(step), "단계 반복: {step:?}");
    }
}

fn recorded_steps(name: &str) -> Vec<Step> {
    let dir = fixture(name);
    let mut recorder = Recorder(Vec::new());
    let report = commit_observed(&dir.path, &changes(), LIMIT, &mut recorder).unwrap();
    assert_eq!((report.written, report.deleted), (2, 1));
    assert_eq!(snapshot(&dir.path), new_tree());
    assert_distinct(&recorder.0);
    recorder.0
}

/// 단계 `at` 직전에 commit이 죽은 프로젝트.
fn crashed_at(name: &str, at: Step) -> TempDir {
    let dir = fixture(name);
    let result = commit_observed(
        &dir.path,
        &changes(),
        LIMIT,
        &mut FaultAt {
            at,
            fault: Fault::Crash,
        },
    );
    assert!(matches!(result, Err(Failure::Crash)), "{at:?}: {result:?}");
    dir
}

#[test]
fn fault_matrix_recovers_exactly_one_generation() {
    let steps = recorded_steps("journal-matrix-record");
    let kinds = [
        io::ErrorKind::Other,
        io::ErrorKind::StorageFull,
        io::ErrorKind::PermissionDenied,
    ];
    for (index, at) in steps.iter().copied().enumerate() {
        for fault in [Fault::Crash, Fault::Fail(kinds[index % kinds.len()])] {
            let dir = fixture("journal-matrix");
            let result = commit_observed(&dir.path, &changes(), LIMIT, &mut FaultAt { at, fault });
            let after_marker = at == Step::Cleanup;
            match (fault, &result) {
                (Fault::Crash, Err(Failure::Crash)) => {}
                (Fault::Fail(_), Ok(report)) if after_marker => assert!(report.cleanup_pending),
                (Fault::Fail(kind), Err(Failure::Error(JournalError::Io { source, .. }))) => {
                    assert_eq!(source.kind(), kind, "{at:?} {fault:?}");
                }
                other => panic!("{at:?} {fault:?}: 예상 밖 결과 {other:?}"),
            }
            if matches!(fault, Fault::Fail(_)) && !after_marker {
                // 우아한 실패는 그 자리에서 앞 세대로 되돌리고 거래를 남기지 않습니다.
                assert_eq!(snapshot(&dir.path), old_tree(), "{at:?} {fault:?}");
                assert!(journal_names(&dir.path).is_empty(), "{at:?} {fault:?}");
            }
            // 재시작: 복구 뒤 정확히 한 세대.
            let report = recover(&dir.path).unwrap();
            let expected = if after_marker { new_tree() } else { old_tree() };
            assert_eq!(snapshot(&dir.path), expected, "{at:?} {fault:?}");
            assert!(journal_names(&dir.path).is_empty(), "{at:?} {fault:?}");
            for tx in &report.transactions {
                assert!(
                    !matches!(
                        tx.outcome,
                        RecoveryOutcome::Quarantined { .. } | RecoveryOutcome::Unreadable
                    ),
                    "{at:?} {fault:?}: {tx:?}"
                );
            }
        }
    }
    // 복구한 프로젝트에 같은 저장을 다시 하면 새 세대가 됩니다. 복구 뒤 상태는 위에서 단계마다 같다고 확인했습니다.
    let dir = crashed_at("journal-matrix-again", Step::WriteMarker);
    recover(&dir.path).unwrap();
    commit(&dir.path, &changes(), LIMIT).unwrap();
    assert_eq!(snapshot(&dir.path), new_tree());
}

/// commit 중단 뒤 복구가 다시 중단되어도, 마지막 복구는 정확히 한 세대를 만듭니다. commit은 모든 대상을 반영한 뒤
/// marker 직전(모두 되돌림)과 marker 뒤(정리만 남음)에서 중단합니다.
#[test]
fn interrupted_recovery_is_restartable() {
    for (at, expected) in [(Step::WriteMarker, old_tree()), (Step::Cleanup, new_tree())] {
        // 이 commit 중단 지점에서 복구가 밟는 단계.
        let dir = crashed_at("journal-recovery-record", at);
        assert_eq!(
            snapshot(&dir.path),
            new_tree(),
            "{at:?}: 모든 대상을 반영함"
        );
        let mut recorder = Recorder(Vec::new());
        recover_observed(&dir.path, &mut recorder).unwrap();
        assert_eq!(snapshot(&dir.path), expected, "{at:?}");
        assert!(!recorder.0.is_empty());
        assert_distinct(&recorder.0);

        // 복구에서는 중단과 오류가 같은 길(그 자리에서 멈춤)이므로 중단만 주입합니다.
        for step in recorder.0 {
            let dir = crashed_at("journal-recovery", at);
            let interrupted = recover_observed(
                &dir.path,
                &mut FaultAt {
                    at: step,
                    fault: Fault::Crash,
                },
            );
            assert!(interrupted.is_err(), "{at:?} 복구 {step:?}");
            // 복구 도중의 상태는 섞일 수 있습니다. 다음 복구가 같은 hash 판정으로 끝냅니다.
            recover(&dir.path).unwrap();
            assert_eq!(snapshot(&dir.path), expected, "{at:?} 복구 {step:?}");
            assert!(journal_names(&dir.path).is_empty(), "{at:?} 복구 {step:?}");
        }
    }
}

/// 중단 뒤 사용자가 고친 대상은 복구가 덮어쓰지 않습니다.
#[test]
fn recovery_never_overwrites_external_edits() {
    let dir = crashed_at("journal-external", Step::Publish(1));
    std::fs::write(dir.path.join("design/views/home.yaml"), b"user edit\n").unwrap();
    let report = recover(&dir.path).unwrap();
    assert_eq!(
        report.transactions[0].outcome,
        RecoveryOutcome::Quarantined {
            conflicts: vec!["design/views/home.yaml".to_string()]
        }
    );
    let mut expected = old_tree();
    expected.insert("design/views/home.yaml".into(), b"user edit\n".to_vec());
    assert_eq!(snapshot(&dir.path), expected);
}

/// Only a committed save counts, even when every target already shows the new bytes.
#[test]
fn confirmation_waits_for_recovery() {
    for (at, landed) in [(Step::WriteMarker, false), (Step::Cleanup, true)] {
        let dir = crashed_at("journal-confirm", at);
        assert_eq!(snapshot(&dir.path), new_tree(), "{at:?}");
        assert_eq!(
            recover_and_confirm(&dir.path, &changes(), LIMIT).unwrap(),
            landed,
            "{at:?}"
        );
    }
}

/// A quarantined transaction still holds both versions of every file, also of those already rolled back.
#[test]
fn quarantine_keeps_both_versions() {
    let dir = crashed_at("journal-both-versions", Step::WriteMarker);
    std::fs::write(
        dir.path.join("design/components/new/confirm.yaml"),
        b"user edit\n",
    )
    .unwrap();
    recover(&dir.path).unwrap();
    let names = journal_names(&dir.path);
    assert!(names.len() == 1 && names[0].starts_with(QUARANTINE_PREFIX));
    assert_eq!(
        snapshot(&dir.path.join(".stellar/journal").join(&names[0]))
            .into_iter()
            .filter(|(path, _)| path != MANIFEST_FILE)
            .collect::<Tree>(),
        tree(&[
            ("orig/0", "home v1\n"),
            ("orig/1", "button v1\n"),
            ("new/0", "home v2 longer\n"),
            ("new/2", "confirm v2\n"),
        ])
    );
}

/// 반영 도중 다른 대상이 외부에서 바뀌면 이미 반영한 대상을 되돌리고 stale입니다.
#[test]
fn concurrent_external_edit_during_publish_rolls_back() {
    struct EditAt<'a> {
        step: Step,
        path: &'a Path,
        bytes: &'a [u8],
    }
    impl Observer for EditAt<'_> {
        fn before(&mut self, step: Step) -> Result<(), Interrupt> {
            if step == self.step {
                std::fs::create_dir_all(self.path.parent().unwrap()).map_err(Interrupt::Fail)?;
                std::fs::write(self.path, self.bytes).map_err(Interrupt::Fail)?;
            }
            Ok(())
        }
    }
    // 교체·삭제·생성(외부에서 먼저 만듦) 대상 각각.
    for (step, path) in [
        (Step::Publish(0), "design/views/home.yaml"),
        (Step::Publish(1), "design/components/button.yaml"),
        (Step::Publish(2), "design/components/new/confirm.yaml"),
    ] {
        let bytes = b"external\n";
        let dir = fixture("journal-concurrent");
        let target = dir.path.join(path);
        let result = commit_observed(
            &dir.path,
            &changes(),
            LIMIT,
            &mut EditAt {
                step,
                path: &target,
                bytes,
            },
        );
        match result {
            Err(Failure::Error(JournalError::Stale { paths })) => assert_eq!(paths, vec![path]),
            other => panic!("{step:?}: {other:?}"),
        }
        let mut expected = old_tree();
        expected.insert(path.to_string(), bytes.to_vec());
        assert_eq!(snapshot(&dir.path), expected, "{step:?}");
        assert!(journal_names(&dir.path).is_empty(), "{step:?}");
    }
}

#[cfg(unix)]
#[test]
fn symlinked_directories_and_targets_are_refused() {
    let dir = fixture("journal-symlink");
    let outside = TempDir::new("journal-symlink-outside");
    std::fs::write(outside.path.join("victim.yaml"), b"outside\n").unwrap();
    std::os::unix::fs::symlink(&outside.path, dir.path.join("design/linked")).unwrap();
    std::os::unix::fs::symlink(
        outside.path.join("victim.yaml"),
        dir.path.join("design/link.yaml"),
    )
    .unwrap();
    let before = snapshot(&dir.path);
    for change in [
        JournalChange::write("design/linked/new.yaml", b"x".to_vec(), None),
        JournalChange::write(
            "design/linked/victim.yaml",
            b"x".to_vec(),
            Some(h(b"outside\n")),
        ),
        JournalChange::write("design/link.yaml", b"x".to_vec(), Some(h(b"outside\n"))),
        JournalChange::delete("design/link.yaml", h(b"outside\n")),
    ] {
        let mut all = changes();
        all.push(change.clone());
        let error = commit(&dir.path, &all, LIMIT).unwrap_err();
        let JournalError::Io { source, .. } = &error else {
            panic!("{change:?}: {error:?}");
        };
        assert!(Refusal::of(source).is_some(), "{change:?}: {error:?}");
        assert_eq!(snapshot(&dir.path), before, "{change:?}");
    }
    assert_eq!(
        std::fs::read(outside.path.join("victim.yaml")).unwrap(),
        b"outside\n"
    );
    assert_eq!(std::fs::read_dir(&outside.path).unwrap().count(), 1);
}

#[test]
fn tampered_or_partial_journal_entries_are_handled_without_touching_targets() {
    let dir = fixture("journal-tampered");
    commit(&dir.path, &[], LIMIT).unwrap();
    let journal = dir.path.join(".stellar/journal");
    // manifest 전 중단: 버림.
    std::fs::create_dir_all(journal.join("tx-00aa/orig")).unwrap();
    // 끝난 거래 정리 중단: 지움.
    std::fs::create_dir_all(journal.join("trash-00bb/new")).unwrap();
    // 프로젝트 밖을 가리키는 manifest: 대상을 건드리지 않고 보존.
    std::fs::create_dir_all(journal.join("tx-00cc/new")).unwrap();
    let evil = format!(
        "stellar-journal 1\ntx 00cc\nwrite none 0 {} 4 ../outside.yaml\n",
        h(b"evil")
    );
    std::fs::write(journal.join("tx-00cc/manifest"), evil).unwrap();
    std::fs::write(journal.join("tx-00cc/new/0"), b"evil").unwrap();
    std::fs::write(journal.join("tx-00cc/committed"), MARKER).unwrap();
    // 다른 거래 ID를 적은 manifest.
    std::fs::create_dir_all(journal.join("tx-00dd")).unwrap();
    std::fs::write(
        journal.join("tx-00dd/manifest"),
        "stellar-journal 1\ntx 00ee\n",
    )
    .unwrap();
    let report = recover(&dir.path).unwrap();
    let outcomes: Vec<(&str, &RecoveryOutcome)> = report
        .transactions
        .iter()
        .map(|t| (t.id.as_str(), &t.outcome))
        .collect();
    assert_eq!(
        outcomes,
        vec![
            ("00aa", &RecoveryOutcome::Discarded),
            ("00cc", &RecoveryOutcome::Unreadable),
            ("00dd", &RecoveryOutcome::Unreadable),
        ]
    );
    assert_eq!(snapshot(&dir.path), old_tree());
    assert!(!dir.path.parent().unwrap().join("outside.yaml").exists());
    assert_eq!(
        journal_names(&dir.path),
        vec!["quarantine-00cc", "quarantine-00dd"]
    );
}
