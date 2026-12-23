//! viewport·clip 기반 가시 후보 계산 (XI.3.2).
//!
//! 2D canvas의 frustum은 화면 사각형을 world로 되돌린 영역입니다. [`visible_candidates`]는
//!
//! 1. [`Viewport::world_bounds`]로 공간 인덱스(XI.3.1)를 질의해 후보를 얻고,
//! 2. 숨김 node([`Visibility::Hidden`])를 빼고,
//! 3. node world 그리기 영역 ∩ viewport ∩ clip stack world bounds가 비면 뺀 뒤,
//! 4. 남은 node를 z-order 오름차순(paint 순서)의 [`DrawList`]로 돌려줍니다.
//!
//! clip bounds는 clip마다 world AABB(rect clip은 rect, path clip은 control point 껍질)를 구해
//! 교집합한 **보수적** 값입니다. 회전된 clip·곡선 path clip은 실제 clip보다 넓을 수 있어 일부 화면 밖
//! 조각이 후보에 남을 수 있지만, 화면 안에 그려질 node를 빼지는 않습니다. 정확한 잘라내기는
//! render graph clip 계획(XI.4.3)이 합니다.

use std::fmt;
use std::sync::Arc;

use stellar_core_types::value::{Size2, Transform2D, Vec2};

use crate::bounds::{path_control_bounds, Aabb};
use crate::node::{SceneNode, Visibility, ZOrder};
use crate::spatial::SceneSpatialIndex;
use crate::stack::{ClipShape, ClipStackRef};

/// viewport 생성 오류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewportError {
    /// world→view 변환이 역변환 불가입니다(축척 0 등).
    NotInvertible,
    /// 화면 영역을 world로 되돌린 값이 유한하지 않습니다.
    NonFiniteWorldBounds,
}

impl fmt::Display for ViewportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ViewportError::NotInvertible => f.write_str("viewport 변환을 역변환할 수 없습니다"),
            ViewportError::NonFiniteWorldBounds => {
                f.write_str("viewport world 영역이 유한하지 않습니다")
            }
        }
    }
}

impl std::error::Error for ViewportError {}

/// 화면 영역과 world → view 변환(pan·zoom).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    size: Size2,
    view: Transform2D,
    world: Aabb,
}

impl Viewport {
    /// 화면 크기(view 좌표 `(0,0)`~`size`)와 world → view 변환으로 viewport를 만듭니다.
    pub fn new(size: Size2, view: Transform2D) -> Result<Viewport, ViewportError> {
        let inverse = view.inverse().ok_or(ViewportError::NotInvertible)?;
        let screen = Aabb::new(0.0, 0.0, size.width(), size.height())
            .ok_or(ViewportError::NonFiniteWorldBounds)?;
        let world = screen
            .transformed(&inverse)
            .ok_or(ViewportError::NonFiniteWorldBounds)?;
        Ok(Viewport { size, view, world })
    }

    /// 화면 크기.
    pub const fn size(&self) -> Size2 {
        self.size
    }

    /// world → view 변환.
    pub const fn view(&self) -> Transform2D {
        self.view
    }

    /// 화면 영역을 world로 되돌린 AABB(2D frustum).
    pub const fn world_bounds(&self) -> Aabb {
        self.world
    }
}

/// clip stack의 world bounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ClipBounds {
    /// clip 없음.
    Unclipped,
    /// 모든 clip world AABB의 교집합(보수적).
    Bounded(Aabb),
    /// 교집합이 비었거나 clip 변환이 비유한이라 아무것도 보이지 않습니다.
    Empty,
}

/// clip 하나의 world AABB. 비유한이면 `None`.
pub fn clip_shape_world_bounds(clip: &ClipShape) -> Option<Aabb> {
    match clip {
        ClipShape::Rect {
            rect, transform, ..
        } => Aabb::from_rect(*rect).transformed(transform),
        ClipShape::Path {
            geometry,
            transform,
            ..
        } => path_control_bounds(geometry)?.transformed(transform),
    }
}

/// clip stack 전체의 world bounds(보수적 교집합).
pub fn clip_world_bounds(clip: &ClipStackRef) -> ClipBounds {
    let mut acc: Option<Aabb> = None;
    for shape in clip.iter_inner_first() {
        let Some(bounds) = clip_shape_world_bounds(shape) else {
            return ClipBounds::Empty;
        };
        acc = match acc {
            None => Some(bounds),
            Some(current) => match current.intersection(&bounds) {
                Some(inter) => Some(inter),
                None => return ClipBounds::Empty,
            },
        };
    }
    acc.map_or(ClipBounds::Unclipped, ClipBounds::Bounded)
}

/// draw list 항목.
#[derive(Debug, Clone)]
pub struct DrawItem {
    /// paint 순서 key.
    pub z: ZOrder,
    /// scene node.
    pub node: Arc<SceneNode>,
    /// world 그리기 영역 ∩ viewport ∩ clip bounds(보수적).
    pub visible_bounds: Aabb,
}

/// culling 통계.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CullStats {
    /// 공간 인덱스가 돌려준 후보 수.
    pub candidates: usize,
    /// 숨김이라 뺀 수.
    pub hidden: usize,
    /// clip 밖이라 뺀 수.
    pub clipped: usize,
    /// viewport 밖이라 뺀 수(인덱스 후보 중 정밀 검사에서 빠진 것).
    pub outside: usize,
}

/// z-order 오름차순 가시 node 목록.
#[derive(Debug, Clone, Default)]
pub struct DrawList {
    /// paint 순서 항목.
    pub items: Vec<DrawItem>,
    /// culling 통계.
    pub stats: CullStats,
}

impl DrawList {
    /// 항목들의 z-order.
    pub fn z_orders(&self) -> Vec<ZOrder> {
        self.items.iter().map(|item| item.z).collect()
    }
}

/// viewport와 clip bounds로 가시 후보를 계산합니다.
pub fn visible_candidates(index: &SceneSpatialIndex, viewport: &Viewport) -> DrawList {
    let area = viewport.world_bounds();
    let mut candidates = Vec::new();
    index.query_rect(&area, &mut candidates);
    let mut list = DrawList {
        items: Vec::with_capacity(candidates.len()),
        stats: CullStats {
            candidates: candidates.len(),
            ..CullStats::default()
        },
    };
    for z in candidates {
        let Some(node) = index.node(z) else {
            continue;
        };
        if node.hit().visibility == Visibility::Hidden {
            list.stats.hidden += 1;
            continue;
        }
        let Some(on_screen) = node
            .world_render_bounds()
            .and_then(|bounds| bounds.intersection(&area))
        else {
            list.stats.outside += 1;
            continue;
        };
        let visible = match clip_world_bounds(node.clip()) {
            ClipBounds::Unclipped => Some(on_screen),
            ClipBounds::Bounded(clip) => on_screen.intersection(&clip),
            ClipBounds::Empty => None,
        };
        match visible {
            Some(visible_bounds) => list.items.push(DrawItem {
                z,
                node: Arc::clone(node),
                visible_bounds,
            }),
            None => list.stats.clipped += 1,
        }
    }
    list.items.sort_unstable_by_key(|item| item.z);
    list
}

/// world 점을 view(화면) 좌표로 옮깁니다(입력·overlay 계산 보조).
pub fn world_to_view(viewport: &Viewport, point: Vec2) -> Option<Vec2> {
    viewport.view().apply(point).ok()
}
