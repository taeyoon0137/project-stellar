//! 저장 generation의 지정 View → 고정 Free Frame HTML+CSS. 쓰기·schema 변환 없음.
//!
//! 텍스트 원본이 있는 프로젝트를 cache 없이(또는 손상·뒤처진 cache 대신) 원본에서 연 snapshot(FromText)은 원본의 문서를
//! 내보냅니다. 지원하지 않는 record 판정은 원본을 cache와 같은 방법으로 직렬화한 chunk 종류로 하고
//! ([`ProjectSnapshot::read_chunk_kinds`]), cache generation의 schema 판정은 하지 않습니다(원본은 현재 schema로
//! 해석됨). 그래서 같은 원본이면 cache가 있을 때와 결과가 같습니다(ADR-0152 개정).
//!
//! 노드 최종 값(ADR-0163): 프로젝트 기본 Target Profile 환경으로 평가한 Binding 값을 scene node에, 연결된 Property override를
//! 인스턴스 정의 node에 얹어 냅니다([`crate::node_values`], render와 같은 규칙). 반영하지 못한 값(연결 없는 override, 규칙을
//! 어긴 override, 평가가 실패한 Binding, layout 입력 값, 쓸 수 없는 값)은 그 이유 code의 오류 진단이고 HTML을 내지
//! 않습니다(정의·저장 값으로 조용히 내지 않음). 기본 profile을 해석하지 못하면(옛 형식 항목만 있음, registry pin을 모름)
//! 오류입니다.

use std::collections::BTreeMap;

use stellar_commands::detach::RegistryValues;
use stellar_document::component::definition::ComponentLibrary;
use stellar_document::component::expansion::{ExpandedNodeId, InstanceExpansion, SceneIndex};
use stellar_document::component::final_values::{
    apply_expanded_values, apply_scene_values, expanded_record, instance_unapplied, PropertyLinks,
    UnappliedValue,
};
use stellar_document::component::instance::{
    frame_instance_transform, free_instance_size, placed_frame,
};
use stellar_target_profile::spec::TargetProfile;

use stellar_accessibility::generate::generate;
use stellar_accessibility::snapshot::AccessibilitySnapshot;
use stellar_accessibility::source::{SourceKind, SourceNode, SourceTree};
use stellar_codegen::ir::build_accessibility_ir;
use stellar_codegen::web::{
    aria::{element_id, map_accessibility},
    check::check_document,
    frame::FrameStyle,
};
use stellar_document::frame::{Clipping, FramePayload};
use stellar_document::modifier::ModifierStack;
use stellar_document::records::{NodePayload, NodeRecord};
use stellar_document::shape::{
    evaluate_shape_modifiers, RectangleParams, ShapeGeometry, ShapeModifierError,
};
use stellar_storage::chunk::kinds::KIND_DOCUMENT_MANIFEST;
use stellar_storage::hash::ContentHash;
use stellar_target_profile::capability::ElementKind;
use stellar_target_profile::validate::ViewNode;

use crate::core_types::{
    ids::StableId,
    value::{FiniteF32, Size2, Transform2D, Vec2},
};
use crate::error::DocumentReadError;
use crate::revision::ProjectRevision;
use crate::snapshot::ProjectSnapshot;

/// 정보 손실·미지원 데이터 또는 정적 검사 진단(결정론 순서).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HtmlDiagnostic {
    /// 실패를 일으키는 진단인지.
    pub error: bool,
    /// 진단 대상 node. 선택·이동에 사용합니다.
    pub node: StableId,
    /// 안정 분류.
    pub code: &'static str,
    /// 진단 문맥과 설명. 원본 텍스트·이름은 복사하지 않습니다.
    pub message: String,
}

/// HTML을 만들기 전 입력을 읽거나 찾지 못했습니다.
#[derive(Debug)]
pub enum HtmlError {
    /// 저장된 generation도 텍스트 원본도 없음.
    Unsaved,
    /// 이 도구가 해석하지 않는 generation 스키마.
    UnsupportedSchema(u32),
    /// 문서 로드 실패.
    Document(DocumentReadError),
    /// 그 문서에 요청 View가 없음.
    UnknownView(StableId),
    /// 요청 Frame이 View 안에 없거나 Frame이 아님.
    UnknownFrame(StableId),
}

impl std::fmt::Display for HtmlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsaved => f.write_str("저장된 generation이 없습니다"),
            Self::UnsupportedSchema(version) => write!(
                f,
                "generation schema {version}은 지원하지 않습니다(지원: {})",
                crate::migrate::CURRENT_SCHEMA_VERSION
            ),
            Self::Document(e) => write!(f, "{e}"),
            Self::UnknownView(id) => write!(f, "요청 문서에 View {id}가 없습니다"),
            Self::UnknownFrame(id) => write!(f, "요청 View에 Frame {id}가 없습니다"),
        }
    }
}

impl std::error::Error for HtmlError {}

/// 읽은 범위와 결과. 오류가 하나라도 있으면 부분 HTML도 반환하지 않습니다.
#[derive(Debug, Clone, PartialEq)]
pub struct WebFrameHtml {
    /// 열린 저장 generation.
    pub revision: ProjectRevision,
    /// 독립 원본을 사용한 경우 그 파일 집합의 hash. 문서 generation과 독립적으로 바뀝니다.
    pub component_source_hash: Option<ContentHash>,
    /// 요청 문서.
    pub document: StableId,
    /// 요청 View.
    pub view: StableId,
    /// 선택한 View의 root.
    pub root_frame: StableId,
    /// CSS를 포함한 독립 HTML 문서. script·외부 자원 없음.
    pub html: Option<String>,
    /// 결정론 순서 진단. node 진단에는 StableId를 포함합니다.
    pub diagnostics: Vec<HtmlDiagnostic>,
    /// 출력 형식(`fixed-free-frame-html` 또는 `css-layout-html`, ADR-0089 결정 2).
    pub format: &'static str,
    /// 활성 기본값 세트 이름. 세트를 읽기 전에 실패하면 빈 문자열입니다.
    pub style_defaults: String,
    /// 요소별 layout 계획(DOM 순서). 오류가 있으면 비어 있을 수 있습니다.
    pub styles: Vec<crate::export_css::ElementStyle>,
    /// Web 기반 규칙(특이도 0). 차이가 없으면 빈 문자열입니다.
    pub base_rules: String,
}

impl WebFrameHtml {
    fn note(
        &mut self,
        error: bool,
        code: &'static str,
        node: StableId,
        message: impl std::fmt::Display,
    ) {
        self.diagnostics.push(HtmlDiagnostic {
            error,
            node,
            code,
            message: format!("node {node}: {message}"),
        });
    }

    fn note_source(
        &mut self,
        components: &ComponentFrames,
        error: bool,
        code: &'static str,
        id: StableId,
        message: impl std::fmt::Display,
    ) {
        if let Some((instances, definition_node)) = components.sources.get(&id) {
            self.note(
                error,
                code,
                instances[0],
                format!("정의 node {definition_node}: {message}"),
            );
        } else {
            self.note(error, code, id, message);
        }
    }

    fn failed(&self) -> bool {
        self.diagnostics.iter().any(|d| d.error)
    }

    /// 반영하지 못한 최종 값을 그 이유 code의 오류로 냅니다(ADR-0163).
    fn note_unapplied(&mut self, values: impl IntoIterator<Item = UnappliedValue>) {
        for value in values {
            let node = value.node;
            self.note(true, value.reason.code(), node, &value);
        }
    }
}

/// Native exporters consume the same ordered nodes and styles as the web exporter.
pub(crate) enum ProfileChoice<'a> {
    Project,
    Native(&'a TargetProfile, &'a mut Vec<ViewNode>),
}

/// A frame within a saved View and the optional Variant used for projection.
/// Passing only an optional frame keeps the original base-View behavior.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct FrameSelection {
    /// Root of the selected subtree. Defaults to the View root.
    pub frame: Option<StableId>,
    /// Resolve the conditions of this Variant and all matching rules.
    pub variant: Option<StableId>,
}

impl From<Option<StableId>> for FrameSelection {
    fn from(frame: Option<StableId>) -> Self {
        Self {
            frame,
            variant: None,
        }
    }
}

/// 저장된 문서의 View 하나를 읽습니다. GUI의 미저장 편집·활성 Variant는 입력이 아닙니다.
pub fn export_web_frame(
    snapshot: &ProjectSnapshot,
    document: StableId,
    view: StableId,
) -> Result<WebFrameHtml, HtmlError> {
    export_web_frame_node(snapshot, document, view, None)
}

/// 저장된 View 또는 그 안의 Frame 한 개를 HTML로 투영합니다. 값은 프로젝트 기본 Target Profile 환경으로 평가합니다.
pub fn export_web_frame_node(
    snapshot: &ProjectSnapshot,
    document: StableId,
    view: StableId,
    frame: impl Into<FrameSelection>,
) -> Result<WebFrameHtml, HtmlError> {
    project_frame(snapshot, document, view, frame, ProfileChoice::Project)
}

/// [`export_web_frame_node`]에 값 평가 profile 선택을 더한 것(native 내보내기는 대상 profile을 씀).
pub(crate) fn project_frame(
    snapshot: &ProjectSnapshot,
    document: StableId,
    view: StableId,
    frame: impl Into<FrameSelection>,
    choice: ProfileChoice<'_>,
) -> Result<WebFrameHtml, HtmlError> {
    let FrameSelection { frame, variant } = frame.into();
    // 원본에서 읽은 문서는 cache generation(없거나 원본보다 뒤처짐)의 schema·pointer를 보지 않습니다(모듈 문서).
    let generation = if snapshot.reads_from_text() {
        None
    } else {
        Some(snapshot.generation().ok_or(HtmlError::Unsaved)?)
    };
    if let Some(generation) = generation {
        if generation.manifest().schema_version != crate::migrate::CURRENT_SCHEMA_VERSION {
            return Err(HtmlError::UnsupportedSchema(
                generation.manifest().schema_version,
            ));
        }
    }
    let mut model = snapshot
        .document_model(document)
        .map_err(HtmlError::Document)?;
    let selected = model
        .definition()
        .pages
        .iter()
        .flat_map(|p| &p.views)
        .find(|v| v.id == view)
        .ok_or(HtmlError::UnknownView(view))?;
    let view_root = selected.root_frame;
    let mut ancestors = Vec::new();
    let root = if let Some(frame) = frame {
        let mut current = frame;
        let mut belongs = false;
        loop {
            if current == selected.root_frame {
                belongs = true;
                break;
            }
            let Some(parent) = model.record(current).and_then(|record| record.parent) else {
                break;
            };
            ancestors.push(parent);
            current = parent;
        }
        if !belongs
            || !matches!(
                model.record(frame).map(|record| record.payload),
                Some(NodePayload::Frame(_))
            )
        {
            return Err(HtmlError::UnknownFrame(frame));
        }
        frame
    } else {
        selected.root_frame
    };
    let mut result = WebFrameHtml {
        revision: snapshot.revision(),
        component_source_hash: None,
        document,
        view,
        root_frame: root,
        html: None,
        diagnostics: Vec::new(),
        format: crate::export_css::FORMAT_FIXED,
        style_defaults: String::new(),
        styles: Vec::new(),
        base_rules: String::new(),
    };
    let (resolution, overrides) = match crate::export_view::apply_variant(&mut model, view, variant)
    {
        Ok(resolved) => resolved,
        Err(error) => {
            result.note(true, "invalid-view-variant", root, error);
            return Ok(result);
        }
    };
    for (node, _) in overrides.structure_patches() {
        let key = stellar_document::view_variant::resolver::PatchKey::Structure(node);
        if let Some((rule, _)) = resolution.applied.get(&key) {
            result.note(
                true,
                "unsupported-structure",
                node,
                format!("Variant {rule} cannot change the structure of node {node} in this export"),
            );
        }
    }
    let defaults = match crate::export_css::StyleContext::load(&model) {
        Ok(defaults) => defaults,
        Err(error) => {
            result.note(true, "invalid-style-defaults", root, error);
            return Ok(result);
        }
    };
    result.style_defaults = defaults.active.name().to_string();
    result.note(false, "fixed-free-frame-only", root,
        "저장된 고정 Free Frame·Fragment·Rectangle Shape를 출력합니다. root 캔버스 이동은 생략합니다. 이름에서 Text·control·의미를 추정하지 않으며 선택한 상태를 정적으로 출력하며 실행 중 상태 전환·Motion은 지원하지 않습니다.");
    // 값 평가 환경(ADR-0163 결정 5): 기본 Target Profile을 내장 registry로 해석합니다.
    let profile = match &choice {
        ProfileChoice::Native(profile, _) => Some((*profile).clone()),
        ProfileChoice::Project => match crate::node_values::project_profile(snapshot) {
            Ok(Some(profile)) => {
                result.note(
                    false,
                    "target-profile",
                    root,
                    format!(
                        "기본 Target Profile {}의 환경으로 값을 평가합니다",
                        profile.id.as_str()
                    ),
                );
                Some(profile)
            }
            Ok(None) => None,
            Err(issue) => {
                let code = match issue {
                    crate::node_values::ProfileIssue::LegacyOnly => "unsupported-target-profile",
                    crate::node_values::ProfileIssue::RegistryUnavailable { .. } => {
                        "target-profile-registry-unavailable"
                    }
                };
                result.note(true, code, root, issue);
                None
            }
        },
    };
    // Binding의 Context 읽기와 인스턴스 안 정의 node 연결에 컴포넌트 정의가 필요합니다. 둘 다 없으면 읽지 않습니다.
    let needs_library = model.all_bindings().next().is_some()
        || model.columns().iter_live().any(|handle| {
            model
                .stable_id(handle)
                .and_then(|id| model.payload(id))
                .is_some_and(|payload| matches!(payload, NodePayload::ComponentInstance(_)))
        });
    let sources = needs_library.then(|| crate::component_source::resolved_library(snapshot));
    let mut library = None;
    let mut component_hash = None;
    let mut source_error = None;
    match sources {
        Some(Ok((resolved, files))) => {
            library = Some(resolved);
            component_hash = Some(
                stellar_project::document_io::component_source::source_set_hash(
                    files.into_values(),
                ),
            );
        }
        Some(Err(error)) => source_error = Some(error),
        None => {}
    }
    let values = match crate::node_values::snapshot_values(
        snapshot,
        &model,
        library.as_ref(),
        view_root,
        profile.as_ref(),
    ) {
        Ok(values) => values,
        Err(message) => {
            result.note(true, "binding-evaluation-failed", root, message);
            return Ok(result);
        }
    };
    for binding in &values.unreadable_bindings {
        result.note(
            true,
            "binding-evaluation-failed",
            root,
            format!("binding {binding}를 읽지 못했습니다"),
        );
    }
    let (visibility, scene_values) = crate::node_values::scene_inputs(&overrides, &values.bindings);
    let kinds = match snapshot.read_chunk_kinds() {
        Ok(kinds) => kinds,
        Err(error) => {
            result.note(true, "unsupported-record", root, error);
            return Ok(result);
        }
    };
    for kind in &kinds {
        if !matches!(kind.name, Some("document-manifest" | "view-tree")) {
            result.note(
                true,
                "unsupported-record",
                root,
                format!(
                    "chunk kind {} ({})의 의미·영향 범위를 판정할 수 없습니다",
                    kind.code,
                    kind.name.unwrap_or("unknown")
                ),
            );
        }
    }
    if !generation.is_none_or(|generation| {
        generation.manifest().chunk_pointers.iter().all(|p| {
            matches!(
                (p.kind, p.schema_version),
                (_, 1) | (KIND_DOCUMENT_MANIFEST, 2)
            )
        })
    }) {
        result.note(
            true,
            "unsupported-record-schema",
            root,
            "문서 manifest 1·2와 View/subtree 1을 지원합니다",
        );
    }
    let mut source = matches!(choice, ProfileChoice::Project).then(|| {
        let mut source = SourceTree::new();
        source.push_root(root);
        source
    });
    let mut nodes = Vec::new();
    let mut styles = BTreeMap::new();
    let slots =
        crate::node_values::slot_projection(&model, library.as_ref(), view_root, &overrides);
    for rejected in slots.rejected() {
        result.note(
            true,
            "rejected-slot-change",
            rejected.instance,
            &rejected.reason,
        );
    }
    let index = SceneIndex::projected_model(&model, &slots);
    let mut components = ComponentFrames::default();
    let mut plans = BTreeMap::new();
    let mut inputs_for = |id, result: &mut WebFrameHtml| {
        let Some(library) = library.as_ref() else {
            result.note(
                true,
                "invalid-component-source",
                id,
                source_error.as_ref().map_or_else(
                    || "Missing component library".to_string(),
                    ToString::to_string,
                ),
            );
            return None;
        };
        if let Some(hash) = component_hash.take() {
            match hash {
                Ok(hash) => result.component_source_hash = Some(hash),
                Err(error) => {
                    result.note(true, "invalid-component-source", id, error);
                    return None;
                }
            }
        }

        Some(InstanceInputs {
            model: &model,
            library,
            index: &index,
            links: &values.links,
        })
    };
    // Cropping removes the ancestors' transforms, but cannot reveal hidden content.
    let mut inherited_visibility = true;
    let mut child = root;
    for id in ancestors {
        let mut record = model.record(id).ok_or(HtmlError::UnknownFrame(root))?;
        if let Some(&visible) = visibility.get(&id) {
            record.visible = visible;
        }
        let applied = apply_scene_values(&mut record, scene_values.node(id), &RegistryValues);
        result.note_unapplied(applied.unapplied);
        inherited_visibility &= record.visible;
        if matches!(record.payload, NodePayload::ComponentInstance(_)) {
            let Some(inputs) = inputs_for(id, &mut result) else {
                return Ok(result);
            };
            match inputs.slot_visibility(id, child, &mut result) {
                Ok(visible) => inherited_visibility &= visible,
                Err(reason) => {
                    result.note(true, "unsupported-component-instance", id, reason);
                    return Ok(result);
                }
            }
        }
        child = id;
    }
    let mut stack = vec![(
        root,
        None,
        inherited_visibility,
        Transform2D::identity(),
        None,
    )];
    while let Some((id, parent_border, ancestor_visible, parent_transform, parent_layout)) =
        stack.pop()
    {
        let (mut record, mut children) = if let Some(projected) = components.pending.remove(&id) {
            projected
        } else {
            let Some(record) = model.record(id) else {
                result.note(
                    true,
                    "invalid-view-tree",
                    id,
                    "저장 node를 읽을 수 없습니다",
                );
                continue;
            };
            let children = model.children_in_order(id);
            let mut record = record;
            if let Some(parent) = components.slot_parents.get(&id) {
                record.parent = Some(*parent);
            }
            if let Some(&visible) = visibility.get(&id) {
                record.visible = visible;
            }
            let applied = apply_scene_values(&mut record, scene_values.node(id), &RegistryValues);
            result.note_unapplied(applied.unapplied);
            (record, children)
        };
        let instance = matches!(record.payload, NodePayload::ComponentInstance(_));
        if let NodePayload::ComponentInstance(ref payload) = record.payload {
            let Some(inputs) = inputs_for(id, &mut result) else {
                return Ok(result);
            };
            let Some(position) = frame_instance_transform(model.modifier_stack(id)) else {
                result.note(
                    true,
                    "unsupported-modifier",
                    id,
                    "컴포넌트 인스턴스는 유한한 활성 Transform만 지원합니다",
                );
                continue;
            };
            let definition = payload.component();
            match components.expand(&record, position, &inputs) {
                Ok((projected, unapplied)) => {
                    result.note_unapplied(unapplied);
                    (record, children) = projected;
                }
                Err(reason) => {
                    result.note(
                        true,
                        "unsupported-component-instance",
                        id,
                        format!("정의 {}: {reason}", definition.id()),
                    );
                    return Ok(result);
                }
            }
        }
        let visible = ancestor_visible && record.visible;
        let mut child_border = parent_border;
        let mut child_transform = parent_transform;
        let mut child_layout = parent_layout;
        let rectangle = matches!(
            &record.payload,
            NodePayload::Shape(ShapeGeometry::Rectangle(_))
        );
        let projected = if let NodePayload::Shape(ShapeGeometry::Rectangle(shape)) = &record.payload
        {
            let (tl, tr, br, bl) = shape.effective_corner_radius();
            if [tl, tr, br, bl].iter().any(|radius| *radius > 0.0) {
                result.note(false, "browser-rectangle-curve", id,
                    "둥근 Rectangle의 모서리 안티앨리어싱은 브라우저와 캔버스의 래스터화 방식에 따라 달라질 수 있습니다");
            }
            match rectangle_frame(shape, model.modifier_stack(id)) {
                Ok(frame) => Some(NodePayload::Frame(frame)),
                Err(message) => {
                    result.note(true, "unsupported-modifier", id, message);
                    continue;
                }
            }
        } else {
            None
        };
        if !rectangle && !instance && model.modifier_stack(id).is_some() {
            result.note(
                true,
                "unsupported-modifier",
                id,
                "modifier stack을 CSS로 해석하지 않습니다",
            );
        }
        let supported = match projected.as_ref().unwrap_or(&record.payload) {
            NodePayload::Frame(frame) => {
                if frame.layout_mode.is_some() {
                    result.note_source(
                        &components,
                        true,
                        "unsupported-layout",
                        id,
                        "layout 참조가 없는 고정 Free Frame만 지원합니다",
                    );
                }
                if matches!(frame.clipping, Clipping::Path(_)) {
                    result.note_source(
                        &components,
                        true,
                        "unsupported-clip",
                        id,
                        "Path clipping은 지원하지 않습니다",
                    );
                }
                let (tl, tr, br, bl) = frame.corner_radius.components();
                let border = frame.border.as_ref().map(|b| {
                    (
                        b.color,
                        FiniteF32::new(b.thickness()).expect("validated border"),
                    )
                });
                let style = FrameStyle {
                    size: frame.size,
                    transform: frame.transform,
                    background: frame.background,
                    border,
                    radii: [tl, tr, br, bl].map(|v| FiniteF32::new(v).expect("validated radius")),
                    clip: frame.clipping == Clipping::FrameBounds,
                    visible,
                    parent_border,
                };
                if let Err(message) = style.validate() {
                    result.note_source(&components, true, "unsupported-frame-value", id, message);
                }
                let (a, b, c, d, _, _) = frame.transform.components();
                let local = if id == root {
                    Transform2D::new(a, b, c, d, 0.0, 0.0).expect("validated affine")
                } else {
                    frame.transform
                };
                let world = local.then(&parent_transform);
                let bounded = world.as_ref().is_ok_and(|world| {
                    [
                        (0.0, 0.0),
                        (frame.size.width(), 0.0),
                        (0.0, frame.size.height()),
                        (frame.size.width(), frame.size.height()),
                    ]
                    .iter()
                    .all(|&(x, y)| {
                        world
                            .apply(Vec2::new(x, y).expect("validated size"))
                            .is_ok_and(|p| p.x().abs() <= 1_000_000.0 && p.y().abs() <= 1_000_000.0)
                    })
                });
                if !bounded {
                    result.note_source(
                        &components,
                        true,
                        "unsupported-frame-value",
                        id,
                        "누적 affine 이후 모서리 좌표가 유한한 ±1,000,000px 범위를 넘어갑니다",
                    );
                }
                if (rectangle || instance || components.sources.contains_key(&id))
                    && world.as_ref().is_ok_and(|w| w.inverse().is_none())
                {
                    result.note_source(
                        &components,
                        true,
                        "unsupported-frame-value",
                        id,
                        "Rectangle·배치된 컴포넌트 Frame의 누적 affine은 역변환 가능해야 합니다",
                    );
                }
                if let Ok(world) = world {
                    if !style.size_rounding_fits(&world) {
                        result.note_source(&components, true, "unsupported-frame-value", id,
                            "누적 affine이 CSS 크기의 LayoutUnit 반올림을 화면에서 1/64px보다 크게 확대할 수 있습니다");
                    }
                    child_transform = world;
                }
                if frame
                    .background
                    .into_iter()
                    .chain(frame.border.as_ref().map(|b| b.color))
                    .any(|c| c.alpha() > 0.0 && c.alpha() < 1.0)
                {
                    result.note_source(&components, false, "browser-color-compositing", id, "색공간·straight RGBA 선언은 보존합니다. 브라우저 alpha 합성은 Stellar 선형 합성과 달라 최종 픽셀 동일성은 보장하지 않습니다");
                }
                child_border = Some(border.map_or(FiniteF32::ZERO, |(_, w)| w));
                let layout_record = model.layout_record(id);
                let (plan, notes) = crate::export_css::plan_element(
                    &defaults,
                    id,
                    &record.payload,
                    layout_record,
                    if id == root { None } else { parent_layout },
                    &style,
                );
                for note in notes {
                    result.note_source(&components, note.error, note.code, id, note.message);
                }
                // 펼친 정의 node는 인스턴스 root 아래 모든 단계가 `components.sources`에 있습니다.
                let in_definition = instance || components.sources.contains_key(&id);
                child_layout = Some(if in_definition {
                    // 인스턴스 안쪽(정의 subtree 전체)은 scene처럼 흐름 배치를 열지 않고 정의의 저장 배치로
                    // 냅니다(ADR-0154 결정 3). 손자 이하도 부모 문맥이 흐름 밖입니다.
                    crate::export_css::ParentLayout {
                        context: stellar_commands::arrange::align::FlowParent::Free,
                        ..plan.children
                    }
                } else {
                    plan.children
                });
                plans.insert(id, plan);
                styles.insert(id, style);
                Some(if rectangle {
                    (SourceKind::Graphic, ElementKind::SHAPE)
                } else {
                    (SourceKind::Frame, ElementKind::FRAME)
                })
            }
            NodePayload::Fragment(_) => Some((SourceKind::Fragment, ElementKind::FRAGMENT)),
            other => {
                result.note_source(
                    &components,
                    true,
                    "unsupported-node",
                    id,
                    format!(
                        "{:?}의 시각·텍스트 스타일·의미는 이 출력 범위에서 해석할 수 없습니다",
                        other.kind()
                    ),
                );
                None
            }
        };
        stack.extend(
            children
                .iter()
                .rev()
                .map(|child| (*child, child_border, visible, child_transform, child_layout)),
        );
        if let Some((kind, element)) = supported {
            if let Some(source) = source.as_mut() {
                let mut node = SourceNode::new(id, kind).with_children(children);
                node.hidden = !visible;
                if let Err(e) = source.insert(node) {
                    result.note_source(&components, true, "invalid-view-tree", id, e);
                }
            }
            nodes.push(ViewNode {
                id,
                // 투영 root(View root 또는 `--frame`으로 고른 Frame)는 출력 트리 밖 부모를 갖지 않습니다.
                parent: if id == root { None } else { record.parent },
                element,
                contracts: Vec::new(),
            });
        }
    }
    if result.failed() {
        return Ok(result);
    }
    if let ProfileChoice::Native(_, projected) = choice {
        *projected = nodes;
        result.styles = plans.into_values().collect();
        return Ok(result);
    }
    let source = source.expect("web projection");
    let mapped = (|| {
        let tree = generate(&source).map_err(|e| e.to_string())?;
        let accessibility = AccessibilitySnapshot::from_tree(&tree).map_err(|e| e.to_string())?;
        let ir = build_accessibility_ir(&nodes, &accessibility, &BTreeMap::new())
            .map_err(|e| e.to_string())?;
        Ok::<_, String>(map_accessibility(&ir))
    })();
    let mut mapped = match mapped {
        Ok(mapped) => mapped,
        Err(e) => {
            result.note(true, "web-frame-projection", root, e);
            return Ok(result);
        }
    };
    for note in &mapped.notes {
        result.note(
            true,
            "accessibility-mapping",
            note.node,
            format!("{:?}", note.kind),
        );
    }
    // ADR-0089 결정 2: layout record가 하나도 없고 활성 세트가 출력 구획에서 Web 기본값과 같으면 기존 고정
    // Free Frame 출력 그대로입니다. 그 밖에는 CSS layout 출력입니다.
    let classes: Vec<_> = {
        let ordered: Vec<_> = plans.values().cloned().collect();
        crate::export_css::present_classes(&ordered)
    };
    let layout = plans.values().any(|p| p.has_record)
        || classes.iter().any(|c| defaults.differs_from_web(*c));
    let base = if layout {
        defaults.web_base_rules(&element_id(root), &classes)
    } else {
        Default::default()
    };
    let mut css = String::from("html, body {\n  margin: 0;\n  padding: 0;\n}\n");
    css.push_str(&base.css);
    for index in 0..mapped.document.elements().len() as u32 {
        let id = mapped
            .document
            .element(index)
            .source
            .expect("mapped source");
        let name = components
            .sources
            .get(&id)
            .map(|(instances, node)| {
                instances
                    .iter()
                    .chain([node])
                    .map(|id| element_id(*id))
                    .collect::<Vec<_>>()
                    .join("-")
            })
            .unwrap_or_else(|| element_id(id));
        mapped.document.set_attr(index, "id", &name);
        let mut plan = plans.remove(&id).expect("계획한 요소");
        plan.element = name.clone();
        if layout {
            if base.needs_class {
                mapped.document.set_attr(
                    index,
                    "class",
                    stellar_codegen::web::layout::class_name(plan.class.name()),
                );
            }
            css.push_str(&format!(
                "#{name} {{\n{}{}}}\n",
                crate::export_css::layout_block(&plan),
                styles[&id].paint_declarations(plan.paint_translation)
            ));
        } else {
            css.push_str(&format!("#{name} {{\n{}}}\n", styles[&id].declarations()));
        }
        result.styles.push(plan);
    }
    if layout {
        result.format = crate::export_css::FORMAT_LAYOUT;
        result.base_rules = base.css.clone();
        if let Some(scope) = result
            .diagnostics
            .iter_mut()
            .find(|d| d.code == "fixed-free-frame-only")
        {
            scope.code = "css-layout-scope";
            scope.message = format!("node {root}: 저장된 Frame·Fragment·Rectangle Shape와 layout longhand(명시 값과 활성 기본값 세트 {}의 Web 기본값 차이)를 출력합니다. root 캔버스 이동은 생략합니다. 이름에서 Text·control·의미를 추정하지 않으며 선택한 상태를 정적으로 출력하며 실행 중 상태 전환·Motion은 지원하지 않습니다.", result.style_defaults);
        }
        if result
            .styles
            .iter()
            .any(|s| matches!(s.placement, crate::export_css::Placement::Free))
        {
            result.note(false, "fallback-free-position", root,
                "위치 longhand를 명시하지 않은 Free 자식은 저장 transform 이동을 position: absolute + left·top으로 냅니다(IX.11.9 전 연결 규칙)");
        }
        if result.styles.iter().any(|s| {
            matches!(
                s.placement,
                crate::export_css::Placement::Flow | crate::export_css::Placement::Inset
            )
        }) {
            result.note(false, "layout-browser-measurement", root,
                "흐름·inset 배치는 캔버스와 같은 배치 규칙으로 냅니다. 브라우저의 글꼴·텍스트 측정과 subpixel 반올림 차이로 위치가 조금 다를 수 있습니다");
        }
    }
    for issue in check_document(&mapped.document) {
        result.note(true, "html-accessibility-check", root, format!("{issue:?}"));
    }
    if !result.failed() {
        result.html = Some(format!("<!doctype html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>Stellar View {view}</title>\n<style>\n{css}</style>\n</head>\n<body>\n{}</body>\n</html>\n", mapped.to_html()));
    }
    Ok(result)
}

/// A resolved definition root (it occupies its instance's slot) and its children.
type ProjectedInstance = (NodeRecord, Vec<StableId>);

struct InstanceInputs<'a> {
    model: &'a stellar_document::model::DocumentModel,
    library: &'a ComponentLibrary,
    index: &'a SceneIndex<'a>,
    links: &'a PropertyLinks,
}

impl<'a> InstanceInputs<'a> {
    fn expansion(&self, id: StableId) -> Result<InstanceExpansion<'a>, &'static str> {
        let expansion = InstanceExpansion::new(self.library, self.index, id)
            .map_err(|_| "컴포넌트 원본을 찾을 수 없습니다")?;
        stellar_document::component::slot_override::validate_scene_slot_overrides(
            self.library,
            self.index,
            id,
        )
        .map_err(|_| "컴포넌트 정의나 Slot의 내용을 펼칠 수 없습니다")?;
        Ok(expansion)
    }

    // An owned child has a document parent and a separate chain of
    // virtual parents from its Slot host to the definition root.
    fn slot_visibility(
        &self,
        instance: StableId,
        child: StableId,
        result: &mut WebFrameHtml,
    ) -> Result<bool, &'static str> {
        let expansion = self.expansion(instance)?;
        let mut path = ExpandedNodeId::Owned(child);
        let mut visible = true;
        const INVALID: &str = "Cannot resolve the Slot host or its ancestors";
        while let Some(parent) = expansion.parent(&path).map_err(|_| INVALID)? {
            let node = expansion.node(&parent).map_err(|_| INVALID)?;
            let mut record =
                expanded_record(&node, node.payload_value().ok_or(INVALID)?.into_owned());
            let applied = apply_expanded_values(
                &expansion,
                &parent,
                &mut record,
                self.links,
                None,
                &RegistryValues,
            );
            result.note_unapplied(applied.unapplied);
            visible &= record.visible;
            path = parent;
        }
        Ok(visible)
    }
}

/// Virtual elements need local IR keys. Owned Slot content keeps its real scene IDs.
/// Keep the complete chain for HTML IDs, including repeated nested definitions.
#[derive(Default)]
struct ComponentFrames {
    pending: BTreeMap<StableId, ProjectedInstance>,
    sources: BTreeMap<StableId, (Vec<StableId>, StableId)>,
    slot_parents: BTreeMap<StableId, StableId>,
    expanded_frames: usize,
}

impl ComponentFrames {
    fn virtual_key(
        &mut self,
        model: &stellar_document::model::DocumentModel,
        instances: &[StableId],
        source: StableId,
    ) -> Result<StableId, &'static str> {
        let path: Vec<_> = instances
            .iter()
            .chain([&source])
            .flat_map(|id| id.to_bytes())
            .collect();
        let key = StableId::from_bytes(
            ContentHash::compute(&path).digest()[..16]
                .try_into()
                .expect("16 bytes"),
        );
        if model.runtime_id(key).is_some() || self.sources.contains_key(&key) {
            return Err("내보내기 내부 node 키가 중복됩니다");
        }
        self.sources.insert(key, (instances.to_vec(), source));
        Ok(key)
    }

    fn expand(
        &mut self,
        instance: &NodeRecord,
        position: Transform2D,
        inputs: &InstanceInputs<'_>,
    ) -> Result<(ProjectedInstance, Vec<UnappliedValue>), &'static str> {
        const MAX_INSTANCE_FRAMES: usize = 16_384;
        const LIMIT: &str = "펼친 컴포넌트 Frame 상한 16384개를 초과합니다";
        const INVALID: &str = "컴포넌트 정의나 Slot의 내용을 펼칠 수 없습니다";
        const UNPLACED: &str = "고정 Free Frame을 배치할 수 없습니다";
        let expansion = inputs.expansion(instance.id)?;
        let entry = expansion.entry();
        let payload = expansion.payload();
        let mut unapplied =
            instance_unapplied(entry, instance.id, payload, inputs.links, instance.id);
        let mut stack = vec![(
            expansion.root(),
            instance.id,
            instance.parent,
            Some(position),
            instance.visible,
            0,
        )];
        while let Some((path, id, parent, placement, visible, depth)) = stack.pop() {
            if depth > 256 {
                return Err("컴포넌트의 펼침 깊이가 256단계를 초과합니다");
            }
            self.expanded_frames += 1;
            if self.expanded_frames > MAX_INSTANCE_FRAMES {
                return Err(LIMIT);
            }
            let node = expansion.node(&path).map_err(|_| INVALID)?;
            let payload = node.payload_value().ok_or(INVALID)?.into_owned();
            let mut record = expanded_record(&node, payload);
            let applied = apply_expanded_values(
                &expansion,
                &path,
                &mut record,
                inputs.links,
                None,
                &RegistryValues,
            );
            unapplied.extend(applied.unapplied);
            record.id = id;
            record.parent = parent;
            record.visible &= visible;
            let children = expansion.children(&path).map_err(|_| INVALID)?;
            if self.expanded_frames + stack.len() + children.len() > MAX_INSTANCE_FRAMES {
                return Err(LIMIT);
            }
            match record.payload {
                NodePayload::Frame(frame) => {
                    let mut frame = placed_frame(frame, placement).ok_or(UNPLACED)?;
                    if id == instance.id {
                        let [width, height] = free_instance_size(inputs.model.layout_record(id));
                        const SIZE: &str = "컴포넌트 크기는 px 또는 auto만 지원합니다";
                        frame.size = Size2::new(
                            width.map_err(|_| SIZE)?.unwrap_or(frame.size.width()),
                            height.map_err(|_| SIZE)?.unwrap_or(frame.size.height()),
                        )
                        .map_err(|_| SIZE)?;
                    }
                    record.payload = NodePayload::Frame(frame);
                }
                NodePayload::ComponentInstance(_) => {
                    // Just like the outer instance, present the single definition root in its place.
                    let [nested_root] = children.try_into().map_err(|_| INVALID)?;
                    stack.push((
                        nested_root,
                        id,
                        parent,
                        Some(Transform2D::identity()),
                        record.visible,
                        depth + 1,
                    ));
                    continue;
                }
                NodePayload::Fragment(_) if placement.is_none() => {}
                _ => return Err(UNPLACED),
            }
            let mut ordered = Vec::with_capacity(children.len());
            for child in children {
                let key = match &child {
                    ExpandedNodeId::Owned(owned) => {
                        // The document traversal evaluates the Slot subtree (including bindings, modifiers
                        // and any further instances). Only its parent changes in the projection.
                        expansion.node(&child).map_err(|_| INVALID)?;
                        if self.slot_parents.insert(*owned, id).is_some() {
                            return Err(INVALID);
                        }
                        *owned
                    }
                    ExpandedNodeId::Virtual { instances, source } => {
                        let key = self.virtual_key(inputs.model, instances, *source)?;
                        stack.push((child, key, Some(id), None, true, depth + 1));
                        key
                    }
                };
                ordered.push(key);
            }
            self.pending.insert(id, (record, ordered));
        }
        Ok((self.pending.remove(&instance.id).ok_or(INVALID)?, unapplied))
    }
}

// modifier 평가 규칙은 캔버스와 공유하는 `evaluate_shape_modifiers` 한 곳에 있습니다. 웹 출력은 그 결과 중
// Stroke(path 가운데 정렬 선)를 CSS border로 같게 낼 수 없어 거부합니다.
// Shape는 컨테이너가 아니지만 기존 CSS 값 검증·formatter 입력을 재사용합니다.
fn rectangle_frame(
    shape: &RectangleParams,
    stack: Option<&ModifierStack>,
) -> Result<FramePayload, &'static str> {
    let style = evaluate_shape_modifiers(stack).map_err(|error| match error {
        ShapeModifierError::NonFiniteTransform => "Rectangle affine 합성이 비유한합니다",
        ShapeModifierError::UnsupportedOrder | ShapeModifierError::InvalidStroke => {
            "Rectangle은 활성 Transform 0개 이상 → Fill 최대 1개 → Stroke 최대 1개 순서만 평가합니다"
        }
    })?;
    if style.stroke.is_some() {
        return Err("웹 출력은 Rectangle Stroke를 지원하지 않습니다");
    }
    Ok(FramePayload {
        size: shape.size,
        transform: style.transform,
        background: style.fill,
        corner_radius: shape.corner_radius,
        clipping: Clipping::Disabled,
        ..FramePayload::default()
    })
}
