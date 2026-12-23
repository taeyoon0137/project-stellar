//! 로컬 chunk cache 관리: 옛 배치 이동, 원본에서 다시 만들기, GC, Git index 정리 (V.10.7, ADR-0122).
//!
//! 텍스트 원본(`design/**/*.stellar.yaml`)이 Git 원본이고 chunk generation은 Git이 추적하지 않는 로컬 cache
//! (`.stellar/cache/chunks/`, [`stellar_storage::location`])입니다. 이 모듈은 cache의 수명을 다루는 한 곳입니다.
//!
//! | 함수 | 하는 일 | 부르는 곳 |
//! |---|---|---|
//! | [`migrate_layout`] | 옛 배치(`design/current`·`generations/`·`objects/`)를 cache 위치로 옮김(옛 pointer가 cache pointer를 바꿈) | Git snapshot을 푼 비공개 폴더 |
//! | [`migrate_working_tree`] | 작업 트리의 옛 배치: 원본이 있으면 옮기되 옛 pointer는 버리고, 없으면 원본으로 변환([`convert_legacy`]) | 열기 관찰(`document_io::session::observe`), semantic Git, `stellar cache status·migrate` |
//! | [`convert_legacy`] | 원본 없는 옛 chunk 프로젝트를 텍스트 원본으로 바꾸고 cache에 복사(옛 배치는 Git에 들어갈 때까지 둠) | 열기 관찰, `stellar cache migrate --convert` |
//! | [`rebuild_from_text`]·[`rebuild_from_text_with`] | 원본과 짝이 아니거나 손상된 cache를 원본에서 다시 만듦(짝이면 모든 chunk를 검증, [`inspect_current_cache`]). cache가 원본보다 앞서면 원본으로 덮지 않고 원본에서 똑같이 만들 수 있는 손상만 고침(읽을 수 없는 current pointer는 stamp보다 새 generation으로 되돌림) | clone 직후·Git pull 뒤 `stellar cache rebuild`, materialize한 Git snapshot, 앱 창 열기(cache가 앞선 손상) |
//! | [`SourceChunks`]·[`load_document_with_source_chunks`] | 손상된 chunk를 원본에서 같은 주소(hash·kind)로 만든 chunk로 대신 읽음(cache revision 그대로) | CLI·MCP snapshot의 문서 읽기(cache가 앞선 손상) |
//! | [`plan_text_cache`]·[`write_text_cache`] | 원본에서 해석한 문서로 cache generation·stamp를 씀(옛 chunk를 검증 없이 잇지 않고 손상 파일은 격리) | [`rebuild_from_text`], 앱 창의 원본에서 읽은 열기 |
//! | [`quarantine_cache_file`] | cache 안 손상 파일을 지우지 않고 `.stellar/cache/quarantine/`으로 옮김 | [`write_text_cache`], 앞선 cache 고치기 |
//! | [`collect_garbage`] | 보존 정책 밖 manifest·chunk와 유예가 지난 격리 파일을 지움 | `stellar cache gc`, `stellar cache migrate` |
//! | [`untrack_legacy`] | Git index에서 옛 배치 경로를 뺌(작업 트리·HEAD는 그대로) | semantic Git stage·unstage·commit, `stellar cache migrate` |
//! | [`prepare_snapshot`] | materialize한 Git snapshot(HEAD·index·후보·merge stage)의 cache를 원본에서 만듦 | semantic Git, HEAD 비교 |
//! | [`text_snapshot`] | 작업 트리 원본만 비공개 사본으로 복사하고 cache를 만듦 | semantic Git stage(작업 트리 쪽) |
//! | [`SnapshotStore`] | 같은 원본 digest로 만든 snapshot generation을 보관·재사용 | [`prepare_snapshot`]·[`text_snapshot`], 앱 유휴 GC |
//!
//! Git이 담는 것은 원본뿐이라, Git tree를 materialize한 snapshot에는 cache가 없습니다. generation을 여는 저장소
//! loader(`saved_project`)를 그대로 쓰려고 snapshot 안에서 원본으로 cache를 만듭니다([`prepare_snapshot`]). 옛
//! commit(원본 없이 옛 배치만 있음)도 같은 함수가 snapshot 안에서 옛 배치를 옮겨 엽니다. 원본에서 만든 snapshot
//! generation은 입력(프로젝트 id·원본 digest·schema·build)에만 달린 값이라, 같은 key의 다음 snapshot은 원본을 해석하지
//! 않고 [`SnapshotStore`]에 보관한 generation을 옮겨 놓습니다(ADR-0138 결정 1).
//!
//! cache는 언제든 지우고 원본에서 다시 만들 수 있습니다(ADR-0059 결정 3). 그래서 GC는 Git과 무관하게 cache만
//! 지우고, 원본이 없는 옛 chunk 프로젝트의 Git index는 건드리지 않습니다(그 경우 Git에 남은 옛 cache가 유일한
//! 원본이기 때문). 원본이 있으면 cache 손상도 다시 만드는 것으로 고칩니다(ADR-0152 결정 1·2).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use stellar_assets::record::AssetRecord;
use stellar_core_types::ids::StableId;
use stellar_document::component::definition::ComponentLibrary;
use stellar_document::model::DocumentModel;
use stellar_document::node_kind::NodeKind;
use stellar_document::record_codec::decode_payload;
use stellar_document::records::{DocumentRecords, NodePayload};
use stellar_git_porcelain::runner::argv;
use stellar_git_porcelain::snapshot::index::read_located_index;
use stellar_git_porcelain::trust::GatedGitRunner;
use stellar_storage::chunk::envelope::ChunkKindCode;
use stellar_storage::chunk::id::ChunkId;
use stellar_storage::chunk::kinds::KIND_ASSET_METADATA;
use stellar_storage::chunk::path::ChunkObjectPath;
use stellar_storage::chunk::planner::LogicalChunkState;
use stellar_storage::chunk::pointer::ChunkPointer;
use stellar_storage::chunk::store::{ChunkStore, ChunkStoreError};
use stellar_storage::gc::mark::mark_reachable;
use stellar_storage::gc::retention::{retained_generations, RetentionInput, RetentionPolicy};
use stellar_storage::gc::sweep::sweep_unreferenced;
use stellar_storage::generation::current::{read_current_pointer, CurrentPointerError};
use stellar_storage::generation::lazy::LazyGeneration;
use stellar_storage::generation::loader::{
    read_manifest_file, verify_generation, LoadError, LoadedGeneration,
};
use stellar_storage::hash::ContentHash;
use stellar_storage::location::{
    move_legacy_layout, transfer_legacy_layout, LegacyMove, LegacyMoveError, LegacyPointer,
    LegacyTransfer, CURRENT_FILE, GENERATIONS_DIR, LEGACY_DIR, OBJECTS_DIR,
};

pub use crate::cache_convert::{
    clear_converted_marker, convert_legacy, converted_marker, legacy_pointer_digest,
    LegacyConversion,
};
use stellar_storage::save::cancel::{run_save, CancelToken, SaveRunError};
use stellar_storage::save::commit::SavedGenerationState;
use stellar_storage::save::executor::SaveExecError;
use stellar_storage::save::plan::{build_save_plan, SavePlan};

pub use stellar_storage::location::{
    cache_dir, is_cache_path, is_legacy_cache_path, is_local_cache_path, CACHE_RELATIVE,
    LEGACY_PATHS,
};

use crate::document_io::serialize::serialize_records_with_context;
use crate::document_io::session::{
    decode_source_with_extras, observe, read_source, write_stamp, OpenPlan, SourceLibrary, Stamp,
    STAMP_PATH,
};
use crate::identity::parse_project_id;
use crate::manifest::Manifest;
use crate::root::MANIFEST_FILE;
use crate::yaml::load_restricted;
use crate::yaml::loader::MAX_INPUT_BYTES;

mod snapshot_store;
pub use snapshot_store::{PruneReport, SnapshotKey, SnapshotStore, MAX_ENTRIES, STORE_DIR_NAME};

/// 저장소 GC 보존 정책 원본(`config/storage-gc.yaml`, V.7.1). 수치를 코드에 두지 않고 config 파일을 읽습니다.
const RETENTION_CONFIG: &str = include_str!("../../../config/storage-gc.yaml");

/// 제품 기본 보존 정책(`config/storage-gc.yaml`).
pub fn default_retention() -> RetentionPolicy {
    RetentionPolicy::from_config_str(RETENTION_CONFIG)
        .expect("config/storage-gc.yaml은 저장소 시험(retention)이 검증함")
}

/// cache 관리 실패.
#[derive(Debug)]
pub enum CacheError {
    /// 옛 배치를 옮기지 못했습니다.
    Legacy(LegacyMoveError),
    /// `stellar.yaml`을 읽거나 해석할 수 없습니다.
    Manifest(String),
    /// 텍스트 원본을 읽거나 해석할 수 없습니다.
    Source(String),
    /// cache를 쓰거나 지울 수 없습니다.
    Write(String),
    /// Git을 실행할 수 없거나 실패했습니다.
    Git(String),
    /// 작업 트리에 텍스트 원본 없이 옛 배치만 있고 변환을 고르지 않았습니다([`LegacyLayout::Refuse`]). 옮기면 Git에 그
    /// 프로젝트의 원본이 남지 않으므로 옮기지 않습니다([`migrate_working_tree_with`]).
    LegacyWithoutSource,
    /// 옛 배치를 텍스트 원본으로 정확히 옮길 수 없어 아무것도 바꾸지 않았습니다([`convert_legacy`]).
    LegacyUnconvertible(String),
    /// 변환한 뒤 아직 Git에 넣지 않은 사이 작업 트리의 옛 pointer가 바뀌었습니다(다른 commit checkout 등). 변환한 원본과
    /// 옛 배치가 다른 상태를 가리키므로 아무것도 옮기지 않습니다.
    LegacyChanged,
    /// cache가 원본보다 앞서(원본에 없는 편집이 cache에만 있음, [`OpenPlan::Forward`]) 손상됐고, 손상된 내용을 원본에서
    /// 똑같이 만들 수 없습니다. 원본으로 다시 만들면 그 편집을 잃으므로 아무것도 쓰지 않았습니다([`CacheEdits::Discard`]를
    /// 고르면 다시 만듭니다, ADR-0152 결정 2). 이유 문장입니다.
    CacheAhead(String),
}

impl fmt::Display for CacheError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CacheError::Legacy(error) => write!(f, "{error}"),
            CacheError::Manifest(error) => write!(f, "stellar.yaml: {error}"),
            CacheError::Source(error) => write!(f, "텍스트 원본: {error}"),
            CacheError::Write(error) => write!(f, "chunk cache: {error}"),
            CacheError::Git(error) => write!(f, "Git: {error}"),
            CacheError::LegacyWithoutSource => f.write_str(
                "텍스트 원본(design/*.stellar.yaml) 없이 예전 저장 배치(design/current)만 있는 프로젝트입니다. \
                 저장 cache를 Git 밖으로 옮기면 Git에 원본이 남지 않으므로 옮기지 않았습니다. \
                 `stellar cache migrate --convert <프로젝트>`로 텍스트 원본으로 바꿀 수 있습니다",
            ),
            CacheError::LegacyUnconvertible(reason) => write!(
                f,
                "예전 저장 배치(design/current)를 텍스트 원본으로 정확히 바꿀 수 없어 아무것도 바꾸지 않았습니다: {reason}"
            ),
            CacheError::LegacyChanged => f.write_str(
                "텍스트 원본으로 바꾼 뒤 Git에 넣기 전에 예전 저장 배치(design/current)가 바뀌었습니다. 바꾼 원본과 \
                 예전 배치가 서로 다른 상태라 옮기지 않았습니다. 어느 쪽을 남길지 정한 뒤 다른 쪽을 지우십시오",
            ),
            CacheError::CacheAhead(reason) => write!(
                f,
                "로컬 cache에 텍스트 원본에 없는 편집이 있는데 cache가 손상되었고, 손상된 내용을 원본에서 똑같이 \
                 만들 수 없어 아무것도 바꾸지 않았습니다: {reason}. 원본에서 cache를 다시 만들면 원본에 없는 편집을 \
                 잃습니다. 그래도 다시 만들려면 `stellar cache rebuild --discard-cache-edits <프로젝트>`를 쓰십시오"
            ),
        }
    }
}

impl std::error::Error for CacheError {}

/// [`migrate_layout`]·[`migrate_working_tree`] 결과.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LayoutMigration {
    /// 옛 배치 이동 결과.
    pub moved: LegacyMove,
    /// 옛 current pointer가 cache pointer를 바꿔 원본·cache 짝(stamp)을 지웠는지.
    pub stamp_cleared: bool,
    /// 원본 없는 옛 chunk 프로젝트를 텍스트 원본으로 바꿨는지([`convert_legacy`]).
    pub converted: Option<LegacyConversion>,
    /// 변환한 원본이 아직 Git에 들어가지 않아 옛 배치를 작업 트리에 그대로 두었는지(ADR-0131 결정 4). Git을 아는
    /// 호출자([`untrack_legacy`])가 원본을 index에 넣고 옛 배치를 뺄 때 옮깁니다.
    pub held: bool,
}

/// 작업 트리의 옛 배치에 원본이 없을 때 할 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegacyLayout {
    /// 텍스트 원본으로 바꿉니다([`convert_legacy`]). 열기 관찰과 semantic Git, `stellar cache migrate --convert`.
    Convert,
    /// 바꾸지 않고 [`CacheError::LegacyWithoutSource`]입니다. 원본을 쓰지 않는 `stellar cache status·migrate`.
    Refuse,
}

fn stamp_path(root: &Path) -> PathBuf {
    STAMP_PATH
        .iter()
        .fold(root.to_path_buf(), |path, part| path.join(part))
}

/// 옛 배치를 `.stellar/cache/chunks/`로 옮깁니다([`move_legacy_layout`]). 옛 pointer가 cache pointer를 바꿨으면
/// 그 cache가 어느 원본과 짝인지 알 수 없으므로 stamp를 지웁니다(다음 열기는 원본이 있으면 원본에서 읽음). 옛 배치가
/// 없으면 아무것도 하지 않습니다. Git index는 건드리지 않습니다([`untrack_legacy`]). Git snapshot을 푼 비공개
/// 폴더처럼 다른 writer가 없는 곳에만 씁니다. 사용자 작업 트리는 [`migrate_working_tree`]입니다.
pub fn migrate_layout(root: &Path) -> Result<LayoutMigration, CacheError> {
    if has_legacy_layout(root) {
        crate::document_io::flow_source::read(root)
            .map_err(|e| CacheError::Source(e.to_string()))?;
    }
    let moved = move_legacy_layout(root).map_err(CacheError::Legacy)?;
    let mut stamp_cleared = false;
    if moved.current_replaced {
        match std::fs::remove_file(stamp_path(root)) {
            Ok(()) => stamp_cleared = true,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(CacheError::Write(error.to_string())),
        }
    }
    Ok(LayoutMigration {
        moved,
        stamp_cleared,
        ..LayoutMigration::default()
    })
}

/// 작업 트리에 옛 배치(`design/current`·`generations/`·`objects/`)가 있는지.
pub fn has_legacy_layout(root: &Path) -> bool {
    [CURRENT_FILE, GENERATIONS_DIR, OBJECTS_DIR]
        .iter()
        .any(|name| std::fs::symlink_metadata(root.join(LEGACY_DIR).join(name)).is_ok())
}

/// [`migrate_working_tree_with`]`(root, LegacyLayout::Convert)`. 열기 관찰과 semantic Git이 씁니다.
pub fn migrate_working_tree(root: &Path) -> Result<LayoutMigration, CacheError> {
    migrate_working_tree_with(root, LegacyLayout::Convert)
}

/// 사용자 작업 트리의 옛 배치를 다룹니다(ADR-0122 개정 2026-11-24, ADR-0131 결정 3·4).
///
/// - 옛 배치가 없으면 아무것도 하지 않습니다.
/// - 텍스트 원본이 있고 변환 표시([`converted_marker`])가 없으면 옛 배치를 cache로 옮기되 옛 pointer는 cache pointer로
///   쓰지 않고 버립니다([`LegacyPointer::Drop`]). 원본이 Git 원본이라 옛 pointer는 새 정보가 아니고, cache pointer를
///   바꾸면 원본 이후 cache에만 쓴 편집(Forward)이 빠지기 때문입니다. 결과가 cache pointer 상태와 무관해 저장 잠금이
///   없어도 다른 writer와 경쟁하지 않습니다. stamp도 건드리지 않습니다.
/// - 원본이 있고 변환 표시가 있으면(변환한 원본이 아직 Git에 없음) 옛 배치를 그대로 둡니다([`LayoutMigration::held`]).
///   작업 트리의 옛 pointer가 변환 때와 다르면 [`CacheError::LegacyChanged`]입니다.
/// - 원본이 없으면 `mode`가 [`LegacyLayout::Convert`]일 때 텍스트 원본으로 바꾸고([`convert_legacy`]), 바꿀 수 없으면
///   [`CacheError::LegacyUnconvertible`]입니다. [`LegacyLayout::Refuse`]면 [`CacheError::LegacyWithoutSource`]입니다.
///   어느 쪽이든 실패하면 작업 트리를 바꾸지 않습니다.
///
/// Git snapshot을 푼 임시 폴더는 작업 트리가 아니므로 [`migrate_layout`]을 그대로 씁니다.
pub fn migrate_working_tree_with(
    root: &Path,
    mode: LegacyLayout,
) -> Result<LayoutMigration, CacheError> {
    if !has_legacy_layout(root) {
        return Ok(LayoutMigration::default());
    }
    let text = read_source(root).map_err(|e| CacheError::Source(e.to_string()))?;
    if text.is_some() {
        if let Some(marker) = converted_marker(root) {
            if legacy_pointer_digest(root) != Some(marker) {
                return Err(CacheError::LegacyChanged);
            }
            return Ok(LayoutMigration {
                held: true,
                ..LayoutMigration::default()
            });
        }
        crate::document_io::flow_source::read(root)
            .map_err(|e| CacheError::Source(e.to_string()))?;
        let moved = transfer_legacy_layout(root, LegacyTransfer::Move, LegacyPointer::Drop)
            .map_err(CacheError::Legacy)?;
        return Ok(LayoutMigration {
            moved,
            ..LayoutMigration::default()
        });
    }
    match mode {
        LegacyLayout::Refuse => Err(CacheError::LegacyWithoutSource),
        LegacyLayout::Convert => {
            let converted = convert_legacy(root)?;
            Ok(LayoutMigration {
                converted: Some(converted),
                held: true,
                ..LayoutMigration::default()
            })
        }
    }
}

/// `stellar.yaml`의 project id.
pub fn project_id(root: &Path) -> Result<StableId, CacheError> {
    project_and_version(root).map(|(id, _)| id)
}

// Reading an identity is safe across versions. Writing the project's
// sources also requires a schema this writer understands.
pub(crate) fn writable_project_id(root: &Path) -> Result<StableId, CacheError> {
    let (id, version) = project_and_version(root)?;
    if version != crate::manifest::CURRENT_SCHEMA_VERSION {
        return Err(CacheError::Manifest(format!(
            "Unsupported project schema version {version}"
        )));
    }
    Ok(id)
}

fn project_and_version(root: &Path) -> Result<(StableId, u32), CacheError> {
    let bytes =
        stellar_storage::source_file::read(&root.join(MANIFEST_FILE), MAX_INPUT_BYTES as u64)
            .map_err(|error| CacheError::Manifest(error.to_string()))?;
    let text =
        std::str::from_utf8(&bytes).map_err(|error| CacheError::Manifest(error.to_string()))?;
    let value = load_restricted(text).map_err(|error| CacheError::Manifest(error.to_string()))?;
    let manifest =
        Manifest::from_yaml(&value).map_err(|error| CacheError::Manifest(error.to_string()))?;
    parse_project_id(&manifest.project.id)
        .map(|id| (id, manifest.schema_version))
        .ok_or_else(|| CacheError::Manifest(format!("project id 형식: {}", manifest.project.id)))
}

/// [`rebuild_from_text`] 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rebuild {
    /// cache가 원본과 짝입니다(또는 원본 이후 cache만 쓴 writer가 있어 cache를 보존함). 쓰지 않았습니다.
    Fresh,
    /// 원본에서 cache generation을 새로 쓰고 stamp를 맞췄습니다.
    Rebuilt {
        /// 새 generation 번호.
        generation: u64,
        /// 새 manifest hash.
        manifest: ContentHash,
    },
    /// cache가 원본보다 앞선([`OpenPlan::Forward`]) current generation을 그대로 두고, 손상되거나 없는 chunk 파일만
    /// 원본에서 똑같이 만든 내용(같은 hash·kind)으로 다시 썼습니다. cache에만 있는 편집과 stamp는 그대로입니다
    /// (ADR-0152 결정 2).
    Repaired {
        /// current generation 번호(바뀌지 않음).
        generation: u64,
        /// current manifest hash(바뀌지 않음).
        manifest: ContentHash,
        /// 다시 쓴 chunk 수.
        chunks: usize,
    },
    /// current pointer를 읽을 수 없었고 cache가 원본보다 앞서(stamp의 generation보다 번호가 큰 manifest가 남음)
    /// 있었습니다. 그 가운데 가장 새 generation 하나를 검증한 뒤 current pointer를 그것으로 되돌렸습니다(읽을 수 없던
    /// pointer는 격리, 손상 chunk는 원본에서 같은 주소로 만든 내용으로 다시 씀). cache에만 있는 편집과 stamp는
    /// 그대로입니다(ADR-0152 결정 1·2).
    Restored {
        /// 되돌린 current generation 번호.
        generation: u64,
        /// 되돌린 current manifest hash.
        manifest: ContentHash,
        /// 다시 쓴 chunk 수.
        chunks: usize,
    },
    /// 텍스트 원본이 없습니다(옛 chunk 프로젝트 또는 빈 폴더). 쓰지 않았습니다.
    NoTextSource,
}

/// cache가 원본보다 앞서(원본에 없는 편집이 cache에만 있음) 손상됐을 때 [`rebuild_from_text_with`]가 할 일
/// (ADR-0152 결정 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheEdits {
    /// 원본에서 똑같이 만들 수 있는 손상만 고치고, 아니면 아무것도 쓰지 않고 [`CacheError::CacheAhead`]입니다(기본).
    Keep,
    /// 고칠 수 없으면 원본에서 다시 만듭니다. cache에만 있던 편집을 잃습니다(`stellar cache rebuild
    /// --discard-cache-edits`).
    Discard,
}

/// [`rebuild_from_text_with`]`(root, CacheEdits::Keep)`: cache에만 있는 편집을 버리지 않습니다.
pub fn rebuild_from_text(root: &Path) -> Result<Rebuild, CacheError> {
    rebuild_from_text_with(root, CacheEdits::Keep)
}

/// 원본과 짝이 아닌 cache를 텍스트 원본에서 다시 만듭니다(clone 직후 cache가 없을 때, Git pull·checkout 뒤, cache가
/// 손상됐을 때).
///
/// 열기 계획([`OpenPlan`])에 따라 다릅니다(ADR-0059 결정 3, ADR-0152 결정 2).
///
/// - [`OpenPlan::FromText`]: 원본 문서를 chunk로 직렬화하고 문서가 참조하는 이미지 record를 asset metadata chunk로 더해
///   새 generation을 쓴 뒤(옛 current가 읽히면 그 다음 번호) stamp를 씁니다([`plan_text_cache`]·[`write_text_cache`]).
///   원본이 Git 원본이라 옛 cache chunk를 검증 없이 이어 쓰지 않습니다.
/// - [`OpenPlan::Cache`]: stamp 짝만 믿지 않고 current generation의 모든 chunk를 읽어 검증하고([`inspect_current_cache`]),
///   원본에서 만들 generation과 chunk 집합·root 문서·schema가 같은지 봅니다(ADR-0167 결정 3). 둘 다 맞으면 쓰지 않고
///   [`Rebuild::Fresh`]이고, 아니면 위와 같이 원본에서 다시 만듭니다(cache와 원본이 같은 의미라 잃는 것이 없음).
/// - [`OpenPlan::Forward`]: cache에 원본에 없는 편집이 있습니다. 검증이 실패하면 원본으로 덮지 않고, 손상되거나 없는
///   chunk를 원본에서 똑같이(같은 hash·kind) 만들 수 있을 때만 그 파일을 다시 써서 current generation을 고칩니다
///   ([`Rebuild::Repaired`]). current pointer를 읽을 수 없으면(관찰이 stamp보다 새 generation을 보고 Forward로 정함)
///   그 가운데 가장 새 generation 하나를 같은 방법으로 검증·고친 뒤 pointer를 되돌립니다([`Rebuild::Restored`],
///   [`generations_after_stamp`]). 고칠 수 없으면 `edits`가 [`CacheEdits::Keep`]일 때 [`CacheError::CacheAhead`]이고
///   (검증 전 단계에서 고칠 수 없다고 판단하면 아무것도 쓰지 않음), [`CacheEdits::Discard`]일 때만 원본에서 다시
///   만듭니다.
///
/// 교차 프로세스 저장 잠금은 호출자가 잡습니다(materialize한 비공개 snapshot은 잠금 대상이 아님). 원본 파일은 쓰지
/// 않습니다.
pub fn rebuild_from_text_with(root: &Path, edits: CacheEdits) -> Result<Rebuild, CacheError> {
    let disk = observe(root).map_err(|error| CacheError::Source(error.to_string()))?;
    rebuild_observed(root, disk, edits)
}

/// [`rebuild_from_text_with`] 본체(관찰한 디스크 상태에서).
fn rebuild_observed(
    root: &Path,
    disk: crate::document_io::session::DiskSource,
    edits: CacheEdits,
) -> Result<Rebuild, CacheError> {
    // Cache 계획에서 모든 chunk가 온전하면, 원본에서 만들 generation과 chunk 집합·root 문서가 같을 때만 "fresh"입니다
    // (아래 `same_as_current`). 원본에서 만들 chunk가 빠진 옛 cache(컴포넌트 정의 안 이미지의 asset metadata chunk 등,
    // ADR-0167 결정 3)는 새 generation으로 맞춥니다.
    let mut paired_and_whole = false;
    match disk.plan {
        OpenPlan::Migrate | OpenPlan::Empty => return Ok(Rebuild::NoTextSource),
        OpenPlan::Cache => {
            paired_and_whole = inspect_current_cache(root, project_id(root)?).is_ok();
        }
        OpenPlan::Forward => {
            let project = project_id(root)?;
            let files = disk.text.as_ref().expect("Forward 계획에는 원본이 있음");
            let fixed = match inspect_current_cache(root, project) {
                Ok(_) => return Ok(Rebuild::Fresh),
                // 읽을 수 없는 current pointer: 관찰이 stamp보다 새 generation을 보고 Forward로 정했습니다.
                Err(_) if pointer_unreadable(root) => {
                    restore_current(root, project, disk.stamp, files)?
                }
                Err(damage) => repair_from_source(root, &damage, files)?,
            };
            match fixed {
                Ok(repaired) => return Ok(repaired),
                Err(reason) if edits == CacheEdits::Keep => {
                    return Err(CacheError::CacheAhead(reason))
                }
                Err(_) => {}
            }
        }
        OpenPlan::FromText => {}
    }
    let files = disk.text.expect("원본이 있는 계획");
    let project_id = project_id(root)?;
    let (project, extras) =
        decode_source_with_extras(&files).map_err(|error| CacheError::Source(error.to_string()))?;
    let (model, library) = SourceLibrary::split(project);
    // 추가 root 문서도 같은 generation에 담습니다(ADR-0131 결정 3, root 순서 = 원본 목록 순서).
    let documents: Vec<&DocumentModel> = std::iter::once(&model).chain(&extras).collect();
    let plan = plan_text_cache(
        root,
        project_id,
        &files.base,
        &documents,
        &library.images,
        &library.components,
    )?;
    if paired_and_whole && plan.same_as_current.is_some() {
        return Ok(Rebuild::Fresh);
    }
    let written = write_text_cache(root, plan)?;
    Ok(Rebuild::Rebuilt {
        generation: written.loaded.manifest.generation,
        manifest: written.loaded.manifest_hash,
    })
}

/// current generation을 끝까지 검증합니다: pointer → manifest(주소·형식·project id) → 모든 chunk를 읽어 envelope·kind·
/// 길이·hash 확인(V.2.6). stamp 짝은 cache가 원본과 같은 의미라는 기록일 뿐 파일이 온전하다는 보장이 아니므로,
/// `stellar cache rebuild`가 "fresh"라고 답하기 전에 이 검증을 합니다(ADR-0152 결정 2). 실패하면 이유 문장입니다.
pub fn verify_current_cache(root: &Path, project_id: StableId) -> Result<LoadedGeneration, String> {
    inspect_current_cache(root, project_id).map_err(|damage| damage.reason)
}

/// 검증하지 못한 current generation([`inspect_current_cache`]).
#[derive(Debug, Clone)]
pub struct CacheDamage {
    /// 읽은 current generation. current pointer나 manifest를 읽을 수 없거나 다른 프로젝트의 것이면 `None`입니다.
    pub loaded: Option<Box<LoadedGeneration>>,
    /// 읽거나 검증할 수 없는 chunk pointer(파일 없음·손상, manifest 순서).
    pub chunks: Vec<ChunkPointer>,
    /// 첫 실패의 이유.
    pub reason: String,
}

/// [`verify_current_cache`]와 같은 검증을 하되 실패를 끝까지 모읍니다: pointer와 manifest를 읽을 수 없으면 그 이유,
/// 아니면 검증할 수 없는 모든 chunk pointer입니다(파일이 없는 chunk 포함). 쓰지 않습니다.
pub fn inspect_current_cache(
    root: &Path,
    project_id: StableId,
) -> Result<LoadedGeneration, CacheDamage> {
    let hash = read_current_pointer(root).map_err(|error| CacheDamage {
        loaded: None,
        chunks: Vec::new(),
        reason: error.to_string(),
    })?;
    inspect_generation(root, project_id, hash)
}

/// [`inspect_current_cache`]의 검증을 manifest `hash`의 generation에 합니다(current pointer는 읽지 않음).
fn inspect_generation(
    root: &Path,
    project_id: StableId,
    hash: ContentHash,
) -> Result<LoadedGeneration, CacheDamage> {
    let unreadable = |reason: String| CacheDamage {
        loaded: None,
        chunks: Vec::new(),
        reason,
    };
    let manifest =
        read_manifest_file(root, &hash).map_err(|error| unreadable(error.to_string()))?;
    if manifest.project_id != project_id {
        return Err(unreadable(
            LoadError::WrongProjectId {
                expected: project_id,
                found: manifest.project_id,
            }
            .to_string(),
        ));
    }
    let store = ChunkStore::new(root);
    let mut chunks = Vec::new();
    let mut reason = None;
    for pointer in &manifest.chunk_pointers {
        if let Err(error) = store.read_chunk(&pointer.content_hash, pointer.kind) {
            reason.get_or_insert_with(|| error.to_string());
            chunks.push(*pointer);
        }
    }
    let loaded = LoadedGeneration {
        manifest_hash: hash,
        manifest,
    };
    match reason {
        None => Ok(loaded),
        Some(reason) => Err(CacheDamage {
            loaded: Some(Box::new(loaded)),
            chunks,
            reason,
        }),
    }
}

/// 원본을 cache chunk로 직렬화한 결과를 주소(payload hash·kind)로 찾는 표. chunk는 content-addressed라, 같은 주소의
/// 원본 chunk는 손상 전 cache chunk와 bytes가 같습니다(ADR-0152 결정 1·2). 문서·추가 root 문서·문서와 컴포넌트 정의가
/// 참조하는 이미지 record chunk를 담습니다([`plan_text_cache`]와 같은 직렬화, [`source_cache_states`]).
#[derive(Debug, Clone, Default)]
pub struct SourceChunks {
    by_address: BTreeMap<(ContentHash, u32), Vec<u8>>,
    /// kind code별 chunk 수(chunk id 기준, 원본에서 만들 generation manifest의 pointer 수와 같음).
    kinds: BTreeMap<u32, usize>,
}

impl SourceChunks {
    /// 원본 파일을 해석해 모든 root 문서와 이미지 record를 chunk로 직렬화합니다.
    pub fn from_source(
        files: &crate::document_io::session::SourceFiles,
    ) -> Result<SourceChunks, CacheError> {
        let (project, extras) = decode_source_with_extras(files)
            .map_err(|error| CacheError::Source(error.to_string()))?;
        let (model, library) = SourceLibrary::split(project);
        let documents: Vec<&DocumentModel> = std::iter::once(&model).chain(&extras).collect();
        let states = source_cache_states(&documents, &library.images, &library.components)?;
        let mut by_address = BTreeMap::new();
        let mut kinds: BTreeMap<u32, usize> = BTreeMap::new();
        for state in states.states {
            if let LogicalChunkState::Dirty { kind, payload, .. } = state {
                *kinds.entry(kind.0).or_default() += 1;
                by_address.insert((ContentHash::compute(&payload), kind.0), payload);
            }
        }
        Ok(SourceChunks { by_address, kinds })
    }

    /// 이 주소(payload hash·kind)의 원본 chunk payload.
    pub fn payload(&self, hash: &ContentHash, kind: ChunkKindCode) -> Option<&[u8]> {
        self.by_address.get(&(*hash, kind.0)).map(Vec::as_slice)
    }

    /// kind code별 chunk 수. 원본에서 cache를 만들면(`stellar cache rebuild`) 그 generation manifest가 가리킬 chunk의
    /// 종류·수와 같습니다.
    pub fn kind_counts(&self) -> &BTreeMap<u32, usize> {
        &self.kinds
    }
}

/// 손상되거나 없는 chunk를 원본에서 같은 주소로 만든 chunk로 대신 읽는 원천(ADR-0152 결정 1). 온전한 chunk는 cache에서
/// 읽으므로 결과는 cache revision 그대로입니다(원본에 없는 편집 포함). 대신 읽은 수를 셉니다.
struct SourceBackedChunks<'a> {
    lazy: &'a LazyGeneration,
    pointers: BTreeMap<ChunkId, ChunkPointer>,
    source: &'a SourceChunks,
    replaced: usize,
}

impl crate::document_io::load::ChunkSource for SourceBackedChunks<'_> {
    fn read_chunk(
        &mut self,
        chunk: ChunkId,
    ) -> Result<Vec<u8>, crate::document_io::load::ChunkSourceError> {
        match self
            .lazy
            .read_chunk_payload(chunk, &mut stellar_storage::generation::lazy::NoopRecorder)
        {
            Ok(payload) => Ok(payload),
            Err(error) => {
                let replacement = self
                    .pointers
                    .get(&chunk)
                    .and_then(|pointer| self.source.payload(&pointer.content_hash, pointer.kind));
                match replacement {
                    Some(payload) => {
                        self.replaced += 1;
                        Ok(payload.to_vec())
                    }
                    None => Err(crate::document_io::load::ChunkSourceError {
                        chunk,
                        message: error.to_string(),
                    }),
                }
            }
        }
    }
}

/// 열린 generation에서 문서 하나를 읽되, 손상되거나 없는 chunk는 원본에서 같은 주소로 만든 chunk로 대신 읽습니다
/// (ADR-0152 결정 1). 같은 주소의 원본 chunk가 없는 손상은 그대로 오류입니다(원본의 다른 내용으로 채우지 않음). 성공하면
/// 문서와 대신 읽은 chunk 수입니다.
pub fn load_document_with_source_chunks(
    lazy: &LazyGeneration,
    document: StableId,
    source: &SourceChunks,
) -> Result<
    (crate::document_io::load::LoadedDocument, usize),
    crate::document_io::load::LoadDocumentError,
> {
    let payload = crate::document_io::load::find_document_manifest(lazy, document)?;
    let mut chunks = SourceBackedChunks {
        lazy,
        pointers: lazy
            .manifest()
            .chunk_pointers
            .iter()
            .map(|pointer| (pointer.chunk_id, *pointer))
            .collect(),
        source,
        replaced: 0,
    };
    let loaded = crate::document_io::load::load_document(payload, &mut chunks)?;
    Ok((loaded, chunks.replaced))
}

/// 손상되거나 없는 chunk(`damaged`)를 모두 원본 직렬화에서 같은 주소(hash·kind)로 만들 수 있으면 그 (kind, payload),
/// 하나라도 없으면 안쪽 `Err(이유)`입니다(`first`는 처음 손상의 이유). 아무것도 쓰지 않습니다.
type Reproduced = Vec<(ChunkKindCode, Vec<u8>)>;

fn reproduce_chunks(
    damaged: &[ChunkPointer],
    first: &str,
    files: &crate::document_io::session::SourceFiles,
) -> Result<Result<Reproduced, String>, CacheError> {
    if damaged.is_empty() {
        return Ok(Ok(Vec::new()));
    }
    let source = SourceChunks::from_source(files)?;
    let missing = damaged
        .iter()
        .filter(|pointer| {
            source
                .payload(&pointer.content_hash, pointer.kind)
                .is_none()
        })
        .count();
    if missing > 0 {
        return Ok(Err(format!(
            "손상되거나 없는 chunk {}개 가운데 {missing}개는 원본에 같은 내용이 없습니다(처음 손상: {first})",
            damaged.len(),
        )));
    }
    Ok(Ok(damaged
        .iter()
        .map(|pointer| {
            let payload = source
                .payload(&pointer.content_hash, pointer.kind)
                .expect("위에서 확인함");
            (pointer.kind, payload.to_vec())
        })
        .collect()))
}

/// current pointer 파일이 있는데 읽을 수 없는지(손상·I/O). 없으면 `false`입니다.
fn pointer_unreadable(root: &Path) -> bool {
    matches!(
        read_current_pointer(root),
        Err(error) if !matches!(error, CurrentPointerError::Missing { .. })
    )
}

/// cache가 원본보다 앞선 current generation의 손상을 원본으로 고칩니다(ADR-0152 결정 2). 손상되거나 없는 모든 chunk가
/// 원본 직렬화에 같은 주소(hash·kind)로 있으면 그 bytes로 다시 쓰고(같은 자리의 손상 파일은 격리) 다시 검증해
/// [`Rebuild::Repaired`]입니다. manifest·current pointer·stamp는 바꾸지 않습니다. 쓰기 전에 고칠 수 없다고 판단하면
/// 아무것도 쓰지 않고 안쪽 `Err(이유)`입니다. 다시 쓴 뒤에도 검증이 실패하면(그 사이 다른 손상) 쓴 것은 남기고 안쪽
/// `Err(이유)`입니다. 교차 프로세스 저장 잠금은 호출자가 잡습니다.
fn repair_from_source(
    root: &Path,
    damage: &CacheDamage,
    files: &crate::document_io::session::SourceFiles,
) -> Result<Result<Rebuild, String>, CacheError> {
    let Some(loaded) = &damage.loaded else {
        return Ok(Err(format!(
            "current generation을 읽을 수 없습니다: {}",
            damage.reason
        )));
    };
    let reproduced = match reproduce_chunks(&damage.chunks, &damage.reason, files)? {
        Ok(reproduced) => reproduced,
        Err(reason) => return Ok(Err(reason)),
    };
    let mut quarantined = Vec::new();
    for (kind, payload) in &reproduced {
        write_repaired_chunk(root, *kind, payload, &mut quarantined)?;
    }
    match inspect_current_cache(root, loaded.manifest.project_id) {
        Ok(repaired) => Ok(Ok(Rebuild::Repaired {
            generation: repaired.manifest.generation,
            manifest: repaired.manifest_hash,
            chunks: damage.chunks.len(),
        })),
        Err(still) => Ok(Err(format!(
            "고친 뒤에도 검증하지 못했습니다: {}",
            still.reason
        ))),
    }
}

/// stamp가 가리키는 generation보다 번호가 큰 이 프로젝트의 manifest를 parent 사슬로 나눈 결과([`stamp_lineage`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StampLineage {
    /// parent generation 사슬이 stamp의 generation 번호에 닿는 manifest(번호, hash 순). stamp를 맞춘 뒤 이어진 쓰기가
    /// 남긴 것이라 cache에만 있는 편집의 근거입니다.
    pub descendants: Vec<(u64, ContentHash)>,
    /// 사슬 중간 번호의 manifest가 cache에 없어(GC로 지워짐, 손상) stamp에서 이어지는지 판단할 수 없거나, 사슬이 닿는
    /// stamp 번호에 stamp의 manifest 말고 다른 manifest도 있어(같은 번호에서 갈라진 계보, 멈춘 쓰기) 어느 쪽에서
    /// 이어졌는지 판단할 수 없는 manifest.
    pub undetermined: Vec<(u64, ContentHash)>,
    /// 사슬이 stamp 번호를 지나지 않고 그 아래로 내려가거나 첫 generation에서 끝나는 manifest. stamp와 다른 계보(텍스트
    /// 원본과 함께 있던 옛 배치를 옮긴 manifest 등)입니다.
    pub unrelated: Vec<(u64, ContentHash)>,
}

/// 사슬 판정(좋은 쪽 순서: 닿음 > 판단할 수 없음 > 다른 계보).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Reach {
    Unrelated,
    Undetermined,
    Descendant,
}

/// 이 프로젝트의 manifest 가운데 stamp가 가리키는 generation보다 번호가 큰 것을 parent 사슬로 나눕니다(ADR-0152 결정 1,
/// ADR-0167 결정 5). current pointer를 읽을 수 없을 때 cache가 원본보다 앞섰는지 판단하는 근거입니다.
///
/// stamp를 함께 맞추는 쓰기는 base 없이 쓸 때도 남은 manifest보다 큰 번호를 쓰므로([`number_after_leftovers`]), stamp보다
/// 번호가 큰 manifest는 stamp를 맞추지 않은 쓰기가 남긴 것입니다. 그 가운데 stamp를 맞춘 뒤 이어 쓴 것(원본 전환에
/// 실패한 앱 창의 chunk 전용 저장 등)만 parent 사슬이 stamp의 generation 번호에 닿습니다. 옛 배치를 cache로 옮긴 manifest
/// 같은 다른 계보는 사슬이 stamp 번호를 건너뛰거나 첫 generation에서 끝나거나, stamp와 같은 번호의 자기 manifest를
/// 지납니다. manifest의 parent는 번호뿐이라, stamp 번호에 stamp의 manifest 말고 다른 manifest도 있으면 그 번호에 닿는
/// 사슬은 어느 쪽에서 이어졌는지 알 수 없어 판단할 수 없는 것으로 봅니다. stamp 번호보다 큰 같은 번호 manifest가 여럿이면
/// 그 가운데 하나라도 닿으면 닿는 것으로 봅니다. 그래서 다른 계보 manifest가 자기 계보 manifest 없는 번호(이 판정 전 GC가
/// 지움 등)나 stamp 위에서 이어진 manifest와 겹친 번호를 parent로 가리키면, 그 번호에 stamp나 이어진 manifest가 있는 한
/// 이어진 것과 가릴 수 없습니다(ADR-0167 결정 5·Consequences). manifest 파일만 읽고 chunk는 읽지 않습니다. stamp가 가리키는 manifest를 읽을 수 없으면 번호를 비교할 수 없어 `Err(이유)`입니다.
pub fn stamp_lineage(root: &Path, stamp: &Stamp) -> Result<StampLineage, String> {
    let project = project_id(root).map_err(|error| error.to_string())?;
    let paired = read_manifest_file(root, &stamp.manifest)
        .ok()
        .filter(|manifest| manifest.project_id == project)
        .ok_or_else(|| {
            format!(
                "stamp가 가리키는 manifest({})를 읽을 수 없습니다",
                stamp.manifest
            )
        })?;
    let stamp_generation = paired.generation;
    // 번호 → 그 번호 manifest들의 parent 번호.
    let mut parents: BTreeMap<u64, Vec<Option<u64>>> = BTreeMap::new();
    let mut newer = Vec::new();
    for hash in manifest_hashes(root) {
        let Some(manifest) = read_manifest_file(root, &hash)
            .ok()
            .filter(|manifest| manifest.project_id == project)
        else {
            continue;
        };
        parents
            .entry(manifest.generation)
            .or_default()
            .push(manifest.parent_generation);
        if manifest.generation > stamp_generation {
            newer.push((manifest.generation, hash, manifest.parent_generation));
        }
    }
    newer.sort();
    // stamp 번호에 stamp의 manifest 말고 다른 manifest도 있으면 그 번호에 닿는 사슬은 어느 manifest에서 이어졌는지 알 수
    // 없습니다.
    let at_stamp = if parents.get(&stamp_generation).map_or(0, Vec::len) > 1 {
        Reach::Undetermined
    } else {
        Reach::Descendant
    };
    let mut memo: BTreeMap<u64, Reach> = BTreeMap::new();
    let mut lineage = StampLineage::default();
    for (generation, hash, parent) in newer {
        let reach = reach_stamp(parent, stamp_generation, at_stamp, &parents, &mut memo);
        let list = match reach {
            Reach::Descendant => &mut lineage.descendants,
            Reach::Undetermined => &mut lineage.undetermined,
            Reach::Unrelated => &mut lineage.unrelated,
        };
        list.push((generation, hash));
    }
    Ok(lineage)
}

/// parent 번호 `parent`에서 시작한 사슬이 stamp 번호에 닿는지([`stamp_lineage`]). 사슬이 stamp 번호에 닿으면 `at_stamp`
/// (그 번호의 manifest가 stamp의 것 하나면 닿음, 여럿이면 판단할 수 없음)입니다. 번호가 줄어들기만 하므로 끝납니다.
fn reach_stamp(
    parent: Option<u64>,
    stamp_generation: u64,
    at_stamp: Reach,
    parents: &BTreeMap<u64, Vec<Option<u64>>>,
    memo: &mut BTreeMap<u64, Reach>,
) -> Reach {
    let Some(parent) = parent else {
        return Reach::Unrelated;
    };
    if parent == stamp_generation {
        return at_stamp;
    }
    if parent < stamp_generation {
        return Reach::Unrelated;
    }
    if let Some(reach) = memo.get(&parent) {
        return *reach;
    }
    let reach = match parents.get(&parent) {
        None => Reach::Undetermined,
        Some(grand) => grand
            .clone()
            .into_iter()
            .map(|grand| reach_stamp(grand, stamp_generation, at_stamp, parents, memo))
            .max()
            .unwrap_or(Reach::Undetermined),
    };
    memo.insert(parent, reach);
    reach
}

/// stamp보다 번호가 크고 parent 사슬이 stamp의 generation에 닿는 manifest(번호, hash 순, [`StampLineage::descendants`]).
/// current pointer를 읽을 수 없을 때 cache에만 있는 편집의 근거이고, 고치기([`rebuild_from_text_with`])가 pointer를
/// 되돌릴 후보입니다(ADR-0152 결정 1, ADR-0167 결정 5). stamp가 가리키는 manifest를 읽을 수 없으면 `Err(이유)`입니다.
pub fn generations_after_stamp(
    root: &Path,
    stamp: &Stamp,
) -> Result<Vec<(u64, ContentHash)>, String> {
    stamp_lineage(root, stamp).map(|lineage| lineage.descendants)
}

/// stamp가 짝지은 manifest보다 번호가 큰 cache generation이 current이고 원본도 stamp와 달라졌을 때(원본과 cache가 함께
/// 움직임) 그 current generation 번호입니다(ADR-0152 개정). 원본이 이기므로 열기는 원본에서 하고, 그 generation에만
/// 있던 편집은 결과에 없습니다. stamp의 manifest를 읽을 수 없으면 비교할 수 없으므로 current 번호를 돌려줍니다(알리는 쪽이
/// 안전함). current를 읽을 수 없거나 번호가 stamp 이하이면 `None`입니다.
pub fn superseded_generation(root: &Path, stamp: &Stamp, current: ContentHash) -> Option<u64> {
    let project = project_id(root).ok()?;
    let read = |hash: &ContentHash| {
        read_manifest_file(root, hash)
            .ok()
            .filter(|manifest| manifest.project_id == project)
            .map(|manifest| manifest.generation)
    };
    let current_generation = read(&current)?;
    read(&stamp.manifest)
        .is_none_or(|paired| current_generation > paired)
        .then_some(current_generation)
}

/// stamp 없이 cache를 볼 때 읽을 수 있는 generation이 남았는지(그 가운데 원본에 없는 편집이 있는지 판단할 수 없음,
/// ADR-0152 개정).
pub fn has_readable_generations(root: &Path) -> bool {
    project_id(root).is_ok_and(|project| !readable_generations(root, project).is_empty())
}

/// current pointer를 읽을 수 없고 관찰이 cache가 원본보다 앞섰다고 본 cache를 고칩니다(ADR-0152 결정 1·2): stamp보다
/// 번호가 크고 parent 사슬이 stamp의 generation에 닿는 generation([`generations_after_stamp`], ADR-0167 결정 5) 가운데
/// 가장 새 것이 하나뿐이고, 그 generation의 모든 chunk가 온전하거나 손상 chunk를 원본에서
/// 같은 주소로 만들 수 있으면, 손상 chunk를 다시 쓰고 읽을 수 없는 pointer를 격리한 뒤 pointer를 그 generation으로
/// 되돌립니다([`Rebuild::Restored`]). stamp는 그대로라 다음 관찰은 [`OpenPlan::Forward`]입니다. 가장 새 번호가 여럿이거나
/// (어느 것이 current였는지 정할 수 없음) 고칠 수 없으면 아무것도 쓰지 않고 안쪽 `Err(이유)`입니다. 교차 프로세스 저장
/// 잠금은 호출자가 잡습니다.
fn restore_current(
    root: &Path,
    project: StableId,
    stamp: Option<Stamp>,
    files: &crate::document_io::session::SourceFiles,
) -> Result<Result<Rebuild, String>, CacheError> {
    let refuse = |reason: String| Ok(Err(reason));
    let Some(stamp) = stamp else {
        return refuse("current pointer를 읽을 수 없고 stamp가 없습니다".into());
    };
    let newer = match generations_after_stamp(root, &stamp) {
        Ok(newer) => newer,
        Err(reason) => return refuse(reason),
    };
    let Some(&(top, _)) = newer.last() else {
        return refuse("current pointer를 읽을 수 없고 stamp보다 새 generation이 없습니다".into());
    };
    let tops: Vec<ContentHash> = newer
        .iter()
        .filter(|(generation, _)| *generation == top)
        .map(|(_, hash)| *hash)
        .collect();
    let [hash] = tops[..] else {
        return refuse(format!(
            "current pointer를 읽을 수 없고 stamp보다 새 generation {top}의 manifest가 {}개라 어느 것이 current였는지 \
             정할 수 없습니다",
            tops.len()
        ));
    };
    let damaged = match inspect_generation(root, project, hash) {
        Ok(_) => Vec::new(),
        Err(CacheDamage {
            loaded: Some(_),
            chunks,
            reason,
        }) => match reproduce_chunks(&chunks, &reason, files)? {
            Ok(reproduced) => reproduced,
            Err(reason) => {
                return refuse(format!(
                    "current pointer를 읽을 수 없고, stamp보다 새 generation {top}({hash})을 고칠 수 없습니다: {reason}"
                ))
            }
        },
        Err(damage) => {
            return refuse(format!(
                "current pointer를 읽을 수 없고, stamp보다 새 generation {top}({hash})을 읽을 수 없습니다: {}",
                damage.reason
            ))
        }
    };
    let write_error = |error: &dyn fmt::Display| CacheError::Write(error.to_string());
    let mut quarantined = Vec::new();
    for (kind, payload) in &damaged {
        write_repaired_chunk(root, *kind, payload, &mut quarantined)?;
    }
    let pointer = stellar_storage::generation::current::current_pointer_path(root);
    match read_current_pointer(root) {
        Err(CurrentPointerError::Missing { .. }) => {}
        Err(_) => {
            quarantine_cache_file(root, &pointer).map_err(|error| write_error(&error))?;
        }
        Ok(_) => {
            return Err(CacheError::Write(
                "cache를 고치는 사이 다른 저장이 current pointer를 썼습니다".into(),
            ))
        }
    }
    stellar_storage::generation::current::write_current_pointer(root, &hash)
        .map_err(|error| write_error(&error))?;
    match inspect_current_cache(root, project) {
        Ok(restored) => Ok(Ok(Rebuild::Restored {
            generation: restored.manifest.generation,
            manifest: restored.manifest_hash,
            chunks: damaged.len(),
        })),
        Err(still) => refuse(format!(
            "current pointer를 generation {top}({hash})으로 되돌린 뒤에도 검증하지 못했습니다: {}",
            still.reason
        )),
    }
}

/// chunk 하나를 chunk store로 씁니다: 같으면 재사용, 없으면 쓰고, 같은 자리의 손상 파일은 격리한 뒤 다시 씁니다.
fn write_repaired_chunk(
    root: &Path,
    kind: ChunkKindCode,
    payload: &[u8],
    quarantined: &mut Vec<PathBuf>,
) -> Result<(), CacheError> {
    let store = ChunkStore::new(root);
    loop {
        match store.write_chunk(kind, payload) {
            Ok(_) => return Ok(()),
            Err(ChunkStoreError::CorruptExisting { path })
                if quarantined.len() < MAX_QUARANTINE =>
            {
                let hash = ContentHash::compute(payload);
                let Some(damaged) = damaged_chunk_at(root, &hash, kind, &path) else {
                    return Err(CacheError::Write(
                        ChunkStoreError::CorruptExisting { path }.to_string(),
                    ));
                };
                quarantined.push(
                    quarantine_cache_file(root, &damaged)
                        .map_err(|error| CacheError::Write(error.to_string()))?,
                );
            }
            Err(error) => return Err(CacheError::Write(error.to_string())),
        }
    }
}

/// 원본에서 해석한 문서로 만든 cache generation 쓰기 계획([`plan_text_cache`]).
#[derive(Debug, Clone)]
pub struct TextCachePlan {
    plan: SavePlan,
    /// stamp에 쓸 원본 파일 집합 digest.
    source: ContentHash,
    /// 문서별(입력 순서) chunk id.
    document_chunks: Vec<BTreeSet<ChunkId>>,
    /// 계획할 때 current pointer를 읽을 수 없었는지(쓰기 직전에 격리).
    pointer_damaged: bool,
    /// current generation이 이미 같은 chunk 집합·root 문서·schema이면 그 generation(새 generation을 쓰지 않고 chunk만
    /// 검증·복구한 뒤 stamp를 맞춤).
    same_as_current: Option<LoadedGeneration>,
}

impl TextCachePlan {
    /// 쓰기 뒤 current manifest hash(쓰기 전에 앱 창 writer 기록에 씀). manifest를 인코딩할 수 없으면 `None`입니다.
    pub fn manifest_hash(&self) -> Option<ContentHash> {
        if let Some(current) = &self.same_as_current {
            return Some(current.manifest_hash);
        }
        self.plan
            .manifest
            .encode_with_hash()
            .ok()
            .map(|(_, hash)| hash)
    }

    /// 쓰기 뒤 current generation 번호.
    pub fn generation(&self) -> u64 {
        self.same_as_current
            .as_ref()
            .map_or(self.plan.target_generation, |current| {
                current.manifest.generation
            })
    }
}

/// [`write_text_cache`] 결과.
#[derive(Debug, Clone)]
pub struct WrittenTextCache {
    /// 새 current generation.
    pub loaded: LoadedGeneration,
    /// 문서별(계획 입력 순서) chunk id. 앱 창은 첫 문서의 것을 작업 문서가 차지한 chunk로 삼습니다.
    pub document_chunks: Vec<BTreeSet<ChunkId>>,
    /// 같은 hash 자리에 있던 손상 파일을 옮긴 격리 경로(`.stellar/cache/quarantine/` 아래).
    pub quarantined: Vec<PathBuf>,
}

/// 원본에서 해석한 문서(`documents`: 첫 root 문서와 추가 root 문서, 원본 순서)와 이미지 record로 cache generation 계획을
/// 만듭니다(ADR-0152 결정 2·6). 문서와 컴포넌트 정의(`components`)가 참조하는 이미지만 asset metadata chunk로 담습니다
/// ([`source_cache_states`], ADR-0167 결정 3). 아무것도 쓰지 않습니다.
///
/// 옛 cache chunk를 재사용 판단에 쓰지 않고 모든 chunk를 쓰기 계획에 둡니다. 이미 있는 object는 chunk store가 내용을
/// 비교해 재사용하므로(같으면 쓰지 않음) 손상 object를 검증 없이 가리키지 않습니다. 옛 current pointer가 읽히면 그 hash를
/// 쓰기 직전 base 확인에 쓰고, 그 manifest가 이 프로젝트의 것으로 읽히면 다음 번호를 씁니다(GC 보존 순서). 그 manifest가
/// 이미 같은 chunk 집합·root 문서·schema이면 새 generation을 쓰지 않고 chunk 파일만 검증·복구한 뒤 stamp를 맞춥니다. 읽을
/// 수 없는 pointer는 [`write_text_cache`]가 격리합니다.
pub fn plan_text_cache(
    root: &Path,
    project_id: StableId,
    source: &crate::document_io::session::SourceBase,
    documents: &[&DocumentModel],
    images: &BTreeMap<StableId, AssetRecord>,
    components: &ComponentLibrary,
) -> Result<TextCachePlan, CacheError> {
    let SourceCacheStates {
        states,
        roots,
        document_chunks,
    } = source_cache_states(documents, images, components)?;
    let (base_hash, base_manifest, pointer_damaged) = match read_current_pointer(root) {
        Ok(hash) => {
            let manifest = read_manifest_file(root, &hash)
                .ok()
                .filter(|manifest| manifest.project_id == project_id);
            (Some(hash), manifest, false)
        }
        Err(CurrentPointerError::Missing { .. }) => (None, None, false),
        Err(_) => (None, None, true),
    };
    let mut plan = build_save_plan(
        None,
        project_id,
        crate::migration::PRODUCT_SCHEMA_VERSION,
        &states,
        roots,
    )
    .map_err(|error| CacheError::Write(error.to_string()))?;
    plan.base_manifest_hash = base_hash;
    if let Some(base) = &base_manifest {
        plan.base_generation = Some(base.generation);
        plan.target_generation = base.generation + 1;
        plan.manifest.generation = base.generation + 1;
        plan.manifest.parent_generation = Some(base.generation);
    }
    // current를 읽을 수 없거나(손상·없음) 그 manifest를 읽을 수 없어도 남은 manifest보다 큰 번호를 씁니다.
    number_after_leftovers(root, &mut plan);
    // 원본에서 만든 의미가 current generation과 같으면 새 generation을 쓰지 않습니다(번호·GC 보존 순서를 흔들지 않음).
    // chunk 파일이 온전한지는 쓰기 단계가 확인하고 고칩니다.
    let same_as_current = match (base_hash, base_manifest) {
        (Some(hash), Some(base)) => {
            let mut pointers = base.chunk_pointers.clone();
            pointers.sort();
            let mut planned = plan.manifest.chunk_pointers.clone();
            planned.sort();
            (pointers == planned
                && base.root_document_ids == plan.manifest.root_document_ids
                && base.schema_version == plan.manifest.schema_version)
                .then_some(LoadedGeneration {
                    manifest_hash: hash,
                    manifest: base,
                })
        }
        _ => None,
    };
    Ok(TextCachePlan {
        plan,
        source: source.digest(),
        document_chunks,
        pointer_damaged,
        same_as_current,
    })
}

/// base generation 없이 쓰는 cache 저장 계획(`plan.base_generation`이 `None`)의 번호를 이 프로젝트의 읽을 수 있는
/// manifest 가운데 가장 큰 번호의 다음으로 올립니다(ADR-0152 결정 1·2). base가 있으면(base 다음 번호) 그대로 두고,
/// 남은 manifest가 없으면 첫 번호(1) 그대로입니다. manifest 파일만 읽고 chunk는 읽지 않습니다.
///
/// stamp를 함께 맞추는 쓰기(원본에서 cache를 만드는 [`plan_text_cache`], CLI·MCP 쓰기, 앱 창 저장)는 모두 이 규칙을
/// 씁니다. stamp보다 번호가 큰 manifest를 cache에만 있는 편집의 근거로 보기 때문입니다([`generations_after_stamp`]).
/// current pointer가 없거나 손상돼 base 없이 쓰는 저장이 번호 1을 쓰면 남은 옛 manifest가 새 stamp보다 번호가 커서,
/// 다음 pointer 손상 때 열기가 그 옛 generation을 cache에만 있는 편집으로 보고 고치기가 pointer를 그리로 되돌립니다(원본에
/// 저장한 편집이 되돌려짐).
pub fn number_after_leftovers(root: &Path, plan: &mut SavePlan) {
    if plan.base_generation.is_some() {
        return;
    }
    if let Some(&(highest, _)) = readable_generations(root, plan.manifest.project_id).last() {
        if highest >= plan.target_generation {
            plan.target_generation = highest + 1;
            plan.manifest.generation = highest + 1;
        }
    }
}

/// 원본 문서들을 cache chunk로 직렬화한 결과([`source_cache_states`]).
#[derive(Debug, Clone)]
pub struct SourceCacheStates {
    /// 문서 chunk와 문서·컴포넌트 정의가 참조하는 이미지 record chunk(모두 Dirty).
    pub states: Vec<LogicalChunkState>,
    /// root 문서 id(입력 순서).
    pub roots: Vec<StableId>,
    /// 문서별(입력 순서) chunk id.
    pub document_chunks: Vec<BTreeSet<ChunkId>>,
}

/// cache에 asset metadata chunk로 담을 이미지: 문서 레코드와 컴포넌트 정의 tree의 Image node가 가리키는 asset id입니다
/// (ADR-0167 결정 3). 인스턴스가 그리는 정의 안 이미지도 chunk로 record를 찾는 경로(View 내보내기, 앱 캔버스의
/// asset chunk)가 찾게 합니다. 원본에서 cache를 만드는 쓰기와 앱 창·CLI·MCP 저장이 이 판정 하나를 씁니다. 정의 node
/// payload를 풀 수 없으면 그 node는 건너뜁니다(원본 해석이 이미 검증함).
pub fn referenced_images<'a>(
    documents: impl IntoIterator<Item = &'a DocumentRecords>,
    components: &ComponentLibrary,
) -> BTreeSet<StableId> {
    let mut referenced = BTreeSet::new();
    for records in documents {
        referenced.extend(records.nodes.iter().filter_map(|node| match &node.payload {
            NodePayload::Image(image) => Some(image.asset.id()),
            _ => None,
        }));
    }
    for entry in components.iter() {
        for node in entry.tree().iter() {
            if node.kind != NodeKind::Image {
                continue;
            }
            if let Ok(NodePayload::Image(image)) = decode_payload(node.kind, &node.payload) {
                referenced.insert(image.asset.id());
            }
        }
    }
    referenced
}

/// `images` 가운데 `referenced`의 이미지 record를 asset metadata chunk(Dirty) 상태로 만듭니다(asset id 오름차순).
pub fn image_states(
    images: &BTreeMap<StableId, AssetRecord>,
    referenced: &BTreeSet<StableId>,
) -> Result<Vec<LogicalChunkState>, CacheError> {
    images
        .iter()
        .filter(|(id, _)| referenced.contains(*id))
        .map(|(id, record)| {
            Ok(LogicalChunkState::Dirty {
                chunk_id: ChunkId::from_stable_id(*id),
                kind: KIND_ASSET_METADATA,
                schema_version: 1,
                payload: record
                    .encode()
                    .map_err(|error| CacheError::Source(format!("이미지 record: {error:?}")))?,
            })
        })
        .collect()
}

/// 문서들(첫 root 문서와 추가 root 문서)을 chunk로 직렬화하고 문서와 컴포넌트 정의가 참조하는 이미지 record를 asset
/// metadata chunk로 더합니다([`referenced_images`]). 원본에서 cache를 만드는 모든 쓰기의 chunk 상태입니다:
/// [`plan_text_cache`]·[`SourceChunks`], 원본에서 읽은 snapshot 위의 CLI·MCP 쓰기(ADR-0167 결정 2).
pub fn source_cache_states(
    documents: &[&DocumentModel],
    images: &BTreeMap<StableId, AssetRecord>,
    components: &ComponentLibrary,
) -> Result<SourceCacheStates, CacheError> {
    let source_error = |error: &dyn fmt::Display| CacheError::Source(error.to_string());
    let mut states = Vec::new();
    let mut all_records = Vec::with_capacity(documents.len());
    let mut roots = Vec::with_capacity(documents.len());
    let mut document_chunks = Vec::with_capacity(documents.len());
    for document in documents {
        let records = document.to_records().map_err(|e| source_error(&e))?;
        let serialized =
            serialize_records_with_context(&records, &document.context().live(document))
                .map_err(|e| source_error(&e))?;
        document_chunks.push(
            serialized
                .chunks()
                .iter()
                .map(|chunk| chunk.chunk_id)
                .collect(),
        );
        states.extend(serialized.to_dirty_states());
        roots.push(document.document_id());
        all_records.push(records);
    }
    let referenced = referenced_images(&all_records, components);
    states.extend(image_states(images, &referenced)?);
    Ok(SourceCacheStates {
        states,
        roots,
        document_chunks,
    })
}

/// 격리를 다시 시도하는 최대 횟수(손상 파일 수 상한).
const MAX_QUARANTINE: usize = 256;

/// [`plan_text_cache`] 계획을 씁니다(ADR-0152 결정 2): chunk와 manifest → current pointer → stamp. 계획할 때 읽을 수
/// 없던 current pointer가 여전히 읽을 수 없으면 먼저 격리합니다. 같은 hash 자리에 손상 파일(주소와 내용이 맞지 않는
/// chunk·manifest, symlink·정규 파일 아님)이 있으면 덮어쓰지 않고 `.stellar/cache/quarantine/`으로 옮긴 뒤 다시 씁니다
/// (기술 아키텍처 §22.4 손상 데이터 보존). 같은 payload의 다른 kind chunk처럼 그 자리의 파일이 온전하면 격리하지 않고
/// 오류입니다. current pointer가 계획 뒤 바뀌었으면 아무것도 연결하지 않고 오류입니다(저장 base 확인). 교차 프로세스
/// 저장 잠금은 호출자가 잡습니다.
pub fn write_text_cache(root: &Path, plan: TextCachePlan) -> Result<WrittenTextCache, CacheError> {
    let write_error = |error: &dyn fmt::Display| CacheError::Write(error.to_string());
    let mut quarantined = Vec::new();
    if plan.pointer_damaged {
        let pointer = stellar_storage::generation::current::current_pointer_path(root);
        if matches!(read_current_pointer(root), Err(error) if !matches!(error, CurrentPointerError::Missing { .. }))
        {
            quarantined.push(quarantine_cache_file(root, &pointer).map_err(|e| write_error(&e))?);
        }
    }
    if let Some(current) = plan.same_as_current {
        // current generation이 이미 같은 의미입니다. chunk 파일만 검증·복구하고(없으면 쓰고, 손상이면 격리 뒤 다시 씀)
        // stamp를 맞춥니다. 그 사이 다른 writer가 current를 바꿨으면 stamp를 쓰지 않습니다.
        repair_chunks(root, &plan.plan, &mut quarantined)?;
        match read_current_pointer(root) {
            Ok(now) if now == current.manifest_hash => {}
            _ => {
                return Err(CacheError::Write(
                    "cache를 맞추는 사이 다른 저장이 current generation을 바꿨습니다".into(),
                ))
            }
        }
        write_stamp(
            root,
            &Stamp {
                source: plan.source,
                manifest: current.manifest_hash,
            },
        )
        .map_err(|error| write_error(&error))?;
        return Ok(WrittenTextCache {
            loaded: current,
            document_chunks: plan.document_chunks,
            quarantined,
        });
    }
    let mut memory = SavedGenerationState::new(None);
    quarantined.extend(
        run_save_isolating(root, &plan.plan, &mut memory).map_err(|error| match error {
            IsolatedSaveError::Run(error) => write_error(&error),
            IsolatedSaveError::Quarantine(error) => error,
        })?,
    );
    let (_, manifest_hash) = memory
        .saved()
        .ok_or_else(|| CacheError::Write("저장 결과 generation이 없습니다".into()))?;
    write_stamp(
        root,
        &Stamp {
            source: plan.source,
            manifest: manifest_hash,
        },
    )
    .map_err(|error| write_error(&error))?;
    Ok(WrittenTextCache {
        loaded: LoadedGeneration {
            manifest_hash,
            manifest: plan.plan.manifest,
        },
        document_chunks: plan.document_chunks,
        quarantined,
    })
}

/// [`run_save_isolating`] 실패.
#[derive(Debug)]
pub enum IsolatedSaveError {
    /// 저장 실패(base 확인 실패·쓰기 실패 등, 격리로 풀 수 없는 것).
    Run(SaveRunError),
    /// 손상 파일을 격리하지 못했습니다.
    Quarantine(CacheError),
}

impl fmt::Display for IsolatedSaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IsolatedSaveError::Run(error) => write!(f, "{error}"),
            IsolatedSaveError::Quarantine(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for IsolatedSaveError {}

/// 저장 계획을 씁니다(`run_save`: base 확인 → chunk → manifest → current pointer). 같은 hash 자리에 손상 파일(주소와
/// 내용이 맞지 않는 chunk·manifest)이 있어 쓰기가 거부되면 그 파일을 `.stellar/cache/quarantine/`으로 옮기고 처음부터
/// 다시 씁니다(ADR-0152 결정 2). 같은 payload의 다른 kind chunk처럼 그 자리 파일이 온전하면 격리하지 않고 오류입니다.
/// 격리한 경로를 돌려줍니다. 원본에서 cache를 만드는 모든 쓰기([`write_text_cache`], 원본에서 읽은 상태의 앱 창·CLI·MCP
/// 저장)가 씁니다(ADR-0167 결정 2). 교차 프로세스 저장 잠금은 호출자가 잡습니다.
pub fn run_save_isolating(
    root: &Path,
    plan: &SavePlan,
    memory: &mut SavedGenerationState,
) -> Result<Vec<PathBuf>, IsolatedSaveError> {
    let mut quarantined = Vec::new();
    loop {
        let error = match run_save(root, plan, memory, &CancelToken::new()) {
            Ok(()) => return Ok(quarantined),
            Err(error) => error,
        };
        let damaged = match &error {
            SaveRunError::Exec(SaveExecError::Chunk(ChunkStoreError::CorruptExisting { path })) => {
                damaged_chunk(root, plan, path)
            }
            SaveRunError::Exec(SaveExecError::Manifest(LoadError::CorruptExistingManifest {
                path,
            })) => Some(path.clone()),
            _ => None,
        };
        match damaged {
            Some(path) if quarantined.len() < MAX_QUARANTINE => {
                quarantined.push(quarantine_cache_file(root, &path).map_err(|error| {
                    IsolatedSaveError::Quarantine(CacheError::Write(error.to_string()))
                })?);
            }
            _ => return Err(IsolatedSaveError::Run(error)),
        }
    }
}

/// 계획의 chunk를 모두 chunk store로 씁니다: 이미 있고 같으면 재사용(내용 비교), 없으면 쓰고, 같은 hash 자리의 손상
/// 파일은 격리한 뒤 다시 씁니다. manifest·current pointer는 건드리지 않습니다.
fn repair_chunks(
    root: &Path,
    plan: &SavePlan,
    quarantined: &mut Vec<PathBuf>,
) -> Result<(), CacheError> {
    for write in &plan.dirty_chunks {
        write_repaired_chunk(root, write.kind, &write.payload, quarantined)?;
    }
    Ok(())
}

/// 쓰기가 거부한 chunk 자리(`path`)의 기존 파일이 손상이면 그 절대 경로를 돌려줍니다([`damaged_chunk_at`]).
fn damaged_chunk(root: &Path, plan: &SavePlan, path: &ChunkObjectPath) -> Option<PathBuf> {
    let write = plan
        .dirty_chunks
        .iter()
        .find(|write| ChunkObjectPath::for_hash(&ContentHash::compute(&write.payload)) == *path)?;
    damaged_chunk_at(
        root,
        &ContentHash::compute(&write.payload),
        write.kind,
        path,
    )
}

/// `hash`·`kind` chunk를 쓰려는데 거부된 자리(`path`)의 기존 파일이 손상이면 그 절대 경로, 진짜 충돌이면 `None`입니다.
///
/// 파일 header의 kind가 기대와 다를 때(KindMismatch)가 판단할 곳입니다. header의 kind 4 byte는 payload hash가 덮지
/// 않으므로, byte 하나가 뒤집힌 손상 파일도 "같은 payload의 다른 kind인 온전한 chunk"처럼 읽힙니다. 그래서 그 파일을
/// header의 kind로 다시 읽어 온전하고, cache의 어느 manifest가 그 (hash, kind)를 가리킬 때만 진짜 충돌로 봅니다(격리하면
/// 그 세대가 깨지므로). 가리키는 manifest가 없으면 손상(또는 아무도 쓰지 않는 파일)이라 격리합니다(ADR-0152 결정 2).
/// 정규 파일이 아니거나 다른 이유로 읽을 수 없으면 손상입니다.
fn damaged_chunk_at(
    root: &Path,
    hash: &ContentHash,
    kind: ChunkKindCode,
    path: &ChunkObjectPath,
) -> Option<PathBuf> {
    let absolute = root.join(path.to_relative_path());
    let regular = std::fs::symlink_metadata(&absolute).is_ok_and(|metadata| metadata.is_file());
    let store = ChunkStore::new(root);
    match store.read_chunk(hash, kind) {
        Err(ChunkStoreError::KindMismatch { found, .. })
            if regular
                && store.read_chunk(hash, found).is_ok()
                && manifest_references(root, hash, found) =>
        {
            None
        }
        _ => Some(absolute),
    }
}

/// cache의 manifest 파일 가운데 하나라도 `hash`·`kind` chunk를 가리키는지. 읽을 수 없는 manifest는 건너뜁니다.
fn manifest_references(root: &Path, hash: &ContentHash, kind: ChunkKindCode) -> bool {
    manifest_hashes(root).into_iter().any(|manifest| {
        read_manifest_file(root, &manifest).is_ok_and(|manifest| {
            manifest
                .chunk_pointers
                .iter()
                .any(|pointer| pointer.content_hash == *hash && pointer.kind == kind)
        })
    })
}

/// cache 격리 폴더(프로젝트 root 기준).
pub const QUARANTINE_DIR: [&str; 3] = [".stellar", "cache", "quarantine"];

/// cache 안 파일(`path`, 절대 경로)을 지우지 않고 `.stellar/cache/quarantine/`으로 옮깁니다(ADR-0152 결정 2). 이름은
/// 원래 cache 상대 경로의 구성 요소를 `_`로 잇고 시각·순번을 붙여 겹치지 않게 합니다. symlink는 따르지 않고 링크 자체를
/// 옮깁니다. 격리 폴더가 symlink이면 거부합니다.
pub fn quarantine_cache_file(root: &Path, path: &Path) -> io::Result<PathBuf> {
    let cache = QUARANTINE_DIR[..2]
        .iter()
        .fold(root.to_path_buf(), |path, part| path.join(part));
    let relative = path.strip_prefix(&cache).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "cache 밖 파일은 격리하지 않습니다",
        )
    })?;
    stellar_storage::location::ensure_cache_ignore(root)?;
    let dir = QUARANTINE_DIR
        .iter()
        .fold(root.to_path_buf(), |path, part| path.join(part));
    match std::fs::symlink_metadata(&dir) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "격리 폴더가 디렉터리가 아닙니다",
            ))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => std::fs::create_dir(&dir)?,
        Err(error) => return Err(error),
    }
    let flat = relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("_");
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    for attempt in 0..1000u32 {
        let target = dir.join(format!("{flat}.{stamp}-{attempt}"));
        if std::fs::symlink_metadata(&target).is_ok() {
            continue;
        }
        std::fs::rename(path, &target)?;
        return Ok(target);
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "격리 이름을 정하지 못했습니다",
    ))
}

/// 격리 이름(`<경로>.<UNIX 나노초>-<순번>`)에서 격리한 시각을 읽습니다.
fn quarantined_at(name: &str) -> Option<SystemTime> {
    let (_, suffix) = name.rsplit_once('.')?;
    let (nanos, _) = suffix.split_once('-')?;
    let nanos: u128 = nanos.parse().ok()?;
    let secs = u64::try_from(nanos / 1_000_000_000).ok()?;
    let sub = u32::try_from(nanos % 1_000_000_000).ok()?;
    SystemTime::UNIX_EPOCH.checked_add(std::time::Duration::new(secs, sub))
}

/// cache 격리 폴더의 항목 수(없으면 0).
pub fn quarantine_count(root: &Path) -> usize {
    let dir = QUARANTINE_DIR
        .iter()
        .fold(root.to_path_buf(), |path, part| path.join(part));
    std::fs::read_dir(dir).map_or(0, |entries| entries.flatten().count())
}

/// materialize한 Git snapshot(비공개 임시 폴더)의 cache를 준비합니다: 옛 배치를 옮기고([`migrate_layout`]), 원본이
/// 있으면 원본에서 cache를 만듭니다([`rebuild_from_text`]). 원본도 옛 배치도 없으면 아무것도 하지 않습니다(저장소
/// loader가 pointer 누락을 보고). snapshot은 이 프로세스만 쓰므로 잠금을 잡지 않습니다. 사용자 작업 트리에는 쓰지
/// 마십시오(작업 트리는 [`text_snapshot`]).
pub fn prepare_snapshot(root: &Path) -> Result<Rebuild, CacheError> {
    Ok(prepare_snapshot_with(root, SnapshotStore::user().as_ref())?.rebuild())
}

/// [`prepare_snapshot_with`] 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotCache {
    /// 같은 key의 보관 generation을 옮겨 놓았습니다(원본을 해석하지 않음).
    Reused {
        /// generation 번호.
        generation: u64,
        /// manifest hash.
        manifest: ContentHash,
    },
    /// 원본에서 만들었거나([`Rebuild::Rebuilt`]) 만들 것이 없었습니다.
    Built(Rebuild),
}

impl SnapshotCache {
    /// [`Rebuild`]로 본 결과(재사용도 cache를 맞춘 것이므로 [`Rebuild::Rebuilt`]).
    pub fn rebuild(self) -> Rebuild {
        match self {
            SnapshotCache::Reused {
                generation,
                manifest,
            } => Rebuild::Rebuilt {
                generation,
                manifest,
            },
            SnapshotCache::Built(rebuild) => rebuild,
        }
    }
}

/// [`prepare_snapshot`]에 보관소를 직접 준 버전(`None`이면 재사용하지 않음). 시험과 측정이 씁니다.
pub fn prepare_snapshot_with(
    root: &Path,
    store: Option<&SnapshotStore>,
) -> Result<SnapshotCache, CacheError> {
    migrate_layout(root)?;
    snapshot_from_text(root, store)
}

/// cache가 없는 snapshot이면 보관 generation을 먼저 찾고, 없으면 원본에서 만든 뒤 보관합니다(ADR-0138 결정 1).
/// snapshot에 이미 cache가 있으면(옛 배치를 옮김) 그 다음 번호로 잇는 결과가 입력에만 달린 값이 아니므로 보관소를
/// 쓰지 않습니다. current pointer 없이 manifest만 남은 경우도 그 다음 번호로 잇기 때문에([`plan_text_cache`]) 같습니다.
fn snapshot_from_text(
    root: &Path,
    store: Option<&SnapshotStore>,
) -> Result<SnapshotCache, CacheError> {
    let disk = observe(root).map_err(|error| CacheError::Source(error.to_string()))?;
    let reusable = match (store, disk.plan, disk.current, &disk.text) {
        (Some(store), OpenPlan::FromText, None, Some(text)) if manifest_hashes(root).is_empty() => {
            let project = project_id(root)?;
            let source = text.base.digest();
            SnapshotKey::new(project, source).map(|key| (store, key, project, source))
        }
        _ => None,
    };
    let Some((store, key, project, source)) = reusable else {
        return Ok(SnapshotCache::Built(rebuild_observed(
            root,
            disk,
            CacheEdits::Keep,
        )?));
    };
    if let Some((generation, manifest)) = store.restore(&key, root, project, source) {
        return Ok(SnapshotCache::Reused {
            generation,
            manifest,
        });
    }
    let built = rebuild_observed(root, disk, CacheEdits::Keep)?;
    if let Rebuild::Rebuilt { manifest, .. } = built {
        // 보관 실패는 다음 snapshot이 원본에서 다시 만들 뿐입니다.
        let _ = store.publish(&key, root, project, manifest, SystemTime::now());
    }
    Ok(SnapshotCache::Built(built))
}

/// 쓸 수 없는 Git 사본(library cache entry처럼 commit 하나를 읽기 전용으로 materialize한 폴더)에 옛 배치만 있으면, 옛
/// 배치 파일을 비공개 임시 폴더로 복사하고 그 안에서 cache 위치로 옮긴 사본을 돌려줍니다. 새 위치에 cache가 있거나 옛
/// 배치가 없으면 `None`(그 폴더를 그대로 읽음)입니다. ADR-0122 이전에 commit된 library(텍스트 원본이 아직 담지 못하는
/// Property·Slot 정의의 component library chunk)를 읽는 호환 경로이고, 원래 폴더는 바꾸지 않습니다.
pub fn legacy_view(root: &Path) -> Result<Option<crate::private_temp::PrivateTempDir>, CacheError> {
    let legacy_current = root
        .join(stellar_storage::location::LEGACY_DIR)
        .join(stellar_storage::location::CURRENT_FILE);
    if stellar_storage::generation::current::current_pointer_path(root).exists()
        || !legacy_current.is_file()
    {
        return Ok(None);
    }
    crate::cache_convert::legacy_copy(root, &std::env::temp_dir()).map(Some)
}

/// 작업 트리 `root`의 `stellar.yaml`과 텍스트 원본만 `parent` 아래 비공개 임시 폴더로 복사하고 그 안에 cache를
/// 만듭니다. 작업 트리의 cache가 원본과 짝인지와 관계없이 원본(Git 원본)의 의미로 엽니다. 원본이 없으면 `None`입니다.
/// 작업 트리는 읽기만 합니다. 다만 중단된 원본 저장이 남아 있으면 섞인 파일을 복사하지 않도록 먼저 복구합니다(ADR-0152
/// 결정 5).
pub fn text_snapshot(
    root: &Path,
    parent: &Path,
) -> Result<Option<crate::private_temp::PrivateTempDir>, CacheError> {
    crate::document_io::session::recover_interrupted_saves(root).map_err(|error| {
        CacheError::Source(crate::document_io::session::ObserveError::Journal(error).to_string())
    })?;
    let Some(files) = read_source(root).map_err(|error| CacheError::Source(error.to_string()))?
    else {
        return Ok(None);
    };
    let temp = crate::private_temp::PrivateTempDir::create_in(parent, "stellar-text-snapshot")
        .map_err(|error| CacheError::Write(error.to_string()))?;
    let write = |relative: &Path, bytes: &[u8]| -> Result<(), CacheError> {
        let path = temp.path().join(relative);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|error| CacheError::Write(error.to_string()))?;
        }
        std::fs::write(&path, bytes).map_err(|error| CacheError::Write(error.to_string()))
    };
    let manifest =
        stellar_storage::source_file::read(&root.join(MANIFEST_FILE), MAX_INPUT_BYTES as u64)
            .map_err(|error| CacheError::Manifest(error.to_string()))?;
    write(Path::new(MANIFEST_FILE), &manifest)?;
    let design = Path::new(crate::document_io::session::DESIGN_DIR);
    for (relative, text) in &files.files {
        write(&design.join(relative), text.as_bytes())?;
    }
    snapshot_from_text(temp.path(), SnapshotStore::user().as_ref())?;
    Ok(Some(temp))
}

/// [`collect_garbage`] 결과.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GcReport {
    /// 보존한 manifest(current·최근 정상 세대·stamp 짝).
    pub retained: Vec<ContentHash>,
    /// 지운 파일 수.
    pub deleted: usize,
    /// 보존 세대가 참조해 남긴 파일 수.
    pub kept_reachable: usize,
    /// 유예 시간 안이라 남긴 파일 수.
    pub kept_in_grace: usize,
    /// 지우지 못해 다음 실행으로 넘긴 경로.
    pub carry_over: Vec<PathBuf>,
    /// 유예 시간이 지나 지운 격리 파일 수(`.stellar/cache/quarantine/`, ADR-0152 결정 2).
    pub quarantine_deleted: usize,
}

/// cache `generations/`의 manifest 파일 hash(이름이 `<algo>-<hex>.starmanifest` 형식인 것만, 정렬). 내용은 읽지 않습니다.
fn manifest_hashes(root: &Path) -> Vec<ContentHash> {
    let dir = cache_dir(root).join(stellar_storage::location::GENERATIONS_DIR);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut hashes: Vec<ContentHash> = entries
        .flatten()
        .filter_map(|entry| {
            entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_suffix(".starmanifest"))
                .and_then(|stem| stem.split_once('-'))
                .and_then(|(algo, hex)| format!("{algo}:{hex}").parse::<ContentHash>().ok())
        })
        .collect();
    hashes.sort();
    hashes
}

/// 이 프로젝트의 읽을 수 있는 manifest 목록(번호, hash 순). manifest 파일의 hash·형식·project id만 확인하고 chunk는 보지
/// 않습니다.
fn readable_generations(root: &Path, project_id: StableId) -> Vec<(u64, ContentHash)> {
    let mut out: Vec<(u64, ContentHash)> = manifest_hashes(root)
        .into_iter()
        .filter_map(|hash| {
            read_manifest_file(root, &hash)
                .ok()
                .filter(|manifest| manifest.project_id == project_id)
                .map(|manifest| (manifest.generation, hash))
        })
        .collect();
    out.sort();
    out
}

/// cache의 정상 세대 목록(번호, manifest hash). 읽을 수 없거나 다른 프로젝트 세대는 뺍니다.
fn valid_generations(root: &Path, project_id: StableId) -> Vec<(u64, ContentHash)> {
    let mut out: Vec<(u64, ContentHash)> = manifest_hashes(root)
        .into_iter()
        .filter_map(|hash| {
            verify_generation(root, &hash, project_id)
                .ok()
                .map(|loaded| (loaded.manifest.generation, hash))
        })
        .collect();
    out.sort();
    out
}

/// 보존 정책 밖의 cache manifest·chunk를 지웁니다(V.7, ADR-0122 결정 4).
///
/// 보존: current 세대, 정상 세대 가운데 최근 `keep_recent_generations`개, stamp가 가리키는 세대와 번호가 그와 같거나 큰
/// 정상 세대(ADR-0167 결정 5). stamp와 번호가 같거나 큰 manifest는 정상 세대가 아니어도 manifest 파일만 남깁니다(chunk는
/// 표시하지 않음, 손상된 current와 같음). mark(V.7.2)한
/// 집합에 없는 파일만 유예 시간(`grace_period_seconds`)이 지난 뒤 지웁니다. cache가 Git 밖이라 지워도 Git 추적
/// 파일은 바뀌지 않습니다. 보존 세대 manifest를 읽을 수 없으면 아무것도 지우지 않습니다(과잉 삭제 방지). 교차
/// 프로세스 저장 잠금은 호출자가 잡습니다.
pub fn collect_garbage(
    root: &Path,
    policy: &RetentionPolicy,
    now: SystemTime,
) -> Result<GcReport, CacheError> {
    let project_id = project_id(root)?;
    let valid = valid_generations(root, project_id);
    let current = read_current_pointer(root).ok();
    let current_generation = current.and_then(|hash| {
        valid
            .iter()
            .find(|(_, valid)| *valid == hash)
            .map(|(number, _)| *number)
    });
    let numbers = retained_generations(
        policy,
        &RetentionInput {
            current: current_generation,
            valid_generations: valid.iter().map(|(number, _)| *number).collect(),
            recovery_generation: None,
        },
    );
    let mut retained: BTreeSet<ContentHash> = valid
        .iter()
        .filter(|(number, _)| numbers.contains(number))
        .map(|(_, hash)| *hash)
        .collect();
    let mut kept_files: Vec<ContentHash> = Vec::new();
    if let Some(stamp) = crate::document_io::session::read_stamp(root) {
        // stamp와 번호가 같거나 큰 manifest 파일은 정상 세대가 아니어도(chunk 누락) 남깁니다. 고치기의 계보 판정
        // ([`stamp_lineage`])은 chunk를 보지 않고 읽히는 manifest를 모두 세므로, 같은 번호에서 갈라진 계보의 manifest를
        // 지우면 그 계보의 다음 manifest가 stamp에서 이어진 것처럼 보이고, cache에만 편집을 이어 쓴 사슬의 사이 manifest를
        // 지우면 사슬이 끊깁니다(ADR-0167 결정 5). 그 chunk는 표시하지 않습니다(되돌릴 때 `restore_current`가 검사함).
        let readable = readable_generations(root, project_id);
        if let Some(&(number, _)) = readable.iter().find(|(_, hash)| *hash == stamp.manifest) {
            kept_files.extend(
                readable
                    .iter()
                    .filter(|(other, _)| *other >= number)
                    .map(|(_, hash)| *hash),
            );
        }
        if let Some(&(paired, _)) = valid.iter().find(|(_, hash)| *hash == stamp.manifest) {
            retained.insert(stamp.manifest);
            // stamp보다 번호가 큰 정상 세대(원본에 없는 편집을 cache에만 쓴 사슬)도 남깁니다. current pointer가 손상되면
            // 고치기가 그 사슬이 stamp에 닿는지 보고 되돌리기 때문입니다(ADR-0167 결정 5). stamp와 같은 번호의 다른 정상
            // 세대(같은 번호에서 갈라진 계보)도 남깁니다. 지우면 그 계보의 다음 manifest가 stamp에서 이어진 것처럼
            // 보입니다. stamp를 맞추는 다음 쓰기가 번호를 넘기면 보존에서 빠집니다.
            retained.extend(
                valid
                    .iter()
                    .filter(|(number, _)| *number >= paired)
                    .map(|(_, hash)| *hash),
            );
        }
    }
    // 손상된 current도 진단 자료로 보존합니다(retention 정책과 같음). mark는 읽을 수 있는 세대만 합니다.
    let retained: Vec<ContentHash> = retained.into_iter().collect();
    let mut reachable =
        mark_reachable(root, &retained).map_err(|error| CacheError::Write(error.to_string()))?;
    if let Some(current) = current {
        reachable.insert(current);
    }
    reachable.extend(kept_files);
    let outcome = sweep_unreferenced(root, &reachable, policy, now);
    let mut carry_over = outcome.carry_over;
    let quarantine_deleted = sweep_quarantine(root, policy, now, &mut carry_over);
    Ok(GcReport {
        retained,
        deleted: outcome.deleted.len(),
        kept_reachable: outcome.kept_reachable,
        kept_in_grace: outcome.kept_in_grace,
        carry_over,
        quarantine_deleted,
    })
}

/// 격리 폴더에서 유예 시간이 지난 항목을 지웁니다(cache 손상 자료는 진단용이라 cache와 같은 유예 뒤 지움). 지우지
/// 못한 항목은 `carry_over`에 더합니다. 지운 수를 돌려줍니다.
fn sweep_quarantine(
    root: &Path,
    policy: &RetentionPolicy,
    now: SystemTime,
    carry_over: &mut Vec<PathBuf>,
) -> usize {
    let dir = QUARANTINE_DIR
        .iter()
        .fold(root.to_path_buf(), |path, part| path.join(part));
    if std::fs::symlink_metadata(&dir).map_or(true, |metadata| !metadata.is_dir()) {
        return 0;
    }
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return 0;
    };
    let grace = std::time::Duration::from_secs(policy.grace_period_seconds);
    let mut deleted = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        // rename은 수정 시각을 바꾸지 않으므로 격리한 시각은 이름에서 읽습니다([`quarantine_cache_file`]).
        let at = entry
            .file_name()
            .to_str()
            .and_then(quarantined_at)
            .or_else(|| metadata.modified().ok());
        let old = at
            .and_then(|at| now.duration_since(at).ok())
            .is_some_and(|age| age >= grace);
        if !old {
            continue;
        }
        let removed = if metadata.is_dir() {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        match removed {
            Ok(()) => deleted += 1,
            Err(_) => carry_over.push(path),
        }
    }
    deleted
}

/// Git index에서 옛 배치 경로(`design/current`·`design/generations/`·`design/objects/`)를 뺍니다
/// (`git rm -r --cached`). 작업 트리와 HEAD는 바꾸지 않으므로 다음 commit이 옛 cache를 Git에서 지웁니다.
///
/// 작업 트리에 텍스트 원본이 있을 때만 뺍니다. 원본이 없으면 Git에 남은 옛 cache가 그 프로젝트의 유일한 Git
/// 원본이라 그대로 둡니다(빈 목록). 돌려주는 값은 index에서 뺀 경로(프로젝트 root 기준 `/` 경로)입니다. `root`가
/// 저장소 안 하위 폴더여도 Git pathspec은 `root` 기준으로 해석됩니다.
///
/// 옛 배치를 텍스트 원본으로 바꾼 직후([`converted_marker`]가 있음)에는 같은 index 갱신에서 원본 파일을 먼저 index에
/// 넣습니다(`git add`). 그래야 다음 commit이 옛 배치 삭제와 새 원본을 함께 담아 Git 원본이 끊기지 않습니다. 그 뒤 변환
/// 표시를 지우고 작업 트리의 옛 배치를 cache로 옮깁니다(옛 pointer는 버림, [`migrate_working_tree_with`]).
pub fn untrack_legacy(git: &GatedGitRunner, root: &Path) -> Result<Vec<String>, CacheError> {
    let run = |args: Vec<&str>| -> Result<Vec<u8>, CacheError> {
        let output = git
            .run(&argv(args), root)
            .map_err(|error| CacheError::Git(error.to_string()))?;
        if !output.success() {
            return Err(CacheError::Git(
                String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            ));
        }
        Ok(output.stdout)
    };
    let Some(source) = read_source(root).map_err(|error| CacheError::Source(error.to_string()))?
    else {
        return Ok(Vec::new());
    };
    let converted = converted_marker(root);
    if let Some(marker) = converted {
        if legacy_pointer_digest(root).is_some_and(|pointer| pointer != marker) {
            return Err(CacheError::LegacyChanged);
        }
        let paths: Vec<String> = source
            .files
            .keys()
            .map(|path| {
                format!(
                    ":(literal){}/{path}",
                    crate::document_io::session::DESIGN_DIR
                )
            })
            .collect();
        let mut add = vec!["add", "--"];
        add.extend(paths.iter().map(String::as_str));
        run(add)?;
    }
    let mut list = vec!["ls-files", "-z", "--cached", "--"];
    list.extend(LEGACY_PATHS);
    // 저장소 root면 이미 읽은 index를 다시 씁니다. 하위 폴더면 `root` 기준 pathspec으로 묻습니다.
    let listed =
        match read_located_index(git, root).map_err(|error| CacheError::Git(error.to_string()))? {
            Some(index) => {
                let (entries, unmerged) = (&index.entries, &index.unmerged);
                let paths = entries.iter().map(|e| &e.path);
                let mut listed = Vec::new();
                for path in paths.chain(unmerged.iter().map(|e| &e.path)) {
                    let path = path.as_bytes();
                    if LEGACY_PATHS.iter().any(|legacy| {
                        path.strip_prefix(legacy.trim_end_matches('/').as_bytes())
                            .is_some_and(|rest| rest.is_empty() || rest.starts_with(b"/"))
                    }) {
                        listed.extend_from_slice(path);
                        listed.push(0);
                    }
                }
                listed
            }
            None => run(list)?,
        };
    if !listed.is_empty() {
        let mut remove = vec!["rm", "-r", "-q", "--cached", "--ignore-unmatch", "--"];
        remove.extend(LEGACY_PATHS);
        run(remove)?;
    }
    if converted.is_some() {
        clear_converted_marker(root).map_err(|error| CacheError::Write(error.to_string()))?;
        transfer_legacy_layout(root, LegacyTransfer::Move, LegacyPointer::Drop)
            .map_err(CacheError::Legacy)?;
    }
    let mut paths: Vec<String> = listed
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| String::from_utf8_lossy(path).into_owned())
        .collect();
    paths.sort();
    paths.dedup();
    Ok(paths)
}
