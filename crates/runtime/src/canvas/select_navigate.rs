//! 깊은 선택과 편집 범위 이동 (XII.10.4, ADR-0104 결정 3.4).
//!
//! - 더블클릭: 고른 node가 이미 선택된 컨테이너(Frame, Fragment)이면 그 안으로 들어가 커서 아래 직계 자식을 고릅니다.
//!   커서 아래 자식이 없으면 선택 없이 범위만 들어갑니다. 선택되지 않은 node면 클릭과 같습니다. Text·Path는 내용 편집
//!   요청입니다.
//! - Return: 선택한 컨테이너의 선택 가능 자식 전체를 고릅니다. 컨테이너가 없고 Text·Path 하나면 내용 편집 요청입니다.
//! - Shift-Return: 선택 node의 부모(View root 바로 아래 node는 그대로)를 고릅니다.
//! - Tab·Shift-Tab: primary 부모의 선택 가능 자식을 OrderKey 순으로 순환합니다. 선택이 없으면 범위의 첫·마지막 자식입니다.
//! - Shift-더블클릭: 커서 아래 가장 깊은 node를 선택에 더합니다.
//! - Escape의 범위 위로 단계는 [`super::select::escape`]입니다.
//!
//! 범위는 새 선택에 맞춰 [`EditingScope::refit`]으로 다시 정합니다. 범위 변경은 저장·history에 없고, 선택 변경만
//! `SetSelection` 하나입니다.

use stellar_commands::selection::Selection;
use stellar_core_types::ids::StableId;
use stellar_document::node_kind::NodeKind;

use super::hit::PointStack;
use super::select::{click_pick, resolve_click, EditingScope, SelectTree, SelectionChange};
use super::tool::Modifiers;

/// 범위 이동 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Navigation {
    /// 선택·범위가 바뀜(선택이 같으면 범위만).
    Changed(SelectionChange),
    /// Text·Path 내용 편집 모드로 들어가라는 요청(XII.10.29, XII.10.33이 받음).
    EditContent(StableId),
    /// 할 일이 없음.
    Unchanged,
}

fn content_editable(tree: &SelectTree<'_>, node: StableId) -> bool {
    matches!(tree.kind(node), Some(NodeKind::Text | NodeKind::Path))
}

fn changed(tree: &SelectTree<'_>, scope: EditingScope, selection: Selection) -> Navigation {
    let scope = scope.refit(tree, &selection);
    Navigation::Changed(SelectionChange { selection, scope })
}

/// 더블클릭. `modifiers.shift`면 깊은 node 추가(Shift-더블클릭)입니다.
pub fn double_click(
    tree: &SelectTree<'_>,
    scope: EditingScope,
    current: &Selection,
    stack: &PointStack,
    modifiers: Modifiers,
) -> Navigation {
    if modifiers.shift {
        return add_deep(tree, scope, current, stack);
    }
    let Some(pick) = click_pick(tree, scope, stack, modifiers.command) else {
        return Navigation::Changed(resolve_click(tree, scope, current, stack, modifiers));
    };
    if !current.contains(pick.target) {
        return Navigation::Changed(resolve_click(tree, scope, current, stack, modifiers));
    }
    if !tree.is_container(pick.target) {
        return if content_editable(tree, pick.target) {
            Navigation::EditContent(pick.target)
        } else {
            Navigation::Unchanged
        };
    }
    let inner = EditingScope::at(tree, pick.target);
    match click_pick(tree, inner, stack, false) {
        Some(child) if tree.parent(child.target) == Some(pick.target) => {
            Navigation::Changed(SelectionChange {
                selection: Selection::new([child.target], Some(child.target)),
                scope: inner,
            })
        }
        _ => Navigation::Changed(SelectionChange {
            selection: Selection::empty(),
            scope: inner,
        }),
    }
}

/// Shift-더블클릭: 커서 아래 가장 깊은 선택 가능 node를 더합니다(이미 있으면 그대로).
pub fn add_deep(
    tree: &SelectTree<'_>,
    scope: EditingScope,
    current: &Selection,
    stack: &PointStack,
) -> Navigation {
    let Some(pick) = click_pick(tree, scope, stack, true) else {
        return Navigation::Unchanged;
    };
    if current.contains(pick.target) {
        return Navigation::Unchanged;
    }
    let selection = Selection::new(
        current.ids().iter().copied().chain([pick.target]),
        Some(pick.target),
    );
    changed(tree, scope, selection)
}

/// Return: 선택한 컨테이너 안으로 한 단계 들어갑니다.
pub fn enter(tree: &SelectTree<'_>, scope: EditingScope, current: &Selection) -> Navigation {
    let containers: Vec<StableId> = current
        .ids()
        .iter()
        .copied()
        .filter(|id| tree.is_container(*id))
        .collect();
    if containers.is_empty() {
        return match current.ids() {
            [single] if content_editable(tree, *single) => Navigation::EditContent(*single),
            _ => Navigation::Unchanged,
        };
    }
    let children: Vec<StableId> = containers
        .iter()
        .flat_map(|container| tree.selectable_children(*container))
        .collect();
    if children.is_empty() {
        return Navigation::Unchanged;
    }
    changed(tree, scope, Selection::new(children, None))
}

/// Shift-Return: 부모를 고릅니다. View root 바로 아래 node는 그대로 둡니다.
pub fn exit_to_parent(
    tree: &SelectTree<'_>,
    scope: EditingScope,
    current: &Selection,
) -> Navigation {
    if current.is_empty() {
        return Navigation::Unchanged;
    }
    let lift = |id: StableId| match tree.parent(id) {
        Some(parent) if parent != tree.root() && tree.selectable(parent) => parent,
        _ => id,
    };
    let lifted: Vec<StableId> = current.ids().iter().map(|id| lift(*id)).collect();
    // primary는 primary를 올린 node입니다(올리지 못한 최상위 node면 그 node 그대로).
    let primary = current.primary().map(lift);
    let selection = Selection::new(lifted, primary);
    if selection.ids() == current.ids() {
        return Navigation::Unchanged;
    }
    changed(tree, scope, selection)
}

/// Tab(`backward`면 Shift-Tab): primary의 형제를 OrderKey 순으로 순환합니다.
pub fn cycle_sibling(
    tree: &SelectTree<'_>,
    scope: EditingScope,
    current: &Selection,
    backward: bool,
) -> Navigation {
    let (parent, from) = match current.primary() {
        Some(primary) => match tree.parent(primary) {
            Some(parent) => (parent, Some(primary)),
            None => return Navigation::Unchanged,
        },
        None => (scope.node(tree), None),
    };
    let siblings = tree.selectable_children(parent);
    if siblings.is_empty() {
        return Navigation::Unchanged;
    }
    let next = match from.and_then(|f| siblings.iter().position(|s| *s == f)) {
        Some(index) if backward => siblings[(index + siblings.len() - 1) % siblings.len()],
        Some(index) => siblings[(index + 1) % siblings.len()],
        None if backward => siblings[siblings.len() - 1],
        None => siblings[0],
    };
    changed(tree, scope, Selection::new([next], Some(next)))
}
