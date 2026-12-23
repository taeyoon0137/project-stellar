//! 디스크에 저장된 프로젝트 loader (XIV.2.7, XIV.11.2 연결).
//!
//! Git snapshot provider(XIV.2)의 [`DiskProjectLoader`]를 Stellar 프로젝트 열기 경로로 구현합니다.
//! WorkingTree snapshot([`read_working_tree_project`])과 conflict 세 snapshot(base·ours·theirs)은 모두
//! 이 loader로 **디스크에 저장된 파일**만 읽어 엽니다. 편집기의 저장 대기 메모리 상태(autosave 전 편집)는
//! loader 입력에 존재하지 않으므로, snapshot과 Git status는 같은 기준
//! ([`SnapshotBasis::SavedFilesOnDisk`](stellar_git_porcelain::snapshot::working_tree::SnapshotBasis))입니다.
//!
//! 열기 순서([`SavedProjectLoader::open`]):
//! 1. `stellar.yaml`을 제한 YAML(IV.1.2)로 읽고 스키마(IV.1.1)를 검증해 project id(IV.2.3)를 얻습니다.
//! 2. 저장소가 읽을 파일(current pointer, generation manifest, manifest가 가리키는 모든 chunk)의 종류와
//!    크기를 **읽기 전에** 검사합니다(아래 "비신뢰 입력").
//! 3. current pointer → manifest → chunk 존재 순으로 검증하고(V.4.4) DocumentManifest chunk만
//!    읽습니다(V.6.6 lazy open).
//! 4. 문서 내용(ViewTree·subtree)은 요청할 때 [`SavedProject::load_document`]로 읽습니다(VI.10.3).
//! 5. generation schema를 제품 migration 정책([`MigrationPolicy`])으로 판정합니다(IX.11.21). 같은 schema는
//!    그대로, 낮은 schema는 경로가 있으면 메모리에서만 migration해 읽기 전용으로 열고, 경로가 없거나 높은
//!    schema는 거부합니다. 열기는 디스크를 쓰지 않고 migration 결과를 자동 commit하지 않습니다. Git
//!    snapshot(HEAD·Index·commit·merge base)도 이 경로로 열리므로 옛 schema snapshot은 메모리에서 최신
//!    schema로 맞춰 비교·병합됩니다.
//!
//! `.git`은 요구하지 않습니다. materialize된 virtual project(XIV.2.6)에는 `.git`이 없기 때문입니다.
//!
//! # 비신뢰 입력
//!
//! conflict의 theirs side처럼 materialize된 snapshot은 사용자가 checkout하지 않은 Git 객체에서 온
//! 비신뢰 입력입니다. 저장소 파일이 장치·FIFO이거나 거대하면 읽기가 멈추거나 메모리를 무한히 쓰므로:
//!
//! - `stellar.yaml`은 symlink를 따르지 않고, 정규 파일만 loader 상한([`MAX_INPUT_BYTES`])까지만
//!   읽습니다. 검사한 파일과 연 파일이 다르면(검사 뒤 교체) 거부합니다. 검사 뒤 FIFO·장치로 바뀌어도
//!   열기에서 멈추지 않도록 macOS에서는 non-blocking·no-follow로 엽니다(macOS 밖 unix는 flag 없이 열어
//!   그 사이 FIFO로 바뀌면 열기가 writer를 기다릴 수 있음, Linux 등은 아직 지원 대상이 아님).
//! - 저장소 파일은 정규 파일이어야 하고 [`StorageReadLimits`] 상한 이하여야 합니다. 디렉터리 구성
//!   요소는 디렉터리여야 합니다.
//! - [`StorageLinkPolicy::Reject`](materialize된 snapshot)는 `design/` 아래 저장소 경로의 어느 구성
//!   요소든 symlink면 거부합니다. snapshot 밖(절대 경로 대상 포함) 파일을 읽지 않게 합니다.
//!   [`StorageLinkPolicy::Follow`](사용자 작업 트리)는 symlink를 전면 허용하는 기술 아키텍처 19.3에
//!   따라 symlink를 따르되 최종 대상의 종류·크기는 같은 규칙으로 검사합니다.
//!
//! 저장소 파일은 저장소 crate가 경로로 다시 열기 때문에 검사와 읽기 사이의 교체(TOCTOU)는 막지
//! 못합니다. materialize된 snapshot은 소유자 전용 session 디렉터리(XVI.7.5) 안에 있어 같은 사용자의
//! 프로세스만 이 틈을 쓸 수 있습니다. 검사한 manifest와 실제로 연 manifest가 다르면
//! [`SavedProjectError::StorageChanged`]로 거부합니다. 검사 단계가 manifest를 한 번 더 읽으므로 열기
//! 비용은 manifest 읽기·디코딩 한 번만큼 늘어납니다.
//!
//! 이 loader는 디스크 bytes를 바꾸지 않습니다(읽기 전용).

pub mod head;

use std::collections::BTreeSet;
use std::fmt;
use std::fs::File;
use std::io;
use std::path::{Component, Path, PathBuf};

use stellar_core_types::ids::StableId;
use stellar_git_porcelain::ops::GitOpError;
use stellar_git_porcelain::snapshot::working_tree::{
    read_working_tree_snapshot, DiskProjectLoader, WorkingTreeSnapshot,
};
use stellar_git_porcelain::trust::GatedGitRunner;
use stellar_storage::chunk::path::ChunkObjectPath;
use stellar_storage::generation::current::{current_pointer_path, read_current_pointer};
use stellar_storage::generation::lazy::{LazyGeneration, LazyLoadError, NoopRecorder};
use stellar_storage::generation::loader::{manifest_path, verify_generation, LoadError};
use stellar_storage::generation::manifest::GenerationManifest;

use crate::document_io::load::{load_document_from_generation, LoadDocumentError, LoadedDocument};
use crate::document_io::manifest::DocumentManifestChunk;
use crate::identity::parse_project_id;
use crate::manifest::{Manifest, ManifestError};
use crate::migration::{
    decide, InMemoryMigrationError, MigratedGeneration, MigrationPolicy, SchemaDecision,
    SchemaRejection,
};
use crate::probe::read_at_most;
use crate::root::MANIFEST_FILE;
use crate::yaml::loader::MAX_INPUT_BYTES;
use crate::yaml::{load_restricted, LoaderError, LoaderErrorKind};

/// 저장소 파일 크기 상한 기본값: current pointer(형식상 정확히 72 bytes).
pub const DEFAULT_MAX_CURRENT_POINTER_BYTES: u64 = 1024;

/// 저장소 파일 크기 상한 기본값: generation manifest 한 개.
///
/// 제품 예산이 아니라 비신뢰 입력 방어 상한입니다. chunk pointer 하나가 수십 bytes라 백만 개 이상의
/// chunk를 담을 수 있습니다.
pub const DEFAULT_MAX_MANIFEST_BYTES: u64 = 64 * 1024 * 1024;

/// 저장소 파일 크기 상한 기본값: chunk 파일 한 개.
///
/// 제품 예산이 아니라 비신뢰 입력 방어 상한입니다. chunk 분할 임계치(ADR-0012, 256 KiB)의 1,000배
/// 이상이라 분할할 수 없는 큰 의미 단위도 담습니다.
pub const DEFAULT_MAX_CHUNK_BYTES: u64 = 256 * 1024 * 1024;

/// 저장소(`design/`) 경로의 symlink 처리 규칙.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageLinkPolicy {
    /// symlink를 따릅니다(사용자 작업 트리, 기술 아키텍처 19.3). 최종 대상의 종류·크기는 검사합니다.
    Follow,
    /// 저장소 경로 구성 요소가 symlink면 거부합니다(materialize된 snapshot, 비신뢰 Git 객체).
    Reject,
}

/// loader가 읽는 저장소 파일의 크기 상한(bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StorageReadLimits {
    /// `design/current` 상한.
    pub current_pointer_bytes: u64,
    /// generation manifest 파일 하나의 상한.
    pub manifest_bytes: u64,
    /// chunk 파일 하나의 상한.
    pub chunk_bytes: u64,
}

impl Default for StorageReadLimits {
    fn default() -> StorageReadLimits {
        StorageReadLimits {
            current_pointer_bytes: DEFAULT_MAX_CURRENT_POINTER_BYTES,
            manifest_bytes: DEFAULT_MAX_MANIFEST_BYTES,
            chunk_bytes: DEFAULT_MAX_CHUNK_BYTES,
        }
    }
}

/// 디스크에서 연 저장된 프로젝트.
#[derive(Debug)]
pub struct SavedProject {
    /// 검증한 `stellar.yaml`.
    pub manifest: Manifest,
    /// 매니페스트의 project id.
    pub project_id: StableId,
    /// 검증한 current generation(DocumentManifest chunk까지 읽음). 디스크의 원본 schema 그대로입니다.
    pub generation: LazyGeneration,
    /// 열기 판정(IX.11.21). [`SchemaDecision::Current`]가 아니면 편집 저장하지 않습니다.
    pub schema: SchemaDecision,
    /// 낮은 schema를 메모리에서 migration한 결과. 문서 읽기는 이 결과를 씁니다.
    pub migrated: Option<MigratedGeneration>,
}

impl SavedProject {
    /// current generation 번호.
    pub fn generation_number(&self) -> u64 {
        self.generation.manifest().generation
    }

    /// 저장된 문서 id(DocumentManifest chunk 순서).
    pub fn document_ids(&self) -> Result<Vec<StableId>, LoadDocumentError> {
        if let Some(migrated) = &self.migrated {
            return migrated.document_ids();
        }
        self.generation
            .document_manifest_records()
            .map(|(pointer, payload)| {
                DocumentManifestChunk::decode_for_schema(pointer.schema_version, payload)
                    .map(|manifest| manifest.definition.id)
                    .map_err(LoadDocumentError::Manifest)
            })
            .collect()
    }

    /// 저장된 문서 하나를 디스크 chunk에서 로드합니다(그 문서의 chunk만 읽음).
    pub fn load_document(&self, document: StableId) -> Result<LoadedDocument, LoadDocumentError> {
        if let Some(migrated) = &self.migrated {
            return migrated.load_document(document);
        }
        load_document_from_generation(&self.generation, document, &mut NoopRecorder)
    }
}

/// 저장소 파일·디렉터리 검사 실패 이유.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageEntryProblem {
    /// symlink라 따르지 않음([`StorageLinkPolicy::Reject`]).
    Symlink,
    /// 디렉터리여야 하는 구성 요소가 디렉터리가 아님.
    NotDirectory,
    /// 정규 파일이 아님(디렉터리·FIFO·장치·socket 등).
    NotFile,
    /// 크기 상한 초과.
    TooLarge {
        /// 파일 크기.
        len: u64,
        /// 상한.
        limit: u64,
    },
    /// metadata 읽기 실패.
    Io {
        /// io 오류 종류.
        kind: io::ErrorKind,
    },
}

impl fmt::Display for StorageEntryProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StorageEntryProblem::Symlink => f.write_str("symlink라 따르지 않습니다"),
            StorageEntryProblem::NotDirectory => f.write_str("디렉터리가 아닙니다"),
            StorageEntryProblem::NotFile => f.write_str("정규 파일이 아닙니다"),
            StorageEntryProblem::TooLarge { len, limit } => {
                write!(f, "크기 {len} bytes가 상한 {limit} bytes를 넘습니다")
            }
            StorageEntryProblem::Io { kind } => write!(f, "metadata 읽기 실패: {kind:?}"),
        }
    }
}

/// 저장된 프로젝트 열기 실패.
#[derive(Debug)]
pub enum SavedProjectError {
    /// `stellar.yaml`이 symlink라 따르지 않음.
    ManifestSymlink,
    /// `stellar.yaml`이 정규 파일이 아님(디렉터리·FIFO·장치 등).
    ManifestNotFile,
    /// 검사한 `stellar.yaml`과 연 파일이 다름(검사 뒤 교체).
    ManifestChanged,
    /// `stellar.yaml` 읽기 실패.
    ManifestRead {
        /// io 오류 종류.
        kind: io::ErrorKind,
    },
    /// `stellar.yaml` 제한 YAML 문법 오류(크기 상한 초과 포함).
    ManifestSyntax(LoaderError),
    /// 매니페스트 스키마 오류.
    ManifestSchema(ManifestError),
    /// `project.id`가 UUID 형식이 아님.
    InvalidProjectId {
        /// 매니페스트의 원문 값.
        id: String,
    },
    /// 저장소 파일·디렉터리가 읽기 규칙에 맞지 않음(읽기 전 거부).
    StorageEntry {
        /// 프로젝트 root 기준 상대 경로(`/` 구분).
        path: String,
        /// 거부 이유.
        problem: StorageEntryProblem,
    },
    /// 검사한 generation과 연 generation이 다름(검사 중 저장소 변경).
    StorageChanged,
    /// 저장소(generation) 열기 실패(V.4.4).
    Storage(LazyLoadError),
    /// generation schema를 열 수 없음(IX.11.21: 새 버전 또는 migration 경로 없음).
    Schema(SchemaRejection),
    /// 낮은 schema의 메모리 migration 실패(디스크는 바뀌지 않음).
    Migration(InMemoryMigrationError),
}

impl fmt::Display for SavedProjectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SavedProjectError::ManifestSymlink => {
                write!(f, "{MANIFEST_FILE}이 symlink라 따르지 않습니다")
            }
            SavedProjectError::ManifestNotFile => {
                write!(f, "{MANIFEST_FILE}이 정규 파일이 아닙니다")
            }
            SavedProjectError::ManifestChanged => {
                write!(f, "{MANIFEST_FILE}이 검사 뒤 다른 파일로 바뀌었습니다")
            }
            SavedProjectError::ManifestRead { kind } => {
                write!(f, "{MANIFEST_FILE} 읽기 실패: {kind:?}")
            }
            SavedProjectError::ManifestSyntax(e) => write!(f, "{MANIFEST_FILE} 손상: {e}"),
            SavedProjectError::ManifestSchema(e) => write!(f, "매니페스트 스키마 오류: {e}"),
            SavedProjectError::InvalidProjectId { id } => {
                write!(f, "project.id가 UUID가 아닙니다: {id:?}")
            }
            SavedProjectError::StorageEntry { path, problem } => {
                write!(f, "저장소 항목 {path}: {problem}")
            }
            SavedProjectError::StorageChanged => {
                f.write_str("저장소가 검사 중 바뀌어 검사한 generation과 다릅니다")
            }
            SavedProjectError::Storage(e) => write!(f, "저장소 열기 실패: {e}"),
            SavedProjectError::Schema(e) => write!(f, "{e}"),
            SavedProjectError::Migration(e) => write!(f, "메모리 migration 실패: {e}"),
        }
    }
}

impl std::error::Error for SavedProjectError {}

/// 디스크에 저장된 파일로 프로젝트를 여는 loader(읽기 전용).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SavedProjectLoader {
    links: StorageLinkPolicy,
    limits: StorageReadLimits,
    migrations: MigrationPolicy,
}

impl Default for SavedProjectLoader {
    fn default() -> SavedProjectLoader {
        SavedProjectLoader::new()
    }
}

impl SavedProjectLoader {
    /// 사용자 작업 트리용 loader를 만듭니다: symlink를 따르고([`StorageLinkPolicy::Follow`]) 기본
    /// 크기 상한을 씁니다.
    pub fn new() -> SavedProjectLoader {
        SavedProjectLoader {
            links: StorageLinkPolicy::Follow,
            limits: StorageReadLimits::default(),
            migrations: MigrationPolicy::PRODUCT,
        }
    }

    /// materialize된 snapshot(비신뢰 Git 객체)용 loader를 만듭니다: 저장소 경로의 symlink를
    /// 거부합니다([`StorageLinkPolicy::Reject`]).
    pub fn for_materialized_snapshot() -> SavedProjectLoader {
        SavedProjectLoader {
            links: StorageLinkPolicy::Reject,
            limits: StorageReadLimits::default(),
            migrations: MigrationPolicy::PRODUCT,
        }
    }

    /// 크기 상한을 바꾼 loader.
    pub fn with_limits(self, limits: StorageReadLimits) -> SavedProjectLoader {
        SavedProjectLoader { limits, ..self }
    }

    /// migration 정책을 바꾼 loader(옛 schema fixture 시험용). 제품 열기는 [`MigrationPolicy::PRODUCT`]입니다.
    pub fn with_migrations(self, migrations: MigrationPolicy) -> SavedProjectLoader {
        SavedProjectLoader { migrations, ..self }
    }

    /// migration 정책.
    pub fn migrations(&self) -> MigrationPolicy {
        self.migrations
    }

    /// symlink 규칙.
    pub fn link_policy(&self) -> StorageLinkPolicy {
        self.links
    }

    /// 크기 상한.
    pub fn limits(&self) -> StorageReadLimits {
        self.limits
    }

    /// `root`의 저장된 프로젝트를 엽니다: 매니페스트 → 저장소 파일 검사 → current generation(V.4.4).
    pub fn open(&self, root: &Path) -> Result<SavedProject, SavedProjectError> {
        let manifest = read_manifest(root)?;
        let project_id = parse_project_id(&manifest.project.id).ok_or_else(|| {
            SavedProjectError::InvalidProjectId {
                id: manifest.project.id.clone(),
            }
        })?;
        let checked = self.check_storage(root, project_id)?;
        let generation = LazyGeneration::open(root, project_id, &mut NoopRecorder)
            .map_err(SavedProjectError::Storage)?;
        if generation.manifest() != &checked {
            return Err(SavedProjectError::StorageChanged);
        }
        let schema = decide(generation.manifest().schema_version, &self.migrations);
        let migrated = match schema {
            SchemaDecision::Current => None,
            SchemaDecision::MigrateInMemory { .. } => Some(
                MigratedGeneration::from_lazy(&generation, &self.migrations)
                    .map_err(SavedProjectError::Migration)?,
            ),
            SchemaDecision::Reject(rejection) => return Err(SavedProjectError::Schema(rejection)),
        };
        Ok(SavedProject {
            manifest,
            project_id,
            generation,
            schema,
            migrated,
        })
    }

    /// 저장소가 읽을 파일을 읽기 전에 검사하고, 검사한 current manifest를 돌려줍니다.
    ///
    /// 파일이 없으면 그 항목 검사를 건너뛰고 저장소의 typed 오류(V.4.4: pointer·manifest·chunk 누락)를
    /// 그대로 씁니다. 저장소 검증 실패도 [`SavedProjectError::Storage`]로 보고합니다.
    fn check_storage(
        &self,
        root: &Path,
        project_id: StableId,
    ) -> Result<GenerationManifest, SavedProjectError> {
        let load_error = |e: LoadError| SavedProjectError::Storage(LazyLoadError::Load(e));
        let mut guard = StorageGuard::new(root, self.links);
        guard.check_file(
            &storage_components(&current_pointer_path(Path::new(""))),
            self.limits.current_pointer_bytes,
        )?;
        let manifest_hash = read_current_pointer(root)
            .map_err(LoadError::CurrentPointer)
            .map_err(load_error)?;
        guard.check_file(
            &storage_components(&manifest_path(Path::new(""), &manifest_hash)),
            self.limits.manifest_bytes,
        )?;
        let loaded = verify_generation(root, &manifest_hash, project_id).map_err(load_error)?;
        for pointer in &loaded.manifest.chunk_pointers {
            let chunk = ChunkObjectPath::for_hash(&pointer.content_hash).to_relative_path();
            guard.check_file(&storage_components(&chunk), self.limits.chunk_bytes)?;
        }
        Ok(loaded.manifest)
    }
}

impl DiskProjectLoader for SavedProjectLoader {
    type Project = SavedProject;
    type Error = SavedProjectError;

    fn load_saved_project(&self, worktree_root: &Path) -> Result<SavedProject, SavedProjectError> {
        self.open(worktree_root)
    }
}

/// 저장소 상대 경로를 구성 요소 문자열 목록으로 바꿉니다(저장소 경로는 hash 기반 ASCII뿐).
fn storage_components(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

/// 저장소 경로 검사기. 같은 디렉터리 구성 요소는 한 번만 검사합니다.
struct StorageGuard<'a> {
    root: &'a Path,
    links: StorageLinkPolicy,
    checked_dirs: BTreeSet<String>,
}

impl<'a> StorageGuard<'a> {
    fn new(root: &'a Path, links: StorageLinkPolicy) -> StorageGuard<'a> {
        StorageGuard {
            root,
            links,
            checked_dirs: BTreeSet::new(),
        }
    }

    /// `components`(root 기준) 경로가 `limit` bytes 이하 정규 파일인지 검사합니다.
    ///
    /// 항목이 없으면 통과합니다(저장소가 누락을 typed 오류로 보고). [`StorageLinkPolicy::Reject`]는
    /// 디렉터리 구성 요소마다 symlink를 따르지 않고 디렉터리인지 검사합니다.
    fn check_file(&mut self, components: &[String], limit: u64) -> Result<(), SavedProjectError> {
        let Some((last, dirs)) = components.split_last() else {
            return Ok(());
        };
        let mut relative = String::new();
        let mut path = self.root.to_path_buf();
        for dir in dirs {
            push_component(&mut relative, &mut path, dir);
            if self.links == StorageLinkPolicy::Follow || self.checked_dirs.contains(&relative) {
                continue;
            }
            let Some(meta) = self.metadata(&path, &relative)? else {
                return Ok(());
            };
            if !meta.is_dir() {
                return Err(entry_error(&relative, StorageEntryProblem::NotDirectory));
            }
            self.checked_dirs.insert(relative.clone());
        }
        push_component(&mut relative, &mut path, last);
        let Some(meta) = self.metadata(&path, &relative)? else {
            return Ok(());
        };
        if !meta.is_file() {
            return Err(entry_error(&relative, StorageEntryProblem::NotFile));
        }
        if meta.len() > limit {
            return Err(entry_error(
                &relative,
                StorageEntryProblem::TooLarge {
                    len: meta.len(),
                    limit,
                },
            ));
        }
        Ok(())
    }

    /// 규칙에 맞는 metadata(Reject는 symlink를 따르지 않음). 없으면 `None`.
    fn metadata(
        &self,
        path: &Path,
        relative: &str,
    ) -> Result<Option<std::fs::Metadata>, SavedProjectError> {
        let result = match self.links {
            StorageLinkPolicy::Follow => std::fs::metadata(path),
            StorageLinkPolicy::Reject => std::fs::symlink_metadata(path),
        };
        match result {
            Ok(meta) if meta.file_type().is_symlink() => {
                Err(entry_error(relative, StorageEntryProblem::Symlink))
            }
            Ok(meta) => Ok(Some(meta)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(entry_error(
                relative,
                StorageEntryProblem::Io { kind: e.kind() },
            )),
        }
    }
}

fn push_component(relative: &mut String, path: &mut PathBuf, component: &str) {
    if !relative.is_empty() {
        relative.push('/');
    }
    relative.push_str(component);
    path.push(component);
}

fn entry_error(relative: &str, problem: StorageEntryProblem) -> SavedProjectError {
    SavedProjectError::StorageEntry {
        path: relative.to_string(),
        problem,
    }
}

/// `stellar.yaml`을 symlink를 따르지 않고 loader 상한까지만 읽어 검증합니다.
///
/// 정규 파일만 엽니다(FIFO·장치에서 멈추지 않음). 검사(lstat)와 열기 사이에 FIFO·장치·symlink로 바뀌어도
/// 열기가 멈추지 않도록 macOS에서는 `O_NONBLOCK | O_NOFOLLOW`로 엽니다([`open_manifest`]). 연 handle이
/// 검사한 파일과 다르면(검사 뒤 교체) 거부하고, 크기 확인 뒤 파일이 자라도 상한 + 1 바이트에서 읽기를
/// 멈춥니다.
fn read_manifest(root: &Path) -> Result<Manifest, SavedProjectError> {
    read_manifest_checked(root, |_| {})
}

/// [`read_manifest`] 본체. `after_check`는 lstat 검사와 열기 사이에 불립니다(테스트가 그 사이 교체를
/// 재현하는 지점이며, 실제 경로는 아무것도 하지 않음).
fn read_manifest_checked(
    root: &Path,
    after_check: impl FnOnce(&Path),
) -> Result<Manifest, SavedProjectError> {
    let read_error = |e: io::Error| SavedProjectError::ManifestRead { kind: e.kind() };
    let path = root.join(MANIFEST_FILE);
    let meta = std::fs::symlink_metadata(&path).map_err(read_error)?;
    if meta.file_type().is_symlink() {
        return Err(SavedProjectError::ManifestSymlink);
    }
    if !meta.is_file() {
        return Err(SavedProjectError::ManifestNotFile);
    }
    let limit = u64::try_from(MAX_INPUT_BYTES).unwrap_or(u64::MAX);
    if meta.len() > limit {
        return Err(manifest_too_large(Some(meta.len())));
    }
    after_check(&path);
    let file = match open_manifest(&path) {
        Ok(file) => file,
        // 검사 때 정규 파일이던 경로가 symlink로 바뀜.
        Err(e) if is_symlink_refusal(&e) => return Err(SavedProjectError::ManifestChanged),
        Err(e) => return Err(read_error(e)),
    };
    let opened = file.metadata().map_err(read_error)?;
    if !opened.is_file() || !same_file(&meta, &opened) {
        return Err(SavedProjectError::ManifestChanged);
    }
    let bytes = read_at_most(file, MAX_INPUT_BYTES)
        .map_err(read_error)?
        .ok_or_else(|| manifest_too_large(None))?;
    parse_manifest_bytes(bytes)
}

fn parse_manifest_bytes(bytes: Vec<u8>) -> Result<Manifest, SavedProjectError> {
    let text = String::from_utf8(bytes).map_err(|_| SavedProjectError::ManifestRead {
        kind: io::ErrorKind::InvalidData,
    })?;
    let value = load_restricted(&text).map_err(SavedProjectError::ManifestSyntax)?;
    Manifest::from_yaml(&value).map_err(SavedProjectError::ManifestSchema)
}

/// macOS `<sys/fcntl.h>`·`<sys/errno.h>` 값(SDK header로 확인).
#[cfg(target_os = "macos")]
mod open_flags {
    pub const O_NONBLOCK: i32 = 0x0000_0004;
    pub const O_NOFOLLOW: i32 = 0x0000_0100;
    pub const ELOOP: i32 = 62;
}

/// `stellar.yaml`을 읽기 전용으로 엽니다.
///
/// macOS에서는 `O_NONBLOCK`(FIFO·장치로 바뀌어도 writer·장치를 기다리지 않음, 정규 파일 읽기에는 영향
/// 없음)과 `O_NOFOLLOW`(마지막 구성 요소 symlink를 따르지 않음)를 줍니다. 다른 unix는 flag 값이
/// 플랫폼·아키텍처마다 달라 주지 않고, 열기 뒤 handle 검사만 합니다(모듈 문서의 남은 한계).
fn open_manifest(path: &Path) -> io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(open_flags::O_NONBLOCK | open_flags::O_NOFOLLOW);
    }
    options.open(path)
}

/// [`open_manifest`]가 symlink 때문에 거부한 오류인지(macOS `ELOOP`).
fn is_symlink_refusal(e: &io::Error) -> bool {
    #[cfg(target_os = "macos")]
    {
        e.raw_os_error() == Some(open_flags::ELOOP)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = e;
        false
    }
}

/// 검사한 metadata와 연 handle의 metadata가 같은 파일인지(unix: device + inode).
#[cfg(unix)]
fn same_file(checked: &std::fs::Metadata, opened: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    checked.dev() == opened.dev() && checked.ino() == opened.ino()
}

/// 비-unix(Windows, ADR-0006 보류)는 파일 식별 비교를 하지 않습니다.
#[cfg(not(unix))]
fn same_file(_checked: &std::fs::Metadata, _opened: &std::fs::Metadata) -> bool {
    true
}

/// loader와 같은 `input-too-large` 오류.
fn manifest_too_large(declared: Option<u64>) -> SavedProjectError {
    let message = match declared {
        Some(bytes) => format!("입력이 {bytes} bytes로 상한 {MAX_INPUT_BYTES} bytes를 넘습니다"),
        None => format!("입력이 상한 {MAX_INPUT_BYTES} bytes를 넘습니다"),
    };
    SavedProjectError::ManifestSyntax(LoaderError {
        kind: LoaderErrorKind::InputTooLarge,
        line: 0,
        col: 0,
        message,
    })
}

/// 디스크 기준 WorkingTree snapshot을 실제 프로젝트 loader로 읽습니다(XIV.2.7).
///
/// 파일 목록은 Git이 아는 작업 트리 파일, 프로젝트는 [`SavedProjectLoader::new`]가 같은 root에서 연
/// 저장된 프로젝트입니다. 둘 다 디스크에 저장된 파일 기준이며 편집기 메모리 상태는 포함하지 않습니다.
pub fn read_working_tree_project(
    git: &GatedGitRunner,
    worktree_root: &Path,
) -> Result<WorkingTreeSnapshot<SavedProject, SavedProjectError>, GitOpError> {
    read_working_tree_snapshot(git, worktree_root, &SavedProjectLoader::new())
}
