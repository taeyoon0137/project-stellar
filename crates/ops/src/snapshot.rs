//! 앱 없이 연 읽기 전용 프로젝트 snapshot (XXIV.4.2).
//!
//! [`open_snapshot`]은 실행 중 앱 없이 프로젝트 폴더를 직접 엽니다.
//!
//! 1. 입력 경로가 디렉터리인지 확인합니다.
//! 2. root 검증(IV.2.2, `stellar.yaml`+`.git`)과 `stellar.yaml` probe(IV.5.1, loader 상한까지만 읽음).
//! 3. 텍스트 원본(`design/**/*.stellar.yaml`, Git 원본)·current pointer(로컬 chunk cache)·stamp를 관찰해 앱 창
//!    session과 같은 열기 계획([`OpenPlan`], ADR-0088 결정 1)을 정합니다(ADR-0113 결정 1). 판정 함수는
//!    `stellar_project::document_io::session::observe` 하나입니다.
//!    - [`OpenPlan::Cache`]·[`OpenPlan::Forward`]: cache가 원본과 짝이거나 원본보다 앞섭니다. current generation을
//!      엽니다(V.4.4 검증, V.6.6 lazy: DocumentManifest chunk만 읽음).
//!    - [`OpenPlan::FromText`]: 원본이 cache보다 앞섭니다(Git pull·merge·편집기·cache 없는 clone). 문서는 원본을
//!      해석해 읽습니다. 원본이 깨졌으면 열기는 하되 문서 읽기를 원본 진단(파일·줄)으로 거부합니다.
//!    - [`OpenPlan::Migrate`]: 텍스트 원본이 없는 chunk 프로젝트입니다. generation만 읽습니다.
//!    - [`OpenPlan::Empty`]: 저장된 것이 없습니다([`ProjectRevision::Unsaved`]).
//!
//!    원본이 있으면(읽을 수 없어도) cache는 다시 만들 수 있는 사본입니다. current pointer·manifest·DocumentManifest
//!    chunk를 읽을 수 없으면 cache 없이 원본에서 읽고, 문서를 읽다가 chunk 손상을 만나면 열 때 읽은 원본으로 대신
//!    읽습니다(ADR-0152 결정 1). 원본을 읽을 수 없거나 cache가 손상됐거나 중단된 저장을 복구했으면
//!    [`ProjectSnapshot::issues`]가 알립니다(결정 3·5). 문서 목록이 비어도 원본 오류는 오류입니다.
//! 4. generation schema를 제품 migration 정책으로 판정합니다(IX.11.21, [`decide`]). 같은 schema는 그대로,
//!    낮은 schema는 메모리에서만 migration해 읽고(디스크는 그대로), 높은 schema·경로 없는 schema는 열기는
//!    하되(상태 보고·`stellar migrate` 판정용) 문서 내용 읽기를 [`DocumentReadError::Schema`]로 거부합니다.
//!    이 경로는 읽기 전용이므로 메모리 migration 결과도 쓰지 않습니다. 원본에서 읽는 문서는 언제나 현재 schema입니다.
//! 5. revision([`crate::revision`]): cache에서 읽으면 열린 generation 번호와 manifest content hash입니다. 원본에서
//!    읽으면(FromText) 다음 cache generation 번호(current + 1)와 원본 revision hash(current manifest hash와 원본
//!    파일 집합 digest의 hash, `session::source_revision`)입니다. 원본이나 cache 어느 쪽이 바뀌어도 revision이
//!    바뀌므로, Git pull 전에 받은 revision으로 쓰면 [`crate::apply::ApplyError::BaseRevisionMismatch`]입니다.
//!    프로젝트 revision([`ProjectSnapshot::revision`])은 이 원본·cache revision([`ProjectSnapshot::storage_revision`])에
//!    `stellar.yaml` 활성 기본값 세트 선택을 더한 값입니다([`ProjectRevision::with_style_defaults`], ADR-0128 결정 2).
//!    사용자 세트를 고르면 그 세트를 평탄화한 값도 더합니다([`StyleDefaultsKey`], ADR-0135 결정 2). 세트만 바꾸는
//!    쓰기와 세트 파일 편집은 generation을 쓰지 않으므로, 다른 writer의 세트 변경도 base revision 비교가 잡습니다.
//! 6. 활성 기본값 세트(ADR-0082 결정 4)를 `stellar.yaml` `style_defaults`와 `design/style-defaults/` 사용자 세트로
//!    한 번 평탄화해 둡니다([`ProjectSnapshot::style_defaults`]). 세트 파일 오류는 열기를 막지 않습니다.
//!    [`ProjectSnapshot::document_model`]은 연 세트 이름과 읽은 사용자 세트를 모델 거울에 넣고(ADR-0087, ADR-0154
//!    결정 2), scene·`render`·내보내기·조회는 그 거울로 풉니다. 내장 세트를 고르면 관계없는 세트 파일 오류와 상관없이
//!    풀리고, 사용자 세트를 고르면 그 읽기 오류를 원인으로 풀리지 않습니다.
//!
//! 이 경로는 프로젝트 의미 파일을 만들거나 바꾸지 않습니다(관찰이 중단된 원본 저장을 정해진 방향으로 맞추고 옛 배치를
//! cache 위치로 옮기는 일은 예외). cache가 원본보다 뒤처지거나 손상돼도 읽기는 cache를 다시 만들지 않습니다(쓰기
//! 경로 [`save`]가 원본과 cache를 함께 맞춥니다). 문서 내용(node 레코드)은 요청할 때
//! [`ProjectSnapshot::document_records`]로 읽습니다. 모든 결과는 열기 시점에 고정한 원본·generation 하나에서
//! 나오므로, 다른 writer가 그 뒤에 저장해도 같은 snapshot의 결과는 섞이지 않습니다(chunk는 content-addressed라
//! 불변이고 원본은 열 때 메모리로 읽음).
//!
//! [`ProjectSnapshot::generation`]은 로컬 cache입니다. FromText snapshot에서는 원본보다 뒤처진 cache이므로 문서
//! 의미는 [`ProjectSnapshot::document_model`]·[`ProjectSnapshot::document_records`]로 읽어야 합니다.

/// 원본과 cache를 함께 쓰는 저장 경로(ADR-0113 결정 3).
pub mod save;

#[cfg(test)]
pub(crate) mod text_tests;

#[cfg(test)]
mod honesty_tests;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use stellar_document::context::set::ContextSet;
use stellar_document::css::style_defaults::{
    ActiveStyleDefaults, FlatSet, UserSets, UserSetsReadError,
};
use stellar_document::definitions::DocumentDefinition;
use stellar_document::model::DocumentModel;
use stellar_document::records::DocumentRecords;
use stellar_project::document_io::load::LoadDocumentError;
use stellar_project::document_io::manifest::DocumentManifestChunk;
use stellar_project::document_io::session::{
    decode_source, observe, observe_pointer, observe_reporting, source_revision, DiskSource,
    ObserveError, OpenPlan, SourceBase, SourceFiles, SourceLibrary,
};
use stellar_project::external_change::source::{diagnose, SourceDiagnostic};
use stellar_project::identity::parse_project_id;
use stellar_project::manifest::Manifest;
use stellar_project::manifest_style_defaults::{
    active_name, flatten_named, load_user_sets, StyleDefaultsFileError,
};
use stellar_project::migration::{decide, MigratedGeneration, MigrationPolicy, SchemaDecision};
use stellar_project::probe::{probe_project, ProbeError};
use stellar_project::root::GitLink;
use stellar_storage::chunk::kinds::INITIAL_KINDS;
use stellar_storage::generation::current::CurrentPointerError;
use stellar_storage::generation::lazy::{LazyGeneration, LazyLoadError, NoopRecorder};
use stellar_storage::generation::loader::LoadError;
use stellar_storage::hash::ContentHash;
use stellar_storage::journal::{RecoveredTransaction, RecoveryOutcome};

use crate::core_types::ids::StableId;
use crate::error::{DocumentReadError, OpenError};
use crate::revision::{ProjectRevision, StyleDefaultsKey};

/// generation에 기록된 chunk kind별 개수.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkKindCount {
    /// kind 이름(V.6.1 registry). 등록되지 않은 kind는 `None`.
    pub name: Option<&'static str>,
    /// kind code(저장 포맷 값).
    pub code: u32,
    /// 이 kind의 chunk pointer 수.
    pub count: usize,
}

/// 원본에서 읽은 문서(FromText).
#[derive(Debug)]
struct TextDocument {
    /// 문서 레코드(canonical 정렬).
    records: DocumentRecords,
    /// 레코드 밖 Component Context(ADR-0099).
    context: ContextSet,
    /// 문서 밖 의미(컴포넌트·token·이미지 record).
    library: SourceLibrary,
}

/// 열기가 알리는 일의 심각도.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueSeverity {
    /// 오류: 원본을 읽을 수 없어 문서를 판정할 수 없습니다(검증·CI 실패).
    Error,
    /// 경고: 열기는 원본으로 했지만 사용자가 알아야 할 일이 있습니다(cache 손상, 보존한 저장 거래).
    Warning,
    /// 정보: 중단된 저장을 정해진 방향으로 마저 맞췄습니다.
    Info,
}

impl IssueSeverity {
    /// 고정 이름(`error`·`warning`·`info`).
    pub fn name(self) -> &'static str {
        match self {
            IssueSeverity::Error => "error",
            IssueSeverity::Warning => "warning",
            IssueSeverity::Info => "info",
        }
    }
}

/// 문서 하나가 아니라 프로젝트를 연 일에 대한 진단(ADR-0152 결정 1·3·5). [`ProjectSnapshot::issues`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotIssue {
    /// 심각도.
    pub severity: IssueSeverity,
    /// 고정 code: `source-unreadable`(원본을 읽거나 해석할 수 없음), `cache-damaged`(로컬 cache를 읽을 수 없어
    /// 원본에서 읽음), `save-recovered`(중단된 저장을 마저 맞춤), `save-quarantined`(판단할 수 없는 대상을 남기고
    /// 거래를 보존함).
    pub code: &'static str,
    /// 사람이 읽는 설명.
    pub message: String,
    /// 관련 파일(프로젝트 root 기준 `/` 경로). 모르면 `None`.
    pub path: Option<String>,
    /// 1-기반 줄.
    pub line: Option<usize>,
    /// 1-기반 열.
    pub column: Option<usize>,
}

impl SnapshotIssue {
    fn plain(severity: IssueSeverity, code: &'static str, message: String) -> SnapshotIssue {
        SnapshotIssue {
            severity,
            code,
            message,
            path: None,
            line: None,
            column: None,
        }
    }

    /// 파일·줄·열이 있으면 앞에 붙인 설명(`design/a.stellar.yaml:3:5: …`).
    pub fn located_message(&self) -> String {
        match (&self.path, self.line, self.column) {
            (Some(path), Some(line), Some(column)) => {
                format!("{path}:{line}:{column}: {}", self.message)
            }
            (Some(path), Some(line), None) => format!("{path}:{line}: {}", self.message),
            (Some(path), None, _) => format!("{path}: {}", self.message),
            (None, _, _) => self.message.clone(),
        }
    }

    /// 원본 진단을 `source-unreadable` 오류로 바꿉니다. 경로는 프로젝트 root 기준(`design/…`)입니다.
    pub fn source(diagnostic: &SourceDiagnostic) -> SnapshotIssue {
        SnapshotIssue {
            severity: IssueSeverity::Error,
            code: "source-unreadable",
            message: format!(
                "텍스트 원본을 읽을 수 없습니다: [{}] {}",
                diagnostic.code, diagnostic.cause
            ),
            path: diagnostic.path.as_ref().map(|path| {
                format!(
                    "{}/{path}",
                    stellar_project::document_io::session::DESIGN_DIR
                )
            }),
            line: diagnostic.line,
            column: diagnostic.column,
        }
    }

    /// cache를 읽을 수 없어 텍스트 원본에서 읽었다는 경고. 고치는 길은 실제로 cache를 고치는 것만 적습니다(CLI·MCP
    /// 쓰기는 손상된 cache를 고치지 않음).
    fn cache_damaged(reason: &str) -> SnapshotIssue {
        SnapshotIssue::plain(
            IssueSeverity::Warning,
            "cache-damaged",
            format!(
                "로컬 cache(.stellar/cache)를 읽을 수 없어 텍스트 원본에서 읽었습니다. `stellar cache rebuild`나 앱에서 \
                 프로젝트를 열면 cache를 새로 만듭니다: {reason}"
            ),
        )
    }

    /// [`Self::cache_damaged`]와 같되 cache에만 있는 편집이 있는지 판단할 수 없을 때(stamp가 없거나 stamp의 manifest를
    /// 읽을 수 없는데 읽을 수 있는 generation이 남음). 원본에서 다시 만들면 그 편집을 버릴 수 있다고 알립니다(ADR-0152
    /// 개정).
    fn cache_damaged_unknown_edits(reason: &str) -> SnapshotIssue {
        SnapshotIssue::plain(
            IssueSeverity::Warning,
            "cache-damaged",
            format!(
                "로컬 cache(.stellar/cache)를 읽을 수 없어 텍스트 원본에서 읽었습니다. stamp와 짝지을 수 없는 cache \
                 generation(manifest)이 남아 있어 원본에 없는 편집이 cache에만 있을 수 있습니다. `stellar cache rebuild`나 \
                 앱에서 프로젝트를 열면 원본에서 cache를 새로 만들며 그런 편집은 버립니다. 먼저 `stellar cache status`로 \
                 확인하세요: {reason}"
            ),
        )
    }

    /// 원본과 cache가 함께 움직여 원본에서 읽었고(원본이 이김), current cache generation `generation`에만 있던 편집이
    /// 결과에 없다는 경고(ADR-0152 개정).
    fn cache_edits_superseded(generation: u64) -> SnapshotIssue {
        SnapshotIssue::plain(
            IssueSeverity::Warning,
            "cache-edits-superseded",
            format!(
                "로컬 cache generation {generation}에 텍스트 원본에 아직 쓰지 않은 편집이 있었는데 원본도 그 뒤에 바뀌어, \
                 원본에서 읽었습니다(원본이 이깁니다). 그 편집은 이 결과에 없습니다. 살리려면 원본 변경을 잠시 되돌려 \
                 cache에서 읽고 저장한 뒤 원본 변경을 다시 적용하세요. 그 전에 쓰기나 `stellar cache rebuild`를 하면 그 \
                 편집이 든 generation은 보존 정책(직전 generation과 유예 시간) 뒤에 지워집니다"
            ),
        )
    }

    /// cache가 원본보다 앞선 snapshot에서 손상된 chunk를 원본에서 같은 주소로 만든 chunk로 대신 읽었다는 경고.
    fn cache_chunks_replaced(reason: &str) -> SnapshotIssue {
        SnapshotIssue::plain(
            IssueSeverity::Warning,
            "cache-damaged",
            format!(
                "로컬 cache(.stellar/cache)의 chunk가 손상되어, 같은 내용(같은 hash)을 텍스트 원본에서 만들어 읽었습니다. \
                 원본에 없는 cache의 편집은 그대로 읽었습니다. `stellar cache rebuild`가 손상 파일을 고칩니다(그 편집은 \
                 유지): {reason}"
            ),
        )
    }

    fn recovered(transaction: &RecoveredTransaction) -> SnapshotIssue {
        let quarantine = format!(".stellar/journal/quarantine-{}", transaction.id);
        match &transaction.outcome {
            RecoveryOutcome::Quarantined { conflicts } => SnapshotIssue {
                path: Some(quarantine.clone()),
                ..SnapshotIssue::plain(
                    IssueSeverity::Warning,
                    "save-quarantined",
                    format!(
                        "중단된 원본 저장을 맞추는 중 바깥에서 바뀐 파일이 있어 그 파일은 건드리지 않았습니다: {}. \
                         저장 전·후 내용은 {quarantine}에 남았습니다. 확인한 뒤 `stellar cache clean-journal`로 지우세요",
                        conflicts.join(", ")
                    ),
                )
            },
            RecoveryOutcome::Unreadable => SnapshotIssue {
                path: Some(quarantine.clone()),
                ..SnapshotIssue::plain(
                    IssueSeverity::Warning,
                    "save-quarantined",
                    format!(
                        "중단된 원본 저장 기록을 읽을 수 없어 원본을 건드리지 않고 {quarantine}에 남겼습니다. \
                         확인한 뒤 `stellar cache clean-journal`로 지우세요"
                    ),
                )
            },
            outcome => SnapshotIssue::plain(
                IssueSeverity::Info,
                "save-recovered",
                format!(
                    "중단된 원본 저장을 {}",
                    match outcome {
                        RecoveryOutcome::RolledForward => "새 내용으로 마저 맞췄습니다",
                        RecoveryOutcome::RolledBack => "저장 전 내용으로 되돌렸습니다",
                        _ => "파일을 바꾸기 전이라 버렸습니다",
                    }
                ),
            ),
        }
    }
}

/// 원본에서 다시 읽은 문서들(cache chunk를 읽지 못했을 때, ADR-0152 결정 1).
#[derive(Debug)]
struct SourceFallback {
    /// 첫 root 문서와 추가 root 문서(원본 순서)의 레코드와 Context.
    documents: Vec<(DocumentRecords, ContextSet)>,
}

/// snapshot이 본 텍스트 원본 상태(ADR-0113 결정 1).
#[derive(Debug)]
enum TextState {
    /// 텍스트 원본이 없습니다(chunk 프로젝트 또는 저장 전).
    Absent,
    /// 원본이 있고 문서는 cache에서 읽습니다(Cache·Forward).
    Cached,
    /// 원본에서 문서를 읽었습니다(FromText).
    Decoded(Box<TextDocument>),
    /// 원본을 읽거나 해석하지 못했습니다. 문서 읽기는 이 진단으로 거부합니다.
    Broken(SourceDiagnostic),
}

/// 앱 없이 연 읽기 전용 프로젝트 snapshot.
#[derive(Debug)]
pub struct ProjectSnapshot {
    root: PathBuf,
    git_link: GitLink,
    manifest: Manifest,
    project_id: StableId,
    /// 세트 선택을 더한 프로젝트 revision.
    revision: ProjectRevision,
    /// 원본·cache revision(세트 선택 없음).
    storage_revision: ProjectRevision,
    documents: Vec<DocumentDefinition>,
    chunk_kinds: Vec<ChunkKindCount>,
    generation: Option<LazyGeneration>,
    /// 낮은 schema generation을 메모리에서 migration한 결과(디스크는 원본 그대로).
    migrated: Option<MigratedGeneration>,
    schema: SchemaDecision,
    /// 열 때 평탄화한 활성 기본값 세트(실패하면 그 오류).
    style_defaults: Result<FlatSet, StyleDefaultsFileError>,
    /// 열 때 읽은 사용자 세트. 읽지 못했으면 `None`이고 그 오류는 `style_defaults`에 있습니다.
    user_sets: Option<UserSets>,
    /// revision에 더한 활성 세트 상태.
    style_defaults_key: StyleDefaultsKey,
    /// 열기 계획.
    plan: OpenPlan,
    /// 열 때 본 current manifest hash.
    current: Option<ContentHash>,
    /// 열 때 본 텍스트 원본 파일과 base(원본이 없으면 `None`).
    source: Option<SourceFiles>,
    text: TextState,
    /// 열 때 정해진 진단(원본 읽기 실패·cache 손상·복구한 저장, ADR-0152).
    issues: Vec<SnapshotIssue>,
    /// cache chunk를 읽지 못한 문서 읽기가 처음 만든 원본 해석 결과(ADR-0152 결정 1, Cache 계획).
    fallback: std::sync::OnceLock<Result<SourceFallback, SourceDiagnostic>>,
    /// cache가 원본보다 앞선 snapshot에서 손상 chunk를 대신할 원본 chunk(ADR-0152 결정 1, Forward 계획).
    source_chunks: std::sync::OnceLock<Result<stellar_project::cache::SourceChunks, String>>,
    /// 원본으로 대신 읽게 만든 첫 cache 손상의 경고.
    fallback_issue: std::sync::OnceLock<SnapshotIssue>,
}

impl ProjectSnapshot {
    /// 연 프로젝트 root 경로(진단 문맥용, 결과 출력에는 넣지 않습니다).
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `.git` 링크 종류.
    pub fn git_link(&self) -> GitLink {
        self.git_link
    }

    /// 검증한 `stellar.yaml`.
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// 매니페스트의 project id.
    pub fn project_id(&self) -> StableId {
        self.project_id
    }

    /// 프로젝트 revision: 열린 원본·cache 기준 revision에 열 때 본 활성 기본값 세트 선택을 더한 값(모듈 문서 5번).
    /// 쓰기 명령의 base revision은 이 값과 비교합니다.
    pub fn revision(&self) -> ProjectRevision {
        self.revision
    }

    /// 세트 선택을 더하지 않은 원본·cache revision(모듈 문서 5번). 쓰기 경로가 새 세트 선택으로 결과 revision을 다시
    /// 계산할 때 씁니다([`ProjectRevision::with_style_defaults`]).
    pub fn storage_revision(&self) -> ProjectRevision {
        self.storage_revision
    }

    /// 열 때 읽은 사용자 세트로 `name` 세트를 푼 revision용 세트 상태(ADR-0135 결정 2). 열 때 고른 세트면
    /// [`Self::revision`]에 더한 값과 같습니다. 같은 쓰기에서 세트를 바꾸는 경로가 결과 revision에 새 세트를 더할 때
    /// 씁니다.
    pub fn style_defaults_key(&self, name: &str) -> StyleDefaultsKey {
        if name == self.style_defaults_key.name() {
            return self.style_defaults_key.clone();
        }
        resolve_key(name, self.user_sets.as_ref(), &self.style_defaults)
    }

    /// 문서 정의. cache에서 읽으면 DocumentManifest chunk 순서(chunk id 오름차순), 원본에서 읽으면 원본의 root
    /// 문서 하나입니다.
    pub fn documents(&self) -> &[DocumentDefinition] {
        &self.documents
    }

    /// generation의 chunk kind별 개수(kind code 오름차순). 저장된 generation이 없으면 빈 목록.
    pub fn chunk_kinds(&self) -> &[ChunkKindCount] {
        &self.chunk_kinds
    }

    /// 문서를 읽는 곳의 chunk kind별 개수(kind code 오름차순). cache에서 읽으면 [`Self::chunk_kinds`]이고, 원본에서 읽으면
    /// (FromText) 원본을 cache와 같은 방법으로 직렬화한 chunk의 것입니다(`stellar cache rebuild`가 만들 generation과
    /// 같음). cache가 없거나 원본보다 뒤처져도 지원하지 않는 record 판정(내보내기)이 cache가 있을 때와 같은 근거를 보게
    /// 합니다(ADR-0152 개정). 원본을 직렬화할 수 없으면 그 이유입니다.
    pub fn read_chunk_kinds(&self) -> Result<Vec<ChunkKindCount>, String> {
        if !self.reads_from_text() {
            return Ok(self.chunk_kinds.clone());
        }
        let Some(files) = self.source.as_ref() else {
            return Err("텍스트 원본을 읽을 수 없습니다".into());
        };
        let chunks = self.source_chunks.get_or_init(|| {
            stellar_project::cache::SourceChunks::from_source(files).map_err(|e| e.to_string())
        });
        let chunks = chunks.as_ref().map_err(Clone::clone)?;
        Ok(kind_counts(chunks.kind_counts().clone()))
    }

    /// 열린 cache generation(저장된 generation이 없으면 `None`). FromText snapshot에서는 원본보다 뒤처진 cache입니다
    /// (모듈 문서).
    pub fn generation(&self) -> Option<&LazyGeneration> {
        self.generation.as_ref()
    }

    /// 열린 generation의 schema 판정(IX.11.21). 저장된 generation이 없거나 원본에서 읽으면
    /// [`SchemaDecision::Current`]입니다.
    pub fn schema(&self) -> SchemaDecision {
        self.schema
    }

    /// 열기 계획(ADR-0113 결정 1).
    pub fn open_plan(&self) -> OpenPlan {
        self.plan
    }

    /// 열 때 본 current manifest hash(cache가 없으면 `None`).
    pub fn current_manifest(&self) -> Option<ContentHash> {
        self.current
    }

    /// 열 때 본 텍스트 원본 파일과 base(원본이 없으면 `None`).
    pub fn source_files(&self) -> Option<&SourceFiles> {
        self.source.as_ref()
    }

    /// 문서를 원본에서 읽었는지(FromText).
    pub fn reads_from_text(&self) -> bool {
        matches!(self.text, TextState::Decoded(_) | TextState::Broken(_))
    }

    /// 원본을 읽거나 해석하지 못했으면 그 진단.
    pub fn source_diagnostic(&self) -> Option<&SourceDiagnostic> {
        match &self.text {
            TextState::Broken(diagnostic) => Some(diagnostic),
            _ => None,
        }
    }

    /// 프로젝트를 연 일에 대한 진단(ADR-0152): 원본을 읽을 수 없음(오류), 로컬 cache를 읽을 수 없어 원본에서 읽음
    /// (경고), 중단된 저장을 복구함(정보·경고). 문서를 읽다가 cache chunk 손상을 만나 원본으로 대신 읽었으면 그 경고도
    /// 담습니다(그 읽기 뒤에 부르면). 문서 목록을 도는 명령(`validate`·`ci`·`diagnose`·`query project`)은 이 목록을 결과에
    /// 함께 싣습니다. 원본을 읽을 수 없는 snapshot을 "문서 0개"로 보고하지 않기 위함입니다.
    pub fn issues(&self) -> Vec<SnapshotIssue> {
        let mut issues = self.issues.clone();
        if let Some(issue) = self.fallback_issue.get() {
            if !issues.iter().any(|issue| issue.code == "cache-damaged") {
                issues.push(issue.clone());
            }
        }
        issues
    }

    /// 오류 심각도 진단이 있는지([`Self::issues`]). 원본을 읽을 수 없으면 `true`입니다.
    pub fn has_issue_errors(&self) -> bool {
        self.issues
            .iter()
            .any(|issue| issue.severity == IssueSeverity::Error)
    }

    /// cache chunk를 읽지 못한 문서를 원본으로 대신 읽습니다(ADR-0152 결정 1). 원본은 열 때 메모리로 읽은 파일입니다.
    ///
    /// - cache가 원본과 짝(Cache 계획)이면 원본의 그 문서를 읽습니다. 같은 의미라 같은 snapshot의 다른 결과와 섞이지
    ///   않습니다. 원본에 그 문서가 없으면 처음 오류를 돌려줍니다.
    /// - cache가 원본보다 앞서면(Forward 계획) 원본의 문서는 cache revision보다 옛 내용일 수 있어 그대로 쓰지 않습니다.
    ///   cache에서 읽되 손상 chunk만 원본에서 같은 주소(hash·kind)로 만든 chunk로 대신 읽고
    ///   ([`stellar_project::cache::load_document_with_source_chunks`]), 같은 주소가 원본에 없으면 오류입니다.
    fn source_fallback(
        &self,
        document: StableId,
        error: DocumentReadError,
    ) -> Result<DocumentModel, DocumentReadError> {
        let Some(files) = self.source.as_ref() else {
            return Err(error);
        };
        if self.plan == OpenPlan::Forward {
            return self.source_chunk_fallback(files, document, error);
        }
        let decoded = self.fallback.get_or_init(|| {
            let all = || files.files.keys().cloned().collect();
            let project = decode_source(files).map_err(|e| diagnose(&files.files, &all(), &e))?;
            let primary = project.document.document_id();
            let extras =
                stellar_project::document_io::session::decode_extra_documents(files, primary)
                    .map_err(|e| diagnose(&files.files, &all(), &e))?;
            let mut documents = Vec::with_capacity(1 + extras.len());
            for model in std::iter::once(&project.document).chain(&extras) {
                let records = model.to_records().map_err(|e| SourceDiagnostic {
                    path: None,
                    line: None,
                    column: None,
                    code: "invalid-source",
                    cause: e.to_string(),
                })?;
                documents.push((records, model.context().live(model)));
            }
            Ok(SourceFallback { documents })
        });
        let fallback = match decoded {
            Ok(fallback) => fallback,
            Err(diagnostic) => {
                return Err(DocumentReadError::Records(format!(
                    "cache를 읽을 수 없고({error}) 텍스트 원본도 읽을 수 없습니다: {diagnostic}"
                )))
            }
        };
        let Some((records, context)) = fallback
            .documents
            .iter()
            .find(|(records, _)| records.definition.id == document)
        else {
            return Err(error);
        };
        let (mut model, _) = DocumentModel::from_records(records.clone())
            .map_err(|e| DocumentReadError::Records(format!("{e:?}")))?;
        model.replace_context(context.clone());
        model.replace_style_defaults(self.model_style_defaults());
        let _ = self
            .fallback_issue
            .set(SnapshotIssue::cache_damaged(&error.to_string()));
        Ok(model)
    }

    /// cache가 원본보다 앞선 snapshot의 손상 문서 읽기([`Self::source_fallback`]의 Forward 분기).
    fn source_chunk_fallback(
        &self,
        files: &SourceFiles,
        document: StableId,
        error: DocumentReadError,
    ) -> Result<DocumentModel, DocumentReadError> {
        let ahead = |why: String| {
            DocumentReadError::Records(format!(
                "로컬 cache에 텍스트 원본에 없는 편집이 있는데 이 문서의 cache chunk를 읽을 수 없고({error}), {why}. \
                 원본의 옛 내용으로 대신 읽지 않았습니다. `stellar cache rebuild`로 고칠 수 있는지 확인하고, 고칠 수 \
                 없으면 `stellar cache rebuild --discard-cache-edits`가 그 편집을 버리고 원본에서 다시 만듭니다"
            ))
        };
        let Some(generation) = self.generation.as_ref().filter(|_| self.migrated.is_none()) else {
            return Err(ahead("원본으로 고칠 수 없는 generation입니다".into()));
        };
        let chunks = self.source_chunks.get_or_init(|| {
            stellar_project::cache::SourceChunks::from_source(files).map_err(|e| e.to_string())
        });
        let chunks = chunks
            .as_ref()
            .map_err(|why| ahead(format!("텍스트 원본도 읽을 수 없습니다({why})")))?;
        let (loaded, _) =
            stellar_project::cache::load_document_with_source_chunks(generation, document, chunks)
                .map_err(|why| ahead(format!("원본에 같은 내용의 chunk가 없습니다({why})")))?;
        let mut model = loaded.model;
        model.replace_style_defaults(self.model_style_defaults());
        let _ = self
            .fallback_issue
            .set(SnapshotIssue::cache_chunks_replaced(&error.to_string()));
        Ok(model)
    }

    /// 원본에서 읽은 문서 밖 의미(FromText일 때만). cache로 연 snapshot은 원본을 해석하지 않았으므로 `None`입니다.
    pub fn decoded_library(&self) -> Option<&SourceLibrary> {
        match &self.text {
            TextState::Decoded(document) => Some(&document.library),
            _ => None,
        }
    }

    /// 디스크의 원본·cache와 활성 사용자 세트가 열 때와 같은지(MCP snapshot 재사용 판정, ADR-0113 결정 2). 원본
    /// 파일 bytes를 다시 읽어 hash를 비교하고, 사용자 세트를 골랐으면 세트 파일을 다시 풀어 revision용 세트 상태를
    /// 비교합니다(ADR-0135 결정 2). 읽을 수 없으면 `false`입니다. `stellar.yaml` 비교는 호출자 몫입니다.
    pub fn disk_unchanged(&self) -> bool {
        match observe(&self.root) {
            Ok(disk) => {
                disk.current == self.current
                    && disk.text.as_ref().map(|text| &text.base)
                        == self.source.as_ref().map(|text| &text.base)
                    && StyleDefaultsKey::load(&self.root, self.style_defaults_key.name())
                        == self.style_defaults_key
            }
            Err(_) => false,
        }
    }

    /// 열 때 `stellar.yaml`이 고른 활성 기본값 세트 이름(키가 없으면 `css`). 문서 모델 거울의 원본입니다.
    pub fn style_defaults_name(&self) -> &str {
        active_name(&self.manifest)
    }

    /// 열 때 `extends` 사슬을 풀어 평탄화한 활성 기본값 세트(ADR-0082 결정 1·4). 사용자 세트 파일이 하나라도
    /// 잘못됐거나 없는 세트를 고르면 그 오류입니다. 값·배치 해석은 이 값이 아니라 문서 모델 거울
    /// ([`Self::model_style_defaults`])을 씁니다(ADR-0154 결정 2).
    pub fn style_defaults(&self) -> Result<&FlatSet, &StyleDefaultsFileError> {
        self.style_defaults.as_ref()
    }

    /// 문서 모델에 거울로 넣는 활성 기본값 세트(이름과 열 때 읽은 사용자 세트, ADR-0154 결정 2). 사용자 세트 파일을
    /// 읽지 못했으면 내장 세트는 그대로 풀리고, 사용자 세트 이름은 그 읽기 오류를 원인으로 풀리지 않습니다.
    pub fn model_style_defaults(&self) -> ActiveStyleDefaults {
        let user = match (&self.user_sets, &self.style_defaults) {
            (Some(sets), _) => Ok(Arc::new(sets.clone())),
            (None, Err(error)) => Err(UserSetsReadError {
                code: error.code(),
                message: error.to_string(),
            }),
            (None, Ok(_)) => Ok(Arc::default()),
        };
        ActiveStyleDefaults::from_read(self.style_defaults_name(), user)
    }

    /// 문서 하나의 런타임 모델을 만듭니다(VI.10.3). cache에서 읽으면 그 문서의 chunk만, 원본에서 읽으면 연 원본의
    /// 문서를 복제합니다. 모델의 활성 세트 거울은 [`Self::model_style_defaults`](이름과 열 때 읽은 사용자 세트)입니다
    /// (ADR-0087, ADR-0154 결정 2). 원본이 있는 프로젝트에서 cache chunk를 읽지 못하면 원본으로 대신 읽습니다: cache가
    /// 원본과 짝이면 원본의 그 문서를, 원본보다 앞서면 손상 chunk만 원본에서 같은 주소로 만든 chunk를 읽습니다
    /// (ADR-0152 결정 1, `cache-damaged` 경고).
    pub fn document_model(&self, document: StableId) -> Result<DocumentModel, DocumentReadError> {
        match &self.text {
            TextState::Broken(diagnostic) => {
                return Err(DocumentReadError::Records(format!(
                    "텍스트 원본을 읽을 수 없습니다: {diagnostic}"
                )))
            }
            TextState::Decoded(text) => {
                if text.records.definition.id != document {
                    return Err(DocumentReadError::UnknownDocument { document });
                }
                let (mut model, _) = DocumentModel::from_records(text.records.clone())
                    .map_err(|e| DocumentReadError::Records(format!("{e:?}")))?;
                model.replace_context(text.context.clone());
                model.replace_style_defaults(self.model_style_defaults());
                return Ok(model);
            }
            TextState::Absent | TextState::Cached => {}
        }
        if let SchemaDecision::Reject(rejection) = self.schema {
            return Err(DocumentReadError::Schema(rejection));
        }
        let generation = self
            .generation
            .as_ref()
            .filter(|_| self.documents.iter().any(|d| d.id == document))
            .ok_or(DocumentReadError::UnknownDocument { document })?;
        let loaded = match &self.migrated {
            Some(migrated) => migrated.load_document(document),
            None => stellar_project::document_io::load::load_document_from_generation(
                generation,
                document,
                &mut NoopRecorder,
            ),
        };
        let loaded = match loaded {
            Ok(loaded) => loaded,
            Err(LoadDocumentError::UnknownDocument { document }) => {
                return Err(DocumentReadError::UnknownDocument { document })
            }
            // 원본이 있는 프로젝트의 cache는 언제든 다시 만들 수 있는 사본입니다. chunk를 읽지 못하면 원본에서 읽습니다
            // (ADR-0059 결정 3, ADR-0152 결정 1). 원본이 없는 chunk 프로젝트는 cache가 유일한 원본이라 오류입니다.
            Err(other) => return self.source_fallback(document, DocumentReadError::Load(other)),
        };
        let mut model = loaded.model;
        model.replace_style_defaults(self.model_style_defaults());
        Ok(model)
    }

    /// 문서 하나의 영속 레코드를 만듭니다(VI.10.3, canonical 정렬).
    pub fn document_records(
        &self,
        document: StableId,
    ) -> Result<DocumentRecords, DocumentReadError> {
        let mut records = self
            .document_model(document)?
            .to_records()
            .map_err(|e| DocumentReadError::Records(e.to_string()))?;
        records.sort_canonical();
        Ok(records)
    }
}

/// 문서 chunk를 읽지 않는 가벼운 검사 결과(IV.5.1 probe).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectProbe {
    /// 프로젝트 root 경로(진단 문맥용).
    pub root: PathBuf,
    /// `.git` 링크 종류.
    pub git_link: GitLink,
    /// 검증한 `stellar.yaml`.
    pub manifest: Manifest,
}

/// 경로를 가볍게 검사합니다: 디렉터리 확인 → root 검증 → `stellar.yaml` probe(IV.5.1).
///
/// 문서 chunk(`design/`)는 읽지 않고 파일을 만들거나 바꾸지 않습니다.
pub fn probe(path: &Path) -> Result<ProjectProbe, OpenError> {
    let metadata = std::fs::metadata(path).map_err(|e| OpenError::Path { kind: e.kind() })?;
    if !metadata.is_dir() {
        return Err(OpenError::NotADirectory);
    }
    let probe = probe_project(path).map_err(|e| match e {
        ProbeError::Root(root) => OpenError::NotAProject(root),
        ProbeError::ManifestRead { kind } => OpenError::ManifestRead { kind },
        ProbeError::ManifestSyntax(e) => OpenError::ManifestSyntax(e),
        ProbeError::ManifestSchema(e) => OpenError::ManifestSchema(e),
    })?;
    Ok(ProjectProbe {
        root: probe.root,
        git_link: probe.git_link,
        manifest: probe.manifest,
    })
}

fn pointer_error(error: CurrentPointerError) -> OpenError {
    OpenError::Storage(LazyLoadError::Load(LoadError::CurrentPointer(error)))
}

fn journal_error(error: stellar_storage::journal::JournalError) -> OpenError {
    let busy = matches!(error, stellar_storage::journal::JournalError::Busy);
    OpenError::Journal {
        busy,
        message: ObserveError::Journal(error).to_string(),
    }
}

/// 원본을 관찰합니다. 원본을 읽지 못한 것은 열기 실패가 아니라 문서 읽기 거부입니다(모듈 문서 3번). 원본이 있으면
/// (읽지 못해도) 읽을 수 없는 current pointer는 cache 손상으로 봅니다(ADR-0152 결정 1).
fn observe_disk(root: &Path) -> Result<(DiskSource, Option<SourceDiagnostic>), OpenError> {
    match observe_reporting(root) {
        Ok(disk) => Ok((disk, None)),
        Err((ObserveError::Pointer(error), _)) => Err(pointer_error(error)),
        Err((ObserveError::Journal(error), _)) => Err(journal_error(error)),
        // 원본을 읽을 수 없어도 그 직전에 복구한 중단된 저장은 알립니다(복구가 원본을 바꾼 바로 그 읽기).
        Err((ObserveError::Source(error), recovered)) => {
            let (current, cache_damage) =
                observe_pointer(root, true).map_err(|error| match error {
                    ObserveError::Pointer(error) => pointer_error(error),
                    other => OpenError::Migration(other.to_string()),
                })?;
            let diagnostic = diagnose(&BTreeMap::new(), &BTreeSet::new(), &error);
            Ok((
                DiskSource {
                    text: None,
                    current,
                    stamp: None,
                    plan: OpenPlan::FromText,
                    cache_damage,
                    cache_edits_unknown: false,
                    superseded_generation: None,
                    recovered,
                },
                Some(diagnostic),
            ))
        }
    }
}

/// 열린 cache generation과 거기서 읽은 문서 정의·revision·chunk 개수.
pub(crate) struct CacheView {
    generation: LazyGeneration,
    revision: ProjectRevision,
    documents: Vec<DocumentDefinition>,
    chunk_kinds: Vec<ChunkKindCount>,
}

/// current generation을 열고 DocumentManifest chunk의 문서 정의를 읽습니다(V.6.6 lazy: 다른 chunk는 읽지 않음).
pub(crate) fn open_cache(root: &Path, project_id: StableId) -> Result<CacheView, OpenError> {
    let generation =
        LazyGeneration::open(root, project_id, &mut NoopRecorder).map_err(OpenError::Storage)?;
    let manifest = generation.manifest();
    let (_, manifest_hash) = manifest
        .encode_with_hash()
        .map_err(|e| OpenError::Storage(LazyLoadError::Load(LoadError::Manifest(e))))?;
    let revision = ProjectRevision::Saved {
        generation: manifest.generation,
        hash: manifest_hash,
    };
    let mut documents = Vec::new();
    for (pointer, payload) in generation.document_manifest_records() {
        let chunk = DocumentManifestChunk::decode_for_schema(pointer.schema_version, payload)
            .map_err(|e| {
                OpenError::Document(DocumentReadError::Load(LoadDocumentError::Manifest(e)))
            })?;
        documents.push(chunk.definition);
    }
    let mut counts: BTreeMap<u32, usize> = BTreeMap::new();
    for pointer in &manifest.chunk_pointers {
        *counts.entry(pointer.kind.0).or_default() += 1;
    }
    let chunk_kinds = kind_counts(counts);
    Ok(CacheView {
        generation,
        revision,
        documents,
        chunk_kinds,
    })
}

/// kind code별 개수에 registry 이름을 붙입니다(kind code 오름차순).
fn kind_counts(counts: BTreeMap<u32, usize>) -> Vec<ChunkKindCount> {
    counts
        .into_iter()
        .map(|(code, count)| ChunkKindCount {
            name: INITIAL_KINDS
                .iter()
                .find(|(kind, _)| kind.0 == code)
                .map(|(_, name)| *name),
            code,
            count,
        })
        .collect()
}

/// 원본 파일을 해석한 상태(FromText).
fn decode_text(files: &SourceFiles) -> Result<TextState, OpenError> {
    match decode_source(files) {
        Ok(project) => {
            let (model, library) = SourceLibrary::split(project);
            let context = model.context().live(&model);
            let mut records = model
                .to_records()
                .map_err(|e| OpenError::Document(DocumentReadError::Records(e.to_string())))?;
            records.sort_canonical();
            Ok(TextState::Decoded(Box::new(TextDocument {
                records,
                context,
                library,
            })))
        }
        Err(error) => {
            let all = files.files.keys().cloned().collect();
            Ok(TextState::Broken(diagnose(&files.files, &all, &error)))
        }
    }
}

/// 프로젝트를 앱 없이 읽기 전용으로 엽니다(모듈 문서 순서).
///
/// 원본이 있는 프로젝트(원본을 읽을 수 없어도)의 cache는 언제든 다시 만들 수 있는 사본입니다(ADR-0059 결정 3). current
/// pointer·manifest·DocumentManifest chunk를 읽을 수 없으면 열기를 실패시키지 않고 cache 없이 원본에서 읽습니다
/// ([`OpenPlan::FromText`], `cache-damaged` 경고, ADR-0152 결정 1). 원본이 없는 chunk 프로젝트는 cache가 유일한
/// 원본이라 그대로 [`OpenError::Storage`]입니다. cache가 원본보다 앞서면(Forward 계획, 읽을 수 없는 current pointer
/// 뒤에 stamp보다 새 generation이 남은 경우 포함) 원본은 최신이 아니므로 원본으로 대신 읽지 않고
/// [`OpenError::CacheAhead`]입니다.
pub fn open_snapshot(path: &Path) -> Result<ProjectSnapshot, OpenError> {
    let probe = probe(path)?;
    let project_id = parse_project_id(&probe.manifest.project.id).ok_or_else(|| {
        OpenError::InvalidProjectId {
            id: probe.manifest.project.id.clone(),
        }
    })?;
    let (disk, unreadable) = observe_disk(&probe.root)?;
    let has_source = disk.text.is_some() || unreadable.is_some();
    let mut plan = disk.plan;
    let mut cache_damage = disk.cache_damage.clone();

    let cache = match disk.current {
        // current pointer를 읽을 수 없는데 stamp보다 새 generation이 남아 cache가 원본보다 앞섰습니다(관찰이 Forward로
        // 정함). 원본은 최신이 아니므로 원본으로 대신 읽지 않습니다(ADR-0152 결정 1). `stellar cache rebuild`가 pointer를
        // 되돌립니다.
        None if plan == OpenPlan::Forward => {
            return Err(OpenError::CacheAhead(
                cache_damage.unwrap_or_else(|| "current pointer를 읽을 수 없습니다".into()),
            ))
        }
        None => None,
        Some(_) => match open_cache(&probe.root, project_id) {
            Ok(cache) => Some(cache),
            // cache가 원본보다 앞서면(원본에 없는 편집이 cache에만 있음) 원본은 최신 상태가 아닙니다. 원본으로 대신
            // 읽으면 그 편집이 보이지 않고 그 snapshot 위의 쓰기가 편집을 지우므로 열지 않습니다(ADR-0152 결정 1).
            // `stellar cache rebuild`가 원본에서 똑같이 만들 수 있는 손상이면 고칩니다.
            Err(error) if plan == OpenPlan::Forward => {
                return Err(OpenError::CacheAhead(error.to_string()))
            }
            Err(error) if has_source => {
                cache_damage = Some(error.to_string());
                None
            }
            Err(error) => return Err(error),
        },
    };
    if cache.is_none() && matches!(plan, OpenPlan::Cache | OpenPlan::Forward) {
        // cache를 읽을 수 없으면 원본이 Git 원본입니다(cache 없는 열기와 같음).
        plan = OpenPlan::FromText;
    }

    let text = match (plan, &disk.text, unreadable) {
        (_, _, Some(diagnostic)) => TextState::Broken(diagnostic),
        (OpenPlan::FromText, Some(files), None) => decode_text(files)?,
        (_, Some(_), None) => TextState::Cached,
        (_, None, None) => TextState::Absent,
    };
    let from_text = matches!(text, TextState::Decoded(_) | TextState::Broken(_));

    let schema = match (&cache, from_text) {
        (Some(cache), false) => decide(
            cache.generation.manifest().schema_version,
            &MigrationPolicy::PRODUCT,
        ),
        _ => SchemaDecision::Current,
    };
    let migrated = match (schema, &cache) {
        (SchemaDecision::MigrateInMemory { .. }, Some(cache)) => Some(
            MigratedGeneration::from_lazy(&cache.generation, &MigrationPolicy::PRODUCT)
                .map_err(|e| OpenError::Migration(e.to_string()))?,
        ),
        _ => None,
    };

    let (cache_revision, mut documents, chunk_kinds, generation) = match cache {
        None => (ProjectRevision::Unsaved, Vec::new(), Vec::new(), None),
        Some(cache) => {
            // 원본을 읽을 수 없으면 문서 목록은 cache의 것입니다(문서 읽기는 원본 진단으로 거부).
            let documents = if !from_text || matches!(text, TextState::Broken(_)) {
                cache.documents
            } else {
                Vec::new()
            };
            (
                cache.revision,
                documents,
                cache.chunk_kinds,
                Some(cache.generation),
            )
        }
    };
    if let Some(migrated) = &migrated {
        // 문서 정의는 migration한 DocumentManifest에서 다시 읽습니다.
        documents = Vec::new();
        for chunk in migrated
            .chunks()
            .iter()
            .filter(|chunk| chunk.kind == stellar_storage::chunk::kinds::KIND_DOCUMENT_MANIFEST)
        {
            let manifest =
                DocumentManifestChunk::decode_for_schema(chunk.schema_version, &chunk.payload)
                    .map_err(|e| {
                        OpenError::Document(DocumentReadError::Load(LoadDocumentError::Manifest(e)))
                    })?;
            documents.push(manifest.definition);
        }
    }
    if let TextState::Decoded(text) = &text {
        documents = vec![text.records.definition.clone()];
    }
    let revision = if from_text {
        text_revision(
            cache_revision.generation(),
            disk.current,
            disk.text.as_ref().map(|text| &text.base),
        )
    } else {
        cache_revision
    };

    let mut issues: Vec<SnapshotIssue> = disk
        .recovered
        .iter()
        .map(SnapshotIssue::recovered)
        .collect();
    if let TextState::Broken(diagnostic) = &text {
        issues.push(SnapshotIssue::source(diagnostic));
    }
    if let Some(reason) = &cache_damage {
        issues.push(if disk.cache_edits_unknown {
            SnapshotIssue::cache_damaged_unknown_edits(reason)
        } else {
            SnapshotIssue::cache_damaged(reason)
        });
    }
    if let Some(generation) = disk.superseded_generation {
        issues.push(SnapshotIssue::cache_edits_superseded(generation));
    }

    // 활성 세트 평탄화는 `active_set`과 같은 두 단계(사용자 세트 읽기 → 평탄화)입니다. 다른 이름의 revision용 세트
    // 상태를 만들 수 있도록 읽은 사용자 세트를 둡니다.
    let selection = active_name(&probe.manifest);
    let (user_sets, style_defaults) = match load_user_sets(&probe.root) {
        Ok(sets) => {
            let flat = flatten_named(selection, &sets);
            (Some(sets), flat)
        }
        Err(error) => (None, Err(error)),
    };
    let style_defaults_key = resolve_key(selection, user_sets.as_ref(), &style_defaults);
    let selected = revision.with_style_defaults(&style_defaults_key);
    Ok(ProjectSnapshot {
        style_defaults,
        user_sets,
        style_defaults_key,
        root: probe.root,
        git_link: probe.git_link,
        manifest: probe.manifest,
        project_id,
        revision: selected,
        storage_revision: revision,
        documents,
        chunk_kinds,
        generation,
        migrated,
        schema,
        plan,
        current: disk.current,
        source: disk.text,
        text,
        issues,
        fallback: std::sync::OnceLock::new(),
        source_chunks: std::sync::OnceLock::new(),
        fallback_issue: std::sync::OnceLock::new(),
    })
}

/// 폴더 `root`(작업 트리 또는 materialize한 Git tree)의 텍스트 원본 문서 semantic snapshot(ADR-0113 결정 6). 텍스트
/// 원본이 없으면 `Ok(None)`이고 호출자는 generation을 읽습니다. 원본이 있으면 cache가 아니라 원본이 Git 원본입니다.
/// 읽기 전에 중단된 원본 저장을 복구합니다.
pub fn source_semantic(
    root: &Path,
) -> Result<Option<stellar_semantic_diff::snapshot::SemanticSnapshot>, String> {
    // 작업 트리면 중단된 원본 저장의 섞인 파일을 읽지 않도록 먼저 복구합니다(ADR-0152 결정 5). materialize한 Git tree에는
    // journal이 없어 아무것도 하지 않습니다.
    stellar_project::document_io::session::recover_interrupted_saves(root)
        .map_err(|e| ObserveError::Journal(e).to_string())?;
    let Some(files) =
        stellar_project::document_io::session::read_source(root).map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };
    source_semantic_of(&files).map(Some)
}

/// 이미 읽은 텍스트 원본 파일 집합의 semantic snapshot([`source_semantic`]의 해석 부분). 원본 digest로 결과를 보관하는
/// 호출자(semantic Git status, ADR-0153 결정 4)가 digest를 낸 bytes 그대로 해석하게 합니다.
pub fn source_semantic_of(
    files: &stellar_project::document_io::session::SourceFiles,
) -> Result<stellar_semantic_diff::snapshot::SemanticSnapshot, String> {
    let project = decode_source(files).map_err(|e| {
        let all = files.files.keys().cloned().collect();
        diagnose(&files.files, &all, &e).to_string()
    })?;
    // 추가 root 문서(ADR-0131 결정 3)도 원본 의미입니다. cache generation이 모든 root 문서를 담으므로 비교도 모두
    // 담습니다(ADR-0145 결정 2).
    let extra = stellar_project::document_io::session::decode_extra_documents(
        files,
        project.document.document_id(),
    )
    .map_err(|e| e.to_string())?;
    let mut parts = Vec::with_capacity(1 + extra.len());
    for model in std::iter::once(&project.document).chain(&extra) {
        let mut records = model.to_records().map_err(|e| e.to_string())?;
        records.sort_canonical();
        parts.push((records, model.context().live(model)));
    }
    let inputs: Vec<crate::diff::DocumentInput<'_>> = parts
        .iter()
        .map(|(records, context)| crate::diff::DocumentInput { records, context })
        .collect();
    crate::diff::snapshot_of(&inputs).map_err(|e| e.0)
}

/// 열 때 읽은 사용자 세트(`sets`, 읽지 못했으면 `None`이고 그 오류는 `active`에 있음)로 `name`의 revision용 세트
/// 상태를 만듭니다.
fn resolve_key(
    name: &str,
    sets: Option<&UserSets>,
    active: &Result<FlatSet, StyleDefaultsFileError>,
) -> StyleDefaultsKey {
    match (sets, active) {
        (Some(sets), _) => StyleDefaultsKey::resolve(name, Ok(sets)),
        (None, Err(error)) => StyleDefaultsKey::resolve(name, Err(error)),
        // 열기 순서상 사용자 세트를 읽지 못하면 활성 세트도 그 오류입니다. 닿지 않는 경우라 빈 세트로 풉니다.
        (None, Ok(_)) => StyleDefaultsKey::resolve(name, Ok(&UserSets::new())),
    }
}

/// 원본에서 읽은 상태의 revision(모듈 문서 5번): 다음 cache generation 번호와 원본 revision hash. 원본을 읽지 못한
/// 상태는 빈 원본으로 계산합니다(읽을 수 있게 되면 값이 바뀜). 세트 선택은 더하지 않습니다. 앱 창이 원본만 반영하고
/// cache 맞춤 쓰기를 남긴 상태의 revision도 이 함수로 만듭니다(ADR-0135 결정 3).
pub fn text_revision(
    cache_generation: u64,
    current: Option<ContentHash>,
    base: Option<&SourceBase>,
) -> ProjectRevision {
    let empty = SourceBase::default();
    ProjectRevision::Saved {
        generation: cache_generation + 1,
        hash: source_revision(current, base.unwrap_or(&empty)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{
        file_digest, save_documents, scaffold_project, TempDir, PROJECT_ID_TEXT,
    };
    use stellar_document::test_support::random_document::random_valid_document;
    use stellar_storage::generation::current::read_current_pointer;

    #[test]
    fn unsaved_project_has_g0_revision_and_no_documents() {
        let dir = TempDir::new("unsaved");
        scaffold_project(&dir.path);
        let snapshot = open_snapshot(&dir.path).unwrap();
        assert_eq!(snapshot.revision(), ProjectRevision::Unsaved);
        assert!(snapshot.documents().is_empty());
        assert!(snapshot.chunk_kinds().is_empty());
        assert!(snapshot.generation().is_none());
        assert_eq!(
            snapshot.project_id(),
            parse_project_id(PROJECT_ID_TEXT).unwrap()
        );
        assert_eq!(snapshot.git_link(), GitLink::Directory);
    }

    #[test]
    fn revision_includes_the_style_defaults_selection() {
        // ADR-0128 결정 2: 프로젝트 revision은 원본·cache revision에 stellar.yaml 세트 선택을 더한 값입니다. 기본
        // 세트는 표기를 바꾸지 않고, 저장 전 프로젝트에 다른 세트를 고르면 `g0:<hash>`입니다.
        let dir = TempDir::new("selection");
        scaffold_project(&dir.path);
        stellar_project::manifest_style_defaults::set_active(&dir.path, "react-native").unwrap();
        let snapshot = open_snapshot(&dir.path).unwrap();
        assert_eq!(snapshot.storage_revision(), ProjectRevision::Unsaved);
        assert_eq!(
            snapshot.revision(),
            ProjectRevision::Unsaved
                .with_style_defaults(&snapshot.style_defaults_key("react-native"))
        );
        assert!(snapshot.revision().token().starts_with("g0:sha256:"));
        stellar_project::manifest_style_defaults::set_active(&dir.path, "css").unwrap();
        assert_eq!(
            open_snapshot(&dir.path).unwrap().revision(),
            ProjectRevision::Unsaved
        );
    }

    #[test]
    fn revision_includes_the_flattened_user_set_and_reuse_sees_set_file_edits() {
        // ADR-0135 결정 2: 사용자 세트를 고르면 세트 파일의 뜻이 바뀔 때 revision이 바뀝니다. 사슬 밖 파일과 뜻이
        // 같은 편집은 revision을 바꾸지 않습니다. MCP 재사용 판정(disk_unchanged)도 같은 기준입니다.
        let dir = TempDir::new("user-set");
        scaffold_project(&dir.path);
        save_documents(&dir.path, &[&random_valid_document(31)]);
        let sets = dir.path.join("design/style-defaults");
        std::fs::create_dir_all(&sets).unwrap();
        let write = |name: &str, text: &str| {
            std::fs::write(sets.join(format!("{name}.stellar.yaml")), text).unwrap()
        };
        write("brand", "extends: react-native\nrow-gap: 4px\n");
        let css = open_snapshot(&dir.path).unwrap();
        // 세트를 고르기 전에는 세트 파일이 revision에 들지 않습니다.
        assert_eq!(css.revision(), css.storage_revision());

        stellar_project::manifest_style_defaults::set_active(&dir.path, "brand").unwrap();
        let first = open_snapshot(&dir.path).unwrap();
        assert_eq!(first.storage_revision(), css.storage_revision());
        assert_ne!(first.revision(), first.storage_revision());
        assert_ne!(
            first.revision(),
            first
                .storage_revision()
                .with_style_defaults(&first.style_defaults_key("react-native"))
        );
        assert_eq!(
            first.revision(),
            first
                .storage_revision()
                .with_style_defaults(&first.style_defaults_key("brand"))
        );
        // 앱 창이 쓰는 디스크 읽기 경로와 같은 값입니다.
        assert_eq!(
            first.style_defaults_key("brand"),
            StyleDefaultsKey::load(&dir.path, "brand")
        );
        assert!(first.disk_unchanged());

        // 사슬 밖 세트 파일: revision 그대로, 재사용 가능.
        write("other", "extends: css\ncolumn-gap: 2px\n");
        assert_eq!(
            open_snapshot(&dir.path).unwrap().revision(),
            first.revision()
        );
        assert!(first.disk_unchanged());

        // 값 편집: revision이 바뀌고 재사용하지 않습니다.
        write("brand", "extends: react-native\nrow-gap: 8px\n");
        let edited = open_snapshot(&dir.path).unwrap();
        assert_ne!(edited.revision(), first.revision());
        assert_eq!(edited.storage_revision(), first.storage_revision());
        assert!(!first.disk_unchanged());
        assert!(edited.disk_unchanged());

        // 깨진 세트 파일도 revision이 정해지고, 되돌리면 처음 값입니다.
        write("brand", "extends: brand\n");
        let broken = open_snapshot(&dir.path).unwrap();
        assert!(broken.style_defaults().is_err());
        assert_ne!(broken.revision(), edited.revision());
        write("brand", "extends: react-native\nrow-gap: 4px\n");
        assert_eq!(
            open_snapshot(&dir.path).unwrap().revision(),
            first.revision()
        );
    }

    #[test]
    fn a_set_file_edit_by_another_writer_is_caught_by_the_base_revision() {
        // ADR-0135 결정 2: 사용자 세트 파일 편집은 generation을 쓰지 않지만 revision이 바뀌므로 낡은 base로 한 쓰기는
        // 거부됩니다. 사용자 세트를 고르는 쓰기의 결과 revision은 다시 연 revision과 같습니다.
        use crate::apply::{apply, ApplyError, ApplyMode, ApplyRequest, CommandInput};
        use crate::lock::LockPolicy;
        use stellar_commands::command::Command;

        let tmp = TempDir::new("set-file-base");
        let root = tmp.path.join("project");
        let locks = LockPolicy::Required {
            dir: tmp.path.join("locks"),
        };
        scaffold_project(&root);
        let model = random_valid_document(41);
        save_documents(&root, &[&model]);
        let sets = root.join("design/style-defaults");
        std::fs::create_dir_all(&sets).unwrap();
        std::fs::write(
            sets.join("brand.stellar.yaml"),
            "extends: react-native\nrow-gap: 4px\n",
        )
        .unwrap();
        let select = |base_revision, name: &str| {
            let command =
                Command::SetStyleDefaults(stellar_commands::style_defaults::SetStyleDefaults {
                    name: name.into(),
                });
            ApplyRequest {
                base_revision,
                document: model.document_id(),
                commands: vec![CommandInput::Canonical {
                    kind: command.kind().name().to_string(),
                    bytes: stellar_commands::codec::encode_command(&command),
                }],
            }
        };

        let base = open_snapshot(&root).unwrap().revision();
        let selected = apply(&root, &select(base, "brand"), ApplyMode::Write, &locks).unwrap();
        let reopened = open_snapshot(&root).unwrap();
        assert_eq!(reopened.style_defaults_name(), "brand");
        assert_eq!(selected.revision, reopened.revision());
        assert_ne!(selected.revision, base);

        // 다른 writer(편집기·Git pull)가 세트 파일 값을 바꿉니다.
        std::fs::write(
            sets.join("brand.stellar.yaml"),
            "extends: react-native\nrow-gap: 8px\n",
        )
        .unwrap();
        let stale = apply(
            &root,
            &select(selected.revision, "css"),
            ApplyMode::Write,
            &locks,
        );
        assert!(
            matches!(stale, Err(ApplyError::BaseRevisionMismatch { .. })),
            "{stale:?}"
        );
        let fresh = open_snapshot(&root).unwrap().revision();
        assert_ne!(fresh, selected.revision);
        let back = apply(&root, &select(fresh, "css"), ApplyMode::Write, &locks).unwrap();
        assert_eq!(back.revision, open_snapshot(&root).unwrap().revision());
        assert_eq!(
            back.revision,
            open_snapshot(&root).unwrap().storage_revision()
        );
    }

    #[test]
    fn revision_matches_current_pointer_and_generation_without_app() {
        // 검증 기준(XXIV.4.2): 앱 미실행 snapshot fixture revision 일치.
        let dir = TempDir::new("saved");
        scaffold_project(&dir.path);
        let first = random_valid_document(21);
        let second = random_valid_document(22);
        save_documents(&dir.path, &[&first]);

        let snapshot = open_snapshot(&dir.path).unwrap();
        let pointer = read_current_pointer(&dir.path).unwrap();
        assert_eq!(
            snapshot.revision(),
            ProjectRevision::Saved {
                generation: 1,
                hash: pointer
            }
        );
        assert_eq!(snapshot.documents().len(), 1);
        assert_eq!(snapshot.documents()[0].id, first.document_id());

        save_documents(&dir.path, &[&first, &second]);
        let reopened = open_snapshot(&dir.path).unwrap();
        let pointer = read_current_pointer(&dir.path).unwrap();
        assert_eq!(reopened.revision().generation(), 2);
        assert_eq!(reopened.revision().hash(), Some(pointer));
        assert_ne!(reopened.revision(), snapshot.revision());
        let mut ids: Vec<StableId> = reopened.documents().iter().map(|d| d.id).collect();
        ids.sort();
        let mut expected = vec![first.document_id(), second.document_id()];
        expected.sort();
        assert_eq!(ids, expected);
        let manifests = reopened
            .chunk_kinds()
            .iter()
            .find(|k| k.name == Some("document-manifest"))
            .unwrap();
        assert_eq!(manifests.count, 2);
    }

    #[test]
    fn document_records_round_trip_and_unknown_document_is_rejected() {
        let dir = TempDir::new("records");
        scaffold_project(&dir.path);
        let model = random_valid_document(31);
        save_documents(&dir.path, &[&model]);
        let snapshot = open_snapshot(&dir.path).unwrap();
        let records = snapshot.document_records(model.document_id()).unwrap();
        let mut expected = model.to_records().unwrap();
        expected.sort_canonical();
        assert_eq!(records, expected);
        let unknown = StableId::new_v7(1, 2, 3);
        assert!(matches!(
            snapshot.document_records(unknown),
            Err(DocumentReadError::UnknownDocument { document }) if document == unknown
        ));
    }

    #[test]
    fn open_snapshot_never_writes_project_files() {
        let dir = TempDir::new("readonly");
        scaffold_project(&dir.path);
        save_documents(&dir.path, &[&random_valid_document(41)]);
        let before = file_digest(&dir.path);
        let snapshot = open_snapshot(&dir.path).unwrap();
        for document in snapshot.documents() {
            snapshot.document_records(document.id).unwrap();
        }
        assert_eq!(file_digest(&dir.path), before);
    }

    #[test]
    fn newer_schema_generation_is_rejected_and_current_schema_opens() {
        // IX.11.21: open_snapshot은 migration::decide 판정을 따릅니다.
        let dir = TempDir::new("schema-newer");
        scaffold_project(&dir.path);
        let model = random_valid_document(51);
        save_documents(&dir.path, &[&model]);
        assert_eq!(
            open_snapshot(&dir.path).unwrap().schema(),
            SchemaDecision::Current
        );
        let before = file_digest(&dir.path);
        crate::test_support::save_documents_with_schema(&dir.path, &[&model], 2);
        let after = file_digest(&dir.path);
        assert_ne!(before, after);
        let newer = open_snapshot(&dir.path).unwrap();
        let rejection = stellar_project::migration::SchemaRejection::Newer {
            found: 2,
            target: 1,
        };
        assert_eq!(newer.schema(), SchemaDecision::Reject(rejection));
        assert!(matches!(
            newer.document_records(model.document_id()),
            Err(DocumentReadError::Schema(found)) if found == rejection
        ));
        assert_eq!(file_digest(&dir.path), after, "거부한 읽기는 쓰지 않음");
    }

    #[test]
    fn open_errors_are_typed() {
        let dir = TempDir::new("errors");
        assert!(matches!(
            open_snapshot(&dir.path.join("missing")),
            Err(OpenError::Path {
                kind: std::io::ErrorKind::NotFound
            })
        ));
        std::fs::write(dir.path.join("file"), b"x").unwrap();
        assert!(matches!(
            open_snapshot(&dir.path.join("file")),
            Err(OpenError::NotADirectory)
        ));
        assert!(matches!(
            open_snapshot(&dir.path),
            Err(OpenError::NotAProject(_))
        ));
        scaffold_project(&dir.path);
        // 손상된 current pointer는 저장소 오류입니다(Unsaved로 숨기지 않음).
        let pointer = stellar_storage::generation::current::current_pointer_path(&dir.path);
        std::fs::create_dir_all(pointer.parent().unwrap()).unwrap();
        std::fs::write(&pointer, b"not a hash\n").unwrap();
        assert!(matches!(
            open_snapshot(&dir.path),
            Err(OpenError::Storage(_))
        ));
    }

    mod style_defaults_mirror {
        //! 활성 기본값 세트 거울(ADR-0087): 열 때 모델에 넣고, ops 저장 경로가 바뀐 거울을 `stellar.yaml`에 씁니다.
        use super::*;
        use crate::apply::{apply, ApplyError, ApplyMode, ApplyRequest, CommandInput};
        use crate::lock::LockPolicy;
        use stellar_commands::command::Command;
        use stellar_commands::style_defaults::SetStyleDefaults;
        use stellar_project::manifest_style_defaults::{set_active, STYLE_DEFAULTS_DIR};
        use stellar_project::root::MANIFEST_FILE;

        fn set_input(name: &str) -> CommandInput {
            let command = Command::SetStyleDefaults(SetStyleDefaults { name: name.into() });
            CommandInput::Canonical {
                kind: command.kind().name().to_string(),
                bytes: stellar_commands::codec::encode_command(&command),
            }
        }

        fn locks(dir: &TempDir) -> LockPolicy {
            LockPolicy::Required {
                dir: dir.path.join("user-data-locks"),
            }
        }

        fn project(tag: &str) -> (TempDir, std::path::PathBuf, StableId) {
            let tmp = TempDir::new(tag);
            let root = tmp.path.join("project");
            std::fs::create_dir_all(&root).unwrap();
            scaffold_project(&root);
            let model = random_valid_document(61);
            save_documents(&root, &[&model]);
            (tmp, root, model.document_id())
        }

        #[test]
        fn opened_model_mirrors_manifest_set_and_bad_set_files_do_not_block_reads() {
            let (_tmp, root, document) = project("sd-mirror");
            let snapshot = open_snapshot(&root).unwrap();
            assert_eq!(snapshot.style_defaults_name(), "css");
            assert_eq!(snapshot.style_defaults().unwrap().name(), "css");
            assert_eq!(
                snapshot.document_model(document).unwrap().style_defaults(),
                "css"
            );

            set_active(&root, "react-native").unwrap();
            let snapshot = open_snapshot(&root).unwrap();
            assert_eq!(snapshot.style_defaults_name(), "react-native");
            assert_eq!(
                snapshot.style_defaults().unwrap().chain(),
                ["react-native", "css"]
            );
            assert_eq!(
                snapshot.document_model(document).unwrap().style_defaults(),
                "react-native"
            );

            // 잘못된 사용자 세트 파일은 열기·문서 읽기를 막지 않고 세트 조회만 오류입니다.
            let sets = root.join(STYLE_DEFAULTS_DIR);
            std::fs::create_dir_all(&sets).unwrap();
            std::fs::write(
                sets.join("broken.stellar.yaml"),
                "extends: css\nfloat: left\n",
            )
            .unwrap();
            let snapshot = open_snapshot(&root).unwrap();
            assert_eq!(
                snapshot.style_defaults().unwrap_err().code(),
                "style-defaults-unknown-longhand"
            );
            assert!(snapshot.document_records(document).is_ok());
        }

        #[test]
        fn apply_writes_changed_set_as_one_manifest_line_and_reverts_with_one_command() {
            let (tmp, root, document) = project("sd-apply");
            let manifest_path = root.join(MANIFEST_FILE);
            let original = std::fs::read_to_string(&manifest_path).unwrap();
            let snapshot = open_snapshot(&root).unwrap();
            let request = ApplyRequest {
                base_revision: snapshot.revision(),
                document,
                commands: vec![set_input("react-native")],
            };

            // dry-run은 세트를 확인만 하고 쓰지 않습니다.
            let before = file_digest(&root);
            apply(&root, &request, ApplyMode::DryRun, &LockPolicy::None).unwrap();
            assert_eq!(file_digest(&root), before);

            let outcome = apply(&root, &request, ApplyMode::Write, &locks(&tmp)).unwrap();
            assert_eq!(outcome.command_count, 1);
            assert_eq!(
                std::fs::read_to_string(&manifest_path).unwrap(),
                format!("{original}style_defaults: react-native\n"),
                "stellar.yaml 한 줄 diff"
            );
            let reopened = open_snapshot(&root).unwrap();
            assert_eq!(reopened.revision(), outcome.revision);
            assert_eq!(
                reopened.document_model(document).unwrap().style_defaults(),
                "react-native"
            );

            // 이전 이름으로 되돌리는 같은 command 하나가 원래 bytes로 돌려놓습니다(`css`는 키를 지움).
            let back = ApplyRequest {
                base_revision: reopened.revision(),
                document,
                commands: vec![set_input("css")],
            };
            apply(&root, &back, ApplyMode::Write, &locks(&tmp)).unwrap();
            assert_eq!(std::fs::read_to_string(&manifest_path).unwrap(), original);
        }

        #[test]
        fn apply_rejects_sets_the_project_cannot_flatten_without_writing() {
            let (tmp, root, document) = project("sd-reject");
            let snapshot = open_snapshot(&root).unwrap();
            let before = file_digest(&root);
            for mode in [ApplyMode::DryRun, ApplyMode::Write] {
                let request = ApplyRequest {
                    base_revision: snapshot.revision(),
                    document,
                    commands: vec![set_input("missing")],
                };
                let error = apply(&root, &request, mode, &locks(&tmp)).unwrap_err();
                assert!(
                    matches!(error, ApplyError::Rejected { index: 0, .. }),
                    "{error:?}"
                );
                assert_eq!(file_digest(&root), before, "거부하면 아무것도 쓰지 않음");
            }

            // 사용자 세트는 프로젝트에 파일이 있을 때만 고를 수 있습니다.
            let sets = root.join(STYLE_DEFAULTS_DIR);
            std::fs::create_dir_all(&sets).unwrap();
            std::fs::write(
                sets.join("compact.stellar.yaml"),
                "extends: react-native\nrow-gap: 4px\n",
            )
            .unwrap();
            let snapshot = open_snapshot(&root).unwrap();
            let request = ApplyRequest {
                base_revision: snapshot.revision(),
                document,
                commands: vec![set_input("compact")],
            };
            apply(&root, &request, ApplyMode::Write, &locks(&tmp)).unwrap();
            let reopened = open_snapshot(&root).unwrap();
            assert_eq!(reopened.style_defaults_name(), "compact");
            assert_eq!(
                reopened.style_defaults().unwrap().chain(),
                ["compact", "react-native", "css"]
            );
        }
    }
}
