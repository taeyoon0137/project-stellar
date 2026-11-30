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
//! | [`rebuild_from_text`] | 원본과 짝이 아니거나 손상된 cache를 원본에서 다시 만듦(짝이면 모든 chunk를 검증, [`verify_current_cache`]) | clone 직후·Git pull 뒤 `stellar cache rebuild`, materialize한 Git snapshot |
//! | [`plan_text_cache`]·[`write_text_cache`] | 원본에서 해석한 문서로 cache generation·stamp를 씀(옛 chunk를 검증 없이 잇지 않고 손상 파일은 격리) | [`rebuild_from_text`], 앱 창의 원본에서 읽은 열기 |
//! | [`quarantine_cache_file`] | cache 안 손상 파일을 지우지 않고 `.stellar/cache/quarantine/`으로 옮김 | [`write_text_cache`] |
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
use stellar_document::model::DocumentModel;
use stellar_document::records::NodePayload;
use stellar_git_porcelain::runner::argv;
use stellar_git_porcelain::trust::GatedGitRunner;
use stellar_storage::chunk::id::ChunkId;
use stellar_storage::chunk::kinds::KIND_ASSET_METADATA;
use stellar_storage::chunk::path::ChunkObjectPath;
use stellar_storage::chunk::planner::LogicalChunkState;
use stellar_storage::chunk::store::{ChunkStore, ChunkStoreError};
use stellar_storage::gc::mark::mark_reachable;
use stellar_storage::gc::retention::{retained_generations, RetentionInput, RetentionPolicy};
use stellar_storage::gc::sweep::sweep_unreferenced;
use stellar_storage::generation::current::{read_current_pointer, CurrentPointerError};
use stellar_storage::generation::loader::{
    load_current_generation, read_manifest_file, verify_generation, LoadError, LoadedGeneration,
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
    let bytes =
        stellar_storage::source_file::read(&root.join(MANIFEST_FILE), MAX_INPUT_BYTES as u64)
            .map_err(|error| CacheError::Manifest(error.to_string()))?;
    let text =
        std::str::from_utf8(&bytes).map_err(|error| CacheError::Manifest(error.to_string()))?;
    let value = load_restricted(text).map_err(|error| CacheError::Manifest(error.to_string()))?;
    let manifest =
        Manifest::from_yaml(&value).map_err(|error| CacheError::Manifest(error.to_string()))?;
    parse_project_id(&manifest.project.id)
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
    /// 텍스트 원본이 없습니다(옛 chunk 프로젝트 또는 빈 폴더). 쓰지 않았습니다.
    NoTextSource,
}

/// 원본과 짝이 아닌 cache를 텍스트 원본에서 다시 만듭니다(clone 직후 cache가 없을 때, Git pull·checkout 뒤, cache가
/// 손상됐을 때).
///
/// 열기 계획([`OpenPlan`])이 [`OpenPlan::FromText`]이면 다시 만듭니다. [`OpenPlan::Cache`]·[`OpenPlan::Forward`]이면
/// stamp 짝만 믿지 않고 current generation의 모든 chunk를 읽어 검증하고([`verify_current_cache`]), 검증이 실패하면
/// 원본에서 다시 만듭니다(ADR-0059 결정 3, ADR-0152 결정 2). 원본 문서를 chunk로 직렬화하고 문서가 참조하는 이미지
/// record를 asset metadata chunk로 더해 새 generation을 쓴 뒤(옛 current가 읽히면 그 다음 번호) stamp를 씁니다
/// ([`plan_text_cache`]·[`write_text_cache`]). 원본이 Git 원본이라 옛 cache chunk를 검증 없이 이어 쓰지 않습니다. 교차
/// 프로세스 저장 잠금은 호출자가 잡습니다(materialize한 비공개 snapshot은 잠금 대상이 아님). 원본 파일은 쓰지 않습니다.
pub fn rebuild_from_text(root: &Path) -> Result<Rebuild, CacheError> {
    let disk = observe(root).map_err(|error| CacheError::Source(error.to_string()))?;
    rebuild_observed(root, disk)
}

/// [`rebuild_from_text`] 본체(관찰한 디스크 상태에서).
fn rebuild_observed(
    root: &Path,
    disk: crate::document_io::session::DiskSource,
) -> Result<Rebuild, CacheError> {
    match disk.plan {
        OpenPlan::Migrate | OpenPlan::Empty => return Ok(Rebuild::NoTextSource),
        OpenPlan::Cache | OpenPlan::Forward => {
            if verify_current_cache(root, project_id(root)?).is_ok() {
                return Ok(Rebuild::Fresh);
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
    let plan = plan_text_cache(root, project_id, &files.base, &documents, &library.images)?;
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
    let loaded = load_current_generation(root, project_id).map_err(|error| error.to_string())?;
    let store = ChunkStore::new(root);
    for pointer in &loaded.manifest.chunk_pointers {
        store
            .read_chunk(&pointer.content_hash, pointer.kind)
            .map_err(|error| error.to_string())?;
    }
    Ok(loaded)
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
/// 만듭니다(ADR-0152 결정 2·6). 문서가 참조하는 이미지만 asset metadata chunk로 담습니다. 아무것도 쓰지 않습니다.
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
) -> Result<TextCachePlan, CacheError> {
    let source_error = |error: &dyn fmt::Display| CacheError::Source(error.to_string());
    let mut states = Vec::new();
    let mut referenced: BTreeSet<StableId> = BTreeSet::new();
    let mut roots = Vec::with_capacity(documents.len());
    let mut document_chunks = Vec::with_capacity(documents.len());
    for document in documents {
        let records = document.to_records().map_err(|e| source_error(&e))?;
        referenced.extend(records.nodes.iter().filter_map(|node| match &node.payload {
            NodePayload::Image(image) => Some(image.asset.id()),
            _ => None,
        }));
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
    }
    for (id, record) in images.iter().filter(|(id, _)| referenced.contains(*id)) {
        states.push(LogicalChunkState::Dirty {
            chunk_id: ChunkId::from_stable_id(*id),
            kind: KIND_ASSET_METADATA,
            schema_version: 1,
            payload: record
                .encode()
                .map_err(|error| CacheError::Source(format!("이미지 record: {error:?}")))?,
        });
    }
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
    loop {
        let error = match run_save(root, &plan.plan, &mut memory, &CancelToken::new()) {
            Ok(()) => break,
            Err(error) => error,
        };
        let damaged = match &error {
            SaveRunError::Exec(SaveExecError::Chunk(ChunkStoreError::CorruptExisting { path })) => {
                damaged_chunk(root, &plan.plan, path)
            }
            SaveRunError::Exec(SaveExecError::Manifest(LoadError::CorruptExistingManifest {
                path,
            })) => Some(path.clone()),
            _ => None,
        };
        match damaged {
            Some(path) if quarantined.len() < MAX_QUARANTINE => {
                quarantined.push(quarantine_cache_file(root, &path).map_err(|e| write_error(&e))?);
            }
            _ => return Err(write_error(&error)),
        }
    }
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

/// 계획의 chunk를 모두 chunk store로 씁니다: 이미 있고 같으면 재사용(내용 비교), 없으면 쓰고, 같은 hash 자리의 손상
/// 파일은 격리한 뒤 다시 씁니다. manifest·current pointer는 건드리지 않습니다.
fn repair_chunks(
    root: &Path,
    plan: &SavePlan,
    quarantined: &mut Vec<PathBuf>,
) -> Result<(), CacheError> {
    let store = ChunkStore::new(root);
    for write in &plan.dirty_chunks {
        loop {
            match store.write_chunk(write.kind, &write.payload) {
                Ok(_) => break,
                Err(ChunkStoreError::CorruptExisting { path })
                    if quarantined.len() < MAX_QUARANTINE =>
                {
                    let Some(damaged) = damaged_chunk(root, plan, &path) else {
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
    Ok(())
}

/// 쓰기가 거부한 chunk 자리(`path`)의 기존 파일이 손상이면 그 절대 경로를 돌려줍니다. 같은 payload의 다른 kind로 온전한
/// chunk(진짜 충돌)이면 `None`입니다(격리하면 그 chunk를 쓰는 다른 세대가 깨지므로).
fn damaged_chunk(root: &Path, plan: &SavePlan, path: &ChunkObjectPath) -> Option<PathBuf> {
    let write = plan
        .dirty_chunks
        .iter()
        .find(|write| ChunkObjectPath::for_hash(&ContentHash::compute(&write.payload)) == *path)?;
    let absolute = root.join(path.to_relative_path());
    let regular = std::fs::symlink_metadata(&absolute).is_ok_and(|metadata| metadata.is_file());
    let hash = ContentHash::compute(&write.payload);
    match ChunkStore::new(root).read_chunk(&hash, write.kind) {
        Err(ChunkStoreError::KindMismatch { .. }) if regular => None,
        _ => Some(absolute),
    }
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
/// 쓰지 않습니다.
fn snapshot_from_text(
    root: &Path,
    store: Option<&SnapshotStore>,
) -> Result<SnapshotCache, CacheError> {
    let disk = observe(root).map_err(|error| CacheError::Source(error.to_string()))?;
    let reusable = match (store, disk.plan, disk.current, &disk.text) {
        (Some(store), OpenPlan::FromText, None, Some(text)) => {
            let project = project_id(root)?;
            let source = text.base.digest();
            SnapshotKey::new(project, source).map(|key| (store, key, project, source))
        }
        _ => None,
    };
    let Some((store, key, project, source)) = reusable else {
        return Ok(SnapshotCache::Built(rebuild_observed(root, disk)?));
    };
    if let Some((generation, manifest)) = store.restore(&key, root, project, source) {
        return Ok(SnapshotCache::Reused {
            generation,
            manifest,
        });
    }
    let built = rebuild_observed(root, disk)?;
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

/// cache의 정상 세대 목록(번호, manifest hash). 읽을 수 없거나 다른 프로젝트 세대는 뺍니다.
fn valid_generations(root: &Path, project_id: StableId) -> Vec<(u64, ContentHash)> {
    let dir = cache_dir(root).join(stellar_storage::location::GENERATIONS_DIR);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(hash) = name
            .to_str()
            .and_then(|name| name.strip_suffix(".starmanifest"))
            .and_then(|stem| stem.split_once('-'))
            .and_then(|(algo, hex)| format!("{algo}:{hex}").parse::<ContentHash>().ok())
        else {
            continue;
        };
        if let Ok(loaded) = verify_generation(root, &hash, project_id) {
            out.push((loaded.manifest.generation, hash));
        }
    }
    out.sort();
    out
}

/// 보존 정책 밖의 cache manifest·chunk를 지웁니다(V.7, ADR-0122 결정 4).
///
/// 보존: current 세대, 정상 세대 가운데 최근 `keep_recent_generations`개, stamp가 가리키는 세대. mark(V.7.2)한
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
    if let Some(stamp) = crate::document_io::session::read_stamp(root) {
        if valid.iter().any(|(_, hash)| *hash == stamp.manifest) {
            retained.insert(stamp.manifest);
        }
    }
    // 손상된 current도 진단 자료로 보존합니다(retention 정책과 같음). mark는 읽을 수 있는 세대만 합니다.
    let retained: Vec<ContentHash> = retained.into_iter().collect();
    let mut reachable =
        mark_reachable(root, &retained).map_err(|error| CacheError::Write(error.to_string()))?;
    if let Some(current) = current {
        reachable.insert(current);
    }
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
    let listed = run(list)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_retention_reads_the_repository_config() {
        let policy = default_retention();
        assert!(policy.keep_recent_generations >= 1);
    }
}

#[cfg(test)]
mod working_tree_tests {
    use super::*;

    /// 텍스트 원본 없이 옛 배치만 있으면, 변환을 고르지 않았을 때는 거부하고(Refuse) 변환할 수 없을 때도 거부합니다
    /// (여기서는 읽을 수 없는 pointer). 어느 쪽이든 옛 파일은 작업 트리에 그대로 남습니다.
    #[test]
    fn legacy_layout_without_a_text_source_is_left_in_place() {
        let dir = std::env::temp_dir().join(format!("stellar-legacy-guard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("design/generations")).unwrap();
        std::fs::write(dir.join("design/current"), b"legacy pointer").unwrap();
        let error = migrate_working_tree_with(&dir, LegacyLayout::Refuse).unwrap_err();
        assert!(matches!(error, CacheError::LegacyWithoutSource), "{error}");
        assert!(migrate_working_tree(&dir).is_err(), "변환할 수 없음");
        assert!(
            dir.join("design/current").is_file(),
            "옛 pointer가 그대로 남음"
        );
        assert!(dir.join("design/generations").is_dir());
        assert!(
            !dir.join(".stellar/cache/chunks").exists(),
            "cache로 옮기지 않음"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
