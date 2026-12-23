//! Public properties of the selected instance of a library component (ADR-0221).

use stellar_agent_host::json::{self, JsonValue as Json};
use stellar_commands::css_value::format_color;
use stellar_commands::id::CommandOrigin;
use stellar_commands::lock::{edit_permission, EditIntent};
use stellar_commands::transaction::CommandTransaction;
use stellar_core_types::typed_value::TypedValue;
use stellar_document::css::value::parse_color;
use stellar_ops::library::{public_properties, set_public_color};

use super::*;
use crate::document_thread::JobTicket;

/// The single selected node when no other edit is in progress.
fn editable_node(entry: &WindowEntry) -> Option<StableId> {
    let window = &entry.session;
    let [node] = window.view().selection().ids() else {
        return None;
    };
    let free = entry.text.is_none()
        && !window.edit_in_progress()
        && edit_permission(window.document()?.model(), *node, EditIntent::Edit).is_ok();
    free.then_some(*node)
}

impl AppRuntime {
    /// The public properties of the selected library component as JSON:
    /// `{"node","editable","properties":[{"id","name","type","overridden","color"}]}`. `color` is the color that this
    /// instance sets, or null. The ticket gives `None` when the selection changed or is not one placed component of an
    /// available library. Wait for it on a worker thread.
    pub fn library_properties(
        &self,
        target: SelectionEditTarget,
    ) -> Result<JobTicket<Option<String>>, SubmitError> {
        self.sender.submit(move |ctx| {
            let entry = ctx.app_sessions().windows.get(&target.session)?;
            let window = &entry.session;
            target.verify(window).ok()?;
            let [node] = window.view().selection().ids() else {
                return None;
            };
            let model = window.document()?.model();
            let own = window.own_components();
            let shown = public_properties(&own, window.libraries().instance(), model, *node)?;
            let rows = shown.into_iter().map(|property| {
                let color = match &property.override_value {
                    Some(TypedValue::Color(color)) => Json::string(format_color(*color)),
                    _ => Json::Null,
                };
                Json::object(vec![
                    ("id", Json::string(property.id.to_string())),
                    ("name", Json::string(property.name)),
                    ("type", Json::string(property.value_type)),
                    ("overridden", Json::Bool(property.override_value.is_some())),
                    ("color", color),
                ])
            });
            Some(json::write(&Json::object(vec![
                ("node", Json::string(node.to_string())),
                ("editable", Json::Bool(editable_node(entry).is_some())),
                ("properties", Json::Array(rows.collect())),
            ])))
        })
    }

    /// Sets a public color of the selected library component from CSS text, or returns it to the library's own value when
    /// `css` is empty. One Undo step in this document. The library does not change.
    pub fn set_library_color(
        &self,
        target: SelectionEditTarget,
        property: StableId,
        css: String,
    ) -> Result<RequestId, RequestError> {
        let session = target.session;
        self.submit(move |ctx, request| {
            let refused = || {
                Failure::new(
                    RequestFailure::UnknownView,
                    "선택한 라이브러리 컴포넌트에서 바꿀 수 있는 공개 색이 아니거나 이미 그 값입니다",
                )
            };
            let color = match css.as_str() {
                "" => None,
                css => Some(parse_color(css).map_err(|_| refused())?),
            };
            let entry = ctx
                .app_sessions_mut()
                .windows
                .get_mut(&session)
                .ok_or_else(|| unknown_window(session))?;
            target.verify(&entry.session)?;
            let node = editable_node(entry).ok_or_else(refused)?;
            let window = &mut entry.session;
            let model = window.document().ok_or_else(refused)?.model();
            let own = window.own_components();
            let libraries = window.libraries().instance();
            let command = set_public_color(&own, libraries, model, node, property, color)
                .ok_or_else(refused)?;
            drop(own);
            let transaction = CommandTransaction::new(
                super::frame_move::command_id(window.window(), request),
                CommandOrigin::User,
            )
            .with_command(target.revision, command);
            window
                .apply(
                    &transaction,
                    crate::window_session::history_label::CHANGE_PROPERTY,
                )
                .map_err(view_failure)?;
            Ok(RuntimeEvent::WindowViewChanged { request, session })
        })
    }
}
