//! 창의 메모리 문서에서 활성 View의 직계 자식 한 페이지만 읽습니다.
use super::*;
use crate::document_thread::JobTicket;
use stellar_commands::change::node_keys;
use stellar_commands::lock::{edit_permission, EditIntent, NodeLock};
use stellar_document::{model::DocumentModel, records::NodePayload};

/// 한 번의 disclosure 또는 다음 페이지 요청에서 내보낼 형제 수.
pub const PAGE_SIZE: usize = 64;

/// 사이드바에 표시할 한 노드. 숨김·잠금 상태도 원본대로 읽습니다.
#[derive(Debug)]
pub struct LayerRow {
    /// 노드의 영속 ID.
    pub id: StableId,
    /// 문서의 표시 이름.
    pub name: String,
    /// NodeKind 저장 태그.
    pub kind: u16,
    /// ShapeKind 저장 태그. 다른 종류는 0.
    pub shape: u8,
    /// 노드 자체의 표시 상태.
    pub visible: bool,
    /// 노드 자체의 잠금 상태.
    pub locked: bool,
    /// 표시를 바꿀 수 있는지(잠금 규칙 D8: 자신과 조상이 모두 잠기지 않음).
    pub can_hide: bool,
    /// 잠금을 바꿀 수 있는지(D8: 조상이 모두 잠기지 않음).
    pub can_lock: bool,
    /// 직계 자식이 하나 이상인지 여부.
    pub has_children: bool,
    /// 선택한 순번(최초 선택이 0), 이 창에서 선택하지 않았으면 없음.
    pub selection_order: Option<usize>,
}

/// 표시한 페이지·View 이름과 한 부모 바로 아래의 행을 함께 반환합니다.
#[derive(Debug)]
pub struct LayerPage {
    /// 행의 선택 순서와 함께 문서 스레드에서 읽은 이 창의 history 위치.
    pub history_sequence: u64,
    /// 활성 View를 소유한 페이지 ID.
    pub page: StableId,
    /// 활성 페이지의 표시 이름.
    pub page_name: String,
    /// 활성 View의 표시 이름.
    pub view_name: String,
    /// 창의 primary 선택.
    pub primary: Option<StableId>,
    /// 표시한 부모와 primary 사이의 첫 자식. 접힌 선택 경로를 한 부모씩 펼칠 때 씁니다.
    pub reveal_child: Option<StableId>,
    /// 같은 부모 아래에 다음 페이지가 있는지 여부.
    pub more: bool,
    /// 위에 그린 형제부터 나열한 실제 노드.
    pub rows: Vec<LayerRow>,
}

/// 작업 문서의 Page 하나와 그 View들(정의 순서). 사이드바 머리 줄 Page › View 팝업이 읽습니다.
#[derive(Debug, PartialEq, Eq)]
pub struct OutlinePage {
    /// Page ID.
    pub id: StableId,
    /// Page 표시 이름.
    pub name: String,
    /// View ID와 표시 이름.
    pub views: Vec<(StableId, String)>,
}

/// 레이어 행에서 켜고 끄는 노드 속성(`SetProperty::visibility`·`SetProperty::locked`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerFlag {
    /// `node.visible`.
    Visible,
    /// `node.locked`.
    Locked,
}

impl AppRuntime {
    /// 레이어 하나를 표시 순서 index로 이동합니다. 순서 key와 최종 유효성은 문서 스레드에서 판정합니다.
    pub fn move_layer(
        &self,
        session: WindowSessionHandle,
        view: StableId,
        revision: DocumentRevision,
        node: StableId,
        parent: Option<StableId>,
        index: usize,
    ) -> Result<RequestId, RequestError> {
        self.submit(move |ctx, request| {
            let window = window_mut(ctx, session)?;
            move_layer(window, request, view, revision, node, parent, index)?;
            Ok(RuntimeEvent::WindowViewChanged { request, session })
        })
    }

    /// 표시한 레이어 행들의 표시 또는 잠금을 한 번의 Undo 가능한 transaction으로 바꿉니다.
    pub fn toggle_layer_flag(
        &self,
        session: WindowSessionHandle,
        view: StableId,
        revision: DocumentRevision,
        nodes: Vec<StableId>,
        flag: LayerFlag,
    ) -> Result<RequestId, RequestError> {
        self.submit(move |ctx, request| {
            let window = window_mut(ctx, session)?;
            set_flags(window, request, view, revision, &nodes, flag)?;
            Ok(RuntimeEvent::WindowViewChanged { request, session })
        })
    }

    /// 현재 표시한 레이어 이름을 한 번의 Undo 가능한 문서 명령으로 바꿉니다.
    pub fn rename_layer(
        &self,
        session: WindowSessionHandle,
        view: StableId,
        revision: DocumentRevision,
        node: StableId,
        name: String,
    ) -> Result<RequestId, RequestError> {
        self.submit(move |ctx, request| {
            let window = window_mut(ctx, session)?;
            rename(window, request, view, revision, node, name)?;
            Ok(RuntimeEvent::WindowViewChanged { request, session })
        })
    }

    /// 창의 작업 문서에 있는 Page·View 목록 읽기를 접수합니다. UI는 이 ticket을 기다리지 않습니다.
    pub fn view_outline(
        &self,
        window: WindowSessionHandle,
    ) -> Result<JobTicket<Option<Vec<OutlinePage>>>, SubmitError> {
        self.sender.submit(move |ctx| {
            let entry = ctx.app_sessions().windows.get(&window)?;
            Some(outline(entry.session.document()?.model()))
        })
    }

    /// Adds an empty screen after the others and opens it, with one Undo entry (ADR-0205). In an empty project this
    /// also creates the document. The usual window save writes it.
    pub fn create_screen(
        &self,
        session: WindowSessionHandle,
        name: String,
    ) -> Result<RequestId, RequestError> {
        self.submit(move |ctx, request| {
            let entry = ctx
                .app_sessions_mut()
                .windows
                .get_mut(&session)
                .ok_or_else(|| unknown_window(session))?;
            if entry.text.is_some() {
                return Err(Failure::new(
                    RequestFailure::UnknownView,
                    "텍스트 입력을 마친 뒤 화면을 추가하세요",
                ));
            }
            let command = super::frame_move::command_id(entry.session.window(), request);
            entry
                .session
                .create_screen(command, name, super::frame_move::fresh_ids()?)
                .map_err(|message| Failure::new(RequestFailure::UnknownView, message))?;
            Ok(RuntimeEvent::WindowViewChanged { request, session })
        })
    }

    /// 문서 스레드의 읽기만 접수합니다. UI는 이 ticket을 기다리지 않습니다.
    pub fn sidebar_page(
        &self,
        window: WindowSessionHandle,
        view: StableId,
        revision: DocumentRevision,
        parent: Option<StableId>,
        after: Option<StableId>,
    ) -> Result<JobTicket<Option<LayerPage>>, SubmitError> {
        self.sender.submit(move |ctx| {
            let entry = ctx.app_sessions().windows.get(&window)?;
            read_page(&entry.session, view, revision, parent, after)
        })
    }
}

fn move_layer(
    window: &mut ProjectWindowSession,
    request: RequestId,
    view: StableId,
    revision: DocumentRevision,
    node: StableId,
    parent: Option<StableId>,
    index: usize,
) -> Result<(), Failure> {
    use stellar_commands::{
        command::Command, id::CommandOrigin, node_ops::MoveNode, transaction::CommandTransaction,
    };
    use stellar_core_types::order_key::OrderKey;
    let stale = || {
        Failure::new(
            RequestFailure::UnknownView,
            "뷰·레이어·편집 상태가 변경되었습니다",
        )
    };
    if window.revision() != revision || window.tabs().active_view() != Some(view) {
        return Err(stale());
    }
    let model = window.document().ok_or_else(stale)?.model();
    let root = view_root(model, view).ok_or_else(stale)?;
    let parent = parent.unwrap_or(root);
    let source = model.record(node).ok_or_else(stale)?;
    if node == root
        || source.parent.is_none()
        || in_view(model, node, root).is_none()
        || in_view(model, parent, root).is_none()
    {
        return Err(stale());
    }
    // 잠긴 노드 자신, 잠긴 조상 아래의 노드, 잠긴 대상 부모는 옮기지 않습니다(D8). 순환·부모 종류·깊이는
    // MoveNode.validate가 다시 확인합니다.
    if edit_permission(model, node, EditIntent::Move).is_err()
        || edit_permission(model, parent, EditIntent::Edit).is_err()
    {
        return Err(Failure::new(
            RequestFailure::NodeLocked,
            "잠긴 레이어나 잠긴 부모로는 옮길 수 없습니다",
        ));
    }
    let mut siblings = model
        .children_front_to_back(parent, None, usize::MAX)
        .ok_or_else(stale)?;
    if index > siblings.len() {
        return Err(stale());
    }
    // 드롭 index는 이동 대상을 제거하기 전의 표시 순서입니다. 같은 부모 안에서 대상보다 뒤로 놓으면 대상이
    // 빠진 만큼 한 칸 당깁니다.
    let original_position = siblings.iter().position(|id| *id == node);
    siblings.retain(|id| *id != node);
    let position = match original_position {
        Some(original) if original < index => index - 1,
        _ => index,
    };
    if original_position == Some(position) {
        return Ok(());
    }
    let key = |id: StableId| model.record(id).map(|record| record.order_key);
    let lower = siblings.get(position).and_then(|id| key(*id));
    let upper = position
        .checked_sub(1)
        .and_then(|i| siblings.get(i))
        .and_then(|id| key(*id));
    let order_key = OrderKey::between(lower.as_ref(), upper.as_ref());
    if source.parent == Some(parent) && source.order_key == order_key {
        return Ok(());
    }
    let tx = CommandTransaction::new(
        super::frame_move::command_id(window.window(), request),
        CommandOrigin::User,
    )
    .with_command(
        window.revision(),
        Command::MoveNode(MoveNode {
            node,
            new_parent: parent,
            order_key,
        }),
    );
    window
        .apply(&tx, crate::window_session::history_label::REORDER)
        .map_err(view_failure)?;
    Ok(())
}

fn rename(
    window: &mut ProjectWindowSession,
    request: RequestId,
    view: StableId,
    revision: DocumentRevision,
    node: StableId,
    name: String,
) -> Result<(), Failure> {
    use stellar_commands::{command::Command, id::CommandOrigin, transaction::CommandTransaction};
    let stale = || {
        Failure::new(
            RequestFailure::UnknownView,
            "뷰·레이어·편집 상태가 변경되었습니다",
        )
    };
    if window.revision() != revision || window.tabs().active_view() != Some(view) {
        return Err(stale());
    }
    let model = window.document().ok_or_else(stale)?.model();
    let root = model
        .definition()
        .pages
        .iter()
        .flat_map(|p| &p.views)
        .find(|v| v.id == view)
        .ok_or_else(stale)?
        .root_frame;
    let columns = model.columns();
    let original = columns
        .get(model.runtime_id(node).ok_or_else(stale)?)
        .ok_or_else(stale)?;
    let unchanged = original.display_name == name;
    in_view(model, node, root).ok_or_else(stale)?;
    if edit_permission(model, node, EditIntent::Modify(node_keys::DISPLAY_NAME)).is_err() {
        return Err(Failure::new(
            RequestFailure::NodeLocked,
            "잠긴 레이어나 잠긴 부모 아래의 레이어는 이름을 바꿀 수 없습니다",
        ));
    }
    if unchanged {
        return Ok(());
    }
    let tx = CommandTransaction::new(
        super::frame_move::command_id(window.window(), request),
        CommandOrigin::User,
    )
    .with_command(revision, Command::rename_node(node, name));
    window
        .apply(&tx, crate::window_session::history_label::RENAME)
        .map_err(view_failure)?;
    Ok(())
}

/// 표시·잠금 변경을 거부한 이유.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FlagDenied {
    /// 대상이 없거나 중복이거나 활성 View 트리에 없습니다(오래된 표시).
    Stale,
    /// 잠금 규칙(D8)에 걸립니다.
    Locked,
}

/// `node`가 View root 자신이거나 그 아래에 있는지(오래된 표시 판정). 잠금은 보지 않습니다. 잠금은
/// `stellar_commands::lock`의 판정 하나로 합니다.
pub(super) fn in_view(model: &DocumentModel, node: StableId, root: StableId) -> Option<()> {
    let columns = model.columns();
    let root = model.runtime_id(root)?;
    let mut cursor = model.runtime_id(node)?;
    let mut remaining = columns.len();
    loop {
        if cursor == root {
            return Some(());
        }
        if remaining == 0 {
            return None;
        }
        remaining -= 1;
        cursor = columns.parent(cursor)?;
    }
}

/// 표시 또는 잠금을 바꿀 대상과 각 대상의 지금 값(켜져 있으면 true).
///
/// 잠금 규칙(D8): 잠긴 조상 아래의 노드는 바꾸지 않고, 표시 변경은 노드 자신의 잠금도 막습니다.
/// 잠금 해제는 그 노드의 잠금 명령으로만 합니다. 앱 메뉴 활성(선택 능력 mask)과 실행이 이 함수 하나를 씁니다.
pub(super) fn flag_targets(
    model: &DocumentModel,
    root: StableId,
    nodes: &[StableId],
    flag: LayerFlag,
) -> Result<Vec<(StableId, bool)>, FlagDenied> {
    let columns = model.columns();
    let mut seen = std::collections::HashSet::with_capacity(nodes.len());
    let mut targets = Vec::with_capacity(nodes.len());
    for &node in nodes {
        if node == root || !seen.insert(node) {
            return Err(FlagDenied::Stale);
        }
        let fields = model
            .runtime_id(node)
            .and_then(|id| columns.get(id))
            .ok_or(FlagDenied::Stale)?;
        let parent = fields
            .parent
            .and_then(|id| model.stable_id(id))
            .ok_or(FlagDenied::Stale)?;
        in_view(model, parent, root).ok_or(FlagDenied::Stale)?;
        let intent = match flag {
            LayerFlag::Visible => EditIntent::Modify(node_keys::VISIBLE),
            LayerFlag::Locked => EditIntent::ToggleLock,
        };
        if edit_permission(model, node, intent).is_err() {
            return Err(FlagDenied::Locked);
        }
        let on = match flag {
            LayerFlag::Visible => fields.visible,
            LayerFlag::Locked => fields.locked,
        };
        targets.push((node, on));
    }
    if targets.is_empty() {
        return Err(FlagDenied::Stale);
    }
    Ok(targets)
}

/// 대상 노드들의 표시 또는 잠금을 한 transaction으로 토글합니다. 대상이 모두 켜져 있으면 모두 끄고, 하나라도
/// 꺼져 있으면 모두 켭니다(Layers 행 토글·선택 메뉴 공통, UX.3.12). 이미 목표 값인 노드는 command를 만들지 않습니다.
pub(super) fn set_flags(
    window: &mut ProjectWindowSession,
    request: RequestId,
    view: StableId,
    revision: DocumentRevision,
    nodes: &[StableId],
    flag: LayerFlag,
) -> Result<(), Failure> {
    use stellar_commands::{command::Command, id::CommandOrigin, transaction::CommandTransaction};
    let stale = || {
        Failure::new(
            RequestFailure::UnknownView,
            "뷰·레이어·편집 상태가 변경되었습니다",
        )
    };
    if window.revision() != revision || window.tabs().active_view() != Some(view) {
        return Err(stale());
    }
    let model = window.document().ok_or_else(stale)?.model();
    let root = view_root(model, view).ok_or_else(stale)?;
    let targets = flag_targets(model, root, nodes, flag).map_err(|denied| match denied {
        FlagDenied::Stale => stale(),
        FlagDenied::Locked => {
            Failure::new(RequestFailure::NodeLocked, "잠긴 레이어는 바꿀 수 없습니다")
        }
    })?;
    let value = !targets.iter().all(|(_, on)| *on);
    let mut tx = CommandTransaction::new(
        super::frame_move::command_id(window.window(), request),
        CommandOrigin::User,
    );
    let mut changed = false;
    for (node, on) in targets {
        if on == value {
            continue;
        }
        changed = true;
        let command = match flag {
            LayerFlag::Visible => Command::set_visibility(node, value),
            LayerFlag::Locked => Command::set_locked(node, value),
        };
        tx = tx.with_command(revision, command);
    }
    if changed {
        let label = match flag {
            LayerFlag::Visible => crate::window_session::history_label::SHOW_HIDE,
            LayerFlag::Locked => crate::window_session::history_label::LOCK_UNLOCK,
        };
        window.apply(&tx, label).map_err(view_failure)?;
    }
    Ok(())
}

/// 활성 View의 root Frame.
pub(super) fn view_root(model: &DocumentModel, view: StableId) -> Option<StableId> {
    model
        .definition()
        .pages
        .iter()
        .flat_map(|p| &p.views)
        .find(|v| v.id == view)
        .map(|v| v.root_frame)
}

fn outline(model: &DocumentModel) -> Vec<OutlinePage> {
    model
        .definition()
        .pages
        .iter()
        .map(|page| OutlinePage {
            id: page.id,
            name: page.display_name().to_owned(),
            views: page
                .views
                .iter()
                .map(|view| (view.id, view.display_name().to_owned()))
                .collect(),
        })
        .collect()
}

fn read_page(
    window: &ProjectWindowSession,
    view_id: StableId,
    revision: DocumentRevision,
    parent: Option<StableId>,
    after: Option<StableId>,
) -> Option<LayerPage> {
    if window.revision() != revision || window.tabs().active_view()? != view_id {
        return None;
    }
    let model = window.document()?.model();
    let (page, view) = model.definition().pages.iter().find_map(|page| {
        page.views
            .iter()
            .find(|v| v.id == view_id)
            .map(|v| (page, v))
    })?;
    let parent = parent.unwrap_or(view.root_frame);
    let ancestor = |id| model.stable_id(model.columns().parent(model.runtime_id(id)?)?);
    let mut cursor = parent;
    while cursor != view.root_frame {
        cursor = ancestor(cursor)?;
    }
    // 한 페이지의 행은 부모가 같으므로 조상 잠금을 한 번만 봅니다.
    let parent_locked = NodeLock::of(model, parent)?.any();
    let mut ids = model.children_front_to_back(parent, after, PAGE_SIZE + 1)?;
    let more = ids.len() > PAGE_SIZE;
    ids.truncate(PAGE_SIZE);
    let selection = window.view().selection();
    // 행마다 선택 목록을 훑지 않도록 선택 순번 표를 한 번만 만듭니다(선택 수 + 페이지 행 수에 선형).
    let selection_order: std::collections::HashMap<StableId, usize> = selection
        .ids()
        .iter()
        .enumerate()
        .map(|(order, id)| (*id, order))
        .collect();
    let mut reveal_child = None;
    let mut cursor = selection.primary();
    while let Some(id) = cursor {
        cursor = ancestor(id);
        if cursor == Some(parent) {
            reveal_child = Some(id);
            break;
        }
        if id == view.root_frame {
            break;
        }
    }
    let rows = ids
        .into_iter()
        .map(|id| {
            let handle = model.runtime_id(id)?;
            let fields = model.columns().get(handle)?;
            let row_lock = NodeLock {
                own: fields.locked,
                ancestor: parent_locked,
            };
            Some(LayerRow {
                id,
                name: fields.display_name,
                kind: fields.kind.as_u16(),
                shape: match model.payload(id) {
                    Some(NodePayload::Shape(shape)) => shape.kind().tag(),
                    _ => 0,
                },
                visible: fields.visible,
                locked: fields.locked,
                can_hide: !EditIntent::Modify(node_keys::VISIBLE).blocked_by(row_lock),
                can_lock: !EditIntent::ToggleLock.blocked_by(row_lock),
                has_children: model.columns().child_count(handle)? != 0,
                selection_order: selection_order.get(&id).copied(),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(LayerPage {
        history_sequence: window.history_sequence(),
        page: page.id,
        page_name: page.display_name().to_owned(),
        view_name: view.display_name().to_owned(),
        primary: selection.primary(),
        reveal_child,
        more,
        rows,
    })
}
