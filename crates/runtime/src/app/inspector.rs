//! 속성 패널: 확정 선택의 CSS 속성 행 게시와 CSS 값 편집 (UX.2.2, ADR-0070).
//!
//! 행 snapshot은 창 상태를 게시할 때 확정 선택·revision·history 위치·active View가 바뀐 경우에만 다시 만듭니다
//! (선택 크기에 비례, 문서 크기와 무관). 선택이 없으면 행 없이 현재 Page·View 이름만 둡니다(UX 명세 6.1).
//! 편집은 확정 선택 전체를 한 transaction으로 바꾸며 창 history를 거칩니다(§23.3).
//!
//! - 포인터 제스처(레이블 scrub)만 history preview를 씁니다. 포인터를 누르고 있는 동안이라 다른 창 요청과 겹치지
//!   않습니다. 끝(`Ended`)에서 한 항목으로 확정하고, 취소(`Cancel`)와 거부된 끝 요청은 preview를 닫습니다.
//! - scrub은 사용자 조작이라 preview를 여는 첫 단계에서 선택 node를 lease 조정자에 조작으로 표시하고
//!   (`ProjectWindowSession::begin_gesture`, XIX.4.7), preview가 닫히면(끝·취소·거부·다른 단계) 표시를 풀고 이 창의
//!   에이전트가 기다리던 lease 요청을 다시 시도합니다(`AgentWindow::end_gesture`, ADR-0146 결정 4·개정 2026-11-30). 표시가
//!   남아 있는 동안 겹치는 에이전트 lease 요청은 기다립니다. 선택이 활성 lease와 겹치면(lease 안 node 또는 lease root의
//!   조상) 표시 없이 진행하고, 바꿀 수 있는지는 확정 입력과 같은 history 판정이 정합니다(lease 안 node는 거부).
//! - 화살표 반복·색 견본·색 패널 변경은 preview를 열지 않고 요청마다 바로 기록하되, 같은 속성의 연속 입력을
//!   history grouping(VII.4.4 키보드 반복 정책)으로 한 항목에 합칩니다. 그 사이 Undo·선택·다른 편집은 막히지
//!   않습니다.
//!
//! 편집은 신뢰와 무관합니다(D1).

use std::sync::{Arc, OnceLock};
use std::time::Instant;

use super::frame_move::{command_id, FreshIds};
use super::*;
use crate::agent_edit::AgentWindow;
use crate::window_session::history_label::CHANGE_PROPERTY;
use stellar_commands::css_value::CssValue;
use stellar_commands::id::{CommandId, CommandOrigin};
use stellar_commands::inspector::{
    edit_commands, flags, inspector_rows, matching_direct_fills, supplied_styles,
    InspectorSnapshot, NodeClass,
};
use stellar_commands::kind::CommandKind;
use stellar_commands::state::DocumentState;
use stellar_commands::transaction::CommandTransaction;
use stellar_core_types::clock::MonotonicClock;
use stellar_core_types::color::Color;
use stellar_history::entry::{CommandSignature, GroupingKey};

pub use stellar_commands::inspector::{parse_input, InspectorInput, InspectorProperty};

/// Reads a CSS color with the grammar of the `fill` property. `None` for anything else, `none` included.
pub fn parse_fill(text: &str) -> Option<Color> {
    match parse_input(InspectorProperty::Fill, text) {
        Ok(CssValue::Color(color)) => color,
        _ => None,
    }
}

/// 편집 단계(셸 입력의 Undo 단위).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropertyEditPhase {
    /// 확정 입력(Return, 포커스 이동, popup·색 선택). 그 자체로 Undo 한 항목.
    Commit,
    /// 연속 조작의 중간 값. 문서에는 반영하지만 history 항목은 아직 만들지 않습니다.
    Continuous,
    /// 연속 조작의 끝. 마지막 값을 한 항목으로 확정합니다.
    Ended,
    /// 연속 조작 취소(Escape). 시작 전 값으로 돌아가고 항목을 만들지 않습니다.
    Cancel,
    /// 반복 입력 하나(화살표, 색 견본·색 패널). 바로 기록하고, 같은 속성의 직전 반복 입력과 0.5초 안이면 그
    /// 항목에 합칩니다(Undo 한 번).
    Repeat,
}

impl PropertyEditPhase {
    /// C ABI 코드(0 확정, 1 연속, 2 끝, 3 취소, 4 반복).
    pub fn from_code(code: u32) -> Option<PropertyEditPhase> {
        Some(match code {
            0 => PropertyEditPhase::Commit,
            1 => PropertyEditPhase::Continuous,
            2 => PropertyEditPhase::Ended,
            3 => PropertyEditPhase::Cancel,
            4 => PropertyEditPhase::Repeat,
            _ => return None,
        })
    }
}

/// 반복 입력 grouping의 시각. 프로세스에서 처음 읽은 시점 이후 경과 nanoseconds입니다(단조).
pub(super) struct InstantClock;

impl MonotonicClock for InstantClock {
    fn now_nanos(&self) -> u64 {
        static ORIGIN: OnceLock<Instant> = OnceLock::new();
        let elapsed = ORIGIN.get_or_init(Instant::now).elapsed().as_nanos();
        u64::try_from(elapsed).unwrap_or(u64::MAX)
    }
}

type CacheKey = (DocumentRevision, u64, Option<StableId>, Vec<StableId>);

/// 마지막으로 만든 행 snapshot과 그 근거.
#[derive(Debug, Default)]
pub(crate) struct InspectorCache {
    key: Option<CacheKey>,
    snapshot: Arc<InspectorSnapshot>,
}

/// 창의 확정 선택에 대한 행 snapshot. 근거가 같으면 이전 snapshot을 그대로 씁니다.
pub(crate) fn snapshot(
    cache: &mut InspectorCache,
    session: &ProjectWindowSession,
) -> Arc<InspectorSnapshot> {
    let selection = session.view().selection().ids();
    let view = session.tabs().active_view();
    let key = (
        session.revision(),
        session.history_sequence(),
        view,
        selection.to_vec(),
    );
    if cache.key.as_ref() != Some(&key) {
        cache.snapshot = Arc::new(match session.document() {
            Some(document) if !selection.is_empty() => {
                let mut snapshot = inspector_rows(document.model(), selection);
                let supplied = supplied_styles(document.model(), selection);
                for row in &mut snapshot.rows {
                    if supplied.contains(&row.property) {
                        row.flags |= flags::READ_ONLY;
                    }
                }
                snapshot
            }
            Some(document) => InspectorSnapshot {
                display_name: view
                    .and_then(|view| page_summary(document.model(), view))
                    .unwrap_or_default(),
                ..InspectorSnapshot::default()
            },
            None => InspectorSnapshot::default(),
        });
        cache.key = Some(key);
    }
    Arc::clone(&cache.snapshot)
}

/// 선택이 없을 때 머리에 보일 현재 Page 요약(`Page · View`). View가 문서에 없으면 `None`입니다.
fn page_summary(model: &stellar_document::model::DocumentModel, view: StableId) -> Option<String> {
    model.definition().pages.iter().find_map(|page| {
        page.views
            .iter()
            .find(|v| v.id == view)
            .map(|v| format!("{} · {}", page.display_name(), v.display_name()))
    })
}

impl AppRuntime {
    /// Changes the direct fill of `sample` and of every selected shape with exactly the same direct
    /// fill, as one Undo step. Bound fills and different colors stay as they are (ADR-0204).
    pub fn replace_matching_fills(
        &self,
        target: SelectionEditTarget,
        sample: StableId,
        replacement: Color,
    ) -> Result<RequestId, RequestError> {
        let session = target.session;
        self.submit(move |ctx, request| {
            let window = window_mut(ctx, session)?;
            replace_fills(window, request, target, sample, replacement)?;
            Ok(RuntimeEvent::WindowViewChanged { request, session })
        })
    }

    /// 창의 확정 선택 전체에 속성 값 하나를 적용합니다. `target`은 셸이 표시한 snapshot의 view·revision·history
    /// 위치이고, 연속 조작 중에는 preview가 revision을 바꾸므로 view와 history 위치만 확인합니다.
    pub fn edit_selection_property(
        &self,
        target: SelectionEditTarget,
        property: InspectorProperty,
        input: InspectorInput,
        phase: PropertyEditPhase,
    ) -> Result<RequestId, RequestError> {
        let session = target.session;
        self.submit(move |ctx, request| {
            let entry = ctx
                .app_sessions_mut()
                .windows
                .get_mut(&session)
                .ok_or_else(|| unknown_window(session))?;
            let mut window = AgentWindow::new(&mut entry.session, &mut entry.agent);
            edit_marking_scrub(&mut window, request, target, property, &input, phase)?;
            Ok(RuntimeEvent::WindowViewChanged { request, session })
        })
    }
}

/// Changes the fill of `sample` and of every selected shape with the same direct fill, as one Undo
/// step. The selection stays as it is.
fn replace_fills(
    window: &mut ProjectWindowSession,
    request: RequestId,
    target: SelectionEditTarget,
    sample: StableId,
    replacement: Color,
) -> Result<(), Failure> {
    target.verify(window)?;
    if window.history.history().preview_active() || window.view().area_selection_active() {
        return Err(stale());
    }
    let state = window.document().ok_or_else(stale)?;
    let matches = matching_direct_fills(state.model(), window.view().selection().ids(), sample)
        .map_err(|error| Failure::new(RequestFailure::UnknownView, error.0))?;
    let transaction = property_transaction(
        command_id(window.window(), request),
        state,
        &matches,
        InspectorProperty::Fill,
        &InspectorInput::Set(CssValue::Color(Some(replacement))),
    )?;
    if let Some(transaction) = transaction {
        window
            .apply(&transaction, CHANGE_PROPERTY)
            .map_err(view_failure)?;
    }
    Ok(())
}

/// One transaction that applies `input` to `selection`, or `None` when nothing changes.
fn property_transaction(
    id: CommandId,
    state: &DocumentState,
    selection: &[StableId],
    property: InspectorProperty,
    input: &InspectorInput,
) -> Result<Option<CommandTransaction>, Failure> {
    // 새 Fill·Stroke·위치 Transform modifier ID는 UUIDv7(OS 난수)입니다. 연속 조작은 단계마다 시작 상태에서 다시
    // 계산하므로 단계마다 새 ID여도 확정되는 문서에는 마지막 단계의 ID 하나만 남습니다.
    let mut ids = FreshIds::default();
    let commands = edit_commands(state.model(), selection, property, input, &mut || {
        ids.next()
    });
    ids.finish()?;
    let commands = commands.map_err(|error| Failure::new(RequestFailure::UnknownView, error.0))?;
    if commands.is_empty() {
        return Ok(None);
    }
    let mut transaction = CommandTransaction::new(id, CommandOrigin::User);
    for command in commands {
        transaction = transaction.with_command(state.revision(), command);
    }
    Ok(Some(transaction))
}

/// 속성 편집 하나([`edit_property`])와 scrub 조작 표시의 끝(모듈 문서). scrub 단계이거나 preview가 열려 있던 요청 뒤에
/// preview가 닫혔으면 표시를 풀고 이 창의 에이전트가 기다리던 lease 요청을 지금 문서로 다시 시도합니다. 다른 창·프로세스가
/// 기다리던 요청은 그 요청의 승인 대기 상태 조회가 다시 시도합니다.
fn edit_marking_scrub(
    window: &mut AgentWindow<'_>,
    request: RequestId,
    target: SelectionEditTarget,
    property: InspectorProperty,
    input: &InspectorInput,
    phase: PropertyEditPhase,
) -> Result<(), Failure> {
    let scrub = matches!(
        phase,
        PropertyEditPhase::Continuous | PropertyEditPhase::Ended | PropertyEditPhase::Cancel
    ) || window.session.history.history().preview_active();
    let edited = edit_property(window.session, request, target, property, input, phase);
    if scrub && !window.session.history.history().preview_active() {
        // 다시 시도한 요청이 있으면 승인 대기 쪽을 깨웁니다(판정 신호, XIX.9.5).
        if !window.end_gesture().is_empty() {
            crate::agent_wait::notify();
        }
    }
    edited
}

fn stale() -> Failure {
    Failure::new(RequestFailure::UnknownView, "표시한 선택이 변경되었습니다")
}

fn history_failure(error: stellar_history::entry::HistoryError) -> Failure {
    view_failure(WindowSessionEditError::History(error))
}

fn edit_property(
    window: &mut ProjectWindowSession,
    request: RequestId,
    target: SelectionEditTarget,
    property: InspectorProperty,
    input: &InspectorInput,
    phase: PropertyEditPhase,
) -> Result<(), Failure> {
    let previewing = window.history.history().preview_active();
    // 취소는 표시 상태와 무관하게 열린 preview를 닫습니다. 셸이 끝 요청을 잃거나 선택이 바뀐 뒤에도 preview가
    // 남아 창의 Undo·선택·편집을 막지 않게 합니다.
    if phase == PropertyEditPhase::Cancel {
        if previewing {
            let document = window.document.as_mut().ok_or_else(stale)?;
            window
                .history
                .cancel_preview(&mut document.state)
                .map_err(history_failure)?;
        }
        return Ok(());
    }
    if window.history_sequence() != target.history_sequence
        || window.tabs().active_view() != Some(target.view)
        || (!previewing && window.revision() != target.revision)
    {
        // 거부한 요청이 preview를 열어 둔 채 끝나지 않게 합니다.
        if previewing {
            if let Some(document) = window.document.as_mut() {
                let _ = window.history.cancel_preview(&mut document.state);
            }
        }
        return Err(stale());
    }
    let id = command_id(window.window(), request);
    let document = window.document.as_mut().ok_or_else(stale)?;
    // 연속 조작은 늘 시작 전 상태를 기준으로 다시 계산합니다(값·delta 모두 시작 기준). 그 밖의 단계는 남은
    // preview를 먼저 닫습니다.
    if previewing {
        window
            .history
            .cancel_preview(&mut document.state)
            .map_err(history_failure)?;
    }
    let selection = window.history.view().selection().ids().to_vec();
    if supplied_styles(document.state.model(), &selection).contains(&property) {
        return Err(Failure::new(
            RequestFailure::UnknownView,
            "Binding이나 글자별 스타일이 정하는 값은 여기서 바꿀 수 없습니다",
        ));
    }
    let Some(transaction) = property_transaction(id, &document.state, &selection, property, input)?
    else {
        return Ok(());
    };
    match phase {
        PropertyEditPhase::Commit => {
            window
                .apply(&transaction, CHANGE_PROPERTY)
                .map_err(view_failure)?;
        }
        PropertyEditPhase::Repeat => {
            let key = repeat_key(document.state.model(), &selection, property);
            window
                .apply_grouped(&transaction, key, &InstantClock, CHANGE_PROPERTY)
                .map_err(view_failure)?;
        }
        PropertyEditPhase::Continuous | PropertyEditPhase::Ended => {
            // scrub control id: 속성마다 하나(같은 속성의 연속 조작만 묶임).
            let control = property
                .name()
                .bytes()
                .fold(0u64, |h, b| h.rotate_left(5) ^ u64::from(b));
            // 연속 조작도 commit과 같은 lease 판정을 거칩니다(XIX.4.3, ADR-0146 결정 2).
            window.refresh_leases().map_err(view_failure)?;
            // preview를 여는 첫 단계에서 선택 node를 사용자 조작으로 표시합니다(XIX.4.7). 선택이 활성 lease와 겹치면(lease
            // 안 node 또는 lease root의 조상) 표시는 쓸 수 없고 기다리게 할 새 요청도 그 lease와 겹치므로 표시 없이
            // 진행합니다. 바꿀 수 있는지는 확정 입력과 같은 history 판정이 정합니다(ADR-0146 결정 1·개정 2026-11-30).
            if !previewing {
                match window.begin_gesture(crate::agent_session::fresh_id(), &selection) {
                    Ok(()) | Err(WindowSessionEditError::GestureBlocked(_)) => {}
                    Err(error) => return Err(view_failure(error)),
                }
            }
            window
                .history
                .begin_scrub(control)
                .map_err(history_failure)?;
            let document = window.document.as_mut().ok_or_else(stale)?;
            let changes = match window
                .history
                .update_preview(&mut document.state, &transaction)
            {
                Ok(changes) => changes,
                Err(error) => {
                    let _ = window.history.cancel_preview(&mut document.state);
                    return Err(history_failure(error));
                }
            };
            if phase == PropertyEditPhase::Ended {
                // 단계마다 시작 상태에서 다시 계산하므로 마지막 change set이 제스처 전체입니다(ADR-0124 결정 4).
                window
                    .end_preview(CHANGE_PROPERTY, Some((&changes, transaction.origin)))
                    .map_err(history_failure)?;
            }
        }
        PropertyEditPhase::Cancel => {}
    }
    Ok(())
}

/// 반복 입력의 grouping key: 같은 선택(첫 node)·같은 속성 저장 key의 반복만 합칩니다. 선택 변경·다른 편집은
/// history가 열린 grouping을 닫으므로 그 뒤 입력은 새 항목입니다. `left`·`top`은 같은 저장 key(이동 성분)라
/// 0.5초 안에 이어 바꾸면 이동 한 번으로 합쳐집니다.
pub(super) fn repeat_key(
    model: &stellar_document::model::DocumentModel,
    selection: &[StableId],
    property: InspectorProperty,
) -> GroupingKey {
    let target = selection.first().copied().unwrap_or(StableId::NIL);
    let class = model
        .payload(target)
        .map_or(NodeClass::Other, NodeClass::of);
    GroupingKey::KeyboardRepeat(CommandSignature {
        kind: CommandKind::SetProperty,
        target,
        key: Some(property.key(class)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window_session::test_fixtures::{
        identity, sample_document, saved_project, saved_project_with, sid, window,
    };
    use stellar_commands::binding_edit::{BindingEdit, EditBinding};
    use stellar_commands::command::Command;
    use stellar_commands::document::binding_record::{BindingOwner, BindingRecord};
    use stellar_commands::document::expressions::ast::{ExprNode, ExprNodeId, ExpressionAst};
    use stellar_commands::document::expressions::types::{ExpressionType, TypeSpec};
    use stellar_commands::document::frame::keys::BORDER_TOP_LEFT_RADIUS;
    use stellar_commands::document::modifier::{
        ModifierEntry, ModifierId, ModifierKind, ModifierPayload, ModifierStack,
    };
    use stellar_commands::document::records::NodePayload;
    use stellar_commands::document::shape::{EllipseParams, ShapeGeometry};
    use stellar_commands::selection::Selection;
    use stellar_core_types::color::ColorSpace;
    use stellar_core_types::order_key::OrderKey;
    use stellar_core_types::property::PropertyPath;
    use stellar_core_types::typed_value::TypedValue;
    use stellar_core_types::value::{FiniteF32, Length, Rect, Size2, Vec2};

    #[test]
    fn a_bound_corner_cannot_be_typed_over() {
        let project = saved_project("bound-corner");
        let mut session = ProjectWindowSession::load(identity(project.path()), window(1)).unwrap();
        let node = sid(11);
        let root = ExprNodeId::new(sid(901));
        let eight = TypedValue::Length(Length::new(8.).unwrap());
        let binding = BindingRecord {
            id: sid(900),
            target: PropertyPath::with_keys(node, vec![BORDER_TOP_LEFT_RADIUS]),
            value_type: TypeSpec::required(ExpressionType::Length),
            owner: BindingOwner::Node(node),
            source: ExpressionAst::new(root, vec![ExprNode::literal(root, eight)]).unwrap(),
        };
        let bind = CommandTransaction::new(
            command_id(session.window(), RequestId(1)),
            CommandOrigin::User,
        )
        .with_command(
            session.revision(),
            Command::EditBinding(Box::new(EditBinding {
                edit: BindingEdit::Create(binding),
            })),
        );
        session.apply(&bind, CHANGE_PROPERTY).unwrap();
        session.select(Selection::new([node], None)).unwrap();

        let rows = snapshot(&mut InspectorCache::default(), &session);
        let mut edit = |property, value| {
            let target = SelectionEditTarget {
                session: WindowSessionHandle(1),
                view: sid(3),
                revision: session.revision(),
                history_sequence: session.history_sequence(),
            };
            let input = InspectorInput::Set(parse_input(property, value).unwrap());
            let edited = edit_property(
                &mut session,
                RequestId(2),
                target,
                property,
                &input,
                PropertyEditPhase::Commit,
            );
            let row = rows.rows.iter().find(|row| row.property == property);
            (row.unwrap().flags & flags::READ_ONLY != 0, edited.is_err())
        };
        for bound in [
            InspectorProperty::BorderRadius,
            InspectorProperty::Corner(0),
        ] {
            assert_eq!(edit(bound, "4px"), (true, true));
        }
        assert_eq!(edit(InspectorProperty::Corner(1), "4px"), (false, false));
    }

    #[test]
    fn replacing_a_fill_changes_only_exact_matches_in_one_undo_step() {
        let red = Color::new(ColorSpace::Srgb, 1., 0., 0., 1.).unwrap();
        let wide_red = Color::new(ColorSpace::DisplayP3, 1., 0., 0., 1.).unwrap();
        let blue = Color::new(ColorSpace::Srgb, 0., 0., 1., 1.).unwrap();
        let ids = [31, 32, 33, 34].map(sid);
        let bounds = Rect::new(Vec2::ZERO, Size2::new(9., 9.).unwrap());
        let mut document = sample_document();
        for (index, fill) in [Some(red), Some(wide_red), None, Some(red)]
            .into_iter()
            .enumerate()
        {
            let id = ids[index];
            let order = OrderKey::from_bytes(vec![0x30 + index as u8]).unwrap();
            let mut record = document.record(sid(11)).unwrap();
            record.id = id;
            record.order_key = order.clone();
            record.payload = NodePayload::Shape(ShapeGeometry::Ellipse(EllipseParams { bounds }));
            document.insert_node(record).unwrap();
            if let Some(color) = fill {
                let mut stack = ModifierStack::new(id);
                stack
                    .insert(ModifierEntry {
                        id: ModifierId::new(sid(41 + index as u64)),
                        order,
                        kind: ModifierKind::Fill,
                        enabled: true,
                        payload: ModifierPayload::Fill { color },
                    })
                    .unwrap();
                if index == 3 {
                    // An effect must not hide the fill from the comparison.
                    stack
                        .insert(ModifierEntry {
                            id: ModifierId::new(sid(51)),
                            order: OrderKey::from_bytes(vec![0x40]).unwrap(),
                            kind: ModifierKind::Opacity,
                            enabled: true,
                            payload: ModifierPayload::Opacity {
                                value: FiniteF32::new(0.5).unwrap(),
                            },
                        })
                        .unwrap();
                }
                document.set_modifier_stack(stack).unwrap();
            }
        }
        let project = saved_project_with("matching-fills", &[&document]);
        let mut session = ProjectWindowSession::load(identity(project.path()), window(1)).unwrap();
        session.select(Selection::new(ids, None)).unwrap();
        let target = SelectionEditTarget {
            session: WindowSessionHandle(1),
            view: sid(3),
            revision: session.revision(),
            history_sequence: session.history_sequence(),
        };
        let fills = |session: &ProjectWindowSession| {
            let model = session.document().unwrap().model();
            ids.map(|id| {
                let mut entries = model.modifier_stack(id)?.active_entries();
                entries.find_map(|entry| match entry.payload {
                    ModifierPayload::Fill { color } => Some(color),
                    _ => None,
                })
            })
        };
        assert!(replace_fills(&mut session, RequestId(1), target, ids[2], blue).is_err());
        replace_fills(&mut session, RequestId(2), target, ids[0], blue)
            .ok()
            .unwrap();
        assert_eq!(
            fills(&session),
            [Some(blue), Some(wide_red), None, Some(blue)]
        );
        session.undo().unwrap();
        assert_eq!(
            fills(&session),
            [Some(red), Some(wide_red), None, Some(red)]
        );
    }
}
