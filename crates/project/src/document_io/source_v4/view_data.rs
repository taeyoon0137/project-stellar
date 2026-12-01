//! Frame 가이드·레이아웃 그리드와 View 변수·Variant의 텍스트 원본 v4 표기(ADR-0117 결정 2.4·ADR-0126).
//!
//! **가이드**: 문서 node(Frame) 항목의 `guides` 목록입니다. 한 줄이 가이드 하나 또는 그리드 하나이고 줄 문법은 문서 crate
//! [`NodeGuides::lines`] 그대로입니다(가이드 id 순, 그 뒤 그리드 그리는 순). 읽을 때 같은 함수로 다시 쓴 줄과 같아야 합니다
//! (정규형). 기록이 없으면 키를 쓰지 않습니다.
//!
//! ```yaml
//! guides:
//!   - guide x 120px 0195c530-3acd-7bc1-8414-c213f61cb965
//!   - grid columns 12 auto gap 20px margin 32px stretch
//! ```
//!
//! **View 변수·Variant**: View 파일 `view` mapping의 선택 키 `variables`·`variants`입니다(비어 있으면 쓰지 않음).
//!
//! - 변수: `id`, `name`, `type`(Context 원본과 같은 타입 이름, 예: `enum(3329)`·`boolean?`), `default`(값 문장),
//!   enum이면 `allowed`(값 문장 목록). 값 문장은 `null`, `enum(<타입>) <variant>`, token 원본과 같은 리터럴
//!   `<타입> <값>`(`boolean true`, `length 12px` …), 그 밖의 값(그라디언트·그림자·typography·resource)은 식 문장의 값
//!   리터럴(`gradient(…)`, `shadow(…)`, `typography(…)`, `resource(<id>)`, ADR-0161)입니다.
//! - Variant: `id`, `when`(조건 term 목록: `<변수 id> any` 또는 `<변수 id> = <값 문장>`), override가 있으면 아래 세 목록
//!   (ADR-0161 결정 6). 각 목록은 비어 있으면 쓰지 않습니다.
//!   - `properties`: 속성 patch 하나가 한 줄 `<속성 경로> = <값 리터럴>`(경로 순).
//!   - `structure`: node별 구조 patch(node id 순). 삭제 `<id> delete`, 이동 `<id> move <부모> <순서 키>`, 추가·교체는
//!     mapping(`add`|`replace`, 추가면 `parent`·`order_key`, 새 node의 `id`(교체만)·`kind`·`visible`·`locked`·
//!     `display_name`·`payload`(node 항목과 같은 payload 문법)).
//!   - `slots`: slot 변경 하나가 한 줄 `<인스턴스> <slot> = <content id 목록|none>` 또는 `<인스턴스> <slot> reset`.
//!
//! **schema version**(ADR-0161 결정 4): View 파일은 위 Variant 목록이나 새 값 리터럴을 쓰면 `"5"`, 아니면 `"4"`입니다.
//! `"4"` 파일의 옛 표기(`overrides`: `VariantOverrideSet` canonical bytes hex, 값 문장으로 쓸 수 없던 변수·Variant 전체의
//! `bytes` hex)도 계속 읽습니다. 해석할 수 없는 node payload bytes만 `payload_bytes`(hex)로 보존합니다.
//!
//! 손실 저장은 없습니다. 목록은 StableId 순이고 읽을 때 순서·중복·정규형을 검사합니다.

use stellar_core_types::ids::StableId;
use stellar_core_types::typed_value::{EnumValue, TypedValue};
use stellar_document::component::definition::ComponentSlotId;
use stellar_document::component::instance::SlotOverride;
use stellar_document::component::variant_override::{
    SlotChange, StructurePatch, VariantNode, VariantOverrideSet,
};
use stellar_document::guides::NodeGuides;
use stellar_document::node_kind::NodeKind;
use stellar_document::record_codec::{decode_payload, encode_payload};
use stellar_document::view_variables::{model_from_parts, variable_from_bytes, variant_from_bytes};
use stellar_document::view_variant::commands::ViewVariantModel;
use stellar_document::view_variant::condition::{ConditionTerm, VariantCondition};
use stellar_document::view_variant::resolver::{ViewVariant, ViewVariantId};
use stellar_document::view_variant::variable::{VariableValue, ViewVariable, ViewVariableId};

use super::super::text_codec::{field, fields, text};
use super::super::text_source::TextSourceError;
use super::context::{parse_type, type_name};
use super::css::{self, invalid, unsupported};
use super::formula::{literal, parse_literal, parse_path_prefix, path as path_text};
use super::node::{
    kind_name, parse_order_key, parse_payload, parse_typed_value, payload, typed_value,
};
use super::{FORMULA_VERSION, VERSION};
use crate::yaml::YamlValue;

fn line(value: impl Into<String>) -> YamlValue {
    YamlValue::scalar(value.into())
}

fn pairs(entries: Vec<(&str, YamlValue)>) -> YamlValue {
    YamlValue::Mapping(
        entries
            .into_iter()
            .map(|(k, v)| (YamlValue::scalar(k), v))
            .collect(),
    )
}

fn sequence<'a>(value: &'a YamlValue, what: &str) -> Result<&'a [YamlValue], TextSourceError> {
    value
        .as_sequence()
        .ok_or_else(|| invalid(format!("{what}는 sequence여야 합니다")))
}

// --- 가이드 ---

/// Frame 가이드 기록의 `guides` 목록(빈 기록이면 `None`).
pub(crate) fn guides_value(record: Option<&NodeGuides>) -> Option<YamlValue> {
    let record = record.filter(|r| !r.is_empty())?;
    Some(YamlValue::Sequence(
        record.lines().into_iter().map(line).collect(),
    ))
}

/// `guides` 목록을 읽습니다. 줄은 정규형이어야 합니다.
pub(crate) fn parse_guides(
    value: &YamlValue,
    owner: StableId,
) -> Result<NodeGuides, TextSourceError> {
    let items = sequence(value, "guides")?;
    let written: Vec<&str> = items.iter().map(text).collect::<Result<_, _>>()?;
    let record = NodeGuides::from_lines(owner, written.iter().copied())
        .map_err(|e| invalid(format!("guides: {e}")))?;
    if record.is_empty() {
        return Err(invalid("빈 guides는 쓰지 않습니다"));
    }
    if record.lines() != written {
        return Err(invalid(
            "guides 줄은 정규형(가이드 id 순, 그 뒤 그리드, CSS 길이 정규 표기)으로 씁니다",
        ));
    }
    Ok(record)
}

// --- 값 문장 ---

/// schema 4 값 문장으로 쓸 수 있는 값인지(그 밖은 식 문장 값 리터럴, schema 5).
fn is_v4_value(value: &VariableValue) -> bool {
    match value {
        VariableValue::ExplicitNull | VariableValue::Value(TypedValue::Enum(_)) => true,
        VariableValue::Value(value) => typed_value(value).is_ok(),
    }
}

/// 변수 값 문장(`null`, `enum(<타입>) <variant>`, `<타입> <리터럴>`, 그 밖은 식 문장 값 리터럴). 모든 값을 씁니다.
pub fn value_text(value: &VariableValue) -> Option<String> {
    Some(match value {
        VariableValue::ExplicitNull => "null".to_owned(),
        VariableValue::Value(TypedValue::Enum(value)) => enum_text(*value),
        VariableValue::Value(value) => match typed_value(value) {
            Ok((kind, text)) => format!("{kind} {text}"),
            Err(_) => literal(value).ok()?,
        },
    })
}

fn enum_text(value: EnumValue) -> String {
    format!("enum({}) {}", value.enum_type(), value.variant())
}

/// [`value_text`]의 역.
pub fn parse_value_text(source: &str) -> Result<VariableValue, TextSourceError> {
    if source == "null" {
        return Ok(VariableValue::ExplicitNull);
    }
    for constructor in [
        "gradient(",
        "shadow(",
        "typography(",
        "typography_bytes(",
        "resource(",
    ] {
        if source.starts_with(constructor) {
            let value = VariableValue::Value(parse_literal(source)?);
            if is_v4_value(&value) {
                return Err(invalid(format!("값 문장이 아닙니다: {source}")));
            }
            return Ok(value);
        }
    }
    let (kind, rest) = source
        .split_once(' ')
        .ok_or_else(|| invalid(format!("값 문장이 아닙니다: {source}")))?;
    if let Some(raw) = kind.strip_prefix("enum(").and_then(|k| k.strip_suffix(')')) {
        let enum_type = css::parse_u32(raw)?;
        let variant = css::parse_u32(rest)?;
        return Ok(VariableValue::Value(TypedValue::Enum(EnumValue::new(
            enum_type, variant,
        ))));
    }
    Ok(VariableValue::Value(parse_typed_value(kind, rest)?))
}

fn parse_enum_text(source: &str) -> Result<EnumValue, TextSourceError> {
    match parse_value_text(source)? {
        VariableValue::Value(TypedValue::Enum(value)) => Ok(value),
        _ => Err(invalid(format!("enum 값 문장이 아닙니다: {source}"))),
    }
}

/// View 파일 표기 종류(schema version 검사용).
#[derive(Debug, Clone, Copy, Default)]
struct Notation {
    /// schema 4 전용 표기(`overrides`·`bytes` hex).
    old: bool,
    /// schema 5 표기(Variant 목록, 새 값 리터럴).
    new: bool,
}

// --- View 변수·Variant ---

fn variable_value(variable: &ViewVariable) -> Result<YamlValue, TextSourceError> {
    let default = value_text(variable.default_value())
        .ok_or_else(|| unsupported("View 변수 기본값을 값 문장으로 쓸 수 없습니다"))?;
    let mut entries = vec![
        ("id", line(css::id(variable.id().stable_id()))),
        ("name", line(variable.name())),
        ("type", line(type_name(variable.value_type()))),
        ("default", line(default)),
    ];
    let allowed: Vec<YamlValue> = variable
        .allowed_values()
        .map(|v| line(enum_text(v)))
        .collect();
    if !allowed.is_empty() {
        entries.push(("allowed", YamlValue::Sequence(allowed)));
    }
    Ok(pairs(entries))
}

fn parse_variable(
    item: &YamlValue,
    notation: &mut Notation,
) -> Result<ViewVariable, TextSourceError> {
    let id = css::parse_id(text(field(item, "id")?)?)?;
    let variable = if item.get("bytes").is_some() {
        notation.old = true;
        fields(item, &["id", "bytes"])?;
        let bytes = css::parse_hex(text(field(item, "bytes")?)?)?;
        let variable =
            variable_from_bytes(&bytes).map_err(|e| invalid(format!("View 변수 bytes: {e}")))?;
        if is_v4_value(variable.default_value()) {
            return Err(invalid(
                "문장으로 쓸 수 있는 View 변수는 bytes로 쓰지 않습니다",
            ));
        }
        variable
    } else {
        let mut keys = vec!["id", "name", "type", "default"];
        if item.get("allowed").is_some() {
            keys.push("allowed");
        }
        fields(item, &keys)?;
        let allowed = match item.get("allowed") {
            Some(list) => {
                let values = sequence(list, "allowed")?
                    .iter()
                    .map(|v| parse_enum_text(text(v)?))
                    .collect::<Result<Vec<_>, _>>()?;
                if values.is_empty() {
                    return Err(invalid("빈 allowed는 쓰지 않습니다"));
                }
                if values.windows(2).any(|w| w[0] >= w[1]) {
                    return Err(invalid("allowed는 오름차순, 중복 없이 씁니다"));
                }
                values
            }
            None => Vec::new(),
        };
        let default = parse_value_text(text(field(item, "default")?)?)?;
        notation.new |= !is_v4_value(&default);
        ViewVariable::new(
            ViewVariableId::new(id),
            text(field(item, "name")?)?.to_owned(),
            parse_type(text(field(item, "type")?)?)?,
            default,
            allowed,
        )
        .map_err(|e| invalid(format!("View 변수: {e}")))?
    };
    if variable.id().stable_id() != id {
        return Err(invalid("View 변수 id가 bytes의 id와 다릅니다"));
    }
    Ok(variable)
}

fn term_text(variable: ViewVariableId, term: &ConditionTerm) -> Option<String> {
    let id = css::id(variable.stable_id());
    match term {
        ConditionTerm::Any => Some(format!("{id} any")),
        ConditionTerm::Equals(value) => value_text(value).map(|v| format!("{id} = {v}")),
    }
}

// --- Variant override 목록(ADR-0161 결정 6) ---

/// 추가·교체 patch의 새 node 내용. payload는 node 항목과 같은 문법이고, 그 문법으로 정확히 왕복하지 않는 bytes만
/// `payload_bytes`(hex)입니다.
fn node_entry(node: &VariantNode) -> Vec<(&'static str, YamlValue)> {
    let readable = decode_payload(node.kind, &node.payload)
        .ok()
        .filter(|decoded| encode_payload(decoded) == node.payload)
        .and_then(|decoded| {
            let value = payload(&decoded).ok()?;
            let kind = kind_name(&decoded);
            (parse_payload(kind, &value).ok()? == decoded).then_some((kind, value))
        });
    let common = |kind: &str| {
        vec![
            ("kind", line(kind)),
            ("visible", line(node.visible.to_string())),
            ("locked", line(node.locked.to_string())),
            ("display_name", line(&node.display_name)),
        ]
    };
    match readable {
        Some((kind, value)) => {
            let mut entries = common(kind);
            entries.push(("payload", value));
            entries
        }
        None => {
            let mut entries = common(node.kind.name());
            entries.push(("payload_bytes", line(css::hex(&node.payload))));
            entries
        }
    }
}

fn parse_node_entry(item: &YamlValue, id: StableId) -> Result<VariantNode, TextSourceError> {
    let get = |key| text(field(item, key)?);
    let kind_text = get("kind")?;
    let (kind, payload_bytes) = if item.get("payload_bytes").is_some() {
        let kind = NodeKind::ALL
            .into_iter()
            .find(|kind| kind.name() == kind_text)
            .ok_or_else(|| invalid(format!("모르는 node 종류 {kind_text}")))?;
        let bytes = css::parse_hex(get("payload_bytes")?)?;
        let node = VariantNode {
            id,
            kind,
            visible: false,
            locked: false,
            display_name: String::new(),
            payload: bytes.clone(),
        };
        if node_entry(&node).iter().any(|(key, _)| *key == "payload") {
            return Err(invalid(
                "해석할 수 있는 node payload는 payload로 씁니다(payload_bytes 아님)",
            ));
        }
        (kind, bytes)
    } else {
        let decoded = parse_payload(kind_text, field(item, "payload")?)?;
        (decoded.kind(), encode_payload(&decoded))
    };
    Ok(VariantNode {
        id,
        kind,
        visible: css::parse_bool(get("visible")?)?,
        locked: css::parse_bool(get("locked")?)?,
        display_name: get("display_name")?.to_owned(),
        payload: payload_bytes,
    })
}

const NODE_KEYS: [&str; 4] = ["kind", "visible", "locked", "display_name"];

fn node_keys(item: &YamlValue, head: &[&'static str]) -> Vec<&'static str> {
    let mut keys = head.to_vec();
    keys.extend(NODE_KEYS);
    keys.push(if item.get("payload_bytes").is_some() {
        "payload_bytes"
    } else {
        "payload"
    });
    keys
}

fn override_fields(
    set: &VariantOverrideSet,
) -> Result<Vec<(&'static str, YamlValue)>, TextSourceError> {
    let mut out = Vec::new();
    let properties = set
        .property_patches()
        .map(|(path, value)| Ok(line(format!("{} = {}", path_text(path), literal(value)?))))
        .collect::<Result<Vec<_>, TextSourceError>>()?;
    if !properties.is_empty() {
        out.push(("properties", YamlValue::Sequence(properties)));
    }
    let mut structure = Vec::new();
    for (id, patch) in set.structure_patches() {
        let id_text = css::id(id);
        structure.push(match patch {
            StructurePatch::Delete => line(format!("{id_text} delete")),
            StructurePatch::Move { parent, order_key } => line(format!(
                "{id_text} move {} {}",
                css::id(*parent),
                css::hex(order_key.as_bytes())
            )),
            StructurePatch::Add {
                node,
                parent,
                order_key,
            } => {
                if node.id != id {
                    return Err(invalid("추가 patch의 key와 새 node id가 다릅니다"));
                }
                let mut entries = vec![
                    ("add", line(id_text)),
                    ("parent", line(css::id(*parent))),
                    ("order_key", line(css::hex(order_key.as_bytes()))),
                ];
                entries.extend(node_entry(node));
                pairs(entries)
            }
            StructurePatch::Replace { node } => {
                let mut entries = vec![("replace", line(id_text)), ("id", line(css::id(node.id)))];
                entries.extend(node_entry(node));
                pairs(entries)
            }
        });
    }
    if !structure.is_empty() {
        out.push(("structure", YamlValue::Sequence(structure)));
    }
    let slots: Vec<YamlValue> = set
        .slot_changes()
        .map(|(instance, slot, change)| {
            let head = format!("{} {}", css::id(instance), css::id(slot.stable_id()));
            line(match change {
                SlotChange::Set(content) => format!(
                    "{head} = {}",
                    css::id_list(content.content().iter().copied())
                ),
                SlotChange::Reset => format!("{head} reset"),
            })
        })
        .collect();
    if !slots.is_empty() {
        out.push(("slots", YamlValue::Sequence(slots)));
    }
    Ok(out)
}

/// Variant mapping의 override 목록 키.
const OVERRIDE_KEYS: [&str; 3] = ["properties", "structure", "slots"];

fn parse_override_fields(item: &YamlValue) -> Result<VariantOverrideSet, TextSourceError> {
    let mut set = VariantOverrideSet::new();
    if let Some(list) = item.get("properties") {
        let items = sequence(list, "properties")?;
        if items.is_empty() {
            return Err(invalid("빈 properties는 쓰지 않습니다"));
        }
        let mut last = None;
        for entry in items {
            let source = text(entry)?;
            // 경로 끝 문자열 key에 ` = `가 있을 수 있으므로 경로를 문법으로 먼저 읽고 구분 문장을 기대합니다.
            let (path, rest) = parse_path_prefix(source)?;
            let value = rest
                .strip_prefix(" = ")
                .ok_or_else(|| invalid(format!("속성 patch는 `<경로> = <값>`입니다: {source}")))?;
            if last.as_ref().is_some_and(|prev| *prev >= path) {
                return Err(invalid("속성 patch는 경로 오름차순, 중복 없이 씁니다"));
            }
            last = Some(path.clone());
            set.set_property(path, parse_literal(value)?);
        }
    }
    if let Some(list) = item.get("structure") {
        let items = sequence(list, "structure")?;
        if items.is_empty() {
            return Err(invalid("빈 structure는 쓰지 않습니다"));
        }
        let mut last = None;
        for entry in items {
            let (id, patch) = if let Some(source) = entry.as_scalar() {
                let parts: Vec<&str> = source.split(' ').collect();
                match parts.as_slice() {
                    [id, "delete"] => (css::parse_id(id)?, StructurePatch::Delete),
                    [id, "move", parent, order_key] => (
                        css::parse_id(id)?,
                        StructurePatch::Move {
                            parent: css::parse_id(parent)?,
                            order_key: parse_order_key(order_key)?,
                        },
                    ),
                    _ => return Err(invalid(format!("모르는 구조 patch {source}"))),
                }
            } else if entry.get("add").is_some() {
                fields(entry, &node_keys(entry, &["add", "parent", "order_key"]))?;
                let id = css::parse_id(text(field(entry, "add")?)?)?;
                (
                    id,
                    StructurePatch::Add {
                        node: parse_node_entry(entry, id)?,
                        parent: css::parse_id(text(field(entry, "parent")?)?)?,
                        order_key: parse_order_key(text(field(entry, "order_key")?)?)?,
                    },
                )
            } else {
                fields(entry, &node_keys(entry, &["replace", "id"]))?;
                let id = css::parse_id(text(field(entry, "replace")?)?)?;
                let node_id = css::parse_id(text(field(entry, "id")?)?)?;
                (
                    id,
                    StructurePatch::Replace {
                        node: parse_node_entry(entry, node_id)?,
                    },
                )
            };
            if last.is_some_and(|prev| prev >= id) {
                return Err(invalid("구조 patch는 node id 오름차순, 중복 없이 씁니다"));
            }
            last = Some(id);
            set.set_structure(id, patch);
        }
    }
    if let Some(list) = item.get("slots") {
        let items = sequence(list, "slots")?;
        if items.is_empty() {
            return Err(invalid("빈 slots는 쓰지 않습니다"));
        }
        let mut last = None;
        for entry in items {
            let source = text(entry)?;
            let parts: Vec<&str> = source.splitn(4, ' ').collect();
            let (instance, slot, change) = match parts.as_slice() {
                [instance, slot, "reset"] => (instance, slot, SlotChange::Reset),
                [instance, slot, "=", content] => (
                    instance,
                    slot,
                    SlotChange::Set(
                        SlotOverride::new(css::parse_id_list(content)?).map_err(invalid)?,
                    ),
                ),
                _ => return Err(invalid(format!("모르는 slot 변경 {source}"))),
            };
            let key = (
                css::parse_id(instance)?,
                ComponentSlotId::new(css::parse_id(slot)?),
            );
            if last.is_some_and(|prev| prev >= key) {
                return Err(invalid("slot 변경은 (인스턴스, slot) 오름차순으로 씁니다"));
            }
            last = Some(key);
            set.set_slot(key.0, key.1, change);
        }
    }
    // 읽은 목록은 canonical bytes로 왕복해야 합니다(정규형).
    VariantOverrideSet::decode(&set.encode()).map_err(|e| invalid(format!("Variant override: {e}")))
}

fn variant_value(variant: &ViewVariant) -> Result<YamlValue, TextSourceError> {
    let terms = variant
        .condition
        .terms()
        .map(|(variable, term)| term_text(variable, term))
        .collect::<Option<Vec<String>>>()
        .ok_or_else(|| unsupported("Variant 조건을 값 문장으로 쓸 수 없습니다"))?;
    let mut entries = vec![
        ("id", line(css::id(variant.id.stable_id()))),
        (
            "when",
            YamlValue::Sequence(terms.into_iter().map(line).collect()),
        ),
    ];
    entries.extend(override_fields(&variant.overrides)?);
    Ok(pairs(entries))
}

fn parse_variant(
    item: &YamlValue,
    notation: &mut Notation,
) -> Result<ViewVariant, TextSourceError> {
    let id = css::parse_id(text(field(item, "id")?)?)?;
    let variant = if item.get("bytes").is_some() {
        notation.old = true;
        fields(item, &["id", "bytes"])?;
        let bytes = css::parse_hex(text(field(item, "bytes")?)?)?;
        let variant =
            variant_from_bytes(&bytes).map_err(|e| invalid(format!("Variant bytes: {e}")))?;
        if variant.condition.terms().all(|(_, term)| match term {
            ConditionTerm::Any => true,
            ConditionTerm::Equals(value) => is_v4_value(value),
        }) {
            return Err(invalid(
                "문장으로 쓸 수 있는 Variant는 bytes로 쓰지 않습니다",
            ));
        }
        variant
    } else {
        let mut keys = vec!["id", "when"];
        if item.get("overrides").is_some() {
            keys.push("overrides");
        }
        keys.extend(OVERRIDE_KEYS.iter().filter(|key| item.get(key).is_some()));
        fields(item, &keys)?;
        let mut condition = VariantCondition::new();
        let mut last: Option<ViewVariableId> = None;
        for term in sequence(field(item, "when")?, "when")? {
            let source = text(term)?;
            let (variable, rest) = source
                .split_once(' ')
                .ok_or_else(|| invalid(format!("조건 term이 아닙니다: {source}")))?;
            let variable = ViewVariableId::new(css::parse_id(variable)?);
            if last.is_some_and(|prev| prev >= variable) {
                return Err(invalid("조건 term은 변수 id 오름차순, 중복 없이 씁니다"));
            }
            last = Some(variable);
            let term = match rest {
                "any" => ConditionTerm::Any,
                other => match other.strip_prefix("= ") {
                    Some(value) => {
                        let value = parse_value_text(value)?;
                        notation.new |= !is_v4_value(&value);
                        ConditionTerm::Equals(value)
                    }
                    None => return Err(invalid(format!("조건 term이 아닙니다: {source}"))),
                },
            };
            condition = condition.with(variable, term);
        }
        let readable = OVERRIDE_KEYS.iter().any(|key| item.get(key).is_some());
        let overrides = match item.get("overrides") {
            Some(_) if readable => {
                return Err(invalid(
                    "overrides hex와 override 목록을 함께 쓰지 않습니다",
                ))
            }
            Some(hex) => {
                notation.old = true;
                let set = VariantOverrideSet::decode(&css::parse_hex(text(hex)?)?)
                    .map_err(|e| invalid(format!("Variant overrides: {e}")))?;
                if set.is_empty() {
                    return Err(invalid("빈 overrides는 쓰지 않습니다"));
                }
                set
            }
            None if readable => {
                notation.new = true;
                parse_override_fields(item)?
            }
            None => VariantOverrideSet::new(),
        };
        ViewVariant::new(ViewVariantId::new(id), condition, overrides)
    };
    if variant.id.stable_id() != id {
        return Err(invalid("Variant id가 bytes의 id와 다릅니다"));
    }
    Ok(variant)
}

/// View 파일의 schema version(ADR-0161 결정 4): Variant override 목록이나 schema 4 값 문장이 아닌 값을 쓰면 `"5"`.
pub(crate) fn view_version(model: Option<&ViewVariantModel>) -> &'static str {
    let Some(model) = model else {
        return VERSION;
    };
    let new_value = |value: &VariableValue| !is_v4_value(value);
    let uses_new = model
        .variables()
        .iter()
        .any(|variable| new_value(variable.default_value()))
        || model.variants().any(|variant| {
            !variant.overrides.is_empty()
                || variant.condition.terms().any(|(_, term)| match term {
                    ConditionTerm::Any => false,
                    ConditionTerm::Equals(value) => new_value(value),
                })
        });
    if uses_new {
        FORMULA_VERSION
    } else {
        VERSION
    }
}

/// View mapping에 덧붙일 `variables`·`variants` 항목(빈 목록은 쓰지 않음).
pub(crate) fn variant_fields(
    model: Option<&ViewVariantModel>,
) -> Result<Vec<(&'static str, YamlValue)>, TextSourceError> {
    let Some(model) = model else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    if !model.variables().is_empty() {
        out.push((
            "variables",
            YamlValue::Sequence(
                model
                    .variables()
                    .iter()
                    .map(variable_value)
                    .collect::<Result<_, _>>()?,
            ),
        ));
    }
    let variants: Vec<YamlValue> = model
        .variants()
        .map(variant_value)
        .collect::<Result<_, _>>()?;
    if !variants.is_empty() {
        out.push(("variants", YamlValue::Sequence(variants)));
    }
    Ok(out)
}

/// View mapping의 선택 키 이름.
pub(crate) const VIEW_KEYS: [&str; 2] = ["variables", "variants"];

/// View mapping에서 `variables`·`variants`를 읽습니다(둘 다 없으면 `None`).
pub(crate) fn parse_variant_fields(
    view_value: &YamlValue,
    view: StableId,
    version: &str,
) -> Result<Option<ViewVariantModel>, TextSourceError> {
    let fields = read_variant_fields(view_value)?;
    fields.check_version(version)?;
    fields.into_model(view)
}

/// View mapping에서 읽은 변수·Variant 목록과 그 표기. 표기와 파일 버전이 맞는지는 [`VariantFields::check_version`]이
/// 따로 봅니다. 다중 파일 reader는 그 오류를 `schema_version` 키 위치에 붙입니다(ADR-0149 결정 5).
pub(crate) struct VariantFields {
    variables: Vec<ViewVariable>,
    variants: Vec<ViewVariant>,
    notation: Notation,
}

/// View mapping의 `variables`·`variants` 목록을 읽습니다. 버전 검사와 model 조립은 하지 않습니다.
pub(crate) fn read_variant_fields(
    view_value: &YamlValue,
) -> Result<VariantFields, TextSourceError> {
    let mut notation = Notation::default();
    let variables = match view_value.get("variables") {
        Some(list) => {
            let items = sequence(list, "variables")?;
            if items.is_empty() {
                return Err(invalid("빈 variables는 쓰지 않습니다"));
            }
            items
                .iter()
                .map(|item| parse_variable(item, &mut notation))
                .collect::<Result<Vec<_>, _>>()?
        }
        None => Vec::new(),
    };
    let variants = match view_value.get("variants") {
        Some(list) => {
            let items = sequence(list, "variants")?;
            if items.is_empty() {
                return Err(invalid("빈 variants는 쓰지 않습니다"));
            }
            items
                .iter()
                .map(|item| parse_variant(item, &mut notation))
                .collect::<Result<Vec<_>, _>>()?
        }
        None => Vec::new(),
    };
    Ok(VariantFields {
        variables,
        variants,
        notation,
    })
}

impl VariantFields {
    /// 표기와 파일 버전 `version`이 맞는지 봅니다(ADR-0161 결정 4).
    pub(crate) fn check_version(&self, version: &str) -> Result<(), TextSourceError> {
        let notation = self.notation;
        match version {
            VERSION if notation.new => Err(invalid(format!(
                "View 파일: Variant override 목록·새 값 리터럴은 schema_version \"{FORMULA_VERSION}\" 파일에만 씁니다"
            ))),
            FORMULA_VERSION if notation.old => Err(invalid(format!(
                "View 파일: schema_version \"{FORMULA_VERSION}\" 파일은 overrides·bytes hex를 쓰지 않습니다"
            ))),
            FORMULA_VERSION if !notation.new => Err(invalid(format!(
                "View 파일: schema 5 표기가 없는 파일은 schema_version \"{VERSION}\"입니다"
            ))),
            VERSION | FORMULA_VERSION => Ok(()),
            _ => Err(unsupported("View 파일 버전")),
        }
    }

    /// View `view`의 변수·Variant model(둘 다 없으면 `None`).
    pub(crate) fn into_model(
        self,
        view: StableId,
    ) -> Result<Option<ViewVariantModel>, TextSourceError> {
        let VariantFields {
            variables,
            variants,
            ..
        } = self;
        if variables.is_empty() && variants.is_empty() {
            return Ok(None);
        }
        if variables.windows(2).any(|w| w[0].id() >= w[1].id())
            || variants.windows(2).any(|w| w[0].id >= w[1].id)
        {
            return Err(invalid(
                "View 변수·Variant는 StableId 오름차순, 중복 없이 씁니다",
            ));
        }
        model_from_parts(view, variables, variants)
            .map(Some)
            .map_err(|e| invalid(format!("View 변수 model: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stellar_core_types::property::{PropertyKey, PropertyPath};
    use stellar_document::expressions::types::{EnumTypeId, ExpressionType, TypeSpec};
    use stellar_document::guides::{GuideAxis, GuideEdit, LayoutGrid, RulerGuide};
    use stellar_document::view_variant::commands::ViewVariantCommand;

    fn sid(n: u64) -> StableId {
        StableId::new_v7(n, 0x0d, n)
    }

    pub(crate) fn sample_model(view: StableId) -> ViewVariantModel {
        let device = ViewVariable::new(
            ViewVariableId::new(sid(200)),
            "device".into(),
            TypeSpec::required(ExpressionType::Enum(EnumTypeId::new(3329))),
            VariableValue::Value(TypedValue::Enum(EnumValue::new(3329, 0))),
            [EnumValue::new(3329, 0), EnumValue::new(3329, 1)],
        )
        .unwrap();
        let dark = ViewVariable::new(
            ViewVariableId::new(sid(201)),
            "dark".into(),
            TypeSpec::optional(ExpressionType::Boolean),
            VariableValue::ExplicitNull,
            [],
        )
        .unwrap();
        let mut overrides = VariantOverrideSet::new();
        overrides.set_property(
            PropertyPath::with_keys(sid(1), vec![PropertyKey(0x0110)]),
            TypedValue::Boolean(true),
        );
        let compact = ViewVariant::new(
            ViewVariantId::new(sid(300)),
            VariantCondition::new()
                .equals(
                    ViewVariableId::new(sid(200)),
                    VariableValue::Value(TypedValue::Enum(EnumValue::new(3329, 1))),
                )
                .with(ViewVariableId::new(sid(201)), ConditionTerm::Any),
            overrides,
        );
        let mut model = ViewVariantModel::new(view);
        for command in [
            ViewVariantCommand::CreateVariable(device),
            ViewVariantCommand::CreateVariable(dark),
            ViewVariantCommand::CreateVariant(compact),
        ] {
            command.apply(&mut model).unwrap();
        }
        model
    }

    #[test]
    fn guides_lines_round_trip_and_reject_non_canonical_lines() {
        let mut record = NodeGuides::new(sid(1));
        record
            .apply(&GuideEdit::Add(
                RulerGuide::new(sid(100), GuideAxis::Y, -4.5).unwrap(),
            ))
            .unwrap();
        record
            .apply(&GuideEdit::SetGrids(vec![LayoutGrid::columns(
                12, 20.0, 32.0,
            )
            .unwrap()]))
            .unwrap();
        let value = guides_value(Some(&record)).unwrap();
        assert_eq!(parse_guides(&value, sid(1)).unwrap(), record);
        assert!(guides_value(Some(&NodeGuides::new(sid(1)))).is_none());
        let reordered =
            YamlValue::Sequence(value.as_sequence().unwrap().iter().rev().cloned().collect());
        assert!(parse_guides(&reordered, sid(1)).is_err());
        let loose = YamlValue::Sequence(vec![line(format!("guide y -4.50px {}", sid(100)))]);
        assert!(parse_guides(&loose, sid(1)).is_err());
    }

    #[test]
    fn variables_and_variants_round_trip_readably() {
        let model = sample_model(sid(9));
        let fields_ = variant_fields(Some(&model)).unwrap();
        assert_eq!(fields_.len(), 2);
        let view = pairs(fields_.clone());
        assert_eq!(view_version(Some(&model)), "5");
        assert_eq!(
            parse_variant_fields(&view, sid(9), "5").unwrap(),
            Some(model.clone())
        );
        // 사람이 읽는 문장입니다. override는 hex가 아니라 속성 patch 줄입니다(ADR-0161 결정 6).
        let written = crate::yaml::write_canonical(&view);
        assert!(written.contains("enum(3329) 0"), "{written}");
        assert!(written.contains("any"), "{written}");
        assert!(written.contains("boolean?"), "{written}");
        assert!(
            written.contains(&format!("\"{} 0x0110 = true\"", sid(1))),
            "{written}"
        );
        assert!(!written.contains("overrides"), "{written}");
        assert_eq!(
            parse_variant_fields(&pairs(Vec::new()), sid(9), "4").unwrap(),
            None
        );
        // 표기와 버전이 맞지 않으면 거부합니다.
        assert!(parse_variant_fields(&view, sid(9), "4").is_err());
        for (text_, value) in [
            ("null", VariableValue::ExplicitNull),
            (
                "boolean true",
                VariableValue::Value(TypedValue::Boolean(true)),
            ),
            (
                "enum(7) 3",
                VariableValue::Value(TypedValue::Enum(EnumValue::new(7, 3))),
            ),
            (
                "resource(00000000-000a-700d-8000-00000000000a)",
                VariableValue::Value(TypedValue::ResourceRef(
                    stellar_core_types::typed_value::ResourceRef::new(sid(10)),
                )),
            ),
        ] {
            assert_eq!(parse_value_text(text_).unwrap(), value);
            assert_eq!(value_text(&value).unwrap(), text_);
        }
    }

    /// schema 4 파일의 옛 표기(`overrides` hex, 값 문장으로 쓸 수 없던 변수의 `bytes` hex)는 계속 읽고, 다시 쓰면
    /// 사람이 읽는 목록입니다. 구조 patch(추가·삭제·이동·교체)·slot 변경·그라디언트 변수도 hex 없이 왕복합니다.
    #[test]
    fn every_override_kind_is_readable_and_old_hex_still_reads() {
        use stellar_core_types::color::{Color, ColorSpace};
        use stellar_core_types::gradient::{Gradient, GradientStop};
        use stellar_core_types::order_key::OrderKey;
        use stellar_document::frame::FramePayload;
        use stellar_document::records::NodePayload;
        use stellar_document::view_variables::{variable_bytes, variant_bytes};

        let red = Color::new(ColorSpace::Srgb, 1.0, 0.0, 0.0, 1.0).unwrap();
        let gradient =
            TypedValue::Gradient(Gradient::new(vec![
                GradientStop::new(sid(70), 0.0, red).unwrap()
            ]));
        let fill = ViewVariable::new(
            ViewVariableId::new(sid(210)),
            "fill".into(),
            TypeSpec::required(ExpressionType::Gradient),
            VariableValue::Value(gradient.clone()),
            [],
        )
        .unwrap();
        let frame_node = |id: u64| VariantNode {
            id: sid(id),
            kind: NodeKind::Frame,
            visible: true,
            locked: false,
            display_name: "새 Frame".into(),
            payload: encode_payload(&NodePayload::Frame(FramePayload::default())),
        };
        let mut overrides = VariantOverrideSet::new();
        overrides.set_property(
            stellar_core_types::property::PropertyPath::with_keys(
                sid(1),
                vec![stellar_core_types::property::PropertyKey(0x0104)],
            ),
            TypedValue::Color(red),
        );
        overrides.set_structure(
            sid(40),
            StructurePatch::Add {
                node: frame_node(40),
                parent: sid(1),
                order_key: OrderKey::from_bytes(vec![0x80]).unwrap(),
            },
        );
        overrides.set_structure(sid(41), StructurePatch::Delete);
        overrides.set_structure(
            sid(42),
            StructurePatch::Move {
                parent: sid(1),
                order_key: OrderKey::from_bytes(vec![0x40]).unwrap(),
            },
        );
        overrides.set_structure(
            sid(43),
            StructurePatch::Replace {
                node: frame_node(44),
            },
        );
        overrides.set_structure(
            sid(45),
            StructurePatch::Add {
                node: VariantNode {
                    payload: vec![0xff],
                    ..frame_node(45)
                },
                parent: sid(1),
                order_key: OrderKey::from_bytes(vec![0xc0]).unwrap(),
            },
        );
        overrides.set_slot(
            sid(50),
            ComponentSlotId::new(sid(51)),
            SlotChange::Set(SlotOverride::new(vec![sid(52), sid(53)]).unwrap()),
        );
        overrides.set_slot(sid(50), ComponentSlotId::new(sid(54)), SlotChange::Reset);
        let gradient_variant = ViewVariant::new(
            ViewVariantId::new(sid(310)),
            VariantCondition::new().equals(
                ViewVariableId::new(sid(210)),
                VariableValue::Value(gradient),
            ),
            overrides.clone(),
        );
        let mut model = sample_model(sid(9));
        ViewVariantCommand::CreateVariable(fill.clone())
            .apply(&mut model)
            .unwrap();
        ViewVariantCommand::CreateVariant(gradient_variant.clone())
            .apply(&mut model)
            .unwrap();
        let view = pairs(variant_fields(Some(&model)).unwrap());
        let written = crate::yaml::write_canonical(&view);
        for expected in [
            "delete",
            " move ",
            "add: ",
            "replace: ",
            "payload_bytes: ff",
            " = 00000000-0034-",
            " reset",
            "gradient(#ff0000 0 ",
            "background-color: transparent",
        ] {
            assert!(written.contains(expected), "{expected}\n{written}");
        }
        assert_eq!(
            parse_variant_fields(&view, sid(9), "5").unwrap(),
            Some(model.clone())
        );
        let reparsed = crate::yaml::load_restricted(&written).unwrap();
        assert_eq!(
            crate::yaml::write_canonical(&pairs(
                variant_fields(
                    parse_variant_fields(&reparsed, sid(9), "5")
                        .unwrap()
                        .as_ref()
                )
                .unwrap()
            )),
            written,
            "같은 의미는 같은 bytes"
        );

        // ADR-0161 이전 표기: Variant override는 `overrides` hex, 그라디언트 변수·조건은 항목 전체 `bytes` hex.
        let old_variable = pairs(vec![
            ("id", line(css::id(sid(210)))),
            ("bytes", line(css::hex(&variable_bytes(&fill)))),
        ]);
        let old_variant = pairs(vec![
            ("id", line(css::id(sid(310)))),
            ("bytes", line(css::hex(&variant_bytes(&gradient_variant)))),
        ]);
        let sample = sample_model(sid(9));
        let compact = sample.variants().next().unwrap();
        let old_compact = pairs(vec![
            ("id", line(css::id(compact.id.stable_id()))),
            (
                "when",
                YamlValue::Sequence(
                    compact
                        .condition
                        .terms()
                        .map(|(v, t)| line(term_text(v, t).unwrap()))
                        .collect(),
                ),
            ),
            ("overrides", line(css::hex(&compact.overrides.encode()))),
        ]);
        let mut variables: Vec<YamlValue> = sample
            .variables()
            .iter()
            .map(|v| variable_value(v).unwrap())
            .collect();
        variables.push(old_variable);
        let old_view = pairs(vec![
            ("variables", YamlValue::Sequence(variables)),
            (
                "variants",
                YamlValue::Sequence(vec![old_compact, old_variant]),
            ),
        ]);
        assert_eq!(
            parse_variant_fields(&old_view, sid(9), "4").unwrap(),
            Some(model)
        );
        assert!(parse_variant_fields(&old_view, sid(9), "5").is_err());
    }

    /// 속성 patch 경로 끝 문자열 key에 ` = `가 있어도 줄을 경로 문법으로 나누어 왕복합니다(다중 파일 View 목록과 단일
    /// View 원본). 예전에는 첫 ` = `에서 줄을 나눠 단일 View 원본을 쓴 뒤 다시 열 수 없었습니다.
    #[test]
    fn property_patch_key_segment_may_contain_the_separator() {
        use super::super::super::text_codec::{decode, encode};
        use super::super::tests::{golden_model, sid as gsid};
        let mut overrides = VariantOverrideSet::new();
        overrides.set_property(
            PropertyPath::with_keys(gsid(10), vec![PropertyKey(0x0104)]).with_key_segment("a = b"),
            TypedValue::Boolean(true),
        );
        let mut model = ViewVariantModel::new(gsid(3));
        ViewVariantCommand::CreateVariant(ViewVariant::new(
            ViewVariantId::new(sid(320)),
            VariantCondition::new(),
            overrides,
        ))
        .apply(&mut model)
        .unwrap();
        let written = crate::yaml::write_canonical(&pairs(variant_fields(Some(&model)).unwrap()));
        assert!(written.contains("[\\\"a = b\\\"] = true"), "{written}");
        let reread = crate::yaml::load_restricted(&written).unwrap();
        assert_eq!(
            parse_variant_fields(&reread, gsid(3), "5").unwrap(),
            Some(model.clone())
        );
        let mut document = golden_model();
        document.set_view_variants(model).unwrap();
        let text_ = encode(&document).unwrap();
        assert_eq!(
            decode(&text_).unwrap().to_records().unwrap(),
            document.to_records().unwrap()
        );
    }

    fn with_guides_and_variants(
        mut model: stellar_document::model::DocumentModel,
        frame: StableId,
        view: StableId,
    ) -> stellar_document::model::DocumentModel {
        let mut record = NodeGuides::new(frame);
        for (n, axis, position) in [(100, GuideAxis::X, 120.0), (101, GuideAxis::Y, 64.25)] {
            record
                .apply(&GuideEdit::Add(
                    RulerGuide::new(sid(n), axis, position).unwrap(),
                ))
                .unwrap();
        }
        record
            .apply(&GuideEdit::SetGrids(vec![LayoutGrid::columns(
                12, 20.0, 32.0,
            )
            .unwrap()]))
            .unwrap();
        model.set_node_guides(record).unwrap();
        model.set_view_variants(sample_model(view)).unwrap();
        model
    }

    #[test]
    fn single_view_source_carries_guides_and_view_variants() {
        // 검증 기준(XII.10.19·XII.10.20·XVI.11.1): 단일 View 원본 쓰기 → 읽기 왕복이 가이드·그리드·View 변수를 보존합니다.
        use super::super::super::text_codec::{decode, encode};
        use super::super::tests::{golden_model, sid as gsid};
        let plain = encode(&golden_model()).unwrap();
        let model = with_guides_and_variants(golden_model(), gsid(10), gsid(3));
        let text_ = encode(&model).unwrap();
        assert!(text_.contains("guides:"), "{text_}");
        assert!(text_.contains("grid columns 12 auto gap 20px margin 32px stretch"));
        assert!(text_.contains("variables:"));
        let decoded = decode(&text_).unwrap();
        assert_eq!(decoded.to_records().unwrap(), model.to_records().unwrap());
        assert_eq!(encode(&decoded).unwrap(), text_);
        // 가이드·View 변수가 없는 문서의 원본은 그대로입니다.
        assert!(!plain.contains("guides:") && !plain.contains("variables:"));
    }

    #[test]
    fn project_source_and_chunk_cache_carry_guides_and_view_variants() {
        // 검증 기준(ADR-0126): 다중 파일 원본과 chunk cache 양쪽 왕복.
        use crate::document_io::load::{load_document, MemoryChunks};
        use crate::document_io::serialize::serialize_document;
        use crate::document_io::source_v4::project::{decode, encode, TextProject};
        use stellar_document::component::definition::ComponentLibrary;
        use stellar_document::context::fixtures::{sid as fsid, SceneBuilder};

        let build = || {
            SceneBuilder::new(fsid(1), fsid(2), fsid(3), fsid(10))
                .frame(fsid(11), fsid(10))
                .build()
        };
        let plain = TextProject {
            document: build(),
            components: ComponentLibrary::new(),
            token_sets: Vec::new(),
            images: Default::default(),
        };
        let plain_files = encode(&plain).unwrap().files;
        let plain_chunks = serialize_document(&plain.document).unwrap();
        let project = TextProject {
            document: with_guides_and_variants(build(), fsid(11), fsid(3)),
            components: ComponentLibrary::new(),
            token_sets: Vec::new(),
            images: Default::default(),
        };
        let files = encode(&project).unwrap().files;
        assert_eq!(
            files.keys().collect::<Vec<_>>(),
            plain_files.keys().collect::<Vec<_>>()
        );
        let decoded = decode(&files).unwrap();
        assert_eq!(
            decoded.semantic_key().unwrap(),
            project.semantic_key().unwrap()
        );
        assert_eq!(
            decoded.document.node_guides(fsid(11)),
            project.document.node_guides(fsid(11))
        );

        let serialized = serialize_document(&project.document).unwrap();
        // manifest·ViewTree는 그대로이고 View root subtree chunk만 확장 절만큼 늘어납니다.
        assert_eq!(serialized.manifest.payload, plain_chunks.manifest.payload);
        let mut chunks = MemoryChunks::new();
        chunks.insert_document(&serialized);
        let loaded = load_document(&serialized.manifest.payload, &mut chunks).unwrap();
        assert_eq!(
            loaded.model.to_records().unwrap(),
            project.document.to_records().unwrap()
        );
    }
}
