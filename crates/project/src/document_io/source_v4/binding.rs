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

#[cfg(test)]
mod tests {
    use super::*;
    use stellar_core_types::property::{PropertyKey, PropertyPath};
    use stellar_core_types::reference::TokenRef;
    use stellar_core_types::typed_value::TypedValue;
    use stellar_core_types::value::Length;
    use stellar_document::component::definition::ComponentLibrary;
    use stellar_document::context::fixtures::{sid, SceneBuilder};
    use stellar_document::expressions::ast::{
        ExprNode, ExprNodeId, ExpressionAst, ReferenceTarget,
    };
    use stellar_document::expressions::ops::BinaryOp;
    use stellar_document::expressions::text::derived_child_id;
    use stellar_document::expressions::types::{ExpressionType, TypeSpec};
    use stellar_document::model::DocumentModel;

    /// `{token}` × 2 식(유도 id) 하나와 리터럴 식 하나를 가진 두 binding.
    pub(crate) fn sample_bindings(node: StableId) -> Vec<BindingRecord> {
        let root = ExprNodeId::new(sid(700));
        let lhs = derived_child_id(root, stellar_document::expressions::ast::ChildSlot::Lhs);
        let rhs = derived_child_id(root, stellar_document::expressions::ast::ChildSlot::Rhs);
        let doubled = ExpressionAst::new(
            root,
            vec![
                ExprNode::binary(root, BinaryOp::Multiply, lhs, rhs),
                ExprNode::reference(lhs, ReferenceTarget::Token(TokenRef::new(sid(800)))),
                ExprNode::literal(rhs, TypedValue::Number(FiniteF32::new(2.0).unwrap())),
            ],
        )
        .unwrap();
        let literal_root = ExprNodeId::new(sid(701));
        let constant = ExpressionAst::new(
            literal_root,
            vec![ExprNode::literal(
                literal_root,
                TypedValue::Length(Length::new(12.0).unwrap()),
            )],
        )
        .unwrap();
        vec![
            BindingRecord {
                id: sid(600),
                target: PropertyPath::with_keys(node, vec![PropertyKey(0x0108)]),
                value_type: TypeSpec::required(ExpressionType::Length),
                owner: BindingOwner::Node(node),
                source: doubled,
            },
            BindingRecord {
                id: sid(601),
                target: PropertyPath::with_keys(node, vec![PropertyKey(0x0109)]).with_index(0),
                value_type: TypeSpec::optional(ExpressionType::Length),
                owner: BindingOwner::Component(sid(900)),
                source: constant,
            },
        ]
    }

    use stellar_core_types::value::FiniteF32;

    pub(crate) fn model_with_bindings() -> DocumentModel {
        let mut model = SceneBuilder::new(sid(1), sid(2), sid(3), sid(10))
            .frame(sid(11), sid(10))
            .build();
        for binding in sample_bindings(sid(11)) {
            model.set_binding(binding).unwrap();
        }
        model
    }

    /// 검증 기준(ADR-0162, S17): node 속성 Binding이 다중 파일 원본·chunk cache·단일 View 원본에 저장되고 다시 열면
    /// 같은 record입니다. 원본에서는 사람이 읽는 식 문장이고 hex가 아닙니다. Binding이 없는 문서의 파일·chunk bytes는
    /// 그대로입니다.
    #[test]
    fn bindings_round_trip_through_text_source_and_chunk_cache() {
        use crate::document_io::load::{load_document, MemoryChunks};
        use crate::document_io::serialize::serialize_document;
        use crate::document_io::source_v4::project::{decode, encode, TextProject};

        let project = |document| TextProject {
            document,
            components: ComponentLibrary::new(),
            token_sets: Vec::new(),
            images: Default::default(),
        };
        let plain = project(
            SceneBuilder::new(sid(1), sid(2), sid(3), sid(10))
                .frame(sid(11), sid(10))
                .build(),
        );
        let bound = project(model_with_bindings());
        let files = encode(&bound).unwrap().files;
        let plain_files = encode(&plain).unwrap().files;
        assert_eq!(
            files.keys().collect::<Vec<_>>(),
            plain_files.keys().collect::<Vec<_>>()
        );
        let view = files
            .iter()
            .find(|(path, _)| path.starts_with("pages/"))
            .unwrap()
            .1;
        assert!(view.contains("bindings:"), "{view}");
        assert!(
            view.contains(&format!("formula: \"{{token {}}} * 2\"", sid(800))),
            "{view}"
        );
        assert!(view.contains("property: \"0x0109 [0]\""), "{view}");
        assert!(
            view.contains(&format!("owner: \"component {}\"", sid(900))),
            "{view}"
        );
        assert!(
            view.contains("schema_version: \"4\""),
            "새 선택 키는 버전을 바꾸지 않음"
        );
        let decoded = decode(&files).unwrap();
        assert_eq!(
            decoded.document.all_bindings().cloned().collect::<Vec<_>>(),
            sample_bindings(sid(11))
        );
        assert_eq!(
            decoded.semantic_key().unwrap(),
            bound.semantic_key().unwrap()
        );
        assert_eq!(
            encode(&decoded).unwrap().files,
            files,
            "같은 의미 = 같은 bytes"
        );

        // chunk cache.
        let serialized = serialize_document(&bound.document).unwrap();
        let plain_chunks = serialize_document(&plain.document).unwrap();
        assert_eq!(serialized.manifest.payload, plain_chunks.manifest.payload);
        let mut chunks = MemoryChunks::new();
        chunks.insert_document(&serialized);
        let loaded = load_document(&serialized.manifest.payload, &mut chunks).unwrap();
        assert_eq!(
            loaded.model.all_bindings().cloned().collect::<Vec<_>>(),
            sample_bindings(sid(11))
        );

        // 단일 View 원본.
        let single = crate::document_io::text_codec::encode(&bound.document).unwrap();
        assert!(single.contains("bindings:"));
        let back = crate::document_io::text_codec::decode(&single).unwrap();
        assert_eq!(
            back.all_bindings().cloned().collect::<Vec<_>>(),
            sample_bindings(sid(11))
        );

        // 목록 정규형: 역순·빈 목록·ast hex·모르는 키는 거부합니다.
        let item = crate::yaml::load_restricted(view).unwrap();
        let nodes = item.get("nodes").unwrap().as_sequence().unwrap();
        let node = nodes
            .iter()
            .find(|n| n.get("bindings").is_some())
            .unwrap()
            .get("bindings")
            .unwrap();
        let reversed =
            YamlValue::Sequence(node.as_sequence().unwrap().iter().rev().cloned().collect());
        assert!(parse_bindings(&reversed, sid(11)).is_err());
        assert!(parse_bindings(&YamlValue::Sequence(Vec::new()), sid(11)).is_err());
        assert!(parse_bindings(node, sid(11)).is_ok());
        assert!(parse_bindings(node, sid(12)).is_ok(), "경로 root는 그 node");
        assert_ne!(
            parse_bindings(node, sid(12)).unwrap()[0].target.root(),
            sid(11)
        );
    }
}
