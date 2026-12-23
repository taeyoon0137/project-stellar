//! 변형 핸들 hit layer (XII.10.8, ADR-0104 결정 4).
//!
//! - 우선순위: 반경 > 크기 조절 모서리 > 크기 조절 변 > 회전 > 본체([`CanvasHandle::priority`]). ADR-0074 결정 3으로
//!   padding·gap 핸들 자리는 없습니다. 반경 핸들은 XI.3.5 transient layer의 modifier control point(가장 높은 우선순위)로
//!   넣어 같은 hit 규칙(우선순위 → 화면 거리 → 나중 핸들)을 씁니다.
//! - 위치: 단일 선택은 node local 사각형 꼭짓점을 world로 옮긴 사각형이라 회전한 node도 자기 축을 따릅니다. 다중 선택은
//!   선택 node world bounds의 합(축 정렬)입니다. 반경 핸들은 local 모서리에서 안쪽으로 `max(실효 반경, 안쪽 거리)`만큼
//!   들어간 점이며 변 길이 절반을 넘지 않습니다. 안쪽 거리는 화면 pt를 local 단위로 바꿔 씁니다.
//! - 숨김: 선택 상자 화면 짧은 변이 [`HIDE_RESIZE_BELOW_PT`] 미만이면 크기·반경 핸들이 없고, [`HIDE_EDGES_BELOW_PT`]
//!   미만이면 변 핸들이 없습니다. 반경 핸들은 Frame·Rectangle·Polygon 단일 선택이고 짧은 변이 [`RADIUS_MIN_SIDE_PT`]
//!   이상일 때만 있습니다. 길이 0인 축의 크기 핸들은 XI.3.5처럼 만들지 않습니다.
//! - 핸들 layer는 scene snapshot·저장과 무관한 transient 값입니다.

use stellar_core_types::ids::StableId;
use stellar_core_types::value::{Rect, Transform2D, Vec2};
use stellar_document::records::NodePayload;
use stellar_document::shape::{RectangleParams, ShapeGeometry};
use stellar_scene::bounds::Aabb;
use stellar_scene::transient::{
    ControlPointId, Corner, Edge, HandleKind, HandleShape, ResizeAxes, TransientHandle,
    TransientLayer,
};
use stellar_scene::visibility::Viewport;

use super::hit::CanvasGeometry;
use super::select::SelectTree;
use super::tool_units::{
    CORNER_HALF_PT, EDGE_HALF_WIDTH_PT, HIDE_EDGES_BELOW_PT, HIDE_RESIZE_BELOW_PT,
    RADIUS_HANDLE_PT, RADIUS_INSET_PT, RADIUS_MIN_SIDE_PT, ROTATE_RADIUS_PT,
};

/// 캔버스 변형 핸들 종류(본체 포함).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CanvasHandle {
    /// 모서리 안쪽 반경 핸들.
    Radius(Corner),
    /// 크기 조절 모서리.
    ResizeCorner(Corner),
    /// 크기 조절 변.
    ResizeEdge(Edge),
    /// 모서리 바깥 회전 영역.
    Rotate(Corner),
    /// 선택 node 본체(이동).
    Body,
}

impl CanvasHandle {
    /// 겹칠 때의 우선순위(클수록 먼저).
    pub const fn priority(self) -> u8 {
        match self {
            CanvasHandle::Radius(_) => 4,
            CanvasHandle::ResizeCorner(_) => 3,
            CanvasHandle::ResizeEdge(_) => 2,
            CanvasHandle::Rotate(_) => 1,
            CanvasHandle::Body => 0,
        }
    }
}

/// 핸들을 만들 선택 node 하나.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HandleTarget {
    /// 문서 node.
    pub node: StableId,
    /// local → world.
    pub world: Transform2D,
    /// local 상자.
    pub rect: Rect,
    /// 반경 핸들을 두는 node의 실효 반경 `(top_left, top_right, bottom_right, bottom_left)`(local 단위).
    pub radius: Option<(f32, f32, f32, f32)>,
}

impl HandleTarget {
    /// 문서와 node 상자로 만듭니다. 상자가 없으면 `None`입니다. 반경 핸들은 Frame·Rectangle·Polygon만 둡니다.
    pub fn of(
        tree: &SelectTree<'_>,
        geometry: &CanvasGeometry,
        node: StableId,
    ) -> Option<HandleTarget> {
        let (world, rect) = match geometry.boxes(node) {
            [single] => (single.world, single.rect),
            _ => {
                let b = geometry.bounds(tree, node)?;
                (Transform2D::identity(), aabb_rect(&b)?)
            }
        };
        let size = rect.size();
        let radius = match tree.model().payload(node) {
            Some(NodePayload::Frame(frame)) => Some(
                RectangleParams {
                    size: frame.size,
                    corner_radius: frame.corner_radius,
                }
                .effective_corner_radius(),
            ),
            Some(NodePayload::Shape(ShapeGeometry::Rectangle(params))) => {
                Some(params.effective_corner_radius())
            }
            Some(NodePayload::Shape(ShapeGeometry::Polygon(params))) => {
                let r = params
                    .corner_radius()
                    .min(size.width().min(size.height()) / 2.0);
                Some((r, r, r, r))
            }
            _ => None,
        };
        Some(HandleTarget {
            node,
            world,
            rect,
            radius,
        })
    }

    fn quad(&self) -> Option<[Vec2; 4]> {
        local_quad(&self.rect)
            .iter()
            .map(|p| self.world.apply(*p).ok())
            .collect::<Option<Vec<_>>>()
            .and_then(|v| v.try_into().ok())
    }
}

fn aabb_rect(b: &Aabb) -> Option<Rect> {
    Some(Rect::new(
        Vec2::new(b.min_x(), b.min_y()).ok()?,
        stellar_core_types::value::Size2::new(b.max_x() - b.min_x(), b.max_y() - b.min_y()).ok()?,
    ))
}

fn local_quad(rect: &Rect) -> [Vec2; 4] {
    let (x, y) = (rect.origin().x(), rect.origin().y());
    let (w, h) = (rect.size().width(), rect.size().height());
    let p = |px: f32, py: f32| Vec2::new(px, py).unwrap_or(Vec2::ZERO);
    [p(x, y), p(x + w, y), p(x + w, y + h), p(x, y + h)]
}

/// 만든 핸들 layer.
#[derive(Debug, Clone, PartialEq)]
pub struct HandleLayer {
    layer: TransientLayer,
    /// 핸들을 만든 선택 상자(world 꼭짓점).
    selection_box: Option<[Vec2; 4]>,
    /// 본체 hit에 쓰는 선택 node별 world 사각형.
    bodies: Vec<(StableId, [Vec2; 4])>,
    /// 반경 핸들 world 위치(모서리 순서).
    radius_points: [Option<Vec2>; 4],
}

/// 핸들 hit 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HandleHit {
    /// 맞은 핸들(본체 포함).
    pub handle: CanvasHandle,
    /// 핸들이 조작하는 node(다중 선택 상자는 primary).
    pub node: StableId,
}

impl HandleLayer {
    /// XI.3.5 transient layer(셸 overlay·hit 공용).
    pub fn transient(&self) -> &TransientLayer {
        &self.layer
    }

    /// 선택 상자 world 꼭짓점.
    pub fn selection_box(&self) -> Option<[Vec2; 4]> {
        self.selection_box
    }

    /// 반경 핸들 world 위치(없으면 `None`, 모서리 순서 `[top_left, top_right, bottom_right, bottom_left]`).
    pub fn radius_points(&self) -> [Option<Vec2>; 4] {
        self.radius_points
    }

    /// 보이는 핸들 종류(추가 순).
    pub fn kinds(&self) -> Vec<CanvasHandle> {
        self.layer
            .handles()
            .iter()
            .map(|h| canvas_handle(h.kind))
            .collect()
    }

    /// view 점의 hit. 핸들이 없으면 선택 node 본체, 그것도 아니면 `None`입니다.
    pub fn hit(&self, viewport: &Viewport, view_point: Vec2) -> Option<HandleHit> {
        if let Some(hit) = self.layer.hit(viewport, view_point) {
            return Some(HandleHit {
                handle: canvas_handle(hit.handle.kind),
                node: hit.handle.target,
            });
        }
        let world = viewport.view().inverse()?.apply(view_point).ok()?;
        self.bodies
            .iter()
            .rev()
            .find(|(_, quad)| quad_contains(quad, world))
            .map(|(node, _)| HandleHit {
                handle: CanvasHandle::Body,
                node: *node,
            })
    }
}

fn canvas_handle(kind: HandleKind) -> CanvasHandle {
    match kind {
        HandleKind::ModifierControl(ControlPointId(index)) => {
            CanvasHandle::Radius(Corner::ALL[(index as usize).min(3)])
        }
        HandleKind::ResizeCorner(corner) => CanvasHandle::ResizeCorner(corner),
        HandleKind::ResizeEdge(edge) => CanvasHandle::ResizeEdge(edge),
        HandleKind::Rotate(corner) => CanvasHandle::Rotate(corner),
    }
}

fn quad_contains(quad: &[Vec2; 4], p: Vec2) -> bool {
    let mut sign = 0.0f32;
    for i in 0..4 {
        let (a, b) = (quad[i], quad[(i + 1) % 4]);
        let cross = (b.x() - a.x()) * (p.y() - a.y()) - (b.y() - a.y()) * (p.x() - a.x());
        if cross != 0.0 {
            if sign == 0.0 {
                sign = cross.signum();
            } else if cross.signum() != sign {
                return false;
            }
        }
    }
    sign != 0.0
}

fn view_length(viewport: &Viewport, a: Vec2, b: Vec2) -> Option<f32> {
    let view = viewport.view();
    let (a, b) = (view.apply(a).ok()?, view.apply(b).ok()?);
    Some((b.x() - a.x()).hypot(b.y() - a.y()))
}

/// 선택 node들의 핸들 layer. `primary`는 다중 선택 상자 핸들이 조작할 node입니다.
pub fn build_handles(
    targets: &[HandleTarget],
    primary: Option<StableId>,
    viewport: &Viewport,
) -> HandleLayer {
    let mut out = HandleLayer {
        layer: TransientLayer::new(),
        selection_box: None,
        bodies: targets
            .iter()
            .filter_map(|t| Some((t.node, t.quad()?)))
            .collect(),
        radius_points: [None; 4],
    };
    let (quad, owner, single) = match targets {
        [] => return out,
        [only] => match only.quad() {
            Some(quad) => (quad, only.node, Some(only)),
            None => return out,
        },
        many => {
            let Some(bounds) = many
                .iter()
                .filter_map(|t| Aabb::from_points(t.quad()?))
                .reduce(|a, b| a.union(&b))
            else {
                return out;
            };
            let Some(rect) = aabb_rect(&bounds) else {
                return out;
            };
            let owner = primary
                .filter(|p| many.iter().any(|t| t.node == *p))
                .unwrap_or(many[many.len() - 1].node);
            (local_quad(&rect), owner, None)
        }
    };
    out.selection_box = Some(quad);
    let (Some(width), Some(height)) = (
        view_length(viewport, quad[0], quad[1]),
        view_length(viewport, quad[0], quad[3]),
    ) else {
        return out;
    };
    let short = width.min(height);
    let axes = ResizeAxes::of(&quad);
    let push = |layer: &mut TransientLayer, kind: HandleKind, shape: Option<HandleShape>| {
        if let Some(shape) = shape {
            layer.push(TransientHandle {
                kind,
                target: owner,
                shape,
            });
        }
    };
    for corner in Corner::ALL {
        push(
            &mut out.layer,
            HandleKind::Rotate(corner),
            HandleShape::outside_corner(quad, corner, ROTATE_RADIUS_PT).ok(),
        );
    }
    if short >= HIDE_RESIZE_BELOW_PT {
        if short >= HIDE_EDGES_BELOW_PT {
            for (i, edge) in Edge::ALL.into_iter().enumerate() {
                if axes.edge(edge) {
                    push(
                        &mut out.layer,
                        HandleKind::ResizeEdge(edge),
                        HandleShape::segment(quad[i], quad[(i + 1) % 4], EDGE_HALF_WIDTH_PT).ok(),
                    );
                }
            }
        }
        if axes.corner() {
            for (i, corner) in Corner::ALL.into_iter().enumerate() {
                push(
                    &mut out.layer,
                    HandleKind::ResizeCorner(corner),
                    HandleShape::square(quad[i], CORNER_HALF_PT).ok(),
                );
            }
        }
    }
    if let Some(target) = single.filter(|_| short >= RADIUS_MIN_SIDE_PT) {
        if let Some(radius) = target.radius {
            let points = radius_points(target, radius, width, height);
            for (i, point) in points.iter().enumerate() {
                let world = point.and_then(|local| target.world.apply(local).ok());
                out.radius_points[i] = world;
                push(
                    &mut out.layer,
                    HandleKind::ModifierControl(ControlPointId(i as u64)),
                    world.and_then(|w| HandleShape::circle(w, RADIUS_HANDLE_PT).ok()),
                );
            }
        }
    }
    out
}

/// 반경 핸들 local 위치. `width`·`height`는 상자 변의 화면 길이입니다.
fn radius_points(
    target: &HandleTarget,
    radius: (f32, f32, f32, f32),
    width: f32,
    height: f32,
) -> [Option<Vec2>; 4] {
    let (x, y) = (target.rect.origin().x(), target.rect.origin().y());
    let (w, h) = (target.rect.size().width(), target.rect.size().height());
    if w <= 0.0 || h <= 0.0 || width <= 0.0 || height <= 0.0 {
        return [None; 4];
    }
    // 화면 pt → local 단위.
    let (inset_x, inset_y) = (RADIUS_INSET_PT * w / width, RADIUS_INSET_PT * h / height);
    let radii = [radius.0, radius.1, radius.2, radius.3];
    let corners = [
        (x, y, 1.0),
        (x + w, y, -1.0),
        (x + w, y + h, -1.0),
        (x, y + h, 1.0),
    ];
    let mut out = [None; 4];
    for (i, ((cx, cy, sx), r)) in corners.into_iter().zip(radii).enumerate() {
        let sy = if i < 2 { 1.0 } else { -1.0 };
        let dx = r.max(inset_x).min(w / 2.0);
        let dy = r.max(inset_y).min(h / 2.0);
        out[i] = Vec2::new(cx + sx * dx, cy + sy * dy).ok();
    }
    out
}
