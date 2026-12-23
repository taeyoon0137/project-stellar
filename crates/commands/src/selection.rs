//! 창별 선택 상태 (VII.3).
//!
//! 선택은 **문서 모델이 아니라** 창의 [`WindowViewState`]에 있습니다(기술 아키텍처 §22.1·§23.2:
//! 선택 변경은 프로젝트 파일·Git 변경에 포함하지 않음). 따라서 선택을 바꿔도 문서 레코드와 저장
//! bytes는 그대로입니다.
//!
//! [`Selection`]은 선택된 StableId의 **순서 있는 집합**(처음 선택한 순서, 중복 없음)과 primary
//! selection(집합의 원소이거나 없음)입니다.
//!
//! 선택 변경은 문서 command가 아니라 history event [`SetSelection`](VII.3.2)입니다. 적용할 때 문서에
//! 없는 id와 숨김 정책([`SelectionPolicy`])상 선택할 수 없는 id를 거르고, 이전 선택을 역 event로
//! 돌려줍니다.
//!
//! 같은 view 상태에 창별 열린 탭·active view·탭별 viewport([`ViewTabs`], XII.2.5)도 있습니다. 탭과
//! viewport는 history event가 아니며 저장되지 않습니다.

use stellar_core_types::ids::StableId;
use stellar_document::model::DocumentModel;

use crate::change::ChangeSet;
use crate::codec::{CommandCodecError, Reader, Writer};
use crate::id::WindowSessionId;
use crate::tree::parent_of;
use crate::view_tabs::ViewTabs;

/// 순서 있는 선택 집합 + primary.
///
/// `sorted`는 `ids`를 정렬한 사본으로 소속 판정([`Selection::contains`])을 이분 탐색으로 합니다. `ids`에서만
/// 만들어지므로 같음 비교에 영향이 없습니다.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Selection {
    ids: Vec<StableId>,
    sorted: Vec<StableId>,
    primary: Option<StableId>,
}

impl Selection {
    /// 빈 선택.
    pub fn empty() -> Selection {
        Selection::default()
    }

    /// 선택을 만듭니다. 중복은 처음 위치만 남기고 NIL은 버립니다. primary가 집합의 원소가
    /// 아니면 마지막 원소(가장 최근에 더한 node)가 primary입니다(빈 집합이면 없음).
    ///
    /// 중복 판정은 hash 집합 하나로 원소 수에 선형입니다. 2만 개 가까운 마퀴 preview 갱신이 제곱 비용이 되지
    /// 않게 합니다(ADR-0104 Performance).
    pub fn new(ids: impl IntoIterator<Item = StableId>, primary: Option<StableId>) -> Selection {
        let ids = ids.into_iter();
        let mut seen: std::collections::HashSet<StableId> =
            std::collections::HashSet::with_capacity(ids.size_hint().0);
        let mut ordered: Vec<StableId> = Vec::with_capacity(ids.size_hint().0);
        for id in ids {
            if id != StableId::NIL && seen.insert(id) {
                ordered.push(id);
            }
        }
        let primary = match primary {
            Some(primary) if seen.contains(&primary) => Some(primary),
            _ => ordered.last().copied(),
        };
        let mut sorted = ordered.clone();
        sorted.sort_unstable();
        Selection {
            ids: ordered,
            sorted,
            primary,
        }
    }

    /// 선택된 id(선택 순서).
    pub fn ids(&self) -> &[StableId] {
        &self.ids
    }

    /// primary selection.
    pub fn primary(&self) -> Option<StableId> {
        self.primary
    }

    /// `id`가 선택되었는지.
    pub fn contains(&self, id: StableId) -> bool {
        self.sorted.binary_search(&id).is_ok()
    }

    /// 선택 수.
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// 비어 있는지.
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// `keep`을 만족하는 원소만 남긴 선택. primary가 빠지면 primary 규칙을 다시 적용합니다.
    pub fn retain(&self, mut keep: impl FnMut(StableId) -> bool) -> Selection {
        let ids: Vec<StableId> = self.ids.iter().copied().filter(|id| keep(*id)).collect();
        Selection::new(ids, self.primary)
    }
}

/// 한 창의 view 상태. 문서와 분리되어 저장 경로에 들어가지 않습니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowViewState {
    window: WindowSessionId,
    selection: Selection,
    area: Option<AreaPreview>,
    tabs: ViewTabs,
}

/// 삭제된 node를 선택에서 지운 system event(VII.3.4). 사용자 history 항목이 아닙니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionPruned {
    /// 정리한 창.
    pub window: WindowSessionId,
    /// 선택에서 빠진 id(원래 선택 순서).
    pub removed: Vec<StableId>,
    /// 정리 전 선택.
    pub before: Selection,
    /// 정리 후 선택.
    pub after: Selection,
}

/// 영역 선택 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AreaSelectionMode {
    /// 영역에 걸린 node로 선택을 교체합니다.
    Replace,
    /// 시작 전 선택에 영역에 걸린 node를 더합니다.
    Add,
}

/// 진행 중인 영역 선택의 transient preview. history·저장 대상이 아닙니다.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AreaPreview {
    mode: AreaSelectionMode,
    current: Selection,
}

/// 영역 선택 API 오류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AreaSelectionError {
    /// 이미 영역 선택이 진행 중입니다.
    AlreadyActive,
    /// 진행 중인 영역 선택이 없습니다.
    NotActive,
}

impl std::fmt::Display for AreaSelectionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AreaSelectionError::AlreadyActive => f.write_str("영역 선택이 이미 진행 중입니다"),
            AreaSelectionError::NotActive => f.write_str("진행 중인 영역 선택이 없습니다"),
        }
    }
}

impl std::error::Error for AreaSelectionError {}

impl WindowViewState {
    /// 빈 선택·열린 탭 없음의 view 상태.
    pub fn new(window: WindowSessionId) -> WindowViewState {
        WindowViewState {
            window,
            selection: Selection::empty(),
            area: None,
            tabs: ViewTabs::new(),
        }
    }

    /// 열린 탭·active view·탭별 viewport(XII.2.5).
    pub fn tabs(&self) -> &ViewTabs {
        &self.tabs
    }

    /// 열린 탭·active view·탭별 viewport(변경). history에 기록하지 않습니다.
    pub fn tabs_mut(&mut self) -> &mut ViewTabs {
        &mut self.tabs
    }

    /// 소유 창.
    pub fn window(&self) -> WindowSessionId {
        self.window
    }

    /// 현재 선택.
    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    /// 선택을 바꾸고 이전 선택을 반환합니다(검증·history는 selection command의 몫).
    pub(crate) fn replace_selection(&mut self, selection: Selection) -> Selection {
        std::mem::replace(&mut self.selection, selection)
    }

    /// undo·redo가 기록해 둔 선택 상태를 **그대로** 복원하고 이전 선택을 반환합니다(VII.5.5).
    ///
    /// 사용자 선택(`SetSelection::apply`)과 달리 숨김 정책을 다시 적용하지 않습니다 — 복원 대상은 그 시점의
    /// 실제 view 상태이기 때문입니다. 문서에 더 없는 id만 뺍니다. history에 기록하지 않는 경로입니다.
    pub fn restore_selection(&mut self, selection: &Selection, model: &DocumentModel) -> Selection {
        let restored = selection.retain(|id| model.contains(id));
        self.replace_selection(restored)
    }

    /// 화면에 보일 선택: 영역 선택 중이면 transient preview, 아니면 확정 선택.
    pub fn displayed_selection(&self) -> &Selection {
        self.area
            .as_ref()
            .map_or(&self.selection, |area| &area.current)
    }

    /// 영역 선택이 진행 중인지.
    pub fn area_selection_active(&self) -> bool {
        self.area.is_some()
    }

    /// pointer down: 영역 선택 preview를 시작합니다(VII.3.3). 확정 선택은 바뀌지 않습니다.
    pub fn begin_area_selection(
        &mut self,
        mode: AreaSelectionMode,
    ) -> Result<(), AreaSelectionError> {
        if self.area.is_some() {
            return Err(AreaSelectionError::AlreadyActive);
        }
        self.area = Some(AreaPreview {
            mode,
            current: self.selection.clone(),
        });
        Ok(())
    }

    /// pointer move: 영역에 걸린 node로 preview만 교체합니다. history event를 만들지 않습니다.
    pub fn update_area_selection(
        &mut self,
        hits: impl IntoIterator<Item = StableId>,
    ) -> Result<(), AreaSelectionError> {
        let base = self.selection.clone();
        let area = self.area.as_mut().ok_or(AreaSelectionError::NotActive)?;
        area.current = match area.mode {
            AreaSelectionMode::Replace => Selection::new(hits, None),
            AreaSelectionMode::Add => {
                let ids: Vec<StableId> = base.ids().iter().copied().chain(hits).collect();
                Selection::new(ids, base.primary())
            }
        };
        Ok(())
    }

    /// pointer up: preview를 끝내고 기록할 **최종 SetSelection 하나**를 돌려줍니다. 확정 선택과
    /// 같으면 기록할 것이 없어 `None`입니다. 반환 event의 적용·기록은 history가 합니다.
    pub fn finish_area_selection(&mut self) -> Result<Option<SetSelection>, AreaSelectionError> {
        let area = self.area.take().ok_or(AreaSelectionError::NotActive)?;
        if area.current == self.selection {
            Ok(None)
        } else {
            Ok(Some(SetSelection::new(area.current)))
        }
    }

    /// node 삭제 결과(change set의 removed nodes)를 선택에서 지웁니다(VII.3.4).
    ///
    /// 사용자 history 항목이 아니라 **system event**([`SelectionPruned`])를 돌려줍니다. 진행 중인 영역
    /// 선택 preview도 함께 정리합니다. 지울 것이 없으면 `None`입니다.
    pub fn prune_removed(&mut self, changes: &ChangeSet) -> Option<SelectionPruned> {
        let removed: std::collections::HashSet<StableId> =
            changes.removed_nodes().into_iter().collect();
        if removed.is_empty() {
            return None;
        }
        self.prune_where(|id| !removed.contains(&id))
    }

    /// 문서에 더 없는 id를 선택에서 지웁니다(재로드·외부 변경 반영 후, VII.3.4). system event입니다.
    pub fn prune_missing(&mut self, model: &DocumentModel) -> Option<SelectionPruned> {
        self.prune_where(|id| model.contains(id))
    }

    fn prune_where(&mut self, keep: impl Fn(StableId) -> bool) -> Option<SelectionPruned> {
        if let Some(area) = self.area.as_mut() {
            area.current = area.current.retain(&keep);
        }
        let after = self.selection.retain(&keep);
        if after == self.selection {
            return None;
        }
        let removed: Vec<StableId> = self
            .selection
            .ids()
            .iter()
            .copied()
            .filter(|id| !after.contains(*id))
            .collect();
        let before = std::mem::replace(&mut self.selection, after.clone());
        Some(SelectionPruned {
            window: self.window,
            removed,
            before,
            after,
        })
    }

    /// 영역 선택 취소: preview를 버리고 아무 event도 만들지 않습니다.
    pub fn cancel_area_selection(&mut self) -> Result<(), AreaSelectionError> {
        self.area
            .take()
            .map(|_| ())
            .ok_or(AreaSelectionError::NotActive)
    }
}

impl Selection {
    /// canonical bytes를 덧붙입니다: 수 `u32` + id* + primary(flag + id).
    pub(crate) fn encode_into(&self, out: &mut Writer) {
        out.len(self.ids.len());
        for id in &self.ids {
            out.id(*id);
        }
        out.opt_id(self.primary);
    }

    /// [`Selection::encode_into`]의 역. 형식을 정규화 규칙으로 다시 검사합니다.
    pub(crate) fn decode_from(input: &mut Reader<'_>) -> Result<Selection, CommandCodecError> {
        let count = input.len()?;
        let mut ids = Vec::with_capacity(count);
        for _ in 0..count {
            ids.push(input.id()?);
        }
        let primary = input.opt_id()?;
        let selection = Selection::new(ids.clone(), primary);
        if selection.ids != ids || selection.primary != primary {
            return Err(CommandCodecError::Malformed {
                reason: "정규형이 아닌 선택",
            });
        }
        Ok(selection)
    }
}

/// 선택 가능 정책.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SelectionPolicy {
    /// 숨김 node(자신 또는 조상이 숨김)도 선택할 수 있는지. 기본은 거부입니다.
    pub include_hidden: bool,
}

impl SelectionPolicy {
    /// `id`를 선택할 수 있는지: 문서에 있고, 숨김 정책을 통과해야 합니다.
    pub fn is_selectable(&self, model: &DocumentModel, id: StableId) -> bool {
        if !model.contains(id) {
            return false;
        }
        if self.include_hidden {
            return true;
        }
        let mut current = Some(id);
        while let Some(node) = current {
            let visible = model
                .runtime_id(node)
                .and_then(|handle| model.columns().get(handle))
                .map(|fields| fields.visible);
            if visible != Some(true) {
                return false;
            }
            current = parent_of(model, node).flatten();
        }
        true
    }
}

/// 선택 변경 history event(VII.3.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetSelection {
    /// 요청 선택.
    pub selection: Selection,
}

/// 적용된 선택 event: 실제로 적용한(걸러진) 정방향과 이전 선택으로의 역방향.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedSelection {
    /// 걸러진 결과로 다시 적용하면 같은 선택이 되는 event.
    pub forward: SetSelection,
    /// 이전 선택으로 되돌리는 event.
    pub inverse: SetSelection,
}

impl SetSelection {
    /// 선택 event를 만듭니다.
    pub fn new(selection: Selection) -> SetSelection {
        SetSelection { selection }
    }

    /// 문서에 없거나 정책상 선택할 수 없는 id를 거른 선택(primary 규칙 재적용).
    pub fn filtered(&self, model: &DocumentModel, policy: SelectionPolicy) -> Selection {
        self.selection.retain(|id| policy.is_selectable(model, id))
    }

    /// view 상태에 적용합니다. 문서는 바꾸지 않습니다.
    pub fn apply(
        &self,
        view: &mut WindowViewState,
        model: &DocumentModel,
        policy: SelectionPolicy,
    ) -> AppliedSelection {
        let selection = self.filtered(model, policy);
        let previous = view.replace_selection(selection.clone());
        AppliedSelection {
            forward: SetSelection::new(selection),
            inverse: SetSelection::new(previous),
        }
    }

    /// canonical bytes.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Writer::new();
        self.selection.encode_into(&mut out);
        out.into_bytes()
    }

    /// [`SetSelection::encode`]의 역.
    pub fn decode(bytes: &[u8]) -> Result<SetSelection, CommandCodecError> {
        let mut input = Reader::new(bytes);
        let selection = Selection::decode_from(&mut input)?;
        input.expect_end()?;
        Ok(SetSelection { selection })
    }
}
