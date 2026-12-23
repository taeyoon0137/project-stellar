//! 형식 중립 command 입력 해석과 command 종류 표 (XIX.5.1, XIX.9.2, ADR-0085 결정 2·3).
//!
//! `stellar-apply` command object(`kind` + 필드, 또는 `kind` + `canonical`)를 [`CommandInput`]으로 바꿉니다.
//! JSON 구현과 무관하게 [`CommandFields`]로 값을 읽으므로 L2 MCP와 L1 도구가 같은 해석 규칙을 씁니다.
//! 바뀐 결과는 [`crate::apply`]가 commands crate의 **닫힌 enum**([`stellar_commands::command::Command`])으로만
//! 바꿉니다. 등록되지 않은 종류는 `unknown-command`로 거부하며 raw patch·script 형식은 없습니다.
//!
//! - [`FIELD_SPECS`]: 필드 형식 종류와 각 필드의 값 형식. xtask가 이 표와 [`canonical_kinds`]로
//!   `schemas/command-transaction.schema.json`을 생성합니다(`cargo xtask generate-command-schema`).
//! - 해석 규칙은 `stellar apply`(XXIV.4.4) 입력 형식 표와 같습니다. 숫자는 JSON 원문에서 바로 f32로 바꿔
//!   f64를 거치는 이중 반올림을 피합니다.
//! - Component Context 편집(`edit-context`, ADR-0099 결정 8)은 연산마다 필드 종류 하나(`create-context-key` …)로
//!   받습니다([`CONTEXT_FIELD_KINDS`], ADR-0114 결정 3). 결과는 같은 `edit-context` command의 canonical 입력이라 적용
//!   경로는 다른 closed enum 종류와 하나입니다. scope·owner·값 타입 문장과 리터럴은 텍스트 원본
//!   (`design/context.stellar.yaml`)과 같은 함수로 읽습니다.
//! - node 속성 Binding 편집(`edit-binding`, ADR-0166 결정 1)은 `create-binding`·`replace-binding`·`delete-binding`으로
//!   받습니다([`BINDING_FIELD_KINDS`]). `property`는 텍스트 원본 node 항목 `bindings`의 `property`와 같은 경로 문장(`0x0104`,
//!   끝 `[index]`·`["key"]`)이고 `value_type`은 같은 타입 이름입니다.
//! - 식 필드(Context `default`·`value`, Binding `expression`, 필드 형식 [`FieldType::Expression`])는 다음 넷 중 하나입니다
//!   (ADR-0166 결정 2). root node id는 그 식을 가진 key·provision·binding의 StableId입니다.
//!
//!   | 형식 | 뜻 |
//!   |---|---|
//!   | `<타입> <리터럴>` (예: `number 8`, `color #1e90ffff`, `length 12px`) | 리터럴 하나 |
//!   | `context <key StableId>` | 그 key 읽기 하나(provision 값 식 전용, key default는 닫힌 식이어야 함) |
//!   | `formula <식 문장>` (예: `formula {token <id>} * 2`) | 텍스트 원본과 같은 정규 식 문장(ADR-0161 결정 1, AST 깊이 64단계까지) |
//!   | `ast <hex>` | 옛 canonical AST bytes 입력. 식 문장으로 쓸 수 있는 식만 받습니다 |
//!
//! - canonical 형식 command(`kind` + `canonical`)가 새로 들이는 식(Context·Binding 편집)도 식 문장으로 쓸 수 있는지
//!   입력에서 확인합니다([`canonical_input`]). 받으면 다음 저장 전체가 `Unsupported`로 실패하기 때문입니다(ADR-0166
//!   결정 3). 이미 문서에 있는 옛 깊은 식은 확인하지 않습니다. 외부 변경 반영(`apply-external-snapshot`)과 Binding
//!   되돌리기는 입력으로 받지 않습니다.
//!
//! - 적용 경로([`crate::apply`])는 Binding 편집을 프로젝트 token 타입과 함께 다시 검사합니다([`check_binding_tokens`]).
//!
//! 이 모듈은 AI·모델·에이전트 코드가 아닙니다. 파일을 읽거나 쓰지 않습니다.

use std::fmt;

use stellar_commands::binding_edit::{BindingEdit, EditBinding, TokenScope};
use stellar_commands::codec::{decode_command, encode_command};
use stellar_commands::command::Command;
use stellar_commands::context::{ContextCommand, ContextEdit};
use stellar_commands::kind::CommandKind;
use stellar_document::binding_record::{BindingOwner, BindingRecord};
use stellar_document::context::key::ContextKey;
use stellar_document::context::provision::ContextProvision;
use stellar_document::expressions::ast::{ExprNode, ExprNodeId, ExpressionAst, ReferenceTarget};
use stellar_document::expressions::types::{ExpressionType, TypeSpec};
use stellar_document::model::DocumentModel;
use stellar_project::document_io::source_v4::context::{
    ast_expression, literal_expression, parse_owner, parse_scope, parse_type,
};
use stellar_project::document_io::source_v4::formula::{formula, parse_formula, parse_path};
use stellar_storage::hash::ContentHash;

use crate::apply::{CommandInput, ComponentInstanceInsert, ReplaceText, FIELD_KINDS};
use crate::core_types::ids::StableId;
use crate::core_types::reference::TokenRef;
use crate::core_types::value::{FiniteF32, Size2, Transform2D, Vec2};
use crate::snapshot::ProjectSnapshot;

/// 필드 값 형식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldType {
    /// StableId 문자열.
    NodeId,
    /// JSON bool.
    Bool,
    /// JSON 문자열.
    Text,
    /// 음이 아닌 u32 정수.
    U32,
    /// 유한 f32 범위의 JSON 숫자.
    F32,
    /// 음이 아닌 유한 f32 범위의 JSON 숫자.
    NonNegativeF32,
    /// 짝수 길이 소문자 16진수 bytes.
    Hex,
    /// `sha256:<64자리 소문자 16진수>` 내용 hash.
    ContentHash,
    /// 식 입력 문장(`<타입> <리터럴>`, `context <key>`, `formula <식 문장>`, 옛 `ast <hex>`, 모듈 문서 표).
    Expression,
}

impl FieldType {
    /// schema·문서용 고정 이름.
    pub fn name(self) -> &'static str {
        match self {
            FieldType::NodeId => "stable-id",
            FieldType::Bool => "bool",
            FieldType::Text => "text",
            FieldType::U32 => "u32",
            FieldType::F32 => "f32",
            FieldType::NonNegativeF32 => "non-negative-f32",
            FieldType::Hex => "hex",
            FieldType::ContentHash => "content-hash",
            FieldType::Expression => "expression",
        }
    }
}

/// 필드 형식 종류 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldSpec {
    /// 종류 이름(`kind`).
    pub kind: &'static str,
    /// `kind` 밖의 필수 필드(이 순서로 문서화).
    pub fields: &'static [(&'static str, FieldType)],
}

/// canonical 형식 command의 bytes 필드 이름.
pub const CANONICAL_FIELD: &str = "canonical";

/// 필드 형식 종류([`FIELD_KINDS`]와 같은 순서).
pub const FIELD_SPECS: &[FieldSpec] = &[
    FieldSpec {
        kind: "set-visible",
        fields: &[("node", FieldType::NodeId), ("visible", FieldType::Bool)],
    },
    FieldSpec {
        kind: "set-locked",
        fields: &[("node", FieldType::NodeId), ("locked", FieldType::Bool)],
    },
    FieldSpec {
        kind: "rename",
        fields: &[("node", FieldType::NodeId), ("name", FieldType::Text)],
    },
    FieldSpec {
        kind: "replace-text",
        fields: &[
            ("node", FieldType::NodeId),
            ("start", FieldType::U32),
            ("end", FieldType::U32),
            ("text", FieldType::Text),
        ],
    },
    FieldSpec {
        kind: "set-frame-size",
        fields: &[
            ("node", FieldType::NodeId),
            ("width", FieldType::NonNegativeF32),
            ("height", FieldType::NonNegativeF32),
        ],
    },
    FieldSpec {
        kind: "set-frame-width",
        fields: &[
            ("node", FieldType::NodeId),
            ("width", FieldType::NonNegativeF32),
        ],
    },
    FieldSpec {
        kind: "set-frame-height",
        fields: &[
            ("node", FieldType::NodeId),
            ("height", FieldType::NonNegativeF32),
        ],
    },
    FieldSpec {
        kind: "set-frame-transform",
        fields: &[
            ("node", FieldType::NodeId),
            ("a", FieldType::F32),
            ("b", FieldType::F32),
            ("c", FieldType::F32),
            ("d", FieldType::F32),
            ("tx", FieldType::F32),
            ("ty", FieldType::F32),
        ],
    },
    FieldSpec {
        kind: "delete-subtree",
        fields: &[("root", FieldType::NodeId)],
    },
    FieldSpec {
        kind: "move-node",
        fields: &[
            ("node", FieldType::NodeId),
            ("new_parent", FieldType::NodeId),
            ("order_key", FieldType::Hex),
        ],
    },
    FieldSpec {
        kind: "insert-component-instance",
        fields: &[
            ("parent", FieldType::NodeId),
            ("component", FieldType::NodeId),
            ("source_hash", FieldType::ContentHash),
            ("x", FieldType::F32),
            ("y", FieldType::F32),
        ],
    },
    FieldSpec {
        kind: "set-property",
        fields: &[
            ("node", FieldType::NodeId),
            ("property", FieldType::Text),
            ("value", FieldType::Text),
        ],
    },
    FieldSpec {
        kind: "set-layout-property",
        fields: &[
            ("node", FieldType::NodeId),
            ("property", FieldType::Text),
            ("value", FieldType::Text),
        ],
    },
    FieldSpec {
        kind: "unset-property",
        fields: &[("node", FieldType::NodeId), ("property", FieldType::Text)],
    },
    FieldSpec {
        kind: "create-context-key",
        fields: &[
            ("key", FieldType::NodeId),
            ("name", FieldType::Text),
            ("scope", FieldType::Text),
            ("value_type", FieldType::Text),
            ("default", FieldType::Expression),
        ],
    },
    FieldSpec {
        kind: "rename-context-key",
        fields: &[("key", FieldType::NodeId), ("name", FieldType::Text)],
    },
    FieldSpec {
        kind: "set-context-key-default",
        fields: &[
            ("key", FieldType::NodeId),
            ("value_type", FieldType::Text),
            ("default", FieldType::Expression),
        ],
    },
    FieldSpec {
        kind: "delete-context-key",
        fields: &[("key", FieldType::NodeId)],
    },
    FieldSpec {
        kind: "create-context-provision",
        fields: &[
            ("provision", FieldType::NodeId),
            ("owner", FieldType::Text),
            ("provider", FieldType::NodeId),
            ("key", FieldType::NodeId),
            ("value", FieldType::Expression),
        ],
    },
    FieldSpec {
        kind: "set-context-provision-value",
        fields: &[
            ("provision", FieldType::NodeId),
            ("value", FieldType::Expression),
        ],
    },
    FieldSpec {
        kind: "delete-context-provision",
        fields: &[("provision", FieldType::NodeId)],
    },
    FieldSpec {
        kind: "add-context-requirement",
        fields: &[("component", FieldType::NodeId), ("key", FieldType::NodeId)],
    },
    FieldSpec {
        kind: "remove-context-requirement",
        fields: &[("component", FieldType::NodeId), ("key", FieldType::NodeId)],
    },
    FieldSpec {
        kind: "add-slot-context-key",
        fields: &[("slot", FieldType::NodeId), ("key", FieldType::NodeId)],
    },
    FieldSpec {
        kind: "remove-slot-context-key",
        fields: &[("slot", FieldType::NodeId), ("key", FieldType::NodeId)],
    },
    FieldSpec {
        kind: "create-binding",
        fields: &[
            ("binding", FieldType::NodeId),
            ("node", FieldType::NodeId),
            ("property", FieldType::Text),
            ("value_type", FieldType::Text),
            ("expression", FieldType::Expression),
        ],
    },
    FieldSpec {
        kind: "replace-binding",
        fields: &[
            ("binding", FieldType::NodeId),
            ("value_type", FieldType::Text),
            ("expression", FieldType::Expression),
        ],
    },
    FieldSpec {
        kind: "delete-binding",
        fields: &[("binding", FieldType::NodeId)],
    },
];

/// Context 편집 필드 종류([`FIELD_SPECS`]의 Context 11개). 모두 `edit-context` command 하나가 됩니다.
pub const CONTEXT_FIELD_KINDS: [&str; 11] = [
    "create-context-key",
    "rename-context-key",
    "set-context-key-default",
    "delete-context-key",
    "create-context-provision",
    "set-context-provision-value",
    "delete-context-provision",
    "add-context-requirement",
    "remove-context-requirement",
    "add-slot-context-key",
    "remove-slot-context-key",
];

/// Binding 편집 필드 종류([`FIELD_SPECS`] 끝 3개). 모두 `edit-binding` command 하나가 됩니다(ADR-0166 결정 1).
pub const BINDING_FIELD_KINDS: [&str; 3] = ["create-binding", "replace-binding", "delete-binding"];

/// canonical 형식(`kind` + [`CANONICAL_FIELD`])으로만 받는 closed enum 종류 이름(번호 오름차순). 필드 형식이
/// 있는 종류는 필드로만 받습니다. 외부 변경 반영(`apply-external-snapshot`)은 앱·runtime이 디스크 원본 변경으로 만드는
/// command라 입력 종류가 아닙니다([`canonical_input`], ADR-0166 결정 3).
pub fn canonical_kinds() -> impl Iterator<Item = &'static str> {
    CommandKind::ALL
        .iter()
        .filter(|kind| **kind != CommandKind::ApplyExternalSnapshot)
        .map(|kind| kind.name())
        .filter(|name| !FIELD_KINDS.contains(name))
}

/// 한 command object의 값을 읽는 형식 중립 접근자. JSON object 하나에 대응합니다.
pub trait CommandFields {
    /// object의 key 목록. object가 아니면 `None`.
    fn keys(&self) -> Option<Vec<&str>>;
    /// 문자열 값.
    fn text(&self, key: &str) -> Option<&str>;
    /// bool 값.
    fn boolean(&self, key: &str) -> Option<bool>;
    /// 숫자 값의 원문(JSON number 표기).
    fn number_text(&self, key: &str) -> Option<&str>;
    /// 정수 값.
    fn integer(&self, key: &str) -> Option<i64>;
    /// key가 있는지.
    fn has(&self, key: &str) -> bool;
}

/// 해석 실패. `code`는 `stellar apply` 진단 코드와 같습니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandFieldError {
    /// `unknown-command` 또는 `invalid-transaction`.
    pub code: &'static str,
    /// 사람이 읽는 원인(요청 위치 포함, 프로젝트 내용 없음).
    pub message: String,
}

impl CommandFieldError {
    fn invalid(message: impl Into<String>) -> Self {
        CommandFieldError {
            code: "invalid-transaction",
            message: message.into(),
        }
    }

    /// closed enum에 없는 종류인지.
    pub fn is_unknown_command(&self) -> bool {
        self.code == "unknown-command"
    }
}

impl fmt::Display for CommandFieldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CommandFieldError {}

struct Reader<'a> {
    value: &'a dyn CommandFields,
    at: &'a str,
}

impl Reader<'_> {
    fn only_keys(&self, allowed: &[&str]) -> Result<(), CommandFieldError> {
        let keys = self.value.keys().ok_or_else(|| {
            CommandFieldError::invalid(format!("{}는 object여야 합니다", self.at))
        })?;
        if let Some(key) = keys.iter().find(|key| !allowed.contains(key)) {
            return Err(CommandFieldError::invalid(format!(
                "{}에 허용되지 않은 key {key:?}가 있습니다",
                self.at
            )));
        }
        Ok(())
    }

    fn require(&self, key: &str) -> Result<(), CommandFieldError> {
        if self.value.has(key) {
            Ok(())
        } else {
            Err(CommandFieldError::invalid(format!(
                "{}에 {key}가 없습니다",
                self.at
            )))
        }
    }

    fn text(&self, key: &str) -> Result<&str, CommandFieldError> {
        self.require(key)?;
        self.value.text(key).ok_or_else(|| {
            CommandFieldError::invalid(format!("{}.{key}는 문자열이어야 합니다", self.at))
        })
    }

    fn id(&self, key: &str) -> Result<StableId, CommandFieldError> {
        self.text(key)?.parse::<StableId>().map_err(|_| {
            CommandFieldError::invalid(format!("{}.{key}는 StableId여야 합니다", self.at))
        })
    }

    fn boolean(&self, key: &str) -> Result<bool, CommandFieldError> {
        self.require(key)?;
        self.value.boolean(key).ok_or_else(|| {
            CommandFieldError::invalid(format!("{}.{key}는 bool이어야 합니다", self.at))
        })
    }

    fn f32(&self, key: &str) -> Result<FiniteF32, CommandFieldError> {
        self.require(key)?;
        let bad = || {
            CommandFieldError::invalid(format!(
                "{}.{key}는 유한 f32 범위의 JSON 숫자여야 합니다",
                self.at
            ))
        };
        let number = self
            .value
            .number_text(key)
            .ok_or_else(bad)?
            .parse::<f32>()
            .map_err(|_| bad())?;
        FiniteF32::new(number).map_err(|_| bad())
    }

    fn u32(&self, key: &str) -> Result<u32, CommandFieldError> {
        self.require(key)?;
        self.value
            .integer(key)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| {
                CommandFieldError::invalid(format!(
                    "{}.{key}는 음이 아닌 u32 정수여야 합니다",
                    self.at
                ))
            })
    }

    /// 식 필드(모듈 문서 표). root node id는 `owner`입니다.
    fn expression(&self, key: &str, owner: StableId) -> Result<ExpressionAst, CommandFieldError> {
        let text = self.text(key)?;
        let bad = |why: String| CommandFieldError::invalid(format!("{}.{key}: {why}", self.at));
        let (head, rest) = text.split_once(' ').ok_or_else(|| {
            bad(
                "`<타입> <리터럴>`, `context <key>`, `formula <식 문장>`, `ast <hex>` 중 하나여야 합니다"
                    .into(),
            )
        })?;
        match head {
            // 텍스트 원본과 같은 정규 식 문장(ADR-0161). parser가 AST 깊이 64단계를 넘는 문장을 거부합니다.
            "formula" => parse_formula(owner, rest).map_err(|e| bad(e.to_string())),
            "ast" => {
                let ast = ast_expression(rest).map_err(|e| bad(e.to_string()))?;
                // 원본은 식 문장으로 씁니다(ADR-0161). 문장으로 쓸 수 없는 식(깊이 상한 초과)을 받으면 다음 저장 전체가
                // 실패하므로 입력에서 거부합니다.
                formula(&ast).map_err(|e| bad(format!("식 문장으로 쓸 수 없는 식입니다: {e}")))?;
                Ok(ast)
            }
            "context" => {
                let read = rest
                    .parse::<StableId>()
                    .map_err(|_| bad("context 뒤에는 key StableId가 와야 합니다".into()))?;
                let root = ExprNodeId::new(owner);
                ExpressionAst::new(
                    root,
                    vec![ExprNode::reference(root, ReferenceTarget::Context(read))],
                )
                .map_err(|e| bad(e.to_string()))
            }
            kind => literal_expression(owner, kind, rest).map_err(|e| bad(e.to_string())),
        }
    }

    fn hex(&self, key: &str) -> Result<Vec<u8>, CommandFieldError> {
        let text = self.text(key)?;
        let bad =
            || CommandFieldError::invalid(format!("{}.{key}는 소문자 16진수여야 합니다", self.at));
        if text.len() % 2 != 0
            || !text
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(bad());
        }
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).map_err(|_| bad()))
            .collect()
    }
}

fn allowed_keys(spec: &FieldSpec) -> Vec<&'static str> {
    std::iter::once("kind")
        .chain(spec.fields.iter().map(|(name, _)| *name))
        .collect()
}

/// command object 하나를 [`CommandInput`]으로 해석합니다. `at`은 오류 문구의 위치(예: `commands[3]`)입니다.
///
/// 필드 형식 종류는 [`FIELD_SPECS`]의 key만, 그 밖의 종류는 `kind`·`canonical`만 가질 수 있습니다.
/// `canonical`이 없는 모르는 종류는 `unknown-command`입니다. canonical bytes가 선언한 종류와 다르거나
/// closed enum에 없으면 [`crate::apply`]가 적용 전에 거부합니다.
pub fn command_input(
    value: &dyn CommandFields,
    at: &str,
) -> Result<CommandInput, CommandFieldError> {
    let r = Reader { value, at };
    if value.keys().is_none() {
        return Err(CommandFieldError::invalid(format!(
            "{at}는 object여야 합니다"
        )));
    }
    let kind = r.text("kind")?;
    let Some(spec) = FIELD_SPECS.iter().find(|spec| spec.kind == kind) else {
        if !value.has(CANONICAL_FIELD) {
            return Err(CommandFieldError {
                code: "unknown-command",
                message: format!("{at}: 알 수 없는 command 종류 {kind:?}"),
            });
        }
        r.only_keys(&["kind", CANONICAL_FIELD])?;
        let bytes = r.hex(CANONICAL_FIELD)?;
        canonical_input(&bytes, at)?;
        return Ok(CommandInput::Canonical {
            kind: kind.to_string(),
            bytes,
        });
    };
    r.only_keys(&allowed_keys(spec))?;
    let input = match kind {
        "set-visible" => CommandInput::SetVisible {
            node: r.id("node")?,
            visible: r.boolean("visible")?,
        },
        "set-locked" => CommandInput::SetLocked {
            node: r.id("node")?,
            locked: r.boolean("locked")?,
        },
        "rename" => CommandInput::Rename {
            node: r.id("node")?,
            name: r.text("name")?.to_string(),
        },
        "replace-text" => CommandInput::ReplaceText(
            ReplaceText::new(
                r.id("node")?,
                r.u32("start")?,
                r.u32("end")?,
                r.text("text")?.into(),
            )
            .ok_or_else(|| CommandFieldError::invalid("Text 범위의 시작은 끝 이하여야 합니다"))?,
        ),
        "set-frame-size" => {
            let size = Size2::new(r.f32("width")?.get(), r.f32("height")?.get())
                .map_err(|error| CommandFieldError::invalid(format!("{at}: {error}")))?;
            CommandInput::SetFrameSize {
                node: r.id("node")?,
                size,
            }
        }
        "set-frame-width" | "set-frame-height" => {
            let field = if kind == "set-frame-width" {
                "width"
            } else {
                "height"
            };
            let dimension = r.f32(field)?;
            if dimension.get() < 0.0 {
                return Err(CommandFieldError::invalid(format!(
                    "{at}.{field}는 음수일 수 없습니다"
                )));
            }
            let node = r.id("node")?;
            if field == "width" {
                CommandInput::SetFrameWidth {
                    node,
                    width: dimension,
                }
            } else {
                CommandInput::SetFrameHeight {
                    node,
                    height: dimension,
                }
            }
        }
        "set-frame-transform" => {
            let transform = Transform2D::new(
                r.f32("a")?.get(),
                r.f32("b")?.get(),
                r.f32("c")?.get(),
                r.f32("d")?.get(),
                r.f32("tx")?.get(),
                r.f32("ty")?.get(),
            )
            .map_err(|error| CommandFieldError::invalid(format!("{at}: {error}")))?;
            CommandInput::SetFrameTransform {
                node: r.id("node")?,
                transform,
            }
        }
        "delete-subtree" => CommandInput::DeleteSubtree {
            root: r.id("root")?,
        },
        "move-node" => CommandInput::MoveNode {
            node: r.id("node")?,
            new_parent: r.id("new_parent")?,
            order_key: r.hex("order_key")?,
        },
        "insert-component-instance" => {
            let source_hash = r.text("source_hash")?.parse::<ContentHash>().map_err(|_| {
                CommandFieldError::invalid(format!(
                    "{at}.source_hash는 sha256:<64자리 소문자 16진수>여야 합니다"
                ))
            })?;
            let position = Vec2::new(r.f32("x")?.get(), r.f32("y")?.get())
                .map_err(|_| CommandFieldError::invalid(format!("{at}: 위치는 유한해야 합니다")))?;
            CommandInput::InsertComponentInstance(ComponentInstanceInsert {
                component: r.id("component")?,
                source_hash,
                parent: r.id("parent")?,
                position,
            })
        }
        "set-property" => CommandInput::SetProperty {
            node: r.id("node")?,
            property: r.text("property")?.to_string(),
            value: r.text("value")?.to_string(),
        },
        "set-layout-property" => CommandInput::SetLayoutProperty {
            node: r.id("node")?,
            property: r.text("property")?.to_string(),
            value: r.text("value")?.to_string(),
        },
        "unset-property" => CommandInput::UnsetProperty {
            node: r.id("node")?,
            property: r.text("property")?.to_string(),
        },
        kind if CONTEXT_FIELD_KINDS.contains(&kind) => context_input(&r, kind)?,
        kind if BINDING_FIELD_KINDS.contains(&kind) => binding_input(&r, kind)?,
        _ => unreachable!("FIELD_SPECS의 모든 종류를 위에서 다룹니다"),
    };
    Ok(input)
}

/// Context 편집 필드 종류를 `edit-context` canonical 입력으로 바꿉니다(ADR-0114 결정 3).
fn context_input(r: &Reader<'_>, kind: &str) -> Result<CommandInput, CommandFieldError> {
    let at = r.at;
    let source =
        |what: &str, e: &dyn fmt::Display| CommandFieldError::invalid(format!("{at}.{what}: {e}"));
    let edit = match kind {
        "create-context-key" => {
            let key = r.id("key")?;
            let value_type =
                parse_type(r.text("value_type")?).map_err(|e| source("value_type", &e))?;
            let scope = parse_scope(r.text("scope")?).map_err(|e| source("scope", &e))?;
            ContextEdit::CreateKey(
                ContextKey::new(
                    key,
                    r.text("name")?,
                    scope,
                    value_type,
                    r.expression("default", key)?,
                )
                .map_err(|e| source("default", &e))?,
            )
        }
        "rename-context-key" => ContextEdit::RenameKey {
            key: r.id("key")?,
            name: r.text("name")?.to_owned(),
        },
        "set-context-key-default" => {
            let key = r.id("key")?;
            ContextEdit::SetKeyDefault {
                key,
                value_type: parse_type(r.text("value_type")?)
                    .map_err(|e| source("value_type", &e))?,
                default: r.expression("default", key)?,
            }
        }
        "delete-context-key" => ContextEdit::DeleteKey { key: r.id("key")? },
        "create-context-provision" => {
            let provision = r.id("provision")?;
            let owner = parse_owner(r.text("owner")?).map_err(|e| source("owner", &e))?;
            ContextEdit::CreateProvision(
                ContextProvision::new(
                    provision,
                    owner,
                    r.id("provider")?,
                    r.id("key")?,
                    r.expression("value", provision)?,
                )
                .map_err(|e| source("value", &e))?,
            )
        }
        "set-context-provision-value" => {
            let provision = r.id("provision")?;
            ContextEdit::SetProvisionValue {
                provision,
                value: r.expression("value", provision)?,
            }
        }
        "delete-context-provision" => ContextEdit::DeleteProvision {
            provision: r.id("provision")?,
        },
        "add-context-requirement" => ContextEdit::AddRequirement {
            component: r.id("component")?,
            key: r.id("key")?,
        },
        "remove-context-requirement" => ContextEdit::RemoveRequirement {
            component: r.id("component")?,
            key: r.id("key")?,
        },
        "add-slot-context-key" => ContextEdit::AddSlotKey {
            slot: r.id("slot")?,
            key: r.id("key")?,
        },
        "remove-slot-context-key" => ContextEdit::RemoveSlotKey {
            slot: r.id("slot")?,
            key: r.id("key")?,
        },
        _ => unreachable!("CONTEXT_FIELD_KINDS의 모든 종류를 위에서 다룹니다"),
    };
    let command = Command::EditContext(Box::new(ContextCommand { edit }));
    Ok(CommandInput::Canonical {
        kind: command.kind().name().to_owned(),
        bytes: encode_command(&command),
    })
}

/// Binding 편집 필드 종류를 `edit-binding` canonical 입력으로 바꿉니다(ADR-0166 결정 1). 식의 root id는 binding id입니다.
fn binding_input(r: &Reader<'_>, kind: &str) -> Result<CommandInput, CommandFieldError> {
    let at = r.at;
    let source =
        |what: &str, e: &dyn fmt::Display| CommandFieldError::invalid(format!("{at}.{what}: {e}"));
    let binding = r.id("binding")?;
    let edit = match kind {
        "create-binding" => {
            let node = r.id("node")?;
            let target = parse_path(&format!("{node} {}", r.text("property")?))
                .map_err(|e| source("property", &e))?;
            BindingEdit::Create(BindingRecord {
                id: binding,
                target,
                value_type: parse_type(r.text("value_type")?)
                    .map_err(|e| source("value_type", &e))?,
                owner: BindingOwner::Node(node),
                source: r.expression("expression", binding)?,
            })
        }
        "replace-binding" => BindingEdit::Replace {
            binding,
            value_type: parse_type(r.text("value_type")?).map_err(|e| source("value_type", &e))?,
            source: r.expression("expression", binding)?,
        },
        "delete-binding" => BindingEdit::Delete { binding },
        _ => unreachable!("BINDING_FIELD_KINDS의 모든 종류를 위에서 다룹니다"),
    };
    let command = Command::EditBinding(Box::new(EditBinding { edit }));
    Ok(CommandInput::Canonical {
        kind: command.kind().name().to_owned(),
        bytes: encode_command(&command),
    })
}

/// command가 새로 들이는 식(Context·Binding 편집, ADR-0166 결정 3).
fn introduced_expressions(command: &Command) -> Vec<&ExpressionAst> {
    match command {
        Command::EditContext(command) => match &command.edit {
            ContextEdit::CreateKey(key) => vec![key.default_expression().ast()],
            ContextEdit::SetKeyDefault { default, .. } => vec![default],
            ContextEdit::CreateProvision(provision) => vec![provision.value()],
            ContextEdit::SetProvisionValue { value, .. } => vec![value],
            ContextEdit::RestoreKey {
                key, provisions, ..
            } => std::iter::once(key.default_expression().ast())
                .chain(provisions.iter().map(ContextProvision::value))
                .collect(),
            _ => Vec::new(),
        },
        Command::EditBinding(command) => command.source().into_iter().collect(),
        _ => Vec::new(),
    }
}

/// canonical 형식 command를 입력 단계에서 확인합니다(ADR-0166 결정 3). 외부 변경 반영과 Binding 되돌리기(tag 4)는 받지
/// 않고, 새로 들이는 식은 식 문장으로 쓸 수 있어야 합니다. bytes를 command로 풀 수 없으면 여기서 판정하지 않고 적용
/// 단계([`crate::apply`])가 거부합니다.
pub fn canonical_input(bytes: &[u8], at: &str) -> Result<(), CommandFieldError> {
    let Ok(command) = decode_command(bytes) else {
        return Ok(());
    };
    // 외부 변경 반영은 앱·runtime이 디스크 원본(텍스트 편집·Git checkout)과 문서의 차이로 만드는 System 출처 command입니다
    // (ADR-0079 결정 2). 레코드를 그대로 바꾸므로 각 편집 command의 검사(Binding의 묶음 key·포트·cycle·type 등)를 거치지
    // 않습니다. 입력으로 받으면 그 검사를 건너뛴 레코드를 만들 수 있습니다. 창의 외부 변경 반영은 이 경계를 거치지 않습니다.
    if let Command::ApplyExternalSnapshot(_) = &command {
        return Err(CommandFieldError::invalid(format!(
            "{at}.{CANONICAL_FIELD}: 외부 변경 반영(apply-external-snapshot)은 앱이 디스크 원본 변경으로 만드는 command라 입력으로 받지 않습니다(편집 command를 씁니다)"
        )));
    }
    // 되돌리기는 지운·바꾼 record를 그대로 돌려놓으려고 구조 규칙만 봅니다(묶음 key·포트·cycle·type 검사 없음). 입력으로
    // 받으면 그 검사를 건너뛴 binding을 만들 수 있습니다. undo·redo는 history가 이 입력 경계를 거치지 않고 실행합니다.
    if let Command::EditBinding(edit) = &command {
        if matches!(edit.edit, BindingEdit::Restore(_)) {
            return Err(CommandFieldError::invalid(format!(
                "{at}.{CANONICAL_FIELD}: Binding 되돌리기는 undo 전용이라 입력으로 받지 않습니다(create-binding·replace-binding을 씁니다)"
            )));
        }
    }
    for ast in introduced_expressions(&command) {
        formula(ast).map_err(|e| {
            CommandFieldError::invalid(format!(
                "{at}.{CANONICAL_FIELD}: 식 문장으로 쓸 수 없는 식입니다: {e}"
            ))
        })?;
    }
    Ok(())
}

/// 원본 token 타입과 그 목록이 원본의 token 전부인지.
struct ProjectTokens {
    types: std::collections::BTreeMap<ReferenceTarget, TypeSpec>,
    complete: bool,
}

fn add_token_types(
    types: &mut std::collections::BTreeMap<ReferenceTarget, TypeSpec>,
    set: &stellar_project::document_io::source_v4::token::TokenSetSource,
) {
    for token in &set.tokens {
        types.insert(
            ReferenceTarget::Token(TokenRef::new(token.id)),
            TypeSpec::required(ExpressionType::of(&token.value)),
        );
    }
    for token in &set.computed {
        types.insert(
            ReferenceTarget::Token(TokenRef::new(token.id)),
            token.value_type,
        );
    }
}

/// 연 프로젝트 텍스트 원본의 token 타입(`{token <id>}` 참조 → 선언 타입). 원본에서 문서를 읽었으면(FromText) 그때 해석한
/// token set을 쓰고, cache에서 읽었으면(원본과 cache가 짝인 평소 상태) 열 때 읽은 원본 파일 가운데 token set 파일
/// (`design/tokens/`)만 해석합니다. 해석하지 못한 token set 파일이 있으면 그 token을 모르므로 목록이 전부가 아닙니다.
/// 텍스트 원본이 없는 프로젝트(cache만 있음)는 token 원본이 없어 `None`입니다.
fn project_token_types(snapshot: &ProjectSnapshot) -> Option<ProjectTokens> {
    let mut types = std::collections::BTreeMap::new();
    if let Some(library) = snapshot.decoded_library() {
        for set in &library.token_sets {
            add_token_types(&mut types, set);
        }
        return Some(ProjectTokens {
            types,
            complete: true,
        });
    }
    let source = snapshot.source_files()?;
    let mut complete = true;
    for (path, text) in &source.files {
        if !path.starts_with("tokens/") {
            continue;
        }
        match stellar_project::document_io::source_v4::token::decode(text) {
            Ok(set) => add_token_types(&mut types, &set),
            Err(_) => complete = false,
        }
    }
    Some(ProjectTokens { types, complete })
}

/// 프로젝트 token 타입으로 Binding 편집을 다시 검사합니다(ADR-0166 결정 1).
///
/// command 자신의 검증은 token을 모르므로 token 참조 자리의 타입을 미룹니다. 이 함수는 같은 규칙(`EditBinding::check`)을
/// 원본의 token 타입과 함께 부릅니다. 대상은 거래를 적용한 결과 문서 `after`에 남은 binding입니다: token을 읽는 만들기·
/// 바꾸기 command마다 그 binding이 결과 문서에 같은 선언 타입·식으로 있으면 그 자리에서 다시 검사합니다(뒤 command가
/// 지우거나 다른 식으로 바꾼 binding은 저장되지 않으므로 보지 않음). 문서 사본을 만들지 않으므로 비용은 그런 command 수 ×
/// 살아 있는 binding 수입니다(ADR-0166 Performance). 외부 library 의존성이 있거나 해석하지 못한 token set 파일이 있으면
/// 아는 token만 검사하고 모르는 token 자리는 미룹니다. token을 읽는 Binding 편집이 없거나 텍스트 원본이 없는 프로젝트면
/// 아무것도 하지 않습니다. 실패는 (command 위치, 오류)이고 위치는 처음 걸린 command입니다.
pub fn check_binding_tokens(
    snapshot: &ProjectSnapshot,
    after: &DocumentModel,
    commands: &[Command],
) -> Result<(), (usize, stellar_commands::command::CommandError)> {
    let reads_tokens =
        |command: &Command| matches!(command, Command::EditBinding(edit) if edit.reads_tokens());
    if !commands.iter().any(reads_tokens) {
        return Ok(());
    }
    let Some(tokens) = project_token_types(snapshot) else {
        return Ok(());
    };
    let scope = if tokens.complete && snapshot.manifest().dependencies.is_empty() {
        TokenScope::Complete(&tokens.types)
    } else {
        TokenScope::Partial(&tokens.types)
    };
    for (index, command) in commands.iter().enumerate() {
        let Command::EditBinding(edit) = command else {
            continue;
        };
        if !edit.reads_tokens() {
            continue;
        }
        let (binding, value_type, source) = match &edit.edit {
            BindingEdit::Create(record) => (record.id, record.value_type, &record.source),
            BindingEdit::Replace {
                binding,
                value_type,
                source,
            } => (*binding, *value_type, source),
            BindingEdit::Delete { .. } | BindingEdit::Restore(_) => continue,
        };
        let kept = after
            .binding(binding)
            .is_some_and(|record| record.value_type == value_type && record.source == *source);
        if !kept {
            continue;
        }
        let recheck = EditBinding {
            edit: BindingEdit::Replace {
                binding,
                value_type,
                source: source.clone(),
            },
        };
        recheck
            .check(after, scope)
            .map_err(|error| (index, error))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 외부 변경 반영은 앱이 디스크 변경으로 만드는 command라 입력으로 받지 않습니다(ADR-0166 결정 3). 받으면 Binding 편집
    /// 규칙을 건너뜁니다.
    #[test]
    fn canonical_external_snapshot_is_not_an_input() {
        let command = Command::ApplyExternalSnapshot(
            stellar_commands::snapshot_apply::ApplyExternalSnapshot {
                changes: Vec::new(),
            },
        );
        let error = canonical_input(
            &stellar_commands::codec::encode_command(&command),
            "commands[0]",
        )
        .unwrap_err();
        assert_eq!(error.code, "invalid-transaction");
    }
}
