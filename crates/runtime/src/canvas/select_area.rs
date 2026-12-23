//! 영역 선택(마퀴) (XII.10.6, ADR-0104 결정 3.7).
//!
//! - 시작: 빈 캔버스나 View root 빈 영역의 누름([`super::select_through::PressPlan::Marquee`]).
//! - 후보: 시작 때 한 번 만듭니다. 기본은 편집 범위의 선택 가능 직계 자식, ⌘는 범위 아래 선택 가능 자식이 없는 가장 깊은
//!   node입니다. 후보마다 world 사각형과 bounds를 미리 계산해 update는 후보 수에 선형입니다.
//! - 판정: 기본은 영역과 겹침(회전 node는 world 사각형으로 분리축 판정), Option은 완전 포함입니다.
//! - Shift는 시작 전 선택에 더하기(`AreaSelectionMode::Add`), 아니면 교체입니다.
//! - 진행 중 결과는 `WindowViewState` 영역 선택 preview이고(history 없음), pointer up에서 `SetSelection` 하나만 만듭니다.
//!   취소는 아무 event도 만들지 않습니다.

use stellar_commands::selection::{
    AreaSelectionError, AreaSelectionMode, SetSelection, WindowViewState,
};
use stellar_core_types::ids::StableId;
use stellar_core_types::value::Vec2;
use stellar_scene::bounds::Aabb;

use super::hit::CanvasGeometry;
use super::select::{EditingScope, SelectTree};
use super::tool::Modifiers;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Candidate {
    node: StableId,
    quad: [Vec2; 4],
    bounds: Aabb,
}

/// 진행 중인 영역 선택.
#[derive(Debug, Clone, PartialEq)]
pub struct Marquee {
    candidates: Vec<Candidate>,
    contain: bool,
    start: Vec2,
    scope: EditingScope,
    /// 마지막으로 preview에 넘긴 hit. 같으면 preview를 다시 만들지 않습니다.
    last: Option<Vec<StableId>>,
}

/// 영역 선택을 끝낸 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarqueeResult {
    /// 기록할 선택 event(확정 선택과 같으면 없음).
    pub event: Option<SetSelection>,
    /// 새 편집 범위(선택에 맞춤).
    pub scope: EditingScope,
}

impl Marquee {
    /// pointer down(world `start`): 후보를 만들고 `view`의 영역 선택 preview를 시작합니다.
    pub fn begin(
        tree: &SelectTree<'_>,
        scope: EditingScope,
        geometry: &CanvasGeometry,
        view: &mut WindowViewState,
        start: Vec2,
        modifiers: Modifiers,
    ) -> Result<Marquee, AreaSelectionError> {
        let mode = if modifiers.shift {
            AreaSelectionMode::Add
        } else {
            AreaSelectionMode::Replace
        };
        view.begin_area_selection(mode)?;
        let scope_node = scope.node(tree);
        let mut nodes = Vec::new();
        if modifiers.command {
            deepest(tree, scope_node, &mut nodes);
        } else {
            nodes = tree.selectable_children(scope_node);
        }
        let candidates = nodes
            .into_iter()
            .filter_map(|node| {
                let quad = geometry.quad(tree, node)?;
                let bounds = Aabb::from_points(quad)?;
                Some(Candidate { node, quad, bounds })
            })
            .collect();
        Ok(Marquee {
            candidates,
            contain: modifiers.option,
            start,
            scope: EditingScope::at(tree, scope_node),
            last: None,
        })
    }

    /// 후보 수.
    pub fn candidate_count(&self) -> usize {
        self.candidates.len()
    }

    /// 시작점과 `to`가 만드는 영역에 걸린 후보(후보 순서).
    pub fn hits(&self, to: Vec2) -> Vec<StableId> {
        let Some(area) = Aabb::new(
            self.start.x().min(to.x()),
            self.start.y().min(to.y()),
            self.start.x().max(to.x()),
            self.start.y().max(to.y()),
        ) else {
            return Vec::new();
        };
        self.candidates
            .iter()
            .filter(|candidate| {
                if self.contain {
                    contains(&area, &candidate.bounds)
                } else {
                    candidate.bounds.intersects(&area) && quad_overlaps(&candidate.quad, &area)
                }
            })
            .map(|candidate| candidate.node)
            .collect()
    }

    /// pointer move: preview만 바꿉니다(history 없음). hit가 직전과 같으면 preview를 그대로 둡니다.
    pub fn update(
        &mut self,
        view: &mut WindowViewState,
        to: Vec2,
    ) -> Result<(), AreaSelectionError> {
        if !view.area_selection_active() {
            return Err(AreaSelectionError::NotActive);
        }
        let hits = self.hits(to);
        if self.last.as_ref() == Some(&hits) {
            return Ok(());
        }
        view.update_area_selection(hits.iter().copied())?;
        self.last = Some(hits);
        Ok(())
    }

    /// pointer up: preview를 끝내고 기록할 event 하나와 새 범위를 돌려줍니다.
    pub fn finish(
        self,
        tree: &SelectTree<'_>,
        view: &mut WindowViewState,
    ) -> Result<MarqueeResult, AreaSelectionError> {
        let event = view.finish_area_selection()?;
        let selection = event
            .as_ref()
            .map_or_else(|| view.selection().clone(), |e| e.selection.clone());
        Ok(MarqueeResult {
            scope: self.scope.refit(tree, &selection),
            event,
        })
    }

    /// 취소: preview를 버리고 event를 만들지 않습니다.
    pub fn cancel(self, view: &mut WindowViewState) -> Result<(), AreaSelectionError> {
        view.cancel_area_selection()
    }
}

/// `node` 아래 선택 가능 자식이 없는 가장 깊은 선택 가능 node(OrderKey 깊이 우선 순서).
fn deepest(tree: &SelectTree<'_>, node: StableId, out: &mut Vec<StableId>) {
    for child in tree.selectable_children(node) {
        if tree.is_container(child) && !tree.selectable_children(child).is_empty() {
            deepest(tree, child, out);
        } else {
            out.push(child);
        }
    }
}

fn contains(area: &Aabb, inner: &Aabb) -> bool {
    inner.min_x() >= area.min_x()
        && inner.min_y() >= area.min_y()
        && inner.max_x() <= area.max_x()
        && inner.max_y() <= area.max_y()
}

/// 볼록 사각형과 축 정렬 영역의 분리축 판정. AABB 축은 호출자가 먼저 봅니다.
fn quad_overlaps(quad: &[Vec2; 4], area: &Aabb) -> bool {
    let rect = [
        (area.min_x(), area.min_y()),
        (area.max_x(), area.min_y()),
        (area.max_x(), area.max_y()),
        (area.min_x(), area.max_y()),
    ];
    for i in 0..4 {
        let (a, b) = (quad[i], quad[(i + 1) % 4]);
        let (nx, ny) = (a.y() - b.y(), b.x() - a.x());
        if nx == 0.0 && ny == 0.0 {
            continue;
        }
        let project = |x: f32, y: f32| x * nx + y * ny;
        let (mut q_min, mut q_max) = (f32::INFINITY, f32::NEG_INFINITY);
        for p in quad {
            let v = project(p.x(), p.y());
            q_min = q_min.min(v);
            q_max = q_max.max(v);
        }
        let (mut r_min, mut r_max) = (f32::INFINITY, f32::NEG_INFINITY);
        for (x, y) in rect {
            let v = project(x, y);
            r_min = r_min.min(v);
            r_max = r_max.max(v);
        }
        if q_max < r_min || r_max < q_min {
            return false;
        }
    }
    true
}
