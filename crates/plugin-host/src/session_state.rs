//! 앱 편집 session 상태: 현재 문서·선택·커서·viewport (XXI.6.1, ADR-0140 결정 6).
//!
//! 값은 앱(편집 session 소유자)이 [`SharedSessionState::set`]으로 씁니다. 플러그인은 `session.state` method와
//! `session.changed` event로 읽습니다. 둘은 같은 [`SharedSessionState::to_json`]으로 IDL `SessionState` record를 만듭니다.
//! 좌표는 View 좌표(CSS px)이고 유한해야 하며 zoom은 0보다 커야 합니다.

use std::sync::{Arc, Mutex};

use stellar_ops::core_types::ids::StableId;

use crate::json::{JsonNumber, JsonValue as J};

/// `SessionState.selection`에 싣는 최대 id 수. 전체 수는 `selection_total`입니다.
pub const MAX_SELECTION_IN_STATE: usize = 1000;

/// 커서 위치(View 좌표).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CursorPosition {
    /// View.
    pub view: StableId,
    /// x(CSS px).
    pub x: f32,
    /// y(CSS px).
    pub y: f32,
}

/// 보이는 영역(View 좌표 사각형과 zoom).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    /// View.
    pub view: StableId,
    /// 왼쪽(CSS px).
    pub x: f32,
    /// 위(CSS px).
    pub y: f32,
    /// 너비(CSS px, 0 이상).
    pub width: f32,
    /// 높이(CSS px, 0 이상).
    pub height: f32,
    /// 배율(0보다 큼).
    pub zoom: f32,
}

/// 편집 session 상태 한 벌.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EditSessionState {
    /// 현재 문서.
    pub document: Option<StableId>,
    /// 선택한 node(순서 유지).
    pub selection: Vec<StableId>,
    /// 커서.
    pub cursor: Option<CursorPosition>,
    /// viewport.
    pub viewport: Option<Viewport>,
}

/// 상태 값 오류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionStateError {
    /// 좌표·크기·zoom이 유한하지 않거나 범위 밖입니다.
    InvalidNumber,
}

impl std::fmt::Display for SessionStateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("session 상태 좌표·크기·zoom이 유한하지 않거나 범위 밖입니다")
    }
}

impl std::error::Error for SessionStateError {}

impl EditSessionState {
    fn check(&self) -> Result<(), SessionStateError> {
        let finite = |v: f32| v.is_finite();
        let cursor_ok = self.cursor.is_none_or(|c| finite(c.x) && finite(c.y));
        let viewport_ok = self.viewport.is_none_or(|v| {
            finite(v.x)
                && finite(v.y)
                && finite(v.width)
                && finite(v.height)
                && v.width >= 0.0
                && v.height >= 0.0
                && finite(v.zoom)
                && v.zoom > 0.0
        });
        if cursor_ok && viewport_ok {
            Ok(())
        } else {
            Err(SessionStateError::InvalidNumber)
        }
    }
}

/// 앱과 플러그인 session들이 함께 보는 상태. 복제하면 같은 상태를 가리킵니다.
#[derive(Debug, Clone, Default)]
pub struct SharedSessionState(Arc<Mutex<(u64, EditSessionState)>>);

/// 좌표 표기는 속성 값 floats와 같은 함수입니다(유한성은 [`SharedSessionState::set`]이 이미 확인).
fn number(value: f32) -> J {
    crate::host::float(value)
}

fn id(value: StableId) -> J {
    J::string(value.to_string())
}

impl SharedSessionState {
    /// 빈 상태(sequence 0).
    pub fn new() -> SharedSessionState {
        SharedSessionState::default()
    }

    /// 상태를 바꾸고 새 sequence를 돌려줍니다. 값이 틀리면 바꾸지 않습니다.
    pub fn set(&self, state: EditSessionState) -> Result<u64, SessionStateError> {
        state.check()?;
        let mut guard = self.0.lock().expect("session state lock");
        guard.0 += 1;
        guard.1 = state;
        Ok(guard.0)
    }

    /// (sequence, 상태).
    pub fn get(&self) -> (u64, EditSessionState) {
        self.0.lock().expect("session state lock").clone()
    }

    /// IDL `SessionState` record.
    pub fn to_json(&self) -> J {
        let (sequence, state) = self.get();
        let selection = state
            .selection
            .iter()
            .take(MAX_SELECTION_IN_STATE)
            .map(|s| id(*s))
            .collect();
        J::object(vec![
            ("sequence", J::Number(JsonNumber::from_u64(sequence))),
            ("document", state.document.map_or(J::Null, id)),
            ("selection", J::Array(selection)),
            (
                "selection_total",
                J::Number(JsonNumber::from_u64(state.selection.len() as u64)),
            ),
            (
                "cursor",
                state.cursor.map_or(J::Null, |c| {
                    J::object(vec![
                        ("view", id(c.view)),
                        ("x", number(c.x)),
                        ("y", number(c.y)),
                    ])
                }),
            ),
            (
                "viewport",
                state.viewport.map_or(J::Null, |v| {
                    J::object(vec![
                        ("view", id(v.view)),
                        ("x", number(v.x)),
                        ("y", number(v.y)),
                        ("width", number(v.width)),
                        ("height", number(v.height)),
                        ("zoom", number(v.zoom)),
                    ])
                }),
            ),
        ])
    }
}
