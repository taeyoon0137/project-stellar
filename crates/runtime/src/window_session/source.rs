//! 창 session의 디스크 읽기: 텍스트 원본(기본)과 chunk cache(V.10.7, ADR-0088).
//!
//! [`read_disk_state`]가 열기·다시 불러오기·외부 변경 반영·UseCurrentWindow의 유일한 디스크 읽기입니다. stamp
//! 짝으로 계획([`OpenPlan`])을 정하고 그 계획대로 작업 문서와 base(generation·원본)를 만듭니다. 쓰기는 하지 않으며,
//! 계획이 요구하는 맞춤 쓰기(원본 전환·cache 다시 만들기)는 호출자가 합니다([`super::ProjectWindowSession::reconcile`]).
//!
//! 원본이 있는 프로젝트의 cache는 언제든 다시 만들 수 있는 사본입니다(ADR-0059 결정 3). cache를 읽을 수 없으면
//! (pointer·manifest·chunk 손상, Cache 계획) 열기를 실패시키지 않고 원본에서 읽습니다([`OpenPlan::FromText`],
//! ADR-0152 결정 1). cache가 원본보다 앞서면(Forward 계획, 원본에 없는 편집. 읽을 수 없는 current pointer 뒤에 stamp보다
//! 새 generation이 남은 경우 포함) 원본으로 대신 읽지 않고 [`WindowSessionLoadError::CacheAhead`]를 돌려줍니다. 열기가
//! 원본에서 똑같이 만들 수 있는 손상을 고친 뒤(pointer는 되돌림) 다시 읽습니다. 원본에서 읽은 열기([`ReadMode::Open`])는 옛 cache 문서를 읽지 않고, 맞춤 쓰기가 원본을 다시
//! 인코딩하지 않고 cache만 원본에서 다시 만듭니다([`CacheRebuild`], ADR-0152 결정 6).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use stellar_document::css::style_defaults::{ActiveStyleDefaults, UserSets, UserSetsReadError};
use stellar_document::model::DocumentModel;
use stellar_project::document_io::load::LoadDocumentError;
use stellar_project::document_io::session::{
    active_style_defaults, convert_saved, decode_source_with_extras, observe, read_source,
    DiskSource, ObserveError, OpenPlan, SourceBase, SourceFiles, SourceLibrary,
};
use stellar_project::document_io::source_v4::project::DOCUMENT_PATH;
use stellar_project::document_io::text_source::TextSourceError;
use stellar_project::external_change::source::diagnose;
use stellar_project::identity::ProjectIdentity;
use stellar_project::manifest_style_defaults::load_user_sets;
use stellar_storage::chunk::id::ChunkId;
use stellar_storage::generation::current::CurrentPointerError;
use stellar_storage::generation::lazy::{LazyGeneration, LazyLoadError, NoopRecorder};
use stellar_storage::generation::loader::{load_current_generation, LoadError, LoadedGeneration};
use stellar_storage::hash::ContentHash;
use stellar_storage::journal::RecoveredTransaction;

use super::{read_disk_document, DocumentPick, WindowSessionLoadError};

/// 디스크 읽기 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadMode {
    /// 창 열기. 원본에서 읽으면(FromText) 옛 cache 문서를 읽지 않고, 열기 맞춤 쓰기가 원본에서 cache를 다시 만듭니다
    /// ([`CacheRebuild`], ADR-0152 결정 6).
    Open,
    /// 다시 불러오기·외부 변경 반영. 원본에서 읽으면 옛 cache 문서를 읽어 다음 저장의 base로 삼습니다(맞춤 쓰기는 다음
    /// 저장이 함, 기술 아키텍처 §6.4). cache를 읽을 수 없으면 오류입니다(외부 변경 반영 0, UX.4.4). 다시 열면
    /// [`ReadMode::Open`]이 원본에서 읽고 cache를 고칩니다.
    Reload {
        /// The window already read a text document, so a missing one is an error and not a project that still
        /// has to move from the cache to text files (ADR-0188).
        require_document: bool,
    },
}

/// 원본에서 읽은 상태로 cache만 다시 만들 입력(ADR-0152 결정 6). 첫 root 문서는 작업 문서이고 문서 밖 의미는
/// [`SourceMode::Text`]의 library입니다.
#[derive(Debug)]
pub(crate) struct CacheRebuild {
    /// 원본의 추가 root 문서(원본 순서).
    pub(crate) extras: Vec<DocumentModel>,
    /// 읽을 때 본 current pointer(없거나 읽을 수 없으면 `None`). 맞춤 쓰기는 이 값이 그대로일 때만 씁니다(그 사이 다른
    /// writer가 쓴 cache를 덮지 않음).
    pub(crate) current: Option<ContentHash>,
}

/// 창 session의 원본 상태.
#[derive(Debug, Clone)]
pub(crate) enum SourceMode {
    /// 텍스트 원본이 Git 원본입니다(기본).
    Text {
        /// 마지막으로 읽거나 쓴 원본 파일 hash.
        base: SourceBase,
        /// 원본의 문서 밖 의미. cache로 빠르게 연 경우 처음 저장할 때 writer가 원본에서 읽습니다(`None`).
        library: Option<Arc<SourceLibrary>>,
    },
    /// 텍스트 원본으로 검증된 변환이 없어 chunk generation이 원본으로 남습니다(ADR-0088 결정 2). 이유는 진단용입니다.
    ChunkOnly {
        /// 변환하지 못한 이유.
        reason: String,
    },
}

impl SourceMode {
    /// How to read the disk again for a window in this state.
    pub(crate) fn reload_mode(&self) -> ReadMode {
        ReadMode::Reload {
            require_document: self
                .base()
                .is_some_and(|base| base.files().contains_key(DOCUMENT_PATH)),
        }
    }

    /// 텍스트 원본 base(chunk 전용이면 `None`).
    pub(crate) fn base(&self) -> Option<&SourceBase> {
        match self {
            SourceMode::Text { base, .. } => Some(base),
            SourceMode::ChunkOnly { .. } => None,
        }
    }

    /// 원본의 문서 밖 의미(chunk 전용이거나 cache로 열어 아직 읽지 않았으면 `None`). 에이전트 관찰(ADR-0132 결정 4)이 읽습니다.
    pub(crate) fn library(&self) -> Option<&Arc<SourceLibrary>> {
        match self {
            SourceMode::Text { library, .. } => library.as_ref(),
            SourceMode::ChunkOnly { .. } => None,
        }
    }
}

/// 디스크 읽기 결과(아무것도 쓰지 않음).
#[derive(Debug)]
pub(crate) struct DiskState {
    /// 고른 계획.
    pub(crate) plan: OpenPlan,
    /// current generation(cache). 없으면 `None`.
    pub(crate) loaded: Option<LoadedGeneration>,
    /// 작업 문서가 current generation에서 차지한 chunk.
    pub(crate) owned: BTreeSet<ChunkId>,
    /// 작업 문서. 고를 문서가 없으면 `None`.
    pub(crate) model: Option<DocumentModel>,
    /// 원본 상태.
    pub(crate) source: SourceMode,
    /// `stellar.yaml`의 활성 기본값 세트 이름. 읽지 못하면 디스크 읽기 전체가
    /// [`WindowSessionLoadError::Manifest`]입니다(조용히 내장 기본 세트로 바꾸지 않음, ADR-0154 개정).
    pub(crate) style_defaults: String,
    /// `design/style-defaults/` 사용자 세트 원본(ADR-0154 결정 2). 모델이 이름과 함께 들고 평탄화합니다. 읽지 못하면
    /// 그 이유(파일·code)이고, 내장 세트는 그대로 풀립니다. 사용자 세트를 고른 문서는 그 이유를 담은 세트 오류(layout
    /// 오류, 배치 편집 거부)로 열립니다.
    pub(crate) user_style_sets: Result<Arc<UserSets>, UserSetsReadError>,
    /// 원본에서 cache만 다시 만들 입력(원본에서 읽었고 옛 cache 문서를 base로 삼지 않았을 때).
    pub(crate) rebuild: Option<CacheRebuild>,
    /// 원본에서 대신 읽게 만든 cache 손상의 이유(ADR-0152 결정 1).
    pub(crate) cache_damage: Option<String>,
    /// 관찰 전에 복구한 중단된 원본 저장 거래(ADR-0152 결정 5).
    pub(crate) recovered: Vec<RecoveredTransaction>,
}

impl DiskState {
    /// 문서 모델에 거울로 넣는 활성 기본값 세트(이름과 사용자 세트 읽기 결과, ADR-0154 결정 2).
    pub(crate) fn active_style_defaults(&self) -> ActiveStyleDefaults {
        ActiveStyleDefaults::from_read(self.style_defaults.clone(), self.user_style_sets.clone())
    }

    /// 계획이 열기 뒤 맞춤 쓰기를 요구하는지(원본 전환·cache 다시 만들기).
    pub(crate) fn needs_reconcile(&self) -> bool {
        matches!(self.source, SourceMode::Text { .. })
            && matches!(
                self.plan,
                OpenPlan::Forward | OpenPlan::FromText | OpenPlan::Migrate
            )
    }
}

/// `design/style-defaults/` 사용자 세트 원본(ADR-0154 결정 2). 읽지 못하면 그 이유(파일·code)입니다. 열기·다시
/// 불러오기와 외부 변경 반영([`super::ProjectWindowSession::sync_external_hinted`])이 같은 함수로 읽습니다.
pub(crate) fn read_user_sets(root: &std::path::Path) -> Result<Arc<UserSets>, UserSetsReadError> {
    load_user_sets(root)
        .map(Arc::new)
        .map_err(|error| UserSetsReadError {
            code: error.code(),
            message: error.to_string(),
        })
}

fn source_error(files: Option<&SourceFiles>, error: &TextSourceError) -> WindowSessionLoadError {
    let empty = BTreeMap::new();
    let files = files.map_or(&empty, |files| &files.files);
    let all: BTreeSet<String> = files.keys().cloned().collect();
    WindowSessionLoadError::Source(diagnose(files, &all, error))
}

fn pointer_error(error: CurrentPointerError) -> WindowSessionLoadError {
    WindowSessionLoadError::Generation(LazyLoadError::Load(LoadError::CurrentPointer(error)))
}

/// 디스크를 읽어 `pick` 문서의 상태를 만듭니다(모듈 문서). `chunk_only`이면 원본을 보지 않고 generation만 읽습니다
/// (chunk 전용 session의 다시 읽기).
pub(crate) fn read_disk_state(
    identity: &ProjectIdentity,
    pick: DocumentPick,
    chunk_only: Option<&str>,
    mode: ReadMode,
) -> Result<DiskState, WindowSessionLoadError> {
    let root = identity.canonical_target();
    // 매니페스트를 읽지 못하면 세트 이름을 `css`로 바꾸지 않고 알립니다(ADR-0154 개정). 바꾸면 사용자 세트 프로젝트가
    // 조용히 다른 배치로 그려지고, 다음 저장이 그 이름을 `stellar.yaml`에 되쓸 수 있습니다.
    let style_defaults = active_style_defaults(root).map_err(WindowSessionLoadError::Manifest)?;
    let user_style_sets = read_user_sets(root);
    if let Some(reason) = chunk_only {
        let disk = read_disk_document(identity, pick)?;
        return Ok(from_generation(
            OpenPlan::Cache,
            disk,
            SourceMode::ChunkOnly {
                reason: reason.to_owned(),
            },
            style_defaults,
            user_style_sets,
        ));
    }
    // 열기 계획은 CLI·MCP와 같은 관찰 함수 하나로 정합니다(ADR-0113 결정 1). 관찰은 중단된 원본 저장을 먼저 복구합니다.
    let DiskSource {
        text,
        current,
        plan,
        cache_damage,
        recovered,
        ..
    } = observe(root).map_err(|error| match error {
        ObserveError::Source(error) => source_error(None, &error),
        ObserveError::Pointer(error) => pointer_error(error),
        ObserveError::Journal(error) => WindowSessionLoadError::Journal(error.to_string()),
    })?;
    let require_document = ReadMode::Reload {
        require_document: true,
    };
    if mode == require_document && text.is_none() {
        let error = TextSourceError::Invalid("The project document is missing".to_owned());
        return Err(source_error(None, &error.at(DOCUMENT_PATH, None, None)));
    }
    let mut state = match plan {
        OpenPlan::Empty => DiskState {
            plan,
            loaded: None,
            owned: BTreeSet::new(),
            model: None,
            source: SourceMode::Text {
                base: SourceBase::default(),
                library: Some(Arc::default()),
            },
            style_defaults,
            user_style_sets,
            rebuild: None,
            cache_damage: None,
            recovered: Vec::new(),
        },
        OpenPlan::Cache => match read_disk_document(identity, pick) {
            Ok(disk) => {
                let base = text.map(|text| text.base).unwrap_or_default();
                from_generation(
                    plan,
                    disk,
                    SourceMode::Text {
                        base,
                        library: None,
                    },
                    style_defaults,
                    user_style_sets,
                )
            }
            // 열기에서는 원본이 있으면 cache 손상은 cache가 없는 것과 같습니다(ADR-0152 결정 1). 다시 불러오기·외부 변경
            // 반영은 맞춤 쓰기를 다음 저장에 미루므로 base로 삼을 cache가 필요해 그대로 오류입니다(UX.4.4 반영 0).
            Err(error) if mode == ReadMode::Open && cache_damaged(&error) => {
                let text = text.expect("Cache 계획에는 원본이 있음");
                let mut state = from_text(
                    identity,
                    pick,
                    text,
                    current,
                    mode,
                    style_defaults,
                    user_style_sets,
                )?;
                state.cache_damage = Some(error.to_string());
                state
            }
            Err(error) => return Err(error),
        },
        OpenPlan::Forward | OpenPlan::Migrate => {
            let disk = match read_disk_document(identity, pick) {
                // 관찰 때 있던(또는 읽을 수 없던) current pointer가 그 사이 사라졌습니다(다른 writer가 고치는 중).
                Ok(None) if plan == OpenPlan::Forward => {
                    return Err(WindowSessionLoadError::ConcurrentSave)
                }
                Ok(disk) => disk,
                // Forward의 cache에는 원본에 없는 편집이 있어 원본은 최신이 아닙니다. 원본으로 대신 읽으면 그 편집을
                // 잃으므로(열기 맞춤 쓰기가 원본에서 cache를 다시 씀) 읽지 않고 알립니다. 열기가 원본에서 똑같이 만들
                // 수 있는 손상을 고친 뒤 다시 읽습니다(ADR-0152 결정 1). current pointer를 읽을 수 없었으면(관찰이
                // stamp보다 새 generation을 보고 Forward로 정함) 그 판단을 이유로 알립니다. 원본이 없으면(Migrate)
                // cache가 유일한 원본이라 그대로 오류입니다.
                Err(error) if mode == ReadMode::Open && text.is_some() && cache_damaged(&error) => {
                    let reason = match (&cache_damage, current) {
                        (Some(reason), None) => reason.clone(),
                        _ => error.to_string(),
                    };
                    return Err(WindowSessionLoadError::CacheAhead(reason));
                }
                Err(error) => return Err(error),
            };
            let source = match disk.as_ref().and_then(|disk| disk.document.as_ref()) {
                Some((model, _)) => match convert(identity, model, text.as_ref()) {
                    Ok((base, library)) => SourceMode::Text {
                        base,
                        library: Some(Arc::new(library)),
                    },
                    Err(reason) => SourceMode::ChunkOnly { reason },
                },
                // generation에 고를 문서가 없으면(문서 없는 generation) 원본을 처음 저장할 때 만듭니다.
                None => SourceMode::Text {
                    base: text.map(|text| text.base).unwrap_or_default(),
                    library: None,
                },
            };
            from_generation(plan, disk, source, style_defaults, user_style_sets)
        }
        OpenPlan::FromText => {
            let text = text.expect("FromText는 원본이 있을 때만");
            from_text(
                identity,
                pick,
                text,
                current,
                mode,
                style_defaults,
                user_style_sets,
            )?
        }
    };
    if state.cache_damage.is_none() {
        state.cache_damage = cache_damage;
    }
    state.recovered = recovered;
    Ok(state)
}

/// 원본에 있어 원본에서 읽으면 되는 cache 읽기 실패인지(손상·누락). 읽는 사이 다른 저장이 끝난 경우, 고른 문서가 cache에
/// 없는 경우, 편집할 수 없는 schema는 손상이 아니라 그대로 오류입니다.
fn cache_damaged(error: &WindowSessionLoadError) -> bool {
    match error {
        WindowSessionLoadError::Generation(_) => true,
        WindowSessionLoadError::Document(LoadDocumentError::UnknownDocument { .. }) => false,
        WindowSessionLoadError::Document(_) => true,
        _ => false,
    }
}

/// 원본에서 읽은 상태(FromText). `current`는 관찰한 current pointer(cache를 쓸 수 없으면 `None`)입니다.
fn from_text(
    identity: &ProjectIdentity,
    pick: DocumentPick,
    text: SourceFiles,
    current: Option<ContentHash>,
    mode: ReadMode,
    style_defaults: String,
    user_style_sets: Result<Arc<UserSets>, UserSetsReadError>,
) -> Result<DiskState, WindowSessionLoadError> {
    let root = identity.canonical_target();
    let (project, extras) =
        decode_source_with_extras(&text).map_err(|error| source_error(Some(&text), &error))?;
    let (model, library) = SourceLibrary::split(project);
    let document_id = model.document_id();
    if let DocumentPick::Document(expected) = pick {
        if expected != document_id {
            return Err(WindowSessionLoadError::Document(
                LoadDocumentError::UnknownDocument { document: expected },
            ));
        }
    }
    // 열기는 옛 cache 문서를 읽지 않습니다. 맞춤 쓰기가 원본에서 cache를 새로 만들기 때문입니다(ADR-0152 결정 6).
    // 다시 불러오기·외부 변경 반영은 맞춤 쓰기를 다음 저장에 미루므로 옛 cache 문서를 그 저장의 base로 읽습니다.
    let (loaded, owned, rebuild) = match (mode, current) {
        (ReadMode::Open, current) => (
            None,
            BTreeSet::new(),
            Some(CacheRebuild { extras, current }),
        ),
        (ReadMode::Reload { .. }, None) => (None, BTreeSet::new(), None),
        (ReadMode::Reload { .. }, Some(_)) => {
            match read_disk_document(identity, DocumentPick::Document(document_id)) {
                Ok(Some(disk)) => (
                    Some(disk.loaded),
                    disk.document.map(|(_, owned)| owned).unwrap_or_default(),
                    None,
                ),
                Ok(None) => (None, BTreeSet::new(), None),
                Err(WindowSessionLoadError::Document(LoadDocumentError::UnknownDocument {
                    ..
                })) => (
                    Some(
                        load_current_generation(root, identity.project_id()).map_err(|error| {
                            WindowSessionLoadError::Generation(LazyLoadError::Load(error))
                        })?,
                    ),
                    BTreeSet::new(),
                    None,
                ),
                Err(error) => return Err(error),
            }
        }
    };
    Ok(DiskState {
        plan: OpenPlan::FromText,
        loaded,
        owned,
        model: Some(model),
        source: SourceMode::Text {
            base: text.base,
            library: Some(Arc::new(library)),
        },
        style_defaults,
        user_style_sets,
        rebuild,
        cache_damage: None,
        recovered: Vec::new(),
    })
}

fn from_generation(
    plan: OpenPlan,
    disk: Option<super::DiskDocument>,
    source: SourceMode,
    style_defaults: String,
    user_style_sets: Result<Arc<UserSets>, UserSetsReadError>,
) -> DiskState {
    let (loaded, document) = match disk {
        Some(disk) => (Some(disk.loaded), disk.document),
        None => (None, None),
    };
    let (model, owned) = match document {
        Some((model, owned)) => (Some(model), owned),
        None => (None, BTreeSet::new()),
    };
    DiskState {
        plan,
        loaded,
        owned,
        model,
        source,
        style_defaults,
        user_style_sets,
        rebuild: None,
        cache_damage: None,
        recovered: Vec::new(),
    }
}

/// generation 문서를 텍스트 원본 의미로 옮길 수 있는지 검증합니다. 판정은 CLI·MCP와 같은
/// [`stellar_project::document_io::session::convert_saved`] 하나입니다(ADR-0088 결정 2, ADR-0113 결정 1).
fn convert(
    identity: &ProjectIdentity,
    model: &DocumentModel,
    text: Option<&SourceFiles>,
) -> Result<(SourceBase, SourceLibrary), String> {
    let root = identity.canonical_target();
    let lazy = LazyGeneration::open(root, identity.project_id(), &mut NoopRecorder)
        .map_err(|error| error.to_string())?;
    convert_saved(root, &lazy, model, text)
}

/// 디스크 원본 관찰값(stale 판정).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SourceMark {
    /// 원본 파일 집합 digest(원본이 없으면 빈 집합의 digest).
    Digest(ContentHash),
    /// 원본을 읽지 못했습니다(I/O·symlink 등). 외부 writer로 봅니다.
    Unreadable,
}

/// 디스크 원본을 한 번 읽은 결과(P13: 외부 변경 반영의 판정들이 같은 읽기를 나눠 씀). 읽지 못했으면 `Err(())`입니다.
pub(crate) type SourceObservation = Result<Option<SourceFiles>, ()>;

#[cfg(test)]
thread_local! {
    /// 이 thread에서 원본 전체를 읽은 횟수(외부 변경 반영 시험).
    pub(crate) static SOURCE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// 디스크 원본을 읽습니다(파일 내용과 hash).
pub(crate) fn observe_source(identity: &ProjectIdentity) -> SourceObservation {
    #[cfg(test)]
    SOURCE_READS.with(|reads| reads.set(reads.get() + 1));
    read_source(identity.canonical_target()).map_err(|_| ())
}

/// 디스크 원본의 문서 파일이 `base`와 다르면 그 관찰값을 돌려줍니다. 문서 밖 의미 파일(컴포넌트·token)만 바뀌었으면
/// `None`입니다(그 변화는 [`library_moved`]가 받음, ADR-0088 결정 5).
pub(crate) fn document_source_moved(
    identity: &ProjectIdentity,
    base: &SourceBase,
) -> Option<(SourceMark, SourceBase)> {
    document_moved_in(&observe_source(identity), base)
}

/// [`document_source_moved`]를 이미 읽은 원본으로 판정합니다.
pub(crate) fn document_moved_in(
    observed: &SourceObservation,
    base: &SourceBase,
) -> Option<(SourceMark, SourceBase)> {
    moved_in(observed, base).filter(|(mark, now)| {
        !(matches!(mark, SourceMark::Digest(_)) && base.differs_only_in_library(now))
    })
}

/// 디스크 원본이 문서 밖 의미 파일에서만 `base`와 다르면 지금 원본을 돌려줍니다(이미 읽은 원본으로 판정).
pub(crate) fn library_moved_in(
    observed: &SourceObservation,
    base: &SourceBase,
) -> Option<SourceFiles> {
    let files = observed.as_ref().ok()?.as_ref()?;
    base.differs_only_in_library(&files.base)
        .then(|| files.clone())
}

fn moved_in(observed: &SourceObservation, base: &SourceBase) -> Option<(SourceMark, SourceBase)> {
    match observed {
        Ok(text) => {
            let now = text
                .as_ref()
                .map(|text| text.base.clone())
                .unwrap_or_default();
            (now != *base).then(|| (SourceMark::Digest(now.digest()), now))
        }
        Err(()) => Some((SourceMark::Unreadable, SourceBase::default())),
    }
}

/// 감시 event가 알린 원본 파일(`design/` 기준 경로)만 읽어 모두 `base`와 같은지 봅니다. 읽지 못한 파일이 있거나 다르면
/// `false`입니다(호출자는 원본 전체를 읽어 판정함).
pub(crate) fn hinted_unchanged(
    identity: &ProjectIdentity,
    base: &SourceBase,
    paths: &BTreeSet<String>,
) -> bool {
    let design = identity
        .canonical_target()
        .join(stellar_project::document_io::session::DESIGN_DIR);
    paths.iter().all(|path| {
        match stellar_storage::source_file::read(
            &design.join(path),
            stellar_project::yaml::loader::MAX_INPUT_BYTES as u64,
        ) {
            Ok(bytes) => base.files().get(path) == Some(&ContentHash::compute(&bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                !base.files().contains_key(path)
            }
            Err(_) => false,
        }
    })
}
