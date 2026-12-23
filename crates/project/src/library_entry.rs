//! library root 검증기: ProjectProbe와 storage validator의 제품 구현 (XV.3.4, XV.6.2, ADR-0119 결정 1).
//!
//! [`stellar_dependencies::entry_validation::LibraryProjectValidator`]를 이 crate의 실제 매니페스트 parser·root
//! 검증기·storage loader·텍스트 원본 codec으로 구현합니다. 의존성 crate는 core-types에만 의존하므로 검증 순서와 거부
//! 정책만 갖고, 실제 판정은 여기서 합니다.
//!
//! root 종류([`LibraryRootKind`])마다 probe가 다릅니다.
//!
//! | 종류 | probe | 이유 |
//! |---|---|---|
//! | [`LibraryRootKind::CacheEntry`] | `stellar.yaml` 정규 파일(symlink 거부) → 제한 loader → 매니페스트 스키마 | materialize한 cache entry에는 `.git`이 없음(XV.3.3). root 검증(IV.2.2)의 `.git` 요구만 뺀 같은 parser |
//! | [`LibraryRootKind::Checkout`] | [`probe_project`](IV.5.1) 그대로 | local override·worktree는 실제 Git 작업 폴더 |
//!
//! 두 probe 모두 `stellar.yaml`이 없으면 일반 Git 저장소(또는 일반 폴더)로 거부하고, 문법·스키마 오류와 UUID가 아닌
//! `project.id`는 손상 매니페스트로 거부합니다.
//!
//! storage validator는 library가 가진 저장 데이터를 모두 검사합니다.
//!
//! 1. **chunk generation**(`design/current`가 있을 때): current pointer → manifest(hash 주소·project id) → 모든
//!    chunk를 [`ChunkStore::read_chunk`]로 읽어 envelope·payload hash까지 확인합니다(V.4.4 loader는 chunk 존재만
//!    확인하므로 bytes 손상까지 보려면 읽어야 함). component library chunk는 해석까지 합니다(Property·Slot을 가진
//!    정의는 아직 텍스트 원본으로 쓸 수 없어 이 chunk에 있음, ADR-0088 결정 2).
//! 2. **텍스트 원본**(ADR-0088, Git 원본): `design/document.stellar.yaml`이 있으면 원본 파일 집합 전체를 해석하고
//!    ([`session::decode_source`]), 없으면 컴포넌트 원본(`design/components/`)만 해석합니다
//!    ([`component_source::read_project_library`], 외부 symlink 내용은 읽지 않음).
//!
//! generation component library와 텍스트 컴포넌트 원본이 함께 정의를 담으면 손상입니다. 저장 데이터가 하나도 없는
//! library(매니페스트만 있음)는 export가 없는 정상 library입니다.
//!
//! library의 컴포넌트가 owner인 Component Context(requirement·component provision·Slot 공개 목록)와 그 항목이 가리키는
//! key 선언은 root 문서의 Context(`design/context.stellar.yaml` 또는 generation `context-set` chunk)에 있습니다. reader는
//! 그 부분을 [`LibraryRoot::context`]로 함께 돌려줍니다(ADR-0161 결정 7). 그래서 library로 받은 컴포넌트가 Context
//! 선언을 잃지 않습니다.

use std::io;
use std::path::Path;

use std::collections::{BTreeMap, BTreeSet};
use stellar_core_types::ids::StableId;
use stellar_dependencies::declaration::LibraryId;
use stellar_dependencies::entry_validation::{
    LibraryProbeFailure, LibraryProjectValidator, ProbedLibrary, StorageValidationFailure,
};

use stellar_document::component::definition::{ComponentEntry, ComponentLibrary};
use stellar_document::context::key::ContextScope;
use stellar_document::context::provision::{ContextOwner, ContextProvision};
use stellar_document::context::set::ContextSet;
use stellar_document::expressions::ast::ReferenceTarget;
use stellar_storage::chunk::kinds::KIND_COMPONENT_LIBRARY;
use stellar_storage::chunk::kinds::KIND_CONTEXT_SET;
use stellar_storage::chunk::store::ChunkStore;
use stellar_storage::generation::current::current_pointer_path;
use stellar_storage::generation::loader::{load_current_generation, LoadError};

use crate::document_io::component_source;
use crate::document_io::session;
use crate::document_io::source_v4::token::TokenSetSource;
use crate::document_io::text_source::TextSourceError;
use crate::identity::parse_project_id;
use crate::manifest::Manifest;
use crate::path_resolver::ExternalAccess;
use crate::probe::{probe_project, read_at_most, ProbeError};
use crate::root::{RootError, MANIFEST_FILE};
use crate::yaml::load_restricted;
use crate::yaml::loader::MAX_INPUT_BYTES;

/// 검증할 library root의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryRootKind {
    /// 공용 cache에 materialize한 entry(`.git` 없음, 읽기 전용).
    CacheEntry,
    /// 실제 Git 작업 폴더(local override·linked worktree).
    Checkout,
}

/// 제품 library root 검증기.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectLibraryValidator {
    kind: LibraryRootKind,
}

impl ProjectLibraryValidator {
    /// cache entry 검증기.
    pub fn cache_entry() -> ProjectLibraryValidator {
        ProjectLibraryValidator {
            kind: LibraryRootKind::CacheEntry,
        }
    }

    /// Git 작업 폴더 검증기.
    pub fn checkout() -> ProjectLibraryValidator {
        ProjectLibraryValidator {
            kind: LibraryRootKind::Checkout,
        }
    }

    /// root 종류.
    pub fn kind(&self) -> LibraryRootKind {
        self.kind
    }
}

impl LibraryProjectValidator for ProjectLibraryValidator {
    fn probe(&mut self, root: &Path) -> Result<ProbedLibrary, LibraryProbeFailure> {
        let manifest = match self.kind {
            LibraryRootKind::CacheEntry => probe_cache_entry(root)?,
            LibraryRootKind::Checkout => probe_project(root).map_err(probe_failure)?.manifest,
        };
        let project_id = manifest
            .project
            .id
            .parse::<LibraryId>()
            .map_err(|_| LibraryProbeFailure::CorruptManifest)?;
        Ok(ProbedLibrary {
            project_id,
            schema_version: manifest.schema_version,
        })
    }

    fn validate_storage(
        &mut self,
        root: &Path,
        project_id: LibraryId,
    ) -> Result<(), StorageValidationFailure> {
        validate_library_storage(root, project_id)
    }
}

/// [`ProbeError`] → probe 실패 분류.
fn probe_failure(error: ProbeError) -> LibraryProbeFailure {
    match error {
        ProbeError::Root(RootError::MissingManifest) => LibraryProbeFailure::NotAStellarProject,
        // 매니페스트는 있지만 Git 작업 폴더가 아님: local override는 Git 작업 폴더여야 합니다.
        ProbeError::Root(RootError::MissingGit) => LibraryProbeFailure::NotAStellarProject,
        ProbeError::ManifestRead { kind } => LibraryProbeFailure::Io { kind },
        ProbeError::ManifestSyntax(_) | ProbeError::ManifestSchema(_) => {
            LibraryProbeFailure::CorruptManifest
        }
    }
}

/// cache entry probe: `stellar.yaml` 정규 파일을 loader 상한까지만 읽어 실제 parser로 해석합니다.
fn probe_cache_entry(root: &Path) -> Result<Manifest, LibraryProbeFailure> {
    let path = root.join(MANIFEST_FILE);
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(LibraryProbeFailure::NotAStellarProject)
        }
        Err(e) => return Err(LibraryProbeFailure::Io { kind: e.kind() }),
    };
    // cache entry는 symlink를 만들지 않습니다(XV.3.3). 정규 파일이 아니면 손상입니다.
    if !meta.is_file() {
        return Err(LibraryProbeFailure::CorruptManifest);
    }
    let file =
        std::fs::File::open(&path).map_err(|e| LibraryProbeFailure::Io { kind: e.kind() })?;
    let bytes = read_at_most(file, MAX_INPUT_BYTES)
        .map_err(|e| LibraryProbeFailure::Io { kind: e.kind() })?
        .ok_or(LibraryProbeFailure::CorruptManifest)?;
    let text = String::from_utf8(bytes).map_err(|_| LibraryProbeFailure::CorruptManifest)?;
    let value = load_restricted(&text).map_err(|_| LibraryProbeFailure::CorruptManifest)?;
    Manifest::from_yaml(&value).map_err(|_| LibraryProbeFailure::CorruptManifest)
}

/// library 저장 데이터(chunk generation·텍스트 원본)를 검증합니다.
///
/// export 공급자([`SourceExports`](crate::library_exports::SourceExports))와 같은 reader
/// ([`read_library_root`])를 씁니다.
pub fn validate_library_storage(
    root: &Path,
    project_id: LibraryId,
) -> Result<(), StorageValidationFailure> {
    read_library_root(root, project_id)
        .map(|_| ())
        .map_err(|error| match error {
            LibraryRootError::Storage(failure) => failure,
            LibraryRootError::Text(_) | LibraryRootError::Conflict => {
                StorageValidationFailure::TextSource
            }
        })
}

/// library root 저장 데이터 읽기 실패.
#[derive(Debug)]
pub enum LibraryRootError {
    /// chunk generation(current pointer·manifest·chunk) 검증 실패.
    Storage(StorageValidationFailure),
    /// 텍스트 원본을 해석할 수 없음.
    Text(TextSourceError),
    /// generation component library와 텍스트 컴포넌트 원본이 함께 정의를 담음.
    Conflict,
}

/// library root에서 읽은 resource.
#[derive(Debug, Clone, PartialEq)]
pub struct LibraryRoot {
    /// 컴포넌트 정의.
    pub components: ComponentLibrary,
    /// token set.
    pub token_sets: Vec<TokenSetSource>,
    /// library 컴포넌트가 owner인 Component Context와 그 항목·`library` scope가 가리키는 key 선언([`library_context`]).
    pub context: ContextSet,
}

/// 문서 Context `set`에서 `components`의 컴포넌트가 owner인 부분을 고릅니다(ADR-0161 결정 7): 그 컴포넌트의 requirement,
/// owner가 그 컴포넌트인 provision, 그 컴포넌트 Slot의 공개 목록, 그리고 이 항목들이 가리키는 key(provision 값 식이 읽는
/// key 포함)와 `library` scope key의 선언. View owner provision과 그 밖의 key는 빠집니다.
pub fn library_context(set: &ContextSet, components: &ComponentLibrary) -> ContextSet {
    select_context(set, components.iter(), true, &owned_provisions(set))
}

/// 문서 Context `set`에서 컴포넌트 `entry` 하나가 owner인 Context 선언을 고릅니다(ADR-0165 결정 2): 그 컴포넌트의
/// requirement, owner가 그 컴포넌트인 provision, 그 컴포넌트 Slot의 공개 목록과 이 항목들이 가리키는 key(provision 값
/// 식이 읽는 key 포함)의 선언입니다. [`library_context`]와 달리 아무 항목도 가리키지 않는 `library` scope key는 넣지
/// 않습니다. export index가 컴포넌트마다 싣는 선언입니다([`crate::library_exports`]).
pub fn component_context(set: &ContextSet, entry: &ComponentEntry) -> ContextSet {
    select_context(set, [entry], false, &owned_provisions(set))
}

/// library 컴포넌트마다 [`component_context`]를 고릅니다(컴포넌트 StableId → 선언). provision 목록은 한 번만 훑습니다.
pub fn component_contexts(
    set: &ContextSet,
    components: &ComponentLibrary,
) -> BTreeMap<StableId, ContextSet> {
    let owned = owned_provisions(set);
    components
        .iter()
        .map(|entry| {
            (
                entry.definition().id,
                select_context(set, [entry], false, &owned),
            )
        })
        .collect()
}

/// 컴포넌트 owner provision(owner 컴포넌트 → provision, provision StableId 순).
fn owned_provisions(set: &ContextSet) -> BTreeMap<StableId, Vec<&ContextProvision>> {
    let mut owned: BTreeMap<StableId, Vec<&ContextProvision>> = BTreeMap::new();
    for provision in set.provisions() {
        if let ContextOwner::Component(component) = provision.owner() {
            owned.entry(component).or_default().push(provision);
        }
    }
    owned
}

fn select_context<'a>(
    set: &ContextSet,
    entries: impl IntoIterator<Item = &'a ComponentEntry>,
    library_scope: bool,
    owned: &BTreeMap<StableId, Vec<&ContextProvision>>,
) -> ContextSet {
    let mut out = ContextSet::new();
    let mut wanted: BTreeSet<_> = set
        .keys()
        .filter(|key| library_scope && matches!(key.scope(), ContextScope::Library(_)))
        .map(|key| key.id())
        .collect();
    let mut provisions = Vec::new();
    for entry in entries {
        let component = entry.definition().id;
        for key in set.requirements(component) {
            out.add_requirement(component, *key);
            wanted.insert(*key);
        }
        for slot in entry.definition().slots() {
            for key in set.slot_keys(slot.stable_id()) {
                out.add_slot_key(slot.stable_id(), *key);
                wanted.insert(*key);
            }
        }
        for provision in owned.get(&component).into_iter().flatten() {
            wanted.insert(provision.key());
            provisions.push((*provision).clone());
        }
    }
    let read_keys = |ast: &stellar_document::expressions::ast::ExpressionAst| {
        ast.referenced_targets()
            .into_iter()
            .filter_map(|target| match target {
                ReferenceTarget::Context(key) => Some(*key),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    // provision 값 식이 읽는 key도 넣습니다. key default는 닫힌 식이라 다른 key를 읽지 않습니다(ADR-0099).
    for provision in &provisions {
        wanted.extend(read_keys(provision.value()));
    }
    for id in &wanted {
        if let Some(key) = set.key(*id) {
            // 원본 set에서 이미 검증된 key라 실패하지 않습니다.
            let _ = out.insert_key(key.clone());
        }
    }
    for provision in provisions {
        let _ = out.insert_provision(provision);
    }
    out
}

/// library root의 컴포넌트 정의와 token set을 검증하며 읽습니다.
///
/// storage validator와 export 공급자가 이 함수 하나를 씁니다(판정 정책을 두 곳에 두지 않음). 정의는 generation
/// component library chunk([`generation_components`])와 텍스트 원본 가운데 정의를 담은 쪽에서 읽습니다. 둘 다 담으면
/// 어느 쪽이 맞는지 정할 수 없으므로 [`LibraryRootError::Conflict`]입니다(텍스트 원본 변환 규칙
/// `source_v4::project::from_saved`와 같은 정책). token set은 텍스트 원본에서 읽습니다.
pub fn read_library_root(
    root: &Path,
    project_id: LibraryId,
) -> Result<LibraryRoot, LibraryRootError> {
    let generation = generation_resources(root, project_id).map_err(LibraryRootError::Storage)?;
    let (text_components, token_sets, text_context) =
        read_text_source(root).map_err(LibraryRootError::Text)?;
    match generation {
        Some((Some(library), context)) if !library.is_empty() => {
            if !text_components.is_empty() {
                return Err(LibraryRootError::Conflict);
            }
            // 정의가 generation에만 있으면 Context도 그 generation 것입니다(원본이 있으면 원본 것).
            let context = text_context.or(context).unwrap_or_default();
            Ok(LibraryRoot {
                context: library_context(&context, &library),
                components: library,
                token_sets,
            })
        }
        _ => Ok(LibraryRoot {
            context: library_context(&text_context.unwrap_or_default(), &text_components),
            components: text_components,
            token_sets,
        }),
    }
}

/// current generation을 검증하며 읽고 component library chunk(있으면)를 해석합니다.
///
/// 모든 chunk를 읽어 hash를 확인합니다. component library chunk(`KIND_COMPONENT_LIBRARY`, schema 1)는 하나까지이고
/// 해석할 수 있어야 합니다. Property·Slot·상태 머신을 가진 컴포넌트 정의는 아직 텍스트 원본으로 쓸 수 없어 이 chunk에
/// 저장됩니다(ADR-0088 결정 2).
fn read_generation(
    root: &Path,
    project_id: StableId,
) -> Result<GenerationResources, StorageValidationFailure> {
    // ADR-0122 이전에 commit된 library는 옛 배치(`design/current` 등)만 담습니다. 읽기 전용 entry를 바꾸지 않고 비공개
    // 사본에서 cache 위치로 옮겨 읽습니다.
    let view =
        crate::cache::legacy_view(root).map_err(|_| StorageValidationFailure::CurrentPointer)?;
    let root = view.as_ref().map_or(root, |view| view.path());
    let loaded = load_current_generation(root, project_id).map_err(|error| match error {
        LoadError::CurrentPointer(_) => StorageValidationFailure::CurrentPointer,
        LoadError::WrongProjectId { .. } => StorageValidationFailure::ProjectIdMismatch,
        LoadError::MissingChunk { .. } => StorageValidationFailure::Chunk,
        _ => StorageValidationFailure::Manifest,
    })?;
    let store = ChunkStore::new(root);
    let mut library = None;
    let mut context = None;
    for pointer in &loaded.manifest.chunk_pointers {
        let payload = store
            .read_chunk(&pointer.content_hash, pointer.kind)
            .map_err(|_| StorageValidationFailure::Chunk)?;
        if pointer.kind == KIND_COMPONENT_LIBRARY {
            if pointer.schema_version != 1 || library.is_some() {
                return Err(StorageValidationFailure::Chunk);
            }
            library = Some(
                ComponentLibrary::decode(&payload).map_err(|_| StorageValidationFailure::Chunk)?,
            );
        }
        if pointer.kind == KIND_CONTEXT_SET {
            if context.is_some() {
                return Err(StorageValidationFailure::Chunk);
            }
            context =
                Some(ContextSet::decode(&payload).map_err(|_| StorageValidationFailure::Chunk)?);
        }
    }
    Ok((library, context))
}

/// generation component library chunk를 검증하며 읽습니다. cache pointer(또는 옛 배치 `design/current`)가 없으면
/// `None`입니다.
pub fn generation_components(
    root: &Path,
    project_id: LibraryId,
) -> Result<Option<ComponentLibrary>, StorageValidationFailure> {
    Ok(generation_resources(root, project_id)?.and_then(|(library, _)| library))
}

/// generation이 담은 component library chunk와 `context-set` chunk(각각 없을 수 있음).
type GenerationResources = (Option<ComponentLibrary>, Option<ContextSet>);

/// generation의 component library chunk와 `context-set` chunk(있으면)를 검증하며 읽습니다. generation이 없으면 `None`.
fn generation_resources(
    root: &Path,
    project_id: LibraryId,
) -> Result<Option<GenerationResources>, StorageValidationFailure> {
    let legacy = root
        .join(stellar_storage::location::LEGACY_DIR)
        .join(stellar_storage::location::CURRENT_FILE);
    if !current_pointer_path(root).exists() && !legacy.exists() {
        return Ok(None);
    }
    let id = parse_project_id(&project_id.to_string())
        .ok_or(StorageValidationFailure::ProjectIdMismatch)?;
    read_generation(root, id).map(Some)
}

/// 텍스트 원본을 해석해 원본이 담은 component 정의, token set, root 문서의 영속 Context(원본이 있을 때)를 돌려줍니다.
///
/// `design/document.stellar.yaml`이 있으면 원본 파일 집합 전체를, 없으면 컴포넌트 원본(`design/components/`)만
/// 해석합니다(외부 symlink 내용은 읽지 않음).
fn read_text_source(
    root: &Path,
) -> Result<(ComponentLibrary, Vec<TokenSetSource>, Option<ContextSet>), TextSourceError> {
    match session::read_source(root)? {
        Some(files) => {
            let project = session::decode_source(&files)?;
            let context = project.document.context().live(&project.document);
            Ok((project.components, project.token_sets, Some(context)))
        }
        None => component_source::read_project_library(root, ExternalAccess::MetadataOnly)
            .map(|(library, _)| (library, Vec::new(), None)),
    }
}
