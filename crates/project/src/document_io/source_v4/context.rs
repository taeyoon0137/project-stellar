//! Component Context 원본 v4(`design/context.stellar.yaml`, XXX.7·ADR-0099 결정 2).
//!
//! 문서 하나의 `ContextSet`(key·provision·requirement·Slot 공개 목록)을 한 파일에 씁니다. Context가 비어 있으면 파일을
//! 쓰지 않습니다. 목록은 모두 StableId 순입니다. expression은 root가 리터럴 하나이고 그 값을 token 원본과 같은 리터럴
//! 문법으로 쓸 수 있으면 `expression`(root node id)·`type`·`value`로, 그 밖이면 `expression`(root node id)·`formula`
//! (식 문장, ADR-0161)로 씁니다. 손실 저장은 없습니다.
//!
//! **schema version**(ADR-0161 결정 4): 식 문장이 하나라도 있으면 `"5"`, 없으면 `"4"`입니다. `"4"` 파일은 식 문장 대신
//! 옛 표기 `ast`(canonical AST bytes hex)를 쓰고, 읽기는 그 표기도 계속 받습니다. `"5"` 파일에는 `ast`가 없습니다.

use stellar_core_types::ids::StableId;
use stellar_document::context::key::{ContextKey, ContextScope};
use stellar_document::context::provision::{ContextOwner, ContextProvision};
use stellar_document::context::set::ContextSet;
use stellar_document::expressions::ast::{
    ExprNode, ExprNodeId, ExpressionAst, Literal, NodePayload,
};
use stellar_document::expressions::types::TypeSpec;

use super::super::text_codec::{field, fields, mapping, scalar, text};

fn map_vec(entries: Vec<(&str, YamlValue)>) -> YamlValue {
    YamlValue::Mapping(entries.into_iter().map(|(k, v)| (scalar(k), v)).collect())
}
use super::super::text_source::TextSourceError;
use super::css::{self, invalid, unsupported};
use super::formula::{formula, parse_formula};
use super::node::{parse_typed_value, typed_value};
use super::{FORMULA_VERSION, VERSION};
use crate::yaml::{load_restricted, write_canonical_checked, YamlValue};

/// Context 파일 경로(`design/` 기준).
pub const CONTEXT_PATH: &str = "context.stellar.yaml";
/// 파일 형식 이름.
pub const CONTEXT_FORMAT: &str = "stellar-context";
/// Context 파일 최상위에 허용하는 키. 읽기 검사와 오류 위치 찾기(ADR-0149 결정 5)가 같은 목록을 씁니다.
pub(crate) const FILE_KEYS: [&str; 6] = [
    "format",
    "schema_version",
    "keys",
    "provisions",
    "requirements",
    "slots",
];

/// 값 타입 이름([`parse_type`]의 역, CLI·MCP 조회 출력 공용). 문법은 expressions crate의
/// [`TypeSpec::source_name`]입니다(식 문장의 `null(<타입>)`과 같은 이름).
pub fn type_name(spec: TypeSpec) -> String {
    spec.source_name()
}

/// 값 타입 이름(`number`, `color?`, `enum(3)` …)을 읽습니다. 원본 `type` 필드 문법이며 CLI·MCP Context 편집 입력도 이
/// 함수를 씁니다(ADR-0114 결정 3).
pub fn parse_type(name: &str) -> Result<TypeSpec, TextSourceError> {
    TypeSpec::from_source_name(name).ok_or_else(|| invalid(format!("모르는 값 타입 {name}")))
}

/// scope 문장([`parse_scope`]의 역).
pub fn scope_text(scope: ContextScope) -> String {
    match scope {
        ContextScope::Project => "project".to_owned(),
        ContextScope::Library(id) => format!("library {}", css::id(id)),
        ContextScope::Document(id) => format!("document {}", css::id(id)),
    }
}

/// scope 문장(`project`, `library <id>`, `document <id>`)을 읽습니다(원본 문법, CLI·MCP 입력 공용).
pub fn parse_scope(value: &str) -> Result<ContextScope, TextSourceError> {
    if value == "project" {
        return Ok(ContextScope::Project);
    }
    match value.split_once(' ') {
        Some(("library", id)) => Ok(ContextScope::Library(css::parse_id(id)?)),
        Some(("document", id)) => Ok(ContextScope::Document(css::parse_id(id)?)),
        _ => Err(invalid(format!("모르는 Context scope {value}"))),
    }
}

/// provision owner 문장([`parse_owner`]의 역).
pub fn owner_text(owner: ContextOwner) -> String {
    match owner {
        ContextOwner::View(id) => format!("view {}", css::id(id)),
        ContextOwner::Component(id) => format!("component {}", css::id(id)),
    }
}

/// provision owner 문장(`view <id>`, `component <id>`)을 읽습니다(원본 문법, CLI·MCP 입력 공용).
pub fn parse_owner(value: &str) -> Result<ContextOwner, TextSourceError> {
    match value.split_once(' ') {
        Some(("view", id)) => Ok(ContextOwner::View(css::parse_id(id)?)),
        Some(("component", id)) => Ok(ContextOwner::Component(css::parse_id(id)?)),
        _ => Err(invalid(format!("모르는 provision owner {value}"))),
    }
}

/// 식이 리터럴 형식(`expression`·`type`·`value`)으로 쓰이는지.
pub(crate) fn is_literal_form(ast: &ExpressionAst) -> bool {
    ast.len() == 1
        && matches!(
            ast.node(ast.root()).map(ExprNode::payload),
            Some(NodePayload::Literal(Literal::Value(value))) if typed_value(value).is_ok()
        )
}

/// expression 필드: 리터럴 형식 또는 식 문장 형식(`expression`·`formula`).
pub(crate) fn expression_fields(
    ast: &ExpressionAst,
) -> Result<Vec<(&'static str, YamlValue)>, TextSourceError> {
    let root = ("expression", scalar(css::id(ast.root().stable_id())));
    if ast.len() == 1 {
        if let Some(NodePayload::Literal(Literal::Value(value))) =
            ast.node(ast.root()).map(ExprNode::payload)
        {
            if let Ok((kind, text)) = typed_value(value) {
                return Ok(vec![root, ("type", scalar(kind)), ("value", scalar(text))]);
            }
        }
    }
    Ok(vec![root, ("formula", scalar(formula(ast)?))])
}

/// 리터럴 하나의 expression: root id `root`, 값 종류 `kind`와 리터럴 `value`(token 원본과 같은 리터럴 문법).
pub fn literal_expression(
    root: StableId,
    kind: &str,
    value: &str,
) -> Result<ExpressionAst, TextSourceError> {
    let root = ExprNodeId::new(root);
    let value = parse_typed_value(kind, value)?;
    ExpressionAst::new(root, vec![ExprNode::literal(root, value)]).map_err(invalid)
}

/// 값 하나의 리터럴 문장 `<타입> <리터럴>`(텍스트 원본 리터럴 문법). 리터럴로 쓰지 않는 타입이면 `None`입니다.
pub fn value_text(value: &stellar_core_types::typed_value::TypedValue) -> Option<String> {
    typed_value(value)
        .ok()
        .map(|(kind, text)| format!("{kind} {text}"))
}

/// 식의 입력 문장(CLI·MCP Context 편집 입력 문법, ADR-0114 결정 3): 리터럴 하나면 `<타입> <리터럴>`, key 읽기 하나면
/// `context <key>`, 그 밖이면 `ast <hex>`.
pub fn expression_text(ast: &ExpressionAst) -> String {
    if ast.len() == 1 {
        match ast.node(ast.root()).map(ExprNode::payload) {
            Some(NodePayload::Literal(Literal::Value(value))) => {
                if let Some(text) = value_text(value) {
                    return text;
                }
            }
            Some(NodePayload::Reference(
                stellar_document::expressions::ast::ReferenceTarget::Context(key),
            )) => return format!("context {}", css::id(*key)),
            _ => {}
        }
    }
    format!(
        "ast {}",
        css::hex(&ast.to_canonical_bytes().unwrap_or_default())
    )
}

/// canonical AST bytes의 hex(원본 `ast` 필드 문법).
pub fn ast_expression(hex: &str) -> Result<ExpressionAst, TextSourceError> {
    let bytes = css::parse_hex(hex)?;
    ExpressionAst::from_canonical_bytes(&bytes).map_err(invalid)
}

/// 식 표기 종류(파일 schema version 검사용).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Notation {
    /// 옛 `ast` hex 표기가 있음(`"4"` 전용).
    pub(crate) hex: bool,
    /// 식 문장이 있음(`"5"` 전용).
    pub(crate) formula: bool,
}

impl Notation {
    /// 파일 schema version이 표기와 맞는지 확인합니다. `"4"`는 식 문장을 쓰지 않고, `"5"`는 `ast` hex를 쓰지 않으며
    /// 식 문장이 하나 이상 있습니다(같은 의미의 표기는 하나).
    pub(crate) fn check(self, version: &str, what: &str) -> Result<(), TextSourceError> {
        match version {
            VERSION if self.formula => Err(invalid(format!(
                "{what}: 식 문장(formula)은 schema_version \"{FORMULA_VERSION}\" 파일에만 씁니다"
            ))),
            VERSION => Ok(()),
            FORMULA_VERSION if self.hex => Err(invalid(format!(
                "{what}: schema_version \"{FORMULA_VERSION}\" 파일은 ast hex 대신 식 문장을 씁니다"
            ))),
            FORMULA_VERSION if !self.formula => Err(invalid(format!(
                "{what}: 식 문장이 없는 파일은 schema_version \"{VERSION}\"입니다"
            ))),
            FORMULA_VERSION => Ok(()),
            _ => Err(unsupported(format!("{what} 버전"))),
        }
    }

    fn see(&mut self, item: &YamlValue) {
        self.hex |= field(item, "ast").is_ok();
        self.formula |= field(item, "formula").is_ok();
    }
}

/// 식 하나의 표기(리터럴·식 문장·옛 hex)를 읽습니다.
pub(crate) fn parse_expression(item: &YamlValue) -> Result<ExpressionAst, TextSourceError> {
    let present = |key| field(item, key).is_ok();
    if present("ast") {
        return ast_expression(text(field(item, "ast")?)?);
    }
    let root = css::parse_id(text(field(item, "expression")?)?)?;
    if present("formula") {
        let ast = parse_formula(root, text(field(item, "formula")?)?)?;
        if is_literal_form(&ast) {
            return Err(invalid(
                "리터럴 하나인 식은 type·value로 씁니다(formula 아님)",
            ));
        }
        return Ok(ast);
    }
    literal_expression(
        root,
        text(field(item, "type")?)?,
        text(field(item, "value")?)?,
    )
}

pub(crate) fn expression_keys(item: &YamlValue) -> &'static [&'static str] {
    if field(item, "ast").is_ok() {
        &["ast"]
    } else if field(item, "formula").is_ok() {
        &["expression", "formula"]
    } else {
        &["expression", "type", "value"]
    }
}

fn members(entries: impl Iterator<Item = (StableId, Vec<StableId>)>, owner: &str) -> YamlValue {
    YamlValue::Sequence(
        entries
            .map(|(id, keys)| {
                YamlValue::Mapping(vec![
                    (scalar(owner), scalar(css::id(id))),
                    (scalar("keys"), scalar(css::id_list(keys))),
                ])
            })
            .collect(),
    )
}

/// ContextSet을 canonical 텍스트로 씁니다.
pub fn encode(set: &ContextSet) -> Result<String, TextSourceError> {
    let keys = set
        .keys()
        .map(|key| {
            let mut entries = vec![
                ("id", scalar(css::id(key.id()))),
                ("name", scalar(key.name())),
                ("scope", scalar(scope_text(key.scope()))),
                ("value_type", scalar(type_name(key.value_type()))),
            ];
            let default = expression_fields(key.default_expression().ast())?;
            entries.extend(default.into_iter().map(|(k, v)| match k {
                "expression" => ("default_expression", v),
                "type" => ("default_type", v),
                "value" => ("default", v),
                _ => ("default_formula", v),
            }));
            Ok(map_vec(entries))
        })
        .collect::<Result<Vec<_>, TextSourceError>>()?;
    let provisions = set
        .provisions()
        .map(|provision| {
            let mut entries = vec![
                ("id", scalar(css::id(provision.id()))),
                ("owner", scalar(owner_text(provision.owner()))),
                ("provider", scalar(css::id(provision.provider()))),
                ("key", scalar(css::id(provision.key()))),
            ];
            entries.extend(expression_fields(provision.value())?);
            Ok(map_vec(entries))
        })
        .collect::<Result<Vec<_>, TextSourceError>>()?;
    let uses_formula = set
        .keys()
        .any(|key| !is_literal_form(key.default_expression().ast()))
        || set
            .provisions()
            .any(|provision| !is_literal_form(provision.value()));
    let version = if uses_formula {
        FORMULA_VERSION
    } else {
        VERSION
    };
    let value = mapping([
        ("format", scalar(CONTEXT_FORMAT)),
        ("schema_version", scalar(version)),
        ("keys", YamlValue::Sequence(keys)),
        ("provisions", YamlValue::Sequence(provisions)),
        (
            "requirements",
            members(
                set.all_requirements()
                    .map(|(id, keys)| (id, keys.iter().copied().collect())),
                "component",
            ),
        ),
        (
            "slots",
            members(
                set.all_slot_keys()
                    .map(|(id, keys)| (id, keys.iter().copied().collect())),
                "slot",
            ),
        ),
    ]);
    let out = write_canonical_checked(&value).map_err(invalid)?;
    if decode(&out)? != *set {
        return Err(unsupported(
            "Context 원본으로 정확히 복원할 수 없는 의미가 있습니다",
        ));
    }
    Ok(out)
}

fn list<'a>(value: &'a YamlValue, key: &str) -> Result<&'a [YamlValue], TextSourceError> {
    field(value, key)?
        .as_sequence()
        .ok_or_else(|| invalid(format!("{key}는 sequence여야 합니다")))
}

fn rename_default(item: &YamlValue) -> Result<YamlValue, TextSourceError> {
    let entries = item
        .as_mapping()
        .ok_or_else(|| invalid("key 항목은 mapping이어야 합니다"))?
        .iter()
        .filter_map(|(k, v)| {
            let name = k.as_scalar()?;
            let mapped = match name {
                "default_expression" => "expression",
                "default_type" => "type",
                "default" => "value",
                "default_ast" => "ast",
                "default_formula" => "formula",
                _ => return None,
            };
            Some((scalar(mapped), v.clone()))
        })
        .collect();
    Ok(YamlValue::Mapping(entries))
}

/// Context 텍스트를 읽습니다.
pub fn decode(source: &str) -> Result<ContextSet, TextSourceError> {
    let value = load_restricted(source).map_err(invalid)?;
    fields(&value, &FILE_KEYS)?;
    if text(field(&value, "format")?)? != CONTEXT_FORMAT {
        return Err(unsupported("Context 원본 형식"));
    }
    let version = text(field(&value, "schema_version")?)?;
    if version != VERSION && version != FORMULA_VERSION {
        return Err(unsupported("Context 원본 버전"));
    }
    let mut notation = Notation::default();
    let mut set = ContextSet::new();
    let mut last = None;
    for item in list(&value, "keys")? {
        let default = rename_default(item)?;
        notation.see(&default);
        let mut allowed = vec!["id", "name", "scope", "value_type"];
        allowed.extend(match expression_keys(&default) {
            ["ast"] => &["default_ast"][..],
            ["expression", "formula"] => &["default_expression", "default_formula"][..],
            _ => &["default_expression", "default_type", "default"][..],
        });
        fields(item, &allowed)?;
        let get = |key| text(field(item, key)?);
        let id = css::parse_id(get("id")?)?;
        if last.is_some_and(|prev| prev >= id) {
            return Err(invalid("key는 id 오름차순, 중복 없이 씁니다"));
        }
        last = Some(id);
        let key = ContextKey::new(
            id,
            get("name")?,
            parse_scope(get("scope")?)?,
            parse_type(get("value_type")?)?,
            parse_expression(&default)?,
        )
        .map_err(invalid)?;
        set.insert_key(key).map_err(invalid)?;
    }
    let mut last = None;
    for item in list(&value, "provisions")? {
        notation.see(item);
        let mut allowed = vec!["id", "owner", "provider", "key"];
        allowed.extend_from_slice(expression_keys(item));
        fields(item, &allowed)?;
        let get = |key| text(field(item, key)?);
        let id = css::parse_id(get("id")?)?;
        if last.is_some_and(|prev| prev >= id) {
            return Err(invalid("provision은 id 오름차순, 중복 없이 씁니다"));
        }
        last = Some(id);
        let provision = ContextProvision::new(
            id,
            parse_owner(get("owner")?)?,
            css::parse_id(get("provider")?)?,
            css::parse_id(get("key")?)?,
            parse_expression(item)?,
        )
        .map_err(invalid)?;
        set.insert_provision(provision).map_err(invalid)?;
    }
    for (section, owner) in [("requirements", "component"), ("slots", "slot")] {
        let mut last = None;
        for item in list(&value, section)? {
            fields(item, &[owner, "keys"])?;
            let id = css::parse_id(text(field(item, owner)?)?)?;
            if last.is_some_and(|prev| prev >= id) {
                return Err(invalid(format!(
                    "{section}는 id 오름차순, 중복 없이 씁니다"
                )));
            }
            last = Some(id);
            let keys = css::parse_id_list(text(field(item, "keys")?)?)?;
            if keys.is_empty() || keys.windows(2).any(|w| w[0] >= w[1]) {
                return Err(invalid(format!(
                    "{section} key 목록은 비지 않은 오름차순입니다"
                )));
            }
            for key in keys {
                if section == "requirements" {
                    set.add_requirement(id, key);
                } else {
                    set.add_slot_key(id, key);
                }
            }
        }
    }
    notation.check(version, "Context 원본")?;
    Ok(set)
}
