//! MCP read resource 목록 JSON (XIX.2.1, XIX.9.2).
//!
//! 정의는 `stellar-agent-protocol`(`catalog::resources`)에 있고, 이 모듈은 그 정의에서 MCP `resources/list`·
//! `resources/templates/list` 항목을 만듭니다.

pub use stellar_agent_protocol::catalog::resources::*;

use crate::json::JsonValue;

pub(crate) fn descriptor(def: &ResourceDef) -> JsonValue {
    let uri_key = if def.template { "uriTemplate" } else { "uri" };
    describe(def, uri_key, def.uri)
}

fn describe(def: &ResourceDef, key: &'static str, uri: &str) -> JsonValue {
    JsonValue::object(vec![
        (key, JsonValue::string(uri)),
        ("name", JsonValue::string(def.name)),
        ("title", JsonValue::string(def.title)),
        ("description", JsonValue::string(def.description)),
        ("mimeType", JsonValue::string(MIME_JSON)),
    ])
}

/// 고정 목록의 원래 URI도 유지하면서 페이지를 넘기는 query 문법을 광고합니다.
pub(crate) fn template_descriptor(def: &ResourceDef) -> JsonValue {
    if def.template {
        descriptor(def)
    } else {
        describe(def, "uriTemplate", &format!("{}{{?cursor,limit}}", def.uri))
    }
}

/// MCP `resources/list` 결과(`backend`가 제공하는 고정 URI resource).
pub fn resources_list(backend: Backend) -> JsonValue {
    JsonValue::object(vec![(
        "resources",
        JsonValue::Array(
            RESOURCES
                .iter()
                .filter(|r| !r.template && r.availability.includes(backend))
                .map(descriptor)
                .collect(),
        ),
    )])
}

/// MCP `resources/templates/list` 결과(`backend`가 제공하는 URI template).
pub fn templates_list(backend: Backend) -> JsonValue {
    JsonValue::object(vec![(
        "resourceTemplates",
        JsonValue::Array(
            RESOURCES
                .iter()
                .filter(|r| (r.template || r.paginated) && r.availability.includes(backend))
                .map(template_descriptor)
                .collect(),
        ),
    )])
}
