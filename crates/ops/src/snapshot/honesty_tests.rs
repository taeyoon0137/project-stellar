//! 열기·검증·조회·비교가 cache 손상과 원본 오류를 정직하게 다루는지 시험합니다(ADR-0152).
//!
//! - 원본이 있는 프로젝트의 cache 손상(pointer·manifest·chunk 누락·chunk 내용)은 원본에서 읽고 경고하며,
//!   `stellar cache rebuild`가 고칩니다(결정 1·2).
//! - cache 없는 깨진 원본은 "문서 0개, 검증 통과"가 아닙니다(결정 3).
//! - 문서 파일 없이 남은 원본 파일은 오류입니다(결정 4).
//! - 중단된 원본 저장은 읽기 전에 복구하고 그 결과를 알립니다(결정 5).

use std::path::{Path, PathBuf};

use stellar_project::document_io::session::read_source;
use stellar_storage::generation::current::current_pointer_path;
use stellar_storage::hash::ContentHash;

use super::text_tests::text_project;
use super::*;
use crate::git_cache::{clean_journal, rebuild, JournalCleanup, Rebuild};
use crate::lock::LockPolicy;
use crate::test_support::TempDir;
use crate::validate::validate_snapshot;

fn cache_files(root: &Path, dir: &str, extension: &str) -> Vec<PathBuf> {
    fn walk(dir: &Path, extension: &str, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, extension, out);
            } else if path.to_string_lossy().ends_with(extension) {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(
        &root.join(".stellar/cache/chunks").join(dir),
        extension,
        &mut out,
    );
    out.sort();
    out
}

/// 원본 문서 레코드(비교 기준).
fn source_records(root: &Path) -> DocumentRecords {
    let files = read_source(root).unwrap().unwrap();
    let mut records = decode_source(&files)
        .unwrap()
        .document
        .to_records()
        .unwrap();
    records.sort_canonical();
    records
}

#[derive(Debug, Clone, Copy)]
enum Damage {
    /// current pointer에 쓰레기 값.
    Pointer,
    /// chunk 파일 하나 삭제.
    MissingChunk,
    /// manifest 끝에 1 byte.
    Manifest,
    /// 가장 큰 chunk 가운데 byte 하나 뒤집기(문서를 읽을 때 드러남).
    FlippedChunk,
    /// chunk 내용 손상 + stamp 삭제(원본에서 읽는 계획에서도 옛 손상 chunk를 이어 쓰지 않아야 함).
    FlippedChunkWithoutStamp,
    /// chunk 내용 손상 + current·manifest·stamp 삭제(같은 hash 자리의 손상 파일 위에 새로 써야 함).
    FlippedChunkWithoutGeneration,
}

fn damage(root: &Path, damage: Damage) {
    match damage {
        Damage::Pointer => std::fs::write(current_pointer_path(root), b"garbage\n").unwrap(),
        Damage::MissingChunk => {
            std::fs::remove_file(&cache_files(root, "objects", ".starchunk")[0]).unwrap()
        }
        Damage::Manifest => {
            let manifest = cache_files(root, "generations", ".starmanifest");
            assert_eq!(manifest.len(), 1);
            let mut bytes = std::fs::read(&manifest[0]).unwrap();
            bytes.push(b'x');
            std::fs::write(&manifest[0], bytes).unwrap();
        }
        Damage::FlippedChunk
        | Damage::FlippedChunkWithoutStamp
        | Damage::FlippedChunkWithoutGeneration => {
            let largest = cache_files(root, "objects", ".starchunk")
                .into_iter()
                .max_by_key(|path| std::fs::metadata(path).unwrap().len())
                .unwrap();
            let mut bytes = std::fs::read(&largest).unwrap();
            let middle = bytes.len() / 2;
            bytes[middle] ^= 0xff;
            std::fs::write(&largest, bytes).unwrap();
            if !matches!(damage, Damage::FlippedChunk) {
                std::fs::remove_file(root.join(".stellar/cache/text-source.stamp")).unwrap();
            }
            if matches!(damage, Damage::FlippedChunkWithoutGeneration) {
                std::fs::remove_file(current_pointer_path(root)).unwrap();
                std::fs::remove_dir_all(root.join(".stellar/cache/chunks/generations")).unwrap();
            }
        }
    }
}

#[test]
fn a_damaged_cache_is_read_from_the_source_and_rebuild_repairs_it() {
    // ADR-0059 결정 3·ADR-0152 결정 1·2: 원본이 있으면 cache 손상은 열기·검증·조회를 막지 않고, rebuild가 고칩니다.
    for kind in [
        Damage::Pointer,
        Damage::MissingChunk,
        Damage::Manifest,
        Damage::FlippedChunk,
        Damage::FlippedChunkWithoutStamp,
        Damage::FlippedChunkWithoutGeneration,
    ] {
        let (_tmp, root, model) = text_project("cache-damage");
        let expected = source_records(&root);
        damage(&root, kind);

        let snapshot = open_snapshot(&root).unwrap_or_else(|e| panic!("{kind:?}: {e}"));
        let records = snapshot
            .document_records(model.document_id())
            .unwrap_or_else(|e| panic!("{kind:?}: {e}"));
        assert_eq!(records, expected, "{kind:?}: 원본과 같은 문서");
        let report = validate_snapshot(&snapshot);
        assert!(report.is_valid(), "{kind:?}: {report:?}");
        // stamp가 없으면 처음부터 원본에서 읽으므로(cache를 보지 않음) 경고할 손상을 만나지 않습니다.
        let warned = report
            .issues
            .iter()
            .any(|issue| issue.code == "cache-damaged" && issue.severity == IssueSeverity::Warning);
        assert_eq!(
            warned,
            !matches!(
                kind,
                Damage::FlippedChunkWithoutStamp | Damage::FlippedChunkWithoutGeneration
            ),
            "{kind:?}: 손상 경고 {:?}",
            report.issues
        );

        let rebuilt = rebuild(&root, &LockPolicy::None).unwrap_or_else(|e| panic!("{kind:?}: {e}"));
        assert!(
            matches!(rebuilt, Rebuild::Rebuilt { .. }),
            "{kind:?}: {rebuilt:?}"
        );
        let repaired = open_snapshot(&root).unwrap();
        assert_eq!(repaired.open_plan(), OpenPlan::Cache, "{kind:?}");
        assert!(
            repaired.issues().is_empty(),
            "{kind:?}: {:?}",
            repaired.issues()
        );
        assert_eq!(
            repaired.document_records(model.document_id()).unwrap(),
            expected,
            "{kind:?}: 다시 만든 cache에서 같은 문서"
        );
        assert!(
            repaired.issues().is_empty(),
            "{kind:?}: chunk를 읽어도 손상 없음"
        );
        assert_eq!(
            rebuild(&root, &LockPolicy::None).unwrap(),
            Rebuild::Fresh,
            "{kind:?}: 검증한 뒤 fresh"
        );
        if !matches!(kind, Damage::MissingChunk) {
            // 손상 파일은 지우지 않고 격리합니다(기술 아키텍처 §22.4).
            assert!(
                stellar_project::cache::quarantine_count(&root) >= 1,
                "{kind:?}: 격리 파일"
            );
        }
    }
}

#[test]
fn a_chunk_project_without_source_still_reports_a_damaged_cache() {
    // 원본 없는 chunk 프로젝트는 cache가 유일한 원본이라 손상을 숨기지 않습니다.
    let tmp = TempDir::new("chunk-damage");
    crate::test_support::scaffold_project(&tmp.path);
    crate::test_support::save_documents(&tmp.path, &[&crate::test_support::large_document(4)]);
    std::fs::write(current_pointer_path(&tmp.path), b"garbage\n").unwrap();
    assert!(matches!(
        open_snapshot(&tmp.path),
        Err(OpenError::Storage(_))
    ));
}

fn break_view(root: &Path) {
    let design = root.join("design");
    let files = stellar_project::document_io::session::read_source_dir(&design).unwrap();
    let view = files
        .keys()
        .find(|path| path.starts_with("pages/"))
        .unwrap();
    let path = design.join(view);
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, format!("{text}garbage: [\n")).unwrap();
}

#[test]
fn a_broken_source_without_cache_is_not_reported_as_an_empty_valid_project() {
    // ADR-0152 결정 3: clone 직후·CI처럼 cache가 없을 때 깨진 원본을 "문서 0개, 검증 통과"로 보지 않습니다.
    let (_tmp, root, _) = text_project("broken-no-cache");
    let (_good_tmp, good, _) = text_project("broken-no-cache-good");
    std::fs::remove_dir_all(root.join(".stellar")).unwrap();
    break_view(&root);

    let snapshot = open_snapshot(&root).unwrap();
    assert!(
        snapshot.documents().is_empty(),
        "cache가 없어 문서 목록은 비어 있음"
    );
    let report = validate_snapshot(&snapshot);
    assert!(!report.is_valid(), "{report:?}");
    assert_eq!(report.error_count(), 1);
    let issue = &report.issues[0];
    assert_eq!(issue.code, "source-unreadable");
    assert_eq!(issue.severity, IssueSeverity::Error);
    assert!(
        issue
            .path
            .as_deref()
            .is_some_and(|p| p.starts_with("design/pages/")),
        "{issue:?}"
    );
    assert!(issue.line.is_some(), "{issue:?}");

    let ci = crate::ci::run_ci(&root).unwrap();
    assert!(!ci.passed());
    assert!(ci.checks[1]
        .findings
        .iter()
        .any(|finding| finding.code == "source-unreadable"));

    let diagnosed = crate::integrity::diagnose_snapshot(&snapshot);
    assert_eq!(diagnosed.documents_checked, 0);
    assert_eq!(diagnosed.issues[0].code, "source-unreadable");
    assert_eq!(
        crate::query::project_structure(&snapshot).issues[0].code,
        "source-unreadable"
    );

    // 비교·병합은 깨진 쪽을 빈 프로젝트로 읽어 문서 전체 삭제를 내지 않습니다.
    let diff = crate::compare::semantic_diff_projects(&good, &root);
    assert!(
        matches!(
            diff,
            Err(crate::compare::CompareError::Source { side: "target", .. })
        ),
        "{diff:?}"
    );
    let merge = crate::compare::semantic_merge_projects(&good, &good, &root);
    assert!(
        matches!(
            merge,
            Err(crate::compare::CompareError::Source { side: "theirs", .. })
        ),
        "{:?}",
        merge.map(|_| ())
    );
}

#[test]
fn an_oversized_source_without_cache_fails_validation() {
    // 원본을 읽는 단계(크기 상한)에서 실패해도 같은 판정입니다.
    let (_tmp, root, _) = text_project("oversized-no-cache");
    std::fs::remove_dir_all(root.join(".stellar")).unwrap();
    let design = root.join("design");
    let limit = stellar_project::yaml::loader::MAX_INPUT_BYTES;
    std::fs::write(
        design.join("pages/huge.stellar.yaml"),
        vec![b'#'; limit + 1],
    )
    .unwrap();
    let report = crate::validate::validate_project(&root).unwrap();
    assert!(!report.is_valid());
    assert_eq!(report.issues[0].code, "source-unreadable");
}

#[test]
fn source_files_without_the_document_file_are_an_error() {
    // ADR-0152 결정 4: 문서 파일만 사라진 원본을 원본 없는 프로젝트로 보지 않습니다.
    let (_tmp, root, model) = text_project("no-document-file");
    std::fs::remove_file(root.join("design/document.stellar.yaml")).unwrap();
    let error = read_source(&root).unwrap_err();
    assert!(
        error.to_string().contains("document.stellar.yaml 없이"),
        "{error}"
    );
    // cache가 있어도 낡은 cache를 원본처럼 읽지 않습니다.
    let snapshot = open_snapshot(&root).unwrap();
    assert!(snapshot.source_diagnostic().is_some());
    assert!(snapshot.document_records(model.document_id()).is_err());
    assert!(!validate_snapshot(&snapshot).is_valid());

    // cache가 없어도 검증 실패입니다.
    std::fs::remove_dir_all(root.join(".stellar")).unwrap();
    assert!(!crate::validate::validate_project(&root).unwrap().is_valid());

    // 컴포넌트·token·기본값 세트 원본만 있는 폴더는 원본 없는 프로젝트입니다(chunk 프로젝트의 컴포넌트 원본).
    let tmp = TempDir::new("library-only");
    for path in [
        "design/components/card-0123456789ab.stellar.yaml",
        "design/tokens/brand.stellar.yaml",
        "design/style-defaults/dense.stellar.yaml",
    ] {
        let path = tmp.path.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "x: 1\n").unwrap();
    }
    assert!(read_source(&tmp.path).unwrap().is_none());
}

/// 거래 항목 하나: (상대 경로, 앞 내용, 새 내용, 지금 디스크 내용).
type LeftEntry<'a> = (&'a str, Vec<u8>, Vec<u8>, Vec<u8>);

/// 저장 journal 거래(`tx-<id>`)를 손으로 남깁니다. `entries`는 (상대 경로, 앞 내용, 새 내용)이고 대상 파일은 `on_disk`
/// 내용으로 둡니다. marker는 쓰지 않습니다(앞 세대로 되돌릴 거래).
fn leave_transaction(root: &Path, id: &str, entries: &[LeftEntry<'_>]) {
    let tx = root.join(format!(".stellar/journal/tx-{id}"));
    std::fs::create_dir_all(tx.join("orig")).unwrap();
    std::fs::create_dir_all(tx.join("new")).unwrap();
    let mut manifest = format!("stellar-journal 1\ntx {id}\n");
    for (index, (path, old, new, on_disk)) in entries.iter().enumerate() {
        std::fs::write(tx.join(format!("orig/{index}")), old).unwrap();
        std::fs::write(tx.join(format!("new/{index}")), new).unwrap();
        manifest.push_str(&format!(
            "write {} {} {} {} {path}\n",
            ContentHash::compute(old),
            old.len(),
            ContentHash::compute(new),
            new.len()
        ));
        std::fs::write(root.join(path), on_disk).unwrap();
    }
    std::fs::write(tx.join("manifest"), manifest).unwrap();
}

#[test]
fn an_interrupted_multi_file_save_is_recovered_before_cli_reads() {
    // ADR-0152 결정 5: 여러 파일 저장이 중간에 멈춘 뒤 CLI·MCP 읽기는 섞인 원본을 읽지 않습니다.
    let (_tmp, root, model) = text_project("interrupted-save");
    let before = open_snapshot(&root).unwrap();
    let revision = before.revision();
    let expected = before.document_records(model.document_id()).unwrap();
    drop(before);
    let design = root.join("design");
    let view = stellar_project::document_io::session::read_source_dir(&design)
        .unwrap()
        .into_keys()
        .find(|path| path.starts_with("pages/"))
        .unwrap();
    let view_path = format!("design/{view}");
    let doc_path = "design/document.stellar.yaml".to_owned();
    let view_old = std::fs::read(root.join(&view_path)).unwrap();
    let doc_old = std::fs::read(root.join(&doc_path)).unwrap();
    // View 파일은 새 내용(이름 바꾸기)을 이미 반영했고 문서 파일은 아직 앞 내용입니다.
    let view_new = String::from_utf8(view_old.clone())
        .unwrap()
        .replacen("display_name: ", "display_name: 반쯤-", 1)
        .into_bytes();
    let doc_new = [doc_old.clone(), b"# new\n".to_vec()].concat();
    leave_transaction(
        &root,
        "0abc",
        &[
            (&view_path, view_old.clone(), view_new.clone(), view_new),
            (&doc_path, doc_old.clone(), doc_new, doc_old.clone()),
        ],
    );

    let snapshot = open_snapshot(&root).unwrap();
    assert_eq!(std::fs::read(root.join(&view_path)).unwrap(), view_old);
    assert!(!root.join(".stellar/journal/tx-0abc").exists());
    assert_eq!(snapshot.revision(), revision, "앞 세대와 같은 revision");
    assert_eq!(
        snapshot.document_records(model.document_id()).unwrap(),
        expected
    );
    let issues = snapshot.issues();
    assert!(
        issues
            .iter()
            .any(|issue| issue.code == "save-recovered" && issue.severity == IssueSeverity::Info),
        "{issues:?}"
    );
}

#[test]
fn a_recovery_is_reported_even_when_the_source_cannot_be_read() {
    // 복구가 원본을 바꾼 바로 그 읽기에서 원본을 읽을 수 없어도 복구 결과를 버리지 않습니다.
    let (_tmp, root, _) = text_project("recovered-unreadable");
    let doc_path = "design/document.stellar.yaml";
    let old = std::fs::read(root.join(doc_path)).unwrap();
    let new = [old.clone(), b"# new\n".to_vec()].concat();
    let edited = [old.clone(), b"# hand edit\n".to_vec()].concat();
    leave_transaction(&root, "0bad", &[(doc_path, old, new, edited)]);
    let limit = stellar_project::yaml::loader::MAX_INPUT_BYTES;
    std::fs::write(
        root.join("design/pages/huge.stellar.yaml"),
        vec![b'#'; limit + 1],
    )
    .unwrap();
    let snapshot = open_snapshot(&root).unwrap();
    let codes: Vec<&str> = snapshot.issues().iter().map(|issue| issue.code).collect();
    assert!(codes.contains(&"source-unreadable"), "{codes:?}");
    assert!(codes.contains(&"save-quarantined"), "{codes:?}");
}

#[test]
fn a_quarantined_recovery_is_reported_and_the_user_can_clean_it_up() {
    // ADR-0152 결정 5: 판정하지 못한 대상은 건드리지 않고 경고하며, 사용자가 확인한 뒤 지웁니다.
    let (_tmp, root, _) = text_project("quarantined-save");
    let doc_path = "design/document.stellar.yaml";
    let old = std::fs::read(root.join(doc_path)).unwrap();
    let new = [old.clone(), b"# new\n".to_vec()].concat();
    let edited = [old.clone(), b"# hand edit\n".to_vec()].concat();
    leave_transaction(&root, "0def", &[(doc_path, old, new, edited.clone())]);

    let snapshot = open_snapshot(&root).unwrap();
    assert_eq!(
        std::fs::read(root.join(doc_path)).unwrap(),
        edited,
        "외부 편집은 그대로"
    );
    let issue = snapshot
        .issues()
        .into_iter()
        .find(|issue| issue.code == "save-quarantined")
        .expect("보존 경고");
    assert_eq!(issue.severity, IssueSeverity::Warning);
    assert_eq!(
        issue.path.as_deref(),
        Some(".stellar/journal/quarantine-0def")
    );

    let listed = clean_journal(&root, &JournalCleanup::List).unwrap();
    assert_eq!(listed.quarantined, ["0def"]);
    assert!(listed.removed.is_empty());
    assert!(clean_journal(&root, &JournalCleanup::Remove(vec!["ffff".into()])).is_err());
    let removed = clean_journal(&root, &JournalCleanup::Remove(vec!["0def".into()])).unwrap();
    assert_eq!(removed.removed, ["0def"]);
    assert!(!root.join(".stellar/journal/quarantine-0def").exists());
    assert!(clean_journal(&root, &JournalCleanup::List)
        .unwrap()
        .quarantined
        .is_empty());
}
