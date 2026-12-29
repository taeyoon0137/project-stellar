//! 적합성 fixture용 fill tessellator: 가로 band 사다리꼴 분해 (ADR-0102 결정 6).
//!
//! 제품 fill tessellator가 아직 없어(XI.6.1은 interface만) harness가 쓰는 [`FillTessellator`] 구현입니다.
//!
//! 1. path를 subpath마다 닫힌 다각형으로 평탄화합니다(cubic은 균등 분할, 분할 수는 control polygon 길이와 허용
//!    오차로 정함). 열린 subpath는 fill 규칙대로 시작점으로 닫습니다.
//! 2. 수평이 아닌 변을 모으고, 정점 y와 변끼리 교차하는 y를 모두 band 경계로 둡니다. band 안에서는 변이 교차하지
//!    않으므로 x 순서가 고정됩니다.
//! 3. band마다 band 중간 높이의 x 순서로 변을 훑어 winding을 누적하고, fill 규칙(nonzero·evenodd)으로 안쪽인 구간을
//!    사다리꼴(삼각형 2개)로 냅니다.
//!
//! 결과 삼각형은 서로 겹치지 않으므로(경계만 공유) premultiplied over로 바로 그려도 pixel마다 한 번 칠해집니다.
//! 변 수가 [`MAX_EDGES`]를 넘으면 교차 계산이 제곱 비용이라 [`TessellationError::TooComplex`]입니다.
//!
//! stroke tessellator(XI.6.2)의 내부 평탄화와는 별도 구현입니다. 두 평탄화를 합치는 정리는 ADR-0102 Consequences의
//! 후속입니다.

use stellar_scene::geometry::{FillRule, PathCommand, PathGeometry};
use stellar_scene::{Transform2D, Vec2};

use crate::tessellation::{FillMesh, FillStyle, FillTessellator, TessellationError};

/// 평탄화 뒤 변 수 상한.
pub const MAX_EDGES: usize = 4096;

/// cubic 하나의 최대 분할 수.
const MAX_CUBIC_STEPS: u32 = 256;

/// 가로 band 사다리꼴 분해 fill tessellator(모듈 문서).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SweepFillTessellator;

impl FillTessellator for SweepFillTessellator {
    fn tessellate_fill(
        &self,
        path: &PathGeometry,
        style: &FillStyle,
    ) -> Result<FillMesh, TessellationError> {
        let mut sweep = Sweep::default();
        sweep.flatten(path.commands(), f64::from(style.tolerance.get()), None)?;
        let capacity = sweep.edges.len();
        let mut vertices = Vec::with_capacity(capacity * 4);
        let mut indices = Vec::with_capacity(capacity * 6);
        sweep.bands(
            style.fill_rule,
            |_, _| true,
            |quad| push_quad(&mut vertices, &mut indices, quad),
        )?;
        FillMesh::new(vertices, indices)
    }
}

#[derive(Debug, Clone, Copy)]
struct Edge {
    /// 위쪽 끝(y 작은 쪽).
    top: (f64, f64),
    /// 아래쪽 끝.
    bottom: (f64, f64),
    /// 원래 방향이 y 증가면 +1, 감소면 −1.
    winding: i32,
}

impl Edge {
    fn x_at(&self, y: f64) -> f64 {
        let (x0, y0) = self.top;
        let (x1, y1) = self.bottom;
        if y1 == y0 {
            return x0;
        }
        x0 + (x1 - x0) * (y - y0) / (y1 - y0)
    }
}

/// Scratch space lasts for one batch of primitives. Emit edges as each
/// curve is flattened instead of allocating point arrays per contour.
#[derive(Default)]
pub(super) struct Sweep {
    edges: Vec<Edge>,
    contours: usize,
    ys: Vec<f64>,
    starts: Vec<(f64, usize)>,
    active: Vec<(f64, usize)>,
}

type Point = (f64, f64);

impl Sweep {
    fn edge(&mut self, a: Point, b: Point) -> Result<(), TessellationError> {
        if a.1 == b.1 {
            return Ok(());
        }
        if self.edges.len() >= MAX_EDGES {
            return Err(TessellationError::TooComplex { limit: MAX_EDGES });
        }
        let (top, bottom, winding) = if a.1 < b.1 { (a, b, 1) } else { (b, a, -1) };
        self.edges.push(Edge {
            top,
            bottom,
            winding,
        });
        Ok(())
    }

    pub(super) fn flatten(
        &mut self,
        path: &[PathCommand],
        tolerance: f64,
        transform: Option<&Transform2D>,
    ) -> Result<(), TessellationError> {
        self.edges.clear();
        self.contours = 0;
        let project = |v: Vec2| {
            let p = if let Some(t) = transform {
                t.apply(v).map_err(|_| TessellationError::Failed {
                    reason: "non-finite device coordinate",
                })?
            } else {
                v
            };
            Ok::<_, TessellationError>((f64::from(p.x()), f64::from(p.y())))
        };
        let tolerance = if tolerance.is_finite() && tolerance > 0.0 {
            tolerance
        } else {
            0.25
        };
        // Validated paths start each subpath with MoveTo, including after
        // Close. A fill implicitly closes open contours. Defer the first
        // edge until there are enough points for a polygon.
        let mut start = (0.0, 0.0);
        let mut last = start;
        let mut points = 0usize;
        let line = |s: &mut Self, n: &mut usize, from, to, first| {
            if *n == 2 {
                s.edge(first, from)?;
            }
            if *n >= 2 {
                s.edge(from, to)?;
            }
            *n += 1;
            Ok::<_, TessellationError>(())
        };
        for &command in path {
            match command {
                PathCommand::MoveTo(to) => {
                    if points >= 3 {
                        self.edge(last, start)?;
                        self.contours += 1;
                    }
                    start = project(to)?;
                    last = start;
                    points = 1;
                }
                PathCommand::LineTo(to) => {
                    let p = project(to)?;
                    line(self, &mut points, last, p, start)?;
                    last = p;
                }
                PathCommand::CubicTo { c1, c2, to } => {
                    let p0 = last;
                    let (p1, p2, p3) = (project(c1)?, project(c2)?, project(to)?);
                    let dist = |a: (f64, f64), b: (f64, f64)| {
                        ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
                    };
                    let length = dist(p0, p1) + dist(p1, p2) + dist(p2, p3);
                    let steps =
                        ((length / tolerance).sqrt().ceil() as u32).clamp(1, MAX_CUBIC_STEPS);
                    for i in 1..=steps {
                        let t = f64::from(i) / f64::from(steps);
                        let u = 1.0 - t;
                        let b0 = u * u * u;
                        let b1 = 3.0 * u * u * t;
                        let b2 = 3.0 * u * t * t;
                        let b3 = t * t * t;
                        let p = (
                            b0 * p0.0 + b1 * p1.0 + b2 * p2.0 + b3 * p3.0,
                            b0 * p0.1 + b1 * p1.1 + b2 * p2.1 + b3 * p3.1,
                        );
                        line(self, &mut points, last, p, start)?;
                        last = p;
                    }
                }
                PathCommand::Close => {}
            }
        }
        if points >= 3 {
            self.edge(last, start)?;
            self.contours += 1;
        }
        Ok(())
    }
}

/// 두 변이 y 범위 안에서 교차하는 y.
fn crossing_y(a: &Edge, b: &Edge) -> Option<f64> {
    // The caller walks overlapping edges in top-to-bottom order.
    let (x, y0) = b.top;
    let y1 = a.bottom.1.min(b.bottom.1);
    let d0 = a.x_at(y0) - x;
    let d1 = a.x_at(y1) - b.x_at(y1);
    split_at(y0, y1, d0, d1)
}

fn split_at(y0: f64, y1: f64, d0: f64, d1: f64) -> Option<f64> {
    if (d0 > 0.0 && d1 < 0.0) || (d0 < 0.0 && d1 > 0.0) {
        let t = d0 / (d0 - d1);
        Some(y0 + (y1 - y0) * t)
    } else {
        None
    }
}

/// A closed contour with a single change from ascending to descending
/// consists of two chains monotone in y. Each band then contains exactly
/// two active edges. This includes rounded boxes and ellipses. Keep original
/// edge indices for ties and split crossings even for self-intersecting paths.
fn monotone_start(edges: &[Edge]) -> Option<usize> {
    let mut previous = edges.last()?.winding;
    let mut start = None;
    for (index, edge) in edges.iter().enumerate() {
        if previous < 0 && edge.winding > 0 && start.replace(index).is_some() {
            return None;
        }
        previous = edge.winding;
    }
    start
}

fn sweep_chains(
    edges: &[Edge],
    start: usize,
    keep: impl Fn(f64, f64) -> bool,
    mut emit: impl FnMut([(f64, f64); 4]) -> Result<(), TessellationError>,
) -> Result<(), TessellationError> {
    let mut i = start;
    let mut j = if start == 0 {
        edges.len() - 1
    } else {
        start - 1
    };
    let mut y = edges[i].top.1;
    let mut remaining = edges.len();
    while remaining > 0 {
        let a = &edges[i];
        let b = &edges[j];
        let bottom = a.bottom.1.min(b.bottom.1);
        // A rejected interval contains no sample, even if its edges
        // cross. Reuse both sets of endpoints for splitting and emission.
        if keep(y, bottom) {
            let mut band = |(a0, b0, y0), (a1, b1, y1)| {
                let mid = (y0 + y1) * 0.5;
                let order = a.x_at(mid).total_cmp(&b.x_at(mid)).then(i.cmp(&j));
                if order.is_lt() {
                    emit([(a0, y0), (b0, y0), (b1, y1), (a1, y1)])
                } else {
                    emit([(b0, y0), (a0, y0), (a1, y1), (b1, y1)])
                }
            };
            let row = |y| (a.x_at(y), b.x_at(y), y);
            let top = row(y);
            let end = row(bottom);
            let split = split_at(y, bottom, top.0 - top.1, end.0 - end.1);
            if let Some(at) = split.filter(|&at| y < at && at < bottom) {
                let middle = row(at);
                if keep(y, at) {
                    band(top, middle)?;
                }
                if keep(at, bottom) {
                    band(middle, end)?;
                }
            } else {
                band(top, end)?;
            }
        }
        y = bottom;
        if a.bottom.1 == bottom {
            i = if i + 1 == edges.len() { 0 } else { i + 1 };
            remaining -= 1;
        }
        if b.bottom.1 == bottom {
            j = if j == 0 { edges.len() - 1 } else { j - 1 };
            remaining -= 1;
        }
    }
    Ok(())
}

impl Sweep {
    /// Emit trapezoids before rounding positions to the vertex buffer format.
    /// A rejected y interval must contain no samples in any subinterval.
    pub(super) fn bands(
        &mut self,
        rule: FillRule,
        keep: impl Fn(f64, f64) -> bool,
        mut emit: impl FnMut([(f64, f64); 4]) -> Result<(), TessellationError>,
    ) -> Result<(), TessellationError> {
        let Self {
            edges,
            contours,
            ys,
            starts,
            active,
        } = self;
        if *contours == 1 {
            if let Some(start) = monotone_start(edges) {
                return sweep_chains(edges, start, keep, emit);
            }
        }
        // Sort each edge by its top. Within a closed contour an end
        // that is not another edge's top is a local maximum of y. At
        // this vertex a positive edge is followed by a negative one
        // (possibly across horizontal edges or a contour boundary).
        ys.clear();
        starts.clear();
        for (i, edge) in edges.iter().enumerate() {
            starts.push((edge.top.1, i));
            if edge.winding > 0
                && !edges
                    .get(i + 1)
                    .is_some_and(|next| next.top.1 == edge.bottom.1)
            {
                ys.push(edge.bottom.1);
            }
        }
        starts.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        for (at, &(_, i)) in starts.iter().enumerate() {
            for &(y, j) in &starts[at + 1..] {
                if y >= edges[i].bottom.1 {
                    break;
                }
                if let Some(y) = crossing_y(&edges[i], &edges[j]) {
                    ys.push(y);
                }
            }
        }
        // Merge the sorted starts with just the maxima and crossings.
        ys.sort_unstable_by(f64::total_cmp);
        let (mut start, mut stop, mut next) = (0, 0, 0);
        active.clear();
        let mut bottom = f64::NEG_INFINITY;
        while start < starts.len() || stop < ys.len() {
            let y0 = bottom;
            let a = starts.get(start).map_or(f64::INFINITY, |v| v.0);
            let b = ys.get(stop).copied().unwrap_or(f64::INFINITY);
            bottom = a.min(b);
            start += usize::from(a <= b);
            stop += usize::from(b <= a);
            let y1 = bottom;
            // At the next retained interval, advance directly to its active
            // edges. Short-lived edges from skipped intervals cannot contribute.
            if y1 <= y0 || !y0.is_finite() || !keep(y0, y1) {
                continue;
            }
            let mid = (y0 + y1) * 0.5;
            active.retain(|&(_, i)| edges[i].bottom.1 >= y1);
            while let Some(&(start, i)) = starts.get(next) {
                if start > y0 {
                    break;
                }
                if edges[i].bottom.1 >= y1 {
                    active.push((0.0, i));
                }
                next += 1;
            }
            for (x, i) in active.iter_mut() {
                *x = edges[*i].x_at(mid);
            }
            active.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let mut winding = 0i32;
            for pair in 0..active.len() {
                let edge = &edges[active[pair].1];
                winding += edge.winding;
                let inside = match rule {
                    FillRule::NonZero => winding != 0,
                    FillRule::EvenOdd => winding % 2 != 0,
                };
                if !inside || pair + 1 >= active.len() {
                    continue;
                }
                let right = &edges[active[pair + 1].1];
                let quad = [
                    (edge.x_at(y0), y0),
                    (right.x_at(y0), y0),
                    (right.x_at(y1), y1),
                    (edge.x_at(y1), y1),
                ];
                emit(quad)?;
            }
        }
        Ok(())
    }
}

fn push_quad(
    vertices: &mut Vec<Vec2>,
    indices: &mut Vec<u32>,
    quad: [(f64, f64); 4],
) -> Result<(), TessellationError> {
    let base = vertices.len() as u32;
    for (x, y) in quad {
        vertices.push(
            Vec2::new(x as f32, y as f32).map_err(|_| TessellationError::Failed {
                reason: "평탄화 좌표가 유한하지 않습니다",
            })?,
        );
    }
    let top_width = quad[1].0 - quad[0].0;
    let bottom_width = quad[2].0 - quad[3].0;
    if top_width > 0.0 {
        indices.extend_from_slice(&[base, base + 1, base + 2]);
    }
    if bottom_width > 0.0 {
        indices.extend_from_slice(&[base, base + 2, base + 3]);
    }
    if top_width <= 0.0 && bottom_width <= 0.0 {
        vertices.truncate(base as usize);
    }
    Ok(())
}
