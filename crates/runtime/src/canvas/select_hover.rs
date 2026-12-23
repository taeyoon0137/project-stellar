//! hover 미리보기 (XII.10.7, ADR-0104 결정 3.8).
//!
//! hover 대상은 같은 입력으로 지금 클릭하면 고를 node입니다. 클릭 규칙의 고를 node 계산([`click_pick`])을 그대로 쓰므로
//! 두 결과가 갈라질 수 없습니다. ⌘는 깊은 선택이고, Shift·Option은 고를 node를 바꾸지 않습니다(토글·primary 지정은 클릭
//! 결과의 선택 집합만 바꿈).
//!
//! 캔버스 hover와 사이드바 레이어 행 hover는 같은 [`HoverState`] 하나를 바꿉니다. hover 윤곽([`hover_outline`])은 world
//! 사각형 transient 값이며 history·저장·scene snapshot에 들어가지 않습니다.

use stellar_core_types::ids::StableId;
use stellar_core_types::value::Vec2;

use super::hit::{CanvasGeometry, PointStack};
use super::select::{click_pick, EditingScope, SelectTree};
use super::tool::Modifiers;

/// hover를 정한 곳.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HoverSource {
    /// 캔버스 pointer.
    Canvas,
    /// 사이드바 레이어 행.
    Sidebar,
}

/// 창의 hover 상태(캔버스·사이드바 공유). history·저장 대상이 아닙니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HoverState {
    hovered: Option<(StableId, HoverSource)>,
}

impl HoverState {
    /// hover 없음.
    pub const fn new() -> HoverState {
        HoverState { hovered: None }
    }

    /// hover node.
    pub fn node(&self) -> Option<StableId> {
        self.hovered.map(|(node, _)| node)
    }

    /// hover를 정한 곳.
    pub fn source(&self) -> Option<HoverSource> {
        self.hovered.map(|(_, source)| source)
    }

    fn set(&mut self, next: Option<(StableId, HoverSource)>) -> bool {
        let changed = self.hovered != next;
        self.hovered = next;
        changed
    }

    /// 캔버스 pointer 이동: 클릭이 고를 node를 hover로 둡니다. 바뀌면 참입니다.
    pub fn update_canvas(
        &mut self,
        tree: &SelectTree<'_>,
        scope: EditingScope,
        stack: &PointStack,
        modifiers: Modifiers,
    ) -> bool {
        let next = hover_target(tree, scope, stack, modifiers).map(|n| (n, HoverSource::Canvas));
        self.set(next)
    }

    /// 사이드바 행 hover. View root 아래 node만 받습니다. 바뀌면 참입니다.
    pub fn update_sidebar(&mut self, tree: &SelectTree<'_>, row: Option<StableId>) -> bool {
        let next = row
            .filter(|node| tree.contains(*node))
            .map(|n| (n, HoverSource::Sidebar));
        self.set(next)
    }

    /// pointer가 캔버스·사이드바를 떠남. 바뀌면 참입니다.
    pub fn clear(&mut self) -> bool {
        self.set(None)
    }
}

/// 지금 클릭하면 고를 node(누른 수식키 반영).
pub fn hover_target(
    tree: &SelectTree<'_>,
    scope: EditingScope,
    stack: &PointStack,
    modifiers: Modifiers,
) -> Option<StableId> {
    click_pick(tree, scope, stack, modifiers.command).map(|pick| pick.target)
}

/// hover 윤곽: node의 world 사각형(회전 포함, Fragment는 자손 bounds).
pub fn hover_outline(
    tree: &SelectTree<'_>,
    geometry: &CanvasGeometry,
    hover: &HoverState,
) -> Option<[Vec2; 4]> {
    geometry.quad(tree, hover.node()?)
}
