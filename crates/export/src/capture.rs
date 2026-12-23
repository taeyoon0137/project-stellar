//! 내보내기 입력 고정 (XX.1.2).
//!
//! 내보내기는 시작 시점의 입력을 [`ExportCapture`]로 고정하고, 이후 단계(SVG 변환, PNG 래스터)는
//! capture만 읽습니다. 그래서 내보내기가 도는 동안 document가 편집되어도 결과에 섞이지 않습니다.
//!
//! - **scene**: [`SnapshotHandle`](`Arc<SceneSnapshot>`)을 붙잡습니다. snapshot은 불변이고, document
//!   thread가 편집하면 새 snapshot을 만들 뿐 이 snapshot을 바꾸지 않습니다(XI.1.4·XI.1.5). handle이
//!   살아 있는 동안 snapshot은 회수되지 않습니다.
//! - **font·asset revision**: [`ResourcePins`]로 capture 시점의 font catalog·asset store revision을
//!   고정합니다. asset 내용은 [`ExportCapture::encoded_image`]가 **고정 revision**으로만 조회하므로,
//!   host가 그 뒤 asset을 교체해도 내보내기는 이전 내용을 씁니다.
//! - **범위**: [`ExportSource`]를 snapshot에서 해석해 내보낼 최상위 node([`ExportRoot`])를 paint
//!   순서로 고정합니다. selection은 선택 node의 subtree이며, 선택 node의 조상이 건 clip·합성 효과는
//!   포함하지 않습니다([`ExportRoot::base_clip_depth`]).
//! - **영역**: 보이는 node의 world 그리기 영역(stroke·shadow·blur 포함, scene bounds XI.3.1)을
//!   내보내기 범위 안의 clip으로 자른 합집합입니다. 숨긴 node([`Visibility::Hidden`])와 그 subtree는
//!   제외합니다(scene builder 규칙상 숨긴 node의 자손도 숨김입니다).
//!
//! capture는 scene이 요청과 같은 View·TargetProfile에서 만든 것인지([`SceneSource`]) 확인합니다.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use stellar_core_types::ids::StableId;
use stellar_core_types::reference::AssetRef;
use stellar_core_types::revision::{DocumentRevision, SceneRevision};
use stellar_scene::bounds::Aabb;
use stellar_scene::handle::SnapshotHandle;
use stellar_scene::node::{SceneNode, SceneResourceRef, TextLayoutKey, Visibility};
use stellar_scene::snapshot::SceneSemanticHash;
use stellar_scene::visibility::clip_shape_world_bounds;
use stellar_scene::SceneSnapshot;

use crate::request::{ExportRequest, ExportSource, TargetProfileKey};
use crate::text::{
    ExportTextSource, GlyphOutline, GlyphOutlineError, GlyphOutlineKey, TextGlyphLayout,
};

/// font catalog revision(host가 발급하는 단조 번호).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FontRevision(
    /// revision 번호.
    pub u64,
);

/// asset store revision(host가 발급하는 단조 번호).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AssetRevision(
    /// revision 번호.
    pub u64,
);

/// capture 시점에 고정한 resource revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ResourcePins {
    /// font catalog revision(텍스트 outline 변환이 사용).
    pub fonts: FontRevision,
    /// asset store revision(이미지 내용 조회가 사용).
    pub assets: AssetRevision,
}

/// host가 넘기는 scene: 어느 View·TargetProfile에서 만든 snapshot인지 함께 밝힙니다.
#[derive(Debug, Clone)]
pub struct SceneSource {
    /// snapshot을 만든 ViewDefinition.
    pub view: StableId,
    /// snapshot을 평가한 target profile.
    pub target_profile: TargetProfileKey,
    /// snapshot.
    pub snapshot: SnapshotHandle,
}

/// 내보낼 최상위 node.
#[derive(Debug, Clone)]
pub struct ExportRoot {
    node: Arc<SceneNode>,
    base_clip_depth: usize,
}

impl ExportRoot {
    /// node(subtree 전체를 내보냅니다).
    pub fn node(&self) -> &Arc<SceneNode> {
        &self.node
    }

    /// 내보내기 범위 밖(선택 node의 조상)이 건 clip 개수. clip stack의 바깥쪽 이만큼은 적용하지
    /// 않습니다. View 전체 내보내기는 0입니다.
    pub const fn base_clip_depth(&self) -> usize {
        self.base_clip_depth
    }
}

/// capture 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureError {
    /// scene이 다른 View에서 만들어졌습니다.
    ViewMismatch {
        /// 요청 View.
        requested: StableId,
        /// scene View.
        scene: StableId,
    },
    /// scene이 다른 target profile로 평가되었습니다.
    ProfileMismatch {
        /// 요청 profile.
        requested: TargetProfileKey,
        /// scene profile.
        scene: TargetProfileKey,
    },
    /// 선택 node가 scene에 없습니다(정렬 순서상 첫 번째).
    SelectionNotInScene {
        /// 없는 node.
        id: StableId,
    },
    /// 보이는 내용이 없거나 영역의 넓이가 0입니다.
    NothingVisible,
    /// node world 영역 계산이 유한 범위를 넘었습니다.
    NonFiniteBounds {
        /// 문제 node.
        node: StableId,
    },
}

impl fmt::Display for CaptureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CaptureError::ViewMismatch { requested, scene } => {
                write!(f, "요청 View {requested}와 scene View {scene}가 다릅니다")
            }
            CaptureError::ProfileMismatch { requested, scene } => write!(
                f,
                "요청 target profile {requested}와 scene target profile {scene}가 다릅니다"
            ),
            CaptureError::SelectionNotInScene { id } => {
                write!(f, "선택 node {id}가 scene에 없습니다")
            }
            CaptureError::NothingVisible => f.write_str("내보낼 보이는 내용이 없습니다"),
            CaptureError::NonFiniteBounds { node } => {
                write!(f, "node {node}의 영역이 유한 범위를 넘었습니다")
            }
        }
    }
}

impl std::error::Error for CaptureError {}

/// 이미지 encoded 형식(SVG data URI에 넣을 수 있는 형식).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageMedia {
    /// PNG.
    Png,
    /// JPEG.
    Jpeg,
    /// GIF.
    Gif,
    /// WebP.
    Webp,
}

impl ImageMedia {
    /// MIME type.
    pub const fn mime(self) -> &'static str {
        match self {
            ImageMedia::Png => "image/png",
            ImageMedia::Jpeg => "image/jpeg",
            ImageMedia::Gif => "image/gif",
            ImageMedia::Webp => "image/webp",
        }
    }
}

/// encoded image 생성 오류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncodedImageError {
    /// bytes가 비어 있습니다.
    Empty,
    /// pixel 크기가 0입니다.
    ZeroSize,
}

impl fmt::Display for EncodedImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            EncodedImageError::Empty => "이미지 bytes가 비어 있습니다",
            EncodedImageError::ZeroSize => "이미지 pixel 크기가 0입니다",
        })
    }
}

impl std::error::Error for EncodedImageError {}

/// 고정 revision의 asset 내용(encoded bytes와 원본 pixel 크기).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedImage {
    media: ImageMedia,
    bytes: Arc<[u8]>,
    pixel_width: u32,
    pixel_height: u32,
}

impl EncodedImage {
    /// 비어 있지 않은 bytes와 0이 아닌 pixel 크기로 만듭니다. bytes 내용은 검사하지 않습니다.
    pub fn new(
        media: ImageMedia,
        bytes: Arc<[u8]>,
        pixel_width: u32,
        pixel_height: u32,
    ) -> Result<EncodedImage, EncodedImageError> {
        if bytes.is_empty() {
            return Err(EncodedImageError::Empty);
        }
        if pixel_width == 0 || pixel_height == 0 {
            return Err(EncodedImageError::ZeroSize);
        }
        Ok(EncodedImage {
            media,
            bytes,
            pixel_width,
            pixel_height,
        })
    }

    /// 형식.
    pub const fn media(&self) -> ImageMedia {
        self.media
    }

    /// encoded bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// 원본 pixel 너비.
    pub const fn pixel_width(&self) -> u32 {
        self.pixel_width
    }

    /// 원본 pixel 높이.
    pub const fn pixel_height(&self) -> u32 {
        self.pixel_height
    }
}

/// asset 내용 조회. host(asset store)가 구현합니다.
///
/// `revision`은 capture가 고정한 값이며, 구현은 그 revision의 내용을 돌려주거나 없으면 `None`을
/// 돌려줘야 합니다(현재 revision으로 대체하지 않습니다).
pub trait ExportAssetSource {
    /// `revision` 시점의 `asset` 내용.
    fn encoded_image(&self, asset: AssetRef, revision: AssetRevision) -> Option<EncodedImage>;
}

/// 고정된 내보내기 입력.
#[derive(Debug, Clone)]
pub struct ExportCapture {
    request: ExportRequest,
    snapshot: SnapshotHandle,
    pins: ResourcePins,
    roots: Vec<ExportRoot>,
    resources: BTreeSet<SceneResourceRef>,
    bounds: Aabb,
    visible_nodes: u64,
    content_hash: SceneSemanticHash,
}

impl ExportCapture {
    /// 요청을 `scene`에서 해석해 입력을 고정합니다.
    ///
    /// scene의 View·target profile이 요청과 다르거나, 선택 node가 scene에 없거나, 보이는 내용이
    /// 없으면 거부합니다. tree 순회는 명시적 stack을 써서 깊이와 무관하게 호출 stack을 쓰지 않습니다.
    pub fn new(
        request: ExportRequest,
        scene: SceneSource,
        pins: ResourcePins,
    ) -> Result<ExportCapture, CaptureError> {
        let requested_view = request.source().view_id();
        if scene.view != requested_view {
            return Err(CaptureError::ViewMismatch {
                requested: requested_view,
                scene: scene.view,
            });
        }
        if &scene.target_profile != request.target_profile() {
            return Err(CaptureError::ProfileMismatch {
                requested: request.target_profile().clone(),
                scene: scene.target_profile,
            });
        }
        let snapshot = scene.snapshot;
        let roots = match request.source() {
            ExportSource::View { .. } => snapshot
                .roots()
                .map(|node| ExportRoot {
                    node: Arc::clone(node),
                    base_clip_depth: 0,
                })
                .collect(),
            ExportSource::Selection { nodes, .. } => resolve_selection(&snapshot, nodes)?,
        };
        let mut resources = BTreeSet::new();
        let mut bounds: Option<Aabb> = None;
        let mut visible_nodes = 0u64;
        for root in &roots {
            let mut stack: Vec<&SceneNode> = vec![&root.node];
            while let Some(node) = stack.pop() {
                if node.hit().visibility == Visibility::Hidden {
                    continue;
                }
                visible_nodes += 1;
                if let Some(resource) = node.content().resource() {
                    resources.insert(resource);
                }
                if let Some(area) = node_area(node, root.base_clip_depth)? {
                    bounds = Some(bounds.map_or(area, |acc| acc.union(&area)));
                }
                stack.extend(node.children().map(|child| &**child));
            }
        }
        let bounds = bounds
            .filter(|b| b.width() > 0.0 && b.height() > 0.0)
            .ok_or(CaptureError::NothingVisible)?;
        let content_hash = snapshot.semantic_hash();
        Ok(ExportCapture {
            request,
            snapshot,
            pins,
            roots,
            resources,
            bounds,
            visible_nodes,
            content_hash,
        })
    }

    /// 요청.
    pub const fn request(&self) -> &ExportRequest {
        &self.request
    }

    /// 고정한 snapshot.
    pub fn snapshot(&self) -> &SceneSnapshot {
        self.snapshot.snapshot()
    }

    /// 고정한 snapshot handle.
    pub const fn handle(&self) -> &SnapshotHandle {
        &self.snapshot
    }

    /// 고정한 resource revision.
    pub const fn pins(&self) -> ResourcePins {
        self.pins
    }

    /// 내보낼 최상위 node(paint 순서).
    pub fn roots(&self) -> &[ExportRoot] {
        &self.roots
    }

    /// 보이는 내보내기 node가 참조하는 resource(정렬, 중복 제거).
    pub const fn resources(&self) -> &BTreeSet<SceneResourceRef> {
        &self.resources
    }

    /// 내보내기 영역(world 좌표).
    pub const fn bounds(&self) -> Aabb {
        self.bounds
    }

    /// 보이는 내보내기 node 수.
    pub const fn visible_nodes(&self) -> u64 {
        self.visible_nodes
    }

    /// capture 시점 snapshot의 semantic hash(revision 제외 내용 hash).
    pub const fn content_hash(&self) -> SceneSemanticHash {
        self.content_hash
    }

    /// snapshot을 만든 document revision.
    pub fn document_revision(&self) -> DocumentRevision {
        self.snapshot.document_revision()
    }

    /// snapshot의 scene revision.
    pub fn scene_revision(&self) -> SceneRevision {
        self.snapshot.scene_revision()
    }

    /// `asset` 내용을 **고정한 asset revision**으로 조회합니다.
    pub fn encoded_image(
        &self,
        source: &dyn ExportAssetSource,
        asset: AssetRef,
    ) -> Option<EncodedImage> {
        source.encoded_image(asset, self.pins.assets)
    }

    /// text layout glyph run을 **고정한 font revision**으로 조회합니다(XX.3.2).
    pub fn glyph_layout(
        &self,
        source: &dyn ExportTextSource,
        layout: TextLayoutKey,
    ) -> Option<Arc<TextGlyphLayout>> {
        source.glyph_layout(layout, self.pins.fonts)
    }

    /// glyph outline을 **고정한 font revision**으로 조회합니다(XX.3.2).
    pub fn glyph_outline(
        &self,
        source: &dyn ExportTextSource,
        key: &GlyphOutlineKey,
    ) -> Result<GlyphOutline, GlyphOutlineError> {
        source.glyph_outline(key, self.pins.fonts)
    }
}

/// selection을 snapshot에서 해석합니다. 선택 node의 자손이 함께 선택되어도 최상위 하나만 남깁니다.
fn resolve_selection(
    snapshot: &SceneSnapshot,
    nodes: &BTreeSet<StableId>,
) -> Result<Vec<ExportRoot>, CaptureError> {
    let mut found: BTreeSet<StableId> = BTreeSet::new();
    let mut roots = Vec::new();
    // (node, 선택된 조상 아래인지). 자식을 역순으로 쌓아 paint 순서(pre-order)로 꺼냅니다.
    let mut stack: Vec<(&Arc<SceneNode>, bool)> = Vec::new();
    push_reversed(&mut stack, snapshot.roots(), false);
    while let Some((node, covered)) = stack.pop() {
        let selected = nodes.contains(&node.source());
        if selected {
            found.insert(node.source());
            if !covered {
                roots.push(ExportRoot {
                    node: Arc::clone(node),
                    base_clip_depth: node.clip().depth(),
                });
            }
        }
        push_reversed(&mut stack, node.children(), covered || selected);
    }
    match nodes.difference(&found).next() {
        Some(&id) => Err(CaptureError::SelectionNotInScene { id }),
        None => Ok(roots),
    }
}

fn push_reversed<'a>(
    stack: &mut Vec<(&'a Arc<SceneNode>, bool)>,
    items: impl Iterator<Item = &'a Arc<SceneNode>>,
    covered: bool,
) {
    let start = stack.len();
    stack.extend(items.map(|node| (node, covered)));
    stack[start..].reverse();
}

/// node의 world 그리기 영역을 내보내기 범위 안 clip(바깥쪽 `base`개 제외)으로 자른 값.
///
/// clip으로 완전히 가려지면 `None`입니다.
fn node_area(node: &SceneNode, base: usize) -> Result<Option<Aabb>, CaptureError> {
    let area = node
        .world_render_bounds()
        .ok_or(CaptureError::NonFiniteBounds {
            node: node.source(),
        })?;
    let in_scope = node.clip().depth().saturating_sub(base);
    let mut clipped = area;
    for shape in node.clip().iter_inner_first().take(in_scope) {
        let Some(clip) = clip_shape_world_bounds(shape) else {
            return Ok(None);
        };
        match clipped.intersection(&clip) {
            Some(inter) => clipped = inter,
            None => return Ok(None),
        }
    }
    Ok(Some(clipped))
}
