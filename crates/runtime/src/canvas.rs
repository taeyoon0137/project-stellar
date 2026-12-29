//! 활성 View의 고정 Free Frame과 사각형 Shape를 평가한 창별 불변 그리기 목록.

pub mod text;

use std::sync::Arc;

pub use shape::CanvasShapePath;
use stellar_commands::detach::RegistryValues;
use stellar_commands::view_tabs::CanvasViewport;
use stellar_core_types::color::Color;
use stellar_core_types::ids::StableId;
use stellar_core_types::revision::DocumentRevision;
use stellar_core_types::value::Transform2D;
use stellar_document::component::final_values::{apply_scene_values, SceneValueIndex};
use stellar_document::frame::Clipping;
use stellar_document::image::FitMode;
use stellar_document::model::DocumentModel;
use stellar_document::records::NodePayload;
use stellar_ops::node_values::ProjectValues;
use stellar_scene::bounds::Aabb;
use stellar_scene::builder::{FragmentInput, FrameClipInput, NodeInput, SceneBuilder};
use stellar_scene::node::{CornerRadii, RectPrimitive, SceneContent};
use stellar_storage::hash::ContentHash;

use crate::window_session::ProjectWindowSession;

mod component;
mod image;
pub use image::image_placement;
/// 문서 → 증분 scene source 변환 (XI.2.4, XI.2.5, XII.10.30). 변환은 headless 도구와 같이 쓰도록 scene crate에
/// 있습니다(ADR-0116 결정 1).
pub use stellar_scene::document as scene_source;
/// 캔버스 클립보드: 전용 형식과 Text 일반 텍스트 (XII.10.38, ADR-0117).
pub mod clipboard;
/// Frame·Rectangle·Ellipse·Line·Polygon 생성 도구 (XII.10.26, ADR-0117).
pub mod create;
/// 캔버스 편집 성능 replay (XII.10.43, ADR-0117).
pub mod edit_replay;
/// 흐름 컨테이너 안 드래그 (XII.10.24, ADR-0117).
pub mod flow_drag;
/// `position: absolute` 자식의 inset 이동 (XII.10.24, ADR-0125).
pub mod flow_inset;
/// 변형 핸들 hit layer (XII.10.8, ADR-0104).
pub mod handles;
/// 선택 엔진의 hit 입력: 커서 아래 node 목록과 node world 상자 (XII.10.3, XII.10.5).
pub mod hit;
/// ComponentInstance 캔버스 편집: 깊은 선택 윤곽, 공개 Property override, Reset·문맥 동작 (XII.10.34, ADR-0118).
pub mod instance;
/// 키보드만으로 하는 캔버스 편집 경로: 포커스, 키 배정, 화면 가운데 삽입, 핸들 대체 (XII.10.41, ADR-0118).
pub mod keyboard;
/// Frame 레이아웃 그리드 스냅 선·표시와 픽셀 그리드 (XII.10.20, ADR-0117).
pub mod layout_grid;
/// 활성 View layout의 Text 측정·그리기 hook과 컴포넌트 정의 연결 (ADR-0134 결정 1).
pub mod layout_text;
/// 줌·팬 입력을 camera에 연결 (XII.10.37, ADR-0117).
pub mod navigate;
/// 기존 Path의 벡터 편집 모드 (XII.10.29, ADR-0117).
pub mod path_edit;
/// 눈금자 눈금과 가이드 제스처 (XII.10.19, ADR-0117).
pub mod ruler;
/// layout 결과로 그린 활성 View scene source (ADR-0125).
pub mod scene_layout;
/// 캔버스 클릭 선택과 편집 범위 (XII.10.3, ADR-0104).
pub mod select;
/// 영역 선택(마퀴) (XII.10.6, ADR-0104).
pub mod select_area;
/// 한 제스처 한 history (XII.10.40, ADR-0104).
pub mod select_gesture;
/// hover 미리보기 (XII.10.7, ADR-0104).
pub mod select_hover;
/// 깊은 선택과 편집 범위 이동 (XII.10.4, ADR-0104).
pub mod select_navigate;
/// 창별 캔버스 선택 입력 처리 (ADR-0104).
pub mod select_session;
/// select-through와 겹친 레이어 목록 (XII.10.5, ADR-0104).
pub mod select_through;
pub(crate) mod shape;
/// 스냅 엔진: 가이드·그리드·부모·형제·같은 간격·같은 크기·픽셀 후보 (XII.10.15, ADR-0105).
pub mod snap;
/// 캔버스 도구 10종과 도구 상태 기계 (XII.10.1, ADR-0104).
pub mod tool;
/// 캔버스 이동·크기 단위와 핸들 숨김 기준 (XII.10.2, ADR-0104).
pub mod tool_units;
/// 캔버스 변형·정렬 엔진 (XII.10.9~XII.10.16, XII.10.21, XII.10.23, XII.10.44, ADR-0105).
pub mod transform;
/// 스냅·표시 토글과 스냅 일시 해제 수식키 (XII.10.17, ADR-0117).
pub mod view_options;

/// painter 순서의 사각형 하나. parent는 투명한 Fragment를 펼친 뒤의 가장 가까운 Frame입니다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanvasFrame {
    /// Shape Rectangle이면 true입니다. Frame과 같은 사각형 painter를 사용합니다.
    pub rectangle_shape: bool,
    /// 불변 scene의 경로 행으로 그리는 Shape입니다.
    pub path_shape: bool,
    /// 저장한 font/style로 layout한 Text 행.
    pub text_node: bool,
    /// 실제 문서의 ComponentInstance를 표시하는 투영 행입니다.
    pub instance_frame: bool,
    /// PNG asset 참조. 픽셀은 worker에서 검증·디코드합니다.
    pub image_asset: Option<StableId>,
    /// 이미지 상자 안의 CSS object-fit 배치 방식. Image 행에만 있습니다.
    pub image_fit: Option<FitMode>,
    /// 문서 node 식별자.
    pub id: StableId,
    /// 같은 목록의 Frame 부모 index.
    pub parent: Option<u32>,
    /// local → world affine.
    pub world: Transform2D,
    /// local 사각형과 실효 모서리 반경.
    pub geometry: RectPrimitive,
    /// 단색 배경.
    pub background: Option<Color>,
    /// 안쪽 단색 테두리.
    pub border: Option<stellar_document::frame::Border>,
    /// 자식이 이 Frame의 바깥 경계에서 잘리는지.
    pub clip_children: bool,
    /// 조상의 잠금·숨김을 반영한 입력 대상 여부.
    pub hit_target: bool,
}

/// 동일한 문서 revision·View는 카메라·선택·다른 창의 변경 때 그대로 공유합니다.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CanvasScene {
    /// 아래에서 위로 칠하는 Frame·Rectangle·ComponentInstance·Text 목록.
    pub frames: Vec<CanvasFrame>,
    /// Frame 행에는 할당하지 않는 도형별 canonical 경로입니다.
    pub shapes: std::collections::BTreeMap<u32, CanvasShapePath>,
    /// Text 행 번호별 layout 및 glyph path.
    pub text: std::collections::BTreeMap<u32, Arc<text::DocumentText>>,
    /// 해석하지 못한 subtree 수. 그 자손도 잘못된 위치·clip으로 표시하지 않습니다.
    pub skipped: u32,
}

/// 파일 이름과 원본 bytes 전체가 검증된 창별 정의 집합. worker와 장면이 같은 자료를 읽습니다.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CanvasComponentLibrary {
    pub(crate) revision: stellar_ops::revision::ProjectRevision,
    pub(crate) source_hash: ContentHash,
    /// 읽을 때 쓴 symlink 정책. 신뢰를 철회하면 외부 target을 읽은 결과를 버립니다.
    pub(crate) access: stellar_ops::component_source::ExternalAccess,
    pub(crate) definitions: stellar_document::component::definition::ComponentLibrary,
    /// The tokens and the profile that bindings read, from the same read as the definitions.
    pub(crate) values: ProjectValues,
}

impl CanvasComponentLibrary {
    /// Two reads with the same key draw the same scene.
    fn scene_key(&self) -> (ContentHash, ContentHash) {
        (self.source_hash, self.values.hash())
    }
}

/// 게시한 scene의 재사용 조건: 문서 revision, 활성 View, 진행 중 Text 조합(token, 갱신 순번).
type SceneKey = (DocumentRevision, StableId, Option<(u64, u64)>);

/// 컴포넌트 원본 읽기를 시작한 순서. 늦게 끝난 이전 읽기가 새 결과를 덮지 않게 합니다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct LibraryOrder(pub(crate) u64);

/// 창별 캔버스 cache: 글꼴, 저장 Text layout, 게시한 행 목록, 컴포넌트 정의 집합(document thread 전용).
#[derive(Debug)]
pub struct CanvasCache {
    fonts: text::document::FontCache,
    label_metrics: layout_text::LabelMetrics,
    saved_text: text::saved::SavedTextLayouts,
    library_order: LibraryOrder,
    latest: Option<(SceneKey, Arc<CanvasScene>)>,
    pub(crate) library: Option<Arc<CanvasComponentLibrary>>,
}

#[cfg(test)]
impl Default for CanvasCache {
    fn default() -> Self {
        Self::new(text::fonts::FaceLoader::inline())
    }
}

/// 저장본과 같은 문서를 보는 창들이 함께 쓰는 표시 목록(document thread 전용).
///
/// 창 문서의 revision 번호는 창마다 따로 셉니다. 그래서 revision 번호만으로는 두 창의 내용이 같은지 알 수
/// 없습니다. 저장하지 않은 변경이 없는 창의 문서는 loaded generation과 내용이 같습니다(Save Now가 저장한
/// revision과 generation을 함께 갱신). 이 경우 같은 프로젝트·generation·문서·View·컴포넌트 원본 hash면 같은
/// 표시 목록이므로 한 번만 평가해 공유합니다. 편집 중인 창은 자기 목록을 따로 평가합니다.
#[derive(Debug, Default)]
pub(crate) struct SharedScenes(
    std::collections::HashMap<SharedSceneKey, std::sync::Weak<CanvasScene>>,
);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct SharedSceneKey {
    project: std::path::PathBuf,
    manifest: ContentHash,
    document: StableId,
    view: StableId,
    library: Option<(ContentHash, ContentHash)>,
}

impl SharedScenes {
    /// 새 글꼴 face를 읽어 대체 글꼴로 평가한 목록을 더 쓰지 않습니다([`CanvasCache::fonts_loaded`]).
    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    fn get(&self, key: &SharedSceneKey) -> Option<Arc<CanvasScene>> {
        self.0.get(key).and_then(std::sync::Weak::upgrade)
    }

    fn insert(&mut self, key: SharedSceneKey, scene: &Arc<CanvasScene>) {
        // 닫힌 창·지난 generation의 항목은 다른 창이 가리키지 않으면 여기서 정리합니다.
        self.0.retain(|_, scene| scene.strong_count() > 0);
        self.0.insert(key, Arc::downgrade(scene));
    }
}

/// Only a freely placed instance takes its size from its stored lengths. Flow and inset boxes need the computed layout.
pub(crate) fn is_free_instance(model: &DocumentModel, root: StableId, id: StableId) -> bool {
    use stellar_commands::arrange::align::{placement, Placement};
    model
        .style_set()
        .is_ok_and(|set| placement(model, set, root, id) == Placement::Free)
}

/// Whether the canvas can draw a default instance of this component. Uses the same projection as the canvas itself.
pub(crate) fn draws_component(
    entry: &stellar_document::component::definition::ComponentEntry,
) -> bool {
    let reference = entry.definition().reference();
    let mut scene = CanvasScene::default();
    let mut builder = SceneBuilder::new();
    let scope = builder.root_scope();
    component::project(
        &mut scene,
        &mut builder,
        &scope,
        None,
        reference.id(),
        false,
        None,
        None,
        &stellar_document::component::instance::ComponentInstancePayload::new(reference),
        entry,
    )
    .is_some()
        && scene
            .frames
            .first()
            .is_some_and(|row| !row.geometry.rect.size().is_empty())
}

impl CanvasCache {
    /// Offline tools without a document thread or event loop can load fonts
    /// synchronously while retaining the same project trust policy.
    /// Do not use on the UI or document thread.
    pub fn for_offline_layout() -> Self {
        Self::new(text::fonts::FaceLoader::offline())
    }

    pub(crate) fn new(fonts: Arc<text::fonts::FaceLoader>) -> Self {
        Self {
            fonts: text::document::FontCache::new(fonts),
            label_metrics: Default::default(),
            saved_text: Default::default(),
            library_order: LibraryOrder::default(),
            latest: None,
            library: None,
        }
    }

    /// Whether every visible character of a new text has a glyph in the loaded fonts.
    pub(crate) fn can_draw_text(
        &mut self,
        session: &ProjectWindowSession,
        payload: &stellar_document::text::TextPayload,
    ) -> bool {
        let Some(document) = session.document() else {
            return false;
        };
        let styles = &document.model().definition().text_styles;
        self.fonts.sync_registrations(styles);
        let root = session.identity().canonical_target();
        let mut engine = Default::default();
        self.fonts
            .layout_input(root, StableId::NIL, payload, styles, None, &mut engine)
            .is_some_and(|(text, _, _)| {
                !text.glyphs.is_empty() && !text.has_missing_visible_glyph(payload.content())
            })
    }

    /// 새 글꼴 face를 읽었습니다. 대체 글꼴로 만든 layout과 게시한 scene을 버립니다. 버린 scene이 있으면 true입니다.
    pub(crate) fn fonts_loaded(&mut self) -> bool {
        self.label_metrics = Default::default();
        self.saved_text = Default::default();
        self.latest.take().is_some()
    }

    /// `order`에 시작한 읽기 결과로 정의 집합을 바꿉니다. 더 늦게 시작한 읽기가 이미 반영됐으면 버립니다.
    /// 정의나 토큰·profile의 hash가 바뀌었으면 true입니다.
    pub(crate) fn update_library(
        &mut self,
        order: LibraryOrder,
        next: Option<Arc<CanvasComponentLibrary>>,
    ) -> bool {
        if order < self.library_order {
            return false;
        }
        self.library_order = order;
        self.replace_library(next)
    }

    /// A read under the `access` policy failed. The last good library stays, so a half-saved file does not empty the canvas.
    /// A library read under another policy is dropped, because the trust behind it changed. Returns true when dropped.
    pub(crate) fn library_read_failed(
        &mut self,
        order: LibraryOrder,
        access: stellar_ops::component_source::ExternalAccess,
    ) -> bool {
        let same_policy = self.library.as_ref().is_none_or(|v| v.access == access);
        !same_policy && self.update_library(order, None)
    }

    /// 신뢰 철회처럼 진행 중인 읽기와 무관하게 정의 집합을 비웁니다. 외부 target을 읽은 정의를 버리고, 셸이
    /// 다시 요청한 읽기가 외부 target을 읽지 않는 정책으로 정의를 채웁니다. 그 사이 끝나는 읽기는 반영 시점의
    /// 신뢰를 다시 확인합니다.
    pub(crate) fn clear_library(&mut self) -> bool {
        self.replace_library(None)
    }

    fn replace_library(&mut self, next: Option<Arc<CanvasComponentLibrary>>) -> bool {
        let changed =
            self.library.as_ref().map(|v| v.scene_key()) != next.as_ref().map(|v| v.scene_key());
        if changed {
            self.latest = None;
        }
        self.library = next;
        changed
    }

    /// `text`는 진행 중인 IME 조합의 미리보기입니다(ADR-0067 §6). 같은 revision·View·조합이면 scene을 다시 씁니다.
    /// 조합이 없고 저장하지 않은 변경이 없는 창만 같은 저장본을 보는 다른 창과 scene을 공유합니다(`shared`).
    pub(crate) fn current(
        &mut self,
        session: &ProjectWindowSession,
        text: Option<&text::TextPreview>,
        shared: &mut SharedScenes,
    ) -> Option<Arc<CanvasScene>> {
        let view = session.tabs().active_view()?;
        let state = session.document()?;
        let scene_key = (state.revision(), view, text.map(|t| t.key));
        if let Some((previous, scene)) = &self.latest {
            if *previous == scene_key {
                return Some(scene.clone());
            }
        }
        // 조합 미리보기는 그 창에만 있으므로 공유 목록에서 찾거나 넣지 않습니다.
        let key = session
            .loaded_generation()
            .filter(|_| text.is_none() && !session.has_unsaved_changes())
            .map(|loaded| SharedSceneKey {
                project: session.identity().canonical_target().to_path_buf(),
                manifest: loaded.manifest_hash,
                document: state.model().document_id(),
                view,
                library: self.library.as_ref().map(|library| library.scene_key()),
            });
        if let Some(scene) = key.as_ref().and_then(|key| shared.get(key)) {
            self.latest = Some((scene_key, scene.clone()));
            return Some(scene);
        }
        let model = state.model();
        let root = model
            .definition()
            .pages
            .iter()
            .flat_map(|p| &p.views)
            .find(|v| v.id == view)?
            .root_frame;
        self.fonts
            .sync_registrations(&model.definition().text_styles);
        self.saved_text.begin_view(&model.definition().text_styles);
        let library = self.library.as_deref();
        let values = library
            .map(|v| v.values.scene_values(model, Some(&v.definitions), root))
            .unwrap_or_default();
        let scene = Arc::new(CanvasScene::with_library(
            model,
            root,
            library.map(|v| &v.definitions),
            &values,
            Some((
                session.identity().canonical_target(),
                &mut self.fonts,
                &mut self.saved_text,
            )),
            text,
        ));
        self.saved_text.end_view();
        if let Some(key) = key {
            shared.insert(key, &scene);
        }
        self.latest = Some((scene_key, scene.clone()));
        Some(scene)
    }
}

/// 고정 Free Frame payload를 scene 입력으로 바꿉니다. 캔버스 행과 증분 scene source(ADR-0084)가 함께 쓰는 scene
/// crate 함수입니다(ADR-0116 결정 1).
pub(crate) use stellar_scene::document::inputs::frame_input;

impl CanvasScene {
    /// 활성 View의 root Frame(painter 순서 첫 행)을 창의 logical point 안에 배치합니다. 100%보다 키우지 않습니다.
    pub(crate) fn root_viewport(&self, width: f64, height: f64) -> Option<CanvasViewport> {
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return None;
        }
        let root = self.frames.first()?;
        let bounds = Aabb::from_rect(root.geometry.rect).transformed(&root.world)?;
        let w = f64::from(bounds.max_x()) - f64::from(bounds.min_x());
        let h = f64::from(bounds.max_y()) - f64::from(bounds.min_y());
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        // 좁은 창에서도 그릴 공간을 남기고 일반 창에서는 가장자리마다 24pt를 둡니다.
        let margin = 24.0_f64.min(width.min(height) * 0.1);
        let scale = ((width - 2.0 * margin) / w)
            .min((height - 2.0 * margin) / h)
            .min(1.0);
        CanvasViewport::new(
            f64::from(bounds.min_x()) + w / 2.0,
            f64::from(bounds.min_y()) + h / 2.0,
            scale,
        )
        .ok()
    }

    fn push_frame(
        &mut self,
        builder: &mut SceneBuilder,
        parent_scope: &stellar_scene::builder::SceneScope,
        parent: Option<u32>,
        id: StableId,
        frame: &stellar_document::frame::FramePayload,
        locked: bool,
    ) -> Option<(stellar_scene::builder::SceneScope, u32)> {
        let input = frame_input(id, frame, locked)?;
        let clip_children = input.clip == FrameClipInput::Bounds;
        let scope = builder.begin_frame(parent_scope, &input).ok()?;
        let spec = scope.spec();
        let SceneContent::Rect(geometry) = &spec.content else {
            unreachable!("Frame primitive")
        };
        spec.world_transform.inverse()?;
        Aabb::from_rect(geometry.rect).transformed(&spec.world_transform)?;
        let index = self.frames.len() as u32;
        self.frames.push(CanvasFrame {
            rectangle_shape: false,
            path_shape: false,
            instance_frame: false,
            text_node: false,
            image_asset: None,
            image_fit: None,
            id,
            parent,
            world: spec.world_transform,
            geometry: *geometry,
            background: frame.background,
            border: frame.border,
            clip_children,
            hit_target: spec.hit.is_hit_target(),
        });
        Some((scope.scope().clone(), index))
    }

    /// 저장된 Text 또는 조합 미리보기 Text 한 행을 layout해 추가합니다. 실패하면 skipped로 셉니다.
    #[allow(clippy::too_many_arguments)]
    fn push_text(
        &mut self,
        builder: &mut SceneBuilder,
        parent_scope: &stellar_scene::builder::SceneScope,
        parent: Option<u32>,
        model: &DocumentModel,
        id: StableId,
        locked: bool,
        payload: &stellar_document::text::TextPayload,
        modifiers: Option<&stellar_document::modifier::ModifierStack>,
        fonts: &mut Option<(
            &std::path::Path,
            &mut text::document::FontCache,
            &mut text::saved::SavedTextLayouts,
        )>,
    ) {
        let prepared = fonts.as_mut().and_then(|(root, faces, saved)| {
            saved.layout(faces, root, model, id, payload, modifiers)
        });
        let row = prepared.and_then(|(text, size, transform)| {
            let mut node = NodeInput::new(id, transform);
            node.locked = locked;
            let item = builder
                .build_text(
                    &mut parent_scope.clone(),
                    &stellar_scene::builder::TextInput {
                        node,
                        layout: stellar_scene::node::TextLayoutKey::from_bytes(id.to_bytes()),
                        size,
                    },
                )
                .ok()?;
            let world = item.world_transform();
            world.inverse()?;
            let rect =
                stellar_core_types::value::Rect::new(stellar_core_types::value::Vec2::ZERO, size);
            Aabb::from_rect(rect).transformed(&world)?;
            Some((
                CanvasFrame {
                    rectangle_shape: false,
                    path_shape: false,
                    instance_frame: false,
                    text_node: true,
                    image_asset: None,
                    image_fit: None,
                    id,
                    parent,
                    world,
                    geometry: RectPrimitive {
                        rect,
                        radii: CornerRadii::ZERO,
                    },
                    background: Some(text.fill),
                    border: None,
                    clip_children: false,
                    hit_target: item.hit().is_hit_target(),
                },
                text,
            ))
        });
        if let Some((frame, text)) = row {
            self.text.insert(self.frames.len() as u32, text);
            self.frames.push(frame);
        } else {
            self.skipped += 1;
        }
    }

    pub(crate) fn with_library(
        model: &DocumentModel,
        root: StableId,
        library: Option<&stellar_document::component::definition::ComponentLibrary>,
        values: &SceneValueIndex,
        mut fonts: Option<(
            &std::path::Path,
            &mut text::document::FontCache,
            &mut text::saved::SavedTextLayouts,
        )>,
        text: Option<&text::TextPreview>,
    ) -> Self {
        let mut result = Self::default();
        let mut builder = SceneBuilder::new();
        let new_text =
            text.and_then(|t| t.new_in.as_ref().map(|(parent, stack)| (t, *parent, stack)));
        let mut pending = vec![(root, builder.root_scope(), None)];
        while let Some((id, parent_scope, parent)) = pending.pop() {
            if let Some((preview, _, stack)) = new_text.filter(|(t, _, _)| t.node == id) {
                // 확정 전 새 Text는 문서에 없으므로 선택·hit 대상이 아닙니다.
                result.push_text(
                    &mut builder,
                    &parent_scope,
                    parent,
                    model,
                    id,
                    true,
                    &preview.payload,
                    Some(stack),
                    &mut fonts,
                );
                continue;
            }
            let Some(fields) = model.runtime_id(id).and_then(|r| model.columns().get(r)) else {
                continue;
            };
            if !fields.visible {
                continue;
            }
            // The same binding values as exports (ADR-0163). A value that layout reads keeps the stored one.
            let bound = values.node(id).and_then(|values| {
                let mut record = model.record(id)?;
                apply_scene_values(&mut record, Some(values), &RegistryValues);
                Some(record.payload)
            });
            let payload = bound.as_ref().or_else(|| model.payload(id));
            if let Some(NodePayload::Text(stored)) = payload {
                let payload = text
                    .filter(|t| t.node == id && t.new_in.is_none())
                    .map_or(stored, |t| &t.payload);
                result.push_text(
                    &mut builder,
                    &parent_scope,
                    parent,
                    model,
                    id,
                    fields.locked,
                    payload,
                    model.modifier_stack(id),
                    &mut fonts,
                );
                continue;
            }
            if let Some(NodePayload::Shape(shape)) = payload {
                if let Some((frame, path)) = shape::project(
                    model,
                    id,
                    shape,
                    &parent_scope,
                    parent,
                    fields.locked,
                    &mut builder,
                ) {
                    if let Some(path) = path {
                        result.shapes.insert(result.frames.len() as u32, path);
                    }
                    result.frames.push(frame);
                } else {
                    result.skipped += 1;
                }
                continue;
            }
            if let Some(NodePayload::Image(payload)) = payload {
                if let Some(row) = image::project(
                    model,
                    id,
                    payload,
                    &parent_scope,
                    parent,
                    fields.locked,
                    &mut builder,
                ) {
                    result.frames.push(row);
                } else {
                    result.skipped += 1;
                }
                continue;
            }
            if let Some(NodePayload::ComponentInstance(instance)) = payload {
                let start = result.frames.len();
                let entry = library.and_then(|lib| lib.get(instance.component()));
                // The canvas cannot draw Slot content yet, so an instance that replaces it stays out.
                let projected = entry
                    .filter(|_| instance.slot_overrides().next().is_none())
                    .and_then(|entry| {
                        component::project(
                            &mut result,
                            &mut builder,
                            &parent_scope,
                            parent,
                            id,
                            fields.locked,
                            model.modifier_stack(id),
                            model
                                .layout_record(id)
                                .filter(|_| is_free_instance(model, root, id)),
                            instance,
                            entry,
                        )
                    });
                if projected.is_none() {
                    result.frames.truncate(start);
                    result.skipped += 1;
                }
                continue;
            }
            if model.modifier_stack(id).is_some() {
                result.skipped += 1;
                continue;
            }
            let (scope, next_parent) = match payload {
                Some(NodePayload::Fragment(_)) => {
                    let scope = builder.begin_fragment(
                        &parent_scope,
                        &FragmentInput {
                            source: id,
                            visible: true,
                            locked: fields.locked,
                        },
                    );
                    (scope.scope().clone(), parent)
                }
                Some(NodePayload::Frame(frame))
                    if frame.layout_mode.is_none()
                        && !matches!(frame.clipping, Clipping::Path(_)) =>
                {
                    let Some((scope, index)) = result.push_frame(
                        &mut builder,
                        &parent_scope,
                        parent,
                        id,
                        frame,
                        fields.locked,
                    ) else {
                        result.skipped += 1;
                        continue;
                    };
                    (scope, Some(index))
                }
                _ => {
                    result.skipped += 1;
                    continue;
                }
            };
            // 새 Text 미리보기는 부모의 마지막 자식 자리(가장 위)에 그립니다.
            if let Some((preview, _, _)) = new_text.filter(|(_, p, _)| *p == id) {
                pending.push((preview.node, scope.clone(), next_parent));
            }
            pending.extend(
                model
                    .children_in_order(id)
                    .into_iter()
                    .rev()
                    .map(|child| (child, scope.clone(), next_parent)),
            );
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window_session::test_fixtures::{
        identity, sample_document, saved_project_with, sid, window,
    };
    use stellar_core_types::color::ColorSpace;
    use stellar_core_types::order_key::OrderKey;
    use stellar_core_types::value::{Size2, Vec2};
    use stellar_document::fragment::FragmentPayload;
    use stellar_document::frame::{Border, CornerRadius, FramePayload};
    use stellar_document::records::NodeRecord;

    fn frame(w: f32, h: f32, x: f32, y: f32, rgb: [f32; 3]) -> FramePayload {
        FramePayload {
            size: Size2::new(w, h).unwrap(),
            transform: Transform2D::new(1., 0., 0., 1., x, y).unwrap(),
            background: Some(Color::new(ColorSpace::Srgb, rgb[0], rgb[1], rgb[2], 1.).unwrap()),
            ..FramePayload::default()
        }
    }

    #[test]
    fn saved_frames_open_in_window_painter_order() {
        let mut model = sample_document();
        let root = frame(800., 600., 0., 0., [1., 1., 1.]);
        let mut red = frame(80., 60., 10., 12., [1., 0., 0.]);
        red.corner_radius = CornerRadius::new(8., 0., 0., 4.).unwrap();
        red.border =
            Some(Border::new(Color::new(ColorSpace::Srgb, 0., 0., 0., 1.).unwrap(), 2.).unwrap());
        model
            .set_payload(sid(10), NodePayload::Frame(root))
            .unwrap();
        model.set_payload(sid(11), NodePayload::Frame(red)).unwrap();
        model
            .set_payload(
                sid(12),
                NodePayload::Frame(frame(24., 15., 55., 48., [0., 1., 0.])),
            )
            .unwrap();
        let mut outside = frame(40., 40., 1000., 20., [0.; 3]);
        outside.clipping = Clipping::Disabled;
        let mut rotated = frame(34., 18., 0., 0., [1., 1., 0.]);
        rotated.transform = Transform2D::new(0., 1., -1., 0., -850., 90.).unwrap();
        rotated.border =
            Some(Border::new(Color::new(ColorSpace::Srgb, 0., 0., 0., 1.).unwrap(), 2.).unwrap());
        let mut drag_parent = outside.clone();
        drag_parent.transform = Transform2D::new(1., 0., 0., 1., 1200., 20.).unwrap();
        for (n, parent, visible, payload) in [
            (13, 11, true, NodePayload::Fragment(FragmentPayload)),
            (
                14,
                13,
                true,
                NodePayload::Frame(frame(60., 18., 60., 8., [0., 0., 1.])),
            ),
            (
                15,
                10,
                false,
                NodePayload::Frame(frame(120., 80., 0., 0., [0., 0., 0.])),
            ),
            (16, 10, true, NodePayload::Frame(outside)),
            (17, 16, true, NodePayload::Frame(rotated)),
            (18, 10, true, NodePayload::Frame(drag_parent)),
            (
                19,
                18,
                true,
                NodePayload::Frame(frame(25., 20., 10., 120., [0., 1., 1.])),
            ),
            (
                21,
                10,
                true,
                NodePayload::Frame(frame(40., 40., 1000., 20., [0.; 3])),
            ),
            (
                22,
                21,
                true,
                NodePayload::Frame(frame(25., 20., -820., 140., [0., 1., 1.])),
            ),
        ] {
            model
                .insert_node(NodeRecord {
                    id: sid(n),
                    parent: Some(sid(parent)),
                    order_key: OrderKey::from_bytes(vec![n as u8 + 0x40]).unwrap(),
                    visible,
                    locked: false,
                    display_name: format!("n{n}"),
                    payload,
                })
                .unwrap();
        }
        let dir = saved_project_with("visible-frames", &[&model]);
        let mut session = ProjectWindowSession::load(identity(dir.path()), window(1)).unwrap();
        let mut cache = CanvasCache::default();
        let mut shared = SharedScenes::default();
        let scene = cache.current(&session, None, &mut shared).unwrap();
        assert_eq!(scene.skipped, 0);
        assert_eq!(
            scene.frames.iter().map(|r| r.id).collect::<Vec<_>>(),
            [10, 11, 14, 12, 16, 17, 18, 19, 21, 22].map(sid)
        );
        assert_eq!(scene.frames[2].parent, Some(1));
        assert_eq!(
            scene.frames[2].world.apply(Vec2::ZERO).unwrap(),
            Vec2::new(70., 20.).unwrap()
        );
        session.pan(13., -22.).unwrap();
        assert!(Arc::ptr_eq(
            &scene,
            &cache.current(&session, None, &mut shared).unwrap()
        ));
        session.open_view(sid(4)).unwrap();
        assert_eq!(
            cache.current(&session, None, &mut shared).unwrap().frames[0].id,
            sid(20)
        );
    }
}
