//! select-through와 겹친 레이어 목록 (XII.10.5, ADR-0104 결정 3.6).
//!
//! - pointer down이 현재 선택 bounds(선택 node world bounds의 합) 안이면 위에 다른 node가 있어도 선택을 그대로 둡니다.
//!   끌면 선택을 옮기고, 움직이지 않고 놓으면 그 점을 클릭 규칙(XII.10.3)으로 고릅니다([`PressPlan::KeepSelection`]).
//! - 밖이면서 고를 node가 있으면 누름에서 선택을 바꾸고(기록은 제스처 끝, XII.10.40) 끌면 그 선택을 옮깁니다
//!   ([`PressPlan::SelectAndDrag`]).
//! - 고를 node가 없으면(빈 캔버스, View root 빈 영역) 영역 선택입니다([`PressPlan::Marquee`], XII.10.6).
//! - 잠긴·숨긴 node는 캔버스 hit에서 통과합니다. 겹친 레이어 목록([`overlapping_layers`])은 잠긴 node까지 위에 그린
//!   것부터 돌려줍니다(문맥 메뉴의 Select Overlapping, XII.10.39).

use stellar_commands::selection::Selection;
use stellar_core_types::ids::StableId;
use stellar_core_types::value::Vec2;

use super::hit::{CanvasGeometry, PointStack};
use super::select::{click_pick, resolve_click, EditingScope, SelectTree, SelectionChange};
use super::tool::Modifiers;

/// Move 도구 pointer down의 처리 계획.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PressPlan {
    /// 선택 bounds 안: 선택을 그대로 둡니다. 끌면 선택을 옮기고, 움직이지 않고 놓으면 `on_click`을 적용합니다.
    KeepSelection {
        /// 움직이지 않고 놓았을 때의 클릭 결과.
        on_click: SelectionChange,
    },
    /// 누름에서 이 선택으로 바꾸고, 끌면 그 선택을 옮깁니다. 움직이지 않고 놓아도 이 선택입니다.
    SelectAndDrag(SelectionChange),
    /// 영역 선택을 시작합니다.
    Marquee,
}

/// pointer down의 계획. `world`는 누른 world 점입니다.
pub fn plan_press(
    tree: &SelectTree<'_>,
    scope: EditingScope,
    current: &Selection,
    stack: &PointStack,
    geometry: &CanvasGeometry,
    world: Vec2,
    modifiers: Modifiers,
) -> PressPlan {
    let on_click = resolve_click(tree, scope, current, stack, modifiers);
    let pick = click_pick(tree, scope, stack, modifiers.command);
    let inside = !current.is_empty()
        && (geometry
            .selection_bounds(tree, current.ids())
            .is_some_and(|bounds| bounds.contains_point(world))
            || pick.is_some_and(|pick| current.contains(pick.target)));
    if inside {
        return PressPlan::KeepSelection { on_click };
    }
    match pick {
        Some(_) if !on_click.selection.is_empty() => PressPlan::SelectAndDrag(on_click),
        _ => PressPlan::Marquee,
    }
}

/// 겹친 레이어 목록의 항목.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlapEntry {
    /// 문서 node.
    pub node: StableId,
    /// 잠겨 캔버스에서 고를 수 없음(목록에서는 고를 수 있음).
    pub locked: bool,
}

/// 커서 아래 겹친 node 목록(잠금 포함, 위에 그린 것부터, View root 제외).
pub fn overlapping_layers(tree: &SelectTree<'_>, stack: &PointStack) -> Vec<OverlapEntry> {
    stack
        .entries()
        .iter()
        .filter(|entry| entry.node != tree.root() && tree.contains(entry.node))
        .map(|entry| OverlapEntry {
            node: entry.node,
            locked: entry.locked,
        })
        .collect()
}
