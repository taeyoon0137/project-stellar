//! node 속성 Binding의 텍스트 원본 표기(ADR-0162).
//!
//! Binding은 target 속성 경로의 root인 node 항목의 선택 키 `bindings` 목록에 씁니다(binding StableId 순, 비면 키 없음).
//!
//! ```yaml
//! bindings:
//!   -
//!     id: "<binding StableId>"
//!     property: "0x0104"                    # 이 node 기준 속성 경로(key 16진, 끝 [index] 또는 ["key"])
//!     value_type: color                      # target 속성 선언 타입(Context 원본과 같은 타입 이름)
//!     owner: "node <StableId>"               # 또는 "component <StableId>"
//!     expression: "<식 root node StableId>"
//!     formula: "{token <StableId>}"          # 리터럴 하나면 type·value(리터럴 형식)
//! ```
//!
//! 식은 Context·interface 원본과 같은 표기입니다(리터럴 형식 또는 식 문장, ADR-0161). 새 선택 키라 파일 schema version은
//! 바꾸지 않습니다(ADR-0126과 같은 규칙: 모르는 키를 만난 이전 Stellar는 거부하고 버리지 않음).

use stellar_core_types::ids::StableId;
use stellar_document::binding_record::{BindingOwner, BindingRecord};

use super::super::text_codec::{field, fields, text};
use super::super::text_source::TextSourceError;
use super::context::{expression_fields, expression_keys, parse_expression, parse_type, type_name};
use super::css::{self, invalid};
use super::formula::{parse_path, path};
use crate::yaml::YamlValue;

fn line(value: impl Into<String>) -> YamlValue {
    YamlValue::scalar(value.into())
}

fn owner_text(owner: BindingOwner) -> String {
    match owner {
        BindingOwner::Node(id) => format!("node {}", css::id(id)),
        BindingOwner::Component(id) => format!("component {}", css::id(id)),
    }
}

fn parse_owner(value: &str) -> Result<BindingOwner, TextSourceError> {
    match value.split_once(' ') {
        Some(("node", id)) => Ok(BindingOwner::Node(css::parse_id(id)?)),
        Some(("component", id)) => Ok(BindingOwner::Component(css::parse_id(id)?)),
        _ => Err(invalid(format!("모르는 binding owner {value}"))),
    }
}

/// node 항목의 `bindings` 목록(binding이 없으면 `None`). `bindings`는 모두 그 node가 target root입니다.
pub(crate) fn bindings_value(
    node: StableId,
    bindings: &[&BindingRecord],
) -> Result<Option<YamlValue>, TextSourceError> {
    if bindings.is_empty() {
        return Ok(None);
    }
    let mut sorted: Vec<&BindingRecord> = bindings.to_vec();
    sorted.sort_by_key(|binding| binding.id);
    let mut items = Vec::with_capacity(sorted.len());
    for binding in sorted {
        if binding.node() != node {
            return Err(invalid("binding은 target root node 항목에 씁니다"));
        }
        let full = path(&binding.target);
        let property = full
            .strip_prefix(&format!("{} ", css::id(node)))
            .ok_or_else(|| invalid("binding target 경로에 key가 없습니다"))?;
        let mut entries = vec![
            (YamlValue::scalar("id"), line(css::id(binding.id))),
            (YamlValue::scalar("property"), line(property)),
            (
                YamlValue::scalar("value_type"),
                line(type_name(binding.value_type)),
            ),
            (YamlValue::scalar("owner"), line(owner_text(binding.owner))),
        ];
        entries.extend(
            expression_fields(&binding.source)?
                .into_iter()
                .map(|(key, value)| (YamlValue::scalar(key), value)),
        );
        items.push(YamlValue::Mapping(entries));
    }
    Ok(Some(YamlValue::Sequence(items)))
}

/// node `node` 항목의 `bindings` 목록을 읽습니다(binding StableId 오름차순, 비지 않음).
pub(crate) fn parse_bindings(
    value: &YamlValue,
    node: StableId,
) -> Result<Vec<BindingRecord>, TextSourceError> {
    let items = value
        .as_sequence()
        .ok_or_else(|| invalid("bindings는 sequence여야 합니다"))?;
    if items.is_empty() {
        return Err(invalid("빈 bindings는 쓰지 않습니다"));
    }
    let mut out: Vec<BindingRecord> = Vec::with_capacity(items.len());
    for item in items {
        if field(item, "ast").is_ok() {
            return Err(invalid(
                "binding 식은 리터럴 형식이나 식 문장으로 씁니다(ast hex 아님)",
            ));
        }
        let mut keys = vec!["id", "property", "value_type", "owner"];
        keys.extend_from_slice(expression_keys(item));
        fields(item, &keys)?;
        let get = |key| -> Result<&str, TextSourceError> { text(field(item, key)?) };
        let id = css::parse_id(get("id")?)?;
        if out.last().is_some_and(|last| last.id >= id) {
            return Err(invalid("binding은 StableId 오름차순, 중복 없이 씁니다"));
        }
        let target = parse_path(&format!("{} {}", css::id(node), get("property")?))?;
        out.push(BindingRecord {
            id,
            target,
            value_type: parse_type(get("value_type")?)?,
            owner: parse_owner(get("owner")?)?,
            source: parse_expression(item)?,
        });
    }
    Ok(out)
}
