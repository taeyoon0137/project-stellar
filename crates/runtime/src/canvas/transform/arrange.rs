//! 메뉴 명령: 정렬·분배·행열 정리(XII.10.21), 순서·묶음(XII.10.23), 비례 확대(XII.10.12), 뒤집기(XII.10.44).
//!
//! 명령 하나가 CommandTransaction 하나(Undo 한 번)입니다. 계획은 `stellar_commands::arrange::plan`(CLI·MCP와 같은 한
//! 곳)이고, 이 module은 게시된 scene을 상자 원천([`SceneGeometry`], 회전 반영 world 경계·Text layout 결과)으로 넘깁니다.
//! 비활성 조합은 문서를 바꾸지 않고 [`TransformError::Disabled`]로 이유 코드를 돌려줍니다(도움말).

use stellar_commands::arrange::align::{model_style_set, Align, Distribute};
use stellar_commands::arrange::group::{frame_selection, group, ungroup};
use stellar_commands::arrange::order::order_commands;
pub use stellar_commands::arrange::plan::ScaleOrigin;
use stellar_commands::arrange::plan::{self, Geometry, PlanError};
use stellar_commands::flip::FlipAxis;
use stellar_commands::scale::Skipped;
use stellar_commands::selection::Selection;
use stellar_core_types::ids::StableId;
use stellar_core_types::value::Transform2D;
use stellar_document::model::SiblingOrder;

use super::{geometries, selection_roots, union, FreshIds, NodeGeometry, TransformError};
use crate::canvas::CanvasScene;
use crate::window_session::{history_label, ProjectWindowSession};

/// 게시된 캔버스 scene을 상자 원천으로 씁니다.
pub struct SceneGeometry<'a> {
    scene: &'a CanvasScene,
}

impl<'a> SceneGeometry<'a> {
    /// scene 위의 상자 원천.
    pub fn new(scene: &'a CanvasScene) -> SceneGeometry<'a> {
        SceneGeometry { scene }
    }
}

impl Geometry for SceneGeometry<'_> {
    fn world_bounds(&self, node: StableId) -> Option<[f32; 4]> {
        super::node_geometry(self.scene, node).map(|g| g.world_bounds)
    }

    fn parent_world(&self, node: StableId) -> Option<Transform2D> {
        super::node_geometry(self.scene, node).map(|g| g.parent_world)
    }
}

impl From<PlanError> for TransformError {
    fn from(error: PlanError) -> TransformError {
        match error {
            PlanError::Empty | PlanError::NoGeometry(_) => TransformError::Stale,
            PlanError::Disabled(code) => TransformError::Disabled(code),
            PlanError::Place(place) => TransformError::Place(place),
        }
    }
}

/// 정렬 기준 선택.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignTo {
    /// 단일 선택은 부모, 다중 선택은 선택 경계.
    Auto,
    /// 다중 선택에서 primary selection을 기준 객체로 씁니다(없으면 선택 경계).
    Primary,
}

/// 정렬 6종 하나. 흐름 자식은 `align-self`·`justify-self`만 바꾸고, 주축 정렬이나 옛 layout 자식이 섞이면 비활성입니다.
pub fn align(
    window: &mut ProjectWindowSession,
    scene: &CanvasScene,
    align: Align,
    to: AlignTo,
) -> Result<bool, TransformError> {
    let (model, _root, roots) = selection_roots(window)?;
    let key = match to {
        AlignTo::Auto => None,
        AlignTo::Primary => window.view().selection().primary(),
    };
    let set = model_style_set(model)?;
    let mut ids = FreshIds::default();
    let commands = plan::align(
        model,
        set,
        &SceneGeometry::new(scene),
        &roots,
        align,
        key,
        &mut || ids.fresh(),
    )?;
    ids.finish()?;
    super::commit(window, commands, history_label::MOVE)
}

/// 분배 2종 하나(3개 이상, 가장 바깥 두 객체 고정). 흐름 자식이 있으면 비활성입니다.
pub fn distribute(
    window: &mut ProjectWindowSession,
    scene: &CanvasScene,
    distribute: Distribute,
) -> Result<bool, TransformError> {
    let (model, _root, roots) = selection_roots(window)?;
    let set = model_style_set(model)?;
    let mut ids = FreshIds::default();
    let commands = plan::distribute(
        model,
        set,
        &SceneGeometry::new(scene),
        &roots,
        distribute,
        &mut || ids.fresh(),
    )?;
    ids.finish()?;
    super::commit(window, commands, history_label::MOVE)
}

/// 행열 정리(Arrange in Rows and Columns). 흐름 컨테이너를 만들지 않고 위치만 바꿉니다.
pub fn arrange_grid(
    window: &mut ProjectWindowSession,
    scene: &CanvasScene,
    gap: f32,
) -> Result<bool, TransformError> {
    let (model, _root, roots) = selection_roots(window)?;
    let set = model_style_set(model)?;
    let mut ids = FreshIds::default();
    let commands = plan::arrange_grid(
        model,
        set,
        &SceneGeometry::new(scene),
        &roots,
        gap,
        &mut || ids.fresh(),
    )?;
    ids.finish()?;
    super::commit(window, commands, history_label::MOVE)
}

/// 순서 명령 결과.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OrderOutcome {
    /// 문서가 바뀌었는지.
    pub changed: bool,
    /// 흐름 컨테이너의 흐름 순서도 바뀌었는지(도움말·접근성 알림).
    pub flow_order_changed: bool,
}

/// Bring Forward·Send Backward·Bring to Front·Send to Back.
pub fn order(
    window: &mut ProjectWindowSession,
    direction: SiblingOrder,
) -> Result<OrderOutcome, TransformError> {
    let (model, _root, roots) = selection_roots(window)?;
    let set = model_style_set(model)?;
    let plan = order_commands(model, set, &roots, direction)?;
    let flow = plan.flow_order_changed;
    let changed = super::commit(window, plan.commands, history_label::REORDER)?;
    Ok(OrderOutcome {
        changed,
        flow_order_changed: flow && changed,
    })
}

/// Group: 고른 node를 새 Fragment로 묶고 그 묶음을 선택합니다. 새 묶음 id를 돌려줍니다.
pub fn group_selection(window: &mut ProjectWindowSession) -> Result<StableId, TransformError> {
    let (model, _root, roots) = selection_roots(window)?;
    let mut ids = FreshIds::default();
    let id = ids.fresh();
    let commands = group(model, &roots, id)?;
    ids.finish()?;
    let tx = super::transaction(window, commands)?;
    window
        .apply_and_select(&tx, Selection::new([id], Some(id)), history_label::NONE)
        .map_err(|error| TransformError::Edit(format!("{error:?}")))?;
    Ok(id)
}

/// Frame Selection: 고른 node를 그 경계 크기의 새 Frame으로 감싸고 그 Frame을 선택합니다.
pub fn frame_selection_of(
    window: &mut ProjectWindowSession,
    scene: &CanvasScene,
) -> Result<StableId, TransformError> {
    let (model, _root, roots) = selection_roots(window)?;
    let set = model_style_set(model)?;
    let targets = geometries(scene, &roots)?;
    let bounds = union(targets.iter().filter_map(NodeGeometry::parent_bounds))
        .ok_or(TransformError::Stale)?;
    let mut ids = FreshIds::default();
    let id = ids.fresh();
    let commands = frame_selection(model, set, &roots, bounds, id, &mut || ids.fresh())?;
    ids.finish()?;
    let tx = super::transaction(window, commands)?;
    window
        .apply_and_select(&tx, Selection::new([id], Some(id)), history_label::NONE)
        .map_err(|error| TransformError::Edit(format!("{error:?}")))?;
    Ok(id)
}

/// Ungroup: 하나뿐인 선택 Fragment·Frame을 풀고 그 자식을 선택합니다.
pub fn ungroup_selection(
    window: &mut ProjectWindowSession,
) -> Result<Vec<StableId>, TransformError> {
    let (model, _root, roots) = selection_roots(window)?;
    let [node] = roots.as_slice() else {
        return Err(TransformError::Disabled("single-group"));
    };
    let children = model.children_in_order(*node);
    let mut ids = FreshIds::default();
    let commands = ungroup(model, *node, &mut || ids.fresh())?;
    ids.finish()?;
    let tx = super::transaction(window, commands)?;
    let primary = children.last().copied();
    window
        .apply_and_select(
            &tx,
            Selection::new(children.clone(), primary),
            history_label::NONE,
        )
        .map_err(|error| TransformError::Edit(format!("{error:?}")))?;
    Ok(children)
}

/// Scale: 선택을 `factor`배 확대합니다. 쓰지 못한 길이 값(`border-width`·`font-size` 등)을 돌려줍니다.
pub fn scale(
    window: &mut ProjectWindowSession,
    scene: &CanvasScene,
    factor: f32,
    origin: ScaleOrigin,
) -> Result<Vec<Skipped>, TransformError> {
    let (model, _root, roots) = selection_roots(window)?;
    let mut ids = FreshIds::default();
    let plan = plan::scale(
        model,
        &SceneGeometry::new(scene),
        &roots,
        factor,
        origin,
        &mut || ids.fresh(),
    )?;
    ids.finish()?;
    super::commit(window, plan.commands, history_label::RESIZE)?;
    Ok(plan.skipped)
}

/// 뒤집기 명령을 받을 수 있는지(메뉴 활성 판정).
pub fn can_flip(window: &ProjectWindowSession) -> bool {
    selection_roots(window).is_ok_and(|(model, _, roots)| {
        !roots.is_empty()
            && roots
                .iter()
                .all(|&n| stellar_commands::flip::can_flip(model, n))
    })
}

/// Flip Horizontal·Vertical: 선택 world 경계 중심을 지나는 world 축의 거울상입니다(ADR-0105 결정 5).
pub fn flip(
    window: &mut ProjectWindowSession,
    scene: &CanvasScene,
    axis: FlipAxis,
) -> Result<bool, TransformError> {
    let (model, _root, roots) = selection_roots(window)?;
    let mut ids = FreshIds::default();
    let commands = plan::flip(model, &SceneGeometry::new(scene), &roots, axis, &mut || {
        ids.fresh()
    })?;
    ids.finish()?;
    super::commit(window, commands, history_label::CHANGE_PROPERTY)
}
