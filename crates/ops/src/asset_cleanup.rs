//! 에셋 정리(ADR-0159 결정 1·5): 참조 없는 이미지 record·에셋 파일의 진단과 명시 정리, 에셋 폴더 줄 끝 보호.
//!
//! | 진입점 | 동작 | 쓰기 |
//! |---|---|---|
//! | [`submit_snapshot`] | `stellar diagnose`·MCP `document.diagnostics`에 `unreferenced-asset`(정보)과 `asset-line-endings`(경고)를 더함 | 없음 |
//! | [`collect`] | `stellar assets gc`: 참조 없는 이미지 record를 catalog에서 빼고, 어떤 record도 가리키지 않는 에셋 파일을 유예 시간 뒤 지움 | catalog 원본·cache·`assets/`(저장 잠금 안) |
//! | [`protect_line_endings`] | `stellar assets attributes`: `.gitattributes` 끝에 `assets/** -text`를 더함 | `.gitattributes` 한 줄 |
//!
//! # 참조 판정
//!
//! 첫 문서, 추가 root 문서(ADR-0131 결정 3), 컴포넌트 정의의 Image node와 View Variant가 더하거나 교체하는 Image
//! node가 가리키는 asset id가 참조입니다. View Variant의 속성 patch가 담은 리소스 참조도 참조로 셉니다(어느 속성인지
//! 가리지 않고 지우지 않는 쪽으로 판정). 살아 있는 content는 남는 이미지 record와 문서가 등록한 글꼴 asset record의 content
//! hash입니다. 같은 content를 여러 record가 공유하면 하나만 남아도 파일을 지우지 않습니다(`assets::gc`). 판정 함수는 하나
//! (`usage_of`)이고 입력을 얻는 방법만 둘입니다.
//!
//! - 정리 명령은 텍스트 원본(Git 원본) 전체를 해석합니다([`usage_from_source`]). 원본 안 symlink는 원본 읽기가 거부하므로
//!   빠진 컴포넌트로 record를 지우지 않습니다.
//! - 진단은 열린 snapshot의 문서 레코드(문서별 진단이 이미 읽은 것, cache 부분 로딩 포함), 컴포넌트 원본, catalog 파일만
//!   읽습니다(원본 전체를 다시 해석하지 않고 문서를 두 번 읽지 않음, ADR-0159 Performance, ADR-0167 결정 4).
//!
//! 어느 쪽이든 하나라도 읽지 못하면 판정하지 않습니다.
//!
//! # 자동 정리를 하지 않는 이유
//!
//! 이미지 node를 지워도 record와 파일은 남깁니다. 앱의 undo history가 지운 node를 되살릴 수 있어야 하기 때문입니다. 정리는
//! 사용자가 부르는 명시 명령뿐이고, 진단은 정보 수준으로 정리할 것이 있음을 알립니다.
//!
//! # 줄 끝 보호 판정
//!
//! `.gitattributes` 문법 전체를 해석하지 않고 Stellar가 쓰는 줄의 상태만 봅니다(merge driver 등록이 `.gitattributes` 줄을
//! 확인하는 방식과 같음). 프로젝트 root `.gitattributes`에 `assets/**` 또는 `/assets/**` 패턴과 `-text` 또는 `binary`를 가진
//! 줄이 있고, 그 뒤 줄에 `text`·`text=…`·`!text` 속성이 없으면 보호된 것으로 봅니다(뒤의 줄이 앞의 줄을 덮음).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use stellar_assets::gc::{
    preview_unreferenced_assets, sweep_unreferenced_assets, AssetGcError, AssetSweepOutcome,
};
use stellar_assets::path::AssetObjectPath;
use stellar_assets::record::AssetRecord;
use stellar_document::component::definition::ComponentLibrary;
use stellar_document::component::variant_override::StructurePatch;
use stellar_document::node_kind::NodeKind;
use stellar_document::record_codec::decode_payload;
use stellar_document::records::{DocumentRecords, NodePayload};
use stellar_integrity::incremental::{origins, IntegrityEngine};
use stellar_integrity::sources;
use stellar_project::cache::{rebuild_from_text, Rebuild};
use stellar_project::document_io::session::{
    commit_files, decode_source_with_extras, read_source, SourceCommitError, SourceFiles,
};
use stellar_project::document_io::source_v4::catalog::{self, CATALOG_PATH};
use stellar_project::document_io::source_v4::project::decode as decode_files;
pub use stellar_project::scaffold::ASSETS_ATTRIBUTE_LINE;
use stellar_storage::gc::scheduler::GcScheduler;
use stellar_storage::hash::ContentHash;
use stellar_storage::source_file;

use crate::core_types::ids::StableId;
use crate::core_types::typed_value::TypedValue;
use crate::lock::{LockError, LockPolicy, SaveLock};
use crate::snapshot::ProjectSnapshot;

/// `.gitattributes` 파일 이름.
pub const ATTRIBUTES_FILE: &str = ".gitattributes";
/// `.gitattributes` 읽기 상한(merge driver 등록과 같음).
const MAX_ATTRIBUTES_BYTES: u64 = 1024 * 1024;

/// 에셋 정리 실패. 실패하면 그 단계 이후는 쓰지 않습니다.
#[derive(Debug)]
pub enum AssetCleanupError {
    /// 프로젝트 경로를 확인할 수 없습니다.
    Path(std::io::ErrorKind),
    /// `stellar.yaml`을 읽을 수 없습니다.
    Manifest(String),
    /// 텍스트 원본이 없습니다(catalog가 원본에만 있으므로 판정할 수 없음).
    NoTextSource,
    /// 텍스트 원본을 읽거나 해석하지 못했습니다.
    Source(String),
    /// 저장 잠금을 잡지 못했습니다.
    Lock(LockError),
    /// 원본이 그 사이 바뀌었습니다(쓰지 않음).
    Changed,
    /// `assets/`를 다룰 수 없습니다(symlink 등, 지우지 않음).
    Gc(AssetGcError),
    /// 파일 입출력 실패.
    Io(std::io::Error),
}

impl fmt::Display for AssetCleanupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AssetCleanupError::Path(kind) => write!(f, "프로젝트 경로 확인 실패: {kind:?}"),
            AssetCleanupError::Manifest(error) => write!(f, "stellar.yaml 오류: {error}"),
            AssetCleanupError::NoTextSource => f.write_str(
                "텍스트 원본(design/document.stellar.yaml)이 없는 프로젝트라 에셋 참조를 판정할 수 없습니다",
            ),
            AssetCleanupError::Source(error) => write!(f, "텍스트 원본 오류: {error}"),
            AssetCleanupError::Lock(error) => write!(f, "{error}"),
            AssetCleanupError::Changed => {
                f.write_str("텍스트 원본이 그 사이 바뀌어 쓰지 않았습니다. 다시 실행하세요")
            }
            AssetCleanupError::Gc(error) => write!(f, "{error}"),
            AssetCleanupError::Io(error) => write!(f, "입출력 실패: {error}"),
        }
    }
}

impl std::error::Error for AssetCleanupError {}

fn source_error(error: impl fmt::Display) -> AssetCleanupError {
    AssetCleanupError::Source(error.to_string())
}

/// 텍스트 원본에서 본 에셋 사용 현황.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetUsage {
    /// catalog의 이미지 record 가운데 어떤 문서·컴포넌트 node도 참조하지 않는 asset id(오름차순).
    pub unreferenced_records: Vec<StableId>,
    /// 참조 없는 record를 뺀 뒤 살아 있는 content hash(남는 이미지 record와 문서가 등록한 글꼴의 asset record).
    pub live_content: BTreeSet<ContentHash>,
}

fn image_refs(
    records: &DocumentRecords,
    out: &mut BTreeSet<StableId>,
) -> Result<(), AssetCleanupError> {
    out.extend(records.nodes.iter().filter_map(|node| match &node.payload {
        NodePayload::Image(image) => Some(image.asset.id()),
        _ => None,
    }));
    for variant in records.view_variants.iter().flat_map(|m| m.variants()) {
        for (_, patch) in variant.overrides.structure_patches() {
            if let StructurePatch::Add { node, .. } | StructurePatch::Replace { node } = patch {
                out.extend(encoded_image_ref(node.kind, &node.payload)?);
            }
        }
        out.extend(
            variant
                .overrides
                .property_patches()
                .filter_map(|(_, value)| match value {
                    TypedValue::ResourceRef(resource) => Some(resource.id()),
                    _ => None,
                }),
        );
    }
    Ok(())
}

/// Image reference of a node stored as payload bytes (component definition, View Variant). Fails if it cannot be decoded.
fn encoded_image_ref(
    kind: NodeKind,
    payload: &[u8],
) -> Result<Option<StableId>, AssetCleanupError> {
    if kind != NodeKind::Image {
        return Ok(None);
    }
    Ok(match decode_payload(kind, payload).map_err(source_error)? {
        NodePayload::Image(image) => Some(image.asset.id()),
        _ => None,
    })
}

fn font_content(
    records: &DocumentRecords,
    out: &mut BTreeSet<ContentHash>,
) -> Result<(), AssetCleanupError> {
    for font in records.definition.text_styles.fonts.values() {
        let record = AssetRecord::decode(&font.asset_record).map_err(source_error)?;
        out.insert(record.content_hash);
    }
    Ok(())
}

/// 문서 레코드·컴포넌트 정의·catalog 이미지 record에서 사용 현황을 만듭니다(판정 한 곳).
fn usage_of(
    documents: &[DocumentRecords],
    components: &ComponentLibrary,
    images: &BTreeMap<StableId, AssetRecord>,
) -> Result<AssetUsage, AssetCleanupError> {
    let mut referenced = BTreeSet::new();
    let mut live = BTreeSet::new();
    for records in documents {
        image_refs(records, &mut referenced)?;
        font_content(records, &mut live)?;
    }
    for entry in components.iter() {
        for node in entry.tree().iter() {
            referenced.extend(encoded_image_ref(node.kind, &node.payload)?);
        }
    }
    let mut unreferenced_records = Vec::new();
    for (id, record) in images {
        if referenced.contains(id) {
            live.insert(record.content_hash);
        } else {
            unreferenced_records.push(*id);
        }
    }
    Ok(AssetUsage {
        unreferenced_records,
        live_content: live,
    })
}

/// 텍스트 원본 파일 집합 전체(첫 문서, 추가 root 문서, 컴포넌트, catalog)를 해석해 사용 현황을 만듭니다. 정리 명령
/// ([`collect`])이 씁니다.
pub fn usage_from_source(files: &SourceFiles) -> Result<AssetUsage, AssetCleanupError> {
    // 원본 해석은 한 번입니다(첫 문서와 추가 root 문서를 함께, ADR-0167 결정 1).
    let (project, extras) = decode_source_with_extras(files).map_err(source_error)?;
    let documents = std::iter::once(&project.document)
        .chain(&extras)
        .map(|document| document.to_records().map_err(source_error))
        .collect::<Result<Vec<_>, _>>()?;
    usage_of(&documents, &project.components, &project.images)
}

/// 열린 snapshot에서 사용 현황을 만듭니다(진단). 원본 전체를 다시 해석하지 않고, 호출자가 읽은 snapshot의 모든 문서
/// 레코드(`documents`), 컴포넌트 원본, catalog 파일만 씁니다. 원본이 없거나 하나라도 읽지 못하면 판정하지 않습니다(`None`).
fn usage_from_snapshot(
    snapshot: &ProjectSnapshot,
    documents: &[DocumentRecords],
) -> Option<AssetUsage> {
    let files = snapshot.source_files()?;
    let images = match files.files.get(CATALOG_PATH) {
        Some(text) => catalog::decode(text).ok()?.images,
        None => BTreeMap::new(),
    };
    let (components, _) = crate::component_source::project_library(snapshot).ok()?;
    usage_of(documents, &components, &images).ok()
}

/// 지울 목록의 경로에서 content hash를 읽습니다(파일 이름 규칙, `assets::path`).
fn content_hash_of(path: &Path) -> Option<ContentHash> {
    let prefix = path.parent()?.file_name()?.to_str()?;
    let name = path.file_name()?.to_str()?;
    AssetObjectPath::parse(prefix, name).map(|(_, hash)| hash)
}

/// `.gitattributes` 한 줄의 (패턴, 속성들). 빈 줄·주석은 `None`.
fn attribute_line(line: &str) -> Option<(&str, Vec<&str>)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let mut tokens = line.split_whitespace();
    let pattern = tokens.next()?;
    Some((pattern, tokens.collect()))
}

/// `.gitattributes` 내용이 `assets/` 아래 파일의 줄 끝 변환을 끄는지(모듈 문서의 판정 규칙).
pub fn attributes_protect_assets(text: &str) -> bool {
    let lines: Vec<(&str, Vec<&str>)> = text.lines().filter_map(attribute_line).collect();
    let Some(last) = lines.iter().rposition(|(pattern, attributes)| {
        matches!(*pattern, "assets/**" | "/assets/**")
            && attributes.iter().any(|a| matches!(*a, "-text" | "binary"))
    }) else {
        return false;
    };
    !lines[last + 1..].iter().any(|(_, attributes)| {
        attributes
            .iter()
            .any(|a| *a == "text" || *a == "!text" || a.starts_with("text="))
    })
}

fn read_attributes(root: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match source_file::read(&root.join(ATTRIBUTES_FILE), MAX_ATTRIBUTES_BYTES) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// 프로젝트 root `.gitattributes`가 에셋 줄 끝 변환을 끄는지. 파일이 없으면 `false`입니다.
pub fn line_endings_protected(root: &Path) -> std::io::Result<bool> {
    Ok(read_attributes(root)?
        .is_some_and(|bytes| attributes_protect_assets(&String::from_utf8_lossy(&bytes))))
}

/// `stellar assets attributes` 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributesReport {
    /// `.gitattributes` 경로.
    pub path: PathBuf,
    /// 줄을 더했는지(이미 보호되어 있으면 `false`).
    pub added: bool,
}

/// `.gitattributes` 끝에 [`ASSETS_ATTRIBUTE_LINE`]을 더합니다. 이미 보호되어 있으면 쓰지 않습니다(멱등). 다른 줄은 읽은
/// bytes 그대로 두고(UTF-8이 아닌 bytes 포함, 판정에만 손실 변환 문자열을 씀), 읽은 뒤 파일이 바뀌었으면 쓰지 않습니다
/// (기대 hash).
pub fn protect_line_endings(root: &Path) -> Result<AttributesReport, AssetCleanupError> {
    if !root.join(stellar_project::root::MANIFEST_FILE).is_file() {
        return Err(AssetCleanupError::Manifest(
            "stellar.yaml이 있는 프로젝트 root가 필요합니다".into(),
        ));
    }
    let path = root.join(ATTRIBUTES_FILE);
    let existing = read_attributes(root).map_err(AssetCleanupError::Io)?;
    let bytes = existing.as_deref().unwrap_or_default();
    if attributes_protect_assets(&String::from_utf8_lossy(bytes)) {
        return Ok(AttributesReport { path, added: false });
    }
    let mut next = bytes.to_vec();
    if !next.is_empty() && !next.ends_with(b"\n") {
        next.push(b'\n');
    }
    next.extend_from_slice(ASSETS_ATTRIBUTE_LINE.as_bytes());
    next.push(b'\n');
    let expected = existing.as_deref().map(ContentHash::compute);
    source_file::write_checked(&path, &next, expected, MAX_ATTRIBUTES_BYTES)
        .map_err(AssetCleanupError::Io)?;
    Ok(AttributesReport { path, added: true })
}

/// 저장 snapshot에서 에셋 진단을 모아 `engine`에 넣습니다(프로젝트 단위). `documents`는 호출자가 읽은 snapshot의 모든 문서
/// 레코드이고(`integrity::diagnose_snapshot`이 문서별 진단에 쓴 것), 하나라도 읽지 못했으면 `None`입니다. 텍스트 원본이
/// 없거나 문서·컴포넌트·catalog를 하나라도 읽지 못하면 참조 없는 에셋 진단을 내지 않습니다(판정할 수 없음, 읽기 오류는
/// 다른 진단이 알림). `.gitattributes`를 읽지 못해도 줄 끝 진단을 내지 않습니다.
pub fn submit_snapshot(
    snapshot: &ProjectSnapshot,
    documents: Option<&[DocumentRecords]>,
    engine: &mut IntegrityEngine,
) {
    if let Ok(protected) = line_endings_protected(snapshot.root()) {
        engine.submit(
            None,
            origins::ASSET_LINE_ENDINGS,
            sources::asset_line_endings(protected),
        );
    }
    let Some(usage) = documents.and_then(|documents| usage_from_snapshot(snapshot, documents))
    else {
        return;
    };
    // 진단은 유예 시간과 무관하게 지금 가리키는 record가 없는 파일을 모두 알립니다(임시 파일 제외).
    let Ok(preview) = preview_unreferenced_assets(
        snapshot.root(),
        &usage.live_content,
        Duration::ZERO,
        SystemTime::now(),
    ) else {
        return;
    };
    let files: Vec<String> = preview
        .deleted
        .iter()
        .filter_map(|path| content_hash_of(path))
        .map(|hash| hash.to_string())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    engine.submit(
        None,
        origins::UNREFERENCED_ASSETS,
        sources::unreferenced_assets(&usage.unreferenced_records, &files),
    );
}

/// 에셋 파일 정리의 기본 유예 시간: 저장 GC 보존 정책(`config/storage-gc.yaml`의 `grace_period_seconds`)과 같습니다.
pub fn default_grace() -> Duration {
    Duration::from_secs(stellar_project::cache::default_retention().grace_period_seconds)
}

/// [`collect`] 선택.
#[derive(Debug, Clone, Copy)]
pub struct GcOptions {
    /// 쓰지 않고 할 일만 보고합니다.
    pub dry_run: bool,
    /// 이보다 최근에 바뀐 에셋 파일은 지우지 않습니다(다른 프로세스에서 가져왔지만 아직 저장하지 않은 파일 보호,
    /// dedup import도 수정 시각을 바꿈).
    pub grace: Duration,
    /// 현재 시각(시험 주입용).
    pub now: SystemTime,
}

/// [`collect`] 결과. 경로는 프로젝트 root 기준입니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetGcReport {
    /// 미리 보기였는지.
    pub dry_run: bool,
    /// catalog에서 뺀(미리 보기면 뺄) 이미지 record.
    pub removed_records: Vec<StableId>,
    /// catalog 원본을 다시 썼는지.
    pub catalog_written: bool,
    /// catalog를 쓴 뒤 cache를 원본에서 다시 만든 결과. 쓰지 않았으면 `None`.
    pub cache: Option<Result<Rebuild, String>>,
    /// 지운(미리 보기면 지울) 에셋 파일.
    pub deleted_files: Vec<PathBuf>,
    /// 지운(미리 보기면 지울) 강제 종료 잔여 임시 파일.
    pub deleted_temp: Vec<PathBuf>,
    /// 살아 있어 둔 파일 수.
    pub kept_live: usize,
    /// 유예 시간 안이라 둔 파일 수.
    pub kept_in_grace: usize,
    /// 에셋 이름 규칙 밖이라 건드리지 않은 항목 수.
    pub ignored: usize,
    /// 지우지 못해 다음 실행으로 넘긴 파일.
    pub carry_over: Vec<PathBuf>,
}

fn relative(root: &Path, paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths
        .into_iter()
        .map(|path| {
            path.strip_prefix(root)
                .map_or(path.clone(), Path::to_path_buf)
        })
        .collect()
}

/// 참조 없는 이미지 record를 catalog에서 빼고, 어떤 record도 가리키지 않는 에셋 파일을 유예 시간 뒤 지웁니다
/// (`stellar assets gc`). 저장 잠금 안에서 원본 → cache → 파일 순서로 합니다. 미리 보기는 아무것도 쓰지 않습니다.
///
/// catalog 원본은 그 파일 하나만 다시 쓰고(기대 hash = 읽은 원본), 쓰기 전에 바뀐 파일 집합 전체를 다시 해석해 남는
/// record가 기대와 같은지 확인합니다. cache 다시 만들기가 실패해도 원본은 이미 맞으므로 결과에 실패를 남기고 파일 정리를
/// 계속합니다(다음 열기가 cache를 원본에서 다시 만듦).
pub fn collect(
    root: &Path,
    lock: &LockPolicy,
    options: GcOptions,
) -> Result<AssetGcReport, AssetCleanupError> {
    let root = std::fs::canonicalize(root).map_err(|e| AssetCleanupError::Path(e.kind()))?;
    let _guard = match lock {
        LockPolicy::Required { dir } => {
            let project = stellar_project::cache::project_id(&root)
                .map_err(|e| AssetCleanupError::Manifest(e.to_string()))?;
            Some(SaveLock::try_acquire(dir, project, &root).map_err(AssetCleanupError::Lock)?)
        }
        LockPolicy::None => None,
    };
    let files = read_source(&root)
        .map_err(source_error)?
        .ok_or(AssetCleanupError::NoTextSource)?;
    let usage = usage_from_source(&files)?;
    let mut report = AssetGcReport {
        dry_run: options.dry_run,
        removed_records: usage.unreferenced_records.clone(),
        catalog_written: false,
        cache: None,
        deleted_files: Vec::new(),
        deleted_temp: Vec::new(),
        kept_live: 0,
        kept_in_grace: 0,
        ignored: 0,
        carry_over: Vec::new(),
    };
    if !options.dry_run && !usage.unreferenced_records.is_empty() {
        write_catalog_without(&root, &files, &usage.unreferenced_records)?;
        report.catalog_written = true;
        report.cache = Some(rebuild_from_text(&root).map_err(|e| format!("{e:?}")));
    }
    let outcome = if options.dry_run {
        preview_unreferenced_assets(&root, &usage.live_content, options.grace, options.now)
    } else {
        // 이 프로세스(CLI)에는 import도 저장도 없으므로 이 프로세스 안의 scheduler는 곧바로 GC를 허락합니다. 저장 잠금은
        // 다른 프로세스의 저장(catalog를 쓰는 동안)만 막습니다. 앱 창에서 가져왔지만 아직 저장하지 않은 이미지의 파일은
        // 유예 시간이 보호합니다. 새로 복사한 파일은 막 기록되었고, 같은 내용을 다시 가져오면(dedup) 재사용한 파일의
        // 수정 시각을 지금으로 바꾸기 때문입니다(`assets::store`, ADR-0159 결정 5). 유예 시간이 0이면 이 보호가 없습니다.
        let scheduler = GcScheduler::new(Duration::ZERO, Instant::now());
        let gc = scheduler
            .try_begin_gc(Instant::now())
            .expect("새 scheduler는 저장 중이 아님");
        sweep_unreferenced_assets(&root, &usage.live_content, options.grace, options.now, &gc)
    }
    .map_err(AssetCleanupError::Gc)?;
    let AssetSweepOutcome {
        deleted,
        deleted_temp,
        kept_live,
        kept_in_grace,
        ignored,
        carry_over,
    } = outcome;
    report.deleted_files = relative(&root, deleted);
    report.deleted_temp = relative(&root, deleted_temp);
    report.kept_live = kept_live;
    report.kept_in_grace = kept_in_grace;
    report.ignored = ignored;
    report.carry_over = relative(&root, carry_over);
    Ok(report)
}

/// catalog 원본에서 `remove`의 이미지 record를 빼고 그 파일 하나만 다시 씁니다.
fn write_catalog_without(
    root: &Path,
    files: &SourceFiles,
    remove: &[StableId],
) -> Result<(), AssetCleanupError> {
    let text = files.files.get(CATALOG_PATH).ok_or_else(|| {
        AssetCleanupError::Source("이미지 record가 있는데 catalog 원본이 없습니다".into())
    })?;
    let mut decoded = catalog::decode(text).map_err(source_error)?;
    for id in remove {
        decoded.images.remove(id);
    }
    let expected: BTreeMap<_, _> = decoded.images.clone();
    let mut next = files.files.clone();
    next.insert(
        CATALOG_PATH.to_owned(),
        catalog::encode(&decoded).map_err(source_error)?,
    );
    // 바뀐 파일 집합 전체가 다시 해석되고 남는 record가 기대와 같아야 씁니다.
    let reread = decode_files(&next).map_err(source_error)?;
    if reread.images != expected {
        return Err(AssetCleanupError::Source(
            "catalog를 다시 읽은 이미지 record가 기대와 다릅니다".into(),
        ));
    }
    match commit_files(root, &files.base, &next) {
        Ok(_) => Ok(()),
        Err(SourceCommitError::Stale { .. }) => Err(AssetCleanupError::Changed),
        Err(error) => Err(source_error(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::core_types::reference::AssetRef;
    use crate::core_types::value::Size2;
    use crate::integrity::diagnostic::DiagnosticKind;
    use crate::integrity::index::DiagnosticFilter;
    use crate::test_support::{large_document, scaffold_project, TempDir};
    use stellar_assets::media_type::MediaType;
    use stellar_document::image::ImagePayload;
    use stellar_document::model::DocumentModel;
    use stellar_project::document_io::session::{commit, SourceBase};
    use stellar_project::document_io::source_v4::project::TextProject;

    /// `assets/`에 content 파일을 쓰고 그 record를 돌려줍니다.
    fn asset(root: &Path, bytes: &[u8]) -> (AssetRecord, PathBuf) {
        let hash = ContentHash::compute(bytes);
        let hex = hash.digest_hex();
        let relative = PathBuf::from(format!("assets/{}/sha256-{hex}.png", &hex[..2]));
        std::fs::create_dir_all(root.join(&relative).parent().unwrap()).unwrap();
        std::fs::write(root.join(&relative), bytes).unwrap();
        let record = AssetRecord::new(
            hash,
            MediaType::new("image/png").unwrap(),
            bytes.len() as u64,
            None,
        );
        (record, relative)
    }

    fn sid(n: u64) -> StableId {
        StableId::new_v7(1_960_000_000_000 + n, 0x0159, n)
    }

    /// 이미지 node 하나가 `used`를 가리키는 문서와, 참조 없는 record `unused`, record 없는 파일 하나를 텍스트 원본으로
    /// 저장합니다(cache는 없음).
    struct Fixture {
        _dir: TempDir,
        root: PathBuf,
        used_file: PathBuf,
        unused_file: PathBuf,
        orphan_file: PathBuf,
    }

    fn fixture(label: &str) -> Fixture {
        let dir = TempDir::new(label);
        let root = dir.path.clone();
        scaffold_project(&root);
        let (used_record, used_file) = asset(&root, b"used image");
        let (unused_record, unused_file) = asset(&root, b"deleted image");
        let (_, orphan_file) = asset(&root, b"orphan file");
        let (used, unused) = (sid(1), sid(2));
        let mut records = large_document(3).to_records().unwrap();
        let leaf = records.nodes.last_mut().unwrap();
        leaf.payload = NodePayload::Image(ImagePayload::new(
            AssetRef::new(used),
            Size2::new(10.0, 10.0).unwrap(),
        ));
        let (document, _) = DocumentModel::from_records(records).unwrap();
        let project = TextProject {
            document,
            components: Default::default(),
            token_sets: Vec::new(),
            images: BTreeMap::from([(used, used_record), (unused, unused_record)]),
        };
        commit(&root, &SourceBase::default(), &project).unwrap();
        Fixture {
            _dir: dir,
            root,
            used_file,
            unused_file,
            orphan_file,
        }
    }

    /// 리뷰 지적: 앱 창이 오래된 참조 없는 파일과 같은 이미지를 다시 가져온 뒤(dedup, 아직 저장 전) 정리 명령이 돌면
    /// 그 파일을 지우면 안 됩니다. dedup import가 수정 시각을 바꾸므로 기본 유예 시간이 보호합니다.
    #[test]
    fn gc_keeps_an_old_orphan_that_an_unsaved_import_just_reused() {
        use stellar_assets::policy::AssetImportPolicy;
        use stellar_assets::store::{AssetStore, ImportOutcome};
        let fx = fixture("asset-gc-dedup");
        let root = &fx.root;
        let old = SystemTime::now() - 2 * default_grace();
        for file in [&fx.used_file, &fx.unused_file, &fx.orphan_file] {
            std::fs::File::options()
                .write(true)
                .open(root.join(file))
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
        // 앱의 가져오기와 같은 store 호출(원본 위치 기록 없음). 텍스트 원본에는 아직 record가 없습니다.
        let outside = TempDir::new("asset-gc-dedup-source");
        let source = outside.path.join("photo.png");
        std::fs::write(&source, b"orphan file").unwrap();
        let policy =
            AssetImportPolicy::from_config_str(include_str!("../../../config/asset-import.yaml"))
                .unwrap();
        let request = policy
            .request(&source, &MediaType::new("image/png").unwrap())
            .unwrap()
            .without_source_metadata();
        let imported = AssetStore::new(root.clone()).import_file(&request).unwrap();
        assert_eq!(imported.outcome, ImportOutcome::Deduplicated);
        assert_eq!(imported.object_path.to_relative_path(), fx.orphan_file);
        let report = collect(
            root,
            &LockPolicy::None,
            GcOptions {
                dry_run: false,
                grace: default_grace(),
                now: SystemTime::now(),
            },
        )
        .unwrap();
        // 지운 이미지의 파일만 지우고, 방금 다시 가져온 파일은 유예 시간 안이라 둡니다.
        assert_eq!(report.deleted_files, vec![fx.unused_file.clone()]);
        assert_eq!(report.kept_in_grace, 1);
        assert!(root.join(&fx.orphan_file).exists());
        assert!(root.join(&fx.used_file).exists());
    }

    /// 추가 root 문서에서만 쓰는 이미지 record와 파일을, cache 없이(clone 직후·CI) 원본에서 연 진단도 정리 명령(원본 전체
    /// 해석)과 같이 참조된 것으로 봅니다. 고치기 전에는 원본에서 연 snapshot이 첫 root 문서만 올려 참조 없는 에셋으로
    /// 잘못 알렸습니다.
    #[test]
    fn an_image_used_only_by_an_extra_root_document_is_referenced_without_a_cache() {
        use stellar_project::document_io::session::{commit_files, SourceLibrary};
        use stellar_project::document_io::source_v4::{documents, project::encode};
        let dir = TempDir::new("asset-gc-extra-root");
        let root = dir.path.clone();
        scaffold_project(&root);
        let (record, file) = asset(&root, b"extra root image");
        let used = sid(30);
        let first = large_document(3);
        let primary = first.document_id();
        let second = {
            let id = |n: u64| StableId::new_v7(1_961_000_000_000 + n, 0x0159, n);
            let mut records =
                stellar_document::context::fixtures::SceneBuilder::new(id(1), id(2), id(3), id(10))
                    .frame(id(11), id(10))
                    .build()
                    .to_records()
                    .unwrap();
            records.nodes.last_mut().unwrap().payload = NodePayload::Image(ImagePayload::new(
                AssetRef::new(used),
                Size2::new(8.0, 8.0).unwrap(),
            ));
            DocumentModel::from_records(records).unwrap().0
        };
        let library = SourceLibrary {
            images: BTreeMap::from([(used, record)]),
            ..SourceLibrary::default()
        };
        let mut files = encode(&library.join(first)).unwrap().files;
        files.extend(documents::encode(primary, &[second]).unwrap());
        commit_files(&root, &SourceBase::default(), &files).unwrap();
        assert!(!root.join(".stellar/cache/chunks").exists(), "cache 없음");

        let snapshot = crate::snapshot::open_snapshot(&root).unwrap();
        assert!(snapshot.reads_from_text());
        assert_eq!(snapshot.documents().len(), 2);
        let found = asset_diagnostics(&root);
        assert!(found.is_empty(), "{found:?}");
        let preview = collect(
            &root,
            &LockPolicy::None,
            GcOptions {
                dry_run: true,
                grace: Duration::ZERO,
                now: later(),
            },
        )
        .unwrap();
        assert!(preview.removed_records.is_empty(), "{preview:?}");
        assert!(!preview.deleted_files.contains(&file), "{preview:?}");
    }

    fn later() -> SystemTime {
        SystemTime::now() + Duration::from_secs(5)
    }

    fn asset_diagnostics(root: &Path) -> Vec<(DiagnosticKind, String, String)> {
        let snapshot = crate::snapshot::open_snapshot(root).unwrap();
        let diagnostics = crate::integrity::diagnose_snapshot(&snapshot);
        let filter = DiagnosticFilter {
            kinds: BTreeSet::from([
                DiagnosticKind::UnreferencedAsset,
                DiagnosticKind::AssetLineEndings,
            ]),
            ..DiagnosticFilter::default()
        };
        diagnostics
            .engine
            .index()
            .page(&filter, None, 100)
            .unwrap()
            .items
            .into_iter()
            .map(|d| (d.kind(), d.code().to_string(), d.key.subject.clone()))
            .collect()
    }
}
