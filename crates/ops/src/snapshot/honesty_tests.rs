//! 열기·검증·조회·비교가 cache 손상과 원본 오류를 정직하게 다루는지 시험합니다(ADR-0152).
//!
//! - 원본이 있는 프로젝트의 cache 손상(pointer·manifest·chunk 누락·chunk 내용·chunk kind 필드)은 원본에서 읽고
//!   경고하며, `stellar cache rebuild`가 고칩니다(결정 1·2).
//! - cache가 원본보다 앞선(원본에 없는 편집이 cache에만 있는) 프로젝트의 손상은 원본으로 덮거나 섞지 않습니다. 원본에서
//!   같은 주소로 만들 수 있는 손상만 고치고, 아니면 `--discard-cache-edits`를 고를 때까지 쓰지 않습니다(결정 1·2).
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
use crate::test_support::{leave_journal_transaction as leave_transaction, TempDir};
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
    /// 가장 큰 chunk header의 kind 필드(offset 12) byte 하나 뒤집기. payload hash가 kind를 덮지 않아 "같은 payload의
    /// 다른 kind인 온전한 chunk"처럼 읽힙니다.
    KindFlippedChunk,
    /// kind 필드 손상 + stamp 삭제(원본에서 읽는 계획).
    KindFlippedChunkWithoutStamp,
}

/// chunk header의 kind 필드 첫 byte 위치(magic 8 + format version 4).
const KIND_OFFSET: usize = 12;

fn largest_chunk(root: &Path) -> PathBuf {
    cache_files(root, "objects", ".starchunk")
        .into_iter()
        .max_by_key(|path| std::fs::metadata(path).unwrap().len())
        .unwrap()
}

fn flip_byte(path: &Path, offset: Option<usize>) {
    let mut bytes = std::fs::read(path).unwrap();
    let at = offset.unwrap_or(bytes.len() / 2);
    bytes[at] ^= 0xff;
    std::fs::write(path, bytes).unwrap();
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
        Damage::KindFlippedChunk | Damage::KindFlippedChunkWithoutStamp => {
            flip_byte(&largest_chunk(root), Some(KIND_OFFSET));
            if matches!(damage, Damage::KindFlippedChunkWithoutStamp) {
                std::fs::remove_file(root.join(".stellar/cache/text-source.stamp")).unwrap();
            }
        }
        Damage::FlippedChunk
        | Damage::FlippedChunkWithoutStamp
        | Damage::FlippedChunkWithoutGeneration => {
            flip_byte(&largest_chunk(root), None);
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
        Damage::KindFlippedChunk,
        Damage::KindFlippedChunkWithoutStamp,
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
                Damage::FlippedChunkWithoutStamp
                    | Damage::FlippedChunkWithoutGeneration
                    | Damage::KindFlippedChunkWithoutStamp
            ),
            "{kind:?}: 손상 경고 {:?}",
            report.issues
        );

        if warned {
            // 경고는 실제로 cache를 고치는 길만 말합니다(CLI·MCP 쓰기는 손상된 cache를 고치지 않음).
            let message = &report
                .issues
                .iter()
                .find(|issue| issue.code == "cache-damaged")
                .unwrap()
                .message;
            assert!(
                message.contains("stellar cache rebuild") && !message.contains("다음 저장"),
                "{kind:?}: {message}"
            );
        }

        // kind 필드 손상도 rebuild가 매번 실패하지 않고 격리한 뒤 고칩니다(두 번 불러도 같은 결과).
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

/// 사용자 기본값 세트 `brand`를 만들어 활성 세트로 고릅니다(원본 파일 집합 밖이라 열기 계획은 그대로).
fn select_user_style_set(root: &Path) {
    let sets = root.join("design/style-defaults");
    std::fs::create_dir_all(&sets).unwrap();
    std::fs::write(
        sets.join("brand.stellar.yaml"),
        "extends: react-native\nrow-gap: 4px\n",
    )
    .unwrap();
    stellar_project::manifest_style_defaults::set_active(root, "brand").unwrap();
}

/// 문서 모델의 기본값 세트 거울이 snapshot이 열 때 읽은 사용자 세트로 풀리는지 확인합니다.
fn assert_user_style_set(snapshot: &ProjectSnapshot, model: &DocumentModel, label: &str) {
    let opened = snapshot.model_style_defaults();
    assert_eq!(model.style_defaults(), "brand", "{label}");
    let set = model
        .style_set()
        .unwrap_or_else(|e| panic!("{label}: 사용자 세트를 풀지 못함: {e}"));
    assert_eq!(
        Some(set),
        opened.set().ok(),
        "{label}: 열 때 읽은 세트와 같음"
    );
}

#[test]
fn a_document_read_from_the_source_after_cache_damage_keeps_the_user_style_set() {
    // ADR-0152 결정 1·ADR-0154 결정 2: cache 손상으로 원본에서 대신 읽은 문서도 다른 읽기와 같이 열 때 읽은 사용자
    // 기본값 세트를 모델 거울로 받습니다. 이름만 넣으면 모델이 사용자 세트를 몰라 layout·배치 판정이 세트 오류가 됩니다.
    let (_tmp, root, model) = text_project("cache-damage-style-set");
    select_user_style_set(&root);
    let snapshot = open_snapshot(&root).unwrap();
    assert_eq!(snapshot.open_plan(), OpenPlan::Cache);
    assert_user_style_set(
        &snapshot,
        &snapshot.document_model(model.document_id()).unwrap(),
        "온전한 cache",
    );

    damage(&root, Damage::FlippedChunk);
    let snapshot = open_snapshot(&root).unwrap();
    assert_eq!(snapshot.open_plan(), OpenPlan::Cache);
    let read = snapshot.document_model(model.document_id()).unwrap();
    assert!(
        snapshot
            .issues()
            .iter()
            .any(|issue| issue.code == "cache-damaged"),
        "원본으로 대신 읽음: {:?}",
        snapshot.issues()
    );
    assert_user_style_set(&snapshot, &read, "원본으로 대신 읽은 문서");
}

/// 둘째 root 문서(첫 문서 fixture와 id가 겹치지 않음).
fn second_document() -> DocumentModel {
    let id = |n: u64| StableId::new_v7(2_000_000_000_000 + n, 0x0456, n);
    stellar_document::context::fixtures::SceneBuilder::new(id(1), id(2), id(3), id(10))
        .frame(id(11), id(10))
        .frame(id(12), id(10))
        .build()
}

fn copy_model(model: &DocumentModel) -> DocumentModel {
    let (mut copy, _) = DocumentModel::from_records(model.to_records().unwrap()).unwrap();
    copy.replace_context(model.context().live(model));
    copy
}

/// root 문서가 둘인 텍스트 원본 프로젝트와 원본에서 만든 cache(Cache 짝).
fn two_root_project(tag: &str) -> (TempDir, PathBuf, DocumentModel, DocumentModel) {
    let tmp = TempDir::new(tag);
    let root = tmp.path.join("project");
    crate::test_support::scaffold_project(&root);
    let (first, second) = (crate::test_support::large_document(12), second_document());
    let mut files = stellar_project::document_io::source_v4::project::encode(
        &SourceLibrary::default().join(copy_model(&first)),
    )
    .unwrap()
    .files;
    files.extend(
        stellar_project::document_io::source_v4::documents::encode(
            first.document_id(),
            &[copy_model(&second)],
        )
        .unwrap(),
    );
    stellar_project::document_io::session::commit_files(&root, &SourceBase::default(), &files)
        .unwrap();
    assert!(matches!(
        rebuild(&root, &LockPolicy::None).unwrap(),
        Rebuild::Rebuilt { .. }
    ));
    assert_eq!(observe(&root).unwrap().plan, OpenPlan::Cache);
    (tmp, root, first, second)
}

/// 첫 문서의 node 하나의 이름을 바꾼 generation을 cache에만 씁니다. 원본과 stamp는 그대로라 cache가 원본보다 앞섭니다
/// (Forward). CLI·MCP 쓰기는 원본이 있으면 root 문서 수와 관계없이 원본에 쓰므로(ADR-0151 결정 2) 이 상태를 만들지
/// 않습니다. 원본을 쓰지 않는 writer(원본 이전 판의 앱·CLI, 원본 쓰기 전에 멈춘 저장 등)가 남긴 앞선 cache를 cache
/// 쓰기로 직접 만듭니다.
fn edit_first_in_cache_only(root: &Path, first: &DocumentModel, name: &str) -> StableId {
    let node = first
        .to_records()
        .unwrap()
        .nodes
        .iter()
        .find(|node| node.parent.is_some())
        .unwrap()
        .id;
    let snapshot = open_snapshot(root).unwrap();
    let documents: Vec<DocumentModel> = snapshot
        .documents()
        .iter()
        .map(|definition| {
            let model = snapshot.document_model(definition.id).unwrap();
            if definition.id != first.document_id() {
                return model;
            }
            let mut records = model.to_records().unwrap();
            records
                .nodes
                .iter_mut()
                .find(|record| record.id == node)
                .unwrap()
                .display_name = name.into();
            let (mut edited, _) = DocumentModel::from_records(records).unwrap();
            edited.replace_context(model.context().live(&model));
            edited
        })
        .collect();
    let documents: Vec<&DocumentModel> = documents.iter().collect();
    crate::test_support::save_documents(root, &documents);
    assert_eq!(observe(root).unwrap().plan, OpenPlan::Forward);
    node
}

fn display_name(snapshot: &ProjectSnapshot, document: StableId, node: StableId) -> String {
    snapshot
        .document_records(document)
        .unwrap()
        .nodes
        .into_iter()
        .find(|record| record.id == node)
        .unwrap()
        .display_name
}

/// current generation의 chunk 파일 가운데 원본 직렬화에 같은 주소가 있는지(`reproducible`)로 고른 가장 큰 파일. `avoid`에
/// 든 payload hash는 고르지 않습니다.
fn pick_chunk(root: &Path, reproducible: bool, avoid: &[ContentHash]) -> PathBuf {
    let source =
        stellar_project::cache::SourceChunks::from_source(&read_source(root).unwrap().unwrap())
            .unwrap();
    let loaded = stellar_storage::generation::loader::load_current_generation(
        root,
        crate::test_support::project_id(),
    )
    .unwrap();
    loaded
        .manifest
        .chunk_pointers
        .iter()
        .filter(|pointer| {
            source
                .payload(&pointer.content_hash, pointer.kind)
                .is_some()
                == reproducible
                && !avoid.contains(&pointer.content_hash)
        })
        .map(|pointer| {
            root.join(
                stellar_storage::chunk::path::ChunkObjectPath::for_hash(&pointer.content_hash)
                    .to_relative_path(),
            )
        })
        .max_by_key(|path| std::fs::metadata(path).unwrap().len())
        .expect("고를 chunk")
}

/// 문서의 chunk payload hash.
fn document_hashes(model: &DocumentModel) -> Vec<ContentHash> {
    stellar_project::document_io::serialize::serialize_document(model)
        .unwrap()
        .chunks()
        .iter()
        .map(|chunk| ContentHash::compute(&chunk.payload))
        .collect()
}

#[test]
fn a_forward_cache_with_a_damaged_other_document_keeps_cache_only_edits() {
    // 반박 검토 재현: root 문서 둘, CLI 편집(cache에만 씀), 다른 문서의 chunk 손상, rebuild. 고치기 전 rebuild는 원본에서
    // cache를 다시 만들어 첫 문서의 편집을 조용히 지웠습니다.
    let (_tmp, root, first, second) = two_root_project("forward-repair");
    let node = edit_first_in_cache_only(&root, &first, "앞선 편집");
    let current = stellar_storage::generation::current::read_current_pointer(&root).unwrap();
    // 둘째 문서만 쓰는 chunk(원본에서 같은 내용을 만들 수 있음)를 손상시킵니다.
    let damaged = pick_chunk(&root, true, &document_hashes(&first));
    flip_byte(&damaged, None);

    // 읽기: 첫 문서는 cache의 편집 그대로, 둘째 문서는 손상 chunk만 원본의 같은 주소 chunk로 대신 읽어 원본과 같습니다.
    let snapshot = open_snapshot(&root).unwrap();
    assert_eq!(snapshot.open_plan(), OpenPlan::Forward);
    assert_eq!(
        display_name(&snapshot, first.document_id(), node),
        "앞선 편집"
    );
    let mut expected = second.to_records().unwrap();
    expected.sort_canonical();
    assert_eq!(
        snapshot.document_records(second.document_id()).unwrap(),
        expected
    );
    let report = validate_snapshot(&snapshot);
    assert!(report.is_valid(), "{report:?}");
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.code == "cache-damaged" && issue.message.contains("그 편집은")),
        "{:?}",
        report.issues
    );

    // rebuild: 새 generation을 쓰지 않고 손상 chunk만 다시 써서 cache에만 있는 편집과 stamp(Forward)를 지킵니다.
    let repaired = rebuild(&root, &LockPolicy::None).unwrap();
    assert!(
        matches!(repaired, Rebuild::Repaired { chunks: 1, manifest, .. } if manifest == current),
        "{repaired:?}"
    );
    assert_eq!(
        stellar_storage::generation::current::read_current_pointer(&root).unwrap(),
        current
    );
    assert_eq!(observe(&root).unwrap().plan, OpenPlan::Forward);
    assert!(
        stellar_project::cache::quarantine_count(&root) >= 1,
        "손상 파일 격리"
    );
    let reopened = open_snapshot(&root).unwrap();
    assert_eq!(
        display_name(&reopened, first.document_id(), node),
        "앞선 편집"
    );
    assert_eq!(
        reopened.document_records(second.document_id()).unwrap(),
        expected
    );
    assert!(reopened.issues().is_empty(), "{:?}", reopened.issues());
    assert_eq!(rebuild(&root, &LockPolicy::None).unwrap(), Rebuild::Fresh);
}

#[test]
fn a_forward_document_read_with_source_chunks_keeps_the_user_style_set() {
    // 앞선 cache의 손상 chunk만 원본 chunk로 대신 읽은 문서도 열 때 읽은 사용자 기본값 세트를 모델 거울로 받습니다
    // (ADR-0152 결정 1·ADR-0154 결정 2).
    let (_tmp, root, first, second) = two_root_project("forward-style-set");
    select_user_style_set(&root);
    edit_first_in_cache_only(&root, &first, "앞선 편집");
    let damaged = pick_chunk(&root, true, &document_hashes(&first));
    flip_byte(&damaged, None);

    let snapshot = open_snapshot(&root).unwrap();
    assert_eq!(snapshot.open_plan(), OpenPlan::Forward);
    let read = snapshot.document_model(second.document_id()).unwrap();
    assert!(
        snapshot
            .issues()
            .iter()
            .any(|issue| issue.code == "cache-damaged"),
        "손상 chunk를 원본 chunk로 대신 읽음: {:?}",
        snapshot.issues()
    );
    assert_user_style_set(&snapshot, &read, "원본 chunk로 대신 읽은 문서");
}

#[test]
fn a_forward_cache_with_unreproducible_damage_is_not_replaced_without_consent() {
    // cache에만 있는 편집을 담은 chunk가 손상되면 원본으로 똑같이 만들 수 없습니다. 원본의 옛 내용으로 읽거나 덮지 않고,
    // `--discard-cache-edits`를 고를 때만 원본에서 다시 만듭니다.
    let (_tmp, root, first, _) = two_root_project("forward-refuse");
    let node = edit_first_in_cache_only(&root, &first, "앞선 편집");
    let original = display_name(&open_snapshot(&root).unwrap(), first.document_id(), node);
    assert_eq!(original, "앞선 편집");
    let current = stellar_storage::generation::current::read_current_pointer(&root).unwrap();
    let damaged = pick_chunk(&root, false, &[]);
    flip_byte(&damaged, None);
    let damaged_bytes = std::fs::read(&damaged).unwrap();

    let snapshot = open_snapshot(&root).unwrap();
    let error = snapshot.document_records(first.document_id()).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("원본의 옛 내용으로 대신 읽지 않았습니다"),
        "{error}"
    );
    assert!(!validate_snapshot(&snapshot).is_valid());

    let refused = rebuild(&root, &LockPolicy::None).unwrap_err();
    assert!(
        matches!(
            refused,
            crate::git_cache::CacheCommandError::Cache(
                stellar_project::cache::CacheError::CacheAhead(_)
            )
        ),
        "{refused}"
    );
    assert!(
        refused.to_string().contains("--discard-cache-edits"),
        "{refused}"
    );
    // 아무것도 쓰지 않았습니다.
    assert_eq!(
        stellar_storage::generation::current::read_current_pointer(&root).unwrap(),
        current
    );
    assert_eq!(std::fs::read(&damaged).unwrap(), damaged_bytes);
    assert_eq!(stellar_project::cache::quarantine_count(&root), 0);

    // 사용자가 고르면 원본에서 다시 만들고, cache에만 있던 편집은 사라집니다.
    let rebuilt = crate::git_cache::rebuild_with(
        &root,
        &LockPolicy::None,
        stellar_project::cache::CacheEdits::Discard,
    )
    .unwrap();
    assert!(matches!(rebuilt, Rebuild::Rebuilt { .. }), "{rebuilt:?}");
    assert_eq!(observe(&root).unwrap().plan, OpenPlan::Cache);
    let reopened = open_snapshot(&root).unwrap();
    assert_ne!(
        display_name(&reopened, first.document_id(), node),
        "앞선 편집"
    );
}

#[test]
fn a_forward_cache_with_a_damaged_manifest_does_not_open_from_the_source() {
    // manifest가 손상되면 cache에만 있는 편집을 읽을 수 없습니다. 원본의 옛 상태를 최신처럼 열지 않습니다.
    let (_tmp, root, first, _) = two_root_project("forward-manifest");
    edit_first_in_cache_only(&root, &first, "앞선 편집");
    let current = stellar_storage::generation::current::read_current_pointer(&root).unwrap();
    let manifest = root.join(".stellar/cache/chunks/generations").join(format!(
        "{}.starmanifest",
        current.to_string().replace(':', "-")
    ));
    let mut bytes = std::fs::read(&manifest).unwrap();
    bytes.push(b'x');
    std::fs::write(&manifest, bytes).unwrap();
    assert!(matches!(
        open_snapshot(&root),
        Err(OpenError::CacheAhead(_))
    ));
    assert!(matches!(
        rebuild(&root, &LockPolicy::None),
        Err(crate::git_cache::CacheCommandError::Cache(
            stellar_project::cache::CacheError::CacheAhead(_)
        ))
    ));
    let status = crate::git_cache::status(&root).unwrap();
    assert!(status.cache_damage.is_some(), "{status:?}");
}

/// current generation 번호.
fn current_generation(root: &Path) -> u64 {
    stellar_storage::generation::loader::load_current_generation(
        root,
        crate::test_support::project_id(),
    )
    .unwrap()
    .manifest
    .generation
}

#[test]
fn a_forward_cache_with_an_unreadable_pointer_is_not_read_from_the_source_and_rebuild_restores_it()
{
    // 반박 검토 재현: CLI 편집이 cache에만 있는데 current pointer가 손상되면, 고치기 전에는 원본(옛 내용)을 최신처럼 읽고
    // `stellar cache rebuild`가 원본에서 cache를 다시 만들어 그 편집을 조용히 지웠습니다. stamp는 온전해 원본이 stamp와
    // 같고, stamp보다 새 generation이 남아 있으므로 cache가 앞선 것입니다.
    let (_tmp, root, first, _) = two_root_project("forward-pointer");
    let node = edit_first_in_cache_only(&root, &first, "앞선 편집");
    let ahead = stellar_storage::generation::current::read_current_pointer(&root).unwrap();
    std::fs::write(current_pointer_path(&root), b"garbage\n").unwrap();

    let observed = observe(&root).unwrap();
    assert_eq!(observed.plan, OpenPlan::Forward);
    assert_eq!(observed.current, None);
    assert!(
        observed
            .cache_damage
            .as_deref()
            .is_some_and(|reason| reason.contains("cache에만 있는")),
        "{observed:?}"
    );
    let Err(OpenError::CacheAhead(reason)) = open_snapshot(&root) else {
        panic!("원본으로 대신 열지 않음");
    };
    assert!(reason.contains("current pointer"), "{reason}");
    assert_eq!(crate::git_cache::status(&root).unwrap().plan, "forward");

    // rebuild: 원본으로 덮지 않고 pointer를 그 편집을 담은 generation으로 되돌립니다(stamp는 그대로라 Forward).
    let restored = rebuild(&root, &LockPolicy::None).unwrap();
    assert!(
        matches!(restored, Rebuild::Restored { manifest, chunks: 0, .. } if manifest == ahead),
        "{restored:?}"
    );
    assert_eq!(
        stellar_storage::generation::current::read_current_pointer(&root).unwrap(),
        ahead
    );
    assert!(
        stellar_project::cache::quarantine_count(&root) >= 1,
        "읽을 수 없던 pointer 격리"
    );
    let reopened = open_snapshot(&root).unwrap();
    assert_eq!(reopened.open_plan(), OpenPlan::Forward);
    assert_eq!(
        display_name(&reopened, first.document_id(), node),
        "앞선 편집"
    );
    assert!(reopened.issues().is_empty(), "{:?}", reopened.issues());
    assert_eq!(rebuild(&root, &LockPolicy::None).unwrap(), Rebuild::Fresh);
}

#[test]
fn an_unreadable_pointer_over_an_unrepairable_edit_is_kept_until_the_user_discards_it() {
    // pointer 뒤의 앞선 generation도 원본으로 고칠 수 없게 손상되면(편집을 담은 chunk) 되돌리지도 원본으로 덮지도 않습니다.
    // `--discard-cache-edits`로 원본에서 다시 만들 때는 남은 manifest보다 큰 번호를 씁니다. 번호 1로 쓰면 버린 편집의
    // generation이 stamp보다 새 것처럼 남아, 다음 pointer 손상 때 앞선 cache로 잘못 보입니다.
    let (_tmp, root, first, _) = two_root_project("forward-pointer-discard");
    let node = edit_first_in_cache_only(&root, &first, "앞선 편집");
    let ahead_generation = current_generation(&root);
    let damaged = pick_chunk(&root, false, &[]);
    flip_byte(&damaged, None);
    let damaged_bytes = std::fs::read(&damaged).unwrap();
    std::fs::write(current_pointer_path(&root), b"garbage\n").unwrap();

    let refused = rebuild(&root, &LockPolicy::None).unwrap_err();
    assert!(
        refused.to_string().contains("고칠 수 없습니다"),
        "{refused}"
    );
    assert_eq!(std::fs::read(&damaged).unwrap(), damaged_bytes);
    assert_eq!(
        std::fs::read(current_pointer_path(&root)).unwrap(),
        b"garbage\n"
    );
    assert_eq!(stellar_project::cache::quarantine_count(&root), 0);

    let rebuilt = crate::git_cache::rebuild_with(
        &root,
        &LockPolicy::None,
        stellar_project::cache::CacheEdits::Discard,
    )
    .unwrap();
    let Rebuild::Rebuilt { generation, .. } = rebuilt else {
        panic!("{rebuilt:?}");
    };
    assert!(
        generation > ahead_generation,
        "{generation} > {ahead_generation}"
    );
    assert_eq!(observe(&root).unwrap().plan, OpenPlan::Cache);
    assert_ne!(
        display_name(&open_snapshot(&root).unwrap(), first.document_id(), node),
        "앞선 편집"
    );

    // 다시 pointer가 손상돼도 버린 편집은 stamp보다 옛 번호라 원본에서 읽습니다.
    std::fs::write(current_pointer_path(&root), b"garbage\n").unwrap();
    assert_eq!(observe(&root).unwrap().plan, OpenPlan::FromText);
}

#[test]
fn an_unreadable_pointer_over_two_newest_generations_is_not_guessed() {
    // stamp보다 새 generation 가운데 가장 새 번호의 manifest가 둘이면 어느 것이 current였는지 정할 수 없습니다. 원본으로
    // 덮지도 고르지도 않고, 아무것도 쓰지 않습니다.
    let (_tmp, root, first, _) = two_root_project("forward-pointer-tie");
    edit_first_in_cache_only(&root, &first, "첫 편집");
    let stamp = stellar_project::document_io::session::read_stamp(&root).unwrap();
    stellar_storage::generation::current::write_current_pointer(&root, &stamp.manifest).unwrap();
    edit_first_in_cache_only(&root, &first, "둘째 편집");
    std::fs::write(current_pointer_path(&root), b"garbage\n").unwrap();
    assert_eq!(observe(&root).unwrap().plan, OpenPlan::Forward);

    let refused = rebuild(&root, &LockPolicy::None).unwrap_err();
    assert!(
        matches!(
            refused,
            crate::git_cache::CacheCommandError::Cache(
                stellar_project::cache::CacheError::CacheAhead(_)
            )
        ),
        "{refused}"
    );
    assert!(
        refused.to_string().contains("정할 수 없습니다"),
        "{refused}"
    );
    assert_eq!(
        std::fs::read(current_pointer_path(&root)).unwrap(),
        b"garbage\n"
    );
    assert_eq!(stellar_project::cache::quarantine_count(&root), 0);
}

#[test]
fn a_write_without_a_current_pointer_numbers_past_leftover_generations() {
    // 겹침 검증 재현: current pointer가 없고 옛 manifest가 남은 상태에서 CLI·MCP 쓰기가 원본에서 cache를 다시 만들며 번호
    // 1을 썼습니다. 다음 pointer 손상 때 남은 옛 manifest가 새 stamp보다 번호가 커서 cache에만 있는 편집으로 보였고,
    // `stellar cache rebuild`가 pointer를 그 옛 generation으로 되돌려 다음 쓰기가 원본에 저장한 편집을 되돌렸습니다.
    // base 없이 쓰는 저장도 남은 manifest보다 큰 번호를 씁니다(ADR-0152 결정 1).
    let (tmp, root, model) = text_project("leftover-numbering");
    let document = model.document_id();
    let mut nodes = model
        .to_records()
        .unwrap()
        .nodes
        .into_iter()
        .filter(|node| node.parent.is_some())
        .map(|node| node.id);
    let (node, other) = (nodes.next().unwrap(), nodes.next().unwrap());
    let locks = LockPolicy::Required {
        dir: tmp.path.join("locks"),
    };
    let rename = |node: StableId, name: &str| {
        let snapshot = open_snapshot(&root).unwrap();
        crate::apply::apply(
            &root,
            &crate::apply::ApplyRequest {
                base_revision: snapshot.revision(),
                document,
                commands: vec![crate::apply::CommandInput::Rename {
                    node,
                    name: name.into(),
                }],
            },
            crate::apply::ApplyMode::Write,
            &locks,
        )
        .unwrap();
    };
    rename(node, "둘째");
    rename(node, "셋째");
    let leftover = current_generation(&root);
    std::fs::remove_file(current_pointer_path(&root)).unwrap();
    assert_eq!(observe(&root).unwrap().plan, OpenPlan::FromText);

    rename(node, "pointer 없이 저장");
    let written = current_generation(&root);
    assert!(written > leftover, "{written} > {leftover}");
    let stamp = stellar_project::document_io::session::read_stamp(&root).unwrap();
    assert_eq!(
        stamp.manifest,
        stellar_storage::generation::current::read_current_pointer(&root).unwrap()
    );

    // pointer가 손상돼도 남은 옛 manifest는 stamp보다 옛 번호라 앞선 cache로 보지 않고, 고치기는 원본에서 다시 만듭니다.
    std::fs::write(current_pointer_path(&root), b"garbage\n").unwrap();
    assert_eq!(observe(&root).unwrap().plan, OpenPlan::FromText);
    assert!(
        matches!(
            rebuild(&root, &LockPolicy::None).unwrap(),
            Rebuild::Rebuilt { .. }
        ),
        "옛 generation으로 되돌리지 않음"
    );
    rename(other, "다른 node");
    let name = |records: DocumentRecords, id: StableId| {
        records
            .nodes
            .into_iter()
            .find(|record| record.id == id)
            .unwrap()
            .display_name
    };
    assert_eq!(name(source_records(&root), node), "pointer 없이 저장");
    assert_eq!(name(source_records(&root), other), "다른 node");
    assert_eq!(
        display_name(&open_snapshot(&root).unwrap(), document, node),
        "pointer 없이 저장"
    );
}

#[test]
fn a_write_over_an_unreadable_pointer_says_how_to_repair_it() {
    let (tmp, root, model) = text_project("pointer-write");
    std::fs::write(
        current_pointer_path(&root),
        b"garbage
",
    )
    .unwrap();
    let snapshot = open_snapshot(&root).unwrap();
    let node = model
        .to_records()
        .unwrap()
        .nodes
        .iter()
        .find(|node| node.parent.is_some())
        .unwrap()
        .id;
    let error = crate::apply::apply(
        &root,
        &crate::apply::ApplyRequest {
            base_revision: snapshot.revision(),
            document: model.document_id(),
            commands: vec![crate::apply::CommandInput::Rename {
                node,
                name: "x".into(),
            }],
        },
        crate::apply::ApplyMode::Write,
        &LockPolicy::Required {
            dir: tmp.path.join("locks"),
        },
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("stellar cache rebuild"),
        "{error}"
    );
}

#[test]
fn cache_status_reports_a_damaged_manifest() {
    let (_tmp, root, _) = text_project("status-manifest");
    assert_eq!(crate::git_cache::status(&root).unwrap().cache_damage, None);
    damage(&root, Damage::Manifest);
    let status = crate::git_cache::status(&root).unwrap();
    assert!(status.cache_damage.is_some(), "{status:?}");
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

    // AppleDouble 파일(exFAT 같은 볼륨에 macOS가 만드는 `._<이름>`)은 원본 목록처럼 문서 원본으로 보지 않습니다(ADR-0149
    // 결정 7). 이름만 `._`로 시작하는 보통 파일은 문서 원본입니다.
    let apple_double = tmp
        .path
        .join("design/pages/page-0123456789ab/._view-0123456789ab.stellar.yaml");
    std::fs::create_dir_all(apple_double.parent().unwrap()).unwrap();
    std::fs::write(&apple_double, [0x00, 0x05, 0x16, 0x07, 0x00, 0x02]).unwrap();
    assert!(read_source(&tmp.path).unwrap().is_none());
    std::fs::write(&apple_double, "format: x\n").unwrap();
    assert!(read_source(&tmp.path)
        .unwrap_err()
        .to_string()
        .contains("._view-0123456789ab.stellar.yaml"));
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

/// 원본이 깨졌고 cache가 남아 있어도 cache가 없을 때와 같은 판정·같은 내용입니다(ADR-0152 개정): 개요(문서·chunk)는
/// 비고, 오류는 source-unreadable 하나입니다. 고치기 전에는 낡은 cache의 문서 개요를 원본 revision과 함께 냈고, 같은 원본
/// 오류를 감싼 document-load를 문서마다 더 셌습니다.
#[test]
fn a_broken_source_with_a_cache_counts_and_outlines_like_no_cache() {
    let (_tmp, root, _) = text_project("broken-with-cache");
    break_view(&root);
    let snapshot = open_snapshot(&root).unwrap();
    assert!(
        !snapshot.documents().is_empty(),
        "문서 읽기용 목록은 cache의 것"
    );
    let report = validate_snapshot(&snapshot);
    assert_eq!(report.error_count(), 1, "{report:?}");
    assert!(report.documents.is_empty(), "{report:?}");
    let structure = crate::query::project_structure(&snapshot);
    assert!(structure.documents.is_empty());
    assert!(structure.chunk_kinds.is_empty());
    assert_eq!(structure.issues[0].code, "source-unreadable");
}

/// 원본에서 읽는 snapshot(FromText)의 chunk 개수는 원본을 직렬화한 값입니다. cache가 없어도 비지 않고, 원본보다 뒤처진
/// cache의 값을 내지 않습니다(ADR-0152 개정).
#[test]
fn chunk_counts_of_a_snapshot_read_from_the_source_come_from_the_source() {
    let (_tmp, root, _) = text_project("chunks-from-text");
    let cached = crate::query::project_structure(&open_snapshot(&root).unwrap()).chunk_kinds;
    assert!(!cached.is_empty());
    std::fs::remove_dir_all(root.join(".stellar")).unwrap();
    let snapshot = open_snapshot(&root).unwrap();
    assert!(snapshot.reads_from_text());
    assert!(snapshot.chunk_kinds().is_empty(), "cache 없음");
    assert_eq!(
        crate::query::project_structure(&snapshot).chunk_kinds,
        cached
    );
}

/// cache에만 있던 편집(Forward) 위로 원본도 바뀌면 원본이 이기고(FromText), 그 편집이 든 generation 번호를 진단·cache
/// 상태·rebuild 결과에 알립니다(ADR-0152 개정). 고치기 전에는 진단 없이 그 편집이 결과에서 빠졌습니다.
#[test]
fn source_and_cache_moving_together_report_the_superseded_generation() {
    let (_tmp, root, first, _) = two_root_project("superseded");
    edit_first_in_cache_only(&root, &first, "cache에만 있는 편집");
    let ahead = current_generation(&root);
    let document = root.join("design/document.stellar.yaml");
    let text = std::fs::read_to_string(&document).unwrap();
    let renamed = text.replacen("display_name: Large", "display_name: Large2", 1);
    assert_ne!(renamed, text);
    std::fs::write(&document, renamed).unwrap();

    let observed = observe(&root).unwrap();
    assert_eq!(observed.plan, OpenPlan::FromText);
    assert_eq!(observed.superseded_generation, Some(ahead));
    let snapshot = open_snapshot(&root).unwrap();
    let issue = snapshot
        .issues()
        .into_iter()
        .find(|issue| issue.code == "cache-edits-superseded")
        .expect("덮인 편집 진단");
    assert!(
        issue.message.contains(&format!("generation {ahead}")),
        "{issue:?}"
    );
    assert_eq!(
        crate::git_cache::status(&root)
            .unwrap()
            .superseded_generation,
        Some(ahead)
    );
    // 원본 변경을 되돌리면 다시 cache에서 읽습니다(그 편집이 보임).
    std::fs::write(&document, text).unwrap();
    assert_eq!(observe(&root).unwrap().plan, OpenPlan::Forward);
    assert_eq!(observe(&root).unwrap().superseded_generation, None);
}

/// current pointer를 읽을 수 없고 stamp도 없으면 cache에만 있는 편집이 있는지 판단할 수 없습니다. 경고는 rebuild가 그런
/// 편집을 버릴 수 있다고 알립니다(ADR-0152 개정, 결정 3의 "잃는 편집이 없을 때만" 문장을 고침).
#[test]
fn an_unreadable_pointer_without_a_stamp_warns_that_cache_only_edits_may_be_lost() {
    let (_tmp, root, _) = text_project("pointer-no-stamp");
    std::fs::write(current_pointer_path(&root), b"garbage\n").unwrap();
    std::fs::remove_file(
        stellar_project::document_io::session::STAMP_PATH
            .iter()
            .fold(root.clone(), |path, part| path.join(part)),
    )
    .unwrap();
    let observed = observe(&root).unwrap();
    assert!(observed.cache_edits_unknown, "{observed:?}");
    let snapshot = open_snapshot(&root).unwrap();
    let issue = snapshot
        .issues()
        .into_iter()
        .find(|issue| issue.code == "cache-damaged")
        .expect("cache 손상 진단");
    assert!(
        issue.message.contains("cache에만 있을 수 있습니다"),
        "{issue:?}"
    );
    assert!(crate::git_cache::status(&root).unwrap().cache_edits_unknown);
}
