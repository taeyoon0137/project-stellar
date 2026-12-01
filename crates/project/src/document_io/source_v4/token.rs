//! token set 원본 v4(`design/tokens/<slug>.stellar.yaml`, ADR-0077 결정 1·3, ADR-0131 결정 2).
//!
//! token 모델(`stellar-bindings`의 `TokenSet`)은 crate 정책상 project가 의존할 수 없는 crate에 있습니다. 그래서
//! 이 모듈은 파일 의미를 core 값으로만 정의합니다. token 하나는 둘 중 하나입니다.
//!
//! - 리터럴 token([`TokenSource`]): id·이름·기본 표현식 node id·리터럴 값. 값 타입은 리터럴에서 정해집니다.
//! - 계산 token([`ComputedTokenSource`]): id·이름·선언 타입·기본 표현식 AST. 리터럴 하나로 쓸 수 없는 기본
//!   표현식(다른 token 참조·연산·함수)을 담습니다. 파일에는 `value_type`, root node id(`expression`), 식 문장(`formula`,
//!   ADR-0161)으로 씁니다. 리터럴 하나로 쓸 수 있는 식은 리터럴 token으로만 씁니다(같은 의미의 표기는 하나).
//!
//! 계산 token이 있는 파일은 schema `"5"`, 없으면 `"4"`입니다(ADR-0161 결정 4). `"4"` 파일의 옛 계산 token 표기
//! (`value_type`·`ast` canonical AST bytes hex)도 계속 읽습니다.
//!
//! 두 종류는 파일의 `tokens` 목록 하나에 id 오름차순으로 섞여 있고 이름은 set 안에서 유일합니다. 표현식 type 검사와
//! `TokenSet`과의 변환은 참조 타입을 아는 bindings 계층이 합니다.

use std::collections::BTreeSet;

use stellar_core_types::ids::StableId;
use stellar_core_types::typed_value::TypedValue;
use stellar_document::expressions::ast::{ExprNode, ExpressionAst, Literal, NodePayload};
use stellar_document::expressions::types::TypeSpec;

use super::super::text_codec::{field, fields, mapping, scalar, text};
use super::super::text_source::TextSourceError;
use super::context::{ast_expression, parse_type, type_name, Notation};
use super::css::{self, invalid, unsupported};
use super::formula::{formula, parse_formula};
use super::node::{parse_typed_value, typed_value};
use super::{FORMULA_VERSION, VERSION};
use crate::yaml::{load_restricted, write_canonical_checked, YamlValue};

/// token set 파일 형식 이름.
pub const TOKENS_FORMAT: &str = "stellar-tokens";

/// 리터럴 기본값을 가진 token 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct TokenSource {
    /// token StableId(`TokenRef`).
    pub id: StableId,
    /// set 안에서 유일한 표시 이름.
    pub name: String,
    /// 기본 표현식 root(리터럴) node id.
    pub expression: StableId,
    /// 기본값.
    pub value: TypedValue,
}

/// 리터럴 하나로 쓸 수 없는 기본 표현식을 가진 token 하나(ADR-0131 결정 2).
#[derive(Debug, Clone, PartialEq)]
pub struct ComputedTokenSource {
    /// token StableId(`TokenRef`).
    pub id: StableId,
    /// set 안에서 유일한 표시 이름.
    pub name: String,
    /// 선언 타입.
    pub value_type: TypeSpec,
    /// 기본 표현식.
    pub default: ExpressionAst,
}

/// token set 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct TokenSetSource {
    /// set StableId.
    pub id: StableId,
    /// 파일 이름 slug의 바탕이 되는 표시 이름.
    pub name: String,
    /// 리터럴 token 목록(id 오름차순).
    pub tokens: Vec<TokenSource>,
    /// 계산 token 목록(id 오름차순). 리터럴 token과 id·이름이 겹치지 않습니다.
    pub computed: Vec<ComputedTokenSource>,
}

/// 식이 리터럴 token으로 쓸 수 있는 리터럴 하나인지.
fn is_literal_token(ast: &ExpressionAst) -> bool {
    ast.len() == 1
        && matches!(
            ast.node(ast.root()).map(ExprNode::payload),
            Some(NodePayload::Literal(Literal::Value(value))) if typed_value(value).is_ok()
        )
}

impl TokenSetSource {
    /// set이 담은 모든 token id(리터럴·계산, 오름차순).
    pub fn token_ids(&self) -> Vec<StableId> {
        let mut ids: Vec<StableId> = self
            .tokens
            .iter()
            .map(|token| token.id)
            .chain(self.computed.iter().map(|token| token.id))
            .collect();
        ids.sort();
        ids
    }

    fn validate(&self) -> Result<(), TextSourceError> {
        let literal: Vec<StableId> = self.tokens.iter().map(|t| t.id).collect();
        let computed: Vec<StableId> = self.computed.iter().map(|t| t.id).collect();
        for list in [&literal, &computed] {
            if list.windows(2).any(|w| w[0] >= w[1]) {
                return Err(invalid("token은 id 오름차순, 중복 없이 씁니다"));
            }
        }
        if self.token_ids().windows(2).any(|w| w[0] == w[1]) {
            return Err(invalid("리터럴 token과 계산 token의 id가 겹칩니다"));
        }
        let mut names = BTreeSet::new();
        let all_names = self
            .tokens
            .iter()
            .map(|t| t.name.as_str())
            .chain(self.computed.iter().map(|t| t.name.as_str()));
        for name in all_names {
            if name.is_empty() || name.trim() != name {
                return Err(invalid("token 이름은 비지 않고 앞뒤 공백이 없어야 합니다"));
            }
            if !names.insert(name) {
                return Err(invalid(format!("set 안에서 중복된 token 이름 {name}")));
            }
        }
        if let Some(token) = self
            .computed
            .iter()
            .find(|token| is_literal_token(&token.default))
        {
            return Err(invalid(format!(
                "리터럴 하나인 기본 표현식은 리터럴 token으로 씁니다: {}",
                token.name
            )));
        }
        Ok(())
    }
}

/// token set을 canonical 텍스트로 씁니다. 다시 읽은 set이 같을 때만 씁니다(손실 저장 없음).
pub fn encode(set: &TokenSetSource) -> Result<String, TextSourceError> {
    set.validate()?;
    let mut items: Vec<(StableId, YamlValue)> = set
        .tokens
        .iter()
        .map(|token| {
            let (kind, value) = typed_value(&token.value)?;
            Ok((
                token.id,
                mapping([
                    ("id", scalar(css::id(token.id))),
                    ("name", scalar(&token.name)),
                    ("expression", scalar(css::id(token.expression))),
                    ("type", scalar(kind)),
                    ("value", scalar(value)),
                ]),
            ))
        })
        .collect::<Result<Vec<_>, TextSourceError>>()?;
    for token in &set.computed {
        items.push((
            token.id,
            mapping([
                ("id", scalar(css::id(token.id))),
                ("name", scalar(&token.name)),
                ("value_type", scalar(type_name(token.value_type))),
                (
                    "expression",
                    scalar(css::id(token.default.root().stable_id())),
                ),
                ("formula", scalar(formula(&token.default)?)),
            ]),
        ));
    }
    items.sort_by_key(|(id, _)| *id);
    let tokens: Vec<YamlValue> = items.into_iter().map(|(_, item)| item).collect();
    let version = if set.computed.is_empty() {
        VERSION
    } else {
        FORMULA_VERSION
    };
    let value = mapping([
        ("format", scalar(TOKENS_FORMAT)),
        ("schema_version", scalar(version)),
        (
            "set",
            mapping([("id", scalar(css::id(set.id))), ("name", scalar(&set.name))]),
        ),
        ("tokens", YamlValue::Sequence(tokens)),
    ]);
    let out = write_canonical_checked(&value).map_err(invalid)?;
    if decode(&out)? != *set {
        return Err(unsupported(
            "token set 원본으로 정확히 복원할 수 없는 의미가 있습니다",
        ));
    }
    Ok(out)
}

/// token set 텍스트를 읽습니다.
pub fn decode(source: &str) -> Result<TokenSetSource, TextSourceError> {
    let value = load_restricted(source).map_err(invalid)?;
    fields(&value, &["format", "schema_version", "set", "tokens"])?;
    if text(field(&value, "format")?)? != TOKENS_FORMAT {
        return Err(unsupported("token set 형식"));
    }
    let version = text(field(&value, "schema_version")?)?;
    if version != VERSION && version != FORMULA_VERSION {
        return Err(unsupported("token set 버전"));
    }
    let set = field(&value, "set")?;
    fields(set, &["id", "name"])?;
    let mut tokens = Vec::new();
    let mut computed = Vec::new();
    let mut notation = Notation::default();
    let mut last = None;
    for item in field(&value, "tokens")?
        .as_sequence()
        .ok_or_else(|| invalid("tokens는 sequence여야 합니다"))?
    {
        let get = |key| text(field(item, key)?);
        let id = css::parse_id(get("id")?)?;
        if last.is_some_and(|prev| prev >= id) {
            return Err(invalid("token은 id 오름차순, 중복 없이 씁니다"));
        }
        last = Some(id);
        if item.get("formula").is_some() {
            notation.formula = true;
            fields(item, &["id", "name", "value_type", "expression", "formula"])?;
            computed.push(ComputedTokenSource {
                id,
                name: get("name")?.to_owned(),
                value_type: parse_type(get("value_type")?)?,
                default: parse_formula(css::parse_id(get("expression")?)?, get("formula")?)?,
            });
        } else if item.get("ast").is_some() {
            notation.hex = true;
            fields(item, &["id", "name", "value_type", "ast"])?;
            let default = ast_expression(get("ast")?)?;
            if css::hex(&default.to_canonical_bytes().map_err(invalid)?) != get("ast")? {
                return Err(invalid("token ast는 canonical bytes hex여야 합니다"));
            }
            computed.push(ComputedTokenSource {
                id,
                name: get("name")?.to_owned(),
                value_type: parse_type(get("value_type")?)?,
                default,
            });
        } else {
            fields(item, &["id", "name", "expression", "type", "value"])?;
            tokens.push(TokenSource {
                id,
                name: get("name")?.to_owned(),
                expression: css::parse_id(get("expression")?)?,
                value: parse_typed_value(get("type")?, get("value")?)?,
            });
        }
    }
    let set = TokenSetSource {
        id: css::parse_id(text(field(set, "id")?)?)?,
        name: text(field(set, "name")?)?.to_owned(),
        tokens,
        computed,
    };
    set.validate()?;
    notation.check(version, "token set")?;
    Ok(set)
}

#[cfg(test)]
mod tests {
    use super::*;
    use stellar_core_types::color::{Color, ColorSpace};
    use stellar_core_types::value::Length;
    use stellar_document::expressions::ast::{ExprNodeId, ReferenceTarget};
    use stellar_document::expressions::types::ExpressionType;

    fn sid(n: u64) -> StableId {
        StableId::new_v7(n, 0, n)
    }

    #[test]
    fn literal_token_sets_round_trip_and_duplicates_are_rejected() {
        let set = TokenSetSource {
            id: sid(1),
            name: "Brand".into(),
            tokens: vec![
                TokenSource {
                    id: sid(2),
                    name: "color/primary".into(),
                    expression: sid(12),
                    value: TypedValue::Color(
                        Color::new(ColorSpace::DisplayP3, 0.1, 0.2, 0.9, 1.0).unwrap(),
                    ),
                },
                TokenSource {
                    id: sid(3),
                    name: "space/4".into(),
                    expression: sid(13),
                    value: TypedValue::Length(Length::new(16.0).unwrap()),
                },
            ],
            computed: Vec::new(),
        };
        let text = encode(&set).unwrap();
        assert!(text.contains("    value: \"16px\"\n"), "{text}");
        assert_eq!(decode(&text).unwrap(), set);
        for bad in [
            text.replacen("name: \"space/4\"", "name: \"color/primary\"", 1),
            text.replacen("type: length", "type: gradient", 1),
            text.replacen("format: stellar-tokens", "format: other", 1),
        ] {
            assert_ne!(bad, text);
            assert!(decode(&bad).is_err(), "{bad}");
        }
    }

    fn token_reference(seed: u64, target: StableId) -> ExpressionAst {
        let root = ExprNodeId::new(sid(seed));
        ExpressionAst::new(
            root,
            vec![ExprNode::reference(
                root,
                ReferenceTarget::Token(stellar_core_types::reference::TokenRef::new(target)),
            )],
        )
        .unwrap()
    }

    /// 리터럴 하나로 쓸 수 없는 기본 표현식(다른 token 참조)은 계산 token으로 왕복합니다. 리터럴 하나인 식을 계산
    /// token으로 쓰거나, 리터럴 token과 id·이름이 겹치면 거부합니다(ADR-0131 결정 2).
    #[test]
    fn computed_tokens_round_trip_next_to_literal_tokens() {
        let set = TokenSetSource {
            id: sid(1),
            name: "Brand".into(),
            tokens: vec![TokenSource {
                id: sid(2),
                name: "space/4".into(),
                expression: sid(12),
                value: TypedValue::Length(Length::new(16.0).unwrap()),
            }],
            computed: vec![ComputedTokenSource {
                id: sid(3),
                name: "space/gutter".into(),
                value_type: TypeSpec::required(ExpressionType::Length),
                default: token_reference(13, sid(2)),
            }],
        };
        let text = encode(&set).unwrap();
        assert!(text.contains("value_type: length"), "{text}");
        // 계산 token의 식은 사람이 읽는 식 문장입니다(ADR-0161). hex 줄은 없습니다.
        assert!(text.contains("schema_version: \"5\""), "{text}");
        assert!(
            text.contains(&format!("formula: \"{{token {}}}\"", sid(2))),
            "{text}"
        );
        assert!(!text.contains("ast: "), "{text}");
        assert_eq!(decode(&text).unwrap(), set);
        // 옛 schema 4 표기(`value_type`·`ast` hex)도 읽고, 다시 쓰면 식 문장입니다.
        let hex = css::hex(&set.computed[0].default.to_canonical_bytes().unwrap());
        let old = text
            .replacen("schema_version: \"5\"", "schema_version: \"4\"", 1)
            .replacen(
                &format!(
                    "    expression: \"{}\"\n    formula: \"{{token {}}}\"\n",
                    sid(13),
                    sid(2)
                ),
                &format!("    ast: {hex}\n"),
                1,
            );
        assert!(old.contains("ast: "), "{old}");
        assert_eq!(decode(&old).unwrap(), set);
        assert_eq!(encode(&decode(&old).unwrap()).unwrap(), text);
        assert!(
            decode(&old.replacen("schema_version: \"4\"", "schema_version: \"5\"", 1)).is_err()
        );
        assert!(
            decode(&text.replacen("schema_version: \"5\"", "schema_version: \"4\"", 1)).is_err()
        );
        assert_eq!(encode(&decode(&text).unwrap()).unwrap(), text, "같은 bytes");
        assert_eq!(set.token_ids(), vec![sid(2), sid(3)]);

        let mut literal = set.clone();
        literal.computed[0].default = {
            let root = ExprNodeId::new(sid(13));
            ExpressionAst::new(
                root,
                vec![ExprNode::literal(
                    root,
                    TypedValue::Length(Length::new(8.0).unwrap()),
                )],
            )
            .unwrap()
        };
        assert!(
            encode(&literal).is_err(),
            "리터럴 하나는 리터럴 token으로만 씁니다"
        );
        let mut clash = set.clone();
        clash.computed[0].name = "space/4".into();
        assert!(encode(&clash).is_err());
        let mut same_id = set.clone();
        same_id.computed[0].id = sid(2);
        assert!(encode(&same_id).is_err());
        // 모르는 field·잘못된 hex는 거부합니다.
        assert!(decode(&text.replacen("value_type:", "kind:", 1)).is_err());
        assert!(decode(&text.replacen("formula: \"", "formula: \"zz ", 1)).is_err());
    }

    /// 검증 기준(ADR-0161 개정): 식 문장 한 줄이 아무리 길어도 token 파일 읽기는 stack을 넘치지 않고 오류입니다. 예전에는
    /// 왼쪽 결합 연산 줄(`1px + 1px + …`) 3,000항이 2 MiB thread에서 process를 멈췄습니다. 64항(깊이 상한)은 읽힙니다.
    #[test]
    fn long_formula_lines_are_errors_not_stack_overflows() {
        let file = |terms: usize| {
            let mut formula = "1px".to_owned();
            for _ in 1..terms {
                formula.push_str(" + 1px");
            }
            format!(
                "format: stellar-tokens\nschema_version: \"5\"\nset:\n  id: \"{}\"\n  name: Brand\ntokens:\n  -\n    id: \"{}\"\n    name: \"space/sum\"\n    value_type: length\n    expression: \"{}\"\n    formula: \"{formula}\"\n",
                sid(1),
                sid(2),
                sid(3)
            )
        };
        let read = |source: String| {
            std::thread::Builder::new()
                .stack_size(512 * 1024)
                .spawn(move || decode(&source).map(|set| set.computed.len()))
                .unwrap()
                .join()
                .unwrap()
        };
        assert_eq!(
            read(file(stellar_document::expressions::text::MAX_DEPTH)).unwrap(),
            1
        );
        for terms in [
            stellar_document::expressions::text::MAX_DEPTH + 1,
            3_000,
            100_000,
        ] {
            assert!(read(file(terms)).is_err(), "{terms}");
        }
    }

    /// 검증 기준(ADR-0161 Security): 손으로 고친 token 파일의 식 문장에 닫히지 않은 `null(enum(`가 있어도 읽기는 panic하지
    /// 않고 오류입니다. 예전에는 범위 밖을 잘라 process가 멈췄습니다.
    #[test]
    fn unclosed_null_type_in_formula_is_an_error() {
        let file = |formula: &str| {
            format!(
                "format: stellar-tokens\nschema_version: \"5\"\nset:\n  id: \"{}\"\n  name: Brand\ntokens:\n  -\n    id: \"{}\"\n    name: \"space/sum\"\n    value_type: length\n    expression: \"{}\"\n    formula: \"{formula}\"\n",
                sid(1),
                sid(2),
                sid(3)
            )
        };
        assert_eq!(decode(&file("1px + 2px")).unwrap().computed.len(), 1);
        for formula in ["1px + null(enum(", "null(enum(3", "1px + null(length"] {
            let error = decode(&file(formula)).unwrap_err();
            assert!(
                error.to_string().contains("괄호가 닫히지 않았습니다"),
                "{formula}: {error}"
            );
        }
    }
}
