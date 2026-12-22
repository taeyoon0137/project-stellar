//! 앱 창 session의 기본 원본: 텍스트 원본과 로컬 chunk cache (V.10.7, ADR-0088).
//!
//! 사용자 결정(2026-11-14)대로 Git 원본은 의미 단위 텍스트 파일(`design/**/*.stellar.yaml`, ADR-0077 v4)이고, chunk
//! generation은 빠른 열기·부분 로딩을 위한 파생 cache입니다. cache는 Git이 추적하지 않는 `.stellar/cache/chunks/`
//! ([`stellar_storage::location`], ADR-0122)에 있고, 수명(옛 배치 이동·다시 만들기·GC)은 [`crate::cache`]가 다룹니다. 이 모듈은 둘의
//! 관계를 정하는 한 곳입니다. 런타임 창 session(`stellar_runtime::window_session`)과 엔진 session
//! ([`crate::external_change::source::TextSourceSession`])이 같은 함수를 씁니다.
//!
//! # 원본과 cache의 짝(stamp)
//!
//! cache가 어느 원본에서 만들어졌는지는 `.stellar/cache/text-source.stamp`([`Stamp`])에 남깁니다. 한 줄에 원본
//! 파일 집합 digest([`SourceBase::digest`])와 그때의 current manifest hash를 씁니다. `.stellar/cache/`는 Git 밖
//! 로컬 데이터입니다(기술 아키텍처 §19). 열기는 이 짝과 디스크를 비교해 무엇을 읽을지 정합니다([`OpenPlan`]).
//!
//! | 원본 | stamp와 비교 | 계획 | 읽는 것 | 열 때 쓰는 것 |
//! |---|---|---|---|---|
//! | 있음 | 원본·cache 모두 같음 | [`OpenPlan::Cache`] | generation(문서 하나만, 부분 로딩) | 없음 |
//! | 있음 | 원본만 같고 cache가 움직임 | [`OpenPlan::Forward`] | generation(CLI·MCP가 쓴 새 cache) | 원본(cache → 원본) |
//! | 있음 | 원본이 다름(Git pull·직접 편집) 또는 stamp 없음 | [`OpenPlan::FromText`] | 원본 전체 | cache 다시 만들기 |
//! | 없음 | generation 있음 | [`OpenPlan::Migrate`] | generation | 원본(처음 전환) |
//! | 없음 | generation 없음 | [`OpenPlan::Empty`] | 없음 | 없음(첫 저장이 원본을 만듦) |
//!
//! 원본과 cache가 함께 움직였으면(둘 다 stamp와 다름) 원본이 이깁니다. 덮인 cache generation은 GC 보존 정책
//! ([`crate::cache::collect_garbage`])이 지우기 전까지 cache의 `generations/`에 남습니다.
//!
//! [`observe`]는 관찰 전에 옛 배치(`design/current`·`design/generations/`·`design/objects/`)를 cache 위치로 옮깁니다
//! ([`crate::cache::migrate_layout`]). 앱 열기·CLI·MCP·semantic Git이 모두 이 함수로 관찰하므로 옛 프로젝트도 처음
//! 관찰할 때 한 번 옮겨집니다(Git index 정리는 Git을 아는 호출자가 합니다).
//!
//! # 저장
//!
//! 저장은 원본을 먼저 씁니다([`commit`]·[`plan_source_save`]: 바뀐 파일만 저장 journal 한 거래, 기대 hash = base).
//! 그다음 cache generation을 쓰고, 둘이 모두 맞으면 stamp를 씁니다. cache 쓰기가 실패해도 원본은 이미 저장되었고
//! stamp가 옛 짝이라 다음 열기가 [`OpenPlan::FromText`]로 cache를 다시 만듭니다.
//!
//! 앱 창·CLI·MCP 저장은 [`plan_source_save`] 하나로 무엇을 쓸지 정합니다(ADR-0150).
//!
//! - 인코딩은 증분입니다([`super::source_v4::incremental`]). 직전 인코딩의 기록([`SourceLayout`],
//!   `.stellar/cache/text-source.layout`)이 지금 디스크 원본을 설명하고 지금 인코더가 만든 것이며 직전 의미(레코드)를
//!   알면, 의미가 그대로인 View·하위 파일은 렌더링하지 않습니다. 기준이 있는 인코딩이 거부하면 한 번 기준 없이 다시
//!   인코딩합니다. 어느 쪽이든 reader가 다시 읽을 수 없는 배치는 쓰지 않습니다.
//! - 파일 단위로 의미가 바뀐 파일만 씁니다. 렌더링한 텍스트가 디스크 bytes와 달라도, 디스크 파일을 제한 loader로 읽은
//!   값이 새 텍스트의 값과 같으면(주석·따옴표·들여쓰기만 다름) 그 파일은 쓰지 않고 디스크 bytes를 둡니다. 그 판정은
//!   기록에 남겨 다음 저장이 다시 읽지 않습니다. 의미가 바뀐 파일은 정규 텍스트로 쓰므로 그 파일의 주석은 사라집니다.
//! - 컴포넌트·interface·token set 파일은 원본이 처음 생길 때만 씁니다. 이미 원본이 있으면 디스크 것을 그대로 둡니다.
//! - 저장 뒤 base는 저장 전 base에 이번 변경을 적용한 것입니다(쓰지 않은 추가 root 문서 파일을 그대로 담음).
//!
//! # 원본 파일 집합
//!
//! [`read_source`]는 `design/` 아래 `.stellar.yaml` 가운데 기본값 세트 파일(`design/style-defaults/`, ADR-0082
//! 결정 4)을 뺀 나머지를 읽습니다. 기본값 세트는 `stellar.yaml`이 고르는 프로젝트 설정이고 텍스트 원본 codec이
//! 아는 경로가 아니기 때문입니다. 문서 파일(`document.stellar.yaml`) 없이 다른 문서 원본 파일이 있으면 원본 없는
//! 프로젝트로 보지 않고 오류입니다(ADR-0152 결정 4).
//!
//! # cache 손상과 중단된 저장
//!
//! cache는 원본에서 다시 만들 수 있는 사본이라, 원본이 있으면 읽을 수 없는 current pointer는 cache가 없는 것으로
//! 봅니다([`DiskSource::cache_damage`], ADR-0152 결정 1). 원본이 stamp와 같은데 stamp보다 새 generation이 남았으면
//! cache가 원본보다 앞선 것이라 원본에서 읽지 않습니다([`DiskSource::plan`]). [`observe`]는 원본을 읽기 전에 중단된 원본 저장 거래를
//! 복구하고 그 결과를 돌려줍니다([`DiskSource::recovered`], ADR-0152 결정 5).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use stellar_assets::record::AssetRecord;
use stellar_core_types::ids::StableId;
use stellar_document::component::definition::ComponentLibrary;
use stellar_document::context::set::ContextSet;
use stellar_document::model::DocumentModel;
use stellar_document::records::DocumentRecords;
use stellar_storage::generation::current::{read_current_pointer, CurrentPointerError};
use stellar_storage::generation::lazy::LazyGeneration;
use stellar_storage::hash::ContentHash;
use stellar_storage::journal::{
    self, ChangeKind, JournalChange, JournalError, RecoveredTransaction,
};

use super::component_source::{read_project_library, ComponentSource};
use super::source_v4::documents;
use super::source_v4::incremental::{
    encode_files, encoder_fingerprint, EncodeBase, EncodedFiles, FileOutput, LayoutRecord,
    LibraryInput, ProjectInput, ViewSplits,
};
use super::source_v4::project::{
    check_write_sizes, decode, encode, from_saved_documents, read_matching, TextProject,
    DOCUMENT_PATH,
};
use super::source_v4::token::TokenSetSource;
use super::text_source::{LocatedSourceError, TextSourceError};
use crate::manifest::Manifest;
use crate::path_resolver::ExternalAccess;
use crate::root::MANIFEST_FILE;
use crate::yaml::load_restricted;
use crate::yaml::loader::MAX_INPUT_BYTES;

/// 프로젝트 root 기준 텍스트 원본 폴더.
pub const DESIGN_DIR: &str = crate::watcher::event::TEXT_SOURCE_DIR;

/// 원본 파일 집합에서 빼는 기본값 세트 폴더(`design/` 기준).
pub const STYLE_DEFAULTS_PREFIX: &str = "style-defaults/";

/// stamp 파일(프로젝트 root 기준).
pub const STAMP_PATH: [&str; 3] = [".stellar", "cache", "text-source.stamp"];

/// stamp 형식 첫 단어.
const STAMP_MAGIC: &str = "stellar-text-source-stamp 1";

/// 원본 파일(`design/` 기준 경로) → 마지막으로 읽거나 쓴 bytes hash.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceBase {
    files: BTreeMap<String, ContentHash>,
}

impl SourceBase {
    /// 읽은 파일 내용의 base.
    pub fn of(files: &BTreeMap<String, String>) -> SourceBase {
        SourceBase {
            files: files
                .iter()
                .map(|(path, text)| (path.clone(), ContentHash::compute(text.as_bytes())))
                .collect(),
        }
    }

    /// 원본이 하나도 없는지(처음 저장 전).
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// 파일별 hash.
    pub fn files(&self) -> &BTreeMap<String, ContentHash> {
        &self.files
    }

    /// 파일 집합의 digest: 경로와 파일 hash를 길이와 함께 차례로 이은 bytes의 hash. 같은 파일 집합·bytes는 같은
    /// 값입니다. stamp와 writer 출처 기록의 key입니다.
    pub fn digest(&self) -> ContentHash {
        Self::digest_of(self.files.iter())
    }

    /// 문서 밖 의미 파일([`is_library_path`])을 뺀 문서 파일만의 digest([`SourceLayout::documents`]).
    pub fn document_digest(&self) -> ContentHash {
        Self::digest_of(self.files.iter().filter(|(path, _)| !is_library_path(path)))
    }

    fn digest_of<'a>(files: impl Iterator<Item = (&'a String, &'a ContentHash)>) -> ContentHash {
        let mut input = Vec::new();
        for (path, hash) in files {
            input.extend_from_slice(&(path.len() as u64).to_le_bytes());
            input.extend_from_slice(path.as_bytes());
            input.extend_from_slice(hash.digest());
        }
        ContentHash::compute(&input)
    }

    /// `other`와 다른 경로가 모두 문서 밖 의미 파일([`is_library_path`])인지. 같으면 `false`입니다.
    pub fn differs_only_in_library(&self, other: &SourceBase) -> bool {
        let changed = self.changed_paths(other);
        !changed.is_empty() && changed.iter().all(|path| is_library_path(path))
    }

    /// 이 base에 쓰기(`written`: 경로와 새 bytes hash)와 지우기(`deleted`)를 적용한 base. 바꾸지 않은 경로는 그대로
    /// 남습니다(ADR-0151 결정 1).
    pub fn applied<'a>(
        &self,
        written: impl IntoIterator<Item = (&'a String, ContentHash)>,
        deleted: impl IntoIterator<Item = &'a String>,
    ) -> SourceBase {
        let mut files = self.files.clone();
        for path in deleted {
            files.remove(path);
        }
        for (path, hash) in written {
            files.insert(path.clone(), hash);
        }
        SourceBase { files }
    }

    /// `other`와 hash가 다른 경로(추가·삭제 포함).
    pub fn changed_paths(&self, other: &SourceBase) -> BTreeSet<String> {
        self.files
            .keys()
            .chain(other.files.keys())
            .filter(|path| self.files.get(*path) != other.files.get(*path))
            .cloned()
            .collect()
    }
}

/// 문서 밖 의미(컴포넌트 정의·token set)만 담는 원본 파일인지(`design/` 기준 경로). 이 파일들은 창 history 밖이라
/// (ADR-0079 결정 2) 미저장 편집이 있어도 디스크 것을 받습니다. 이미지·Text style catalog는 문서 Text style 표를 담으므로
/// 문서 파일로 봅니다.
pub fn is_library_path(path: &str) -> bool {
    path.starts_with("components/") || path.starts_with("tokens/")
}

/// 원본 읽기 결과: 파일 내용과 그 base.
#[derive(Debug, Clone)]
pub struct SourceFiles {
    /// `design/` 기준 경로 → 내용.
    pub files: BTreeMap<String, String>,
    /// 파일별 hash.
    pub base: SourceBase,
}

/// 프로젝트 `root`의 텍스트 원본을 읽습니다. `design/document.stellar.yaml`이 없으면 텍스트 원본 프로젝트가 아니므로
/// `Ok(None)`입니다(컴포넌트 원본만 있는 chunk 프로젝트 포함). 기본값 세트 파일은 뺍니다(모듈 문서).
///
/// 다만 문서 파일 없이 문서 원본 파일(`pages/`, `assets/catalog.stellar.yaml`, Context 파일, 추가 root 문서 등
/// [`is_library_path`]와 기본값 세트가 아닌 `.stellar.yaml`)이 있으면 오류입니다(ADR-0152 결정 4). 병합 실수나
/// 삭제로 문서 파일만 사라진 원본을 원본 없는 프로젝트로 보면, 남은 원본 편집을 조용히 무시하고 낡은 cache를
/// 원본처럼 읽기 때문입니다.
pub fn read_source(root: &Path) -> Result<Option<SourceFiles>, TextSourceError> {
    let design = root.join(DESIGN_DIR);
    match std::fs::symlink_metadata(design.join(DOCUMENT_PATH)) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if let Some(orphan) = document_source_without_document(&design)? {
                return Err(TextSourceError::Invalid(format!(
                    "{DOCUMENT_PATH} 없이 문서 원본 파일이 있습니다: {orphan}"
                )));
            }
            return Ok(None);
        }
        Err(error) => return Err(error.into()),
    }
    let files = read_source_dir(&design)?;
    Ok(Some(SourceFiles {
        base: SourceBase::of(&files),
        files,
    }))
}

/// 문서 파일이 없는 `design` 폴더에서 문서 원본 파일 하나를 찾습니다(`design/` 기준 경로, 이름 순서로 첫 파일).
/// 내용은 읽지 않고 이름만 봅니다. 컴포넌트·token 원본([`is_library_path`])과 기본값 세트 파일은 문서 없이 있을 수
/// 있으므로 뺍니다. 원본 목록처럼 AppleDouble 파일(`._<이름>`, ADR-0149 결정 7)도 원본이 아니므로 뺍니다(이 판정만 파일
/// 머리 4 bytes를 읽음). symlink는 따르지 않고 건너뜁니다. 옛 배치 폴더(`generations/`·`objects/`)에는 원본 파일이
/// 없으므로 내려가지 않습니다. `design` 폴더가 없으면 `None`입니다.
fn document_source_without_document(design: &Path) -> Result<Option<String>, TextSourceError> {
    fn walk(dir: &Path, prefix: &str) -> io::Result<Option<String>> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let relative = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            let kind = entry.file_type()?;
            if kind.is_dir() {
                let skipped = prefix.is_empty()
                    && (name == "generations"
                        || name == "objects"
                        || format!("{name}/") == STYLE_DEFAULTS_PREFIX);
                if skipped || is_library_path(&format!("{relative}/")) {
                    continue;
                }
                if let Some(found) = walk(&entry.path(), &relative)? {
                    return Ok(Some(found));
                }
            } else if kind.is_file()
                && name.ends_with(".stellar.yaml")
                && !is_library_path(&relative)
                && !super::flow_source::is_flow_path(&relative)
                && !stellar_storage::source_file::is_apple_double(&entry.path())?
            {
                return Ok(Some(relative));
            }
        }
        Ok(None)
    }
    match std::fs::symlink_metadata(design) {
        Ok(metadata) if metadata.is_dir() => Ok(walk(design, "")?),
        Ok(_) => Ok(None),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// 문서가 소유하는 원본만 읽습니다. 기본값 세트와 독립 Flow는 저장·삭제 대상에서 제외합니다.
pub fn read_source_dir(design: &Path) -> Result<BTreeMap<String, String>, TextSourceError> {
    read_matching(design, |path| !super::flow_source::is_flow_path(path)).map(|mut files| {
        files.retain(|path, _| !path.starts_with(STYLE_DEFAULTS_PREFIX));
        files
    })
}

/// 원본이 담고 모델(`DocumentModel`)이 담지 않는 프로젝트 의미: 컴포넌트 정의, token set, 이미지 record.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SourceLibrary {
    /// 컴포넌트 정의.
    pub components: ComponentLibrary,
    /// token set.
    pub token_sets: Vec<TokenSetSource>,
    /// asset StableId → 이미지 record.
    pub images: BTreeMap<StableId, AssetRecord>,
}

impl SourceLibrary {
    /// 원본 프로젝트에서 문서 밖 의미를 떼어 냅니다.
    pub fn split(project: TextProject) -> (DocumentModel, SourceLibrary) {
        (
            project.document,
            SourceLibrary {
                components: project.components,
                token_sets: project.token_sets,
                images: project.images,
            },
        )
    }

    /// 모델과 합쳐 원본 프로젝트를 만듭니다.
    pub fn join(&self, document: DocumentModel) -> TextProject {
        TextProject {
            document,
            components: self.components.clone(),
            token_sets: self.token_sets.clone(),
            images: self.images.clone(),
        }
    }
}

/// 원본 파일 집합을 해석합니다(검증 포함). 추가 root 문서(ADR-0131 결정 3)도 함께 검증하지만 돌려주는 의미는 첫
/// 문서와 프로젝트 전체 의미입니다(추가 문서는 [`decode_extra_documents`]).
pub fn decode_source(files: &SourceFiles) -> Result<TextProject, TextSourceError> {
    decode_source_with_extras(files).map(|(project, _)| project)
}

/// [`decode_source`]와 같은 검증을 하고 추가 root 문서([`decode_extra_documents`])도 함께 돌려줍니다. 추가 문서를 두 번
/// 해석하지 않습니다.
pub fn decode_source_with_extras(
    files: &SourceFiles,
) -> Result<(TextProject, Vec<DocumentModel>), TextSourceError> {
    let project = decode(&files.files)?;
    let extras = documents::decode(project.document.document_id(), &files.files)?;
    Ok((project, extras))
}

/// 원본의 추가 root 문서(generation root 순서, 첫 문서 제외). 없으면 빈 목록입니다.
pub fn decode_extra_documents(
    files: &SourceFiles,
    primary: StableId,
) -> Result<Vec<DocumentModel>, TextSourceError> {
    documents::decode(primary, &files.files)
}

/// 원본 첫 문서(`document.stellar.yaml`)의 id. 다른 파일은 읽지 않습니다.
pub fn source_primary(files: &BTreeMap<String, String>) -> Result<StableId, TextSourceError> {
    let text = files
        .get(DOCUMENT_PATH)
        .ok_or_else(|| super::source_v4::css::invalid("document.stellar.yaml이 없습니다"))?;
    let value = load_restricted(text)
        .map_err(|e| super::source_v4::css::invalid(format!("{DOCUMENT_PATH}: {e}")))?;
    let id = value
        .get("document")
        .and_then(|document| document.get("id"))
        .and_then(|id| id.as_scalar())
        .ok_or_else(|| super::source_v4::css::invalid("document.id가 없습니다"))?;
    super::source_v4::css::parse_id(id)
}

/// 원본 catalog의 이미지 record. catalog 파일만 읽습니다.
pub fn source_images(
    files: &BTreeMap<String, String>,
) -> Result<BTreeMap<StableId, AssetRecord>, TextSourceError> {
    let text = files
        .get(super::source_v4::catalog::CATALOG_PATH)
        .ok_or_else(|| super::source_v4::css::invalid("asset catalog가 없습니다"))?;
    Ok(super::source_v4::catalog::decode(text)?.images)
}

/// cache가 만들어진 원본·generation 짝.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    /// 원본 파일 집합 digest.
    pub source: ContentHash,
    /// 그때의 current manifest hash.
    pub manifest: ContentHash,
}

fn stamp_path(root: &Path) -> PathBuf {
    STAMP_PATH
        .iter()
        .fold(root.to_path_buf(), |path, part| path.join(part))
}

/// stamp를 읽습니다. 없거나 형식이 맞지 않으면 `None`(짝을 모르는 cache로 봅니다).
pub fn read_stamp(root: &Path) -> Option<Stamp> {
    let bytes = stellar_storage::source_file::read(&stamp_path(root), 512).ok()?;
    let text = std::str::from_utf8(&bytes).ok()?;
    let mut lines = text.lines();
    if lines.next()? != STAMP_MAGIC {
        return None;
    }
    let source = lines.next()?.strip_prefix("source ")?.parse().ok()?;
    let manifest = lines.next()?.strip_prefix("manifest ")?.parse().ok()?;
    lines.next().is_none().then_some(Stamp { source, manifest })
}

/// stamp를 원자적으로 씁니다. `.stellar/cache/.gitignore`(`*`)가 없으면 함께 만듭니다(chunk cache와 같은 함수,
/// [`stellar_storage::location::ensure_cache_ignore`]).
pub fn write_stamp(root: &Path, stamp: &Stamp) -> io::Result<()> {
    let path = stamp_path(root);
    stellar_storage::location::ensure_cache_ignore(root)?;
    let text = format!(
        "{STAMP_MAGIC}\nsource {}\nmanifest {}\n",
        stamp.source, stamp.manifest
    );
    stellar_storage::atomic_file::write_file_atomic(&path, text.as_bytes())
}

/// 열기에서 무엇을 읽고 무엇을 맞출지(모듈 문서 표).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenPlan {
    /// 원본과 cache가 stamp 짝과 같음. cache generation에서 문서만 읽습니다.
    Cache,
    /// 원본은 stamp와 같고 cache가 움직였음(CLI·MCP의 generation 저장). cache를 읽고 원본을 맞춰 씁니다.
    Forward,
    /// 원본이 stamp와 다름(또는 stamp·cache 없음). 원본을 읽고 cache를 다시 만듭니다.
    FromText,
    /// 원본이 없고 generation만 있음(기존 chunk 프로젝트). generation을 읽고 원본으로 옮깁니다.
    Migrate,
    /// 원본도 generation도 없음.
    Empty,
}

impl OpenPlan {
    /// 디스크 관찰값으로 계획을 정합니다. `source`는 원본 digest(원본이 없으면 `None`), `current`는 current
    /// manifest hash(없으면 `None`)입니다.
    pub fn decide(
        source: Option<ContentHash>,
        current: Option<ContentHash>,
        stamp: Option<Stamp>,
    ) -> OpenPlan {
        match (source, current) {
            (None, None) => OpenPlan::Empty,
            (None, Some(_)) => OpenPlan::Migrate,
            (Some(_), None) => OpenPlan::FromText,
            (Some(source), Some(current)) => match stamp {
                Some(stamp) if stamp.source == source && stamp.manifest == current => {
                    OpenPlan::Cache
                }
                Some(stamp) if stamp.source == source => OpenPlan::Forward,
                _ => OpenPlan::FromText,
            },
        }
    }

    /// 안정 code(보고·trace용).
    pub fn code(self) -> &'static str {
        match self {
            OpenPlan::Cache => "cache",
            OpenPlan::Forward => "forward",
            OpenPlan::FromText => "from-text",
            OpenPlan::Migrate => "migrate",
            OpenPlan::Empty => "empty",
        }
    }
}

/// 원본 저장 실패.
#[derive(Debug)]
pub enum SourceCommitError {
    /// 모델·library를 원본으로 쓸 수 없습니다(표현할 수 없는 의미).
    Encode(TextSourceError),
    /// base를 읽은 뒤 외부가 바꾼 파일이 있어 아무것도 쓰지 않았습니다(`design/` 기준 경로).
    Stale {
        /// 바뀐 파일.
        paths: Vec<String>,
    },
    /// 저장 journal 실패(잠금·I/O·복구).
    Journal(JournalError),
}

impl fmt::Display for SourceCommitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SourceCommitError::Encode(error) => {
                write!(f, "텍스트 원본으로 쓸 수 없습니다: {error}")
            }
            SourceCommitError::Stale { paths } => {
                write!(f, "외부에서 바뀐 원본이 있습니다: {}", paths.join(", "))
            }
            SourceCommitError::Journal(error) => write!(f, "저장 journal 오류: {error}"),
        }
    }
}

impl std::error::Error for SourceCommitError {}

/// 원본 저장 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceCommit {
    /// 저장 뒤 base(디스크와 같음).
    pub base: SourceBase,
    /// 새로 쓰거나 바꾼 파일 수.
    pub written: usize,
    /// 지운 파일 수.
    pub deleted: usize,
    /// 원본은 썼지만 저장 기록(`.stellar/cache/text-source.layout`)을 쓰지 못한 이유. 기록은 지워져도 되는 cache라
    /// 저장은 성공이고 다음 저장이 모든 파일을 렌더링해 기록을 다시 남깁니다. 호출자가 표시합니다.
    pub layout_error: Option<String>,
}

/// 인코딩한 파일 집합을 base 위에 쓸 journal 변경 목록. base와 같은 파일은 빼고, base에만 있는 파일은 지웁니다.
/// 다만 추가 root 문서 파일(`documents.stellar.yaml`·`documents/`)은 `files`에 없어도 지우지 않습니다. 첫 문서만
/// 다루는 저장(앱 창·CLI·MCP)이 다른 root 문서를 지우지 않게 하기 위함입니다.
pub fn plan_changes(base: &SourceBase, files: &BTreeMap<String, String>) -> Vec<JournalChange> {
    let mut changes = Vec::new();
    for (path, text) in files {
        let hash = ContentHash::compute(text.as_bytes());
        if base.files.get(path) == Some(&hash) {
            continue;
        }
        changes.push(JournalChange::write(
            format!("{DESIGN_DIR}/{path}"),
            text.as_bytes().to_vec(),
            base.files.get(path).copied(),
        ));
    }
    for (path, hash) in &base.files {
        // 추가 root 문서는 첫 문서만 다루는 인코딩 결과에 없습니다. 그 경로는 지우지 않습니다(ADR-0131 결정 3).
        if !files.contains_key(path) && !documents::is_documents_path(path) {
            changes.push(JournalChange::delete(format!("{DESIGN_DIR}/{path}"), *hash));
        }
    }
    changes
}

/// 원본 프로젝트를 인코딩해 `base` 위에 저장 journal 한 거래로 씁니다(의미가 바뀐 파일만, [`plan_source_save`]와 같은
/// 판정). 바뀐 것이 없으면 쓰지 않고 같은 base를 돌려줍니다. 기대 hash는 base이므로 그 사이 외부가 바꾼 파일이 있으면
/// [`SourceCommitError::Stale`]이고 아무것도 쓰지 않습니다.
pub fn commit(
    root: &Path,
    base: &SourceBase,
    project: &TextProject,
) -> Result<SourceCommit, SourceCommitError> {
    let records = project
        .document
        .to_records()
        .map_err(|error| SourceCommitError::Encode(super::source_v4::css::invalid(error)))?;
    let context = project.document.context().live(&project.document);
    let plan = plan_source_save(
        base,
        None,
        Some(&DocumentSave {
            records: &records,
            context: &context,
            library: Some(LibraryInput {
                components: &project.components,
                token_sets: &project.token_sets,
            }),
            images: &project.images,
            before: None,
        }),
        None,
        SourceTexts::Disk(root),
    )?;
    commit_source_plan(root, &plan)
}

/// 이미 인코딩한 파일 집합을 [`plan_changes`] 규칙(bytes 비교)으로 씁니다. 저장 뒤 base는 `base`에 이 변경을
/// 적용한 것입니다(지우지 않은 추가 root 문서 파일을 그대로 담음, ADR-0151 결정 1). 쓴 뒤의 `design/`(디스크에 남는
/// 다른 원본 파일 포함)이 읽기 한도(ADR-0148)를 넘으면 아무것도 쓰지 않고 [`SourceCommitError::Encode`]입니다. 디스크
/// 목록을 읽지 못하면 [`SourceCommitError::Journal`](I/O)입니다.
pub fn commit_files(
    root: &Path,
    base: &SourceBase,
    files: &BTreeMap<String, String>,
) -> Result<SourceCommit, SourceCommitError> {
    let next = base.applied(
        files
            .iter()
            .map(|(path, text)| (path, ContentHash::compute(text.as_bytes()))),
        base.files
            .keys()
            .filter(|path| !files.contains_key(*path) && !documents::is_documents_path(path)),
    );
    let changes = plan_changes(base, files);
    if changes.is_empty() {
        return Ok(SourceCommit {
            base: next,
            written: 0,
            deleted: 0,
            layout_error: None,
        });
    }
    write_limit(root, &changes)?;
    let (written, deleted) = match journal::commit(root, &changes, MAX_INPUT_BYTES as u64) {
        Ok(report) => (report.written, report.deleted),
        Err(JournalError::Stale { paths }) => {
            let prefix = format!("{DESIGN_DIR}/");
            return Err(SourceCommitError::Stale {
                paths: paths
                    .into_iter()
                    .map(|path| {
                        path.strip_prefix(&prefix)
                            .map_or(path.clone(), str::to_owned)
                    })
                    .collect(),
            });
        }
        Err(error) => match landed(root, &changes) {
            Some(counts) => (counts.written, counts.deleted),
            None => return Err(SourceCommitError::Journal(error)),
        },
    };
    Ok(SourceCommit {
        base: next,
        written,
        deleted,
        layout_error: None,
    })
}

/// journal 오류 뒤에도 쓴 것으로 보는 변경 수(쓴 파일, 지운 파일).
struct Landed {
    written: usize,
    deleted: usize,
}

/// journal 오류 뒤 대상 파일이 모두 새 상태인지(쓴 파일은 새 bytes, 지운 파일은 없음) 다시 봅니다. journal은 marker를
/// 기록한 뒤의 오류(marker 정리 실패 등)를 새 세대로 확정된 채 돌려줄 수 있어 호출자가 실제 파일을 다시 읽어야
/// 합니다(journal 모듈 문서, ADR-0078). 모두 새 상태면 저장은 확정된 것이므로 그 수를, 아니면 `None`입니다(ADR-0150
/// 개정: 확정된 저장을 실패로 보고해 앱이 기본값 세트를 되돌리고 다음 저장이 Stale이 되던 경우).
fn landed(root: &Path, changes: &[JournalChange]) -> Option<Landed> {
    let mut counts = Landed {
        written: 0,
        deleted: 0,
    };
    for change in changes {
        let path = root.join(change.path());
        match change.kind() {
            ChangeKind::Write(bytes) => {
                let disk =
                    stellar_storage::source_file::read(&path, MAX_INPUT_BYTES as u64).ok()?;
                if &disk != bytes {
                    return None;
                }
                counts.written += 1;
            }
            ChangeKind::Delete => {
                if std::fs::symlink_metadata(&path).is_ok() {
                    return None;
                }
                counts.deleted += 1;
            }
        }
    }
    Some(counts)
}

/// 저장 journal 변경을 쓴 뒤의 `design/`도 읽기 한도(전체 크기·파일 수·컴포넌트 몫, ADR-0148) 안인지 쓰기 전에
/// 검사합니다. 쓸 파일과 지울 파일은 `changes`이고 디스크의 나머지 원본 파일도 셉니다. 넘으면
/// [`SourceCommitError::Encode`]이고, 디스크 목록을 읽지 못한 I/O 오류는 [`SourceCommitError::Journal`]의
/// [`JournalError::Io`]입니다(원본을 쓸 수 없는 의미가 아니라 쓰기 실패).
fn write_limit(root: &Path, changes: &[JournalChange]) -> Result<(), SourceCommitError> {
    // The codec also writes standalone design directories. For a project,
    // recheck the manifest before publishing even if it changed after open.
    let standalone = [crate::root::MANIFEST_FILE, crate::root::GIT_LINK]
        .iter()
        .all(|name| {
            root.join(name)
                .symlink_metadata()
                .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
        });
    if !standalone {
        crate::cache::writable_project_id(root).map_err(|error| {
            SourceCommitError::Encode(TextSourceError::Unsupported(error.to_string()))
        })?;
    }
    let prefix = format!("{DESIGN_DIR}/");
    let mut written = BTreeMap::new();
    let mut removed = BTreeSet::new();
    for change in changes {
        let Some(path) = change.path().strip_prefix(&prefix) else {
            continue;
        };
        // Never trust an old document base to own an independent Flow, even
        // when the current reader cannot decode the definition.
        if path.starts_with(super::flow_source::PREFIX) {
            return Err(SourceCommitError::Encode(TextSourceError::Unsupported(
                format!("Document saves cannot change {path}"),
            )));
        }
        match change.kind() {
            ChangeKind::Write(bytes) => {
                written.insert(path.to_owned(), bytes.len() as u64);
            }
            ChangeKind::Delete => {
                removed.insert(path.to_owned());
            }
        }
    }
    let design = root.join(DESIGN_DIR);
    match check_write_sizes(&design, &written, &removed) {
        Ok(_) => Ok(()),
        Err(TextSourceError::Io(source)) => Err(SourceCommitError::Journal(JournalError::Io {
            path: design,
            source,
        })),
        Err(TextSourceError::Located(located))
            if matches!(located.cause, TextSourceError::Io(_)) =>
        {
            let LocatedSourceError { path, cause, .. } = *located;
            Err(match cause {
                TextSourceError::Io(source) => SourceCommitError::Journal(JournalError::Io {
                    path: design.join(path),
                    source,
                }),
                other => SourceCommitError::Encode(other),
            })
        }
        Err(error) => Err(SourceCommitError::Encode(error)),
    }
}

/// 원본 저장 기록 파일(프로젝트 root 기준, ADR-0150 결정 3). Git 밖 로컬 cache입니다.
pub const LAYOUT_PATH: [&str; 3] = [".stellar", "cache", "text-source.layout"];

/// 기록 파일 첫 줄. 버전 2부터 다음 항목이 기록을 만든 인코더 지문([`encoder_fingerprint`])입니다. 버전 3은 View마다
/// 나뉜 Frame과 묶음 경계를 담습니다(ADR-0147 배치, ADR-0150 개정). 버전 4는 원본 전체 digest 뒤에 문서 파일만의
/// digest를 담습니다(문서 밖 의미 파일만 바뀐 원본에도 기록을 쓰기 위함, ADR-0150 교차 검토 개정).
const LAYOUT_MAGIC: &[u8] = b"stellar-text-source-layout 4\n";

/// 기록 파일 읽기 상한(bytes).
const LAYOUT_LIMIT: u64 = 64 * 1024 * 1024;

/// 디스크 원본 상태 하나를 설명하는 저장 기록(ADR-0150 결정 3): 그 원본을 만든 인코딩의 기록과, 디스크 bytes가 정규
/// 텍스트와 다르지만 의미가 같은 파일(손 편집)의 정규 hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceLayout {
    /// 설명하는 원본 파일 집합 digest([`SourceBase::digest`]).
    pub digest: ContentHash,
    /// 그 원본의 문서 파일(문서 밖 의미 파일([`is_library_path`]) 제외)만의 digest([`SourceBase::document_digest`]).
    /// 컴포넌트·token 파일만 바뀐 원본에도 인코딩 기록은 맞으므로 [`SourceLayout::usable_for`]가 이 값으로 봅니다.
    pub documents: ContentHash,
    /// 디스크 bytes와 다르지만 의미가 같은 정규 텍스트의 hash(`design/` 기준 경로).
    pub equivalent: BTreeMap<String, ContentHash>,
    /// 인코딩 기록(View 분할·node 크기 추정).
    pub record: LayoutRecord,
}

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(bytes);
}

struct LayoutReader<'a> {
    bytes: &'a [u8],
}

impl LayoutReader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        if self.bytes.len() < n {
            return None;
        }
        let (head, rest) = self.bytes.split_at(n);
        self.bytes = rest;
        Some(head)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn id(&mut self) -> Option<StableId> {
        Some(StableId::from_bytes(self.take(16)?.try_into().ok()?))
    }

    fn text(&mut self) -> Option<String> {
        let len = self.u32()? as usize;
        String::from_utf8(self.take(len)?.to_vec()).ok()
    }

    fn hash(&mut self) -> Option<ContentHash> {
        self.text()?.parse().ok()
    }
}

impl SourceLayout {
    /// 이 기록이 `base` 원본 상태를 설명하는지.
    pub fn describes(&self, base: &SourceBase) -> bool {
        self.digest == base.digest()
    }

    /// 기록 파일 bytes: 첫 줄, 인코더 지문, digest, 손 편집 파일, View 분할(나뉜 Frame, 묶음 부모마다 묶음 첫 자식),
    /// node 크기, 끝에 앞 bytes 전체의 SHA-256.
    pub fn encode(&self) -> Vec<u8> {
        self.encode_by(&encoder_fingerprint())
    }

    /// [`SourceLayout::encode`]와 같고 인코더 지문이 `encoder`입니다.
    fn encode_by(&self, encoder: &str) -> Vec<u8> {
        let mut out = LAYOUT_MAGIC.to_vec();
        put_bytes(&mut out, encoder.as_bytes());
        put_bytes(&mut out, self.digest.to_string().as_bytes());
        put_bytes(&mut out, self.documents.to_string().as_bytes());
        out.extend_from_slice(&(self.equivalent.len() as u32).to_le_bytes());
        for (path, hash) in &self.equivalent {
            put_bytes(&mut out, path.as_bytes());
            put_bytes(&mut out, hash.to_string().as_bytes());
        }
        let put_ids = |out: &mut Vec<u8>, ids: &mut dyn ExactSizeIterator<Item = &StableId>| {
            out.extend_from_slice(&(ids.len() as u32).to_le_bytes());
            for id in ids {
                out.extend_from_slice(&id.to_bytes());
            }
        };
        out.extend_from_slice(&(self.record.views.len() as u32).to_le_bytes());
        for (view, splits) in &self.record.views {
            out.extend_from_slice(&view.to_bytes());
            out.extend_from_slice(&splits.root.to_bytes());
            put_ids(&mut out, &mut splits.frames.iter());
            out.extend_from_slice(&(splits.parts.len() as u32).to_le_bytes());
            for (owner, starts) in &splits.parts {
                out.extend_from_slice(&owner.to_bytes());
                put_ids(&mut out, &mut starts.iter());
            }
        }
        out.extend_from_slice(&(self.record.sizes.len() as u32).to_le_bytes());
        for (id, size) in &self.record.sizes {
            out.extend_from_slice(&id.to_bytes());
            out.extend_from_slice(&size.to_le_bytes());
        }
        let check = ContentHash::compute(&out);
        out.extend_from_slice(check.digest());
        out
    }

    /// [`SourceLayout::encode`] bytes를 읽습니다. 형식이 다르거나 끝 hash가 맞지 않거나 다른 인코더(분할 규칙·writer
    /// 판)가 만든 기록이면 `None`(기록 없음으로 봄)입니다.
    pub fn decode(bytes: &[u8]) -> Option<SourceLayout> {
        let body = bytes.strip_prefix(LAYOUT_MAGIC)?;
        let (body, check) = body.split_at(body.len().checked_sub(32)?);
        let (all, _) = bytes.split_at(bytes.len() - 32);
        if ContentHash::compute(all).digest().as_slice() != check {
            return None;
        }
        let mut reader = LayoutReader { bytes: body };
        if reader.text()? != encoder_fingerprint() {
            return None;
        }
        let digest = reader.hash()?;
        let documents = reader.hash()?;
        let mut equivalent = BTreeMap::new();
        for _ in 0..reader.u32()? {
            let path = reader.text()?;
            equivalent.insert(path, reader.hash()?);
        }
        let mut record = LayoutRecord::default();
        for _ in 0..reader.u32()? {
            let view = reader.id()?;
            let root = reader.id()?;
            let mut frames = BTreeSet::new();
            for _ in 0..reader.u32()? {
                frames.insert(reader.id()?);
            }
            let mut parts = BTreeMap::new();
            for _ in 0..reader.u32()? {
                let owner = reader.id()?;
                let mut starts = Vec::new();
                for _ in 0..reader.u32()? {
                    starts.push(reader.id()?);
                }
                parts.insert(owner, starts);
            }
            record.views.insert(
                view,
                ViewSplits {
                    root,
                    frames,
                    parts,
                },
            );
        }
        for _ in 0..reader.u32()? {
            let id = reader.id()?;
            record.sizes.insert(id, reader.u32()?);
        }
        reader.bytes.is_empty().then_some(SourceLayout {
            digest,
            documents,
            equivalent,
            record,
        })
    }

    /// 이 기록을 `base` 원본의 저장에 쓸 수 있으면 그 원본을 설명하는 기록입니다. `base`를 설명하면 그대로이고, 문서
    /// 파일은 같고 문서 밖 의미 파일(컴포넌트·token)만 다르면 `base`로 옮긴 기록입니다. 이때 문서 밖 의미 파일의 손 편집
    /// 판정은 버립니다(어느 파일이 바뀌었는지 모르므로 다음 저장이 그 파일만 다시 읽어 판정함). 컴포넌트 원본을 직접
    /// 쓴 뒤(CLI·MCP)나 앱이 문서 밖 의미 변경만 받은 뒤에도 다음 저장이 바뀐 파일 수만큼만 렌더링하게 합니다(ADR-0150
    /// 개정 2). 문서 파일까지 다르면 `None`입니다.
    pub fn usable_for(&self, base: &SourceBase) -> Option<SourceLayout> {
        if self.describes(base) {
            return Some(self.clone());
        }
        if self.documents != base.document_digest() {
            return None;
        }
        let mut layout = self.clone();
        layout.digest = base.digest();
        layout.equivalent.retain(|path, _| !is_library_path(path));
        Some(layout)
    }

    /// `old`를 설명하는 기록을, 문서 밖 의미 파일(컴포넌트·token)에서만 다른 `new`를 설명하도록 고칩니다. 문서
    /// 파일까지 다르면 `None`입니다(그 기록은 더 쓰지 않음).
    pub fn rebased(&self, old: &SourceBase, new: &SourceBase) -> Option<SourceLayout> {
        if !self.describes(old) {
            return None;
        }
        let changed = old.changed_paths(new);
        if changed.iter().any(|path| !is_library_path(path)) {
            return None;
        }
        let mut layout = self.clone();
        layout.digest = new.digest();
        layout.documents = new.document_digest();
        layout.equivalent.retain(|path, _| !changed.contains(path));
        Some(layout)
    }
}

fn layout_path(root: &Path) -> PathBuf {
    LAYOUT_PATH
        .iter()
        .fold(root.to_path_buf(), |path, part| path.join(part))
}

/// 저장 기록을 읽습니다. 없거나 깨졌으면 `None`입니다(다음 저장이 모든 파일을 렌더링하고 다시 씀).
pub fn read_layout(root: &Path) -> Option<SourceLayout> {
    let bytes = stellar_storage::source_file::read(&layout_path(root), LAYOUT_LIMIT).ok()?;
    SourceLayout::decode(&bytes)
}

/// 저장 기록을 temp 파일 → rename으로 씁니다(`.stellar/cache/.gitignore`도 맞춤). 기록은 지워져도 되는 cache라
/// fsync하지 않습니다. 중단으로 내용이 잘리면 끝 hash가 맞지 않아 기록 없음으로 읽힙니다([`SourceLayout::decode`]).
pub fn write_layout(root: &Path, layout: &SourceLayout) -> io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    stellar_storage::location::ensure_cache_ignore(root)?;
    let target = layout_path(root);
    let temp = target.with_file_name(format!(
        ".text-source.layout.tmp-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    // 이미 있는 이름(심어 둔 symlink 포함)은 열지 않습니다.
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let written = file
        .write_all(&layout.encode())
        .and_then(|()| std::fs::rename(&temp, &target));
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// 저장할 문서 하나(첫 root 문서)와 문서 밖 의미.
#[derive(Debug, Clone, Copy)]
pub struct DocumentSave<'a> {
    /// 문서 레코드.
    pub records: &'a DocumentRecords,
    /// 영속 Component Context.
    pub context: &'a ContextSet,
    /// 컴포넌트·token set. `None`이면 원본의 그 파일을 그대로 둡니다(원본이 이미 있을 때).
    pub library: Option<LibraryInput<'a>>,
    /// catalog 이미지 record.
    pub images: &'a BTreeMap<StableId, AssetRecord>,
    /// 디스크 원본과 같은 의미인 직전 레코드(알면 증분 인코딩).
    pub before: Option<&'a DocumentRecords>,
}

/// 파일별 판정에 쓸 디스크 원본 내용.
#[derive(Debug, Clone, Copy)]
pub enum SourceTexts<'a> {
    /// 이미 읽은 내용(`design/` 기준 경로 → 내용). base를 만든 그 bytes여야 합니다.
    Memory(&'a BTreeMap<String, String>),
    /// 필요한 파일만 프로젝트 root에서 읽습니다. 읽은 bytes가 base hash와 다르면 그 파일은 정규 텍스트로 씁니다
    /// (journal 기대 hash가 외부 변경을 거부함).
    Disk(&'a Path),
}

impl SourceTexts<'_> {
    fn text(&self, path: &str, expected: &ContentHash) -> Option<String> {
        match self {
            SourceTexts::Memory(files) => files.get(path).cloned(),
            SourceTexts::Disk(root) => {
                let bytes = stellar_storage::source_file::read(
                    &root.join(DESIGN_DIR).join(path),
                    MAX_INPUT_BYTES as u64,
                )
                .ok()?;
                (ContentHash::compute(&bytes) == *expected)
                    .then(|| String::from_utf8(bytes).ok())
                    .flatten()
            }
        }
    }
}

/// 원본 저장 계획([`plan_source_save`]).
#[derive(Debug, Clone)]
pub struct SourcePlan {
    /// 저장 journal 변경(바뀐 파일만).
    pub changes: Vec<JournalChange>,
    /// 저장 뒤 base(저장 전 base에 변경을 적용한 것).
    pub next: SourceBase,
    /// 저장 뒤 원본을 설명하는 기록.
    pub layout: SourceLayout,
    /// 쓸 파일 수.
    pub writes: usize,
    /// 지울 파일 수.
    pub deletes: usize,
    /// 렌더링한 파일 수(쓰지 않은 것 포함).
    pub rendered: usize,
    /// 기록이 입력 기록과 달라 다시 써야 하는지.
    pub layout_changed: bool,
}

/// 디스크 파일과 새 정규 텍스트가 같은 의미인지: 제한 loader로 읽은 값이 같거나, 컴포넌트 원본이면 디스크 파일을
/// 읽어 다시 쓴 정규 텍스트가 같습니다(옛 v1~v3 문법 포함).
fn same_meaning(path: &str, disk: &str, new: &str) -> bool {
    if let (Ok(a), Ok(b)) = (load_restricted(disk), load_restricted(new)) {
        if a == b {
            return true;
        }
    }
    path.starts_with("components/")
        && ComponentSource::from_text(disk)
            .and_then(|source| source.to_text())
            .is_ok_and(|text| text == new)
}

/// 문서(첫 root 문서)와 추가 root 문서를 `base` 원본 위에 저장할 계획을 세웁니다(모듈 문서 "저장", ADR-0150·0151).
///
/// `layout`이 `base`를 설명하고 `document.before`가 있으면 증분 인코딩합니다. `document`가 `None`이면 첫 문서 파일은
/// 다루지 않습니다(바뀌지 않음). `extras`가 있으면 `(첫 문서 id, 추가 root 문서 전부)`를 `documents/`로 다시 인코딩하고
/// 그 폴더에서 결과에 없는 파일은 지웁니다. 없으면 추가 root 문서 파일은 그대로입니다. 인코딩할 수 없으면
/// [`SourceCommitError::Encode`]입니다. 파일은 쓰지 않습니다.
pub fn plan_source_save(
    base: &SourceBase,
    layout: Option<&SourceLayout>,
    document: Option<&DocumentSave<'_>>,
    extras: Option<(StableId, &[&DocumentModel])>,
    texts: SourceTexts<'_>,
) -> Result<SourcePlan, SourceCommitError> {
    let usable = layout.and_then(|layout| layout.usable_for(base));
    let layout = usable.as_ref();
    let has_base = layout.is_some() && document.is_some_and(|document| document.before.is_some());
    let encode_document = |incremental: bool| -> Result<Option<EncodedFiles>, SourceCommitError> {
        let Some(document) = document else {
            return Ok(None);
        };
        let input = ProjectInput {
            records: document.records,
            context: document.context,
            library: document.library,
            images: document.images,
        };
        let base_record = match (incremental, layout, document.before) {
            (true, Some(layout), Some(records)) => Some(EncodeBase {
                records,
                layout: &layout.record,
            }),
            _ => None,
        };
        encode_files(&input, base_record.as_ref())
            .map(Some)
            .map_err(SourceCommitError::Encode)
    };
    // 기준이 있는 인코딩이 거부하면(기록이 문서와 맞지 않는 경우 포함) 한 번 기준 없이 다시 인코딩합니다. 그래도
    // 거부하면 원본이 담을 수 없는 결과입니다.
    let mut encoded = match encode_document(has_base) {
        Err(_) if has_base => encode_document(false)?,
        result => result?,
    };
    // 그대로 둔 파일은 디스크에 있어야 합니다. 기록이 디스크와 맞지 않으면 모든 파일을 렌더링합니다.
    if encoded.as_ref().is_some_and(|encoded| {
        encoded.files.iter().any(|(path, output)| {
            *output == FileOutput::Unchanged && !base.files.contains_key(path)
        })
    }) {
        encoded = encode_document(false)?;
    }
    let mut outputs: BTreeMap<String, FileOutput> = BTreeMap::new();
    let mut record = layout
        .map(|layout| layout.record.clone())
        .unwrap_or_default();
    if let Some(encoded) = &encoded {
        outputs.extend(encoded.files.clone());
        record = encoded.layout.clone();
    }
    let extras_encoded = extras.is_some();
    if let Some((primary, models)) = extras {
        let copies = models
            .iter()
            .map(|model| documents::copy_model(model))
            .collect::<Result<Vec<_>, _>>()
            .map_err(SourceCommitError::Encode)?;
        let files = documents::encode(primary, &copies).map_err(SourceCommitError::Encode)?;
        outputs.extend(
            files
                .into_iter()
                .map(|(path, text)| (path, FileOutput::Rendered(text))),
        );
    }
    let owns = |path: &str| {
        encoded.as_ref().is_some_and(|encoded| encoded.owns(path))
            || (extras_encoded && documents::is_documents_path(path))
    };

    let mut changes = Vec::new();
    let mut written: Vec<(String, ContentHash)> = Vec::new();
    let mut deleted: Vec<String> = Vec::new();
    let mut equivalent: BTreeMap<String, ContentHash> = BTreeMap::new();
    let mut rendered = 0;
    for (path, output) in &outputs {
        let disk = base.files.get(path);
        let text = match output {
            FileOutput::Unchanged => {
                if let Some(hash) = layout.and_then(|layout| layout.equivalent.get(path)) {
                    equivalent.insert(path.clone(), *hash);
                }
                continue;
            }
            FileOutput::Rendered(text) => text,
        };
        rendered += 1;
        let hash = ContentHash::compute(text.as_bytes());
        if let Some(disk) = disk {
            if *disk == hash {
                continue;
            }
            // 손 편집(주석·따옴표·들여쓰기)만 다른 파일은 쓰지 않습니다. 기록에 같은 판정이 있으면 다시 읽지 않습니다.
            let known = layout.and_then(|layout| layout.equivalent.get(path)) == Some(&hash);
            if known
                || texts
                    .text(path, disk)
                    .is_some_and(|current| same_meaning(path, &current, text))
            {
                equivalent.insert(path.clone(), hash);
                continue;
            }
        }
        changes.push(JournalChange::write(
            format!("{DESIGN_DIR}/{path}"),
            text.as_bytes().to_vec(),
            disk.copied(),
        ));
        written.push((path.clone(), hash));
    }
    for (path, hash) in &base.files {
        if owns(path) && !outputs.contains_key(path) {
            changes.push(JournalChange::delete(format!("{DESIGN_DIR}/{path}"), *hash));
            deleted.push(path.clone());
        }
    }
    // 렌더링하지 않은 경로(문서 밖 의미 파일 등)의 손 편집 판정은 그대로 둡니다.
    if let Some(layout) = layout {
        for (path, hash) in &layout.equivalent {
            if !outputs.contains_key(path) && !deleted.contains(path) {
                equivalent.insert(path.clone(), *hash);
            }
        }
    }
    let next = base.applied(written.iter().map(|(p, h)| (p, *h)), deleted.iter());
    let next_layout = SourceLayout {
        digest: next.digest(),
        documents: next.document_digest(),
        equivalent,
        record,
    };
    // 첫 문서를 인코딩하지 않았고 맞는 기록도 없었으면 남길 기록이 없습니다(빈 기록을 쓰지 않음).
    let layout_changed = (encoded.is_some() || layout.is_some()) && layout != Some(&next_layout);
    Ok(SourcePlan {
        writes: written.len(),
        deletes: deleted.len(),
        rendered,
        changes,
        layout_changed,
        layout: next_layout,
        next,
    })
}

/// [`plan_source_save`] 계획을 저장 journal 한 거래로 쓰고(바뀐 것이 없으면 쓰지 않음) 저장 기록을 남깁니다. 쓰기 전에
/// 쓴 뒤의 `design/`이 읽기 한도(전체 크기·파일 수·컴포넌트 몫, ADR-0148) 안인지 보고, 넘으면 아무것도 쓰지 않고
/// [`SourceCommitError::Encode`]입니다. 앱 창 자동 저장·CLI·MCP·엔진 session([`commit`])이 모두 이 함수로 씁니다. 기록을
/// 쓰지 못해도 저장은 성공입니다(다음 저장이 모든 파일을 렌더링함). 그 이유는 [`SourceCommit::layout_error`]입니다.
pub fn commit_source_plan(
    root: &Path,
    plan: &SourcePlan,
) -> Result<SourceCommit, SourceCommitError> {
    let (written, deleted) = if plan.changes.is_empty() {
        (0, 0)
    } else {
        // 쓴 뒤의 원본도 읽기 한도 안이어야 씁니다. 넘으면 아무것도 쓰지 않습니다(ADR-0148).
        write_limit(root, &plan.changes)?;
        match journal::commit(root, &plan.changes, MAX_INPUT_BYTES as u64) {
            Ok(report) => (report.written, report.deleted),
            Err(JournalError::Stale { paths }) => {
                let prefix = format!("{DESIGN_DIR}/");
                return Err(SourceCommitError::Stale {
                    paths: paths
                        .into_iter()
                        .map(|path| {
                            path.strip_prefix(&prefix)
                                .map_or(path.clone(), str::to_owned)
                        })
                        .collect(),
                });
            }
            Err(error) => match landed(root, &plan.changes) {
                Some(counts) => (counts.written, counts.deleted),
                None => return Err(SourceCommitError::Journal(error)),
            },
        }
    };
    let layout_error = plan
        .layout_changed
        .then(|| write_layout(root, &plan.layout).err())
        .flatten()
        .map(|error| error.to_string());
    Ok(SourceCommit {
        base: plan.next.clone(),
        written,
        deleted,
        layout_error,
    })
}

/// `stellar.yaml`의 활성 기본값 세트 이름(ADR-0082 결정 4). 매니페스트를 읽을 수 없으면 오류입니다.
pub fn active_style_defaults(root: &Path) -> Result<String, String> {
    let bytes =
        stellar_storage::source_file::read(&root.join(MANIFEST_FILE), MAX_INPUT_BYTES as u64)
            .map_err(|error| error.to_string())?;
    let text = std::str::from_utf8(&bytes).map_err(|error| error.to_string())?;
    let value = load_restricted(text).map_err(|error| error.to_string())?;
    let manifest = Manifest::from_yaml(&value).map_err(|error| error.to_string())?;
    Ok(crate::manifest_style_defaults::active_name(&manifest).to_owned())
}

/// 열기 계획을 정하는 디스크 관찰값(ADR-0113 결정 1). 앱 창 session·CLI·MCP·semantic Git이 같은 함수로 봅니다.
#[derive(Debug, Clone)]
pub struct DiskSource {
    /// 텍스트 원본(없으면 `None`).
    pub text: Option<SourceFiles>,
    /// current manifest hash(cache가 없거나 current pointer를 읽을 수 없으면 `None`).
    pub current: Option<ContentHash>,
    /// 원본·cache 짝.
    pub stamp: Option<Stamp>,
    /// 고른 계획. current pointer를 읽을 수 없는데 cache가 원본보다 앞섰으면(원본이 stamp와 같고 stamp보다 새
    /// generation이 남음) `current`가 `None`인 [`OpenPlan::Forward`]입니다(ADR-0152 결정 1). 이때 읽는 쪽은 원본으로
    /// 대신 읽지 않고, `stellar cache rebuild`가 pointer를 되돌립니다.
    pub plan: OpenPlan,
    /// 원본이 있어 cache 없이 관찰한 cache 손상(읽을 수 없는 current pointer의 이유와, cache가 원본보다 앞섰는지의
    /// 판단). 앞서지 않았으면 열기는 원본에서 하고 다음 맞춤 쓰기나 `stellar cache rebuild`가 cache를 새로 만듭니다
    /// (ADR-0152 결정 1). 손상이 없으면 `None`입니다.
    pub cache_damage: Option<String>,
    /// `cache_damage`가 있을 때 cache에만 있는 편집이 있는지 판단할 수 없는지(stamp가 없거나 stamp의 manifest를 읽을 수
    /// 없는데 읽을 수 있는 generation이 남음, ADR-0152 개정). 그러면 원본에서 cache를 다시 만드는 일이 그 편집을 버릴
    /// 수 있습니다.
    pub cache_edits_unknown: bool,
    /// 원본과 cache가 함께 움직여 원본에서 읽었지만, current cache generation이 stamp가 짝지은 것보다 새로워 그
    /// generation에만 있던 편집이 결과에 없을 때 그 generation 번호입니다([`crate::cache::superseded_generation`],
    /// ADR-0152 개정). 원본이 이기는 규칙은 그대로이고 이 값은 알리기만 합니다.
    pub superseded_generation: Option<u64>,
    /// 관찰 전에 복구한 중단된 원본 저장 거래(ADR-0152 결정 5). 없으면 빈 목록입니다.
    pub recovered: Vec<RecoveredTransaction>,
}

impl DiskSource {
    /// 원본 revision([`source_revision`]). 원본이 없으면 `None`입니다.
    pub fn source_revision(&self) -> Option<ContentHash> {
        self.text
            .as_ref()
            .map(|text| source_revision(self.current, &text.base))
    }
}

/// 디스크 관찰 실패.
#[derive(Debug)]
pub enum ObserveError {
    /// 원본을 읽을 수 없습니다.
    Source(TextSourceError),
    /// current pointer가 손상됐거나 읽을 수 없습니다(원본이 없는 프로젝트일 때만, 원본이 있으면
    /// [`DiskSource::cache_damage`]).
    Pointer(CurrentPointerError),
    /// 중단된 원본 저장 거래를 복구하지 못했습니다(다른 저장이 journal을 계속 잡고 있거나 복구 실패). 반쯤 쓴 원본을
    /// 읽지 않도록 관찰하지 않습니다(ADR-0152 결정 5).
    Journal(JournalError),
}

impl fmt::Display for ObserveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ObserveError::Source(error) => write!(f, "{error}"),
            ObserveError::Pointer(error) => write!(f, "{error}"),
            ObserveError::Journal(JournalError::Busy) => f.write_str(
                "다른 저장이 끝나지 않아 중단된 원본 저장을 확인하지 못했습니다. 잠시 뒤 다시 시도하세요",
            ),
            ObserveError::Journal(error) => {
                write!(f, "중단된 원본 저장을 복구하지 못했습니다: {error}")
            }
        }
    }
}

impl std::error::Error for ObserveError {}

/// 다른 저장이 journal을 잡고 있을 때 관찰이 기다리는 최대 시간과 간격.
const RECOVERY_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
const RECOVERY_STEP: std::time::Duration = std::time::Duration::from_millis(20);

/// 관찰 전에 중단된 원본 저장 거래를 앞 세대 또는 새 세대로 맞춥니다(ADR-0078 복구, ADR-0152 결정 5). 남은 거래가
/// 없으면 잠금을 잡지 않습니다. 다른 저장이 journal을 잡고 있으면 그 저장이 끝날 때까지 [`RECOVERY_WAIT`]만큼
/// 기다립니다(진행 중 거래의 반쯤 쓴 파일을 읽지 않음).
pub fn recover_interrupted_saves(root: &Path) -> Result<Vec<RecoveredTransaction>, JournalError> {
    let started = std::time::Instant::now();
    loop {
        if !journal::has_pending(root) {
            return Ok(Vec::new());
        }
        match journal::recover(root) {
            Ok(report) => return Ok(report.transactions),
            Err(JournalError::Busy) if started.elapsed() < RECOVERY_WAIT => {
                std::thread::sleep(RECOVERY_STEP);
            }
            Err(error) => return Err(error),
        }
    }
}

/// 프로젝트 `root`의 원본·cache·stamp를 읽고 계획을 정합니다. 원본·cache 의미는 쓰지 않습니다.
///
/// 1. 중단된 원본 저장 거래가 남아 있으면 먼저 복구합니다([`recover_interrupted_saves`]). 복구한 거래는
///    [`DiskSource::recovered`]로 알립니다.
/// 2. 옛 배치가 있으면 cache 위치로 옮깁니다(모듈 문서). 옮기지 못하면 원본이 있을 때는 cache 없이 관찰하고(원본이
///    Git 원본), 원본이 없으면 cache를 읽을 수 없으므로 [`ObserveError::Pointer`]입니다.
/// 3. current pointer를 읽을 수 없으면 원본이 있을 때는 cache가 없는 것으로 보고([`DiskSource::cache_damage`]에
///    이유, 계획은 [`OpenPlan::FromText`]), 원본이 없으면 cache가 유일한 원본이므로 [`ObserveError::Pointer`]입니다
///    (ADR-0152 결정 1). 다만 원본이 stamp와 같고 stamp가 가리키는 generation보다 번호가 큰 manifest가 남았으면
///    ([`crate::cache::generations_after_stamp`]) cache에만 있는 편집이 있으므로 `current`가 `None`인
///    [`OpenPlan::Forward`]입니다.
///
/// 관찰이 실패해도 1단계의 복구 결과가 필요하면(복구가 원본을 바꾼 바로 그 읽기를 알리려면) [`observe_reporting`]을
/// 씁니다.
pub fn observe(root: &Path) -> Result<DiskSource, ObserveError> {
    observe_reporting(root).map_err(|(error, _)| error)
}

/// [`observe`]와 같되, 1단계 뒤에 실패하면 오류와 함께 그 전에 복구한 거래를 돌려줍니다(원본을 읽을 수 없어도 복구
/// 결과를 알리기 위함, ADR-0152 결정 5).
pub fn observe_reporting(
    root: &Path,
) -> Result<DiskSource, (ObserveError, Vec<RecoveredTransaction>)> {
    let recovered = recover_interrupted_saves(root)
        .map_err(|error| (ObserveError::Journal(error), Vec::new()))?;
    match observe_recovered(root) {
        Ok(observed) => Ok(DiskSource {
            recovered,
            ..observed
        }),
        Err(error) => Err((error, recovered)),
    }
}

/// [`observe`]의 2·3단계(복구 결과는 빈 목록).
fn observe_recovered(root: &Path) -> Result<DiskSource, ObserveError> {
    let recovered = Vec::new();
    let migrated = crate::cache::migrate_working_tree(root);
    let text = read_source(root).map_err(ObserveError::Source)?;
    if let (Err(error), None) = (&migrated, &text) {
        return Err(ObserveError::Pointer(CurrentPointerError::Io {
            path: crate::cache::cache_dir(root),
            source: io::Error::other(error.to_string()),
        }));
    }
    let (current, cache_damage) = observe_pointer(root, text.is_some())?;
    let stamp = read_stamp(root);
    let source = text.as_ref().map(|text| text.base.digest());
    let mut plan = OpenPlan::decide(source, current, stamp);
    let mut cache_edits_unknown = false;
    let cache_damage = match (cache_damage, stamp, source) {
        // 읽을 수 없는 pointer라도 원본이 stamp와 같으면 stamp보다 새 generation이 남았는지로 cache가 앞섰는지 봅니다.
        // 앞섰으면 원본은 최신이 아니므로 원본에서 읽지 않습니다(ADR-0152 결정 1).
        (Some(reason), Some(stamp), Some(source)) if stamp.source == source => {
            match crate::cache::generations_after_stamp(root, &stamp) {
                Ok(newer) if !newer.is_empty() => {
                    plan = OpenPlan::Forward;
                    let (newest, _) = newer[newer.len() - 1];
                    Some(format!(
                        "{reason}. 원본이 stamp와 같은데 stamp의 generation보다 새 generation(가장 새 것 {newest})이 cache에 \
                         남아 있어, 원본에 없는 편집이 cache에만 있는 것으로 봅니다"
                    ))
                }
                Ok(_) => Some(reason),
                Err(why) => {
                    cache_edits_unknown = crate::cache::has_readable_generations(root);
                    Some(format!(
                        "{reason}. cache가 원본보다 앞섰는지 판단할 수 없습니다: {why}"
                    ))
                }
            }
        }
        // stamp가 없으면 cache와 원본의 짝을 모릅니다. 읽을 수 있는 generation이 남았으면 그 가운데 원본에 없는 편집이
        // 있는지 판단할 수 없습니다(ADR-0152 개정).
        (Some(reason), None, Some(_)) => {
            cache_edits_unknown = crate::cache::has_readable_generations(root);
            Some(reason)
        }
        (damage, _, _) => damage,
    };
    // 원본과 cache가 함께 움직였으면 원본이 이깁니다(FromText). stamp보다 새 cache generation의 편집이 덮였으면 그
    // 번호를 알립니다(ADR-0152 개정).
    let superseded_generation = match (plan, stamp, current, source) {
        (OpenPlan::FromText, Some(stamp), Some(current), Some(source))
            if stamp.source != source && stamp.manifest != current =>
        {
            crate::cache::superseded_generation(root, &stamp, current)
        }
        _ => None,
    };
    Ok(DiskSource {
        text,
        current,
        stamp,
        plan,
        cache_damage,
        cache_edits_unknown,
        superseded_generation,
        recovered,
    })
}

/// current pointer를 읽습니다. 없으면 `(None, None)`입니다. 읽을 수 없으면 원본이 있을 때(`has_source`)는 cache가
/// 없는 것으로 보고 이유를 돌려주고, 원본이 없으면 [`ObserveError::Pointer`]입니다(ADR-0152 결정 1).
pub fn observe_pointer(
    root: &Path,
    has_source: bool,
) -> Result<(Option<ContentHash>, Option<String>), ObserveError> {
    match read_current_pointer(root) {
        Ok(current) => Ok((Some(current), None)),
        Err(CurrentPointerError::Missing { .. }) => Ok((None, None)),
        Err(error) if has_source => Ok((None, Some(error.to_string()))),
        Err(error) => Err(ObserveError::Pointer(error)),
    }
}

/// 원본이 있는 프로젝트 상태의 revision hash(ADR-0113 결정 2): `stellar-text-source-revision/1`, current manifest
/// hash(없으면 빈 값), 원본 digest를 길이와 함께 이은 bytes의 hash. 원본이나 cache 어느 쪽이 바뀌어도 값이 바뀝니다.
pub fn source_revision(current: Option<ContentHash>, base: &SourceBase) -> ContentHash {
    let mut input = b"stellar-text-source-revision/1".to_vec();
    let current = current
        .map(|hash| hash.digest().to_vec())
        .unwrap_or_default();
    input.extend_from_slice(&(current.len() as u64).to_le_bytes());
    input.extend_from_slice(&current);
    input.extend_from_slice(base.digest().digest());
    ContentHash::compute(&input)
}

/// generation 문서를 텍스트 원본 의미로 옮길 수 있는지 검증하고 원본 base와 문서 밖 의미를 돌려줍니다(ADR-0088 결정 2,
/// ADR-0113 결정 1, ADR-0131 결정 1·3). 앱 창 session과 CLI·MCP 쓰기가 같은 함수를 씁니다.
///
/// generation의 모든 chunk를 원본이 소비하고([`from_saved_documents`]), 인코딩한 원본을 다시 읽은 의미가 같아야
/// 합니다. 원본이 이미 있으면(`text`, Forward) 컴포넌트 정의(interface 포함)와 token set은 원본 것을 쓰고, generation의
/// component library chunk는 그 정의와 같아야 합니다. root 문서가 둘 이상이면 `model`이 첫 root 문서여야 하고, 나머지
/// root 문서는 원본의 추가 root 문서와 의미가 같아야 합니다(이 경로는 첫 문서만 원본으로 옮기므로). 원본이 없으면
/// (Migrate) root 문서는 하나여야 하고(둘 이상은 [`crate::cache::convert_legacy`]의 변환 경로), `design/` 아래 기존
/// `.stellar.yaml`(컴포넌트 원본)이 모두 인코딩 결과의 경로여야 합니다. 실패는 이유 문장입니다.
pub fn convert_saved(
    root: &Path,
    lazy: &LazyGeneration,
    model: &DocumentModel,
    text: Option<&SourceFiles>,
) -> Result<(SourceBase, SourceLibrary), String> {
    // Conversion replaces the source representation. It must still belong to
    // this generation, and both the project and Flow schemas must be writable.
    let project = crate::cache::writable_project_id(root).map_err(|error| error.to_string())?;
    if project != lazy.manifest().project_id {
        return Err("Project identity changed before conversion".into());
    }
    super::flow_source::read(root).map_err(|error| error.to_string())?;
    let decoded = text
        .map(decode_source)
        .transpose()
        .map_err(|error| error.to_string())?;
    let components = match &decoded {
        Some(project) => project.components.clone(),
        None => {
            read_project_library(root, ExternalAccess::MetadataOnly)
                .map_err(|error| error.to_string())?
                .0
        }
    };
    let roots = &lazy.manifest().root_document_ids;
    if roots.first() != Some(&model.document_id()) {
        return Err("옮길 문서가 generation의 첫 root 문서가 아닙니다".into());
    }
    let mut documents = vec![documents::copy_model(model).map_err(|error| error.to_string())?];
    for id in &roots[1..] {
        let extra = super::load::load_document_from_generation(
            lazy,
            *id,
            &mut stellar_storage::generation::lazy::NoopRecorder,
        )
        .map_err(|error| error.to_string())?;
        documents.push(extra.model);
    }
    let (mut project, extras) =
        from_saved_documents(lazy, documents, components).map_err(|error| error.to_string())?;
    if !extras.is_empty() {
        let Some(text) = text else {
            return Err(
                "root 문서가 둘 이상인 generation은 옛 배치 변환(stellar cache migrate --convert)으로 옮깁니다"
                    .into(),
            );
        };
        let source =
            decode_extra_documents(text, model.document_id()).map_err(|error| error.to_string())?;
        let same = source.len() == extras.len()
            && source.iter().zip(&extras).all(|(a, b)| {
                matches!(
                    (documents::semantic(a), documents::semantic(b)),
                    (Ok(a), Ok(b)) if a == b
                )
            });
        if !same {
            return Err("원본의 추가 root 문서와 generation의 다른 root 문서가 다릅니다".into());
        }
    }
    if let Some(decoded) = &decoded {
        project.token_sets = decoded.token_sets.clone();
    }
    let encoded = encode(&project).map_err(|error| error.to_string())?;
    let decoded_again = decode(&encoded.files).map_err(|error| error.to_string())?;
    if decoded_again
        .semantic_key()
        .map_err(|error| error.to_string())?
        != project.semantic_key().map_err(|error| error.to_string())?
    {
        return Err("다시 읽은 텍스트 원본의 의미가 generation과 다릅니다".into());
    }
    let base = match text {
        Some(text) => text.base.clone(),
        None => {
            let design = root.join(DESIGN_DIR);
            let existing = match std::fs::symlink_metadata(&design) {
                Ok(_) => read_source_dir(&design).map_err(|error| error.to_string())?,
                Err(error) if error.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
                Err(error) => return Err(error.to_string()),
            };
            if let Some(unknown) = existing
                .keys()
                .find(|path| !encoded.files.contains_key(*path))
            {
                return Err(format!(
                    "텍스트 원본이 모르는 파일이 design/ 아래에 있습니다: {unknown}"
                ));
            }
            SourceBase::of(&existing)
        }
    };
    let (_, library) = SourceLibrary::split(project);
    Ok((base, library))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash(n: u8) -> ContentHash {
        ContentHash::compute(&[n])
    }

    /// journal 오류 뒤 실제 파일이 모두 새 상태면 확정된 저장으로 봅니다(ADR-0150 개정). marker 단계 실패 주입은
    /// storage의 Observer가 crate 밖에 없어 이 판정 함수를 직접 봅니다.
    #[test]
    fn a_journal_error_after_the_files_landed_counts_as_a_commit() {
        let temp = crate::saved_project::tests::TempDir::new();
        let root = temp.path.as_path();
        std::fs::create_dir_all(root.join("design/pages")).unwrap();
        std::fs::write(root.join("design/pages/a.stellar.yaml"), b"new a").unwrap();
        let changes = vec![
            JournalChange::write("design/pages/a.stellar.yaml", b"new a".to_vec(), None),
            JournalChange::delete("design/pages/b.stellar.yaml", hash(1)),
        ];
        let landed = landed(root, &changes).expect("모두 새 상태");
        assert_eq!((landed.written, landed.deleted), (1, 1));
        // 지울 파일이 남았거나 쓴 bytes가 다르면 확정되지 않은 것입니다.
        std::fs::write(root.join("design/pages/b.stellar.yaml"), b"old b").unwrap();
        assert!(landed_none(root, &changes));
        std::fs::remove_file(root.join("design/pages/b.stellar.yaml")).unwrap();
        std::fs::write(root.join("design/pages/a.stellar.yaml"), b"old a").unwrap();
        assert!(landed_none(root, &changes));
    }

    fn landed_none(root: &Path, changes: &[JournalChange]) -> bool {
        landed(root, changes).is_none()
    }

    #[test]
    fn open_plan_follows_the_stamp_table() {
        let stamp = Some(Stamp {
            source: hash(1),
            manifest: hash(2),
        });
        assert_eq!(OpenPlan::decide(None, None, stamp), OpenPlan::Empty);
        assert_eq!(
            OpenPlan::decide(None, Some(hash(2)), stamp),
            OpenPlan::Migrate
        );
        assert_eq!(
            OpenPlan::decide(Some(hash(1)), None, stamp),
            OpenPlan::FromText
        );
        assert_eq!(
            OpenPlan::decide(Some(hash(1)), Some(hash(2)), stamp),
            OpenPlan::Cache
        );
        assert_eq!(
            OpenPlan::decide(Some(hash(1)), Some(hash(3)), stamp),
            OpenPlan::Forward
        );
        // 원본이 움직였으면(둘 다 움직였어도) 원본이 이깁니다.
        assert_eq!(
            OpenPlan::decide(Some(hash(4)), Some(hash(2)), stamp),
            OpenPlan::FromText
        );
        assert_eq!(
            OpenPlan::decide(Some(hash(4)), Some(hash(3)), stamp),
            OpenPlan::FromText
        );
        assert_eq!(
            OpenPlan::decide(Some(hash(1)), Some(hash(2)), None),
            OpenPlan::FromText
        );
    }

    #[test]
    fn stamp_round_trips_and_rejects_other_bytes() {
        let dir = std::env::temp_dir().join(format!(
            "stellar-stamp-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(read_stamp(&dir), None);
        let stamp = Stamp {
            source: hash(7),
            manifest: hash(8),
        };
        write_stamp(&dir, &stamp).unwrap();
        assert_eq!(read_stamp(&dir), Some(stamp));
        assert_eq!(
            std::fs::read(dir.join(".stellar/cache/.gitignore")).unwrap(),
            b"*\n"
        );
        std::fs::write(stamp_path(&dir), b"stellar-text-source-stamp 1\nsource x\n").unwrap();
        assert_eq!(read_stamp(&dir), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn sample_layout(base: &SourceBase) -> SourceLayout {
        let id = |n: u8| StableId::from_bytes([n; 16]);
        let mut record = LayoutRecord::default();
        record.views.insert(
            id(1),
            ViewSplits {
                root: id(2),
                frames: [id(3), id(4)].into(),
                parts: [(id(2), vec![id(5), id(6)]), (id(3), vec![id(7)])].into(),
            },
        );
        record.sizes.insert(id(2), 300);
        record.sizes.insert(id(3), 70_000);
        SourceLayout {
            digest: base.digest(),
            documents: base.document_digest(),
            equivalent: [
                ("pages/p/v.stellar.yaml".to_owned(), hash(9)),
                ("tokens/t.stellar.yaml".to_owned(), hash(8)),
            ]
            .into(),
            record,
        }
    }

    #[test]
    fn the_layout_record_round_trips_and_damaged_bytes_read_as_no_record() {
        let files: BTreeMap<String, String> = [("document.stellar.yaml", "x")]
            .into_iter()
            .map(|(p, t)| (p.to_owned(), t.to_owned()))
            .collect();
        let base = SourceBase::of(&files);
        let layout = sample_layout(&base);
        let bytes = layout.encode();
        assert_eq!(SourceLayout::decode(&bytes), Some(layout.clone()));
        assert!(layout.describes(&base));
        let mut damaged = bytes.clone();
        let middle = damaged.len() / 2;
        damaged[middle] ^= 1;
        assert_eq!(SourceLayout::decode(&damaged), None, "끝 hash가 맞지 않음");
        assert_eq!(SourceLayout::decode(&bytes[..bytes.len() - 1]), None);
        assert_eq!(SourceLayout::decode(b"other"), None);
        // 다른 인코더(분할 규칙·writer 판)가 만든 기록과 옛 버전 1·2 기록은 기록 없음입니다(ADR-0150 Compatibility).
        assert_eq!(SourceLayout::decode(&layout.encode_by("v4 r0")), None);
        for old in [
            &b"stellar-text-source-layout 1\n"[..],
            b"stellar-text-source-layout 2\n",
            b"stellar-text-source-layout 3\n",
        ] {
            let mut older = old.to_vec();
            older.extend_from_slice(&bytes[LAYOUT_MAGIC.len()..bytes.len() - 32]);
            let check = ContentHash::compute(&older);
            older.extend_from_slice(check.digest());
            assert_eq!(SourceLayout::decode(&older), None);
        }
    }

    #[test]
    fn a_layout_rebases_over_library_only_changes() {
        let a: BTreeMap<String, String> = [
            ("document.stellar.yaml", "1"),
            ("pages/p/v.stellar.yaml", "2"),
            ("tokens/t.stellar.yaml", "3"),
        ]
        .into_iter()
        .map(|(p, t)| (p.to_owned(), t.to_owned()))
        .collect();
        let mut b = a.clone();
        b.insert("tokens/t.stellar.yaml".into(), "4".into());
        let mut c = a.clone();
        c.insert("pages/p/v.stellar.yaml".into(), "5".into());
        let (base_a, base_b, base_c) = (SourceBase::of(&a), SourceBase::of(&b), SourceBase::of(&c));
        let layout = sample_layout(&base_a);
        let rebased = layout.rebased(&base_a, &base_b).unwrap();
        assert!(rebased.describes(&base_b));
        assert_eq!(rebased.record, layout.record);
        assert_eq!(
            layout.rebased(&base_a, &base_c),
            None,
            "문서 파일이 바뀌면 기록을 버림"
        );
        assert_eq!(layout.rebased(&base_b, &base_b), None, "다른 원본의 기록");
        // 디스크 기록을 옮기지 않았어도(CLI 컴포넌트 쓰기) 문서 파일이 같으면 다음 저장이 그 기록을 씁니다. 바뀌었을 수
        // 있는 문서 밖 의미 파일의 손 편집 판정은 버립니다(ADR-0150 교차 검토 개정).
        let usable = layout.usable_for(&base_b).expect("문서 파일이 같음");
        assert!(usable.describes(&base_b));
        assert_eq!(usable.record, layout.record);
        assert!(usable.equivalent.contains_key("pages/p/v.stellar.yaml"));
        assert!(!usable.equivalent.contains_key("tokens/t.stellar.yaml"));
        assert_eq!(layout.usable_for(&base_a), Some(layout.clone()));
        assert_eq!(layout.usable_for(&base_c), None, "문서 파일이 바뀜");
    }

    #[test]
    fn the_base_after_a_commit_keeps_unwritten_extra_root_document_files() {
        // 첫 문서만 쓴 저장 뒤 base에도 추가 root 문서 파일이 남아야 stamp가 실제 원본과 짝입니다(ADR-0151 결정 1).
        let dir = std::env::temp_dir().join(format!(
            "stellar-commit-extra-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(DESIGN_DIR).join("documents")).unwrap();
        let disk: BTreeMap<String, String> = [
            ("document.stellar.yaml", "old"),
            ("documents.stellar.yaml", "list"),
            ("documents/x/document.stellar.yaml", "x"),
        ]
        .into_iter()
        .map(|(p, t)| (p.to_owned(), t.to_owned()))
        .collect();
        for (path, text) in &disk {
            let target = dir.join(DESIGN_DIR).join(path);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(target, text).unwrap();
        }
        let base = SourceBase::of(&disk);
        let files: BTreeMap<String, String> = [("document.stellar.yaml", "new")]
            .into_iter()
            .map(|(p, t)| (p.to_owned(), t.to_owned()))
            .collect();
        let commit = commit_files(&dir, &base, &files).unwrap();
        let mut now = disk.clone();
        now.insert("document.stellar.yaml".into(), "new".into());
        assert_eq!(commit.base, SourceBase::of(&now));
        assert_eq!(
            commit.base,
            read_source_dir(&dir.join(DESIGN_DIR))
                .map(|files| SourceBase::of(&files))
                .unwrap()
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// View 둘: 첫 View는 root 10 아래 Frame 11·12, 둘째 View는 root 20 아래 Frame 21.
    fn two_view_document() -> DocumentModel {
        use stellar_core_types::order_key::OrderKey;
        use stellar_document::definitions::{DocumentDefinition, PageDefinition, ViewDefinition};
        use stellar_document::frame::FramePayload;
        use stellar_document::records::{NodePayload, NodeRecord};
        let id = |n: u64| StableId::new_v7(4_300_000_000 + n, 0x0123, n);
        let frame = |n: u64, parent: Option<u64>, index: usize| NodeRecord {
            id: id(n),
            parent: parent.map(id),
            order_key: OrderKey::evenly_spaced(2)[index].clone(),
            visible: true,
            locked: false,
            display_name: format!("node {n}"),
            payload: NodePayload::Frame(FramePayload::default()),
        };
        let mut definition = DocumentDefinition::new(id(1), "문서".into());
        let mut page = PageDefinition::new(id(2), "페이지".into());
        page.add_view(ViewDefinition::new(id(3), "첫 화면".into(), id(10)))
            .unwrap();
        page.add_view(ViewDefinition::new(id(4), "둘째 화면".into(), id(20)))
            .unwrap();
        definition.add_page(page).unwrap();
        let mut records = DocumentRecords::new(definition);
        records.nodes.extend([
            frame(10, None, 0),
            frame(20, None, 1),
            frame(11, Some(10), 0),
            frame(12, Some(10), 1),
            frame(21, Some(20), 0),
        ]);
        DocumentModel::from_records(records).unwrap().0
    }

    #[test]
    fn a_record_the_incremental_encoding_rejects_falls_back_to_full_encoding() {
        // 옛 판의 크기 추정처럼 기록이 지금 인코더와 맞지 않아 기준이 있는 인코딩이 거부하면, 기준 없이 다시
        // 인코딩합니다(ADR-0150 결정 3).
        let model = two_view_document();
        let records = model.to_records().unwrap();
        let context = model.context().live(&model);
        let images = BTreeMap::new();
        let full = encode_files(
            &ProjectInput {
                records: &records,
                context: &context,
                library: None,
                images: &images,
            },
            None,
        )
        .unwrap();
        let disk = full.clone().into_rendered().unwrap();
        let base = SourceBase::of(&disk);
        let node = *records
            .nodes
            .iter()
            .find(|node| node.display_name == "node 11")
            .map(|node| &node.id)
            .unwrap();
        let mut record = full.layout.clone();
        record.sizes.insert(node, 2_000_000);
        let layout = SourceLayout {
            digest: base.digest(),
            documents: base.document_digest(),
            equivalent: BTreeMap::new(),
            record,
        };
        let mut next = DocumentModel::from_records(records.clone()).unwrap().0;
        let renamed = records
            .nodes
            .iter()
            .find(|node| node.display_name == "node 12")
            .unwrap()
            .id;
        next.set_display_name(renamed, "바뀐 이름".into()).unwrap();
        let next_records = next.to_records().unwrap();
        let save = DocumentSave {
            records: &next_records,
            context: &context,
            library: None,
            images: &images,
            before: Some(&records),
        };
        let input = ProjectInput {
            records: &next_records,
            context: &context,
            library: None,
            images: &images,
        };
        assert!(
            encode_files(
                &input,
                Some(&EncodeBase {
                    records: &records,
                    layout: &layout.record,
                }),
            )
            .is_err(),
            "기록의 크기 추정으로는 파일 상한을 지킬 수 없음"
        );
        let plan = plan_source_save(
            &base,
            Some(&layout),
            Some(&save),
            None,
            SourceTexts::Memory(&disk),
        )
        .expect("기준 없이 다시 인코딩");
        assert_eq!(plan.writes, 1, "바뀐 View 파일 하나만 씀");
        let expected = encode_files(&input, None).unwrap();
        assert_eq!(plan.layout.record, expected.layout);
    }

    #[test]
    fn same_meaning_accepts_comments_quotes_and_indentation_only() {
        let canonical = "format: stellar-view\nview:\n  id: a\n";
        assert!(same_meaning(
            "pages/p/v.stellar.yaml",
            "# 메모\nformat: \"stellar-view\"\nview:\n    id: 'a'   # 끝 주석\n",
            canonical
        ));
        assert!(!same_meaning(
            "pages/p/v.stellar.yaml",
            "format: stellar-view\nview:\n  id: b\n",
            canonical
        ));
        assert!(!same_meaning("pages/p/v.stellar.yaml", "{{", canonical));
    }

    #[test]
    fn digest_and_changes_cover_added_changed_and_removed_files() {
        let a: BTreeMap<String, String> = [("a.stellar.yaml", "1"), ("b.stellar.yaml", "2")]
            .into_iter()
            .map(|(p, t)| (p.to_owned(), t.to_owned()))
            .collect();
        let mut b = a.clone();
        b.insert("b.stellar.yaml".into(), "3".into());
        b.remove("a.stellar.yaml");
        b.insert("c.stellar.yaml".into(), "4".into());
        let (base_a, base_b) = (SourceBase::of(&a), SourceBase::of(&b));
        assert_eq!(base_a.digest(), SourceBase::of(&a.clone()).digest());
        assert_ne!(base_a.digest(), base_b.digest());
        assert_eq!(
            base_a
                .changed_paths(&base_b)
                .into_iter()
                .collect::<Vec<_>>(),
            ["a.stellar.yaml", "b.stellar.yaml", "c.stellar.yaml"]
        );
        let changes = plan_changes(&base_a, &b);
        assert_eq!(changes.len(), 3);
        assert!(plan_changes(&base_a, &a).is_empty());
        assert!(!base_a.differs_only_in_library(&base_b));
        assert!(!base_a.differs_only_in_library(&base_a));
        let mut c = a.clone();
        c.insert("components/x-0123456789ab.stellar.yaml".into(), "5".into());
        c.insert("tokens/t.stellar.yaml".into(), "6".into());
        assert!(base_a.differs_only_in_library(&SourceBase::of(&c)));
        c.insert("assets/catalog.stellar.yaml".into(), "7".into());
        assert!(!base_a.differs_only_in_library(&SourceBase::of(&c)));
    }
}
