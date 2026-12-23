//! 키보드 이동·크기 조절 (XII.10.14, ADR-0105 결정 2).
//!
//! - 화살표: 선택이 있으면 부모 공간 `step` px 이동입니다. 이동은 기존 캔버스 이동 경로(`CanvasEdit::Move`, 부모 공간
//!   단위)이고, 같은 경로가 0.5초 안 반복 입력을 한 history 항목으로 합칩니다(VII.4.4).
//! - 흐름 컨테이너 자식: 주축 화살표는 흐름 순서를 한 칸 바꿉니다(OrderKey MoveNode). 교차축 화살표는 비활성입니다.
//! - 선택이 없으면 화살표는 camera를 팬합니다. 문서 revision과 history는 바뀌지 않습니다.
//! - 크기 조절 키([`resize_key`]): 오른쪽·아래 가장자리를 옮깁니다(원점 고정, 최소 1px). 반복 입력은 같은 node·속성이면
//!   한 항목입니다.
//! - 단위(`step`, 화살표 1px·Shift 10px 등)와 키 배정은 XII.10.2 단위 ADR(ADR-0104)이 정하고 셸이 넘깁니다.

use stellar_commands::arrange::align::{flow_parent, model_style_set, FlowParent};
use stellar_commands::arrange::order::order_commands;
use stellar_commands::arrange::place;
use stellar_commands::inspector::{InspectorProperty, NodeClass};
use stellar_commands::kind::CommandKind;
use stellar_core_types::clock::MonotonicClock;
use stellar_core_types::ids::StableId;
use stellar_core_types::value::Vec2;
use stellar_document::model::SiblingOrder;
use stellar_history::entry::{CommandSignature, GroupingKey};

use super::{geometries, selection_roots, TransformError};
use crate::app::canvas_gesture::{apply_edit, CanvasEdit};
use crate::app::gesture_math::MIN_SIZE;
use crate::app::RequestId;
use crate::canvas::CanvasScene;
use crate::window_session::{history_label, ProjectWindowSession};

/// 화살표 방향.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrow {
    /// 왼쪽.
    Left,
    /// 오른쪽.
    Right,
    /// 위.
    Up,
    /// 아래.
    Down,
}

impl Arrow {
    fn vector(self) -> [f32; 2] {
        match self {
            Arrow::Left => [-1.0, 0.0],
            Arrow::Right => [1.0, 0.0],
            Arrow::Up => [0.0, -1.0],
            Arrow::Down => [0.0, 1.0],
        }
    }

    fn horizontal(self) -> bool {
        matches!(self, Arrow::Left | Arrow::Right)
    }
}

/// 화살표 한 번의 결과.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyOutcome {
    /// 선택이 없어 camera를 팬했습니다.
    Panned,
    /// 선택을 옮겼습니다.
    Moved,
    /// 흐름 순서를 바꿨습니다.
    Reordered,
    /// 바꿀 것이 없었습니다(맨 끝 흐름 자식, 교차축 화살표).
    Unchanged,
}

/// 흐름 자식의 주축 화살표가 흐름 순서에서 뒤(앞 그리기 순서)로 가는지. 교차축이면 `None`.
fn flow_step(parent: FlowParent, arrow: Arrow) -> Option<SiblingOrder> {
    let forward = match parent {
        FlowParent::Flex { row, reverse, .. } => {
            if arrow.horizontal() != row {
                return None;
            }
            matches!(arrow, Arrow::Right | Arrow::Down) != reverse
        }
        FlowParent::Grid => matches!(arrow, Arrow::Right | Arrow::Down),
        FlowParent::Free | FlowParent::Legacy => return None,
    };
    Some(if forward {
        SiblingOrder::Forward
    } else {
        SiblingOrder::Backward
    })
}

/// 화살표 한 번. `step`은 부모 공간 px, `pan`은 선택이 없을 때 camera 팬 거리(화면 pt)입니다.
pub fn arrow(
    window: &mut ProjectWindowSession,
    scene: &CanvasScene,
    arrow: Arrow,
    step: f32,
    pan: f64,
    request: RequestId,
) -> Result<KeyOutcome, TransformError> {
    let [dx, dy] = arrow.vector();
    if window.view().selection().ids().is_empty() {
        window
            .pan(-f64::from(dx) * pan, -f64::from(dy) * pan)
            .map_err(|error| TransformError::Edit(format!("{error:?}")))?;
        return Ok(KeyOutcome::Panned);
    }
    let view = window.tabs().active_view().ok_or(TransformError::Stale)?;
    let (model, _root, roots) = selection_roots(window)?;
    let set = model_style_set(model)?;
    let contexts: Vec<FlowParent> = roots.iter().map(|&n| flow_parent(model, set, n)).collect();
    if let Some(context) = contexts.iter().copied().find(|c| c.is_flow()) {
        // 주축 방향(`*-reverse`)은 Fragment를 건너뛴 흐름 컨테이너 기준으로 `flow_parent`가 이미 풀었습니다.
        let Some(direction) = flow_step(context, arrow) else {
            return Ok(KeyOutcome::Unchanged);
        };
        let plan = order_commands(model, set, &roots, direction)?;
        let changed = super::commit(window, plan.commands, history_label::REORDER)?;
        return Ok(if changed {
            KeyOutcome::Reordered
        } else {
            KeyOutcome::Unchanged
        });
    }
    let delta =
        Vec2::new(dx * step, dy * step).map_err(|_| TransformError::Disabled("non-finite"))?;
    apply_edit(
        window,
        scene,
        request,
        view,
        CanvasEdit::Move {
            anchor: None,
            delta,
            parent_space: true,
            duplicate: false,
        },
    )
    .map_err(|_| TransformError::Stale)?;
    Ok(KeyOutcome::Moved)
}

/// 크기 조절 키 한 번: `Right`·`Down`은 오른쪽·아래 가장자리를 `step`만큼 밖으로, `Left`·`Up`은 안으로 옮깁니다.
/// 같은 node·속성의 반복은 `clock` 기준 VII.4.4 규칙으로 한 history 항목입니다. 크기가 없는 node는 건너뜁니다.
pub fn resize_key<C: MonotonicClock>(
    window: &mut ProjectWindowSession,
    scene: &CanvasScene,
    arrow: Arrow,
    step: f32,
    clock: &C,
) -> Result<bool, TransformError> {
    let (model, _root, roots) = selection_roots(window)?;
    if roots.is_empty() {
        return Ok(false);
    }
    let targets = geometries(scene, &roots)?;
    let [dx, dy] = arrow.vector();
    let mut commands = Vec::new();
    for target in &targets {
        if !place::has_size(model, target.id) {
            continue;
        }
        let Some(local) = place::local_box(model, target.id) else {
            continue;
        };
        let width = (local[2] + dx * step).max(MIN_SIZE);
        let height = (local[3] + dy * step).max(MIN_SIZE);
        commands.extend(place::set_size(model, target.id, width, height)?);
    }
    if commands.is_empty() {
        return Ok(false);
    }
    let first: StableId = roots[0];
    let class = model.payload(first).map_or(NodeClass::Other, NodeClass::of);
    let property = if arrow.horizontal() {
        InspectorProperty::Width
    } else {
        InspectorProperty::Height
    };
    let key = GroupingKey::KeyboardRepeat(CommandSignature {
        kind: CommandKind::SetProperty,
        target: first,
        key: Some(property.key(class)),
    });
    let tx = super::transaction(window, commands)?;
    window
        .apply_grouped(&tx, key, clock, history_label::RESIZE)
        .map_err(|error| TransformError::Edit(format!("{error:?}")))?;
    Ok(true)
}
