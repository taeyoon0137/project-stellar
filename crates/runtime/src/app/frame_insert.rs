//! 자유 배치 Frame에 새 Frame, Shape, 컴포넌트 인스턴스 또는 완성된 Text를 삽입하고 선택합니다. 캔버스에서 입력하는 Text는
//! `text_input`의 첫 확정이 만듭니다.

use super::frame_move::{command_id, editable_frame, fresh_ids};
use super::*;
use stellar_commands::{
    command::Command, id::CommandOrigin, node_ops::InsertNode, transaction::CommandTransaction,
};
use stellar_core_types::color::{Color, ColorSpace};
use stellar_core_types::order_key::OrderKey;
use stellar_core_types::reference::ComponentRef;
use stellar_core_types::value::{Angle, FiniteF32, Rect, Size2, Transform2D, Vec2};
use stellar_document::component::instance::ComponentInstancePayload;
use stellar_document::frame::{CornerRadius, FramePayload};
use stellar_document::layout_record::{LayoutLonghand, LayoutRecord};
use stellar_document::modifier::{ModifierEntry, ModifierId, ModifierPayload, ModifierStack};
use stellar_document::records::{NodePayload, NodeRecord};
use stellar_document::shape::{
    EllipseParams, LineCap, LineParams, PolygonParams, RectangleParams, ShapeGeometry,
};
use stellar_document::text::{edit_text, TextPayload, TextRange};

/// 새 도형의 단색 칠(D7). 셸이 앱 설정 값을 넘기고 코어는 기본 색을 두지 않습니다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShapePaint {
    /// Fill modifier 색. `None`이면 Fill을 만들지 않습니다.
    pub fill: Option<Color>,
    /// Stroke modifier 색과 두께. Line은 반드시 있어야 합니다.
    pub stroke: Option<(Color, FiniteF32)>,
}

/// Finished content to place on a screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScreenContent {
    /// One instance of a component from [`RuntimeState::canvas_components`].
    Component(StableId),
    /// One text with the default style of the document.
    Text(String),
}

enum CanvasItem {
    Frame(Rect),
    Content {
        origin: Vec2,
        name: String,
        payload: Box<NodePayload>,
    },
    Shape {
        origin: Vec2,
        geometry: ShapeGeometry,
        paint: ShapePaint,
    },
}

impl RuntimeState {
    /// The loaded components that the canvas of this window can draw, as JSON `[{"id", "name"}]`. `None` for an unknown
    /// window.
    pub fn canvas_components(&self, session: WindowSessionHandle) -> Option<String> {
        use stellar_agent_host::json::{self, JsonValue as Json};
        let library = self.window(session)?.component_library.as_ref();
        let rows = library
            .into_iter()
            .flat_map(|library| library.definitions.iter())
            .filter(|entry| crate::canvas::draws_component(entry))
            .map(|entry| {
                let definition = entry.definition();
                Json::object(vec![
                    ("id", Json::string(definition.reference().id().to_string())),
                    ("name", Json::string(definition.display_name())),
                ])
            });
        Some(json::write(&Json::Array(rows.collect())))
    }
}

impl AppRuntime {
    /// Places finished content at `origin`, a point in the root Frame of the active screen, and selects it with one
    /// Undo entry (ADR-0206). Content that the canvas cannot draw is refused before it reaches the history.
    pub fn add_screen_content(
        &self,
        session: WindowSessionHandle,
        view: StableId,
        revision: DocumentRevision,
        origin: Vec2,
        content: ScreenContent,
    ) -> Result<RequestId, RequestError> {
        self.submit(move |ctx, request| {
            let entry = ctx
                .app_sessions_mut()
                .windows
                .get_mut(&session)
                .ok_or_else(|| unknown_window(session))?;
            place_content(entry, request, view, revision, origin, content)?;
            Ok(RuntimeEvent::WindowViewChanged { request, session })
        })
    }

    /// 부모의 local 공간에서 그린 영역에 Frame을 삽입하고 선택합니다.
    pub fn insert_canvas_frame(
        &self,
        session: WindowSessionHandle,
        view: StableId,
        revision: DocumentRevision,
        parent: StableId,
        bounds: Rect,
    ) -> Result<RequestId, RequestError> {
        self.insert_canvas_item(
            session,
            view,
            revision,
            parent,
            Some(CanvasItem::Frame(bounds)),
        )
    }

    /// 방향이 있는 두 부모 local 점으로 도형을 만들고, 선택까지 한 history 항목에 기록합니다.
    /// 칠은 셸이 넘긴 앱 설정 값(D7)을 그대로 Fill·Stroke modifier로 기록합니다.
    #[allow(clippy::too_many_arguments)]
    pub fn insert_canvas_shape(
        &self,
        session: WindowSessionHandle,
        view: StableId,
        revision: DocumentRevision,
        parent: StableId,
        kind: ShapeKind,
        points: [Vec2; 2],
        paint: ShapePaint,
    ) -> Result<RequestId, RequestError> {
        self.insert_canvas_item(
            session,
            view,
            revision,
            parent,
            shape_from_points(kind, points, paint),
        )
    }

    fn insert_canvas_item(
        &self,
        session: WindowSessionHandle,
        view: StableId,
        revision: DocumentRevision,
        parent: StableId,
        item: Option<CanvasItem>,
    ) -> Result<RequestId, RequestError> {
        self.submit(move |ctx, request| {
            let window = window_mut(ctx, session)?;
            let item = item.ok_or_else(|| {
                Failure::new(
                    RequestFailure::UnknownView,
                    "도형의 원점 또는 크기가 유효하지 않습니다",
                )
            })?;
            insert_item(window, request, view, revision, parent, item)?;
            Ok(RuntimeEvent::WindowViewChanged { request, session })
        })
    }
}

fn shape_from_points(
    kind: ShapeKind,
    [start, end]: [Vec2; 2],
    paint: ShapePaint,
) -> Option<CanvasItem> {
    // 선은 Stroke 없이는 보이지 않고, 닫힌 도형도 칠이 하나는 있어야 캔버스에서 고를 수 있습니다.
    let painted = match kind {
        ShapeKind::Line => paint.stroke.is_some(),
        _ => paint.fill.is_some() || paint.stroke.is_some(),
    };
    if !painted || paint.stroke.is_some_and(|(_, width)| width.get() <= 0.0) {
        return None;
    }
    let delta = Vec2::new(end.x() - start.x(), end.y() - start.y()).ok()?;
    let size = Size2::new(delta.x().abs(), delta.y().abs()).ok()?;
    let origin = Vec2::new(start.x().min(end.x()), start.y().min(end.y())).ok()?;
    let bounds = Rect::new(Vec2::ZERO, size);
    let geometry = match kind {
        ShapeKind::Line if delta != Vec2::ZERO => {
            return Some(CanvasItem::Shape {
                origin: start,
                geometry: ShapeGeometry::Line(LineParams {
                    start: Vec2::ZERO,
                    end: delta,
                    cap: LineCap::Butt,
                }),
                paint,
            });
        }
        ShapeKind::Rectangle if !size.is_empty() => ShapeGeometry::Rectangle(RectangleParams {
            size,
            corner_radius: CornerRadius::ZERO,
        }),
        ShapeKind::Ellipse if !size.is_empty() => {
            ShapeGeometry::Ellipse(EllipseParams::new(bounds).ok()?)
        }
        ShapeKind::Polygon if !size.is_empty() => {
            ShapeGeometry::Polygon(PolygonParams::new(bounds, 5, Angle::new(0.).ok()?, 0.).ok()?)
        }
        _ => return None,
    };
    Some(CanvasItem::Shape {
        origin,
        geometry,
        paint,
    })
}

fn place_content(
    entry: &mut WindowEntry,
    request: RequestId,
    view: StableId,
    revision: DocumentRevision,
    origin: Vec2,
    content: ScreenContent,
) -> Result<StableId, Failure> {
    let refuse = |message: &str| Failure::new(RequestFailure::UnknownView, message);
    let window = &mut entry.session;
    if entry.text.is_some() || window.edit_in_progress() {
        return Err(refuse("진행 중인 편집을 마친 뒤 추가하세요"));
    }
    if window.revision() != revision || window.tabs().active_view() != Some(view) {
        return Err(refuse("화면이 바뀌었습니다. 다시 시도하세요"));
    }
    let model = window
        .document()
        .ok_or_else(|| refuse("열린 문서가 없습니다"))?
        .model();
    let parent = super::canvas_gesture::view_root(model, view)
        .ok_or_else(|| refuse("화면이 문서에 없습니다"))?;
    let root =
        editable_frame(model, view, parent).ok_or_else(|| refuse("편집할 수 없는 화면입니다"))?;
    let visible = model
        .runtime_id(parent)
        .and_then(|id| model.columns().get(id))
        .is_some_and(|fields| fields.visible);
    let inside = |at: f32, length: f32| (0.0..length).contains(&at);
    if !visible || !inside(origin.x(), root.size.width()) || !inside(origin.y(), root.size.height())
    {
        return Err(refuse("보이는 화면 안의 위치를 고르세요"));
    }
    let (name, payload) = match content {
        ScreenContent::Component(id) => {
            let reference = ComponentRef::new(id);
            let definition = entry
                .canvas
                .library
                .as_ref()
                .and_then(|library| library.definitions.get(reference))
                .filter(|definition| crate::canvas::draws_component(definition))
                .ok_or_else(|| refuse("이 컴포넌트를 찾을 수 없거나 캔버스에 그릴 수 없습니다"))?;
            (
                definition.definition().display_name().to_owned(),
                NodePayload::ComponentInstance(ComponentInstancePayload::new(reference)),
            )
        }
        ScreenContent::Text(text) => {
            super::text_input::check_storable_text(&text)?;
            let style = model.definition().text_styles.resolve(0, None);
            if style.is_none_or(|style| style.typography.record().is_err()) {
                return Err(refuse("문서에 새 글이 쓸 기본 글자 스타일이 없습니다"));
            }
            let start = TextRange::new(0, 0).expect("empty range");
            let payload = edit_text(&TextPayload::empty(0), start, &text, &[])
                .map_err(|error| refuse(&error.to_string()))?;
            if !entry.canvas.can_draw_text(window, &payload) {
                return Err(refuse(
                    "글꼴을 아직 읽고 있거나 이 글자를 그릴 글꼴이 없습니다. 잠시 뒤에도 같으면 글자를 바꾸세요",
                ));
            }
            ("Text".into(), NodePayload::Text(payload))
        }
    };
    let item = CanvasItem::Content {
        origin,
        name,
        payload: Box::new(payload),
    };
    insert_item(window, request, view, revision, parent, item)
}

fn insert_item(
    window: &mut ProjectWindowSession,
    request: RequestId,
    view: StableId,
    revision: DocumentRevision,
    parent: StableId,
    item: CanvasItem,
) -> Result<StableId, Failure> {
    let invalid = || {
        Failure::new(
            RequestFailure::UnknownView,
            "레이어를 추가할 뷰·부모·위치 또는 내용이 유효하지 않습니다",
        )
    };
    if window.revision() != revision || window.tabs().active_view() != Some(view) {
        return Err(invalid());
    }
    let model = window.document().ok_or_else(invalid)?.model();
    editable_frame(model, view, parent).ok_or_else(invalid)?;
    let id = command_id(window.window(), request);
    // 새 node와 modifier는 독립 UUIDv7을 씁니다.
    let [node, transform_id, fill_id, stroke_id] = fresh_ids()?;
    let origin = match &item {
        CanvasItem::Frame(bounds) if !bounds.is_empty() => bounds.origin(),
        CanvasItem::Shape { origin, .. } | CanvasItem::Content { origin, .. } => *origin,
        _ => return Err(invalid()),
    };
    let transform =
        Transform2D::new(1.0, 0.0, 0.0, 1.0, origin.x(), origin.y()).map_err(|_| invalid())?;
    let (name, payload, modifiers) = match item {
        CanvasItem::Content { name, payload, .. } => (
            name,
            *payload,
            [Some(ModifierPayload::Transform(transform)), None, None],
        ),
        CanvasItem::Frame(bounds) => (
            "Frame".to_owned(),
            NodePayload::Frame(FramePayload {
                size: bounds.size(),
                transform,
                background: Some(
                    Color::new(ColorSpace::Srgb, 1.0, 1.0, 1.0, 1.0).expect("opaque white"),
                ),
                ..FramePayload::default()
            }),
            [None, None, None],
        ),
        CanvasItem::Shape {
            geometry, paint, ..
        } => {
            let name = match geometry.kind() {
                ShapeKind::Rectangle => "Rectangle",
                ShapeKind::Ellipse => "Ellipse",
                ShapeKind::Line => "Line",
                ShapeKind::Polygon => "Polygon",
            };
            // 캔버스 평가 순서(Transform → Fill → Stroke)대로 쌓습니다.
            (
                name.to_owned(),
                NodePayload::Shape(geometry),
                [
                    Some(ModifierPayload::Transform(transform)),
                    paint.fill.map(|color| ModifierPayload::Fill { color }),
                    paint
                        .stroke
                        .map(|(color, width)| ModifierPayload::Stroke { color, width }),
                ],
            )
        }
    };
    // The same width as a text typed on the canvas.
    let layout = matches!(payload, NodePayload::Text(_)).then(|| {
        let mut layout = LayoutRecord::new(node);
        layout
            .set(LayoutLonghand::Width, crate::canvas::text::edit::AUTO_WIDTH)
            .map(|_| layout)
    });
    let mut insert = InsertNode::single(NodeRecord {
        id: node,
        parent: Some(parent),
        order_key: model.next_child_order_key(parent),
        visible: true,
        locked: false,
        display_name: name,
        payload,
    });
    if let Some(layout) = layout {
        insert.layout_records.push(layout.map_err(|_| invalid())?);
    }
    let mut stack = ModifierStack::new(node);
    for (modifier, payload) in [transform_id, fill_id, stroke_id]
        .into_iter()
        .zip(modifiers)
        .filter_map(|(id, payload)| Some((id, payload?)))
    {
        let order = OrderKey::between(stack.entries().last().map(|entry| &entry.order), None);
        stack
            .insert(ModifierEntry {
                id: ModifierId::new(modifier),
                order,
                kind: payload.kind(),
                enabled: true,
                payload,
            })
            .map_err(|_| invalid())?;
    }
    if !stack.entries().is_empty() {
        insert.modifier_stacks.push(stack);
    }
    let transaction = CommandTransaction::new(id, CommandOrigin::User)
        .with_command(revision, Command::InsertNode(insert));
    window
        .insert_and_select(
            &transaction,
            node,
            crate::window_session::history_label::INSERT,
        )
        .map_err(view_failure)?;
    Ok(node)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window_session::test_fixtures::{
        identity, sample_document, saved_project, saved_project_with, sid, window,
    };
    use stellar_commands::selection::Selection;
    use stellar_core_types::value::{Size2, Vec2};
    use stellar_document::text_styles::DocumentTextStyles;

    /// Settings ▸ 캔버스 초기값과 같은 칠(#D9D9D9 채우기, #000000 1px 선).
    fn settings_paint(kind: ShapeKind) -> ShapePaint {
        let fill = Color::new(ColorSpace::Srgb, 217. / 255., 217. / 255., 217. / 255., 1.).unwrap();
        let line = Color::new(ColorSpace::Srgb, 0., 0., 0., 1.).unwrap();
        if kind == ShapeKind::Line {
            ShapePaint {
                fill: None,
                stroke: Some((line, FiniteF32::ONE)),
            }
        } else {
            ShapePaint {
                fill: Some(fill),
                stroke: None,
            }
        }
    }

    #[test]
    fn drawn_shapes_preserve_local_geometry_paint_selection_and_history_on_reopen() {
        let project = saved_project("draw-shapes");
        let mut session = ProjectWindowSession::load(identity(project.path()), window(1)).unwrap();
        let parent = sid(11);
        session.select(Selection::new([parent], None)).unwrap();
        let point = |x, y| Vec2::new(x, y).unwrap();
        let start = point(25., 35.);
        let targets = [
            (ShapeKind::Ellipse, point(5., 11.)),
            (ShapeKind::Polygon, point(5., 11.)),
            (ShapeKind::Line, point(-12., 35.)),
            (ShapeKind::Line, point(25., -12.)),
            (ShapeKind::Line, point(-12., 50.)),
        ];
        for kind in ShapeKind::ALL {
            assert!(shape_from_points(kind, [start, start], settings_paint(kind)).is_none());
            // 칠이 없거나 두께 0인 선은 보이지 않는 도형이라 만들지 않습니다.
            let unpainted = ShapePaint {
                fill: None,
                stroke: None,
            };
            assert!(shape_from_points(kind, [start, point(5., 11.)], unpainted).is_none());
        }
        let hairline = ShapePaint {
            fill: None,
            stroke: Some((
                Color::new(ColorSpace::Srgb, 0., 0., 0., 1.).unwrap(),
                FiniteF32::ZERO,
            )),
        };
        assert!(shape_from_points(ShapeKind::Line, [start, point(5., 11.)], hairline).is_none());
        let fill_only = settings_paint(ShapeKind::Rectangle);
        assert!(shape_from_points(ShapeKind::Line, [start, point(5., 11.)], fill_only).is_none());
        assert!(shape_from_points(
            ShapeKind::Ellipse,
            [start, point(25., -12.)],
            settings_paint(ShapeKind::Ellipse)
        )
        .is_none());
        let mut saved = Vec::new();
        for (index, (kind, end)) in targets.into_iter().enumerate() {
            let revision = session.revision();
            let previous = session.view().selection().ids().to_vec();
            let draw = || shape_from_points(kind, [start, end], settings_paint(kind)).unwrap();
            let request = RequestId(250 + index as u64);
            let id = insert_item(&mut session, request, sid(3), revision, parent, draw())
                .ok()
                .unwrap();
            assert!(insert_item(&mut session, request, sid(3), revision, parent, draw()).is_err());
            let model = session.document().unwrap().model();
            assert_eq!(model.children_in_order(parent).last(), Some(&id));
            let Some(NodePayload::Shape(shape)) = model.payload(id) else {
                panic!("shape");
            };
            let bounds = Rect::new(Vec2::ZERO, Size2::new(20., 24.).unwrap());
            let paint = settings_paint(kind);
            let fill = paint.fill.map(|color| ModifierPayload::Fill { color });
            let stroke = paint
                .stroke
                .map(|(color, width)| ModifierPayload::Stroke { color, width });
            let (origin, expected) = match shape {
                ShapeGeometry::Ellipse(ellipse) => {
                    assert_eq!(ellipse.bounds, bounds);
                    (end, fill.unwrap())
                }
                ShapeGeometry::Polygon(polygon) => {
                    assert_eq!(polygon.bounds(), bounds);
                    assert_eq!(
                        (
                            polygon.sides(),
                            polygon.rotation_degrees(),
                            polygon.corner_radius()
                        ),
                        (5, 0., 0.)
                    );
                    (end, fill.unwrap())
                }
                ShapeGeometry::Line(line) => {
                    assert_eq!(line.start, Vec2::ZERO);
                    assert_eq!(line.end, point(end.x() - start.x(), end.y() - start.y()));
                    assert_eq!(line.cap, LineCap::Butt);
                    (start, stroke.unwrap())
                }
                _ => panic!("unexpected shape"),
            };
            assert_eq!(shape.kind(), kind);
            let stack = model.modifier_stack(id).unwrap();
            assert_eq!(stack.entries().len(), 2);
            assert!(
                matches!(stack.entries()[0].payload, ModifierPayload::Transform(t)
                if t.components() == (1., 0., 0., 1., origin.x(), origin.y()))
            );
            assert_eq!(stack.entries()[1].payload, expected);
            saved.push((id, *shape, stack.clone()));
            assert_eq!(session.view().selection().ids(), [id]);
            assert!(session.undo().unwrap());
            assert_eq!(session.view().selection().ids(), previous);
            assert!(!session.document().unwrap().model().contains(id));
            assert!(session.redo().unwrap());
            assert_eq!(session.view().selection().ids(), [id]);
        }
        session.save_now().unwrap();
        let reopened = ProjectWindowSession::load(identity(project.path()), window(2)).unwrap();
        let model = reopened.document().unwrap().model();
        for (id, shape, stack) in saved {
            assert_eq!(model.payload(id), Some(&NodePayload::Shape(shape)));
            assert_eq!(model.modifier_stack(id), Some(&stack));
        }
    }

    /// Text without a glyph would be saved as a layer that nobody can see.
    #[test]
    fn only_drawable_text_is_placed_and_it_survives_reopening() {
        let mut model = sample_document();
        model.replace_text_styles(DocumentTextStyles::initial(sid(900)));
        let project = saved_project_with("place-text", &[&model]);
        let mut session = ProjectWindowSession::load(identity(project.path()), window(1)).unwrap();
        let mut canvas = crate::canvas::CanvasCache::default();
        let text = |content: &str| {
            let start = TextRange::new(0, 0).unwrap();
            edit_text(&TextPayload::empty(0), start, content, &[]).unwrap()
        };
        assert!(!canvas.can_draw_text(&session, &text("a\u{10FFFD}")));
        let hello = text("안녕\nHello");
        assert!(canvas.can_draw_text(&session, &hello));
        let item = CanvasItem::Content {
            origin: Vec2::new(20., 30.).unwrap(),
            name: "Text".into(),
            payload: Box::new(NodePayload::Text(hello.clone())),
        };
        let revision = session.revision();
        let node = insert_item(&mut session, RequestId(9), sid(3), revision, sid(10), item)
            .ok()
            .unwrap();
        session.save_now().unwrap();
        let reopened = ProjectWindowSession::load(identity(project.path()), window(2)).unwrap();
        let model = reopened.document().unwrap().model();
        assert_eq!(model.payload(node), Some(&NodePayload::Text(hello)));
        // The reader refused this length only inside the whole file, so every later save of the document failed.
        assert!(crate::app::text_input::check_storable_text(&"a b".repeat(10_922)).is_err());
    }
}
