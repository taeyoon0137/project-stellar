//! broad-phase hit test (XI.3.3).
//!
//! [`hit_test_broad`]는 world 점 하나에 대해 다음 순서로 후보를 거릅니다.
//!
//! 1. 공간 인덱스(XI.3.1)로 world 그리기 영역이 점을 포함하는 node를 찾습니다.
//! 2. **visibility**: 실효 [`Visibility::Hidden`] node는 대상이 아닙니다.
//! 3. **pointer-events**: 실효 [`PointerEvents::None`] node는 건너뛰고 아래 node가 대상이 됩니다
//!    (잠금 node 통과). 자식은 자기 값을 따릅니다.
//! 4. **node bounds**: 점을 node local 좌표로 되돌려(world transform 역변환) local hit bounds
//!    (geometry + stroke, XI.3.1) 안인지 봅니다. 회전·기울인 node도 방향을 고려합니다. 역변환이
//!    불가능한(축척 0) node는 면적이 없어 맞지 않습니다.
//! 5. **clip**: 점이 clip stack의 모든 clip 안이어야 합니다. rect clip은 모서리 radius까지 정확히
//!    판정하고, path clip은 broad-phase에서 clip path의 control point 껍질로 판정합니다(보수적).
//! 6. 남은 후보를 **z-order 역순**(위에 그린 것부터)으로 정렬합니다. 첫 항목이 topmost입니다.
//!
//! node content geometry(path 내부, glyph 등) 정밀 판정은 narrow-phase(XI.3.4,
//! [`crate::narrow_phase::hit_test`])가 이 결과 위에서 합니다.

use std::sync::Arc;

use stellar_core_types::ids::StableId;
use stellar_core_types::value::{Transform2D, Vec2};

use crate::bounds::{path_control_bounds, Aabb};
use crate::node::{CornerRadii, PointerEvents, SceneNode, Visibility, ZOrder};
use crate::spatial::SceneSpatialIndex;
use crate::stack::{ClipShape, ClipStackRef};
use crate::visibility::Viewport;

/// hit 후보.
#[derive(Debug, Clone)]
pub struct HitCandidate {
    /// paint 순서 key.
    pub z: ZOrder,
    /// 원본 document node.
    pub source: StableId,
    /// scene node.
    pub node: Arc<SceneNode>,
    /// node local 좌표의 hit 지점.
    pub local_point: Vec2,
}

/// broad-phase 통계.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HitStats {
    /// 공간 인덱스 후보 수.
    pub candidates: usize,
    /// 숨김이라 뺀 수.
    pub hidden: usize,
    /// pointer-events None이라 통과한 수.
    pub pass_through: usize,
    /// node bounds 밖이라 뺀 수.
    pub outside: usize,
    /// clip 밖이라 뺀 수.
    pub clipped: usize,
    /// narrow-phase(XI.3.4)에서 path clip 내부 정밀 판정으로 뺀 수. broad-phase만 쓰면 0입니다.
    pub path_clipped: usize,
    /// narrow-phase(XI.3.4)에서 content geometry 밖이라 뺀 수. broad-phase만 쓰면 0입니다.
    pub content_missed: usize,
}

/// broad-phase 결과(topmost 우선).
#[derive(Debug, Clone, Default)]
pub struct HitResult {
    /// z-order 내림차순 후보.
    pub hits: Vec<HitCandidate>,
    /// 통계.
    pub stats: HitStats,
}

impl HitResult {
    /// 가장 위 후보.
    pub fn topmost(&self) -> Option<&HitCandidate> {
        self.hits.first()
    }

    /// 후보 z-order(topmost 우선).
    pub fn z_orders(&self) -> Vec<ZOrder> {
        self.hits.iter().map(|hit| hit.z).collect()
    }
}

/// `point`를 `transform`의 local 좌표로 되돌립니다. 역변환 불가·비유한이면 `None`.
pub(crate) fn to_local(transform: &Transform2D, point: Vec2) -> Option<Vec2> {
    transform.inverse()?.apply(point).ok()
}

/// 모서리 둥근 사각형 안(경계 포함)이면 참입니다. radius는 실효 값(변 길이 이하)입니다.
pub fn rounded_rect_contains(bounds: &Aabb, radii: &CornerRadii, point: Vec2) -> bool {
    if !bounds.contains_point(point) {
        return false;
    }
    let (tl, tr, br, bl) = radii.components();
    let (x, y) = (point.x(), point.y());
    let corner = |cx: f32, cy: f32, r: f32| {
        let (dx, dy) = (x - cx, y - cy);
        dx * dx + dy * dy <= r * r
    };
    let (x0, y0, x1, y1) = (
        bounds.min_x(),
        bounds.min_y(),
        bounds.max_x(),
        bounds.max_y(),
    );
    if tl > 0.0 && x < x0 + tl && y < y0 + tl {
        return corner(x0 + tl, y0 + tl, tl);
    }
    if tr > 0.0 && x > x1 - tr && y < y0 + tr {
        return corner(x1 - tr, y0 + tr, tr);
    }
    if br > 0.0 && x > x1 - br && y > y1 - br {
        return corner(x1 - br, y1 - br, br);
    }
    if bl > 0.0 && x < x0 + bl && y > y1 - bl {
        return corner(x0 + bl, y1 - bl, bl);
    }
    true
}

/// world 점이 clip 하나 안인지(broad-phase). 비유한·역변환 불가 clip은 아무것도 통과시키지 않습니다.
pub fn clip_contains(clip: &ClipShape, point: Vec2) -> bool {
    match clip {
        ClipShape::Rect {
            rect,
            radii,
            transform,
        } => to_local(transform, point)
            .is_some_and(|local| rounded_rect_contains(&Aabb::from_rect(*rect), radii, local)),
        ClipShape::Path {
            geometry,
            transform,
            ..
        } => match (to_local(transform, point), path_control_bounds(geometry)) {
            (Some(local), Some(bounds)) => bounds.contains_point(local),
            _ => false,
        },
    }
}

/// world 점이 clip stack 전체 안인지(broad-phase).
pub fn clip_stack_contains(clip: &ClipStackRef, point: Vec2) -> bool {
    clip.iter_inner_first()
        .all(|shape| clip_contains(shape, point))
}

/// world 점 `point`의 broad-phase hit test.
pub fn hit_test_broad(index: &SceneSpatialIndex, point: Vec2) -> HitResult {
    broad_phase(index, point, 0.0, HitMode::All, |_, _, _| true)
}

/// 변환의 선형부 평균 축척 `√|det|`. 0·비유한이면 `None`.
pub(crate) fn linear_scale(transform: &Transform2D) -> Option<f32> {
    let scale = transform.determinant().abs().sqrt();
    (scale.is_finite() && scale > 0.0).then_some(scale)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum HitMode {
    All,
    Topmost,
    LayerList,
}

/// broad-phase 본체. `tolerance`(world 단위, 비음수)만큼 점 주변을 넓혀 후보와 node bounds를 봅니다.
///
/// `tolerance`가 0이면 [`hit_test_broad`]와 같습니다. 넓힐 때 local bounds는 node world transform의
/// 평균 축척(`√|det|`)으로 나눈 거리만큼 넓힙니다(비균일 축척에서는 근사). clip은 넓히지 않습니다.
pub(crate) fn broad_phase(
    index: &SceneSpatialIndex,
    point: Vec2,
    tolerance: f32,
    mode: HitMode,
    accept: impl Fn(&SceneNode, Vec2, &mut HitStats) -> bool,
) -> HitResult {
    let tolerance = if tolerance.is_finite() && tolerance > 0.0 {
        tolerance
    } else {
        0.0
    };
    let mut candidates = Vec::new();
    if tolerance > 0.0 {
        index.query_rect(&Aabb::point(point).expanded(tolerance), &mut candidates);
    } else {
        index.query_point(point, &mut candidates);
    }
    // Order small keys before resolving geometry. A canvas click can stop
    // as soon as one candidate survives both clip and content checks.
    candidates.sort_unstable();
    let mut result = HitResult {
        hits: Vec::with_capacity(if mode == HitMode::Topmost {
            candidates.len().min(1)
        } else {
            candidates.len()
        }),
        stats: HitStats {
            candidates: candidates.len(),
            ..HitStats::default()
        },
    };
    for z in candidates.into_iter().rev() {
        let Some(node) = index.node(z) else {
            continue;
        };
        let hit = node.hit();
        if hit.visibility == Visibility::Hidden {
            result.stats.hidden += 1;
            continue;
        }
        let locked = hit.pointer_events == PointerEvents::None;
        if locked && mode != HitMode::LayerList {
            result.stats.pass_through += 1;
            continue;
        }
        // Locked layers use the exact point, even when the active tool
        // widens its search for interactive nodes.
        if locked
            && tolerance > 0.0
            && !node
                .world_render_bounds()
                .is_some_and(|b| b.contains_point(point))
        {
            result.stats.outside += 1;
            continue;
        }
        let local_tolerance = if !locked && tolerance > 0.0 {
            linear_scale(&node.world_transform()).map_or(0.0, |scale| tolerance / scale)
        } else {
            0.0
        };
        let Some(local) = to_local(&node.world_transform(), point).filter(|local| {
            node.local_hit_bounds()
                .expanded(local_tolerance)
                .contains_point(*local)
        }) else {
            result.stats.outside += 1;
            continue;
        };
        if !clip_stack_contains(node.clip(), point) {
            result.stats.clipped += 1;
            continue;
        }
        if !locked && !accept(node, local, &mut result.stats) {
            continue;
        }
        result.hits.push(HitCandidate {
            z,
            source: node.source(),
            node: Arc::clone(node),
            local_point: local,
        });
        if mode == HitMode::Topmost {
            break;
        }
    }
    result
}

/// view(화면) 좌표 점의 broad-phase hit test. viewport 역변환이 비유한이면 빈 결과입니다.
pub fn hit_test_view(
    index: &SceneSpatialIndex,
    viewport: &Viewport,
    view_point: Vec2,
) -> HitResult {
    match to_local(&viewport.view(), view_point) {
        Some(world) => hit_test_broad(index, world),
        None => HitResult::default(),
    }
}
