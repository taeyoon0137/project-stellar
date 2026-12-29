//! world bounds 기반 공간 인덱스 (XI.3.1).
//!
//! [`SpatialIndex`]는 key마다 world [`Aabb`] 하나를 보관하고 사각형·점 질의로 교차 후보를 찾는
//! 인터페이스입니다. 가시성 culling(XI.3.2)과 hit test(XI.3.3)가 이 인터페이스만 사용합니다.
//!
//! 기본 구현 [`GridIndex`]는 **계층형 loose grid**입니다.
//!
//! - level `L`의 cell 크기는 `base_cell · 2^L`입니다(2의 거듭제곱 배라 나눗셈·floor가 정확).
//! - 항목은 최소·최대 꼭짓점 cell이 축마다 1칸 이내인 가장 작은 level에서, 최소 꼭짓점이 든
//!   cell 하나에만 저장됩니다. 그래서 항목은 그 cell에서 오른쪽·아래 이웃 cell까지만 걸칩니다.
//! - 질의는 level마다 `floor(min / size) - 1 ..= floor(max / size)` 범위 cell을 봅니다. 범위가
//!   그 level의 사용 중 cell 수보다 크면 사용 중 cell을 직접 훑습니다(축소 보기의 거대 viewport 대비).
//! - 가장 큰 level cell보다 큰 항목은 별도 목록에 두고 매 질의에서 검사합니다.
//! - insert·update·remove는 O(1) 평균(hash + swap-remove)이며 무한 canvas를 지원합니다.
//!
//! 질의 결과는 경계를 포함한 교차(닿기만 해도 포함)이고 **순서는 정하지 않습니다**. 순서가 필요한
//! 소비자(paint 순서, topmost hit)가 정렬합니다.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::hash::Hash;
use std::sync::{Arc, OnceLock};

use stellar_core_types::value::Vec2;

use crate::bounds::Aabb;
use crate::node::{SceneNode, ZOrder};
use crate::snapshot::SceneSnapshot;
use crate::source::{FastMap, FastSet};
use crate::visibility::{DrawList, Viewport, VisibleRegion};

/// 공간 인덱스 갱신 오류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpatialError {
    /// 이미 있는 key를 insert했습니다.
    DuplicateKey,
    /// 없는 key를 update했습니다.
    MissingKey,
}

impl fmt::Display for SpatialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SpatialError::DuplicateKey => f.write_str("공간 인덱스에 이미 있는 key입니다"),
            SpatialError::MissingKey => f.write_str("공간 인덱스에 없는 key입니다"),
        }
    }
}

impl std::error::Error for SpatialError {}

/// world bounds 기반 공간 인덱스 인터페이스.
pub trait SpatialIndex<K> {
    /// 새 key를 넣습니다. 이미 있으면 [`SpatialError::DuplicateKey`].
    fn insert(&mut self, key: K, bounds: Aabb) -> Result<(), SpatialError>;

    /// 있는 key의 bounds를 바꿉니다. 없으면 [`SpatialError::MissingKey`].
    fn update(&mut self, key: K, bounds: Aabb) -> Result<(), SpatialError>;

    /// key를 지우고 마지막 bounds를 돌려줍니다. 없으면 `None`.
    fn remove(&mut self, key: K) -> Option<Aabb>;

    /// `area`와 교차(경계 포함)하는 key를 `out`에 덧붙입니다(순서 미정).
    fn query_rect(&self, area: &Aabb, out: &mut Vec<K>);

    /// `point`를 포함(경계 포함)하는 key를 `out`에 덧붙입니다(순서 미정).
    fn query_point(&self, point: Vec2, out: &mut Vec<K>) {
        self.query_rect(&Aabb::point(point), out);
    }

    /// key의 현재 bounds.
    fn bounds_of(&self, key: K) -> Option<Aabb>;

    /// 항목 수.
    fn len(&self) -> usize;

    /// 비어 있으면 참입니다.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// level 수. level 23 cell은 기본 base(64)에서 약 5.4×10⁸ 논리 픽셀입니다.
const LEVELS: usize = 24;

/// 기본 level 0 cell 크기(논리 픽셀, 2의 거듭제곱).
pub const DEFAULT_BASE_CELL: f32 = 64.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Cell {
        level: usize,
        cell: (i64, i64),
        slot: usize,
    },
    Huge {
        slot: usize,
    },
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    bounds: Aabb,
    place: Place,
}

/// level 하나의 cell 좌표 → (key, bounds) 목록.
type CellMap<K> = HashMap<(i64, i64), Vec<(K, Aabb)>>;

/// 계층형 loose grid 공간 인덱스.
#[derive(Debug, Clone)]
pub struct GridIndex<K> {
    base_cell: f32,
    levels: Vec<CellMap<K>>,
    huge: Vec<(K, Aabb)>,
    entries: HashMap<K, Entry>,
}

impl<K: Copy + Eq + Hash> Default for GridIndex<K> {
    fn default() -> GridIndex<K> {
        GridIndex::new()
    }
}

/// `value / size`의 floor cell 좌표(saturate).
fn cell_coord(value: f32, size: f32) -> i64 {
    // f32 → i64 변환은 범위를 넘으면 saturate합니다.
    (value / size).floor() as i64
}

impl<K: Copy + Eq + Hash> GridIndex<K> {
    /// 기본 cell 크기([`DEFAULT_BASE_CELL`])의 빈 인덱스.
    pub fn new() -> GridIndex<K> {
        GridIndex::with_base_cell(DEFAULT_BASE_CELL)
    }

    /// level 0 cell 크기를 지정합니다. 2의 거듭제곱으로 내림하고 `[1, 2^20]`로 제한합니다.
    pub fn with_base_cell(base_cell: f32) -> GridIndex<K> {
        let clamped = if base_cell.is_finite() {
            base_cell.clamp(1.0, 1_048_576.0)
        } else {
            DEFAULT_BASE_CELL
        };
        // 2의 거듭제곱으로 내림(정확한 나눗셈 보장).
        let mut power = 1.0f32;
        while power * 2.0 <= clamped {
            power *= 2.0;
        }
        GridIndex {
            base_cell: power,
            levels: (0..LEVELS).map(|_| HashMap::new()).collect(),
            huge: Vec::new(),
            entries: HashMap::new(),
        }
    }

    /// level 0 cell 크기.
    pub const fn base_cell(&self) -> f32 {
        self.base_cell
    }

    fn cell_size(&self, level: usize) -> f32 {
        self.base_cell * (1u32 << level) as f32
    }

    /// bounds가 들어갈 위치(slot 제외)를 정합니다.
    ///
    /// 너비 계산의 반올림에 기대지 않고, 질의와 **같은** 단조 함수 `cell_coord`로 최소·최대
    /// 꼭짓점 cell이 축마다 1칸 이내인 가장 작은 level을 고릅니다. 그래서 질의 범위
    /// `cell(min) - 1 ..= cell(max)`가 교차 항목을 놓치지 않습니다.
    fn locate(&self, bounds: &Aabb) -> Option<(usize, (i64, i64))> {
        (0..LEVELS).find_map(|level| {
            let size = self.cell_size(level);
            let x0 = cell_coord(bounds.min_x(), size);
            let y0 = cell_coord(bounds.min_y(), size);
            let x1 = cell_coord(bounds.max_x(), size);
            let y1 = cell_coord(bounds.max_y(), size);
            (x1.saturating_sub(x0) <= 1 && y1.saturating_sub(y0) <= 1).then_some((level, (x0, y0)))
        })
    }

    fn place(&mut self, key: K, bounds: Aabb) -> Place {
        match self.locate(&bounds) {
            Some((level, cell)) => {
                let items = self.levels[level].entry(cell).or_default();
                items.push((key, bounds));
                Place::Cell {
                    level,
                    cell,
                    slot: items.len() - 1,
                }
            }
            None => {
                self.huge.push((key, bounds));
                Place::Huge {
                    slot: self.huge.len() - 1,
                }
            }
        }
    }

    /// `place`에서 항목을 빼고, 자리를 메운 항목의 slot을 고칩니다.
    fn unplace(&mut self, place: Place) {
        let moved = match place {
            Place::Cell { level, cell, slot } => {
                let Some(items) = self.levels[level].get_mut(&cell) else {
                    return;
                };
                items.swap_remove(slot);
                let moved = items.get(slot).map(|(key, _)| *key);
                if items.is_empty() {
                    self.levels[level].remove(&cell);
                }
                moved
            }
            Place::Huge { slot } => {
                self.huge.swap_remove(slot);
                self.huge.get(slot).map(|(key, _)| *key)
            }
        };
        if let Some(moved_key) = moved {
            if let Some(entry) = self.entries.get_mut(&moved_key) {
                match &mut entry.place {
                    Place::Cell { slot: s, .. } | Place::Huge { slot: s } => {
                        *s = match place {
                            Place::Cell { slot, .. } | Place::Huge { slot } => slot,
                        }
                    }
                }
            }
        }
    }

    fn scan(items: &[(K, Aabb)], area: &Aabb, out: &mut Vec<K>) {
        out.extend(
            items
                .iter()
                .filter(|(_, bounds)| bounds.intersects(area))
                .map(|(key, _)| *key),
        );
    }
}

impl<K: Copy + Eq + Hash> SpatialIndex<K> for GridIndex<K> {
    fn insert(&mut self, key: K, bounds: Aabb) -> Result<(), SpatialError> {
        if self.entries.contains_key(&key) {
            return Err(SpatialError::DuplicateKey);
        }
        let place = self.place(key, bounds);
        self.entries.insert(key, Entry { bounds, place });
        Ok(())
    }

    fn update(&mut self, key: K, bounds: Aabb) -> Result<(), SpatialError> {
        let old = *self.entries.get(&key).ok_or(SpatialError::MissingKey)?;
        // Visibility and solid fill changes leave the grid untouched.
        if old.bounds == bounds {
            return Ok(());
        }
        // 같은 cell이면 bounds만 바꿉니다.
        if let (Place::Cell { level, cell, slot }, Some((new_level, new_cell))) =
            (old.place, self.locate(&bounds))
        {
            if level == new_level && cell == new_cell {
                if let Some(item) = self.levels[level]
                    .get_mut(&cell)
                    .and_then(|items| items.get_mut(slot))
                {
                    item.1 = bounds;
                }
                if let Some(entry) = self.entries.get_mut(&key) {
                    entry.bounds = bounds;
                }
                return Ok(());
            }
        }
        self.unplace(old.place);
        let place = self.place(key, bounds);
        self.entries.insert(key, Entry { bounds, place });
        Ok(())
    }

    fn remove(&mut self, key: K) -> Option<Aabb> {
        let entry = self.entries.remove(&key)?;
        self.unplace(entry.place);
        Some(entry.bounds)
    }

    fn query_rect(&self, area: &Aabb, out: &mut Vec<K>) {
        for (level, cells) in self.levels.iter().enumerate() {
            if cells.is_empty() {
                continue;
            }
            let size = self.cell_size(level);
            let x0 = cell_coord(area.min_x(), size).saturating_sub(1);
            let y0 = cell_coord(area.min_y(), size).saturating_sub(1);
            let x1 = cell_coord(area.max_x(), size);
            let y1 = cell_coord(area.max_y(), size);
            let span = (x1.abs_diff(x0) as u128 + 1).saturating_mul(y1.abs_diff(y0) as u128 + 1);
            if span > cells.len() as u128 {
                for (&(cx, cy), items) in cells {
                    if (x0..=x1).contains(&cx) && (y0..=y1).contains(&cy) {
                        GridIndex::scan(items, area, out);
                    }
                }
            } else {
                for cx in x0..=x1 {
                    for cy in y0..=y1 {
                        if let Some(items) = cells.get(&(cx, cy)) {
                            GridIndex::scan(items, area, out);
                        }
                    }
                }
            }
        }
        GridIndex::scan(&self.huge, area, out);
    }

    fn bounds_of(&self, key: K) -> Option<Aabb> {
        self.entries.get(&key).map(|entry| entry.bounds)
    }

    fn len(&self) -> usize {
        self.entries.len()
    }
}

mod motion;
use motion::MotionWindow;

/// snapshot node를 world 그리기 영역([`SceneNode::world_render_bounds`])으로 색인한 scene 공간
/// 인덱스. key는 snapshot 안에서 유일한 [`ZOrder`]입니다(XI.1.2 불변식).
#[derive(Debug, Clone, Default)]
pub struct SceneSpatialIndex {
    index: GridIndex<ZOrder>,
    nodes: FastMap<ZOrder, Arc<SceneNode>>,
    unindexed: FastSet<ZOrder>,
    /// 마지막 snapshot의 가장 큰 z-order(z-order는 1부터 연속이라 node 수와 같음).
    max_z: u64,
    recent_root: std::sync::Weak<SceneNode>,
    alternate: Vec<Arc<SceneNode>>,
    alternate_bounds: Vec<(ZOrder, Aabb)>,
    region: Option<VisibleRegion>,
    previous: Option<(Arc<SceneNode>, VisibleRegion)>,
    motion_window: Option<MotionWindow>,
    // Keep the grid at the base pose for these disjoint z ranges. Most
    // queries touch no moved range, including edits outside the viewport.
    moved: BTreeMap<ZOrder, Arc<SceneNode>>,
    flat_grid: OnceLock<GridIndex<ZOrder>>,
}

/// Equality proves that two indexed lists have the same ordered z keys.
/// It says nothing about node identities, positions or clip bounds.
#[derive(Clone, Debug)]
pub struct VisibleOrder(Arc<()>);

impl PartialEq for VisibleOrder {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for VisibleOrder {}

/// A read-only view of a draw list and the root it was culled from.
/// Arbitrary draw lists carry only z selections. This borrow can also
/// establish that the item nodes themselves belong to a given snapshot.
#[derive(Debug)]
pub struct IndexedVisibility<'a> {
    list: &'a DrawList,
    order: &'a Arc<()>,
    flat_root: Option<Arc<SceneNode>>,
    moving: bool,
    paint: Option<&'a [u32]>,
}

impl<'a> IndexedVisibility<'a> {
    /// The exact culling result, in paint order.
    pub fn list(&self) -> &'a DrawList {
        self.list
    }

    /// The order proof is valid only for this borrow's actual list.
    pub fn order_for(&self, list: &DrawList) -> Option<VisibleOrder> {
        std::ptr::eq(list, self.list).then(|| VisibleOrder(Arc::clone(self.order)))
    }

    /// Indices of items with paint of their own, when already known during culling.
    pub fn paint_indices(&self) -> Option<&[u32]> {
        self.paint
    }

    /// A projected root or subtree requires resolving its visible pose.
    pub fn has_translations(&self) -> bool {
        self.moving
    }

    /// A single immutable root covers all candidates. Neither a revision
    /// number nor matching z values alone proves the identity of its nodes.
    pub fn is_flat_for(&self, snapshot: &SceneSnapshot, list: &DrawList) -> bool {
        std::ptr::eq(list, self.list)
            && snapshot.root_count() == 1
            && self.flat_root.as_ref().is_some_and(|root| {
                snapshot
                    .roots()
                    .next()
                    .is_some_and(|node| Arc::ptr_eq(root, node))
            })
    }
}

impl SceneSpatialIndex {
    /// Use this when the renderer can consume the ordered nodes directly.
    /// The borrow prevents refreshing the index while a frame is compiled.
    pub fn indexed_visibility(&mut self, viewport: &Viewport) -> IndexedVisibility<'_> {
        let flat_root = self
            .node(ZOrder(1))
            .filter(|node| node.last_z().0 == self.max_z && node.known_effect_free())
            .cloned();
        self.visible_candidates(viewport);
        let region = self.region.as_ref().expect("prepared view");
        IndexedVisibility {
            moving: !self.moved.is_empty(),
            paint: region.paint.as_deref(),
            list: &region.list,
            order: &region.order,
            flat_root,
        }
    }

    /// snapshot의 모든 node를 색인합니다. world bounds가 비유한(transform 오버플로)인 node는
    /// 그릴 수 없으므로 색인하지 않고 [`SceneSpatialIndex::unindexed_count`]로 셉니다.
    pub fn build(snapshot: &SceneSnapshot) -> SceneSpatialIndex {
        let mut out = SceneSpatialIndex::default();
        let mut stack: Vec<&Arc<SceneNode>> = snapshot.roots().collect();
        while let Some(node) = stack.pop() {
            let node = if let Some((base, ..)) = node.translation() {
                out.moved.insert(node.z(), Arc::clone(node));
                base
            } else {
                node
            };
            out.max_z = out.max_z.max(node.last_z().0);
            stack.extend(node.children());
            match node.world_render_bounds() {
                Some(bounds) => {
                    // z-order는 snapshot 안에서 유일하므로 중복 insert가 없습니다.
                    if out.index.insert(node.z(), bounds).is_ok() {
                        out.nodes.insert(node.z(), Arc::clone(node));
                    }
                }
                None => {
                    out.unindexed.insert(node.z());
                }
            }
        }
        out
    }

    // A single previous view for reversible moves. Root identity includes
    // every descendant, clip, visibility flag and z key. The view itself
    // still has to cover the requested viewport before it can be reused.
    fn previous_view(
        &mut self,
        snapshot: &SceneSnapshot,
        returning: bool,
    ) -> Option<VisibleRegion> {
        let previous = self.previous.take();
        if snapshot.root_count() != 1 || self.max_z > 262_144 {
            return None;
        }
        let root = snapshot.roots().next()?;
        let restore = previous
            .filter(|(old, _)| Arc::ptr_eq(old, root))
            .map(|(_, view)| view);
        if returning
            || restore.is_some()
            || (self.moved.len() == 1
                && self.moved.values().any(|group| {
                    self.region
                        .as_ref()
                        .is_some_and(|view| view.overlaps_motion(group))
                }))
        {
            if let Some(current) = self
                .node(ZOrder(1))
                .filter(|node| node.last_z().0 == self.max_z && !Arc::ptr_eq(node, root))
                .cloned()
            {
                self.previous = self.region.take().map(|view| (current, view));
            }
        }
        restore
    }

    // On a return to an exact immutable root, remember which nodes changed
    // and which of those also moved cells. Keep nothing for one-way edits.
    fn returning_root(&mut self, snapshot: &SceneSnapshot) -> bool {
        let recent = std::mem::take(&mut self.recent_root);
        let Some(current) = self.nodes.get(&ZOrder(1)) else {
            return false;
        };
        if self.max_z > 262_144
            || snapshot.root_count() != 1
            || snapshot.node_count() != self.max_z
            || current.last_z().0 != self.max_z
            || self.nodes.len() as u64 != self.max_z
            || !self.unindexed.is_empty()
            || !self.moved.is_empty()
        {
            return false;
        }
        self.recent_root = Arc::downgrade(current);
        snapshot
            .roots()
            .next()
            .is_some_and(|root| !Arc::ptr_eq(current, root) && recent.ptr_eq(&Arc::downgrade(root)))
    }

    fn swap_nodes(&mut self, snapshot: &SceneSnapshot) -> Option<usize> {
        let mut replacements = std::mem::take(&mut self.alternate);
        let mut bounds = std::mem::take(&mut self.alternate_bounds);
        if replacements.is_empty() {
            let mut stack = vec![snapshot.roots().next()?];
            while let Some(node) = stack.pop() {
                let old = self.nodes.get(&node.z())?;
                if Arc::ptr_eq(old, node) {
                    continue;
                }
                if replacements.len() == 4096 {
                    return None;
                }
                let next = node.world_render_bounds()?;
                if self.index.bounds_of(node.z())? != next {
                    bounds.push((node.z(), next));
                }
                replacements.push(Arc::clone(node));
                node.child_list()
                    .for_each_unshared(old.child_list(), |child| stack.push(child));
            }
        }
        // No mutation until the entire replacement set has been validated.
        // On later round trips the two roots and the set of z keys are fixed.
        for (z, next) in &mut bounds {
            let current = self.index.bounds_of(*z).expect("validated grid entry");
            self.index.update(*z, *next).expect("validated grid entry");
            *next = current;
        }
        self.alternate_bounds = bounds;
        for node in &mut replacements {
            let current = self
                .nodes
                .get_mut(&node.z())
                .expect("validated index entry");
            std::mem::swap(current, node);
        }
        self.alternate = replacements;
        Some(self.alternate.len())
    }

    /// 새 snapshot으로 인덱스를 갱신합니다(XI.2.5 증분 build의 하류, ADR-0084 결정 3).
    ///
    /// 같은 z-order에 같은 `Arc`가 있는 subtree는 내려가지 않습니다(증분 build가 공유한 subtree). 바뀐 node의 자식은
    /// 같은 z-order의 이전 node와 자식 목록 chunk를 공유하지 않는 자식만 봅니다(경로 복사한 목록에서 공유 chunk의
    /// 자식은 같은 `Arc`, ADR-0155 결정 5). 나머지 node는 bounds를 다시 넣고, 새 snapshot에 없는 z-order는 지웁니다.
    /// 결과는 [`SceneSpatialIndex::build`]와 같습니다. 갱신한 node 수를 돌려줍니다.
    pub fn refresh(&mut self, snapshot: &SceneSnapshot) -> usize {
        let returning = self.returning_root(snapshot);
        let previous = self.previous_view(snapshot, returning);
        if returning {
            if let Some(touched) = self.swap_nodes(snapshot) {
                self.motion_window = None;
                self.region = previous.or_else(|| {
                    if !self.alternate_bounds.is_empty() {
                        return None;
                    }
                    let (_, region) = self.previous.as_ref()?;
                    region.with_same_bounds(self.alternate.iter().map(|old| &self.nodes[&old.z()]))
                });
                return touched;
            }
        }
        self.alternate.clear();
        self.alternate_bounds.clear();
        let touched = self.refresh_nodes(snapshot);
        if let Some(view) = previous {
            self.region = Some(view);
        }
        touched
    }

    fn refresh_nodes(&mut self, snapshot: &SceneSnapshot) -> usize {
        self.flat_grid.take();
        let mut touched = 0usize;
        let mut seen_max = 0u64;
        let mut stack: Vec<&Arc<SceneNode>> = snapshot.roots().collect();
        while let Some(node) = stack.pop() {
            let z = node.z();
            seen_max = seen_max.max(node.last_z().0);
            let old = self.nodes.get(&z);
            if let Some((base, ..)) = node.translation() {
                if old.is_some_and(|old| Arc::ptr_eq(old, base)) {
                    if !self
                        .moved
                        .get(&z)
                        .is_some_and(|previous| Arc::ptr_eq(previous, node))
                    {
                        let previous = self.moved.insert(z, Arc::clone(node));
                        if self.region.as_ref().is_some_and(|region| {
                            region.overlaps_motion(node)
                                || previous
                                    .as_ref()
                                    .is_some_and(|old| region.overlaps_motion(old))
                        }) {
                            self.region = None;
                        }
                        touched += 1;
                    }
                    continue;
                }
            }
            let previous = self.moved.remove(&z);
            if let (Some(region), Some(group)) = (&self.region, &previous) {
                if region.overlaps_motion(group) {
                    self.region = None;
                }
            }
            match old {
                Some(old) if Arc::ptr_eq(old, node) => {
                    touched += usize::from(previous.is_some());
                    continue;
                }
                Some(old) => node
                    .child_list()
                    .for_each_unshared(old.child_list(), |child| stack.push(child)),
                None => stack.extend(node.children()),
            }
            touched += 1;
            if self
                .motion_window
                .as_mut()
                .is_some_and(|view| !view.refresh(old, node))
            {
                self.motion_window = None;
            }
            let had = old.is_some();
            let bounds = node.world_render_bounds();
            if let Some(region) = &mut self.region {
                if !region.refresh(node, bounds) {
                    self.region = None;
                }
            }
            match bounds {
                Some(bounds) => {
                    let placed = if had {
                        self.index.update(z, bounds)
                    } else {
                        self.unindexed.remove(&z);
                        self.index.insert(z, bounds)
                    };
                    if placed.is_ok() {
                        self.nodes.insert(z, Arc::clone(node));
                    }
                }
                None => {
                    self.nodes.remove(&z);
                    self.index.remove(z);
                    self.unindexed.insert(z);
                }
            }
        }
        // 새 snapshot에 없는 뒤쪽 z-order(삭제로 node 수가 줄어듦). z-order는 1부터 연속이므로 최대값이 줄지 않았으면
        // 지울 것이 없습니다.
        let previous_max = std::mem::replace(&mut self.max_z, seen_max);
        if seen_max >= previous_max {
            return touched;
        }
        self.region = None;
        self.motion_window = None;
        let stale: Vec<ZOrder> = self
            .nodes
            .keys()
            .chain(self.unindexed.iter())
            .copied()
            .filter(|z| z.0 > seen_max)
            .collect();
        for z in stale {
            self.moved.remove(&z);
            self.nodes.remove(&z);
            self.index.remove(z);
            self.unindexed.remove(&z);
            touched += 1;
        }
        touched
    }

    /// The complete world-space grid. Prefer the direct queries below
    /// to avoid flattening a moved group.
    pub fn index(&self) -> &GridIndex<ZOrder> {
        if self.moved.is_empty() {
            return &self.index;
        }
        self.flat_grid.get_or_init(|| {
            let mut grid = self.index.clone();
            for group in self.moved.values() {
                for key in group.z().0..=group.last_z().0 {
                    let z = ZOrder(key);
                    if let Some(bounds) = self.bounds_of(z) {
                        let _ = grid.update(z, bounds);
                    }
                }
            }
            grid
        })
    }

    fn group(&self, z: ZOrder) -> Option<&Arc<SceneNode>> {
        let (first, group) = self.moved.first_key_value()?;
        if z < *first {
            return None;
        }
        if self.moved.len() == 1 {
            return (z <= group.last_z()).then_some(group);
        }
        let (_, node) = self.moved.range(..=z).next_back()?;
        (z <= node.last_z()).then_some(node)
    }

    /// The current world render bounds of an indexed node.
    pub fn bounds_of(&self, z: ZOrder) -> Option<Aabb> {
        let bounds = self.index.bounds_of(z)?;
        match self.group(z).and_then(|group| group.translation()) {
            Some((_, _, dx, dy)) => Some(bounds.translated(dx, dy)),
            None => Some(bounds),
        }
    }

    /// Returns the exact paint list for this viewport, retaining a neighborhood for later frames.
    pub fn visible_candidates(&mut self, viewport: &Viewport) -> &DrawList {
        let area = viewport.world_bounds();
        if !self.region.as_ref().is_some_and(|r| r.covers(area)) {
            self.region = Some(match self.motion_list(area) {
                Some(list) => VisibleRegion::exact(area, list),
                None => VisibleRegion::new(self, area),
            });
        }
        self.region
            .as_mut()
            .expect("region covers the viewport")
            .draw(area)
    }

    fn motion_list(&mut self, area: Aabb) -> Option<(DrawList, Vec<u32>)> {
        let mut window = self.motion_window.take();
        let list = MotionWindow::draw(&mut window, self, area)?;
        self.motion_window = window;
        Some(list)
    }

    // An inherited clip stays fixed while the whole branch moves. A
    // rejected group still contributes to hidden/clipped counts, but its
    // projected nodes need not be materialized for a visibility query.
    pub(crate) fn clipped_motion(&self, area: &Aabb) -> Option<std::ops::RangeInclusive<ZOrder>> {
        use crate::visibility::{clip_world_bounds, ClipBounds};
        if self.moved.len() != 1 {
            return None;
        }
        let group = self.moved.values().next()?;
        match clip_world_bounds(group.clip()) {
            ClipBounds::Unclipped => None,
            ClipBounds::Bounded(bounds) if bounds.intersects(area) => None,
            _ => Some(group.z()..=group.last_z()),
        }
    }

    pub(crate) fn base_node(&self, z: ZOrder) -> Option<&Arc<SceneNode>> {
        self.nodes.get(&z)
    }

    /// z-order key의 node.
    pub fn node(&self, z: ZOrder) -> Option<&Arc<SceneNode>> {
        let Some(mut node) = self.group(z) else {
            return self.nodes.get(&z);
        };
        while node.z() != z {
            node = node.child_covering(z)?;
        }
        Some(node)
    }

    /// 색인한 node 수.
    pub fn len(&self) -> usize {
        self.index.len()
    }

    /// 색인한 node가 없으면 참입니다.
    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    /// world bounds가 비유한이라 색인하지 않은 node 수.
    pub fn unindexed_count(&self) -> usize {
        self.unindexed.len()
    }

    /// `area`와 교차하는 node의 z-order를 `out`에 덧붙입니다(순서 미정).
    pub fn query_rect(&self, area: &Aabb, out: &mut Vec<ZOrder>) {
        let start = out.len();
        self.index.query_rect(area, out);
        // Remove stale base hits in one pass even after multiple sibling
        // groups have moved. Never inspect the caller's existing output.
        if self.moved.values().any(|group| {
            group
                .translation()
                .is_some_and(|(_, bounds, ..)| bounds.intersects(area))
        }) {
            for i in (start..out.len()).rev() {
                if self.group(out[i]).is_some() {
                    out.swap_remove(i);
                }
            }
        }
        for group in self.moved.values() {
            let Some((_, bounds, dx, dy)) = group.translation() else {
                continue;
            };
            let range = group.z()..=group.last_z();
            if let Some(overlap) = bounds.translated(dx, dy).intersection(area) {
                let projected = out.len();
                self.index.query_rect(&overlap.translated(-dx, -dy), out);
                for i in (projected..out.len()).rev() {
                    let z = out[i];
                    // Inverse translation can round the query edge outward.
                    if !range.contains(&z)
                        || !self
                            .index
                            .bounds_of(z)
                            .is_some_and(|bounds| bounds.translated(dx, dy).intersects(area))
                    {
                        out.swap_remove(i);
                    }
                }
            }
        }
    }

    /// `point`를 포함하는 node의 z-order를 `out`에 덧붙입니다(순서 미정).
    pub fn query_point(&self, point: Vec2, out: &mut Vec<ZOrder>) {
        self.query_rect(&Aabb::point(point), out);
    }
}
