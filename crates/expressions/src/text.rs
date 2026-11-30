//! 표현식 텍스트 문법(식 문장, ADR-0161).
//!
//! 텍스트 원본(token·Context·컴포넌트 interface·Binding)이 표현식 AST를 사람이 읽고 고칠 수 있는 한 줄로 쓰는
//! 문법입니다. canonical AST bytes hex를 대신합니다. 같은 AST는 언제나 같은 문장이 되고([`format`]), 그 문장을 다시
//! 읽으면 같은 AST가 됩니다([`parse`]). node StableId도 보존합니다.
//!
//! ```text
//! formula  := or
//! or       := and ("or" and)*
//! and      := cmp ("and" cmp)*
//! cmp      := add (("==" | "!=" | "<" | "<=" | ">" | ">=") add)?      비교는 이어 쓰지 않음(괄호 필요)
//! add      := mul (("+" | "-") mul)*                                    왼쪽 결합
//! mul      := unary (("*" | "/" | "%") unary)*                          왼쪽 결합
//! unary    := "-" unary | "not" unary | postfix                         `-` 바로 뒤가 숫자면 음수 리터럴
//! postfix  := primary ("@" uuid)?                                       node id가 유도 id와 다를 때만
//! primary  := literal | reference | call | if | match | "(" formula ")" | "^" uuid
//! call     := 함수 이름 "(" formula ("," formula)* ")"                   함수 registry 이름(VIII.1.4)
//! if       := "if(" formula ", " formula ", " formula ")"
//! match    := "match(" formula (", " literal " => " formula)+ ", else => " formula ")"
//! reference:= "{token " uuid "}" | "{property " path "}" | "{component-property " uuid "}"
//!           | "{env " 이름 "}" | "{context " uuid "}"
//! path     := uuid (" 0x" hex4)* (" [" u32 "]" | " [" string "]")?
//! literal  := "true" | "false" | string | "enum(" u32 ") " u32 | "null(" 타입 이름 ")"
//!           | 낱말 리터럴 | 생성자 리터럴
//! ```
//!
//! - **리터럴**: 불리언·문자열(`"…"`, escape `\\` `\"` `\n` `\r` `\t` `\u{…}`)·enum·null은 이 문법이 씁니다. 그 밖의 값은
//!   호출자가 주는 [`LiteralSyntax`]가 정합니다. 문법은 경계만 정합니다: **낱말 리터럴**은 숫자·`.`·`#`(또는 피연산자
//!   자리의 `-` + 숫자)로 시작해 영문자·숫자·`.`·`%`·`_`가 이어지는 낱말(`16px`, `-0.5`, `50%`, `#ff0000`)이고,
//!   **생성자 리터럴**은 함수·예약어가 아닌 이름 바로 뒤의 괄호 묶음(`color(display-p3 0.25 0.5 1)`, `shadow(…)`)입니다.
//! - **node id**: root id는 문장 밖(파일의 `expression` 키 등)에서 줍니다. child id는 부모 id와 slot에서 유도한 값이
//!   기본이고([`derived_child_id`]), 다를 때만 `@<uuid>`로 씁니다. 문장으로 새로 쓴 식은 id 표기가 없습니다. 다른
//!   부모가 이미 쓴 공유(DAG) node는 `^<uuid>`로 가리킵니다.
//! - **정규형**: 연산자 양옆 공백 하나, 인자 구분 `", "`, 필요한 괄호만. 읽기([`parse`])는 공백 차이를 받지만, 텍스트
//!   원본은 [`parse_canonical`]로 다시 쓴 문장이 입력과 같을 때만 받습니다(값 하나 = 정규형 하나).

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use stellar_core_types::ids::StableId;
use stellar_core_types::property::{PathSegment, PropertyKey, PropertyPath};
use stellar_core_types::reference::TokenRef;
use stellar_core_types::typed_value::{EnumValue, TypedValue};

use crate::ast::{
    AstError, ChildRef, ChildSlot, EnvironmentKey, ExprNode, ExprNodeId, ExpressionAst, Literal,
    NodePayload, ReferenceTarget,
};
use crate::environment::{key_by_name, key_info};
use crate::functions::FunctionId;
use crate::ops::{BinaryOp, UnaryOp};
use crate::types::{parse_canonical_u32, ExpressionType};

/// 이 문법이 직접 쓰지 않는 리터럴 값(수·길이·백분율·각도·시간·색·그라디언트·그림자·typography·resource)의 표기.
///
/// [`LiteralSyntax::format_value`]가 돌려준 token은 낱말 리터럴 또는 생성자 리터럴 하나여야 하고,
/// [`LiteralSyntax::parse_value`]로 같은 값이 되어야 합니다. [`format`]이 왕복을 확인합니다.
pub trait LiteralSyntax {
    /// 값 하나의 리터럴 token.
    fn format_value(&self, value: &TypedValue) -> Result<String, String>;
    /// 리터럴 token 하나를 읽습니다.
    fn parse_value(&self, token: &str) -> Result<TypedValue, String>;
}

/// 식 문장 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextError {
    /// 오류 위치(문장의 byte offset).
    pub at: usize,
    /// 오류 내용.
    pub message: String,
}

impl TextError {
    fn new(at: usize, message: impl Into<String>) -> TextError {
        TextError {
            at,
            message: message.into(),
        }
    }
}

impl fmt::Display for TextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "식 문장 {}번째 byte: {}", self.at, self.message)
    }
}

impl std::error::Error for TextError {}

/// child node의 기본 id: 부모 id와 slot에서 유도한 RFC 9562 UUIDv8.
///
/// 입력 `"stellar/expr-node/v1\0" ‖ 부모 16 bytes ‖ slot tag u8 ‖ slot index u16 LE`를 FNV-1a 64(offset basis
/// `0xcbf29ce484222325`와 `0x84222325cbf29ce4` 두 가지)로 각각 접고 SplitMix64 finalizer를 거친 두 값을 big-endian으로
/// 이은 16 bytes에 version 8·variant `0b10` 비트를 넣습니다. 형식 계약이라 바꾸지 않습니다(ADR-0161 결정 2).
pub fn derived_child_id(parent: ExprNodeId, slot: ChildSlot) -> ExprNodeId {
    const DOMAIN: &[u8] = b"stellar/expr-node/v1\0";
    let mut input = Vec::with_capacity(DOMAIN.len() + 19);
    input.extend_from_slice(DOMAIN);
    input.extend_from_slice(&parent.stable_id().to_bytes());
    input.push(slot.tag());
    input.extend_from_slice(&slot.index().to_le_bytes());
    let fold = |basis: u64| {
        let mut hash = basis;
        for byte in &input {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        let mut z = hash;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&fold(0xcbf2_9ce4_8422_2325).to_be_bytes());
    bytes[8..].copy_from_slice(&fold(0x8422_2325_cbf2_9ce4).to_be_bytes());
    bytes[6] = (bytes[6] & 0x0F) | 0x80;
    bytes[8] = (bytes[8] & 0x3F) | 0x80;
    ExprNodeId::new(StableId::from_bytes(bytes))
}

// ---------------------------------------------------------------------------------------------------------------
// 쓰기
// ---------------------------------------------------------------------------------------------------------------

/// 연산자 결합 수준(클수록 강함). 단항은 6, primary는 7입니다.
const fn level(op: BinaryOp) -> u8 {
    match op {
        BinaryOp::Or => 1,
        BinaryOp::And => 2,
        BinaryOp::Equal
        | BinaryOp::NotEqual
        | BinaryOp::Less
        | BinaryOp::LessEqual
        | BinaryOp::Greater
        | BinaryOp::GreaterEqual => 3,
        BinaryOp::Add | BinaryOp::Subtract => 4,
        BinaryOp::Multiply | BinaryOp::Divide | BinaryOp::Remainder => 5,
    }
}

/// 식의 최대 중첩 깊이(괄호·단항·호출 인자·AST 깊이). 재귀 하강 parser와 writer의 stack을 묶습니다. debug 빌드 시험
/// thread의 기본 stack(2 MiB)에서 128단계 왕복이 넘치지 않음을 확인했고(192단계는 넘침), 그 절반을 상한으로 둡니다
/// (ADR-0161 결정 1).
pub const MAX_DEPTH: usize = 64;

const COMPARISON: u8 = 3;
const UNARY: u8 = 6;
const PRIMARY: u8 = 7;

/// 문자열 리터럴(`"…"`).
pub fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// enum 리터럴(`enum(<타입>) <variant>`).
fn enum_text(value: EnumValue) -> String {
    format!("enum({}) {}", value.enum_type(), value.variant())
}

/// 값 하나의 리터럴 token(불리언·문자열·enum은 이 문법, 그 밖은 `syntax`).
pub fn value_literal(value: &TypedValue, syntax: &dyn LiteralSyntax) -> Result<String, String> {
    Ok(match value {
        TypedValue::Boolean(true) => "true".to_owned(),
        TypedValue::Boolean(false) => "false".to_owned(),
        TypedValue::String(text) => quote(text),
        TypedValue::Enum(value) => enum_text(*value),
        other => syntax.format_value(other)?,
    })
}

/// 속성 경로 문장(`<root> 0x0108 … [3]`).
pub fn path_text(path: &PropertyPath) -> String {
    let mut out = path.root().to_string();
    for key in path.keys() {
        out.push_str(&format!(" 0x{:04x}", key.0));
    }
    match path.tail() {
        Some(PathSegment::Index(index)) => out.push_str(&format!(" [{index}]")),
        Some(PathSegment::Key(key)) => out.push_str(&format!(" [{}]", quote(key))),
        None => {}
    }
    out
}

/// 참조 문장(`{token …}` 등).
pub fn reference_text(target: &ReferenceTarget) -> String {
    match target {
        ReferenceTarget::Token(token) => format!("{{token {}}}", token.id()),
        ReferenceTarget::Property(path) => format!("{{property {}}}", path_text(path)),
        ReferenceTarget::ComponentProperty(id) => format!("{{component-property {id}}}"),
        ReferenceTarget::Environment(key) => match key_info(*key) {
            Some(info) => format!("{{env {}}}", info.name),
            None => format!("{{env {}}}", key.raw()),
        },
        ReferenceTarget::Context(id) => format!("{{context {id}}}"),
    }
}

struct Writer<'a> {
    ast: &'a ExpressionAst,
    syntax: &'a dyn LiteralSyntax,
    written: BTreeSet<ExprNodeId>,
    depth: usize,
}

impl<'a> Writer<'a> {
    fn node(&self, id: ExprNodeId) -> Result<&'a ExprNode, TextError> {
        self.ast
            .node(id)
            .ok_or_else(|| TextError::new(0, format!("AST에 없는 node {id}")))
    }

    fn child(&self, node: &ExprNode, slot: ChildSlot) -> Result<ExprNodeId, TextError> {
        node.child(slot)
            .ok_or_else(|| TextError::new(0, format!("{}의 {slot} slot이 비었습니다", node.id())))
    }

    fn literal(&self, literal: &Literal) -> Result<String, TextError> {
        match literal {
            Literal::Value(value) => {
                value_literal(value, self.syntax).map_err(|message| TextError::new(0, message))
            }
            Literal::Null(value_type) => Ok(format!("null({})", value_type.source_name())),
        }
    }

    /// node 하나를 씁니다. `context`는 둘러싼 연산의 수준과 오른쪽 피연산자인지 여부입니다.
    fn write(
        &mut self,
        id: ExprNodeId,
        expected: Option<ExprNodeId>,
        context: (u8, bool),
        out: &mut String,
    ) -> Result<(), TextError> {
        if self.written.contains(&id) {
            out.push('^');
            out.push_str(&id.to_string());
            return Ok(());
        }
        if self.depth >= MAX_DEPTH {
            return Err(TextError::new(
                0,
                format!("식이 {MAX_DEPTH}단계보다 깊습니다"),
            ));
        }
        self.depth += 1;
        let result = self.write_node(id, expected, context, out);
        self.depth -= 1;
        result
    }

    fn write_node(
        &mut self,
        id: ExprNodeId,
        expected: Option<ExprNodeId>,
        context: (u8, bool),
        out: &mut String,
    ) -> Result<(), TextError> {
        self.written.insert(id);
        let node = self.node(id)?;
        let annotate = expected.is_some_and(|expected| expected != id);
        let own = match node.payload() {
            NodePayload::Binary(op) => level(*op),
            NodePayload::Unary(_) => UNARY,
            _ => PRIMARY,
        };
        let (outer, right) = context;
        let grouped = annotate && own < PRIMARY
            || own < outer
            || own == outer && own < UNARY && (right || own == COMPARISON);
        if grouped {
            out.push('(');
        }
        match node.payload() {
            NodePayload::Literal(literal) => out.push_str(&self.literal(literal)?),
            NodePayload::Reference(target) => out.push_str(&reference_text(target)),
            NodePayload::Unary(op) => {
                out.push_str(match op {
                    UnaryOp::Negate => "-",
                    UnaryOp::Not => "not ",
                });
                let operand = self.child(node, ChildSlot::Operand)?;
                let mut inner = String::new();
                self.write(
                    operand,
                    Some(derived_child_id(id, ChildSlot::Operand)),
                    (UNARY, true),
                    &mut inner,
                )?;
                let starts_number = inner
                    .chars()
                    .next()
                    .is_some_and(|c| c == '-' || c == '.' || c.is_ascii_digit());
                if *op == UnaryOp::Negate && starts_number {
                    out.push('(');
                    out.push_str(&inner);
                    out.push(')');
                } else {
                    out.push_str(&inner);
                }
            }
            NodePayload::Binary(op) => {
                let lhs = self.child(node, ChildSlot::Lhs)?;
                let rhs = self.child(node, ChildSlot::Rhs)?;
                self.write(
                    lhs,
                    Some(derived_child_id(id, ChildSlot::Lhs)),
                    (own, false),
                    out,
                )?;
                out.push(' ');
                out.push_str(op.symbol());
                out.push(' ');
                self.write(
                    rhs,
                    Some(derived_child_id(id, ChildSlot::Rhs)),
                    (own, true),
                    out,
                )?;
            }
            NodePayload::Call(function) => {
                out.push_str(function.name());
                out.push('(');
                let arity = function.signature().arity();
                for index in 0..arity {
                    if index > 0 {
                        out.push_str(", ");
                    }
                    let slot = ChildSlot::Argument(u16::try_from(index).unwrap_or(u16::MAX));
                    let arg = self.child(node, slot)?;
                    self.write(arg, Some(derived_child_id(id, slot)), (0, false), out)?;
                }
                out.push(')');
            }
            NodePayload::If => {
                out.push_str("if(");
                for (index, slot) in [ChildSlot::Condition, ChildSlot::Then, ChildSlot::Else]
                    .into_iter()
                    .enumerate()
                {
                    if index > 0 {
                        out.push_str(", ");
                    }
                    let child = self.child(node, slot)?;
                    self.write(child, Some(derived_child_id(id, slot)), (0, false), out)?;
                }
                out.push(')');
            }
            NodePayload::Match(patterns) => {
                out.push_str("match(");
                let scrutinee = self.child(node, ChildSlot::Scrutinee)?;
                self.write(
                    scrutinee,
                    Some(derived_child_id(id, ChildSlot::Scrutinee)),
                    (0, false),
                    out,
                )?;
                for (index, pattern) in patterns.iter().enumerate() {
                    out.push_str(", ");
                    out.push_str(
                        &value_literal(pattern, self.syntax)
                            .map_err(|message| TextError::new(0, message))?,
                    );
                    out.push_str(" => ");
                    let slot = ChildSlot::Arm(u16::try_from(index).unwrap_or(u16::MAX));
                    let arm = self.child(node, slot)?;
                    self.write(arm, Some(derived_child_id(id, slot)), (0, false), out)?;
                }
                out.push_str(", else => ");
                let default = self.child(node, ChildSlot::Default)?;
                self.write(
                    default,
                    Some(derived_child_id(id, ChildSlot::Default)),
                    (0, false),
                    out,
                )?;
                out.push(')');
            }
        }
        if grouped {
            out.push(')');
        }
        if annotate {
            out.push('@');
            out.push_str(&id.to_string());
        }
        Ok(())
    }
}

/// AST를 정규 식 문장으로 씁니다. root id는 문장에 들어가지 않습니다(호출자가 따로 씀).
///
/// 쓴 문장을 다시 읽어 같은 AST가 되는지 확인합니다. `syntax`가 돌려준 리터럴이 경계 규칙을 어기거나 왕복하지
/// 않으면 오류입니다(손실 저장 없음).
pub fn format(ast: &ExpressionAst, syntax: &dyn LiteralSyntax) -> Result<String, TextError> {
    let mut writer = Writer {
        ast,
        syntax,
        written: BTreeSet::new(),
        depth: 0,
    };
    let mut out = String::new();
    writer.write(ast.root(), None, (0, false), &mut out)?;
    let read = parse(&out, ast.root(), syntax)?;
    if read != *ast {
        return Err(TextError::new(
            0,
            "식 문장으로 정확히 복원할 수 없는 리터럴이 있습니다",
        ));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------------------------
// 읽기
// ---------------------------------------------------------------------------------------------------------------

/// id를 정하기 전의 node.
#[derive(Debug)]
struct Parsed {
    at: usize,
    explicit: Option<ExprNodeId>,
    kind: ParsedKind,
}

#[derive(Debug)]
enum ParsedKind {
    Literal(Literal),
    Reference(ReferenceTarget),
    Unary(UnaryOp, Box<Parsed>),
    Binary(BinaryOp, Box<Parsed>, Box<Parsed>),
    Call(FunctionId, Vec<Parsed>),
    If(Box<Parsed>, Box<Parsed>, Box<Parsed>),
    Match(Box<Parsed>, Vec<(TypedValue, Parsed)>, Box<Parsed>),
    Shared(ExprNodeId),
}

/// 예약어(함수·생성자 리터럴 이름으로 쓰지 않음).
const KEYWORDS: [&str; 10] = [
    "true", "false", "null", "enum", "not", "and", "or", "if", "match", "else",
];

struct Parser<'a> {
    text: &'a str,
    at: usize,
    syntax: &'a dyn LiteralSyntax,
    depth: usize,
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '%' | '_')
}

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

impl Parser<'_> {
    fn error<T>(&self, message: impl Into<String>) -> Result<T, TextError> {
        Err(TextError::new(self.at, message))
    }

    fn rest(&self) -> &str {
        &self.text[self.at..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn peek_second(&self) -> Option<char> {
        self.rest().chars().nth(1)
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }

    fn skip_space(&mut self) {
        while self.peek().is_some_and(|c| c == ' ') {
            self.at += 1;
        }
    }

    fn expect(&mut self, token: &str) -> Result<(), TextError> {
        self.skip_space();
        if self.rest().starts_with(token) {
            self.at += token.len();
            Ok(())
        } else {
            self.error(format!("`{token}`가 와야 합니다"))
        }
    }

    /// `[A-Za-z_][A-Za-z0-9_]*`를 읽지 않고 봅니다.
    fn peek_name(&self) -> Option<&str> {
        let rest = self.rest();
        if !rest.chars().next().is_some_and(is_name_start) {
            return None;
        }
        let end = rest.find(|c: char| !is_name_char(c)).unwrap_or(rest.len());
        Some(&rest[..end])
    }

    /// 예약어 `word` 하나(뒤가 이름 글자가 아님)를 읽습니다.
    fn keyword(&mut self, word: &str) -> bool {
        self.skip_space();
        if self.peek_name() == Some(word) {
            self.at += word.len();
            true
        } else {
            false
        }
    }

    fn uuid(&mut self) -> Result<StableId, TextError> {
        let rest = self.rest();
        let end = rest
            .find(|c: char| !(c.is_ascii_hexdigit() || c == '-'))
            .unwrap_or(rest.len());
        let token = &rest[..end];
        match StableId::from_str(token) {
            Ok(id) => {
                self.at += end;
                Ok(id)
            }
            Err(_) => self.error(format!("UUID가 아닙니다: {token}")),
        }
    }

    fn u32(&mut self) -> Result<u32, TextError> {
        let rest = self.rest();
        let end = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        let token = &rest[..end];
        match parse_canonical_u32(token) {
            Some(value) => {
                self.at += end;
                Ok(value)
            }
            None => self.error(format!("10진 u32가 아닙니다: {token}")),
        }
    }

    fn string(&mut self) -> Result<String, TextError> {
        if self.bump() != Some('"') {
            return self.error("문자열은 `\"`로 시작합니다");
        }
        let mut out = String::new();
        loop {
            match self.bump() {
                None => return self.error("문자열이 닫히지 않았습니다"),
                Some('"') => return Ok(out),
                Some('\\') => match self.bump() {
                    Some('\\') => out.push('\\'),
                    Some('"') => out.push('"'),
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('u') => {
                        self.expect("{")?;
                        let rest = self.rest();
                        let end = rest.find('}').unwrap_or(rest.len());
                        let code = u32::from_str_radix(&rest[..end], 16)
                            .ok()
                            .and_then(char::from_u32);
                        let Some(c) = code else {
                            return self.error("`\\u{…}`가 문자가 아닙니다");
                        };
                        self.at += end;
                        self.expect("}")?;
                        out.push(c);
                    }
                    _ => return self.error("모르는 escape"),
                },
                Some(c) => out.push(c),
            }
        }
    }

    /// 괄호 묶음(`(` … `)`)의 끝 위치. 문자열 안 괄호는 세지 않습니다.
    fn group_end(&self, start: usize) -> Result<usize, TextError> {
        let mut depth = 0usize;
        let mut in_string = false;
        let mut escaped = false;
        for (offset, c) in self.text[start..].char_indices() {
            if in_string {
                match (escaped, c) {
                    (true, _) => escaped = false,
                    (false, '\\') => escaped = true,
                    (false, '"') => in_string = false,
                    _ => {}
                }
                continue;
            }
            match c {
                '"' => in_string = true,
                '(' => depth += 1,
                ')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Ok(start + offset + 1);
                    }
                }
                _ => {}
            }
        }
        Err(TextError::new(start, "괄호가 닫히지 않았습니다"))
    }

    fn syntax_value(&self, start: usize, token: &str) -> Result<TypedValue, TextError> {
        self.syntax
            .parse_value(token)
            .map_err(|message| TextError::new(start, format!("{token}: {message}")))
    }

    /// 리터럴 하나(match pattern 자리이거나 primary의 리터럴). 리터럴이 아니면 `None`.
    fn literal(&mut self) -> Result<Option<Literal>, TextError> {
        self.skip_space();
        let start = self.at;
        let Some(first) = self.peek() else {
            return Ok(None);
        };
        let numeric = first.is_ascii_digit()
            || first == '.'
            || first == '#'
            || first == '-'
                && self
                    .peek_second()
                    .is_some_and(|c| c.is_ascii_digit() || c == '.');
        if numeric {
            self.bump();
            while self.peek().is_some_and(is_word_char) {
                self.bump();
            }
            let token = &self.text[start..self.at];
            return Ok(Some(Literal::Value(self.syntax_value(start, token)?)));
        }
        if first == '"' {
            return Ok(Some(Literal::Value(TypedValue::String(self.string()?))));
        }
        let Some(name) = self.peek_name() else {
            return Ok(None);
        };
        match name {
            "true" | "false" => {
                let value = name == "true";
                self.at += name.len();
                Ok(Some(Literal::Value(TypedValue::Boolean(value))))
            }
            "null" => {
                self.at += name.len();
                self.expect("(")?;
                let rest = self.rest();
                let end = rest.find(')').unwrap_or(rest.len());
                // enum(…) 안의 `)`까지 포함합니다.
                let end = if rest.starts_with("enum(") {
                    rest[end + 1..]
                        .find(')')
                        .map_or(rest.len(), |more| end + 1 + more)
                } else {
                    end
                };
                let name = &rest[..end];
                let Some(value_type) = ExpressionType::from_source_name(name) else {
                    return self.error(format!("모르는 타입 이름 {name}"));
                };
                self.at += end;
                self.expect(")")?;
                Ok(Some(Literal::Null(value_type)))
            }
            "enum" => {
                self.at += name.len();
                self.expect("(")?;
                let enum_type = self.u32()?;
                self.expect(")")?;
                if self.bump() != Some(' ') {
                    return self.error("enum 리터럴은 `enum(<타입>) <variant>`입니다");
                }
                let variant = self.u32()?;
                Ok(Some(Literal::Value(TypedValue::Enum(EnumValue::new(
                    enum_type, variant,
                )))))
            }
            _ if KEYWORDS.contains(&name) || FunctionId::from_name(name).is_ok() => Ok(None),
            _ => {
                let after = self.at + name.len();
                if !self.text[after..].starts_with('(') {
                    return Ok(None);
                }
                let end = self.group_end(after)?;
                let token = &self.text[start..end];
                let value = self.syntax_value(start, token)?;
                self.at = end;
                Ok(Some(Literal::Value(value)))
            }
        }
    }

    fn reference(&mut self) -> Result<ReferenceTarget, TextError> {
        self.expect("{")?;
        let start = self.at;
        let Some(kind) = self.peek_name_or_dash() else {
            return self.error("참조 종류가 와야 합니다");
        };
        self.at += kind.len();
        if self.bump() != Some(' ') {
            return self.error("참조 종류 뒤에는 공백 하나가 옵니다");
        }
        let target = match kind.as_str() {
            "token" => ReferenceTarget::Token(TokenRef::new(self.uuid()?)),
            "component-property" => ReferenceTarget::ComponentProperty(self.uuid()?),
            "context" => ReferenceTarget::Context(self.uuid()?),
            "env" => {
                if self.peek().is_some_and(|c| c.is_ascii_digit()) {
                    let raw = self.u32()?;
                    let key = EnvironmentKey::new(raw);
                    if key_info(key).is_some() {
                        return self.error("등록된 환경 입력은 이름으로 씁니다");
                    }
                    ReferenceTarget::Environment(key)
                } else {
                    let Some(name) = self.peek_name().map(str::to_owned) else {
                        return self.error("환경 입력 이름이 와야 합니다");
                    };
                    let Some(key) = key_by_name(&name) else {
                        return self.error(format!("모르는 환경 입력 {name}"));
                    };
                    self.at += name.len();
                    ReferenceTarget::Environment(key)
                }
            }
            "property" => ReferenceTarget::Property(self.path()?),
            other => {
                return Err(TextError::new(start, format!("모르는 참조 종류 {other}")));
            }
        };
        if self.bump() != Some('}') {
            return self.error("참조는 `}`로 닫습니다");
        }
        Ok(target)
    }

    fn peek_name_or_dash(&self) -> Option<String> {
        let rest = self.rest();
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
            .unwrap_or(rest.len());
        (end > 0).then(|| rest[..end].to_owned())
    }

    fn path(&mut self) -> Result<PropertyPath, TextError> {
        let mut path = PropertyPath::new(self.uuid()?);
        while self.rest().starts_with(" 0x") {
            self.at += 3;
            let rest = self.rest();
            let end = rest
                .find(|c: char| !c.is_ascii_hexdigit())
                .unwrap_or(rest.len());
            let Ok(key) = u32::from_str_radix(&rest[..end], 16) else {
                return self.error("속성 key는 16진 수입니다");
            };
            self.at += end;
            path = path.push(PropertyKey(key));
        }
        if self.rest().starts_with(" [") {
            self.at += 2;
            if self.peek() == Some('"') {
                let key = self.string()?;
                path = path.with_key_segment(&key);
            } else {
                path = path.with_index(self.u32()?);
            }
            if self.bump() != Some(']') {
                return self.error("경로 끝은 `]`로 닫습니다");
            }
        }
        Ok(path)
    }

    fn primary(&mut self) -> Result<Parsed, TextError> {
        self.skip_space();
        let at = self.at;
        let make = |kind| Parsed {
            at,
            explicit: None,
            kind,
        };
        match self.peek() {
            None => return self.error("식이 끝났습니다"),
            Some('(') => {
                self.bump();
                let inner = self.expression()?;
                self.expect(")")?;
                return Ok(inner);
            }
            Some('{') => return Ok(make(ParsedKind::Reference(self.reference()?))),
            Some('^') => {
                self.bump();
                return Ok(make(ParsedKind::Shared(ExprNodeId::new(self.uuid()?))));
            }
            _ => {}
        }
        if let Some(literal) = self.literal()? {
            return Ok(make(ParsedKind::Literal(literal)));
        }
        let Some(name) = self.peek_name().map(str::to_owned) else {
            return self.error("식이 와야 합니다");
        };
        self.at += name.len();
        match name.as_str() {
            "if" => {
                self.expect("(")?;
                let condition = self.expression()?;
                self.expect(",")?;
                let then_branch = self.expression()?;
                self.expect(",")?;
                let else_branch = self.expression()?;
                self.expect(")")?;
                Ok(make(ParsedKind::If(
                    Box::new(condition),
                    Box::new(then_branch),
                    Box::new(else_branch),
                )))
            }
            "match" => {
                self.expect("(")?;
                let scrutinee = self.expression()?;
                let mut arms = Vec::new();
                loop {
                    self.expect(",")?;
                    if self.keyword("else") {
                        self.expect("=>")?;
                        let default = self.expression()?;
                        self.expect(")")?;
                        if arms.is_empty() {
                            return self.error("match에는 arm이 하나 이상 있어야 합니다");
                        }
                        return Ok(make(ParsedKind::Match(
                            Box::new(scrutinee),
                            arms,
                            Box::new(default),
                        )));
                    }
                    let pattern = match self.literal()? {
                        Some(Literal::Value(value)) => value,
                        _ => return self.error("match pattern은 값 리터럴입니다"),
                    };
                    self.expect("=>")?;
                    arms.push((pattern, self.expression()?));
                }
            }
            other => {
                let Ok(function) = FunctionId::from_name(other) else {
                    return Err(TextError::new(at, format!("모르는 이름 {other}")));
                };
                self.expect("(")?;
                let mut args = Vec::new();
                self.skip_space();
                if self.peek() != Some(')') {
                    loop {
                        args.push(self.expression()?);
                        self.skip_space();
                        if self.peek() == Some(',') {
                            self.bump();
                        } else {
                            break;
                        }
                    }
                }
                self.expect(")")?;
                if args.len() != function.signature().arity() {
                    return Err(TextError::new(
                        at,
                        format!(
                            "{other}에는 인자 {}개가 필요합니다",
                            function.signature().arity()
                        ),
                    ));
                }
                Ok(make(ParsedKind::Call(function, args)))
            }
        }
    }

    fn postfix(&mut self) -> Result<Parsed, TextError> {
        let mut node = self.primary()?;
        if self.peek() == Some('@') {
            self.bump();
            if matches!(node.kind, ParsedKind::Shared(_)) || node.explicit.is_some() {
                return self.error("이 node에는 id를 붙일 수 없습니다");
            }
            node.explicit = Some(ExprNodeId::new(self.uuid()?));
        }
        Ok(node)
    }

    fn unary(&mut self) -> Result<Parsed, TextError> {
        self.skip_space();
        let at = self.at;
        if self.peek() == Some('-')
            && !self
                .peek_second()
                .is_some_and(|c| c.is_ascii_digit() || c == '.')
        {
            self.bump();
            let operand = self.nested(Self::unary)?;
            return Ok(Parsed {
                at,
                explicit: None,
                kind: ParsedKind::Unary(UnaryOp::Negate, Box::new(operand)),
            });
        }
        if self.keyword("not") {
            let operand = self.nested(Self::unary)?;
            return Ok(Parsed {
                at,
                explicit: None,
                kind: ParsedKind::Unary(UnaryOp::Not, Box::new(operand)),
            });
        }
        self.at = at;
        self.postfix()
    }

    /// 다음 이항 연산자(읽지 않음)와 그 길이.
    fn peek_operator(&mut self) -> Option<(BinaryOp, usize)> {
        self.skip_space();
        let rest = self.rest();
        let word = |w: &str| {
            rest.starts_with(w) && !rest[w.len()..].chars().next().is_some_and(is_name_char)
        };
        let found = if word("or") {
            (BinaryOp::Or, 2)
        } else if word("and") {
            (BinaryOp::And, 3)
        } else if rest.starts_with("==") {
            (BinaryOp::Equal, 2)
        } else if rest.starts_with("!=") {
            (BinaryOp::NotEqual, 2)
        } else if rest.starts_with("<=") {
            (BinaryOp::LessEqual, 2)
        } else if rest.starts_with(">=") {
            (BinaryOp::GreaterEqual, 2)
        } else if rest.starts_with('<') {
            (BinaryOp::Less, 1)
        } else if rest.starts_with('>') {
            (BinaryOp::Greater, 1)
        } else if rest.starts_with('+') {
            (BinaryOp::Add, 1)
        } else if rest.starts_with('-') {
            (BinaryOp::Subtract, 1)
        } else if rest.starts_with('*') {
            (BinaryOp::Multiply, 1)
        } else if rest.starts_with('/') {
            (BinaryOp::Divide, 1)
        } else if rest.starts_with('%') {
            (BinaryOp::Remainder, 1)
        } else {
            return None;
        };
        Some(found)
    }

    /// 결합 수준 `min` 이상의 이항 연산을 읽습니다(precedence climbing). 왼쪽 결합 연산 줄은 반복으로 읽어 재귀가
    /// 깊어지지 않습니다. 비교는 이어 쓰지 않습니다.
    fn binary(&mut self, min: u8) -> Result<Parsed, TextError> {
        let mut lhs = self.unary()?;
        let mut compared = false;
        while let Some((op, len)) = self.peek_operator() {
            let own = level(op);
            if own < min {
                break;
            }
            if own == COMPARISON && compared {
                return self.error("비교 연산은 이어 쓰지 않습니다(괄호로 묶습니다)");
            }
            let at = self.at;
            self.at += len;
            let rhs = self.binary(own + 1)?;
            compared = own == COMPARISON;
            lhs = Parsed {
                at,
                explicit: None,
                kind: ParsedKind::Binary(op, Box::new(lhs), Box::new(rhs)),
            };
        }
        Ok(lhs)
    }

    fn expression(&mut self) -> Result<Parsed, TextError> {
        if self.depth >= MAX_DEPTH {
            return self.error(format!("식이 {MAX_DEPTH}단계보다 깊습니다"));
        }
        self.depth += 1;
        let result = self.binary(1);
        self.depth -= 1;
        result
    }

    /// 중첩 한 단계를 셉니다([`MAX_DEPTH`]).
    fn nested(
        &mut self,
        inner: impl FnOnce(&mut Self) -> Result<Parsed, TextError>,
    ) -> Result<Parsed, TextError> {
        if self.depth >= MAX_DEPTH {
            return self.error(format!("식이 {MAX_DEPTH}단계보다 깊습니다"));
        }
        self.depth += 1;
        let result = inner(self);
        self.depth -= 1;
        result
    }
}

/// id를 정해 AST node를 만듭니다(전위 순서).
fn assign(
    parsed: Parsed,
    id: ExprNodeId,
    nodes: &mut Vec<ExprNode>,
) -> Result<ExprNodeId, TextError> {
    let child = |parsed: Parsed, slot: ChildSlot, nodes: &mut Vec<ExprNode>| {
        let target = match &parsed.kind {
            ParsedKind::Shared(shared) => return Ok(ChildRef::new(slot, *shared)),
            _ => parsed
                .explicit
                .unwrap_or_else(|| derived_child_id(id, slot)),
        };
        assign(parsed, target, nodes).map(|target| ChildRef::new(slot, target))
    };
    let at = nodes.len();
    // 자리를 먼저 잡아 전위 순서를 지킵니다.
    nodes.push(ExprNode::literal(id, TypedValue::Boolean(false)));
    let (payload, children) = match parsed.kind {
        ParsedKind::Literal(literal) => (NodePayload::Literal(literal), Vec::new()),
        ParsedKind::Reference(target) => (NodePayload::Reference(target), Vec::new()),
        ParsedKind::Unary(op, operand) => (
            NodePayload::Unary(op),
            vec![child(*operand, ChildSlot::Operand, nodes)?],
        ),
        ParsedKind::Binary(op, lhs, rhs) => (
            NodePayload::Binary(op),
            vec![
                child(*lhs, ChildSlot::Lhs, nodes)?,
                child(*rhs, ChildSlot::Rhs, nodes)?,
            ],
        ),
        ParsedKind::Call(function, args) => {
            let mut children = Vec::with_capacity(args.len());
            for (index, arg) in args.into_iter().enumerate() {
                let slot = ChildSlot::Argument(u16::try_from(index).unwrap_or(u16::MAX));
                children.push(child(arg, slot, nodes)?);
            }
            (NodePayload::Call(function), children)
        }
        ParsedKind::If(condition, then_branch, else_branch) => (
            NodePayload::If,
            vec![
                child(*condition, ChildSlot::Condition, nodes)?,
                child(*then_branch, ChildSlot::Then, nodes)?,
                child(*else_branch, ChildSlot::Else, nodes)?,
            ],
        ),
        ParsedKind::Match(scrutinee, arms, default) => {
            let mut children = vec![child(*scrutinee, ChildSlot::Scrutinee, nodes)?];
            let mut patterns = Vec::with_capacity(arms.len());
            for (index, (pattern, arm)) in arms.into_iter().enumerate() {
                patterns.push(pattern);
                let slot = ChildSlot::Arm(u16::try_from(index).unwrap_or(u16::MAX));
                children.push(child(arm, slot, nodes)?);
            }
            children.push(child(*default, ChildSlot::Default, nodes)?);
            (NodePayload::Match(patterns), children)
        }
        ParsedKind::Shared(_) => {
            return Err(TextError::new(
                parsed.at,
                "공유 node 참조는 root가 될 수 없습니다",
            ))
        }
    };
    nodes[at] = ExprNode::new(id, payload, children);
    Ok(id)
}

fn ast_error(error: AstError) -> TextError {
    TextError::new(0, format!("AST 구조 오류: {error}"))
}

/// 식 문장을 읽습니다. `root`가 root node id입니다. 공백 차이는 받습니다(정규형 검사는 [`parse_canonical`]).
pub fn parse(
    text: &str,
    root: ExprNodeId,
    syntax: &dyn LiteralSyntax,
) -> Result<ExpressionAst, TextError> {
    let mut parser = Parser {
        text,
        at: 0,
        syntax,
        depth: 0,
    };
    let parsed = parser.expression()?;
    parser.skip_space();
    if parser.at != text.len() {
        return parser.error("식 뒤에 남은 글자가 있습니다");
    }
    if parsed.explicit.is_some_and(|explicit| explicit != root) {
        return Err(TextError::new(
            parsed.at,
            "root node id는 문장 밖에서 정합니다",
        ));
    }
    let mut nodes = Vec::new();
    assign(parsed, root, &mut nodes)?;
    ExpressionAst::new(root, nodes).map_err(ast_error)
}

/// 값 리터럴 하나([`value_literal`]의 역). 정규형이어야 합니다(다시 쓴 token이 입력과 같음).
pub fn parse_value_literal(
    text: &str,
    syntax: &dyn LiteralSyntax,
) -> Result<TypedValue, TextError> {
    let mut parser = Parser {
        text,
        at: 0,
        syntax,
        depth: 0,
    };
    let value = match parser.literal()? {
        Some(Literal::Value(value)) if parser.at == text.len() => value,
        _ => return Err(TextError::new(0, format!("값 리터럴이 아닙니다: {text}"))),
    };
    let canonical = value_literal(&value, syntax).map_err(|message| TextError::new(0, message))?;
    if canonical != text {
        return Err(TextError::new(
            0,
            format!("정규 리터럴 `{canonical}`이어야 합니다"),
        ));
    }
    Ok(value)
}

/// 속성 경로 문장 하나([`path_text`]의 역). 정규형이어야 합니다.
pub fn parse_path_text(text: &str) -> Result<PropertyPath, TextError> {
    struct NoLiterals;
    impl LiteralSyntax for NoLiterals {
        fn format_value(&self, _: &TypedValue) -> Result<String, String> {
            Err("경로에는 리터럴이 없습니다".into())
        }
        fn parse_value(&self, _: &str) -> Result<TypedValue, String> {
            Err("경로에는 리터럴이 없습니다".into())
        }
    }
    let mut parser = Parser {
        text,
        at: 0,
        syntax: &NoLiterals,
        depth: 0,
    };
    let path = parser.path()?;
    if parser.at != text.len() || path_text(&path) != text {
        return Err(TextError::new(
            parser.at,
            format!("속성 경로 문장이 아닙니다: {text}"),
        ));
    }
    Ok(path)
}

/// 정규형 식 문장만 읽습니다: 읽은 AST를 다시 쓴 문장이 입력과 같아야 합니다.
pub fn parse_canonical(
    text: &str,
    root: ExprNodeId,
    syntax: &dyn LiteralSyntax,
) -> Result<ExpressionAst, TextError> {
    let ast = parse(text, root, syntax)?;
    let canonical = format(&ast, syntax)?;
    if canonical != text {
        return Err(TextError::new(
            0,
            format!("정규 식 문장 `{canonical}`이어야 합니다"),
        ));
    }
    Ok(ast)
}

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;
