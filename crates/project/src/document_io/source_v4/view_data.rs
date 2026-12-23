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
