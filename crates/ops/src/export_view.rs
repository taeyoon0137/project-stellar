//! 저장 View 이미지 내보내기의 공용 준비: scene 변환 → 입력 고정 → 사전 진단 → 진행 허가 (XXIV.1.4, ADR-0116 결정 5,
//! ADR-0142 결정 1).
//!
//! PNG([`crate::export_png::view`])와 SVG([`crate::export_svg`])가 같은 함수 [`prepare_view`]로 준비합니다. 형식마다 다른
//! 것은 요청 format, 렌더(CPU target·SVG writer)와 저장뿐입니다. 준비 규칙은 한 곳에만 있습니다.
//!
//! # 규칙
//!
//! - **View Variant (ADR-0220)**: a request may name one saved Variant. Its equality terms choose the variables, the other
//!   variables keep their defaults, and every rule that then matches applies. Patches the scene cannot show need
//!   confirmation like any other value. [`preview_node`] reads one element from the same scene without writing a file.
//! - **입력은 저장 generation뿐입니다.** 앱의 미저장 편집·활성 View Variant는 입력이 아닙니다. 텍스트 원본이 있는
//!   프로젝트를 cache 없이(또는 손상·뒤처진 cache 대신) 원본에서 연 snapshot(FromText)은 원본의 문서와 원본 catalog의
//!   이미지 record를 입력으로 씁니다. 같은 원본이면 cache가 있을 때와 같은 결과입니다(ADR-0152 개정).
//! - **scene 변환**: 앱과 같은 [`document_scene_with_values`]입니다(ADR-0116 결정 1). 변환이 넣지 못한 node([`SkipReason`],
//!   예: Text에 사용한 스타일·글꼴을 해석할 수 없음)는 기본 거부([`ViewExportError::SkippedNodes`])이고 `omit_skipped`로 확인합니다.
//! - **노드 최종 값(ADR-0163)**: scene 변환에 프로젝트 기본 Target Profile 환경으로 평가한 Binding 결과와 정의 node 속성
//!   연결을 넘깁니다([`crate::node_values`]). 반영하지 못한 값(연결 없는 인스턴스 override, 평가가 실패한 Binding, layout
//!   입력 값 등)은 그 값 없이 그리고, 확인이 필요한 사전 진단([`ViewExportError::ConfirmationRequired`])으로 냅니다. 같은
//!   이유 code를 캔버스(scene 기록)·web 내보내기·조회가 씁니다.
//! - **사전 진단**: 확인이 필요한 진단(없는 이미지, 검사하지 못한 target profile, 반영하지 못한 값)은 기본 거부
//!   ([`ViewExportError::ConfirmationRequired`])이고 `accept_issues`로 확인합니다. profile key는 기본 Target Profile id이고
//!   (없으면 [`BASE_PROFILE`]), 기본 profile을 내장 registry catalog로 해석합니다. 해석했으면 검사한 profile이고(registry
//!   pin을 앎), 옛 형식 항목만 있거나 pin을 모르면 검사하지 못한 profile로 진단합니다. CPU target·SVG writer가 그리는
//!   요소는 내장 registry 1에서 모든 profile이 지원하므로 요소 capability 진단은 없습니다. 그리는 효과 가운데 registry 표가
//!   profile마다 다르게 정한 drop shadow·layer blur는 그 profile 상태로 진단합니다(예: Android API 27의 layer blur는
//!   Unsupported라 확인 필요, ADR-0163 결정 5).
//! - **이미지**: generation의 asset metadata chunk(원본에서 읽은 snapshot은 원본 catalog의 record)와 asset content
//!   store에서 PNG 내용을 읽습니다(symlink를 따르지 않는 저장소 읽기). PNG가 아닌 이미지는 CPU target·SVG writer 모두 해석하지 못하므로
//!   [`ViewExportError::UnsupportedImage`]로 거부합니다.
//! - **이미지 해석 위치(ADR-0160)**: 준비 단계가 그리는 이미지 asset마다 PNG를 한 번 끝까지 decode해 검사합니다. 위치는
//!   호출자가 넘긴 정책([`crate::parser_isolation`])이고, 기본 진입점은 사용자 설정과 프로젝트 신뢰로 정합니다(신뢰하지
//!   않은 프로젝트는 worker process). 검사 결과는 asset마다 한 번만 만들고 사전 진단·렌더·SVG writer가 같이 씁니다.
//!   - typed 거부(잘린 PNG 등)는 두 정책에서 같고, 이전처럼 읽을 수 없는 이미지(없는 이미지 진단)입니다.
//!   - worker가 결과를 내지 못하면(worker 없음·crash·시간·메모리 상한) [`ViewExportError::Rejected`]이고 파일을 쓰지
//!     않습니다. `accept_issues`로도 넘기지 않고, in-process로 대신 해석하지 않습니다. worker 없음·시간·메모리 상한이면
//!     설정 값에 맞춘 해결 방법을 붙입니다([`worker_failure_hint`]).
//!   - 렌더(CPU target)는 검사를 통과한 같은 bytes를 같은 decoder 상한([`DecodeLimits::default`])으로 앱 안에서 다시
//!     decode합니다. decoder는 결정론적이므로 worker를 통과한 입력은 같은 경로를 같은 결과로 지납니다.
//!   - 검사의 worker 메모리 상한은 그 decoder 상한에서 계산합니다(`check_png_isolated`, ADR-0160 개정). 앱 안 재해석이
//!     decode할 수 있는 입력을 worker 메모리 상한이 먼저 거부하지 않습니다.
//! - **래스터 경계(SVG)**: headless 도구에는 offscreen rasterizer가 없습니다([`NoRasterizer`]). 래스터 경계가 필요한
//!   기능(shadow·blur·Normal이 아닌 blend)은 사전 진단이 형식 차단으로 거부합니다([`ViewExportError::Rejected`]).
//!   CPU target도 그 효과를 그리지 않으므로 근사하지 않습니다(ADR-0142 결정 1).
//! - asset·font revision은 generation 번호(원본에서 읽고 cache generation이 없으면 0)로 고정합니다. 글꼴은 캔버스와 같은 문단 배치에 쓰고 그 결과와 face를 함께 고정합니다.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use crate::core_types::clock::ManualClock;
use crate::core_types::color::Color;
use crate::core_types::reference::AssetRef;
use crate::core_types::revision::DocumentRevision;
use stellar_assets::record::AssetRecord;
use stellar_assets::store::AssetStore;
use stellar_document::component::variant_override::VariantOverrideSet;
use stellar_document::context::overrides::{variant_values, with_overrides};
use stellar_document::context::set::ContextKeys;
use stellar_document::model::DocumentModel;
use stellar_document::view_variant::condition::{Assignment, ConditionTerm};
use stellar_document::view_variant::resolver::{
    resolve_variants, PatchKey, VariantResolution, ViewVariantId,
};
use stellar_export::capture::{
    AssetRevision, CaptureError, EncodedImage, ExportAssetSource, ExportCapture, FontRevision,
    ImageMedia, ResourcePins, SceneSource,
};
use stellar_export::png::DecodeLimits;
use stellar_export::preflight::{
    CapabilityClass, CapabilityCode, CapabilitySubjectRef, ConfirmedExport, ExportPreflight,
    PreflightInput, PreflightRejection, TargetCapabilityFinding, TargetCapabilityReport,
};
use stellar_export::request::{
    ExportBackground, ExportFormat, ExportRequest, ExportScale, ExportSource, OutputPath,
    TargetProfileKey,
};
use stellar_export::svg::NoRasterizer;
mod text;
use stellar_scene::document::{document_scene_with_values, SceneSourceOptions, SkipReason};
use stellar_scene::handle::SnapshotHandle;
use stellar_scene::incremental::IncrementalScene;
use stellar_scene::node::{SceneNode, Visibility};
use stellar_scene::source::SceneKey;
use stellar_scene::SceneResourceRef;
use stellar_storage::chunk::kinds::KIND_ASSET_METADATA;
use stellar_storage::chunk::store::ChunkStore;
use stellar_storage::hash::ContentHash;

use crate::parser_isolation::{worker_failure_hint, ParserIsolation, WorkerDiagnostic};
use stellar_parser_worker::png::{check_png_isolated, PngCheckJob};

use crate::core_types::ids::StableId;
use crate::error::DocumentReadError;
use crate::snapshot::ProjectSnapshot;

/// 프로젝트에 Target Profile이 없을 때의 profile key(profile 없음 = generic 환경).
pub const BASE_PROFILE: &str = "base";

/// asset metadata chunk 하나의 읽기 상한.
const MAX_ASSET_RECORD_BYTES: usize = 64 * 1024;

/// PNG asset 내용 읽기 상한.
const MAX_PNG_ASSET_BYTES: u64 = 32 * 1024 * 1024;

/// 형식과 무관한 저장 View 내보내기 요청.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewExportRequest {
    /// 문서.
    pub document: StableId,
    /// View.
    pub view: StableId,
    /// Saved View Variant to show. `None` exports the base View.
    pub variant: Option<StableId>,
    /// 출력 배율(1 = scene 단위 1 → 1 pixel).
    pub scale: f32,
    /// 배경 CSS 색(없으면 투명).
    pub background: Option<String>,
    /// 출력 경로(절대 경로, 형식의 확장자).
    pub output: PathBuf,
    /// 확인이 필요한 사전 진단을 확인하고 진행합니다.
    pub accept_issues: bool,
    /// 변환이 넣지 못한 node를 빼고 그리는 것을 확인합니다.
    pub omit_skipped: bool,
}

/// 변환이 넣지 못한 node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SkippedNode {
    /// 문서 node(가상 instance node면 그 scene key id).
    pub node: StableId,
    /// 이유.
    pub reason: SkipReason,
}

/// 준비 실패. 형식별 오류([`crate::export_png::view::ViewPngError`], [`crate::export_svg::ViewSvgError`])가 이 값을
/// 그대로 옮깁니다.
#[derive(Debug)]
pub enum ViewExportError {
    /// 저장된 generation도 텍스트 원본도 없습니다.
    Unsaved,
    /// 문서를 읽지 못했습니다.
    Document(DocumentReadError),
    /// 문서에 View가 없습니다.
    UnknownView(StableId),
    /// 요청 값이 잘못되었습니다.
    InvalidRequest(String),
    /// scene을 만들지 못했습니다.
    Scene(String),
    /// 변환이 넣지 못한 node가 있습니다(`omit_skipped`로 확인).
    SkippedNodes(Vec<SkippedNode>),
    /// PNG가 아닌 이미지 asset.
    UnsupportedImage {
        /// asset.
        asset: StableId,
        /// media type.
        media: String,
    },
    /// 내보내기 입력 고정 실패(보이는 내용 없음 등).
    Capture(CaptureError),
    /// 확인이 필요한 사전 진단이 있습니다(`accept_issues`로 확인).
    ConfirmationRequired(Vec<String>),
    /// 진행할 수 없는 사전 진단.
    Rejected(String),
}

impl fmt::Display for ViewExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ViewExportError::Unsaved => f.write_str("저장된 generation이 없습니다"),
            ViewExportError::Document(error) => write!(f, "문서를 읽지 못했습니다: {error}"),
            ViewExportError::UnknownView(view) => write!(f, "문서에 View {view}가 없습니다"),
            ViewExportError::InvalidRequest(message) => f.write_str(message),
            ViewExportError::Scene(message) => write!(f, "scene을 만들지 못했습니다: {message}"),
            ViewExportError::SkippedNodes(nodes) => write!(
                f,
                "그리지 못하는 node {}개가 있습니다(빼고 그리려면 확인이 필요합니다)",
                nodes.len()
            ),
            ViewExportError::UnsupportedImage { asset, media } => write!(
                f,
                "이미지 asset {asset}의 형식 {media}를 내보내기가 해석하지 못합니다"
            ),
            ViewExportError::Capture(error) => {
                write!(f, "내보내기 범위를 정하지 못했습니다: {error}")
            }
            ViewExportError::ConfirmationRequired(issues) => {
                write!(f, "확인이 필요한 사전 진단 {}개가 있습니다", issues.len())
            }
            ViewExportError::Rejected(message) => write!(f, "내보낼 수 없습니다: {message}"),
        }
    }
}

impl std::error::Error for ViewExportError {}

/// 이미지 asset 하나의 검사 결과. `Ok(None)`은 읽을 수 없는 이미지(없음·PNG 아님·typed 거부)입니다.
type CheckedImage = Result<Option<EncodedImage>, WorkerDiagnostic>;

/// 이미지 asset record를 읽는 곳.
enum AssetRecords {
    /// cache generation의 asset metadata chunk(asset id → chunk hash).
    Chunks(BTreeMap<StableId, ContentHash>),
    /// 원본 catalog의 record(원본에서 읽은 snapshot).
    Source(BTreeMap<StableId, AssetRecord>),
}

/// 내보낼 문서의 이미지 asset 내용(record와 asset content store).
pub(crate) struct GenerationAssets {
    root: PathBuf,
    revision: AssetRevision,
    records: AssetRecords,
    /// PNG 해석 위치(ADR-0160).
    parsers: ParserIsolation,
    /// asset마다 한 번 만든 검사 결과(사전 진단·렌더·SVG writer가 같이 씀).
    images: Mutex<BTreeMap<StableId, CheckedImage>>,
}

impl GenerationAssets {
    /// 고정 generation의 asset 내용을 정책에 따라 검사합니다. 같은 asset은 한 번만 검사합니다.
    fn image(&self, asset: StableId) -> CheckedImage {
        if let Some(found) = self
            .images
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&asset)
        {
            return found.clone();
        }
        let checked = self.check_image(asset);
        self.images
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(asset)
            .or_insert(checked)
            .clone()
    }

    fn check_image(&self, asset: StableId) -> CheckedImage {
        let Some(record) = self.record(asset) else {
            return Ok(None);
        };
        if record.media_type.as_str() != ImageMedia::Png.mime() {
            return Ok(None);
        }
        let Ok(Some(bytes)) = AssetStore::new(&self.root).read_content(
            &record.content_hash,
            record.size,
            MAX_PNG_ASSET_BYTES,
        ) else {
            return Ok(None);
        };
        // 렌더가 앱 안에서 다시 decode할 때와 같은 상한입니다(`stellar_export::raster` 이미지 해석).
        let job = PngCheckJob {
            bytes,
            limits: DecodeLimits::default(),
        };
        let Ok(summary) = check_png_isolated(&self.parsers, &job)? else {
            return Ok(None);
        };
        Ok(EncodedImage::new(
            ImageMedia::Png,
            Arc::from(job.bytes),
            summary.width,
            summary.height,
        )
        .ok())
    }

    fn record(&self, asset: StableId) -> Option<AssetRecord> {
        let hash = match &self.records {
            AssetRecords::Chunks(chunks) => chunks.get(&asset)?,
            AssetRecords::Source(records) => return records.get(&asset).cloned(),
        };
        let bytes = ChunkStore::new(&self.root)
            .read_chunk(hash, KIND_ASSET_METADATA)
            .ok()?;
        if bytes.len() > MAX_ASSET_RECORD_BYTES {
            return None;
        }
        AssetRecord::decode(&bytes).ok()
    }
}

impl ExportAssetSource for GenerationAssets {
    fn encoded_image(&self, asset: AssetRef, revision: AssetRevision) -> Option<EncodedImage> {
        if revision != self.revision {
            return None;
        }
        // worker 실패는 준비 단계([`prepare_view`])가 먼저 거부하므로 여기까지 오지 않습니다. 오더라도 쓰지 않습니다.
        self.image(asset.id()).ok().flatten()
    }
}

/// worker 실패를 내보내기 거부 문장으로 바꿉니다. 해결 방법은 설정 값에 맞춥니다([`worker_failure_hint`]).
fn worker_rejection(asset: StableId, diagnostic: &WorkerDiagnostic) -> ViewExportError {
    let hint = worker_failure_hint(&diagnostic.failure)
        .map(|hint| format!(" ({hint})"))
        .unwrap_or_default();
    ViewExportError::Rejected(format!(
        "이미지 asset {asset}를 격리 해석하지 못했습니다: {diagnostic}{hint}"
    ))
}

/// 진행 허가까지 준비한 저장 View.
pub(crate) struct PreparedView {
    /// 진행 허가.
    pub export: ConfirmedExport,
    /// 고정 asset 내용.
    pub assets: Arc<GenerationAssets>,
    pub text: Arc<text::CapturedText>,
    /// 빠진 node(확인함).
    pub skipped: Vec<SkippedNode>,
    /// 확인한 사전 진단(표시 문장). 반영하지 못한 값이 앞에 옵니다.
    pub accepted: Vec<String>,
    /// 적용하지 않은 View Variant patch 수(Variant를 고르지 않으면 0).
    pub unapplied_variant_patches: usize,
}

/// The scene that a saved View shows, before any image format is involved.
struct ViewScene {
    snapshot: SnapshotHandle,
    selected: Option<Arc<SceneNode>>,
    selected_text: Option<(String, usize)>,
    text: text::CapturedText,
    /// Variants that apply, in resolution order.
    matched: Vec<StableId>,
    skipped: Vec<SkippedNode>,
    /// Values that could not be applied.
    issues: Vec<String>,
    unapplied_variant_patches: usize,
}

/// Everything that applies when the variables take the values that `variant` asks for. A more specific rule may win over
/// `variant`, exactly as it does in the View. Two equally specific rules that disagree are refused.
fn resolve_variant(
    model: &DocumentModel,
    view: StableId,
    variant: StableId,
) -> Result<VariantResolution, ViewExportError> {
    let definition = model.view_variants(view);
    let Some((definition, selected)) =
        definition.and_then(|d| Some((d, d.variant(ViewVariantId::new(variant))?)))
    else {
        return Err(ViewExportError::Rejected(format!(
            "View {view}에 Variant {variant}가 없습니다"
        )));
    };
    selected
        .condition
        .validate(definition.variables())
        .map_err(|error| {
            ViewExportError::Rejected(format!(
                "Variant {variant}의 조건이 잘못되었습니다: {error}"
            ))
        })?;
    let mut assignment = Assignment::new();
    for (variable, term) in selected.condition.terms() {
        if let ConditionTerm::Equals(value) = term {
            assignment = assignment.with(variable, value.clone());
        }
    }
    let resolution = resolve_variants(definition.variants(), &assignment, definition.variables());
    if let Some(conflict) = resolution.conflicts.first() {
        let target = match &conflict.key {
            PatchKey::Property(path) => path.root(),
            PatchKey::Structure(node) | PatchKey::Slot(node, _) => *node,
        };
        let rules: Vec<String> = conflict.variants.iter().map(ToString::to_string).collect();
        return Err(ViewExportError::Rejected(format!(
            "node {target}의 같은 항목을 우선순위가 같은 Variant들이 다르게 바꿉니다: {}",
            rules.join(", ")
        )));
    }
    Ok(resolution)
}

/// Resolve the same conditions and Context overrides for preview, export and saved queries.
pub(crate) fn apply_variant(
    model: &mut DocumentModel,
    view: StableId,
    variant: Option<StableId>,
) -> Result<(VariantResolution, VariantOverrideSet), ViewExportError> {
    let resolution = match variant {
        Some(variant) => resolve_variant(model, view, variant)?,
        None => VariantResolution::default(),
    };
    let mut overrides = resolution.effective_overrides();
    // Context values of the Variant reach the elements through their bindings, not as element patches.
    let provided = variant_values(&resolution);
    if !provided.is_empty() {
        let context = with_overrides(
            model.context(),
            &ContextKeys::new(model.context()),
            provided.iter().map(|(path, (_, value))| (path, value)),
        )
        .map_err(|error| ViewExportError::Rejected(error.to_string()))?;
        for path in provided.keys() {
            overrides.remove_property(path);
        }
        model.replace_context(context);
    }
    Ok((resolution, overrides))
}

/// Builds the scene of a saved View, with `variant` applied when one is named.
enum Output<'a> {
    Preview(StableId),
    Export(&'a ParserIsolation),
}

fn view_scene(
    snapshot: &ProjectSnapshot,
    document: StableId,
    view: StableId,
    variant: Option<StableId>,
    profile: Option<&stellar_target_profile::spec::TargetProfile>,
    generation_number: u64,
    output: Output<'_>,
) -> Result<ViewScene, ViewExportError> {
    let mut model = snapshot
        .document_model(document)
        .map_err(ViewExportError::Document)?;
    // 배치는 scene이 쓰는 모델의 활성 세트 거울 하나로 정합니다. 그 세트를 풀지 못하면 다른 세트로 바꾸지 않고
    // 거부합니다. 내장 세트를 고른 프로젝트는 관계없는 사용자 세트 파일이 깨져도 앱 캔버스처럼 그립니다(ADR-0154
    // 결정 2).
    if let Err(error) = model.style_set() {
        return Err(ViewExportError::Rejected(format!(
            "활성 기본값 세트를 풀 수 없습니다({}): {error}",
            error.code()
        )));
    }
    let root = model
        .definition()
        .pages
        .iter()
        .flat_map(|page| &page.views)
        .find(|candidate| candidate.id == view)
        .map(|view| view.root_frame)
        .ok_or(ViewExportError::UnknownView(view))?;
    let (resolution, overrides) = apply_variant(&mut model, view, variant)?;
    // 컴포넌트 원본을 읽지 못하면 instance는 변환이 skip으로 남깁니다(빠진 node 보고).
    let library = crate::component_source::resolved_library(snapshot)
        .ok()
        .map(|(library, _)| library);
    let values =
        crate::node_values::snapshot_values(snapshot, &model, library.as_ref(), root, profile)
            .map_err(ViewExportError::Rejected)?;
    let (inspect, policy) = match output {
        Output::Preview(id) => (
            Some(id),
            crate::parser_isolation::snapshot_parser_isolation(snapshot),
        ),
        Output::Export(parsers) => (None, parsers.clone()),
    };
    let layout = text::Layout::new(snapshot.root(), &model, &policy);
    let mut drawing = text::Drawing::default();
    let (built, unapplied) = {
        let mut text = drawing.hook(&layout, inspect);
        let options = SceneSourceOptions {
            library: library.as_ref(),
            values: values.inputs(),
            variant: variant.map(|_| &overrides),
            text: Some(&mut text),
            text_measure: Some(&layout),
        };
        document_scene_with_values(&model, root, options)
            .map_err(|error| ViewExportError::Scene(format!("{error:?}")))?
    };
    // 반영하지 못한 값만 있는 기록(그린 node)은 빠진 node가 아니라 확인이 필요한 진단입니다(ADR-0163).
    let skipped: Vec<SkippedNode> = built
        .skipped
        .iter()
        .filter(|(_, reason)| !reason.drawn())
        .map(|(key, reason)| SkippedNode {
            node: key.id(),
            reason: *reason,
        })
        .collect();
    let mut issues: Vec<String> = unapplied
        .iter()
        .map(|value| format!("{}: {value}", value.reason.code()))
        .collect();
    issues.extend(values.unreadable_bindings.iter().map(|binding| {
        format!(
            "binding-evaluation-failed: binding {binding}를 읽지 못해 binding 없는 값으로 그립니다"
        )
    }));
    let unapplied_variant_patches = built.unapplied_variant_patches;
    if unapplied_variant_patches > 0 {
        issues.push(format!(
            "variant-patch-unapplied: 선택한 Variant의 변경 {unapplied_variant_patches}개를 반영하지 못해 기본 값으로 그립니다"
        ));
    }
    let selected_text = drawing.selected.take();
    let text = drawing.finish(layout, FontRevision(generation_number), &mut issues);
    let (scene, _) = IncrementalScene::build(
        built.source,
        DocumentRevision(generation_number),
        &ManualClock::new(0),
    )
    .map_err(|error| ViewExportError::Scene(format!("{error:?}")))?;
    Ok(ViewScene {
        text,
        selected_text,
        snapshot: SnapshotHandle::new(scene.snapshot().clone()),
        selected: inspect.and_then(|id| {
            scene
                .projected_node(SceneKey::node(id))
                .filter(|node| node.source() == id)
                .cloned()
        }),
        matched: resolution.matched.iter().map(|id| id.stable_id()).collect(),
        skipped,
        issues,
        unapplied_variant_patches,
    })
}

/// One element as a saved View shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewNode {
    /// Variants that apply, in resolution order.
    pub matched: Vec<StableId>,
    /// Whether the element and all of its ancestors are visible.
    pub visible: bool,
    /// Paint order. A higher number is drawn later.
    pub paint_order: u64,
    /// Resolved content and wrapped line count, only for Text.
    pub text: Option<(String, usize)>,
    /// Left, top, right and bottom of the layout box in View coordinates, before clipping.
    pub bounds: [f32; 4],
    /// Values of the View that could not be applied.
    pub issues: Vec<String>,
    /// Elements of the View that cannot be drawn without the app.
    pub skipped: Vec<SkippedNode>,
}

/// Reads one element from the scene that [`prepare_view`] exports. Writes no file.
pub fn preview_node(
    snapshot: &ProjectSnapshot,
    document: StableId,
    view: StableId,
    node: StableId,
    variant: Option<StableId>,
) -> Result<PreviewNode, ViewExportError> {
    let profile = crate::node_values::project_profile(snapshot)
        .map_err(|issue| ViewExportError::Rejected(issue.to_string()))?;
    let scene = view_scene(
        snapshot,
        document,
        view,
        variant,
        profile.as_ref(),
        0,
        Output::Preview(node),
    )?;
    let Some(current) = scene.selected else {
        if let Some(skipped) = scene.skipped.iter().find(|skipped| skipped.node == node) {
            return Err(ViewExportError::SkippedNodes(vec![*skipped]));
        }
        return Err(ViewExportError::Rejected(format!(
            "View {view}의 화면에 node {node}가 없습니다"
        )));
    };
    let bounds = stellar_scene::bounds::Aabb::from_rect(current.layout_rect())
        .transformed(&current.world_transform())
        .ok_or_else(|| {
            ViewExportError::Rejected(format!("node {node}의 위치를 계산할 수 없습니다"))
        })?;
    Ok(PreviewNode {
        visible: current.hit().visibility == Visibility::Visible,
        paint_order: current.z().0,
        text: scene.selected_text,
        bounds: [
            bounds.min_x(),
            bounds.min_y(),
            bounds.max_x(),
            bounds.max_y(),
        ],
        matched: scene.matched,
        issues: scene.issues,
        skipped: scene.skipped,
    })
}

/// 저장 View를 `format` 내보내기 진행 허가까지 준비합니다(모듈 문서 규칙). 이미지 asset은 `parsers` 위치에서
/// 검사합니다.
pub(crate) fn prepare_view(
    snapshot: &ProjectSnapshot,
    request: &ViewExportRequest,
    format: ExportFormat,
    parsers: &ParserIsolation,
) -> Result<PreparedView, ViewExportError> {
    // 원본에서 읽은 문서는 cache generation(없거나 원본보다 뒤처짐)의 asset chunk를 보지 않습니다(모듈 문서).
    let generation = if snapshot.reads_from_text() {
        None
    } else {
        Some(snapshot.generation().ok_or(ViewExportError::Unsaved)?)
    };
    let generation_number = generation.map_or(0, |generation| generation.manifest().generation);
    let scale = ExportScale::new(request.scale).map_err(|error| {
        ViewExportError::InvalidRequest(format!("배율이 잘못되었습니다: {error}"))
    })?;
    let background = match &request.background {
        None => ExportBackground::Transparent,
        Some(text) => ExportBackground::Solid(parse_background(text)?),
    };
    let output = OutputPath::new(&request.output).map_err(|error| {
        ViewExportError::InvalidRequest(format!("출력 경로가 잘못되었습니다: {error}"))
    })?;
    // 기본 Target Profile(ADR-0163 결정 5): 해석했으면 그 id가 profile key이고 그 환경으로 값을 평가합니다.
    let resolved = crate::node_values::project_profile(snapshot);
    let profile = resolved
        .as_ref()
        .ok()
        .and_then(Option::as_ref)
        .and_then(|profile| TargetProfileKey::new(profile.id.as_str()).ok())
        .unwrap_or_else(|| TargetProfileKey::new(BASE_PROFILE).expect("고정 key"));
    let export_request = ExportRequest::new(
        ExportSource::view(request.view)
            .map_err(|error| ViewExportError::InvalidRequest(error.to_string()))?,
        profile.clone(),
        scale,
        background,
        output,
        format,
    )
    .map_err(|error| ViewExportError::InvalidRequest(error.to_string()))?;

    let ViewScene {
        snapshot: scene,
        text,
        skipped,
        issues: value_issues,
        unapplied_variant_patches,
        ..
    } = view_scene(
        snapshot,
        request.document,
        request.view,
        request.variant,
        resolved.as_ref().ok().and_then(Option::as_ref),
        generation_number,
        Output::Export(parsers),
    )?;
    if !skipped.is_empty() && !request.omit_skipped {
        return Err(ViewExportError::SkippedNodes(skipped));
    }
    let records = match generation {
        Some(generation) => AssetRecords::Chunks(
            generation
                .manifest()
                .chunk_pointers
                .iter()
                .filter(|p| p.kind == KIND_ASSET_METADATA && p.schema_version == 1)
                .map(|p| (p.chunk_id.stable_id(), p.content_hash))
                .collect(),
        ),
        None => AssetRecords::Source(
            snapshot
                .decoded_library()
                .map(|library| library.images.clone())
                .unwrap_or_default(),
        ),
    };
    let assets = GenerationAssets {
        root: snapshot.root().to_path_buf(),
        revision: AssetRevision(generation_number),
        records,
        parsers: parsers.clone(),
        images: Mutex::new(BTreeMap::new()),
    };
    let capture = ExportCapture::new(
        export_request,
        SceneSource {
            view: request.view,
            target_profile: profile.clone(),
            snapshot: scene,
        },
        ResourcePins {
            fonts: FontRevision(generation_number),
            assets: AssetRevision(generation_number),
        },
    )
    .map_err(ViewExportError::Capture)?;
    for resource in capture.resources() {
        if let SceneResourceRef::Image(asset) = resource {
            if let Some(record) = assets.record(asset.id()) {
                if record.media_type.as_str() != ImageMedia::Png.mime() {
                    return Err(ViewExportError::UnsupportedImage {
                        asset: asset.id(),
                        media: record.media_type.as_str().to_string(),
                    });
                }
                if let Err(diagnostic) = assets.image(asset.id()) {
                    return Err(worker_rejection(asset.id(), &diagnostic));
                }
            }
        }
    }
    // 해석한 기본 profile은 registry pin을 아는 검사한 profile입니다. 그리는 요소는 모든 profile이 지원하고, 그리는 효과
    // (drop shadow·layer blur)는 registry 표의 그 profile 상태로 진단합니다(모듈 문서). profile이 없으면 generic 환경이라
    // 진단이 없습니다. 옛 형식 항목만 있거나 pin을 모르면 검사하지 못한 profile입니다.
    let capabilities = match &resolved {
        Ok(None) => TargetCapabilityReport::Validated {
            profile,
            findings: Vec::new(),
        },
        Ok(Some(target)) => match effect_findings(&capture, target) {
            Some(findings) => TargetCapabilityReport::Validated { profile, findings },
            None => TargetCapabilityReport::RegistryUnavailable { profile },
        },
        Err(_) => TargetCapabilityReport::RegistryUnavailable { profile },
    };
    let preflight = ExportPreflight::run(
        capture,
        &PreflightInput {
            capabilities: &capabilities,
            font_fallbacks: &[],
            assets: &assets,
            text: &text,
            rasterizer: &NoRasterizer,
        },
    )
    .map_err(|error| ViewExportError::Rejected(format!("{error:?}")))?;
    let mut accepted = value_issues;
    accepted.extend(preflight.issues().iter().map(ToString::to_string));
    if (preflight.requires_confirmation() || !accepted.is_empty()) && !request.accept_issues {
        return Err(ViewExportError::ConfirmationRequired(accepted));
    }
    let confirmation = preflight
        .requires_confirmation()
        .then(|| preflight.confirm());
    let export = preflight
        .proceed(confirmation.as_ref())
        .map_err(|rejection| ViewExportError::Rejected(rejection_text(&rejection)))?;
    Ok(PreparedView {
        export,
        assets: Arc::new(assets),
        text: Arc::new(text),
        skipped,
        accepted,
        unapplied_variant_patches,
    })
}

/// 그리는 효과의 capability 진단(ADR-0163 결정 5). capture의 node마다 drop shadow·layer blur가 있으면 내장 registry 표에서
/// `profile`의 상태를 읽습니다. Native는 진단이 없고, Approximated·Deprecated는 참고, Unsupported·미등록은 확인이 필요한
/// 진단입니다(preflight 규칙). 순서는 (node, 속성 번호)입니다. pin한 표를 읽지 못하면 `None`(검사하지 못한 profile)입니다.
fn effect_findings(
    capture: &ExportCapture,
    profile: &stellar_target_profile::spec::TargetProfile,
) -> Option<Vec<TargetCapabilityFinding>> {
    use stellar_target_profile::builtin::properties;
    use stellar_target_profile::capability::{
        CapabilityPropertyId, CapabilityStatus, CapabilitySubject,
    };
    let catalog = stellar_target_profile::builtin::catalog().ok()?;
    let table = catalog.get(profile.registry_version)?.capabilities();
    let code = |property: CapabilityPropertyId| match table
        .status(profile, CapabilitySubject::Property(property))
    {
        Some(CapabilityStatus::Native) => None,
        Some(CapabilityStatus::Approximated) => Some(CapabilityCode::Approximated),
        Some(CapabilityStatus::Unsupported) => Some(CapabilityCode::Unsupported),
        Some(CapabilityStatus::Deprecated) => Some(CapabilityCode::Deprecated),
        None => Some(CapabilityCode::NotRegistered),
    };
    let mut findings: BTreeMap<(StableId, u32), TargetCapabilityFinding> = BTreeMap::new();
    for root in capture.roots() {
        let mut stack = vec![&**root.node()];
        while let Some(node) = stack.pop() {
            let paint = node.paint().get();
            let shadow = (!paint.shadows.is_empty()).then_some(properties::DROP_SHADOW);
            let blur = (paint.layer_blur.get() > 0.0).then_some(properties::LAYER_BLUR);
            for property in shadow.into_iter().chain(blur) {
                if let Some(code) = code(property) {
                    findings.insert(
                        (node.source(), property.0),
                        TargetCapabilityFinding {
                            node: node.source(),
                            subject: CapabilitySubjectRef {
                                class: CapabilityClass::Property,
                                raw: property.0,
                            },
                            path: None,
                            code,
                        },
                    );
                }
            }
            stack.extend(node.children().map(|child| &**child));
        }
    }
    Some(findings.into_values().collect())
}

fn rejection_text(rejection: &PreflightRejection) -> String {
    match rejection {
        PreflightRejection::Blocked(blockers) => {
            let mut text = format!("형식 차단 {}개", blockers.len());
            // 어떤 node의 어떤 기능인지 알려야 사용자가 고칠 수 있습니다(SVG 래스터 경계 기능 등).
            for blocker in blockers.iter().take(8) {
                text.push_str(&format!(
                    "; node {}의 {} 기능",
                    blocker.node, blocker.feature
                ));
            }
            text
        }
        PreflightRejection::GlyphsBlocked(blockers) => format!("glyph 차단 {}개", blockers.len()),
        PreflightRejection::ConfirmationRequired(issues) => {
            format!("확인이 필요한 진단 {}개", issues.len())
        }
        PreflightRejection::ConfirmationMismatch => "확인한 진단이 바뀌었습니다".to_string(),
    }
}

fn parse_background(text: &str) -> Result<Color, ViewExportError> {
    stellar_document::css::value::parse_color(text).map_err(|error| {
        ViewExportError::InvalidRequest(format!("배경 색이 잘못되었습니다: {error}"))
    })
}
