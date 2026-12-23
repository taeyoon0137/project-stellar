//! node 종류 변환 command (VII.2.7).
//!
//! Phase VI의 **순수 변환 계획**을 문서에 적용합니다. 두 변환 모두 StableId를 유지하므로 외부
//! 참조가 그대로 유효합니다.
//!
//! - [`ConvertFragmentToFrame`]: [`plan_fragment_to_frame`](VI.4.4)이 만든 Frame payload(가시 자식
//!   bounds 크기·위치, clip 없음)로 Fragment를 Frame으로 바꿉니다. 새 Frame이 좌표계를 만들므로
//!   자식(중첩 Fragment를 거친 자손 포함)의 local 위치에 `child_offset`을 더해 시각 결과를
//!   유지합니다. 위치 필드가 없어 옮길 수 없는 종류(Rectangle·Text·Image)가 있는데 offset이 0이
//!   아니면 시각 결과를 보존할 수 없으므로 거부합니다.
//! - [`ConvertShapeToPath`]: [`plan_shape_to_path`](VI.6.5)로 Shape를 같은 렌더 geometry의 Path로
//!   바꿉니다. 새 point·handle id는 caller가 제공합니다(재실행 결정론).
//! - [`RestoreNodeRecords`]: 두 변환의 역 command입니다. 지정 node들의 레코드(종류 포함)를 통째로
//!   되돌립니다. 부모·순서는 바꾸지 않습니다.
//!
//! leaf bounds(Fragment 변환 계획 입력)는 layout 이전 단계라 payload에서 계산합니다: Frame은
//! transform을 적용한 크기 상자, Shape·Path는 path geometry bounds, Image는 배치 상자, Text는 layout
//! 전까지 bounds 없음(합집합에서 제외).

use std::collections::{BTreeMap, BTreeSet};

use stellar_core_types::ids::StableId;
use stellar_core_types::value::{Angle, Rect, Size2, Transform2D, Vec2};
use stellar_document::fragment::plan_fragment_to_frame;
use stellar_document::model::DocumentModel;
use stellar_document::modifier::validate_modifier_owner;
use stellar_document::node_kind::NodeKind;
use stellar_document::path::{path_bounds, plan_shape_to_path, PathCommand, PathData};
use stellar_document::record_codec::{decode_node_record, encode_node_record};
use stellar_document::records::{NodePayload, NodeRecord};
use stellar_document::shape::{
    evaluate_shape_path, EllipseParams, LineParams, PolygonParams, ShapeGeometry,
};
use stellar_document::validate::can_have_children;

use crate::change::{node_field_invalidation, node_keys};
use crate::codec::{CommandCodecError, Reader, Writer};
use crate::command::CommandError;
use crate::edit::EditContext;
use crate::tree::{id_use, path_element_ids, ChildIndex, IdUse};

fn kind_error(node: StableId, expected: NodeKind, found: NodeKind) -> CommandError {
    CommandError::ConversionKind {
        node,
        expected,
        found,
    }
}

/// payload의 containing Frame 좌표계 bounds(layout 이전 근사). 없으면 `None`.
fn leaf_bounds(payload: &NodePayload) -> Option<Rect> {
    match payload {
        NodePayload::Frame(frame) => {
            let (w, h) = (frame.size.width(), frame.size.height());
            let corners = [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)];
            let mut min = (f32::INFINITY, f32::INFINITY);
            let mut max = (f32::NEG_INFINITY, f32::NEG_INFINITY);
            for (x, y) in corners {
                let point = frame.transform.apply(Vec2::new(x, y).ok()?).ok()?;
                min = (min.0.min(point.x()), min.1.min(point.y()));
                max = (max.0.max(point.x()), max.1.max(point.y()));
            }
            Some(Rect::new(
                Vec2::new(min.0, min.1).ok()?,
                Size2::new(max.0 - min.0, max.1 - min.1).ok()?,
            ))
        }
        // 평가할 수 없는 geometry(좌표가 f32 범위 밖)는 bounds 없음으로 둡니다(panic 금지).
        NodePayload::Shape(geometry) => evaluate_shape_path(geometry)
            .ok()
            .and_then(|commands| path_bounds(&commands)),
        NodePayload::Path(path) => path_bounds(path.data().commands()),
        NodePayload::Image(image) => Some(image.layout_bounds()),
        NodePayload::Text(_) | NodePayload::Fragment(_) | NodePayload::ComponentInstance(_) => None,
    }
}

fn shift(point: Vec2, offset: Vec2) -> Option<Vec2> {
    Vec2::new(point.x() + offset.x(), point.y() + offset.y()).ok()
}

fn shift_rect(rect: Rect, offset: Vec2) -> Option<Rect> {
    Some(Rect::new(shift(rect.origin(), offset)?, rect.size()))
}

/// local 위치를 `offset`만큼 옮긴 payload. 위치 필드가 없는 종류는 `Err(())`, 비유한 결과는
/// `Ok(None)`입니다.
fn translate(payload: &NodePayload, offset: Vec2) -> Result<Option<NodePayload>, ()> {
    Ok(match payload {
        NodePayload::Frame(frame) => {
            let (a, b, c, d, tx, ty) = frame.transform.components();
            Transform2D::new(a, b, c, d, tx + offset.x(), ty + offset.y())
                .ok()
                .map(|transform| {
                    let mut frame = frame.clone();
                    frame.transform = transform;
                    NodePayload::Frame(frame)
                })
        }
        NodePayload::Shape(geometry) => match geometry {
            ShapeGeometry::Rectangle(_) => return Err(()),
            // 옮긴 bounds도 끝 좌표가 유한해야 저장·재로드할 수 있습니다(`EllipseParams::new`).
            ShapeGeometry::Ellipse(params) => shift_rect(params.bounds, offset)
                .and_then(|bounds| EllipseParams::new(bounds).ok())
                .map(|params| NodePayload::Shape(ShapeGeometry::Ellipse(params))),
            ShapeGeometry::Line(params) => {
                match (shift(params.start, offset), shift(params.end, offset)) {
                    (Some(start), Some(end)) => {
                        Some(NodePayload::Shape(ShapeGeometry::Line(LineParams {
                            start,
                            end,
                            cap: params.cap,
                        })))
                    }
                    _ => None,
                }
            }
            ShapeGeometry::Polygon(params) => {
                shift_rect(params.bounds(), offset).and_then(|bounds| {
                    let rotation = Angle::new(params.rotation_degrees()).ok()?;
                    PolygonParams::new(bounds, params.sides(), rotation, params.corner_radius())
                        .ok()
                        .map(|p| NodePayload::Shape(ShapeGeometry::Polygon(p)))
                })
            }
        },
        NodePayload::Path(path) => {
            let mut commands = Vec::with_capacity(path.data().commands().len());
            for command in path.data().commands() {
                let moved = match *command {
                    PathCommand::MoveTo(p) => shift(p, offset).map(PathCommand::MoveTo),
                    PathCommand::LineTo(p) => shift(p, offset).map(PathCommand::LineTo),
                    PathCommand::CubicTo { c1, c2, to } => {
                        match (shift(c1, offset), shift(c2, offset), shift(to, offset)) {
                            (Some(c1), Some(c2), Some(to)) => {
                                Some(PathCommand::CubicTo { c1, c2, to })
                            }
                            _ => None,
                        }
                    }
                    PathCommand::Close => Some(PathCommand::Close),
                };
                match moved {
                    Some(command) => commands.push(command),
                    None => return Ok(None),
                }
            }
            PathData::new(path.data().winding(), commands)
                .ok()
                // id와 handle mode(ADR-0079)를 그대로 둡니다.
                .and_then(|data| path.with_data(data).ok())
                .map(NodePayload::Path)
        }
        NodePayload::Fragment(_)
        | NodePayload::Text(_)
        | NodePayload::Image(_)
        | NodePayload::ComponentInstance(_) => return Err(()),
    })
}

/// Fragment → Frame 변환 결과 레코드(Fragment 자신 + 위치가 바뀌는 자손).
fn fragment_conversion(
    model: &DocumentModel,
    node: StableId,
) -> Result<Vec<NodeRecord>, CommandError> {
    let handle = model
        .runtime_id(node)
        .ok_or(CommandError::UnknownNode { id: node })?;
    let mut record = model
        .record(node)
        .ok_or(CommandError::UnknownNode { id: node })?;
    if record.kind() != NodeKind::Fragment {
        return Err(kind_error(node, NodeKind::Fragment, record.kind()));
    }
    let bounds_of = |child| {
        model
            .stable_id(child)
            .and_then(|id| model.payload(id))
            .and_then(leaf_bounds)
    };
    let plan = plan_fragment_to_frame(model.columns(), handle, &bounds_of)
        .map_err(|_| CommandError::UnknownNode { id: node })?;
    record.payload = NodePayload::Frame(plan.frame_payload);
    let mut out = vec![record];
    if plan.child_offset == Vec2::ZERO {
        return Ok(out);
    }
    // 자식과(중첩 Fragment를 거친) 자손을 옮깁니다. Fragment 자신은 좌표계가 없어 그대로 둡니다.
    let index = ChildIndex::build(model);
    let mut stack: Vec<StableId> = plan.children.iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        let mut child = model.record(id).ok_or(CommandError::UnknownNode { id })?;
        if child.kind() == NodeKind::Fragment {
            stack.extend(index.children(id).iter().rev().copied());
            continue;
        }
        // 위치 필드가 없거나(Err) 옮긴 값이 유한하지 않으면(None) 시각 결과를 보존할 수 없습니다.
        let Ok(Some(payload)) = translate(&child.payload, plan.child_offset) else {
            return Err(CommandError::ConversionNotRepresentable { node, child: id });
        };
        child.payload = payload;
        out.push(child);
    }
    Ok(out)
}

/// 레코드들을 적용하고 변경을 기록합니다(종류 변환·복원 공용).
fn apply_records(ctx: &mut EditContext<'_>, records: &[NodeRecord]) -> Result<(), CommandError> {
    for record in records {
        let previous = ctx.replace_record(record.clone())?;
        let id = record.id;
        if previous.kind() != record.kind() || previous.payload != record.payload {
            ctx.changes().structure(id);
        }
        for (key, changed) in [
            (node_keys::VISIBLE, previous.visible != record.visible),
            (node_keys::LOCKED, previous.locked != record.locked),
            (
                node_keys::DISPLAY_NAME,
                previous.display_name != record.display_name,
            ),
        ] {
            if changed {
                let invalidation = node_field_invalidation(key).unwrap_or_default();
                ctx.changes().node_property(id, key, invalidation);
            }
        }
    }
    Ok(())
}

fn encode_records(out: &mut Writer, records: &[NodeRecord]) {
    out.len(records.len());
    for record in records {
        out.bytes(&encode_node_record(record));
    }
}

fn decode_records(input: &mut Reader<'_>) -> Result<Vec<NodeRecord>, CommandCodecError> {
    let count = input.len()?;
    let mut records = Vec::with_capacity(count);
    for _ in 0..count {
        records.push(decode_node_record(input.bytes()?).map_err(|_| {
            CommandCodecError::Malformed {
                reason: "잘못된 node 레코드",
            }
        })?);
    }
    Ok(records)
}

/// Fragment → Frame 변환.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConvertFragmentToFrame {
    /// 대상 Fragment.
    pub node: StableId,
}

impl ConvertFragmentToFrame {
    pub(crate) fn validate(&self, model: &DocumentModel) -> Result<(), CommandError> {
        fragment_conversion(model, self.node).map(|_| ())
    }

    pub(crate) fn invert(&self, model: &DocumentModel) -> Result<RestoreNodeRecords, CommandError> {
        let changed = fragment_conversion(model, self.node)?;
        let mut records = Vec::with_capacity(changed.len());
        for record in changed {
            records.push(
                model
                    .record(record.id)
                    .ok_or(CommandError::UnknownNode { id: record.id })?,
            );
        }
        Ok(RestoreNodeRecords { records })
    }

    pub(crate) fn apply(&self, ctx: &mut EditContext<'_>) -> Result<(), CommandError> {
        let records = fragment_conversion(ctx.model(), self.node)?;
        apply_records(ctx, &records)
    }

    pub(crate) fn encode_into(&self, out: &mut Writer) {
        out.id(self.node);
    }

    pub(crate) fn decode_from(
        input: &mut Reader<'_>,
    ) -> Result<ConvertFragmentToFrame, CommandCodecError> {
        Ok(ConvertFragmentToFrame { node: input.id()? })
    }
}

/// Shape → Path 파괴 변환.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvertShapeToPath {
    /// 대상 Shape.
    pub node: StableId,
    /// 새 path point·handle id(command 순서대로 소비, 개수는 [`ConvertShapeToPath::required_ids`]).
    pub element_ids: Vec<StableId>,
}

impl ConvertShapeToPath {
    /// geometry를 path로 바꿀 때 필요한 point·handle id 수.
    ///
    /// geometry를 평가할 수 없으면(좌표가 f32 범위 밖) panic 대신
    /// [`CommandError::InvalidRequest`]입니다.
    pub fn required_ids(geometry: &ShapeGeometry) -> Result<usize, CommandError> {
        let commands = evaluate_shape_path(geometry).map_err(|_| CommandError::InvalidRequest {
            reason: "Shape geometry를 path로 만들 수 없습니다",
        })?;
        Ok(commands
            .iter()
            .map(|command| match command {
                PathCommand::MoveTo(_) | PathCommand::LineTo(_) => 1,
                PathCommand::CubicTo { .. } => 3,
                PathCommand::Close => 0,
            })
            .sum())
    }

    fn converted(&self, model: &DocumentModel) -> Result<NodeRecord, CommandError> {
        let mut record = model
            .record(self.node)
            .ok_or(CommandError::UnknownNode { id: self.node })?;
        let NodePayload::Shape(geometry) = &record.payload else {
            return Err(kind_error(self.node, NodeKind::Shape, record.kind()));
        };
        if self.element_ids.len() != ConvertShapeToPath::required_ids(geometry)? {
            return Err(CommandError::InvalidRequest {
                reason: "path point·handle id 수가 변환 결과와 다릅니다",
            });
        }
        let mut seen = BTreeSet::new();
        for id in &self.element_ids {
            if *id == StableId::NIL {
                return Err(CommandError::NilId);
            }
            if id_use(model, *id).is_some() || !seen.insert(*id) {
                return Err(CommandError::DuplicateId { id: *id });
            }
        }
        let mut ids = self.element_ids.iter().copied();
        let plan = plan_shape_to_path(self.node, geometry, &mut || {
            ids.next().unwrap_or(StableId::NIL)
        })
        .map_err(|_| CommandError::InvalidRequest {
            reason: "Shape geometry를 path로 만들 수 없습니다",
        })?;
        record.payload = NodePayload::Path(plan.path);
        Ok(record)
    }

    pub(crate) fn validate(&self, model: &DocumentModel) -> Result<(), CommandError> {
        self.converted(model).map(|_| ())
    }

    pub(crate) fn invert(&self, model: &DocumentModel) -> Result<RestoreNodeRecords, CommandError> {
        self.converted(model)?;
        Ok(RestoreNodeRecords {
            records: vec![model
                .record(self.node)
                .ok_or(CommandError::UnknownNode { id: self.node })?],
        })
    }

    pub(crate) fn apply(&self, ctx: &mut EditContext<'_>) -> Result<(), CommandError> {
        let record = self.converted(ctx.model())?;
        apply_records(ctx, &[record])
    }

    pub(crate) fn encode_into(&self, out: &mut Writer) {
        out.id(self.node);
        out.len(self.element_ids.len());
        for id in &self.element_ids {
            out.id(*id);
        }
    }

    pub(crate) fn decode_from(
        input: &mut Reader<'_>,
    ) -> Result<ConvertShapeToPath, CommandCodecError> {
        let node = input.id()?;
        let count = input.len()?;
        let mut element_ids = Vec::with_capacity(count);
        for _ in 0..count {
            element_ids.push(input.id()?);
        }
        Ok(ConvertShapeToPath { node, element_ids })
    }
}

/// 지정 node 레코드(종류 포함)를 통째로 되돌립니다(변환 command의 역).
///
/// 각 레코드의 node가 있어야 하고 부모·OrderKey는 현재와 같아야 합니다. 바뀐 종류가 자식·modifier
/// stack·들어오는 clip 참조와 맞는지, 새 payload의 clip 대상과 path element id가 유효한지 검사합니다.
/// View root(부모 없는 node)는 Frame이 아닌 종류로 바꿀 수 없습니다. 새로 path element가 되는 id를 다른
/// 참조(clip·modifier, 교체 레코드의 clip — 바꾼 clip이든 그대로 둔 clip이든)가 가리키는 결과도 거부합니다.
///
/// 부모·순서·modifier stack은 바뀌지 않으므로, 전체 validator(VI.10.1)의 위반 중 이 command가 새로 만들 수
/// 있는 것은 위 대상 검사가 모두 다룹니다(종류 변경: root·자식·modifier owner·들어오는 clip, payload 변경:
/// clip 대상·path element id). 그래서 결과 문서 전체를 다시 만들어 검사하지 않습니다(undo·redo 비용).
/// 같은 판정인지는 test oracle([`ensure_no_new_violations`])과 비교하는 property test가 확인합니다.
#[derive(Debug, Clone, PartialEq)]
pub struct RestoreNodeRecords {
    /// 되돌릴 레코드(같은 id의 기존 node를 대체).
    pub records: Vec<NodeRecord>,
}

impl RestoreNodeRecords {
    pub(crate) fn validate(&self, model: &DocumentModel) -> Result<(), CommandError> {
        if self.records.is_empty() {
            return Err(CommandError::InvalidRequest {
                reason: "되돌릴 레코드가 없습니다",
            });
        }
        let replaced: BTreeSet<StableId> = self.records.iter().map(|r| r.id).collect();
        if replaced.len() != self.records.len() {
            return Err(CommandError::InvalidRequest {
                reason: "같은 node 레코드가 둘 이상입니다",
            });
        }
        let released: BTreeSet<StableId> = replaced
            .iter()
            .filter_map(|id| model.payload(*id))
            .flat_map(path_element_ids)
            .collect();
        // 교체 node가 내놓는 path element를 뺀 문서 영속 id 공간(모델의 증분 index 조회, XVI.4.7).
        let owner = |id: StableId| -> Option<IdUse> {
            if released.contains(&id) {
                None
            } else {
                id_use(model, id)
            }
        };
        let new_kinds: BTreeMap<StableId, NodeKind> =
            self.records.iter().map(|r| (r.id, r.kind())).collect();
        let kind_after = |id: StableId| -> Option<IdUse> {
            new_kinds
                .get(&id)
                .map(|kind| IdUse::Node(*kind))
                .or_else(|| owner(id))
        };
        let references = model.references();
        let mut claimed = BTreeSet::new();
        for record in &self.records {
            let current = model
                .record(record.id)
                .ok_or(CommandError::UnknownNode { id: record.id })?;
            if current.parent != record.parent || current.order_key != record.order_key {
                return Err(CommandError::InvalidRequest {
                    reason: "레코드 복원은 부모·순서를 바꿀 수 없습니다",
                });
            }
            let kind = record.kind();
            // View root는 Frame이어야 합니다(VI.10.1 root 규칙). 부모는 바꿀 수 없으므로 부모 없는
            // 레코드는 현재도 root입니다.
            if record.parent.is_none() && kind != NodeKind::Frame && current.kind() != kind {
                return Err(CommandError::RootKind {
                    node: record.id,
                    found: kind,
                });
            }
            if !can_have_children(kind)
                && model
                    .runtime_id(record.id)
                    .and_then(|handle| model.columns().child_count(handle))
                    .is_some_and(|count| count > 0)
            {
                return Err(CommandError::InvalidParent {
                    node: model.children_in_order(record.id)[0],
                    parent: Some(record.id),
                });
            }
            if let Some(stack) = model.modifier_stack(record.id) {
                for entry in stack.entries() {
                    validate_modifier_owner(kind, entry.kind).map_err(|error| {
                        CommandError::Modifier {
                            owner: record.id,
                            error,
                        }
                    })?;
                }
            }
            // 바뀐 종류·payload에 붙지 않는 명시 layout longhand가 남으면 안 됩니다(예: Fragment로 되돌릴 때의 item
            // longhand, ADR-0086).
            if let Some(violation) = model.layout_record(record.id).and_then(|layout| {
                stellar_document::layout_record::record_violations(layout, &record.payload)
                    .into_iter()
                    .next()
            }) {
                return Err(CommandError::Model(
                    stellar_document::model::ModelError::Layout {
                        id: record.id,
                        reason: violation.to_string(),
                    },
                ));
            }
            // 가이드 기록(Frame 전용, ADR-0126)은 종류가 바뀌어도 남으므로 Frame이 아닌 종류로는 복원할 수 없습니다.
            if kind != NodeKind::Frame && model.node_guides(record.id).is_some() {
                return Err(CommandError::InvalidRequest {
                    reason: "가이드·레이아웃 그리드가 있는 Frame은 다른 종류로 복원할 수 없습니다",
                });
            }
            if kind != NodeKind::Path {
                // 다른 Frame의 clip 대상이면 Path여야 합니다.
                for from in references.inbound(record.id) {
                    let clips_here = match model.payload(from) {
                        Some(NodePayload::Frame(frame)) => matches!(
                            frame.clipping,
                            stellar_document::frame::Clipping::Path(t) if t.id() == record.id
                        ),
                        _ => false,
                    };
                    if clips_here {
                        return Err(CommandError::ReferenceTypeMismatch {
                            owner: from,
                            target: record.id,
                        });
                    }
                }
            }
            if let NodePayload::Frame(frame) = &record.payload {
                if let stellar_document::frame::Clipping::Path(target) = frame.clipping {
                    match kind_after(target.id()) {
                        None | Some(IdUse::Node(NodeKind::Path)) => {}
                        Some(_) => {
                            return Err(CommandError::ReferenceTypeMismatch {
                                owner: record.id,
                                target: target.id(),
                            })
                        }
                    }
                }
            }
            for element in path_element_ids(&record.payload) {
                if element == StableId::NIL {
                    return Err(CommandError::NilId);
                }
                if owner(element).is_some() || !claimed.insert(element) {
                    return Err(CommandError::DuplicateId { id: element });
                }
            }
        }
        // 새로 path element가 되는 id(교체 전에는 교체 node의 path element가 아니던 id)를 참조가 가리키면 결과
        // 문서에서 참조 대상 종류가 어긋납니다(VI.10.1 RefTypeMismatch: clip은 Path node, modifier는 node 기대).
        for &element in claimed.difference(&released) {
            for from in references.inbound(element) {
                // 교체되는 node의 clip은 새 payload의 clip으로 바뀌므로(clip을 유지해도 아래 반복에서 검사) 여기서는
                // modifier 참조만 남습니다.
                let still_refers = !replaced.contains(&from)
                    || model.modifier_stack(from).is_some_and(|stack| {
                        stack
                            .entries()
                            .iter()
                            .any(|entry| entry.payload.referenced_nodes().contains(&element))
                    });
                if still_refers {
                    return Err(CommandError::ReferenceTypeMismatch {
                        owner: from,
                        target: element,
                    });
                }
            }
        }
        for record in &self.records {
            let NodePayload::Frame(frame) = &record.payload else {
                continue;
            };
            let stellar_document::frame::Clipping::Path(target) = frame.clipping else {
                continue;
            };
            // 새 clip 대상이 이 command가 claim한 path element이면 결과에서 RefTypeMismatch입니다. clip을 그대로 둔
            // 레코드라도 대상이 새로 element가 된 id(교체 전에는 element가 아니던 id)면 새 위반입니다. clip을 유지했고
            // 대상이 교체 전에도 교체 node의 element였으면 이미 있던 위반이므로 이 command의 책임이 아닙니다.
            let unchanged = matches!(
                model.payload(record.id),
                Some(NodePayload::Frame(current)) if current.clipping == frame.clipping
            );
            let target = target.id();
            if claimed.contains(&target) && (!unchanged || !released.contains(&target)) {
                return Err(CommandError::ReferenceTypeMismatch {
                    owner: record.id,
                    target,
                });
            }
        }
        Ok(())
    }

    pub(crate) fn invert(&self, model: &DocumentModel) -> Result<RestoreNodeRecords, CommandError> {
        let mut records = Vec::with_capacity(self.records.len());
        for record in &self.records {
            records.push(
                model
                    .record(record.id)
                    .ok_or(CommandError::UnknownNode { id: record.id })?,
            );
        }
        Ok(RestoreNodeRecords { records })
    }

    pub(crate) fn apply(&self, ctx: &mut EditContext<'_>) -> Result<(), CommandError> {
        apply_records(ctx, &self.records)
    }

    pub(crate) fn encode_into(&self, out: &mut Writer) {
        encode_records(out, &self.records);
    }

    pub(crate) fn decode_from(
        input: &mut Reader<'_>,
    ) -> Result<RestoreNodeRecords, CommandCodecError> {
        Ok(RestoreNodeRecords {
            records: decode_records(input)?,
        })
    }
}
