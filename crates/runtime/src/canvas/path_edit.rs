//! 기존 Path의 벡터 편집 모드 (XII.10.29, ADR-0117 결정 7).
//!
//! - 들어가기: Path node에서 Return·더블클릭(`Navigation::EditContent`). Shape는 들어가지 않습니다(`NotAPath`). Shape를
//!   Path로 바꾸는 일은 명시적 Convert to Path(VII.2.7)뿐이고, 이 모드는 Path로 변환하지 않습니다.
//! - 나오기: Escape(모드 값을 버림). 모드는 창별 상태이고 저장·history 대상이 아닙니다.
//! - point·handle hit: node local → world 변환으로 옮긴 화면 거리(반지름 `RADIUS_HANDLE_PT`).
//! - point·handle drag: update는 순수 계산이고 pointer up에서 `EditPathPoint` 하나를 history 한 항목으로 기록합니다.
//!   취소(확정하지 않음)는 0건입니다. 분기형 vector network는 문서 Path 모델에 없어 지원하지 않습니다.

use stellar_commands::arrange::place::local_transform;
use stellar_commands::command::Command;
use stellar_commands::lock::{edit_permission, EditIntent};
use stellar_commands::path_edit::EditPathPoint;
use stellar_core_types::ids::StableId;
use stellar_core_types::value::{Transform2D, Vec2};
use stellar_document::model::DocumentModel;
use stellar_document::path::{IdentifiedPath, PathCommand, PathEdit, PathHandleId, PathPointId};
use stellar_document::records::NodePayload;

use crate::app::canvas_gesture::parent_of;
use crate::canvas::select_navigate::Navigation;
use crate::canvas::tool_units::RADIUS_HANDLE_PT;
use crate::canvas::transform::{commit, TransformError};
use crate::canvas::CanvasScene;
use crate::window_session::{history_label, ProjectWindowSession};

/// 모드에 들어가지 못한 이유.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnterError {
    /// 문서에 없는 node.
    Missing,
    /// Path가 아닙니다(Shape는 Convert to Path 뒤에만).
    NotAPath,
    /// 자신이나 조상이 잠겼습니다.
    Locked,
}

/// 편집 대상 하나.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PathTarget {
    /// anchor point.
    Point(PathPointId),
    /// control handle.
    Handle(PathHandleId),
}

/// 편집 가능한 point·handle의 local 위치.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathKnob {
    /// 대상.
    pub target: PathTarget,
    /// node local 좌표.
    pub at: Vec2,
}

/// path의 point·handle 목록(command 순서, handle은 point보다 앞).
pub fn knobs(path: &IdentifiedPath) -> Vec<PathKnob> {
    let mut out = Vec::new();
    for (command, ids) in path.data().commands().iter().zip(path.ids()) {
        match (command, ids.point, ids.handles) {
            (PathCommand::MoveTo(to) | PathCommand::LineTo(to), Some(point), _) => {
                out.push(PathKnob {
                    target: PathTarget::Point(point),
                    at: *to,
                });
            }
            (PathCommand::CubicTo { c1, c2, to }, Some(point), Some((h1, h2))) => {
                out.push(PathKnob {
                    target: PathTarget::Handle(h1),
                    at: *c1,
                });
                out.push(PathKnob {
                    target: PathTarget::Handle(h2),
                    at: *c2,
                });
                out.push(PathKnob {
                    target: PathTarget::Point(point),
                    at: *to,
                });
            }
            _ => {}
        }
    }
    out
}

/// 창별 벡터 편집 모드.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VectorEditMode {
    node: StableId,
}

fn path_of(model: &DocumentModel, node: StableId) -> Result<&IdentifiedPath, EnterError> {
    match model.payload(node) {
        Some(NodePayload::Path(path)) => Ok(path),
        Some(_) => Err(EnterError::NotAPath),
        None => Err(EnterError::Missing),
    }
}

/// node local → world: 저장 위치 변환(`place::local_transform`)과 가장 가까운 scene 행 조상의 world.
pub fn path_world(
    model: &DocumentModel,
    scene: &CanvasScene,
    node: StableId,
) -> Option<Transform2D> {
    let local = local_transform(model, node)?;
    let mut ancestor = parent_of(model, node);
    while let Some(id) = ancestor {
        if let Some(row) = scene.frames.iter().find(|row| row.id == id) {
            return local.then(&row.world).ok();
        }
        ancestor = parent_of(model, id);
    }
    Some(local)
}

impl VectorEditMode {
    /// Path node에서 들어갑니다.
    pub fn enter(model: &DocumentModel, node: StableId) -> Result<VectorEditMode, EnterError> {
        path_of(model, node)?;
        edit_permission(model, node, EditIntent::Edit).map_err(|_| EnterError::Locked)?;
        Ok(VectorEditMode { node })
    }

    /// 선택 엔진의 더블클릭·Return 결과에서 들어갑니다. 내용 편집 요청이 아니면 `None`, Path가 아니면(Text는
    /// XII.10.33) 오류입니다.
    pub fn from_navigation(
        model: &DocumentModel,
        navigation: &Navigation,
    ) -> Option<Result<VectorEditMode, EnterError>> {
        match navigation {
            Navigation::EditContent(node) => Some(VectorEditMode::enter(model, *node)),
            _ => None,
        }
    }

    /// 편집 중인 Path.
    pub fn node(&self) -> StableId {
        self.node
    }

    /// world 점 아래의 point·handle. 화면 거리 `RADIUS_HANDLE_PT` 안에서 가장 가까운 것(같으면 point 우선)입니다.
    pub fn hit(
        &self,
        model: &DocumentModel,
        world: Transform2D,
        zoom: f64,
        pointer: [f32; 2],
    ) -> Option<PathTarget> {
        let path = path_of(model, self.node).ok()?;
        let reach = f64::from(RADIUS_HANDLE_PT) / zoom;
        let mut best: Option<(f64, bool, PathTarget)> = None;
        for knob in knobs(path) {
            let p = world.apply(knob.at).ok()?;
            let d = f64::from(p.x() - pointer[0]).hypot(f64::from(p.y() - pointer[1]));
            let point = matches!(knob.target, PathTarget::Point(_));
            let better = best.is_none_or(|(bd, bp, _)| d < bd || (d == bd && point && !bp));
            if d <= reach && better {
                best = Some((d, point, knob.target));
            }
        }
        best.map(|b| b.2)
    }

    /// point·handle drag를 시작합니다. `world`는 [`path_world`], `pointer`는 누른 world 점입니다.
    pub fn begin_drag(
        &self,
        model: &DocumentModel,
        world: Transform2D,
        target: PathTarget,
        pointer: [f32; 2],
    ) -> Option<PointDrag> {
        let path = path_of(model, self.node).ok()?;
        let at = knobs(path).into_iter().find(|k| k.target == target)?.at;
        let to_local = world.inverse()?;
        let grab = to_local
            .apply(Vec2::new(pointer[0], pointer[1]).ok()?)
            .ok()?;
        Some(PointDrag {
            node: self.node,
            target,
            start: at,
            grab,
            to_local,
            current: at,
        })
    }
}

/// 진행 중 point·handle drag.
#[derive(Clone, Debug, PartialEq)]
pub struct PointDrag {
    node: StableId,
    target: PathTarget,
    start: Vec2,
    grab: Vec2,
    to_local: Transform2D,
    current: Vec2,
}

impl PointDrag {
    /// pointer(world) update. 문서·history를 바꾸지 않고 preview local 위치를 돌려줍니다.
    pub fn update(&mut self, pointer: [f32; 2]) -> Vec2 {
        if let Some(local) = Vec2::new(pointer[0], pointer[1])
            .ok()
            .and_then(|p| self.to_local.apply(p).ok())
        {
            if let Ok(next) = Vec2::new(
                self.start.x() + local.x() - self.grab.x(),
                self.start.y() + local.y() - self.grab.y(),
            ) {
                self.current = next;
            }
        }
        self.current
    }

    /// 확정할 편집. 움직이지 않았으면 `None`입니다.
    pub fn edit(&self) -> Option<PathEdit> {
        if self.current == self.start {
            return None;
        }
        Some(match self.target {
            PathTarget::Point(point) => PathEdit::MovePoint {
                point,
                to: self.current,
            },
            PathTarget::Handle(handle) => PathEdit::MoveHandle {
                handle,
                to: self.current,
            },
        })
    }

    /// pointer up: `EditPathPoint` 하나를 history 한 항목으로 기록합니다. 기록하면 참입니다.
    pub fn commit(&self, window: &mut ProjectWindowSession) -> Result<bool, TransformError> {
        let Some(edit) = self.edit() else {
            return Ok(false);
        };
        commit(
            window,
            vec![Command::EditPathPoint(EditPathPoint {
                node: self.node,
                edit,
            })],
            history_label::MOVE,
        )
    }
}
