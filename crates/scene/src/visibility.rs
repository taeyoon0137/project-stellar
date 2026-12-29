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
//!
//! ## 비용 (ADR-0169)
//!
//! frame마다 화면 안 node 수만큼 일하므로 node마다 하는 일을 줄였습니다. 결과는 아래 정의를 그대로 계산한 값과
//! 같습니다(시험으로 확인).
//!
//! - node world 그리기 영역은 다시 계산하지 않고 공간 인덱스가 담은 bounds를 씁니다. 인덱스는 build·refresh에서
//!   node마다 [`SceneNode::world_render_bounds`]를 담으므로 같은 값입니다.
//! - clip stack bounds는 저장소(구조 공유)마다 한 번만 계산합니다. 형제 node는 같은 stack을, 자식은 부모 stack에
//!   clip 하나를 더한 stack을 쓰므로, 바깥 stack 결과에 가장 안쪽 clip 하나만 더 교차합니다. 교집합은 축마다
//!   최댓값·최솟값이라 순서와 무관하게 같습니다.
//! - clip AABB 변환은 [`Aabb::transformed`]와 같은 계산(같은 꼭짓점 순서·변환·합집합)을 목록 할당 없이 합니다.

use std::fmt;
use std::sync::Arc;

use stellar_core_types::value::{Size2, Transform2D, Vec2};

use crate::bounds::{path_control_bounds, Aabb};
use crate::node::{SceneNode, Visibility, ZOrder};
use crate::source::FastMap;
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

/// [`Aabb::transformed`]입니다. render graph clip 분석(renderer-core)도 같은 계산을 씁니다(ADR-0169).
pub fn transformed_bounds(aabb: &Aabb, transform: &Transform2D) -> Option<Aabb> {
    aabb.transformed(transform)
}

/// clip 하나의 world AABB. 비유한이면 `None`.
pub fn clip_shape_world_bounds(clip: &ClipShape) -> Option<Aabb> {
    match clip {
        ClipShape::Rect {
            rect, transform, ..
        } => transformed_bounds(&Aabb::from_rect(*rect), transform),
        ClipShape::Path {
            geometry,
            transform,
            ..
        } => transformed_bounds(&path_control_bounds(geometry)?, transform),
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

/// 바깥 stack의 bounds `outer`에 clip 하나를 더 교차합니다. [`clip_world_bounds`]를 바깥 → 안 순서로 한 단계씩
/// 계산한 것이고, 교집합은 축마다 최댓값·최솟값이라 안 → 바깥 순서로 계산한 결과와 같습니다.
fn push_clip_bounds(outer: ClipBounds, clip: &ClipShape) -> ClipBounds {
    let Some(bounds) = clip_shape_world_bounds(clip) else {
        return ClipBounds::Empty;
    };
    match outer {
        ClipBounds::Unclipped => ClipBounds::Bounded(bounds),
        ClipBounds::Bounded(acc) => acc
            .intersection(&bounds)
            .map_or(ClipBounds::Empty, ClipBounds::Bounded),
        ClipBounds::Empty => ClipBounds::Empty,
    }
}

/// 한 번의 가시 후보 계산 동안 clip stack 저장소별 bounds memo. 주소는 index가 stack을 붙잡고 있는 동안만 씁니다.
struct ClipBoundsMemo<'a> {
    known: FastMap<usize, ClipBounds>,
    /// 바로 앞 조회(형제 node는 연속으로 같은 stack을 묻습니다).
    last: Option<(usize, ClipBounds)>,
    /// 아직 모르는 stack(안 → 바깥), 조회마다 다시 씀.
    pending: Vec<&'a ClipStackRef>,
}

impl<'a> ClipBoundsMemo<'a> {
    /// `stacks`개쯤의 서로 다른 stack을 담을 memo.
    fn with_capacity(stacks: usize) -> ClipBoundsMemo<'a> {
        ClipBoundsMemo {
            known: FastMap::with_capacity_and_hasher(stacks, Default::default()),
            last: None,
            pending: Vec::new(),
        }
    }

    /// [`clip_world_bounds`]와 같은 값. 바깥 stack 결과를 다시 씁니다.
    fn bounds(&mut self, clip: &'a ClipStackRef) -> ClipBounds {
        let addr = clip.storage_addr();
        if addr == 0 {
            return ClipBounds::Unclipped;
        }
        if let Some((last, bounds)) = self.last {
            if last == addr {
                return bounds;
            }
        }
        if let Some(bounds) = self.known.get(&addr).copied() {
            self.last = Some((addr, bounds));
            return bounds;
        }
        // 이미 아는 바깥 stack(또는 빈 stack)까지 거슬러 올라간 뒤 바깥 → 안으로 clip을 하나씩 더합니다.
        self.pending.clear();
        let mut current = clip;
        let mut acc = loop {
            let at = current.storage_addr();
            if at == 0 {
                break ClipBounds::Unclipped;
            }
            if let Some(bounds) = self.known.get(&at).copied() {
                break bounds;
            }
            self.pending.push(current);
            match current.outer() {
                Some(outer) => current = outer,
                None => break ClipBounds::Unclipped,
            }
        };
        while let Some(stack) = self.pending.pop() {
            if let Some(shape) = stack.innermost() {
                acc = push_clip_bounds(acc, shape);
            }
            self.known.insert(stack.storage_addr(), acc);
        }
        self.last = Some((addr, acc));
        acc
    }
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

/// One spatial query in paint order, including hidden and clipped nodes for exact counts.
#[derive(Debug, Clone)]
pub(crate) struct VisibleRegion {
    area: Aabb,
    entries: Vec<(ZOrder, Aabb, Candidate)>,
    last: Option<Aabb>,
    pub(crate) list: DrawList,
    pub(crate) paint: Option<Vec<u32>>,
    pub(crate) order: Arc<()>,
}

#[derive(Debug, Clone)]
struct Candidate {
    node: Arc<SceneNode>,
    coverage: Coverage,
}

#[derive(Debug, Clone, Copy)]
enum Coverage {
    Hidden,
    Clipped,
    Visible(Aabb),
}

impl Candidate {
    // None means the grid would not return this entry at all. Hidden and
    // clipped candidates still contribute to the per-frame counts.
    fn in_view(&self, bounds: Aabb, view: &Aabb) -> Option<Coverage> {
        if !bounds.intersects(view) {
            return None;
        }
        Some(match self.coverage {
            Coverage::Visible(b) => b
                .intersection(view)
                .map_or(Coverage::Clipped, Coverage::Visible),
            other => other,
        })
    }

    fn new(node: &Arc<SceneNode>, bounds: Aabb, clip: impl FnOnce() -> ClipBounds) -> Self {
        let coverage = if node.hit().visibility == Visibility::Hidden {
            Coverage::Hidden
        } else {
            match clip() {
                ClipBounds::Unclipped => Coverage::Visible(bounds),
                ClipBounds::Bounded(clip) => bounds
                    .intersection(&clip)
                    .map_or(Coverage::Clipped, Coverage::Visible),
                ClipBounds::Empty => Coverage::Clipped,
            }
        };
        Self {
            node: Arc::clone(node),
            coverage,
        }
    }
}

impl VisibleRegion {
    pub(crate) fn exact(area: Aabb, (list, paint): (DrawList, Vec<u32>)) -> Self {
        Self {
            area,
            entries: Vec::new(),
            last: Some(area),
            paint: Some(paint),
            order: Arc::new(()),
            list,
        }
    }

    pub(crate) fn new(index: &SceneSpatialIndex, view: Aabb) -> Self {
        // A quarter of the short side bounds the extra area on long, thin views.
        let area = view.expanded(view.width().min(view.height()) * 0.25);
        let mut keys = Vec::new();
        index.query_rect(&area, &mut keys);
        let mut clips = ClipBoundsMemo::with_capacity(keys.len() / 4);
        let mut entries = Vec::with_capacity(keys.len());
        let excluded = index.clipped_motion(&area);
        for z in keys {
            let clipped = excluded.as_ref().is_some_and(|range| range.contains(&z));
            let node = if clipped {
                index.base_node(z)
            } else {
                index.node(z)
            };
            if let (Some(bounds), Some(node)) = (index.bounds_of(z), node) {
                let candidate = Candidate::new(node, bounds, || {
                    if clipped {
                        ClipBounds::Empty
                    } else {
                        clips.bounds(node.clip())
                    }
                });
                entries.push((z, bounds, candidate));
            }
        }
        sort_by_z(&mut entries);
        Self {
            area,
            entries,
            last: None,
            order: Arc::new(()),
            list: DrawList::default(),
            paint: None,
        }
    }

    pub(crate) fn covers(&self, view: Aabb) -> bool {
        if self.entries.is_empty() {
            return self.area == view;
        }
        self.area.min_x() <= view.min_x()
            && self.area.min_y() <= view.min_y()
            && self.area.max_x() >= view.max_x()
            && self.area.max_y() >= view.max_y()
            // Requery after a large zoom-in. Otherwise a previous overview
            // keeps the entire document in the hot loop for a tiny viewport.
            && self.area.width() <= view.width() * 3.0
            && self.area.height() <= view.height() * 3.0
    }

    /// A projected subtree can enter or leave the query without individual index updates.
    pub(crate) fn overlaps_motion(&self, node: &SceneNode) -> bool {
        node.translation().is_some_and(|(_, bounds, dx, dy)| {
            self.area.intersects(&bounds) || self.area.intersects(&bounds.translated(dx, dy))
        })
    }

    /// Clone the sorted candidates once when alternating between scenes
    /// with identical indexed bounds. Entries outside this area cannot enter.
    pub(crate) fn with_same_bounds<'a>(
        &self,
        changes: impl Iterator<Item = &'a Arc<SceneNode>>,
    ) -> Option<Self> {
        if self.entries.is_empty() || self.entries.len() > 65_536 {
            return None;
        }
        let mut entries = self.entries.clone();
        for node in changes {
            if let Ok(i) = entries.binary_search_by_key(&node.z(), |e| e.0) {
                let (_, bounds, candidate) = &mut entries[i];
                *candidate = Candidate::new(node, *bounds, || clip_world_bounds(node.clip()));
            }
        }
        Some(Self {
            area: self.area,
            entries,
            last: None,
            order: Arc::new(()),
            list: DrawList::default(),
            paint: None,
        })
    }

    /// A newly entering node or a lost index entry requires a fresh query.
    pub(crate) fn refresh(&mut self, node: &Arc<SceneNode>, bounds: Option<Aabb>) -> bool {
        if self.entries.is_empty() {
            return false;
        }
        let Ok(i) = self.entries.binary_search_by_key(&node.z(), |e| e.0) else {
            return bounds.is_none_or(|b| !self.area.intersects(&b));
        };
        let Some(bounds) = bounds else { return false };
        let candidate = Candidate::new(node, bounds, || clip_world_bounds(node.clip()));
        if let Some(view) = self.last {
            let (z, old_bounds, previous) = &self.entries[i];
            match (
                previous.in_view(*old_bounds, &view),
                candidate.in_view(bounds, &view),
            ) {
                (Some(Coverage::Visible(_)), Some(Coverage::Visible(visible_bounds))) => {
                    // Membership and counters are unchanged. Replace exactly
                    // this draw item, including the scene identity.
                    let Ok(slot) = self.list.items.binary_search_by_key(z, |item| item.z) else {
                        return false;
                    };
                    let item = &mut self.list.items[slot];
                    item.node = Arc::clone(node);
                    item.visible_bounds = visible_bounds;
                }
                (None, None)
                | (Some(Coverage::Hidden), Some(Coverage::Hidden))
                | (Some(Coverage::Clipped), Some(Coverage::Clipped)) => {}
                _ => self.last = None,
            }
        }
        self.entries[i] = (node.z(), bounds, candidate);
        true
    }

    pub(crate) fn draw(&mut self, view: Aabb) -> &DrawList {
        if self.last == Some(view) {
            return &self.list;
        }
        // A full redraw may change membership. Keep an issued order key
        // alive only across refreshes that preserved every slot.
        if Arc::get_mut(&mut self.order).is_none() {
            self.order = Arc::new(());
        }
        let mut stats = CullStats::default();
        let items = &mut self.list.items;
        let mut count = 0;
        for (z, bounds, candidate) in &self.entries {
            let Some(coverage) = candidate.in_view(*bounds, &view) else {
                continue;
            };
            stats.candidates += 1;
            let visible_bounds = match coverage {
                Coverage::Hidden => {
                    stats.hidden += 1;
                    continue;
                }
                Coverage::Clipped => {
                    stats.clipped += 1;
                    continue;
                }
                Coverage::Visible(bounds) => bounds,
            };
            if let Some(item) = items.get_mut(count) {
                if !Arc::ptr_eq(&item.node, &candidate.node) {
                    item.node = Arc::clone(&candidate.node);
                    item.z = *z;
                }
                item.visible_bounds = visible_bounds;
            } else {
                items.push(DrawItem {
                    z: *z,
                    node: Arc::clone(&candidate.node),
                    visible_bounds,
                });
            }
            count += 1;
        }
        items.truncate(count);
        self.list.stats = stats;
        self.last = Some(view);
        &self.list
    }
}

/// viewport와 clip bounds로 가시 후보를 계산합니다.
///
/// node world 그리기 영역은 공간 인덱스가 담은 bounds(build·refresh 때 [`SceneNode::world_render_bounds`])를 쓰고,
/// clip stack bounds는 저장소마다 한 번만 계산합니다(모듈 문서 "비용").
pub fn visible_candidates(index: &SceneSpatialIndex, viewport: &Viewport) -> DrawList {
    let area = viewport.world_bounds();
    let mut candidates = Vec::new();
    index.query_rect(&area, &mut candidates);
    select_candidates(index, area, candidates)
}

pub(crate) fn select_candidates(
    index: &SceneSpatialIndex,
    area: Aabb,
    candidates: Vec<ZOrder>,
) -> DrawList {
    // 형제 node는 stack을 같이 쓰므로 서로 다른 stack은 후보보다 훨씬 적습니다.
    let mut clips = ClipBoundsMemo::with_capacity(candidates.len() / 4);
    let mut stats = CullStats {
        candidates: candidates.len(),
        ..CullStats::default()
    };
    let mut accepted: Vec<(ZOrder, Aabb, &Arc<SceneNode>)> = Vec::with_capacity(candidates.len());
    let excluded = index.clipped_motion(&area);
    for z in candidates {
        if excluded.as_ref().is_some_and(|range| range.contains(&z)) {
            if index
                .base_node(z)
                .is_some_and(|node| node.hit().visibility == Visibility::Hidden)
            {
                stats.hidden += 1;
            } else {
                stats.clipped += 1;
            }
            continue;
        }
        let Some(node) = index.node(z) else {
            continue;
        };
        if node.hit().visibility == Visibility::Hidden {
            stats.hidden += 1;
            continue;
        }
        let Some(on_screen) = index
            .bounds_of(z)
            .and_then(|bounds| bounds.intersection(&area))
        else {
            stats.outside += 1;
            continue;
        };
        let visible = match clips.bounds(node.clip()) {
            ClipBounds::Unclipped => Some(on_screen),
            ClipBounds::Bounded(clip) => on_screen.intersection(&clip),
            ClipBounds::Empty => None,
        };
        match visible {
            Some(visible_bounds) => accepted.push((z, visible_bounds, node)),
            None => stats.clipped += 1,
        }
    }
    sort_by_z(&mut accepted);
    DrawList {
        items: accepted
            .into_iter()
            .map(|(z, visible_bounds, node)| DrawItem {
                z,
                node: Arc::clone(node),
                visible_bounds,
            })
            .collect(),
        stats,
    }
}

/// 자리 표 크기가 항목 수의 이 배수(+ 여유)를 넘으면 비교 정렬을 씁니다.
const MAX_SLOTS_PER_ITEM: u64 = 4;

/// 가시 후보를 z 오름차순으로 정렬합니다. z는 인덱스 key라 서로 다르고, scene 안에서 1부터 거의 연속입니다. 그래서
/// z 범위가 항목 수와 비슷하면 z 자리 표에 놓아 한 번에 읽고(비교 정렬 없음), 범위가 넓으면 비교 정렬합니다. 결과는
/// 같습니다(ADR-0169).
fn sort_by_z<T>(items: &mut Vec<(ZOrder, Aabb, T)>) {
    let (Some(min), Some(max)) = (
        items.iter().map(|(z, _, _)| z.0).min(),
        items.iter().map(|(z, _, _)| z.0).max(),
    ) else {
        return;
    };
    let span = max - min;
    let limit = (items.len() as u64).saturating_mul(MAX_SLOTS_PER_ITEM) + 1_024;
    let Some(len) = (span < limit)
        .then(|| usize::try_from(span + 1).ok())
        .flatten()
    else {
        items.sort_unstable_by_key(|(z, _, _)| *z);
        return;
    };
    let mut slots: Vec<Option<(ZOrder, Aabb, T)>> = Vec::with_capacity(len);
    slots.resize_with(len, || None);
    for item in items.drain(..) {
        // min..=max 안이라 범위 안이고, 인덱스 key는 서로 달라 자리가 겹치지 않습니다.
        let at = (item.0 .0 - min) as usize;
        debug_assert!(slots[at].is_none(), "가시 후보 z가 겹침");
        slots[at] = Some(item);
    }
    items.extend(slots.into_iter().flatten());
}

/// world 점을 view(화면) 좌표로 옮깁니다(입력·overlay 계산 보조).
pub fn world_to_view(viewport: &Viewport, point: Vec2) -> Option<Vec2> {
    viewport.view().apply(point).ok()
}
