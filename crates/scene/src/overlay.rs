//! selection overlay transient scene layer (XII.4.4).
//!
//! 선택 표시(선택 상자 외곽선)와 크기 조절 handle은 문서 내용이 아니라 창의 상호작용 상태(선택, VII.3.1)에서 만든 일시
//! 객체입니다. [`build_selection_overlay`]는 문서 scene snapshot·선택·camera([`Viewport`])로 **별도 transient scene
//! layer**([`SelectionOverlay`])를 만듭니다.
//!
//! - **그리기**: overlay node는 view(화면) 좌표의 scene primitive입니다. 선택된 node마다 외곽선(path, 선 `outline_width`),
//!   primary 선택 상자의 네 모서리에 크기 조절 handle(정사각형 frame, 채움 + 테두리)을 둡니다. renderer는 문서 scene을
//!   camera로 그린 뒤 이 layer를 항등 변환으로 위에 그립니다. 그래서 handle·외곽선 두께는 확대율과 관계없이 화면에서
//!   같습니다. 변 띠·회전 영역은 그리지 않고 hit test 영역으로만 둡니다(XI.3.5).
//! - **hit test**: 같은 primary 상자로 [`TransientLayer::push_selection_box`] handle을 만듭니다(XI.3.5).
//! - **저장·문서와 분리**: overlay는 문서 scene snapshot·공간 인덱스·scene codec·문서 모델 어디에도 들어가지 않습니다.
//!   overlay snapshot은 자기 z-order 공간(1부터)을 쓰고 창이 다시 만들어 버립니다. project 저장 경로에 들어갈 수 없습니다.
//! - **색·크기**: 외곽선·handle 색과 크기는 [`OverlayStyle`]로 셸이 넘깁니다(운영체제 강조색·HIG 크기). 코어는 기본
//!   모양을 정하지 않습니다.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use stellar_core_types::color::Color;
use stellar_core_types::ids::StableId;
use stellar_core_types::value::{Rect, Size2, Transform2D, Vec2};

use crate::builder::{
    BorderInput, FrameClipInput, FrameInput, ModifierPaint, NodeInput, PathInput, SceneBuildError,
    SceneBuilder, StrokeInput,
};
use crate::geometry::{FillRule, PathCommand, PathGeometry};
use crate::node::{CornerRadii, SceneNode, SceneTreeError, Visibility};
use crate::snapshot::SceneSnapshot;
use crate::stack::Paint;
use crate::transient::{HandleMetrics, TransientLayer};
use crate::visibility::Viewport;

/// overlay 모양(셸이 정함).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverlayStyle {
    /// 선택 외곽선 색.
    pub outline: Color,
    /// 선택 외곽선 두께(view px).
    pub outline_width: f32,
    /// handle 채움 색.
    pub handle_fill: Color,
    /// handle 테두리 색.
    pub handle_stroke: Color,
    /// handle 테두리 두께(view px).
    pub handle_stroke_width: f32,
    /// handle 정사각형 반변(view px).
    pub handle_half: f32,
    /// hit test 영역 크기(XI.3.5).
    pub hit: HandleMetrics,
}

/// overlay 생성 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverlayError {
    /// view 좌표 계산이 유한 범위를 넘었습니다.
    NonFinite {
        /// 문제 node.
        node: StableId,
    },
    /// overlay primitive를 만들지 못했습니다(음수 두께 등).
    Build(SceneBuildError),
    /// overlay snapshot을 만들지 못했습니다.
    Tree(SceneTreeError),
}

impl fmt::Display for OverlayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OverlayError::NonFinite { node } => {
                write!(f, "node {node}의 선택 표시 좌표가 유한하지 않습니다")
            }
            OverlayError::Build(error) => write!(f, "선택 표시를 만들지 못했습니다: {error}"),
            OverlayError::Tree(error) => write!(f, "선택 표시 layer를 만들지 못했습니다: {error}"),
        }
    }
}

impl std::error::Error for OverlayError {}

impl From<SceneBuildError> for OverlayError {
    fn from(error: SceneBuildError) -> OverlayError {
        OverlayError::Build(error)
    }
}

/// 선택된 node 하나의 표시 상자.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverlayTarget {
    /// 선택된 document node.
    pub node: StableId,
    /// world 상자 꼭짓점 `[top_left, top_right, bottom_right, bottom_left]`.
    pub world_quad: [Vec2; 4],
    /// view 상자 꼭짓점(같은 순서).
    pub view_quad: [Vec2; 4],
    /// primary 선택인지(handle을 받는 상자).
    pub primary: bool,
}

/// selection overlay transient scene layer(모듈 문서).
#[derive(Debug, Clone)]
pub struct SelectionOverlay {
    targets: Vec<OverlayTarget>,
    layer: SceneSnapshot,
    hit: TransientLayer,
    handle_count: usize,
}

impl SelectionOverlay {
    /// scene에 보이는 선택 node의 표시 상자(선택 순서). scene에 없거나 숨긴 선택 id는 빠집니다.
    pub fn targets(&self) -> &[OverlayTarget] {
        &self.targets
    }

    /// 그릴 overlay layer(view 좌표 scene primitive, 자기 z-order 공간).
    pub fn layer(&self) -> &SceneSnapshot {
        &self.layer
    }

    /// handle hit test layer(XI.3.5).
    pub fn hit_layer(&self) -> &TransientLayer {
        &self.hit
    }

    /// 그린 handle 수(primary가 있으면 4).
    pub const fn handle_count(&self) -> usize {
        self.handle_count
    }

    /// 표시할 것이 없는지(선택이 비었거나 scene에 없음).
    pub fn is_empty(&self) -> bool {
        self.targets.is_empty()
    }
}

/// The first visible scene node of each selected id, in paint order. Projected nodes can share one source, so a hidden
/// one does not stand for the others.
fn selected_nodes<'a>(
    scene: &'a SceneSnapshot,
    selection: &[StableId],
) -> BTreeMap<StableId, &'a SceneNode> {
    let wanted: BTreeSet<StableId> = selection.iter().copied().collect();
    let mut nodes = BTreeMap::new();
    if wanted.is_empty() {
        return nodes;
    }
    for node in scene.iter_preorder() {
        if node.hit().visibility != Visibility::Hidden && wanted.contains(&node.source()) {
            nodes.entry(node.source()).or_insert(node);
            if nodes.len() == wanted.len() {
                break;
            }
        }
    }
    nodes
}

/// Corners of a layout box in world space, in handle order.
pub fn world_quad(transform: &Transform2D, rect: Rect) -> Option<[Vec2; 4]> {
    let (x, y) = (rect.origin().x(), rect.origin().y());
    let (w, h) = (rect.size().width(), rect.size().height());
    let corner = |px: f32, py: f32| Vec2::new(px, py).ok().and_then(|p| transform.apply(p).ok());
    Some([
        corner(x, y)?,
        corner(x + w, y)?,
        corner(x + w, y + h)?,
        corner(x, y + h)?,
    ])
}

/// 꼭짓점의 축 정렬 bounding 상자.
fn bounds_of(quad: &[Vec2; 4]) -> Option<Rect> {
    let xs = quad.map(|p| p.x());
    let ys = quad.map(|p| p.y());
    let (min_x, max_x) = (
        xs.iter().copied().fold(f32::INFINITY, f32::min),
        xs.iter().copied().fold(f32::NEG_INFINITY, f32::max),
    );
    let (min_y, max_y) = (
        ys.iter().copied().fold(f32::INFINITY, f32::min),
        ys.iter().copied().fold(f32::NEG_INFINITY, f32::max),
    );
    let origin = Vec2::new(min_x, min_y).ok()?;
    let size = Size2::new(max_x - min_x, max_y - min_y).ok()?;
    Some(Rect::new(origin, size))
}

/// 문서 scene·선택·camera로 selection overlay를 만듭니다(모듈 문서).
///
/// Hidden elements get no box. The visible `primary` receives the handles. Otherwise the last visible selection does.
/// overlay layer의 revision은 문서 scene snapshot과 같습니다.
pub fn build_selection_overlay(
    scene: &SceneSnapshot,
    selection: &[StableId],
    primary: Option<StableId>,
    viewport: &Viewport,
    style: &OverlayStyle,
) -> Result<SelectionOverlay, OverlayError> {
    let mut nodes = selected_nodes(scene, selection);
    let view = viewport.view();
    let mut targets: Vec<OverlayTarget> = Vec::new();
    for &id in selection {
        // Taking the node also skips a repeated id.
        let Some(node) = nodes.remove(&id) else {
            continue;
        };
        let world_quad = world_quad(&node.world_transform(), node.layout_rect())
            .ok_or(OverlayError::NonFinite { node: id })?;
        let view_quad = match world_quad.map(|p| view.apply(p).ok()) {
            [Some(a), Some(b), Some(c), Some(d)] => [a, b, c, d],
            _ => return Err(OverlayError::NonFinite { node: id }),
        };
        targets.push(OverlayTarget {
            node: id,
            world_quad,
            view_quad,
            primary: false,
        });
    }
    let primary_index = primary
        .and_then(|primary| targets.iter().position(|target| target.node == primary))
        .or_else(|| targets.len().checked_sub(1));
    if let Some(index) = primary_index {
        targets[index].primary = true;
    }

    let mut builder = SceneBuilder::new();
    let mut root = builder.root_scope();
    for target in &targets {
        let [a, b, c, d] = target.view_quad;
        let geometry = PathGeometry::new(vec![
            PathCommand::MoveTo(a),
            PathCommand::LineTo(b),
            PathCommand::LineTo(c),
            PathCommand::LineTo(d),
            PathCommand::Close,
        ])
        .map_err(|_| OverlayError::NonFinite { node: target.node })?;
        let layout_rect =
            bounds_of(&target.view_quad).ok_or(OverlayError::NonFinite { node: target.node })?;
        let mut node = NodeInput::new(target.node, Transform2D::identity());
        node.paint = ModifierPaint {
            strokes: vec![StrokeInput {
                paint: Paint::Solid(style.outline),
                width: style.outline_width,
            }],
            ..ModifierPaint::default()
        };
        builder.build_path(
            &mut root,
            &PathInput {
                node,
                layout_rect,
                geometry,
                fill_rule: FillRule::NonZero,
            },
        )?;
    }
    let mut hit = TransientLayer::new();
    let mut handle_count = 0;
    if let Some(index) = primary_index {
        let target = targets[index];
        let side = style.handle_half * 2.0;
        let size =
            Size2::new(side, side).map_err(|_| OverlayError::NonFinite { node: target.node })?;
        for corner in target.view_quad {
            let transform = Transform2D::new(
                1.0,
                0.0,
                0.0,
                1.0,
                corner.x() - style.handle_half,
                corner.y() - style.handle_half,
            )
            .map_err(|_| OverlayError::NonFinite { node: target.node })?;
            let frame = builder.begin_frame(
                &root,
                &FrameInput {
                    node: NodeInput::new(target.node, transform),
                    size,
                    corner_radii: CornerRadii::ZERO,
                    background: Some(style.handle_fill),
                    border: Some(BorderInput {
                        color: style.handle_stroke,
                        thickness: style.handle_stroke_width,
                    }),
                    clip: FrameClipInput::None,
                },
            )?;
            builder.finish_frame(&mut root, frame)?;
            handle_count += 1;
        }
        hit.push_selection_box(target.node, target.world_quad, style.hit);
    }
    let roots = builder.finish(root);
    let layer = SceneSnapshot::new(scene.document_revision(), scene.scene_revision(), roots)
        .map_err(OverlayError::Tree)?;
    Ok(SelectionOverlay {
        targets,
        layer,
        hit,
        handle_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use stellar_core_types::color::ColorSpace;
    use stellar_core_types::revision::{DocumentRevision, SceneRevision};

    #[test]
    fn hidden_selection_gets_no_box_or_handles() {
        let size = Size2::new(10.0, 10.0).unwrap();
        let [shown, hidden] = [1, 2].map(|n| StableId::new_v7(0, 0, n));
        let mut builder = SceneBuilder::new();
        let mut root = builder.root_scope();
        for id in [shown, hidden] {
            let mut node = NodeInput::new(id, Transform2D::identity());
            node.visible = id == shown;
            let input = FrameInput {
                node,
                size,
                corner_radii: CornerRadii::ZERO,
                background: None,
                border: None,
                clip: FrameClipInput::None,
            };
            let frame = builder.begin_frame(&root, &input).unwrap();
            builder.finish_frame(&mut root, frame).unwrap();
        }
        let scene = SceneSnapshot::new(DocumentRevision(0), SceneRevision(1), builder.finish(root))
            .unwrap();
        let white = Color::new(ColorSpace::Srgb, 1.0, 1.0, 1.0, 1.0).unwrap();
        let style = OverlayStyle {
            outline: white,
            outline_width: 1.0,
            handle_fill: white,
            handle_stroke: white,
            handle_stroke_width: 1.0,
            handle_half: 3.0,
            hit: HandleMetrics::new(5.0, 3.0, 8.0).unwrap(),
        };
        let viewport = Viewport::new(size, Transform2D::identity()).unwrap();
        let selection = [shown, hidden];
        let overlay =
            build_selection_overlay(&scene, &selection, Some(hidden), &viewport, &style).unwrap();
        let targets = overlay.targets().iter().map(|t| (t.node, t.primary));
        assert_eq!(targets.collect::<Vec<_>>(), [(shown, true)]);
    }
}
