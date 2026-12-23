//! 캔버스 직접 조작(ADR-0071).
//!
//! 셸은 그린 행·화면 결과(포인터 아래 행, world delta, local 상자)만 보내고, 카메라·선택·편집의 의미와 command
//! 구성은 여기서 정합니다. 카메라 조작은 문서·history를 바꾸지 않습니다. 크기·반경·끝점은 속성 탭(ADR-0070)과
//! 같은 longhand key의 `SetProperty`로 씁니다.

use super::frame_move::editable_ancestry;
use super::*;
use crate::canvas::{CanvasFrame, CanvasScene};
use std::sync::Arc;
use stellar_commands::command::Command;
use stellar_commands::property::{read_property, PropertyValue, SetProperty};
use stellar_commands::selection::{Selection, SelectionPolicy};
use stellar_core_types::property::PropertyKey;
use stellar_core_types::value::{FiniteF32, Rect, Transform2D, Vec2};
use stellar_document::frame::CornerRadius;
use stellar_document::layout_record::{LayoutLonghand, LayoutValue};
use stellar_document::model::DocumentModel;
use stellar_document::modifier::{ModifierId, ModifierPayload};
use stellar_document::records::NodePayload;
use stellar_document::shape::ShapeGeometry;
use stellar_scene::bounds::Aabb;

/// 클릭 선택의 단계(UX 명세 5.3·5.4).
///
/// 이미 고른 node를 누르면 끌어 옮길 수 있도록 선택을 그대로 두고, 움직이지 않고 놓았을 때만 바꿉니다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickPhase {
    /// 한 번에 정합니다(빈 곳 클릭 등).
    Click,
    /// 누름. 고를 node가 이미 선택에 있으면 선택을 그대로 두고 바꿀 내용(하나로 줄이기, Shift 빼기)을 미룹니다.
    Press,
    /// 움직이지 않고 놓음. 같은 창의 바로 앞 누름이 미룬 변경을 적용합니다. 미룬 것이 없으면 그대로입니다.
    Release,
}

/// 셸이 그린 행 위에서 고른 선택 의도(UX 명세 5.3).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CanvasPick {
    /// 포인터 아래 가장 위 행(`leaf`). `None`은 모든 Frame 밖입니다.
    Point {
        /// 셸이 그린 가장 위 행의 node.
        leaf: Option<StableId>,
        /// Shift: 선택에 넣고 빼기.
        toggle: bool,
        /// ⌘: 편집 범위와 관계없이 그 행을 바로 고릅니다.
        deep: bool,
        /// 더블클릭: 선택한 node 안으로 한 단계 들어갑니다.
        enter: bool,
        /// 누름·놓음 단계.
        phase: PickPhase,
    },
    /// world 영역. root의 직계 자식 가운데 겹치는(contain이면 완전히 포함된) node를 고릅니다.
    Area {
        /// 영역 한 꼭짓점(world).
        from: Vec2,
        /// 맞은편 꼭짓점(world).
        to: Vec2,
        /// Option: 완전히 포함된 것만.
        contain: bool,
        /// Shift: 지금 선택에 더합니다.
        add: bool,
    },
}

/// 캔버스가 표시하는 선택 노드 종류.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasNodeKind {
    /// 자유 배치 Frame.
    Frame,
    /// Rectangle Shape.
    Rectangle,
    /// Ellipse Shape.
    Ellipse,
    /// Line Shape.
    Line,
    /// Polygon Shape.
    Polygon,
    /// Text.
    Text,
    /// Image.
    Image,
    /// 배치한 ComponentInstance.
    Instance,
}

/// 반경 핸들 방식.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RadiusHandles {
    /// `border-*-radius` 네 longhand(Option으로 한 모서리).
    PerCorner,
    /// 값 하나(Polygon).
    Uniform,
}

/// The left and top gaps of one node in parent px: to the nearest sibling before it on that axis, or to the parent edge
/// when there is none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanvasSpacing {
    /// The parent row.
    pub parent: StableId,
    /// What the left and the top gap are measured to: a sibling or `parent`.
    pub reference: [StableId; 2],
    /// Left and top gap. Negative when the node starts outside its parent.
    pub gap: [FiniteF32; 2],
    /// A move by this much or more would pass another sibling and change the reference.
    limit: [Option<FiniteF32>; 2],
}

/// 선택 표시와 핸들에 쓰는 노드 하나의 상자(코어가 정한 편집 가능 범위 포함).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanvasSelectionItem {
    /// 문서 node.
    pub id: StableId,
    /// 노드 종류.
    pub kind: CanvasNodeKind,
    /// local → world.
    pub world: Transform2D,
    /// local 상자(Frame·Rectangle·Text·Image는 원점 0, Ellipse·Polygon은 bounds, Line은 두 끝점 상자).
    pub rect: Rect,
    /// 저장된 모서리 반경(Frame·Rectangle은 네 모서리, Polygon은 같은 값 넷).
    pub radii: CornerRadius,
    /// 이동할 수 있는지. 이동 command와 같은 판정(잠금·숨김·흐름 부모·modifier 구성)입니다.
    pub movable: bool,
    /// 크기 핸들로 `width`·`height`를 바꿀 수 있는지.
    pub resizable: bool,
    /// 반경 핸들이 있는지와 그 방식.
    pub radius: Option<RadiusHandles>,
    /// 가로·세로가 고정 크기인지. 아니면 자동 크기(Text의 `width: max-content`, `height: auto`)입니다.
    pub fixed: [bool; 2],
    /// Line의 시작·끝점(local). 끝점 핸들 자리입니다.
    pub line: Option<[Vec2; 2]>,
    /// Gaps that can be edited. Only for a single freely placed node that can move.
    pub spacing: Option<Box<CanvasSpacing>>,
}

/// 캔버스 제스처가 만드는 문서 편집. 한 요청이 history 항목 하나입니다(UX 명세 5.7).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CanvasEdit {
    /// Sets one displayed gap ([`CanvasSpacing`]) by moving only the selected node.
    Spacing {
        /// The only selected node.
        node: StableId,
        /// 0 for left, 1 for top.
        axis: usize,
        /// The reference shown for this axis.
        reference: StableId,
        /// The gap shown before the edit.
        previous: FiniteF32,
        /// The new gap, zero or more.
        value: FiniteF32,
    },
    /// 선택한 node 전부(다른 선택의 자손은 빼고)를 옮깁니다.
    Move {
        /// 드래그를 시작한 행. 선택이 이 행을 덮지 않으면(Shift로 빠졌으면) 옮기지 않습니다. 키 이동은 `None`.
        anchor: Option<StableId>,
        /// 이동량. `parent_space`가 false이면 world, true이면 각 node의 부모 공간(CSS `left`·`top` px)입니다.
        delta: Vec2,
        /// 화살표 키 이동처럼 부모 공간 단위인지.
        parent_space: bool,
        /// Option 드래그: 복제본을 원본 바로 위에 만들어 옮기고 복제본을 선택합니다.
        duplicate: bool,
    },
    /// 하나뿐인 선택 node의 상자를 지금 local 좌표의 `rect`로 바꿉니다(크기 핸들). `width`·`height`는 고정 크기입니다.
    Resize {
        /// 대상(선택 전체와 같아야 함).
        node: StableId,
        /// 새 상자(지금 local 좌표, 크기 > 0).
        rect: Rect,
    },
    /// 하나뿐인 선택 Line의 끝점 하나를 지금 local 좌표 `point`로 옮깁니다.
    LineEnd {
        /// 대상 Line.
        node: StableId,
        /// false면 시작점, true면 끝점.
        end: bool,
        /// 새 끝점(local).
        point: Vec2,
    },
    /// 하나뿐인 선택 node의 모서리 반경(반경 핸들). Frame·Rectangle은 `border-*-radius` longhand, Polygon은 값 하나입니다.
    Radius {
        /// 대상.
        node: StableId,
        /// 한 모서리만(0 tl, 1 tr, 2 br, 3 bl, Option). `None`이면 네 모서리 모두입니다.
        corner: Option<usize>,
        /// 원본 반경(px, ≥ 0). 상자보다 큰 값은 평가할 때 줄어듭니다.
        radius: FiniteF32,
    },
}

/// 창 entry와 지금 표시 목록(Text 조합 미리보기 포함, 저장본 그대로인 창끼리는 공유 목록)을 함께 얻습니다.
fn window_scene(
    sessions: &mut AppSessions,
    session: WindowSessionHandle,
) -> Result<(&mut WindowEntry, Option<Arc<crate::canvas::CanvasScene>>), Failure> {
    let entry = sessions
        .windows
        .get_mut(&session)
        .ok_or_else(|| unknown_window(session))?;
    let preview = entry
        .text
        .as_ref()
        .and_then(|c| c.preview_at(entry.session.revision()));
    let scene = entry
        .canvas
        .current(&entry.session, preview, &mut sessions.shared_scenes);
    Ok((entry, scene))
}

/// 누를 때 미룬 선택 변경.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DeferredPick {
    view: StableId,
    /// Revision and history position of the press.
    pressed_at: (DocumentRevision, u64),
    target: StableId,
    toggle: bool,
}

/// 창 하나의 캔버스 조작 상태(document thread 소유).
#[derive(Debug, Default)]
pub(crate) struct CanvasGestureState {
    /// 바로 앞 누름이 미룬 선택 변경.
    deferred: Option<DeferredPick>,
    /// 마지막으로 계산한 선택 상자. scene과 선택이 같으면 다시 계산하지 않습니다(팬·줌 게시).
    items: Option<(Arc<CanvasScene>, Selection, Arc<[CanvasSelectionItem]>)>,
}

impl CanvasGestureState {
    /// 표시한 선택의 상자. scene과 선택이 바뀔 때만 다시 계산합니다.
    pub(crate) fn selection_items(
        &mut self,
        session: &ProjectWindowSession,
        scene: Option<&Arc<CanvasScene>>,
    ) -> Arc<[CanvasSelectionItem]> {
        let Some(scene) = scene else {
            self.items = None;
            return Arc::from([]);
        };
        let selection = session.view().selection();
        if let Some((cached, shown, items)) = &self.items {
            if Arc::ptr_eq(cached, scene) && shown == selection {
                return items.clone();
            }
        }
        let items = selection_items(session, Some(scene));
        self.items = Some((scene.clone(), selection.clone(), items.clone()));
        items
    }
}

impl AppRuntime {
    /// 셸이 그린 행에서 고른 선택을 코어 규칙(직계 자식, Shift 넣고 빼기, ⌘ 깊은 선택, 영역)으로 정해 기록합니다.
    pub fn canvas_pick(
        &self,
        session: WindowSessionHandle,
        view: StableId,
        pick: CanvasPick,
    ) -> Result<RequestId, RequestError> {
        self.submit(move |ctx, request| {
            let (entry, scene) = window_scene(ctx.app_sessions_mut(), session)?;
            let deferred = entry.gesture.deferred.take();
            let (selection, next) =
                resolve_pick(&entry.session, scene.as_deref(), view, pick, deferred)?;
            entry.session.select(selection).map_err(view_failure)?;
            entry.gesture.deferred = next;
            Ok(RuntimeEvent::WindowViewChanged { request, session })
        })
    }

    /// 캔버스 제스처 하나를 문서 편집 하나(Undo 한 번)로 기록합니다.
    pub fn canvas_edit(
        &self,
        session: WindowSessionHandle,
        view: StableId,
        edit: CanvasEdit,
        expected: Option<(DocumentRevision, u64)>,
    ) -> Result<RequestId, RequestError> {
        self.submit(move |ctx, request| {
            let (entry, scene) = window_scene(ctx.app_sessions_mut(), session)?;
            // A typed gap is an absolute value, so it needs the state it was read from.
            let blocked = matches!(edit, CanvasEdit::Spacing { .. })
                && (expected.is_none() || entry.text.is_some() || entry.session.edit_in_progress());
            if blocked || !started_at_current(&entry.session, expected) {
                return Err(stale_view());
            }
            entry.gesture.deferred = None;
            let scene = scene.ok_or_else(stale_view)?;
            apply_edit(&mut entry.session, &scene, request, view, edit)?;
            Ok(RuntimeEvent::WindowViewChanged { request, session })
        })
    }

    /// 제스처 시작 때 `nodes`(한 부모를 공유하는 이동·크기 조절 대상)의 스냅 후보를 문서 thread에서 모읍니다.
    /// 후보는 게시한 캔버스 scene의 부모 local 좌표(CSS px)이며 셸은 상자를 고르지 않습니다(ADR-0071 보완).
    /// UI는 이 ticket을 기다리지 않습니다. 창이 없거나 scene이 없거나 부모가 다르면 `None`입니다.
    pub fn canvas_snap_candidates(
        &self,
        session: WindowSessionHandle,
        nodes: Vec<StableId>,
    ) -> Result<
        crate::document_thread::JobTicket<Option<super::snap::SnapCandidates>>,
        crate::document_thread::SubmitError,
    > {
        self.sender.submit(move |ctx| {
            let (_, scene) = window_scene(ctx.app_sessions_mut(), session).ok()?;
            super::snap::collect(scene?.as_ref(), &nodes)
        })
    }

    /// 화면 중심에서 `anchor` point인 점을 고정하고 배율을 `factor`배 합니다(핀치, ⌘ 스크롤).
    ///
    /// 배율 상하한은 viewport가 정합니다. 문서·history·저장 상태는 바뀌지 않습니다.
    pub fn zoom_viewport_by(
        &self,
        session: WindowSessionHandle,
        anchor: [f64; 2],
        factor: f64,
    ) -> Result<RequestId, RequestError> {
        self.submit(move |ctx, request| {
            change_view_on_thread(ctx, request, session, |window| {
                window.zoom(factor, anchor[0], anchor[1]).map(|_| ())
            })
        })
    }
}

/// 절대값 편집(크기·반경·Line 끝점)을 누른 시점의 revision·history 위치가 지금 창과 같은지(UX.3.14).
/// 상대 이동처럼 시작 시점이 없는 편집(`None`)은 늘 통과합니다.
fn started_at_current(
    window: &ProjectWindowSession,
    expected: Option<(DocumentRevision, u64)>,
) -> bool {
    expected.is_none_or(|(revision, history)| {
        window.revision() == revision && window.history_sequence() == history
    })
}

pub(crate) fn apply_edit(
    window: &mut ProjectWindowSession,
    scene: &CanvasScene,
    request: RequestId,
    view: StableId,
    edit: CanvasEdit,
) -> Result<(), Failure> {
    if window.tabs().active_view() != Some(view) {
        return Err(stale_view());
    }
    let commands = match edit {
        CanvasEdit::Spacing {
            node,
            axis,
            reference,
            previous,
            value,
        } => {
            if axis > 1 || value.get() < 0.0 || window.view().selection().ids() != [node] {
                return Err(stale_view());
            }
            let model = window.document().ok_or_else(stale_view)?.model();
            let row = first_row(scene, node).ok_or_else(stale_view)?;
            let measured = spacing(model, scene, view, row).ok_or_else(stale_view)?;
            if measured.reference[axis] != reference || measured.gap[axis] != previous {
                return Err(stale_view());
            }
            let shift = value.get() - previous.get();
            if measured.limit[axis].is_some_and(|limit| shift >= limit.get()) {
                return Err(Failure::new(
                    RequestFailure::UnknownView,
                    "간격이 너무 커서 다른 레이어를 넘어갑니다. 더 작은 값을 입력하세요",
                ));
            }
            let mut delta = [0.0; 2];
            delta[axis] = shift;
            let delta = Vec2::new(delta[0], delta[1]).map_err(|_| stale_view())?;
            // The anchor keeps this edit out of the group of repeated arrow keys.
            return move_selection(window, scene, request, view, Some(node), delta, true, false);
        }
        CanvasEdit::Move {
            anchor,
            delta,
            parent_space,
            duplicate,
        } => {
            return move_selection(
                window,
                scene,
                request,
                view,
                anchor,
                delta,
                parent_space,
                duplicate,
            )
        }
        CanvasEdit::Resize { node, rect } => {
            let (model, payload) = sole_editable(window, view, node)?;
            let mut ids = super::frame_move::FreshIds::default();
            let commands = if matches!(payload, NodePayload::ComponentInstance(_)) {
                resize_instance(model, scene, view, node, rect, &mut || ids.next())
            } else {
                resize_commands(model, node, &payload, rect, &mut || ids.next())
            };
            ids.finish()?;
            commands?
        }
        CanvasEdit::LineEnd { node, end, point } => {
            let (model, payload) = sole_editable(window, view, node)?;
            line_end_commands(model, node, &payload, end, point)?
        }
        CanvasEdit::Radius {
            node,
            corner,
            radius,
        } => {
            let (model, payload) = sole_editable(window, view, node)?;
            radius_commands(model, node, &payload, corner, radius)?
        }
    };
    apply_commands(window, request, commands)
}

fn set_property(node: StableId, key: PropertyKey, value: PropertyValue) -> Command {
    Command::SetProperty(SetProperty { node, key, value })
}

fn length(value: f32) -> Result<PropertyValue, Failure> {
    FiniteF32::new(value)
        .ok()
        .filter(|v| v.get() >= 0.0)
        .map(PropertyValue::NonNegative)
        .ok_or_else(stale_view)
}

fn number(value: f32) -> Result<PropertyValue, Failure> {
    FiniteF32::new(value)
        .map(PropertyValue::Number)
        .map_err(|_| stale_view())
}

/// 값이 바뀐 `(key, value)`만 `SetProperty`로 만듭니다(속성 탭과 같은 key).
fn changed_properties(
    model: &DocumentModel,
    node: StableId,
    values: impl IntoIterator<Item = (PropertyKey, PropertyValue)>,
) -> Result<Vec<Command>, Failure> {
    let record = model.record(node).ok_or_else(stale_view)?;
    Ok(values
        .into_iter()
        .filter(|(key, value)| read_property(&record, *key).as_ref() != Some(value))
        .map(|(key, value)| set_property(node, key, value))
        .collect())
}

/// 반경 핸들 한 번. Frame·Rectangle은 바뀐 `border-*-radius` longhand만, Polygon은 반경 key 하나입니다.
fn radius_commands(
    model: &DocumentModel,
    node: StableId,
    payload: &NodePayload,
    corner: Option<usize>,
    radius: FiniteF32,
) -> Result<Vec<Command>, Failure> {
    use stellar_commands::document::frame::keys;
    use stellar_document::payload_metadata::shape_keys;
    if radius.get() < 0.0 || corner.is_some_and(|c| c > 3) {
        return Err(stale_view());
    }
    let value = PropertyValue::NonNegative(radius);
    let longhands = match payload {
        NodePayload::Frame(_) => keys::BORDER_RADIUS_LONGHANDS,
        NodePayload::Shape(ShapeGeometry::Rectangle(_)) => shape_keys::BORDER_RADIUS_LONGHANDS,
        NodePayload::Shape(ShapeGeometry::Polygon(_)) => {
            return changed_properties(model, node, [(shape_keys::POLYGON_CORNER_RADIUS, value)])
        }
        _ => return Err(stale_view()),
    };
    let chosen = longhands
        .into_iter()
        .enumerate()
        .filter(|(index, _)| corner.is_none_or(|c| c == *index))
        .map(|(_, key)| (key, value.clone()));
    changed_properties(model, node, chosen)
}

/// 하나뿐인 선택이 `node`이고 편집할 수 있는지 확인합니다.
fn sole_editable(
    window: &ProjectWindowSession,
    view: StableId,
    node: StableId,
) -> Result<(&DocumentModel, NodePayload), Failure> {
    if window.view().selection().ids() != [node] {
        return Err(stale_view());
    }
    let model = window.document().ok_or_else(stale_view)?.model();
    let payload = model.payload(node).ok_or_else(stale_view)?.clone();
    let frame = matches!(payload, NodePayload::Frame(_));
    editable_ancestry(model, view, node, !frame).ok_or_else(stale_view)?;
    Ok((model, payload))
}

/// local 원점 이동을 transform에 반영합니다(`T ∘ translate(origin)`).
fn shifted(transform: Transform2D, origin: Vec2) -> Option<Transform2D> {
    let (a, b, c, d, x, y) = transform.components();
    Transform2D::new(
        a,
        b,
        c,
        d,
        x + a * origin.x() + c * origin.y(),
        y + b * origin.x() + d * origin.y(),
    )
    .ok()
}

fn apply_commands(
    window: &mut ProjectWindowSession,
    request: RequestId,
    commands: Vec<Command>,
) -> Result<(), Failure> {
    use stellar_commands::id::CommandOrigin;
    use stellar_commands::transaction::CommandTransaction;
    if commands.is_empty() {
        return Ok(());
    }
    let revision = window.revision();
    let id = super::frame_move::command_id(window.window(), request);
    let transaction = commands
        .into_iter()
        .fold(CommandTransaction::new(id, CommandOrigin::User), |tx, c| {
            tx.with_command(revision, c)
        });
    window
        .apply(&transaction, crate::window_session::history_label::RESIZE)
        .map_err(view_failure)?;
    Ok(())
}

/// Whether a placed component can store its own px size. Handles and the edit use the same rule. Any other layout value, or
/// a bound size, needs the layout engine.
fn instance_resizable(model: &DocumentModel, view: StableId, row: &CanvasFrame) -> bool {
    use stellar_document::layout_record::keys::{HEIGHT, WIDTH};
    let size_only = |(key, value): (LayoutLonghand, &LayoutValue)| {
        matches!(key, LayoutLonghand::Width | LayoutLonghand::Height)
            && matches!(value, LayoutValue::Length(_))
    };
    row.instance_frame
        && row.hit_target
        && !row.geometry.rect.size().is_empty()
        && view_root(model, view)
            .is_some_and(|root| crate::canvas::is_free_instance(model, root, row.id))
        && model
            .layout_record(row.id)
            .is_none_or(|record| record.iter().all(size_only))
        && !model
            .node_bindings(row.id)
            .any(|binding| matches!(binding.target.keys().first(), Some(&(WIDTH | HEIGHT))))
}

/// Resizes one placed component without touching its definition. Only a changed side is stored, so the other side keeps
/// following the definition.
fn resize_instance(
    model: &DocumentModel,
    scene: &CanvasScene,
    view: StableId,
    node: StableId,
    rect: Rect,
    new_modifier: &mut dyn FnMut() -> StableId,
) -> Result<Vec<Command>, Failure> {
    use stellar_commands::style_defaults::SetLayoutProperty;
    let row = first_row(scene, node).ok_or_else(stale_view)?;
    if !can_move(model, view, node)
        || !instance_resizable(model, view, row)
        || rect.size().is_empty()
        || Aabb::from_rect(rect).transformed(&row.world).is_none()
    {
        return Err(stale_view());
    }
    let (old, new) = (row.geometry.rect.size(), rect.size());
    let mut commands: Vec<Command> = [
        (LayoutLonghand::Width, old.width(), new.width()),
        (LayoutLonghand::Height, old.height(), new.height()),
    ]
    .into_iter()
    .filter(|(_, old, new)| old != new)
    .map(|(longhand, _, new)| {
        Command::SetLayoutProperty(SetLayoutProperty {
            node,
            longhand,
            value: LayoutValue::Length(new),
        })
    })
    .collect();
    if rect.origin() != Vec2::ZERO {
        let delta = transform_vector(row.world, rect.origin())
            .and_then(|world| parent_vector(scene, row, world))
            .ok_or_else(stale_view)?;
        commands.extend(move_command(model, node, node, delta, None, new_modifier)?);
    }
    Ok(commands)
}

/// 크기 핸들 결과 상자 `rect`(지금 local 좌표)를 쓰는 command.
///
/// 크기는 속성 탭과 같은 `width`·`height`(Line은 `x1`·`y1`·`x2`·`y2`) longhand의 `SetProperty`입니다. 상자 원점이
/// 바뀌면 Frame은 `transform`, Shape·Image는 위치 Transform modifier(없으면 맨 앞에 새로)를 바꿉니다.
fn resize_commands(
    model: &DocumentModel,
    node: StableId,
    payload: &NodePayload,
    rect: Rect,
    new_modifier: &mut dyn FnMut() -> StableId,
) -> Result<Vec<Command>, Failure> {
    use stellar_commands::document::frame::keys;
    use stellar_document::payload_metadata::{image_keys, shape_keys};
    let size = rect.size();
    if size.width() <= 0.0 || size.height() <= 0.0 {
        return Err(stale_view());
    }
    let origin = rect.origin();
    let sized = |width: PropertyKey, height: PropertyKey| -> Result<_, Failure> {
        Ok([
            (width, length(size.width())?),
            (height, length(size.height())?),
        ])
    };
    // (바꿀 longhand, 지금 local 상자의 원점)
    let (values, old_origin) = match payload {
        NodePayload::Frame(frame) => {
            let mut commands = changed_properties(model, node, sized(keys::WIDTH, keys::HEIGHT)?)?;
            if origin != Vec2::ZERO {
                let next = shifted(frame.transform, origin).ok_or_else(stale_view)?;
                commands.push(set_property(
                    node,
                    keys::TRANSFORM,
                    PropertyValue::Transform(next),
                ));
            }
            return Ok(commands);
        }
        NodePayload::Shape(ShapeGeometry::Line(line)) => {
            // 끝점을 이전 상자에서 새 상자로 같은 비율로 옮깁니다(길이 0인 축은 그대로 평행 이동).
            let min_x = line.start.x().min(line.end.x());
            let min_y = line.start.y().min(line.end.y());
            let old_w = (line.end.x() - line.start.x()).abs();
            let old_h = (line.end.y() - line.start.y()).abs();
            let sx = if old_w > 0.0 {
                size.width() / old_w
            } else {
                1.0
            };
            let sy = if old_h > 0.0 {
                size.height() / old_h
            } else {
                1.0
            };
            let x = |v: f32| number(origin.x() + (v - min_x) * sx);
            let y = |v: f32| number(origin.y() + (v - min_y) * sy);
            let values = [
                (shape_keys::X1, x(line.start.x())?),
                (shape_keys::Y1, y(line.start.y())?),
                (shape_keys::X2, x(line.end.x())?),
                (shape_keys::Y2, y(line.end.y())?),
            ];
            return changed_properties(model, node, values);
        }
        NodePayload::Shape(ShapeGeometry::Rectangle(_)) => {
            (sized(shape_keys::WIDTH, shape_keys::HEIGHT)?, Vec2::ZERO)
        }
        NodePayload::Shape(ShapeGeometry::Ellipse(ellipse)) => (
            sized(shape_keys::WIDTH, shape_keys::HEIGHT)?,
            ellipse.bounds.origin(),
        ),
        NodePayload::Shape(ShapeGeometry::Polygon(polygon)) => (
            sized(shape_keys::WIDTH, shape_keys::HEIGHT)?,
            polygon.bounds().origin(),
        ),
        NodePayload::Image(_) => (sized(image_keys::WIDTH, image_keys::HEIGHT)?, Vec2::ZERO),
        _ => return Err(stale_view()),
    };
    let mut commands = changed_properties(model, node, values)?;
    let shift = Vec2::new(origin.x() - old_origin.x(), origin.y() - old_origin.y())
        .map_err(|_| stale_view())?;
    if shift != Vec2::ZERO {
        let (modifier, transform) = resize_transform(model, node, false).ok_or_else(stale_view)?;
        let next = shifted(transform, shift).ok_or_else(stale_view)?;
        commands.push(transform_command(model, node, modifier, next, new_modifier));
    }
    Ok(commands)
}

/// 위치 Transform modifier를 `next`로 바꾸거나(없으면 맨 앞에 새로) 넣는 command.
///
/// `new_modifier`는 새 modifier를 넣을 때만 부릅니다. 제품 경로는 UUIDv7(`FreshIds`)을 넘깁니다.
fn transform_command(
    model: &DocumentModel,
    node: StableId,
    modifier: Option<ModifierId>,
    next: Transform2D,
    new_modifier: &mut dyn FnMut() -> StableId,
) -> Command {
    use stellar_commands::modifier_ops::{InsertModifier, SetModifierProperty};
    use stellar_core_types::order_key::OrderKey;
    use stellar_document::modifier::{ModifierEntry, ModifierKind};
    use stellar_document::modifier_metadata::keys::TRANSFORM_MATRIX;
    match modifier {
        Some(modifier) => Command::SetModifierProperty(SetModifierProperty {
            node,
            modifier,
            key: TRANSFORM_MATRIX,
            value: PropertyValue::Transform(next),
        }),
        None => {
            let order = OrderKey::between(
                None,
                model
                    .modifier_stack(node)
                    .and_then(|s| s.entries().first())
                    .map(|e| &e.order),
            );
            Command::InsertModifier(InsertModifier {
                node,
                entry: ModifierEntry {
                    id: ModifierId::new(new_modifier()),
                    order,
                    kind: ModifierKind::Transform,
                    enabled: true,
                    payload: ModifierPayload::Transform(next),
                },
            })
        }
    }
}

/// Line 끝점 핸들 한 번. 바뀐 `x1`·`y1`(시작) 또는 `x2`·`y2`(끝)만 씁니다.
fn line_end_commands(
    model: &DocumentModel,
    node: StableId,
    payload: &NodePayload,
    end: bool,
    point: Vec2,
) -> Result<Vec<Command>, Failure> {
    use stellar_document::payload_metadata::shape_keys;
    if !matches!(payload, NodePayload::Shape(ShapeGeometry::Line(_))) {
        return Err(stale_view());
    }
    let (x, y) = if end {
        (shape_keys::X2, shape_keys::Y2)
    } else {
        (shape_keys::X1, shape_keys::Y1)
    };
    changed_properties(
        model,
        node,
        [(x, number(point.x())?), (y, number(point.y())?)],
    )
}

/// 선택에서 다른 선택의 자손을 뺀 node(선택 순서).
pub(crate) fn selection_roots(
    model: &DocumentModel,
    root: StableId,
    selected: &[StableId],
) -> Option<Vec<StableId>> {
    let chosen: std::collections::BTreeSet<StableId> = selected.iter().copied().collect();
    let mut roots = Vec::with_capacity(selected.len());
    for &node in selected {
        let chain = ancestry(model, node, root)?;
        if !chain[1..].iter().any(|a| chosen.contains(a)) {
            roots.push(node);
        }
    }
    Some(roots)
}

/// 문서 node별 첫 캔버스 행 번호.
fn row_index(scene: &CanvasScene) -> std::collections::BTreeMap<StableId, usize> {
    let mut rows = std::collections::BTreeMap::new();
    for (index, row) in scene.frames.iter().enumerate() {
        rows.entry(row.id).or_insert(index);
    }
    rows
}

/// The box of `node` itself: a placed component also has rows for its definition children.
fn first_row(scene: &CanvasScene, node: StableId) -> Option<&CanvasFrame> {
    scene.frames.iter().find(|row| row.id == node)
}

/// world 벡터를 `row` 부모 공간 벡터로 바꿉니다(부모 행 world의 선형부 역변환). root는 world 그대로입니다.
fn parent_vector(scene: &CanvasScene, row: &CanvasFrame, vector: Vec2) -> Option<Vec2> {
    let parent = row
        .parent
        .map_or(Transform2D::identity(), |p| scene.frames[p as usize].world);
    transform_vector(parent.inverse()?, vector)
}

fn transform_vector(transform: Transform2D, vector: Vec2) -> Option<Vec2> {
    let (a, b, c, d, _, _) = transform.components();
    Vec2::new(
        a * vector.x() + c * vector.y(),
        b * vector.x() + d * vector.y(),
    )
    .ok()
}

/// `node`의 위치 Transform modifier와 그 값(속성 탭 `left`·`top`과 같은 규칙, ADR-0070).
fn position_transform(model: &DocumentModel, node: StableId) -> Option<(ModifierId, Transform2D)> {
    let entry = stellar_commands::inspector::position_modifier(model, node)?;
    match entry.payload {
        ModifierPayload::Transform(transform) => Some((entry.id, transform)),
        _ => None,
    }
}

/// `source`를 `delta`(부모 공간)만큼 옮기는 command를 `target`(복제본이면 remap 적용)에 대해 만듭니다.
///
/// Frame은 `transform`, 배치한 인스턴스는 배치가 기록한 Transform 하나, 그 밖의 node는 속성 탭 `left`·`top`과 같은
/// 위치 Transform modifier(없으면 맨 앞에 새로)를 바꿉니다. 이 저장 규칙은 캔버스 변형 엔진과 같은
/// `stellar_commands::arrange::place` 한 곳에 있습니다(ADR-0105 결정 1). 옮길 수 없는 node는 `Err`입니다.
fn move_command(
    model: &DocumentModel,
    source: StableId,
    target: StableId,
    delta: Vec2,
    remap: Option<&std::collections::BTreeMap<StableId, StableId>>,
    new_modifier: &mut dyn FnMut() -> StableId,
) -> Result<Option<Command>, Failure> {
    if !matches!(
        model.payload(source).ok_or_else(stale_view)?,
        NodePayload::Frame(_)
            | NodePayload::ComponentInstance(_)
            | NodePayload::Shape(_)
            | NodePayload::Text(_)
            | NodePayload::Image(_)
    ) {
        return Err(stale_view());
    }
    let Some(command) = stellar_commands::arrange::place::translate(
        model,
        source,
        delta.x(),
        delta.y(),
        new_modifier,
    )
    .map_err(|_| stale_view())?
    else {
        return Ok(None);
    };
    // 복제본의 modifier는 remap된 id이고, 새 modifier 자리는 원본 stack과 같습니다(DuplicateSubtree가 순서를 그대로 복사).
    let command = match command {
        Command::SetProperty(mut set) => {
            set.node = target;
            Command::SetProperty(set)
        }
        Command::SetModifierProperty(mut set) => {
            if let Some(map) = remap {
                let copy = map.get(&set.modifier.stable_id()).ok_or_else(stale_view)?;
                set.modifier = ModifierId::new(*copy);
            }
            Command::SetModifierProperty(set)
        }
        other => other,
    };
    Ok(Some(retarget(command, target)))
}

/// 원본 기준으로 만든 command의 대상 node를 `target`으로 바꿉니다.
fn retarget(command: Command, target: StableId) -> Command {
    match command {
        Command::SetModifierProperty(mut set) => {
            set.node = target;
            Command::SetModifierProperty(set)
        }
        Command::InsertModifier(mut insert) => {
            insert.node = target;
            Command::InsertModifier(insert)
        }
        other => other,
    }
}

/// 이동 command와 같은 판정으로 `node`를 옮길 수 있는지.
fn can_move(model: &DocumentModel, view: StableId, node: StableId) -> bool {
    let frame = matches!(model.payload(node), Some(NodePayload::Frame(_)));
    stellar_commands::lock::edit_permission(model, node, stellar_commands::lock::EditIntent::Move)
        .is_ok()
        && editable_ancestry(model, view, node, !frame).is_some()
        && Vec2::new(1.0, 0.0)
            .ok()
            .is_some_and(|probe| move_command(model, node, node, probe, None, &mut || node).is_ok())
}

/// Measures the gaps of `row` between boxes in parent space. Siblings count only when they overlap the node on the other
/// axis. `None` when the position comes from layout, an inset or a binding.
fn spacing(
    model: &DocumentModel,
    scene: &CanvasScene,
    view: StableId,
    row: &CanvasFrame,
) -> Option<CanvasSpacing> {
    use stellar_commands::arrange::align::{placement, Placement};
    use stellar_document::frame::keys::TRANSFORM;
    use stellar_document::layout_record::keys::{BOTTOM, LEFT, POSITION, RIGHT, TOP};
    use stellar_document::modifier_metadata::keys::TRANSFORM_MATRIX;
    let parent = scene.frames.get(row.parent? as usize)?;
    let root = view_root(model, view)?;
    let bound = model.node_bindings(row.id).any(|binding| {
        binding.target.keys().iter().any(|&key| {
            matches!(
                key,
                TRANSFORM | TRANSFORM_MATRIX | POSITION | LEFT | RIGHT | TOP | BOTTOM
            )
        })
    });
    if bound
        || !row.hit_target
        || placement(model, model.style_set().ok()?, root, row.id) != Placement::Free
    {
        return None;
    }
    let inverse = parent.world.inverse()?;
    let bounds = |item: &CanvasFrame| {
        let local = item.world.then(&inverse).ok()?;
        let b = Aabb::from_rect(item.geometry.rect).transformed(&local)?;
        Some(([b.min_x(), b.min_y()], [b.max_x(), b.max_y()]))
    };
    let (start, end) = bounds(row)?;
    let origin = parent.geometry.rect.origin();
    let mut edge = [origin.x(), origin.y()];
    let mut reference = [parent.id; 2];
    let mut limit: [Option<FiniteF32>; 2] = [None; 2];
    let siblings = scene.frames.iter();
    for sibling in siblings.filter(|item| item.parent == row.parent && item.id != row.id) {
        let (near, far) = bounds(sibling)?;
        for axis in 0..2 {
            let cross = 1 - axis;
            if near[cross] >= end[cross] || far[cross] <= start[cross] {
                continue;
            }
            if far[axis] <= start[axis] {
                if reference[axis] == parent.id || far[axis] > edge[axis] {
                    edge[axis] = far[axis];
                    reference[axis] = sibling.id;
                }
            } else {
                let distance = FiniteF32::new(far[axis] - start[axis]).ok()?;
                if limit[axis].is_none_or(|old| distance.get() < old.get()) {
                    limit[axis] = Some(distance);
                }
            }
        }
    }
    Some(CanvasSpacing {
        parent: parent.id,
        reference,
        gap: [
            FiniteF32::new(start[0] - edge[0]).ok()?,
            FiniteF32::new(start[1] - edge[1]).ok()?,
        ],
        limit,
    })
}

/// 형제 순서에서 `node` 바로 위(다음 형제 앞) 자리.
fn order_above(
    model: &DocumentModel,
    parent: StableId,
    node: StableId,
) -> Option<stellar_core_types::order_key::OrderKey> {
    let siblings = model.children_in_order(parent);
    let index = siblings.iter().position(|&s| s == node)?;
    let own = model.record(node)?.order_key;
    let next = siblings
        .get(index + 1)
        .and_then(|&n| model.record(n))
        .map(|r| r.order_key);
    Some(stellar_core_types::order_key::OrderKey::between(
        Some(&own),
        next.as_ref(),
    ))
}

#[allow(clippy::too_many_arguments)]
fn move_selection(
    window: &mut ProjectWindowSession,
    scene: &CanvasScene,
    request: RequestId,
    view: StableId,
    anchor: Option<StableId>,
    delta: Vec2,
    parent_space: bool,
    duplicate: bool,
) -> Result<(), Failure> {
    use stellar_commands::duplicate::DuplicateSubtree;
    use stellar_commands::id::CommandOrigin;
    use stellar_commands::transaction::CommandTransaction;
    let model = window.document().ok_or_else(stale_view)?.model();
    let root = view_root(model, view).ok_or_else(stale_view)?;
    let selected = window.view().selection().ids().to_vec();
    let roots = selection_roots(model, root, &selected).ok_or_else(stale_view)?;
    if roots.is_empty() {
        return Err(stale_view());
    }
    if let Some(anchor) = anchor {
        // 드래그를 시작한 행을 지금 선택이 덮어야 합니다(Shift로 뺀 node를 끌면 옮기지 않음).
        let chain = ancestry(model, anchor, root).ok_or_else(stale_view)?;
        if !chain.iter().any(|n| selected.contains(n)) {
            return Err(stale_view());
        }
    }
    if delta == Vec2::ZERO && !duplicate {
        return Ok(());
    }
    let rows = row_index(scene);
    let id = super::frame_move::command_id(window.window(), request);
    // 복제본과 새 위치 Transform modifier의 ID는 UUIDv7(OS 난수)입니다. command ID에서 파생하지 않습니다.
    let mut ids = super::frame_move::FreshIds::default();
    let revision = window.revision();
    let mut transaction = CommandTransaction::new(id, CommandOrigin::User);
    let mut commands = 0;
    let mut copies = Vec::new();
    for &node in &roots {
        let frame = matches!(model.payload(node), Some(NodePayload::Frame(_)));
        stellar_commands::lock::edit_permission(
            model,
            node,
            stellar_commands::lock::EditIntent::Move,
        )
        .map_err(|_| stale_view())?;
        editable_ancestry(model, view, node, !frame).ok_or_else(stale_view)?;
        let local = if parent_space {
            delta
        } else {
            let row = rows.get(&node).ok_or_else(stale_view)?;
            parent_vector(scene, &scene.frames[*row], delta).ok_or_else(stale_view)?
        };
        let (target, remap) = if duplicate {
            if node == root {
                return Err(stale_view());
            }
            let parent = parent_of(model, node).ok_or_else(stale_view)?;
            let order = order_above(model, parent, node).ok_or_else(stale_view)?;
            let plan = DuplicateSubtree::plan_with(model, node, parent, order, &mut || ids.next())
                .map_err(|_| stale_view())?;
            let copy = plan.copy_root().ok_or_else(stale_view)?;
            let remap: std::collections::BTreeMap<_, _> = plan.remap.iter().copied().collect();
            transaction = transaction.with_command(revision, Command::DuplicateSubtree(plan));
            commands += 1;
            copies.push(copy);
            (copy, Some(remap))
        } else {
            (node, None)
        };
        if let Some(command) =
            move_command(model, node, target, local, remap.as_ref(), &mut || {
                ids.next()
            })?
        {
            transaction = transaction.with_command(revision, command);
            commands += 1;
        }
    }
    // 새 ID를 만들지 못했으면(NIL) 적용하지 않습니다.
    ids.finish()?;
    if commands == 0 {
        return Ok(());
    }
    // 화살표 이동(부모 공간, 누른 행 없음)은 속성 탭 `left`·`top` 반복 입력과 같은 grouping으로 기록합니다. 0.5초 안에
    // 이어 누르면 Undo 한 번이고, 선택·다른 편집이 끼면 새 항목입니다.
    let repeat = (parent_space && anchor.is_none() && !duplicate).then(|| {
        super::inspector::repeat_key(
            model,
            &selected,
            stellar_commands::inspector::InspectorProperty::Left,
        )
    });
    use crate::window_session::history_label::{DUPLICATE, MOVE};
    if duplicate {
        let primary = copies.last().copied();
        window.apply_and_select(&transaction, Selection::new(copies, primary), DUPLICATE)
    } else if let Some(key) = repeat {
        window.apply_grouped(&transaction, key, &super::inspector::InstantClock, MOVE)
    } else {
        window.apply(&transaction, MOVE)
    }
    .map_err(view_failure)?;
    Ok(())
}

fn stale_view() -> Failure {
    Failure::new(
        RequestFailure::UnknownView,
        "캔버스의 View·선택·편집 상태가 변경되었습니다",
    )
}

pub(crate) fn view_root(model: &DocumentModel, view: StableId) -> Option<StableId> {
    model
        .definition()
        .pages
        .iter()
        .flat_map(|page| &page.views)
        .find(|v| v.id == view)
        .map(|v| v.root_frame)
}

pub(crate) fn parent_of(model: &DocumentModel, node: StableId) -> Option<StableId> {
    let fields = model
        .runtime_id(node)
        .and_then(|id| model.columns().get(id))?;
    fields.parent.and_then(|id| model.stable_id(id))
}

/// `[node, 부모, …, root]`. root 아래가 아니면 `None`입니다.
fn ancestry(model: &DocumentModel, node: StableId, root: StableId) -> Option<Vec<StableId>> {
    let mut chain = vec![node];
    let mut current = node;
    while current != root {
        current = parent_of(model, current)?;
        chain.push(current);
    }
    Some(chain)
}

/// 클릭이 고를 node. 지금 선택과 같은 깊이(선택의 부모가 조상이면 그 자식)를 먼저, 없으면 root의 직계 자식을 고릅니다.
pub(super) fn point_target(
    model: &DocumentModel,
    root: StableId,
    current: &[StableId],
    leaf: StableId,
    deep: bool,
    enter: bool,
) -> Option<StableId> {
    let chain = ancestry(model, leaf, root)?;
    if deep {
        return Some(leaf);
    }
    for i in 1..chain.len() {
        let scope = chain[i];
        let entered = enter && current.contains(&scope);
        let sibling = current
            .iter()
            .any(|&s| s != scope && parent_of(model, s) == Some(scope));
        if entered || sibling {
            return Some(chain[i - 1]);
        }
    }
    Some(match chain.len() {
        1 => root,
        n => chain[n - 2],
    })
}

/// `target`을 뺀 선택. 주 선택이 빠지면 남은 마지막 node가 주 선택입니다.
fn without(current: &Selection, target: StableId) -> Selection {
    let rest: Vec<StableId> = current
        .ids()
        .iter()
        .copied()
        .filter(|&id| id != target)
        .collect();
    let primary = current
        .primary()
        .filter(|&p| p != target)
        .or(rest.last().copied());
    Selection::new(rest, primary)
}

/// 고른 선택과 다음 누름·놓음까지 미룰 변경.
fn resolve_pick(
    window: &ProjectWindowSession,
    scene: Option<&CanvasScene>,
    view: StableId,
    pick: CanvasPick,
    deferred: Option<DeferredPick>,
) -> Result<(Selection, Option<DeferredPick>), Failure> {
    if window.tabs().active_view() != Some(view) {
        return Err(stale_view());
    }
    let model = window.document().ok_or_else(stale_view)?.model();
    let root = view_root(model, view).ok_or_else(stale_view)?;
    let current = window.view().selection().clone();
    let ids = current.ids();
    match pick {
        CanvasPick::Point {
            phase: PickPhase::Release,
            ..
        } => {
            // 누를 때 이미 선택에 있던 node를 끌지 않고 놓았습니다. 미룬 변경을 적용합니다.
            let selection = match deferred
                .filter(|d| d.view == view && started_at_current(window, Some(d.pressed_at)))
            {
                Some(d) if d.toggle => without(&current, d.target),
                Some(d) if current.contains(d.target) => Selection::new([d.target], Some(d.target)),
                _ => current,
            };
            Ok((selection, None))
        }
        CanvasPick::Point {
            leaf,
            toggle,
            deep,
            enter,
            phase,
        } => {
            // The clicked row may have been hidden or removed since it was drawn. That is not a click on empty space, so
            // it must not clear the selection.
            let target = leaf
                .map(|leaf| {
                    Some(leaf)
                        .filter(|&leaf| SelectionPolicy::default().is_selectable(model, leaf))
                        .and_then(|leaf| point_target(model, root, ids, leaf, deep, enter))
                        .ok_or_else(stale_view)
                })
                .transpose()?;
            if let Some(target) =
                target.filter(|&t| phase == PickPhase::Press && current.contains(t))
            {
                // 이미 고른 node를 누르면 여러 개를 함께 끌 수 있도록 선택을 그대로 둡니다.
                let deferred = DeferredPick {
                    view,
                    pressed_at: (window.revision(), window.history_sequence()),
                    target,
                    toggle,
                };
                return Ok((current, Some(deferred)));
            }
            Ok((
                match (target, toggle) {
                    (None, false) => Selection::empty(),
                    (None, true) => current,
                    (Some(target), false) => Selection::new([target], Some(target)),
                    (Some(target), true) if current.contains(target) => without(&current, target),
                    (Some(target), true) => {
                        Selection::new(ids.iter().copied().chain([target]), Some(target))
                    }
                },
                None,
            ))
        }
        CanvasPick::Area {
            from,
            to,
            contain,
            add,
        } => {
            let area = Aabb::new(
                from.x().min(to.x()),
                from.y().min(to.y()),
                from.x().max(to.x()),
                from.y().max(to.y()),
            )
            .ok_or_else(stale_view)?;
            let bounds = scene.map(world_bounds).unwrap_or_default();
            let hits: Vec<StableId> = selectable_root_children(model, root)
                .into_iter()
                .filter(|child| {
                    bounds.get(child).is_some_and(|b| {
                        if contain {
                            b.min_x() >= area.min_x()
                                && b.min_y() >= area.min_y()
                                && b.max_x() <= area.max_x()
                                && b.max_y() <= area.max_y()
                        } else {
                            b.intersects(&area)
                        }
                    })
                })
                .collect();
            let selection = if add {
                let primary = hits.last().copied().or(current.primary());
                Selection::new(ids.iter().copied().chain(hits), primary)
            } else {
                let primary = hits.last().copied();
                Selection::new(hits, primary)
            };
            Ok((selection, None))
        }
    }
}

/// 영역 선택과 Select All이 공유하는 활성 View root의 선택 가능한 직계 자식.
pub(super) fn selectable_root_children(model: &DocumentModel, root: StableId) -> Vec<StableId> {
    model
        .children_in_order(root)
        .into_iter()
        .filter(|child| {
            model
                .runtime_id(*child)
                .and_then(|id| model.columns().get(id))
                .is_some_and(|fields| fields.visible && !fields.locked)
        })
        .collect()
}

/// 문서 node별 world 경계. 같은 node의 행(인스턴스 투영)은 합칩니다.
fn world_bounds(scene: &CanvasScene) -> std::collections::BTreeMap<StableId, Aabb> {
    let mut bounds = std::collections::BTreeMap::new();
    for row in &scene.frames {
        let Some(b) = Aabb::from_rect(row.geometry.rect).transformed(&row.world) else {
            continue;
        };
        bounds
            .entry(row.id)
            .and_modify(|a: &mut Aabb| *a = a.union(&b))
            .or_insert(b);
    }
    bounds
}

/// 표시한 선택의 상자와 편집 가능 범위. 셸은 이 값으로 외곽선·핸들·크기 라벨만 그립니다.
pub(crate) fn selection_items(
    session: &ProjectWindowSession,
    scene: Option<&CanvasScene>,
) -> Arc<[CanvasSelectionItem]> {
    let (Some(scene), Some(document), Some(view)) =
        (scene, session.document(), session.tabs().active_view())
    else {
        return Arc::from([]);
    };
    let model = document.model();
    let ids = session.view().selection().ids();
    if ids.is_empty() {
        return Arc::from([]);
    }
    let rows = row_index(scene);
    let mut items = Vec::with_capacity(ids.len());
    for &id in ids {
        let (Some(row), Some(payload)) = (
            rows.get(&id).map(|&index| &scene.frames[index]),
            model.payload(id),
        ) else {
            continue;
        };
        let (kind, radii, radius) = match payload {
            NodePayload::Frame(frame) => (
                CanvasNodeKind::Frame,
                frame.corner_radius,
                Some(RadiusHandles::PerCorner),
            ),
            NodePayload::Shape(ShapeGeometry::Rectangle(rect)) => (
                CanvasNodeKind::Rectangle,
                rect.corner_radius,
                Some(RadiusHandles::PerCorner),
            ),
            NodePayload::Shape(ShapeGeometry::Polygon(polygon)) => {
                let r = polygon.corner_radius();
                (
                    CanvasNodeKind::Polygon,
                    CornerRadius::new(r, r, r, r).unwrap_or(CornerRadius::ZERO),
                    Some(RadiusHandles::Uniform),
                )
            }
            NodePayload::Shape(ShapeGeometry::Ellipse(_)) => {
                (CanvasNodeKind::Ellipse, CornerRadius::ZERO, None)
            }
            NodePayload::Shape(ShapeGeometry::Line(_)) => {
                (CanvasNodeKind::Line, CornerRadius::ZERO, None)
            }
            NodePayload::Text(_) => (CanvasNodeKind::Text, CornerRadius::ZERO, None),
            NodePayload::Image(_) => (CanvasNodeKind::Image, CornerRadius::ZERO, None),
            NodePayload::ComponentInstance(_) => {
                (CanvasNodeKind::Instance, CornerRadius::ZERO, None)
            }
            _ => continue,
        };
        let frame = kind == CanvasNodeKind::Frame;
        let movable = can_move(model, view, id);
        let resizable = movable
            && match kind {
                CanvasNodeKind::Text => false,
                CanvasNodeKind::Instance => instance_resizable(model, view, row),
                _ => resize_transform(model, id, frame).is_some(),
            };
        let fixed = kind != CanvasNodeKind::Text;
        let line = match payload {
            NodePayload::Shape(ShapeGeometry::Line(line)) => Some([line.start, line.end]),
            _ => None,
        };
        items.push(CanvasSelectionItem {
            id,
            kind,
            world: row.world,
            rect: row.geometry.rect,
            radii,
            movable,
            resizable,
            radius: radius.filter(|_| resizable),
            fixed: [fixed, fixed],
            line,
            spacing: (movable && ids.len() == 1)
                .then(|| spacing(model, scene, view, row).map(Box::new))
                .flatten(),
        });
    }
    items.into()
}

/// 크기를 바꿀 때 원점 이동을 기록할 변환. Frame은 자기 transform, 그 밖은 위치 Transform modifier가 하나뿐인
/// Transform일 때 그 값(없으면 항등)입니다. Transform이 여럿이면 어느 것을 바꿀지 모호해 크기 핸들이 없습니다.
pub(super) fn resize_transform(
    model: &DocumentModel,
    node: StableId,
    frame: bool,
) -> Option<(Option<ModifierId>, Transform2D)> {
    if frame {
        let Some(NodePayload::Frame(payload)) = model.payload(node) else {
            return None;
        };
        return Some((None, payload.transform));
    }
    let stack = model.modifier_stack(node);
    crate::canvas::shape::shape_style(stack)?;
    let transforms = stack.map_or(0, |stack| {
        stack
            .entries()
            .iter()
            .filter(|e| e.enabled && matches!(e.payload, ModifierPayload::Transform(_)))
            .count()
    });
    match (transforms, position_transform(model, node)) {
        (0, None) => Some((None, Transform2D::identity())),
        (1, Some((id, transform))) => Some((Some(id), transform)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window_session::test_fixtures::{
        identity, sample_document, saved_project_with, sid, window, TempDir,
    };
    use stellar_core_types::value::Size2;
    use stellar_document::frame::FramePayload;

    /// The root (10) is 200 by 100. In it, 11 is 40 by 20 at (10, 10) and 12 is 40 by 20 at (80, 15).
    fn session(tag: &str, first_visible: bool) -> (TempDir, ProjectWindowSession) {
        let mut model = sample_document();
        let frame = |size: [f32; 2], at: [f32; 2]| {
            NodePayload::Frame(FramePayload {
                size: Size2::new(size[0], size[1]).unwrap(),
                transform: Transform2D::new(1., 0., 0., 1., at[0], at[1]).unwrap(),
                ..FramePayload::default()
            })
        };
        for (id, payload) in [
            (10, frame([200., 100.], [0., 0.])),
            (11, frame([40., 20.], [10., 10.])),
            (12, frame([40., 20.], [80., 15.])),
        ] {
            model.set_payload(sid(id), payload).unwrap();
        }
        let mut first = model.remove_leaf(sid(11)).unwrap();
        first.visible = first_visible;
        model.insert_node(first).unwrap();
        let project = saved_project_with(tag, &[&model]);
        let mut session = ProjectWindowSession::load(identity(project.path()), window(1)).unwrap();
        session.select(Selection::new([sid(12)], None)).unwrap();
        (project, session)
    }

    fn drawn(session: &ProjectWindowSession) -> CanvasScene {
        CanvasScene::with_library(
            session.document().unwrap().model(),
            sid(10),
            None,
            &Default::default(),
            None,
            None,
        )
    }

    fn gaps(session: &ProjectWindowSession) -> (CanvasSpacing, [f32; 2]) {
        let items = selection_items(session, Some(&drawn(session)));
        let shown = *items[0].spacing.clone().unwrap();
        let values = shown.gap.map(|gap| gap.get());
        (shown, values)
    }

    /// A gap measured to the wrong box would silently save a wrong position.
    #[test]
    fn a_gap_moves_only_the_selected_layer_and_refuses_an_old_value() {
        let (_project, mut session) = session("canvas-gap", true);
        let (shown, values) = gaps(&session);
        assert_eq!(shown.reference, [sid(11), sid(10)]);
        assert_eq!(values, [30., 15.]);
        let edit = |value: f32| CanvasEdit::Spacing {
            node: sid(12),
            axis: 0,
            reference: shown.reference[0],
            previous: shown.gap[0],
            value: FiniteF32::new(value).unwrap(),
        };
        let scene = drawn(&session);
        assert!(apply_edit(&mut session, &scene, RequestId(1), sid(3), edit(8.)).is_ok());
        assert_eq!(gaps(&session).1, [8., 15.]);
        let scene = drawn(&session);
        assert!(apply_edit(&mut session, &scene, RequestId(2), sid(3), edit(9.)).is_err());
        session.undo().unwrap();
        assert_eq!(gaps(&session).0, shown);
    }

    /// Selecting a layer that was hidden after it was drawn would let the next key press delete something unseen.
    #[test]
    fn a_click_on_a_hidden_layer_keeps_the_selection() {
        let (_project, session) = session("canvas-hidden-click", false);
        let click = |leaf| CanvasPick::Point {
            leaf,
            toggle: false,
            deep: false,
            enter: false,
            phase: PickPhase::Click,
        };
        assert!(resolve_pick(&session, None, sid(3), click(Some(sid(11))), None).is_err());
        assert!(resolve_pick(&session, None, sid(3), click(None), None).is_ok());
    }
}
