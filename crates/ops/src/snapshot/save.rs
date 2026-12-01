//! headless 쓰기의 원본·cache 저장(ADR-0113 결정 3).
//!
//! CLI·MCP의 쓰기(`stellar apply`, `stellar css paste`, Merge Composer 결과 적용)는 앱 창 저장(ADR-0088 결정 3)과 같은
//! 순서로 씁니다. 호출자는 저장 잠금([`crate::lock::SaveLock`])을 쥔 채 부릅니다.
//!
//! 1. 텍스트 원본 대상 정하기: snapshot이 원본을 봤으면(Cache·Forward·FromText) 그 원본 base 위에 씁니다. root
//!    문서가 여럿이어도 원본이 있으면 원본에 씁니다(ADR-0151 결정 2): 원본 첫 문서(`document.stellar.yaml`)는 그 파일들에,
//!    나머지 root 문서는 `documents/`에 씁니다. 컴포넌트·token 파일은 원본 것을 그대로 두고, catalog 이미지 record는
//!    원본 catalog에서 읽습니다. 텍스트 원본이 없는 chunk 프로젝트(Migrate)만 chunk 전용 저장입니다
//!    ([`SourceWrite::ChunkOnly`], 원본을 쓰지 않음). 원본 전환은 앱 창 열기의 검증된 변환(ADR-0088 결정 2,
//!    `session::convert_saved`)과 새 프로젝트 생성이 합니다. 원본이 있는데 읽거나 해석할 수 없으면 chunk 전용으로
//!    물러서지 않고 아무것도 쓰지 않습니다([`SaveError::Source`]).
//! 2. 결과 문서를 원본으로 인코딩합니다(`session::plan_source_save`, ADR-0150). 바꾼 문서와 그 문서를 연 때의 레코드를
//!    알면([`save_edited_document`]) 바꾼 문서만 인코딩하고 의미가 그대로인 파일은 렌더링하지 않습니다. 손 편집만 다른
//!    파일은 쓰지 않습니다. 원본이 담을 수 없는 결과는 아무것도 쓰지 않고 [`SaveError::Encode`]입니다(Git 원본과
//!    cache가 갈라지지 않게 함).
//! 3. current pointer가 열 때와 같은지 확인합니다(다르면 [`SaveError::ConcurrentWrite`], 아무것도 쓰지 않음).
//! 4. 바뀐 원본 파일만 저장 journal 한 거래로 씁니다(기대 hash = 열 때 base). 그 사이 외부가 바꾼 원본 파일이 있으면
//!    [`SaveError::ConcurrentWrite`]이고 아무것도 쓰지 않습니다.
//! 5. cache generation을 세대 전환 저장으로 씁니다(문서가 아닌 chunk는 base pointer 재사용). 원본에서 읽은
//!    snapshot(FromText)은 cache가 원본보다 뒤처졌으므로 `cache rebuild`처럼 원본의 모든 root 문서와 참조 이미지로 새로
//!    만듭니다(ADR-0151 결정 3). base generation이 없으면(current pointer 없음 등) 남은 manifest보다 큰 번호를 씁니다
//!    (`stellar_project::cache::number_after_leftovers`, ADR-0152 결정 1).
//! 6. stamp(원본 digest, 새 manifest hash)를 씁니다.
//!
//! 원본을 쓴 뒤 cache나 stamp 쓰기가 실패하면 저장은 성공이고 [`SaveOutcome::cache_stale`]입니다. revision은 그
//! 디스크 상태를 다시 열었을 때와 같은 값(원본 revision)입니다. 다음 열기가 원본에서 읽고, 다음 쓰기가 cache를 다시
//! 맞춥니다.

use std::fmt;

use std::collections::{BTreeMap, BTreeSet};

use stellar_assets::record::AssetRecord;
use stellar_document::model::DocumentModel;
use stellar_document::records::{DocumentRecords, NodePayload};
use stellar_project::document_io::serialize::serialize_document;
use stellar_project::document_io::session::{
    commit_files, commit_source_plan, decode_extra_documents, plan_source_save, read_layout,
    source_images, source_primary, write_stamp, DocumentSave, OpenPlan, SourceCommitError,
    SourceFiles, SourceTexts, Stamp,
};
use stellar_project::document_io::source_v4::documents;
use stellar_project::document_io::source_v4::project::encode;
use stellar_storage::chunk::id::ChunkId;
use stellar_storage::chunk::kinds::{
    KIND_ASSET_METADATA, KIND_CONTEXT_SET, KIND_DOCUMENT_MANIFEST, KIND_VIEW_TREE,
};
use stellar_storage::chunk::planner::LogicalChunkState;
use stellar_storage::generation::current::{read_current_pointer, CurrentPointerError};
use stellar_storage::generation::loader::LoadedGeneration;
use stellar_storage::save::cancel::{run_save, CancelToken, SaveRunError};
use stellar_storage::save::commit::SavedGenerationState;
use stellar_storage::save::executor::SaveExecError;
use stellar_storage::save::optimistic::BaseCheckError;
use stellar_storage::save::plan::build_save_plan;

use super::{text_revision, ProjectSnapshot};
use crate::core_types::ids::StableId;
use crate::revision::ProjectRevision;

/// 원본 쓰기 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceWrite {
    /// 텍스트 원본에 썼습니다.
    Text {
        /// 새로 쓰거나 바꾼 원본 파일 수.
        written: usize,
        /// 지운 원본 파일 수.
        deleted: usize,
    },
    /// 텍스트 원본으로 옮길 수 없어 chunk generation만 썼습니다(ADR-0088 결정 2).
    ChunkOnly {
        /// 이유.
        reason: String,
    },
}

/// 저장 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveOutcome {
    /// 저장 뒤 프로젝트 revision(다시 열었을 때와 같은 값, 세트 선택 포함).
    pub revision: ProjectRevision,
    /// 새로 기록한 chunk 수.
    pub written_chunks: usize,
    /// 원본 쓰기 결과.
    pub source: SourceWrite,
    /// 원본은 썼지만 cache·stamp·저장 기록(`.stellar/cache/text-source.layout`)을 쓰지 못했습니다(다음 쓰기가 맞춤).
    pub cache_stale: bool,
}

/// 저장 실패. 어느 경우든 원본과 current generation은 바뀌지 않습니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    /// 열 뒤 다른 writer가 원본이나 current generation을 바꿨습니다.
    ConcurrentWrite,
    /// 결과를 텍스트 원본으로 쓸 수 없습니다.
    Encode(String),
    /// 텍스트 원본이 있지만 읽거나 해석할 수 없습니다(파일·줄 진단). cache만 쓰면 Git 원본과 cache가 갈라지므로
    /// 아무것도 쓰지 않습니다.
    Source(String),
    /// 문서 상태를 만들거나 직렬화할 수 없습니다.
    Invalid(String),
    /// 파일 쓰기 실패.
    Write(String),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SaveError::ConcurrentWrite => f.write_str(
                "연 뒤 다른 writer가 원본이나 current generation을 바꿨습니다(아무것도 쓰지 않음)",
            ),
            SaveError::Encode(e) => write!(f, "결과를 텍스트 원본으로 쓸 수 없습니다: {e}"),
            SaveError::Source(e) => write!(f, "텍스트 원본을 읽을 수 없습니다: {e}"),
            SaveError::Invalid(e) => write!(f, "{e}"),
            SaveError::Write(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SaveError {}

/// snapshot의 root 문서 순서. 원본에서 읽은 snapshot은 원본 문서 하나, 아니면 cache manifest 순서입니다.
pub fn root_order(snapshot: &ProjectSnapshot) -> Vec<StableId> {
    match snapshot.generation() {
        Some(generation) if !snapshot.reads_from_text() => {
            generation.manifest().root_document_ids.clone()
        }
        _ => snapshot.documents().iter().map(|d| d.id).collect(),
    }
}

/// 원본 쓰기 대상(원본이 있을 때).
struct SourceTarget<'a> {
    /// 열 때 본 원본 파일과 base.
    files: &'a SourceFiles,
    /// 원본 첫 문서 id(`document.stellar.yaml`).
    primary: StableId,
    /// 원본 catalog의 이미지 record.
    images: BTreeMap<StableId, AssetRecord>,
}

fn source_failure(
    files: &SourceFiles,
    error: &stellar_project::document_io::text_source::TextSourceError,
) -> SaveError {
    let all = files.files.keys().cloned().collect();
    SaveError::Source(
        stellar_project::external_change::source::diagnose(&files.files, &all, error).to_string(),
    )
}

/// 원본 대상. `None`이면 원본이 없는 chunk 프로젝트라 chunk 전용으로 씁니다. 원본이 있는데 읽거나 해석할 수 없으면
/// chunk 전용으로 물러서지 않고 [`SaveError::Source`]입니다(cache만 앞서 Git 원본과 갈라지지 않게 함). root 문서 수와
/// 관계없이 원본이 있으면 원본에 씁니다(ADR-0151 결정 2).
fn source_target(snapshot: &ProjectSnapshot) -> Result<Option<SourceTarget<'_>>, SaveError> {
    if let Some(diagnostic) = snapshot.source_diagnostic() {
        return Err(SaveError::Source(diagnostic.to_string()));
    }
    let Some(files) = snapshot.source_files() else {
        // 텍스트 원본이 없는 chunk 프로젝트는 chunk 전용으로 씁니다. 원본 전환은 앱 창 열기의 검증된 변환
        // (ADR-0088 결정 2)이나 새 프로젝트 생성이 합니다(ADR-0113 결정 3).
        return Ok(None);
    };
    let primary = source_primary(&files.files).map_err(|e| source_failure(files, &e))?;
    let images = match snapshot.decoded_library() {
        Some(library) => library.images.clone(),
        None => source_images(&files.files).map_err(|e| source_failure(files, &e))?,
    };
    Ok(Some(SourceTarget {
        files,
        primary,
        images,
    }))
}

/// 문서가 참조하는 이미지 asset StableId.
fn referenced_images(records: &DocumentRecords) -> BTreeSet<StableId> {
    records
        .nodes
        .iter()
        .filter_map(|node| match &node.payload {
            NodePayload::Image(image) => Some(image.asset.id()),
            _ => None,
        })
        .collect()
}

fn write_error(error: SaveRunError) -> SaveError {
    match error {
        SaveRunError::Exec(SaveExecError::BaseCheck(BaseCheckError::StaleBase { .. })) => {
            SaveError::ConcurrentWrite
        }
        other => SaveError::Write(other.to_string()),
    }
}

/// `roots` 순서의 문서 전체(`models`, 바꾸지 않은 문서 포함)를 원본과 cache에 씁니다(모듈 문서 순서).
///
/// 결과 revision은 원본·cache revision에 열 때 본 활성 기본값 세트 선택을 더한 프로젝트 revision입니다(ADR-0128
/// 결정 2). 같은 쓰기에서 세트도 바꾸는 호출자는 [`save_documents_selecting`]을 씁니다.
pub fn save_documents(
    snapshot: &ProjectSnapshot,
    roots: Vec<StableId>,
    models: Vec<DocumentModel>,
) -> Result<SaveOutcome, SaveError> {
    save_documents_selecting(snapshot, roots, models, snapshot.style_defaults_name())
}

/// [`save_documents`]와 같고, 결과 revision에 더할 세트 선택이 `selection`입니다. 이 함수는 `stellar.yaml`을 쓰지
/// 않습니다. 호출자가 저장 뒤 그 선택을 씁니다(`ops::apply`, ADR-0087 결정 2).
pub fn save_documents_selecting(
    snapshot: &ProjectSnapshot,
    roots: Vec<StableId>,
    models: Vec<DocumentModel>,
    selection: &str,
) -> Result<SaveOutcome, SaveError> {
    let mut outcome = write_documents(snapshot, roots, models, None)?;
    outcome.revision = outcome
        .revision
        .with_style_defaults(&snapshot.style_defaults_key(selection));
    Ok(outcome)
}

/// [`save_documents_selecting`]과 같고, 바꾼 문서가 `edited` 하나이며 `before`가 snapshot에서 그 문서를 연 때의
/// 레코드임을 알려 줍니다. 나머지 문서는 snapshot에서 연 그대로여야 합니다. 원본 쓰기는 바꾼 문서만 인코딩하고, 원본과
/// cache가 짝인 snapshot(Cache·FromText)이면 의미가 그대로인 파일을 렌더링하지 않습니다(ADR-0150).
pub fn save_edited_document(
    snapshot: &ProjectSnapshot,
    roots: Vec<StableId>,
    models: Vec<DocumentModel>,
    selection: &str,
    edited: StableId,
    before: &DocumentRecords,
) -> Result<SaveOutcome, SaveError> {
    let mut outcome = write_documents(snapshot, roots, models, Some((edited, before)))?;
    outcome.revision = outcome
        .revision
        .with_style_defaults(&snapshot.style_defaults_key(selection));
    Ok(outcome)
}

/// 원본과 cache를 씁니다. 결과 revision은 세트 선택을 더하지 않은 원본·cache revision입니다.
fn write_documents(
    snapshot: &ProjectSnapshot,
    mut roots: Vec<StableId>,
    mut models: Vec<DocumentModel>,
    edited: Option<(StableId, &DocumentRecords)>,
) -> Result<SaveOutcome, SaveError> {
    let root = snapshot.root();
    // 1·2. 원본 대상과 인코딩(쓰기 전).
    let target = source_target(snapshot)?;
    // 원본에서 읽은 snapshot은 원본 첫 문서만 담습니다. 원본의 추가 root 문서는 cache를 다시 만들 때 함께 담습니다.
    let mut source_extras: Vec<DocumentModel> = Vec::new();
    let text = match &target {
        Some(target) => {
            let files = target.files;
            let primary = models
                .iter()
                .position(|model| model.document_id() == target.primary)
                .ok_or_else(|| {
                    SaveError::Source(format!(
                        "원본 첫 문서 {}가 저장할 root 문서 목록에 없습니다",
                        target.primary
                    ))
                })?;
            // 원본과 같은 의미로 연 snapshot이면 연 때의 레코드가 디스크 원본의 의미입니다. cache가 원본보다 앞선
            // snapshot(Forward)은 바꾸지 않은 문서도 원본과 다를 수 있으므로 모든 문서를 원본과 비교합니다.
            let trusted = matches!(snapshot.open_plan(), OpenPlan::Cache | OpenPlan::FromText);
            let edited = edited.filter(|_| trusted);
            let primary_changed = edited.is_none_or(|(id, _)| id == target.primary);
            let model = &models[primary];
            let records = model
                .to_records()
                .map_err(|e| SaveError::Invalid(e.to_string()))?;
            let context = model.context().live(model);
            let document = primary_changed.then(|| DocumentSave {
                records: &records,
                context: &context,
                library: None,
                images: &target.images,
                before: edited
                    .filter(|(id, _)| *id == target.primary)
                    .map(|(_, before)| before),
            });
            let extras: Vec<&DocumentModel> = models
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != primary)
                .map(|(_, model)| model)
                .collect();
            if snapshot.reads_from_text() {
                source_extras = decode_extra_documents(files, target.primary)
                    .map_err(|e| source_failure(files, &e))?;
            }
            // 추가 root 문서: 바꾼 문서가 추가 문서이면 씁니다. 무엇을 바꿨는지 모르면 원본과 의미를 비교합니다.
            let extras_changed = match edited {
                Some((id, _)) => {
                    id != target.primary && extras.iter().any(|m| m.document_id() == id)
                }
                None if snapshot.reads_from_text() => false,
                None => {
                    let source = decode_extra_documents(files, target.primary)
                        .map_err(|e| source_failure(files, &e))?;
                    source.len() != extras.len()
                        || source.iter().zip(&extras).any(|(a, b)| {
                            !matches!(
                                (documents::semantic(a), documents::semantic(b)),
                                (Ok(a), Ok(b)) if a == b
                            )
                        })
                }
            };
            let layout = read_layout(root);
            let plan = plan_source_save(
                &files.base,
                layout.as_ref(),
                document.as_ref(),
                extras_changed.then_some((target.primary, extras.as_slice())),
                SourceTexts::Memory(&files.files),
            )
            .map_err(commit_error)?;
            Some(plan)
        }
        None => None,
    };

    // 5번 입력: cache 저장 계획(쓰기 전).
    let base = snapshot.generation().map(|generation| LoadedGeneration {
        manifest_hash: snapshot
            .current_manifest()
            .expect("generation이 있으면 current가 있음"),
        manifest: generation.manifest().clone(),
    });
    let rebuild = target.is_some() && snapshot.reads_from_text();
    let mut states: Vec<LogicalChunkState> = Vec::new();
    if rebuild {
        // 원본에서 읽은 snapshot: cache가 원본보다 뒤처졌으므로 `cache rebuild`처럼 원본의 모든 root 문서와 참조 이미지로
        // 새로 만듭니다(ADR-0151 결정 3). 옛 cache chunk는 잇지 않습니다.
        let images = &target.as_ref().expect("rebuild는 원본이 있을 때만").images;
        roots.extend(source_extras.iter().map(DocumentModel::document_id));
        models.append(&mut source_extras);
        let mut referenced = BTreeSet::new();
        for model in &models {
            referenced.extend(referenced_images(
                &model
                    .to_records()
                    .map_err(|e| SaveError::Invalid(e.to_string()))?,
            ));
        }
        for (id, record) in images.iter().filter(|(id, _)| referenced.contains(*id)) {
            states.push(LogicalChunkState::Dirty {
                chunk_id: ChunkId::from_stable_id(*id),
                kind: KIND_ASSET_METADATA,
                schema_version: 1,
                payload: record
                    .encode()
                    .map_err(|e| SaveError::Invalid(format!("이미지 record: {e:?}")))?,
            });
        }
    } else {
        states.extend(
            base.iter()
                .flat_map(|base| base.manifest.chunk_pointers.iter())
                // 문서 Context chunk(context-set)도 문서마다 다시 직렬화하므로 base pointer를 재사용하지 않습니다
                // (ADR-0114). Context가 비면 그 문서는 context-set chunk를 쓰지 않으므로 옛 chunk도 남기지 않습니다.
                .filter(|p| {
                    p.kind != KIND_DOCUMENT_MANIFEST
                        && p.kind != KIND_VIEW_TREE
                        && p.kind != KIND_CONTEXT_SET
                })
                .map(|p| LogicalChunkState::Clean {
                    chunk_id: p.chunk_id,
                }),
        );
    }
    for model in &models {
        states.extend(
            serialize_document(model)
                .map_err(|e| SaveError::Invalid(e.to_string()))?
                .to_dirty_states(),
        );
    }
    let schema_version = base
        .as_ref()
        .map_or(crate::migrate::CURRENT_SCHEMA_VERSION, |base| {
            base.manifest.schema_version
        });
    let mut plan = build_save_plan(
        base.as_ref(),
        snapshot.project_id(),
        schema_version,
        &states,
        roots,
    )
    .map_err(|e| SaveError::Invalid(e.to_string()))?;
    // base 없이 쓰면(current pointer 없음 등) 남은 manifest보다 큰 번호를 씁니다. 번호 1로 쓰면 남은 옛 manifest가 새
    // stamp보다 번호가 커서, 다음 pointer 손상 때 고치기가 그 옛 generation으로 되돌립니다(ADR-0152 결정 1).
    stellar_project::cache::number_after_leftovers(root, &mut plan);
    let written_chunks = plan.dirty_chunks.len();

    // 3. current pointer 확인.
    let current = match read_current_pointer(root) {
        Ok(current) => Some(current),
        Err(CurrentPointerError::Missing { .. }) => None,
        // 읽을 수 없는 pointer 위에는 쓰지 않습니다. 고치는 길을 함께 알립니다(ADR-0152 결정 1).
        Err(e) => {
            return Err(SaveError::Write(format!(
                "{e}. 로컬 cache(.stellar/cache)가 손상됐으면 `stellar cache rebuild`가 텍스트 원본에서 다시 \
                 만듭니다. 그 뒤 다시 시도하세요"
            )))
        }
    };
    if current != snapshot.current_manifest() {
        return Err(SaveError::ConcurrentWrite);
    }

    // 4. 원본. 저장 기록(로컬 cache)을 쓰지 못했으면 저장은 성공이고 `cache_stale`로 알립니다(다음 쓰기가 기록을 다시
    // 남김).
    let (source, new_base, layout_stale) = match text {
        Some(plan) => {
            let commit = commit_source_plan(root, &plan).map_err(commit_error)?;
            (
                SourceWrite::Text {
                    written: commit.written,
                    deleted: commit.deleted,
                },
                Some(commit.base),
                commit.layout_error.is_some(),
            )
        }
        None => (
            SourceWrite::ChunkOnly {
                reason: "텍스트 원본이 없는 chunk 프로젝트입니다".into(),
            },
            None,
            false,
        ),
    };

    // 5. cache.
    let cache_generation = base.as_ref().map_or(0, |base| base.manifest.generation);
    let mut memory = SavedGenerationState::new(
        base.as_ref()
            .map(|base| (base.manifest.generation, base.manifest_hash)),
    );
    let saved = run_save(root, &plan, &mut memory, &CancelToken::new())
        .map_err(write_error)
        .and_then(|_| {
            memory
                .saved()
                .ok_or_else(|| SaveError::Write("저장 결과 generation이 없습니다".into()))
        });
    let (generation, manifest_hash) = match (saved, &new_base) {
        (Ok(saved), _) => saved,
        (Err(error), None) => return Err(error),
        (Err(_), Some(new_base)) => {
            return Ok(SaveOutcome {
                revision: text_revision(cache_generation, current, Some(new_base)),
                written_chunks: 0,
                source,
                cache_stale: true,
            })
        }
    };

    // 6. stamp.
    let mut cache_stale = layout_stale;
    let mut revision = ProjectRevision::Saved {
        generation,
        hash: manifest_hash,
    };
    if let Some(new_base) = &new_base {
        let stamp = Stamp {
            source: new_base.digest(),
            manifest: manifest_hash,
        };
        if write_stamp(root, &stamp).is_err() {
            cache_stale = true;
            revision = text_revision(generation, Some(manifest_hash), Some(new_base));
        }
    }
    Ok(SaveOutcome {
        revision,
        written_chunks,
        source,
        cache_stale,
    })
}

/// 텍스트 원본으로 옮긴 결과(`stellar text-source adopt`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdoptOutcome {
    /// 옮긴 뒤 revision(원본과 cache가 짝이라 cache revision과 같음).
    pub revision: ProjectRevision,
    /// 새로 쓴 원본 파일 수.
    pub written: usize,
    /// 원본 파일 수.
    pub files: usize,
}

/// 옮기지 못한 이유.
#[derive(Debug)]
pub enum AdoptError {
    /// 이미 텍스트 원본이 있습니다.
    AlreadyText,
    /// 저장된 generation이 없습니다.
    Unsaved,
    /// 검증된 변환이 없습니다(ADR-0088 결정 2의 이유 문장).
    Unsupported(String),
    /// 쓰기 실패·경합.
    Save(SaveError),
    /// 프로젝트를 열 수 없습니다.
    Open(crate::error::OpenError),
    /// 저장 잠금을 잡지 못했습니다.
    Lock(crate::lock::LockError),
}

/// 저장 잠금을 잡고 `path` 프로젝트를 텍스트 원본으로 옮깁니다([`adopt_text_source`]).
pub fn adopt(
    path: &std::path::Path,
    lock: &crate::lock::LockPolicy,
) -> Result<AdoptOutcome, AdoptError> {
    use crate::error::OpenError;
    let root = std::fs::canonicalize(path)
        .map_err(|e| AdoptError::Open(OpenError::Path { kind: e.kind() }))?;
    let _guard = match lock {
        crate::lock::LockPolicy::Required { dir } => {
            let probe = super::probe(&root).map_err(AdoptError::Open)?;
            let project_id =
                stellar_project::identity::parse_project_id(&probe.manifest.project.id)
                    .ok_or_else(|| {
                        AdoptError::Open(OpenError::InvalidProjectId {
                            id: probe.manifest.project.id.clone(),
                        })
                    })?;
            Some(
                crate::lock::SaveLock::try_acquire(dir, project_id, &root)
                    .map_err(AdoptError::Lock)?,
            )
        }
        crate::lock::LockPolicy::None => None,
    };
    let snapshot = super::open_snapshot(&root).map_err(AdoptError::Open)?;
    adopt_text_source(&snapshot)
}

impl fmt::Display for AdoptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AdoptError::Open(e) => write!(f, "{e}"),
            AdoptError::Lock(e) => write!(f, "{e}"),
            AdoptError::AlreadyText => f.write_str("이미 텍스트 원본이 있는 프로젝트입니다"),
            AdoptError::Unsaved => f.write_str("저장된 generation이 없습니다"),
            AdoptError::Unsupported(reason) => {
                write!(f, "텍스트 원본으로 옮길 수 없습니다: {reason}")
            }
            AdoptError::Save(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for AdoptError {}

fn commit_error(error: SourceCommitError) -> SaveError {
    match error {
        SourceCommitError::Stale { .. } => SaveError::ConcurrentWrite,
        SourceCommitError::Encode(e) => SaveError::Encode(e.to_string()),
        SourceCommitError::Journal(e) => SaveError::Write(e.to_string()),
    }
}

/// 텍스트 원본이 없는 chunk 프로젝트를 앱 창 열기와 같은 검증된 변환(`session::convert_saved`, ADR-0088 결정 2)으로
/// 텍스트 원본으로 옮기고 stamp를 씁니다(ADR-0113 결정 3). generation은 그대로 두므로 revision도 그대로입니다. 호출자는
/// 저장 잠금을 쥔 채 부릅니다.
pub fn adopt_text_source(snapshot: &ProjectSnapshot) -> Result<AdoptOutcome, AdoptError> {
    if snapshot.source_files().is_some() || snapshot.source_diagnostic().is_some() {
        return Err(AdoptError::AlreadyText);
    }
    let generation = snapshot.generation().ok_or(AdoptError::Unsaved)?;
    let [definition] = snapshot.documents() else {
        return Err(AdoptError::Unsupported(
            "텍스트 원본은 root 문서 하나만 담습니다".into(),
        ));
    };
    let model = snapshot
        .document_model(definition.id)
        .map_err(|e| AdoptError::Unsupported(e.to_string()))?;
    let (base, library) = stellar_project::document_io::session::convert_saved(
        snapshot.root(),
        generation,
        &model,
        None,
    )
    .map_err(AdoptError::Unsupported)?;
    let encoded = encode(&library.join(model))
        .map_err(|e| AdoptError::Save(SaveError::Encode(e.to_string())))?;
    let current = read_current_pointer(snapshot.root())
        .map_err(|e| AdoptError::Save(SaveError::Write(e.to_string())))?;
    if Some(current) != snapshot.current_manifest() {
        return Err(AdoptError::Save(SaveError::ConcurrentWrite));
    }
    let commit = commit_files(snapshot.root(), &base, &encoded.files)
        .map_err(|e| AdoptError::Save(commit_error(e)))?;
    write_stamp(
        snapshot.root(),
        &Stamp {
            source: commit.base.digest(),
            manifest: current,
        },
    )
    .map_err(|e| AdoptError::Save(SaveError::Write(e.to_string())))?;
    Ok(AdoptOutcome {
        revision: snapshot.revision(),
        written: commit.written,
        files: encoded.files.len(),
    })
}

#[cfg(test)]
mod tests {
    //! 원본 쓰기 시험(ADR-0150·0151): 손 편집 파일 보존, root 문서가 여럿인 원본의 쓰기, 증분 인코딩.

    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    use crate::core_types::order_key::OrderKey;
    use stellar_document::definitions::{DocumentDefinition, PageDefinition, ViewDefinition};
    use stellar_document::frame::FramePayload;
    use stellar_document::records::NodeRecord;
    use stellar_project::document_io::component_source::{
        self, read_project_library, ComponentSource,
    };
    use stellar_project::document_io::session::{
        commit, observe, read_layout, read_source, read_source_dir, SourceBase,
    };
    use stellar_project::document_io::source_v4::project::TextProject;
    use stellar_project::path_resolver::ExternalAccess;

    use super::*;
    use crate::apply::{apply, ApplyMode, ApplyRequest, CommandInput};
    use crate::lock::LockPolicy;
    use crate::snapshot::open_snapshot;
    use crate::test_support::{scaffold_project, TempDir};

    fn sid(n: u64) -> StableId {
        StableId::new_v7(1_950_000_000_000 + n, 0x0456, n)
    }

    fn frame(id: u64, parent: Option<u64>, index: usize, count: usize) -> NodeRecord {
        NodeRecord {
            id: sid(id),
            parent: parent.map(sid),
            order_key: OrderKey::evenly_spaced(count)[index].clone(),
            visible: true,
            locked: false,
            display_name: format!("n{id}"),
            payload: NodePayload::Frame(FramePayload::default()),
        }
    }

    /// 문서 `doc`: 페이지 하나에 View 둘(root `doc+10`·`doc+20`), 첫 View root 아래 `children`개 Frame.
    fn document(doc: u64, name: &str, children: usize) -> DocumentModel {
        let mut definition = DocumentDefinition::new(sid(doc), name.into());
        let mut page = PageDefinition::new(sid(doc + 1), "페이지".into());
        page.add_view(ViewDefinition::new(
            sid(doc + 2),
            "첫 화면".into(),
            sid(doc + 10),
        ))
        .unwrap();
        page.add_view(ViewDefinition::new(
            sid(doc + 3),
            "둘째 화면".into(),
            sid(doc + 20),
        ))
        .unwrap();
        definition.add_page(page).unwrap();
        let mut model = DocumentModel::new(definition);
        model.insert_node(frame(doc + 10, None, 0, 2)).unwrap();
        model.insert_node(frame(doc + 20, None, 1, 2)).unwrap();
        for c in 0..children {
            model
                .insert_node(frame(doc + 100 + c as u64, Some(doc + 10), c, children))
                .unwrap();
        }
        model
            .insert_node(frame(doc + 21, Some(doc + 20), 0, 1))
            .unwrap();
        model
    }

    fn locks(tmp: &TempDir) -> LockPolicy {
        LockPolicy::Required {
            dir: tmp.path.join("locks"),
        }
    }

    /// 텍스트 원본(문서 하나, `design/components` 컴포넌트 하나)을 쓰고 cache를 원본에서 만든 프로젝트(Cache 짝).
    fn source_project(tag: &str, model: &DocumentModel) -> (TempDir, PathBuf) {
        let tmp = TempDir::new(tag);
        let root = tmp.path.join("project");
        scaffold_project(&root);
        let folder = root.join("design/components");
        std::fs::create_dir_all(&folder).unwrap();
        let component = ComponentSource::new(sid(900), "Card".into(), sid(901)).unwrap();
        component_source::create(&folder, &component).unwrap();
        let (components, _) = read_project_library(&root, ExternalAccess::MetadataOnly).unwrap();
        let existing = read_source_dir(&root.join("design")).unwrap();
        let copy = DocumentModel::from_records(model.to_records().unwrap())
            .unwrap()
            .0;
        commit(
            &root,
            &SourceBase::of(&existing),
            &TextProject {
                document: copy,
                components,
                token_sets: Vec::new(),
                images: BTreeMap::new(),
            },
        )
        .unwrap();
        stellar_project::cache::rebuild_from_text(&root).unwrap();
        (tmp, root)
    }

    fn design_files(root: &Path) -> BTreeMap<String, String> {
        read_source_dir(&root.join("design")).unwrap()
    }

    fn rename(root: &Path, document: StableId, node: StableId, name: &str, tmp: &TempDir) {
        let snapshot = open_snapshot(root).unwrap();
        apply(
            root,
            &ApplyRequest {
                base_revision: snapshot.revision(),
                document,
                commands: vec![CommandInput::Rename {
                    node,
                    name: name.into(),
                }],
            },
            ApplyMode::Write,
            &locks(tmp),
        )
        .unwrap();
    }

    /// 경로가 `prefix`로 시작하는 원본 파일 가운데 하나에 손 편집(맨 위 주석, plain 표기를 따옴표로)을 넣고 그 경로를
    /// 돌려줍니다.
    fn hand_edit(root: &Path, prefix: &str) -> String {
        let files = design_files(root);
        let (path, text) = files
            .iter()
            .find(|(path, _)| path.starts_with(prefix))
            .unwrap_or_else(|| panic!("{prefix} 파일"));
        // 첫 줄 `format: stellar-…`(plain)을 따옴표 표기로 바꾸고 맨 위에 주석을 답니다. 읽은 값은 같습니다.
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let value = lines[0]
            .strip_prefix("format: ")
            .expect("첫 줄은 format")
            .to_owned();
        lines[0] = format!("format: \"{value}\"");
        let edited = format!("# 메모: 손으로 적은 설명\n{}\n", lines.join("\n"));
        std::fs::write(root.join("design").join(path), &edited).unwrap();
        path.clone()
    }

    #[test]
    fn hand_edited_files_survive_an_unrelated_cli_write() {
        let model = document(0, "문서", 3);
        let (tmp, root) = source_project("save-hand", &model);
        let second = format!(
            "pages/{}",
            design_files(&root)
                .keys()
                .filter(|path| path.starts_with("pages/"))
                .nth(1)
                .unwrap()
                .trim_start_matches("pages/")
        );
        let edited = [
            hand_edit(&root, &second),
            hand_edit(&root, "assets/catalog"),
            hand_edit(&root, "components/"),
        ];
        // 손 편집한 원본은 유효합니다(읽기는 주석·따옴표를 받음). cache를 그 원본과 짝으로 맞춥니다.
        stellar_project::cache::rebuild_from_text(&root).unwrap();
        assert_eq!(observe(&root).unwrap().plan, OpenPlan::Cache);
        let before = design_files(&root);
        rename(&root, sid(0), sid(100), "CLI 편집", &tmp);
        let after = design_files(&root);
        let changed: Vec<&String> = after
            .iter()
            .filter(|(path, text)| before.get(*path) != Some(*text))
            .map(|(path, _)| path)
            .collect();
        assert_eq!(changed.len(), 1, "편집한 View 파일만 바뀜: {changed:?}");
        assert!(!edited.contains(changed[0]));
        for path in &edited {
            assert_eq!(before[path], after[path], "{path}: 손 편집 그대로");
            assert!(after[path].starts_with("# 메모"));
        }
        assert_eq!(
            observe(&root).unwrap().plan,
            OpenPlan::Cache,
            "원본과 cache가 짝"
        );
        // 원본에서 다시 읽은 의미에 편집이 있습니다.
        let files = read_source(&root).unwrap().unwrap();
        let project = stellar_project::document_io::session::decode_source(&files).unwrap();
        assert_eq!(
            project.document.record(sid(100)).unwrap().display_name,
            "CLI 편집"
        );
    }

    #[test]
    fn a_write_after_a_hand_edit_read_from_text_keeps_the_hand_edits() {
        // 손 편집 뒤 cache를 맞추지 않으면 원본에서 읽습니다(FromText). 그 쓰기도 손 편집 파일을 다시 쓰지 않습니다.
        let model = document(0, "문서", 3);
        let (tmp, root) = source_project("save-hand-text", &model);
        let catalog = hand_edit(&root, "assets/catalog");
        assert_eq!(observe(&root).unwrap().plan, OpenPlan::FromText);
        let before = design_files(&root);
        rename(&root, sid(0), sid(101), "원본에서 읽은 뒤 편집", &tmp);
        assert_eq!(design_files(&root)[&catalog], before[&catalog]);
        assert_eq!(observe(&root).unwrap().plan, OpenPlan::Cache);
    }

    /// 원본에 추가 root 문서(`documents/`)를 더하고 cache를 원본의 모든 root 문서로 다시 만듭니다.
    fn add_extra_document(root: &Path, primary: StableId, extra: &DocumentModel) {
        let files = stellar_project::document_io::source_v4::documents::encode(
            primary,
            &[DocumentModel::from_records(extra.to_records().unwrap())
                .unwrap()
                .0],
        )
        .unwrap();
        for (path, text) in files {
            let target = root.join("design").join(path);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(target, text).unwrap();
        }
        stellar_project::cache::rebuild_from_text(root).unwrap();
    }

    #[test]
    fn a_multi_root_source_write_updates_the_source_and_keeps_the_stamp_paired() {
        let model = document(0, "첫 문서", 3);
        let (tmp, root) = source_project("save-multi", &model);
        add_extra_document(&root, sid(0), &document(5_000, "둘째 문서", 2));
        let snapshot = open_snapshot(&root).unwrap();
        assert_eq!(snapshot.open_plan(), OpenPlan::Cache);
        assert_eq!(snapshot.documents().len(), 2);
        drop(snapshot);

        // 첫 문서 편집: 원본 View 파일이 바뀌고 stamp가 실제 원본과 짝입니다(다음 열기가 cache).
        let before = design_files(&root);
        rename(&root, sid(0), sid(100), "첫 문서 편집", &tmp);
        let after = design_files(&root);
        let changed: Vec<&String> = after
            .keys()
            .filter(|path| before.get(*path) != after.get(*path))
            .collect();
        assert_eq!(changed.len(), 1, "{changed:?}");
        assert!(changed[0].starts_with("pages/"));
        let snapshot = open_snapshot(&root).unwrap();
        assert_eq!(snapshot.open_plan(), OpenPlan::Cache, "stamp가 원본과 짝");
        assert_eq!(snapshot.documents().len(), 2, "추가 root 문서 유지");
        drop(snapshot);

        // 추가 root 문서 편집: `documents/` 아래 그 View 파일만 바뀝니다.
        let before = design_files(&root);
        rename(&root, sid(5_000), sid(5_100), "둘째 문서 편집", &tmp);
        let after = design_files(&root);
        let changed: Vec<&String> = after
            .keys()
            .filter(|path| before.get(*path) != after.get(*path))
            .collect();
        assert_eq!(changed.len(), 1, "{changed:?}");
        assert!(changed[0].starts_with("documents/"));
        assert_eq!(observe(&root).unwrap().plan, OpenPlan::Cache);
        let files = read_source(&root).unwrap().unwrap();
        let extras =
            stellar_project::document_io::session::decode_extra_documents(&files, sid(0)).unwrap();
        assert_eq!(
            extras[0].record(sid(5_100)).unwrap().display_name,
            "둘째 문서 편집"
        );

        // 원본만 바뀐 뒤(Git pull 흉내) 원본에서 읽은 쓰기: cache를 다시 만들 때 추가 root 문서도 담습니다.
        let first_view = after
            .iter()
            .find(|(path, text)| path.starts_with("pages/") && text.contains("첫 문서 편집"))
            .map(|(path, _)| path.clone())
            .unwrap();
        let text = after[&first_view].replace("첫 문서 편집", "끌어온 편집");
        std::fs::write(root.join("design").join(&first_view), text).unwrap();
        assert_eq!(observe(&root).unwrap().plan, OpenPlan::FromText);
        rename(&root, sid(0), sid(101), "원본에서 읽은 뒤", &tmp);
        let snapshot = open_snapshot(&root).unwrap();
        assert_eq!(snapshot.open_plan(), OpenPlan::Cache);
        assert_eq!(
            snapshot.documents().len(),
            2,
            "cache가 추가 root 문서를 담음"
        );
    }

    #[test]
    fn a_cli_write_over_a_recorded_source_renders_only_the_changed_files() {
        // 큰 첫 View가 하위 파일로 나뉜 원본에서, 저장 기록이 있으면 이름 하나 바꾼 쓰기는 바뀐 파일만 렌더링합니다.
        let mut model = document(0, "큰 문서", 0);
        for g in 0..20_u64 {
            model
                .insert_node(frame(1_000 + g, Some(10), g as usize, 20))
                .unwrap();
            for c in 0..120_u64 {
                model
                    .insert_node(frame(
                        100_000 + g * 1_000 + c,
                        Some(1_000 + g),
                        c as usize,
                        120,
                    ))
                    .unwrap();
            }
        }
        let (tmp, root) = source_project("save-incremental", &model);
        assert!(read_layout(&root).is_some(), "원본 쓰기가 기록을 남김");
        let snapshot = open_snapshot(&root).unwrap();
        let before_records = snapshot.document_records(sid(0)).unwrap();
        let mut edited = snapshot.document_model(sid(0)).unwrap();
        edited
            .set_display_name(sid(100_000 + 3_000 + 5), "바뀐 이름".into())
            .unwrap();
        let files = snapshot.source_files().unwrap();
        let records = edited.to_records().unwrap();
        let context = edited.context().live(&edited);
        let images = BTreeMap::new();
        let layout = read_layout(&root);
        let plan = plan_source_save(
            &files.base,
            layout.as_ref(),
            Some(&DocumentSave {
                records: &records,
                context: &context,
                library: None,
                images: &images,
                before: Some(&before_records),
            }),
            None,
            SourceTexts::Memory(&files.files),
        )
        .unwrap();
        assert_eq!(plan.writes, 1);
        assert!(
            plan.rendered <= 3,
            "바뀐 하위 파일·문서 파일·catalog만 렌더링: {}",
            plan.rendered
        );
        drop(snapshot);
        rename(&root, sid(0), sid(100_000 + 3_000 + 5), "바뀐 이름", &tmp);
        assert_eq!(observe(&root).unwrap().plan, OpenPlan::Cache);
    }
}
