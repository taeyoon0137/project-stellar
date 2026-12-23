//! Expression AST 직렬화 — node 형식(VIII.2.2)과 canonical AST 형식(VIII.2.5).
//!
//! canonical primitive 규칙(V.1.1: 다중 바이트 little-endian, 고정 폭 정수, `u32` LE 길이 프리픽스)을
//! 따르는 binary 형식입니다. 리터럴 값은 `TypedValue`의 안정 직렬화(III.3.5)를 길이 프리픽스 blob으로
//! 감싸 그대로 씁니다.
//!
//! **canonical AST**는 node를 map·삽입 순서가 아니라 root에서 시작하는 **child slot 순서 전위 순회**
//! 순서로 기록합니다. 공유(DAG) node는 처음 방문할 때 한 번만 기록하고, 이후에는 child 참조의 ID로만
//! 가리킵니다. 따라서 GUI가 node를 만든 순서·child를 연결한 순서와 무관하게 같은 AST는 같은 bytes가
//! 됩니다. 디코더는 다시 직렬화한 bytes가 입력과 같을 때만 받아들여(비-canonical 순서 거부) 한 AST에
//! 한 표현만 존재하게 합니다.
//!
//! ```text
//! ast       := version:u16 (= 1) ++ node_count:u32 ++ node*   (첫 node = root, 전위 slot 순서)
//! node      := id[16] ++ op[3] ++ payload ++ child_count:u32 ++ child*
//! op        := kind:u8 ++ operand:u16            (ExpressionOp::encode, VIII.1.5)
//! child     := slot_tag:u8 ++ slot_index:u16 ++ target_id[16]   (slot 오름차순, 중복 없음)
//! payload   := Literal   : 0x01 ++ blob(TypedValue) | 0x02 ++ type
//!            | Reference : 0x01 ++ token_id[16]
//!                        | 0x02 ++ blob(PropertyPath canonical bytes)
//!                        | 0x03 ++ component_property_id[16]
//!                        | 0x04 ++ environment_key:u32
//!                        | 0x05 ++ context_key_id[16]   (XXX.7.3, ADR-0099)
//!            | Match     : pattern_count:u32 ++ blob(TypedValue)*
//!            | 그 외      : 없음
//! type      := value_tag:u8 (TypedValue type tag 0x01~0x0D) [++ enum_type:u32 (Enum일 때)]
//! blob      := len:u32 ++ bytes
//! ```
//!
//! 디코더는 닫힌 연산 집합(VIII.1.5) 밖의 연산, 미지 tag, 길이 초과·잉여 bytes, 비정렬 child를 모두
//! 오류로 거부하며 panic하지 않습니다. 길이 프리픽스는 남은 입력 길이를 넘으면 할당 전에 거부합니다.

use std::fmt;

use stellar_core_types::ids::StableId;
use stellar_core_types::property::{PropertyKey, PropertyPath};
use stellar_core_types::reference::TokenRef;
use stellar_core_types::typed_value::{TypedValue, ValueDecodeError};

use crate::ast::{
    AstError, ChildRef, ChildSlot, EnvironmentKey, ExprNode, ExprNodeId, ExpressionAst, Literal,
    NodePayload, ReferenceTarget,
};
use crate::ops::{ClosedOpError, ExpressionOp};
use crate::types::{EnumTypeId, ExpressionType};

/// 직렬화·역직렬화 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodecError {
    /// 입력이 도중에 끊겼거나 길이 프리픽스가 남은 입력보다 깁니다.
    Truncated,
    /// 값을 다 읽은 뒤 잉여 bytes가 있습니다.
    TrailingBytes,
    /// 길이가 `u32` 범위를 넘어 기록할 수 없습니다.
    LengthOverflow,
    /// 닫힌 연산 집합 밖의 연산(VIII.1.5).
    Op(ClosedOpError),
    /// 미지 리터럴 tag.
    UnknownLiteralTag(u8),
    /// 미지 값 타입 tag.
    UnknownTypeTag(u8),
    /// 미지 참조 종류 tag.
    UnknownReferenceKind(u8),
    /// 미지 child slot.
    UnknownSlot {
        /// slot tag.
        tag: u8,
        /// slot index.
        index: u16,
    },
    /// 리터럴·pattern 값 디코드 실패.
    Value(ValueDecodeError),
    /// PropertyPath bytes가 canonical 형식이 아닙니다.
    InvalidPropertyPath,
    /// child가 slot 오름차순이 아니거나 같은 slot이 반복되거나, 값 bytes가 canonical 형식이 아닙니다
    /// (예: `-0.0`). AST 형식에서는 node 기록 순서가 canonical 전위 순서가 아닌 경우도 포함합니다.
    NonCanonical,
    /// 지원하지 않는 AST 형식 버전(VIII.2.5).
    UnsupportedVersion(u16),
    /// node가 없는 AST(VIII.2.5).
    EmptyAst,
    /// 디코드한 node들이 AST 구조 검증을 통과하지 못했습니다(VIII.2.5).
    Ast(AstError),
}

impl fmt::Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CodecError::Truncated => f.write_str("입력이 도중에 끊겼습니다"),
            CodecError::TrailingBytes => f.write_str("잉여 bytes가 남았습니다"),
            CodecError::LengthOverflow => f.write_str("길이가 u32 범위를 넘습니다"),
            CodecError::Op(err) => write!(f, "연산 디코드 실패: {err}"),
            CodecError::UnknownLiteralTag(tag) => write!(f, "미지 리터럴 tag: 0x{tag:02X}"),
            CodecError::UnknownTypeTag(tag) => write!(f, "미지 값 타입 tag: 0x{tag:02X}"),
            CodecError::UnknownReferenceKind(tag) => write!(f, "미지 참조 종류: 0x{tag:02X}"),
            CodecError::UnknownSlot { tag, index } => {
                write!(f, "미지 child slot: tag 0x{tag:02X}, index {index}")
            }
            CodecError::Value(err) => write!(f, "값 디코드 실패: {err}"),
            CodecError::InvalidPropertyPath => {
                f.write_str("PropertyPath bytes가 canonical이 아닙니다")
            }
            CodecError::NonCanonical => {
                f.write_str("canonical 형식이 아닙니다(child 순서·값 bytes)")
            }
            CodecError::UnsupportedVersion(version) => {
                write!(f, "지원하지 않는 AST 형식 버전: {version}")
            }
            CodecError::EmptyAst => f.write_str("node가 없는 AST입니다"),
            CodecError::Ast(err) => write!(f, "AST 구조 오류: {err}"),
        }
    }
}

impl std::error::Error for CodecError {}

const LITERAL_VALUE: u8 = 0x01;
const LITERAL_NULL: u8 = 0x02;

/// 값 타입의 안정 tag. `TypedValue` type tag(III.3.5)와 같은 번호입니다.
pub const fn value_type_tag(value_type: ExpressionType) -> u8 {
    match value_type {
        ExpressionType::Boolean => 0x01,
        ExpressionType::Number => 0x02,
        ExpressionType::String => 0x03,
        ExpressionType::Enum(_) => 0x04,
        ExpressionType::Length => 0x05,
        ExpressionType::Percentage => 0x06,
        ExpressionType::Angle => 0x07,
        ExpressionType::Duration => 0x08,
        ExpressionType::Color => 0x09,
        ExpressionType::Gradient => 0x0A,
        ExpressionType::Shadow => 0x0B,
        ExpressionType::Typography => 0x0C,
        ExpressionType::ResourceRef => 0x0D,
    }
}

impl ExprNode {
    /// node를 binary로 직렬화합니다(VIII.2.2).
    pub fn to_bytes(&self) -> Result<Vec<u8>, CodecError> {
        let mut out = Vec::new();
        write_node(&mut out, self)?;
        Ok(out)
    }

    /// [`ExprNode::to_bytes`]의 역. 입력 전체를 정확히 소비해야 합니다.
    pub fn from_bytes(bytes: &[u8]) -> Result<ExprNode, CodecError> {
        let mut reader = Reader::new(bytes);
        let node = read_node(&mut reader)?;
        reader.finish()?;
        Ok(node)
    }
}

/// canonical AST 형식 버전(VIII.2.5).
pub const AST_FORMAT_VERSION: u16 = 1;

impl ExpressionAst {
    /// canonical 순서: root에서 child slot 순서로 전위 순회하며 처음 방문한 순서(VIII.2.5).
    ///
    /// 공유 node는 한 번만 나타납니다. 명시적 stack을 쓰므로 깊은 AST에서도 재귀하지 않습니다.
    pub fn canonical_order(&self) -> Vec<ExprNodeId> {
        let mut order = Vec::with_capacity(self.len());
        let mut seen = std::collections::BTreeSet::new();
        let mut stack = vec![self.root()];
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            order.push(id);
            if let Some(node) = self.node(id) {
                stack.extend(
                    node.children()
                        .iter()
                        .rev()
                        .map(|child| child.target)
                        .filter(|target| !seen.contains(target)),
                );
            }
        }
        order
    }

    /// canonical AST bytes(VIII.2.5). 삽입·연결 순서와 무관하게 같은 AST는 같은 bytes입니다.
    pub fn to_canonical_bytes(&self) -> Result<Vec<u8>, CodecError> {
        let mut out = Vec::new();
        out.extend_from_slice(&AST_FORMAT_VERSION.to_le_bytes());
        let order = self.canonical_order();
        write_len(&mut out, order.len())?;
        for id in order {
            if let Some(node) = self.node(id) {
                write_node(&mut out, node)?;
            }
        }
        Ok(out)
    }

    /// [`ExpressionAst::to_canonical_bytes`]의 역(VIII.2.5).
    ///
    /// 각 node는 닫힌 연산 집합·payload 규칙으로 디코드하고(VIII.2.2), 전체는 AST 구조 검증(ID 유일성,
    /// slot 구성, 도달성, cycle 금지)을 거칩니다. 다시 직렬화한 bytes가 입력과 다르면(비-canonical node
    /// 순서) 거부합니다.
    pub fn from_canonical_bytes(bytes: &[u8]) -> Result<ExpressionAst, CodecError> {
        let mut reader = Reader::new(bytes);
        let version = reader.u16()?;
        if version != AST_FORMAT_VERSION {
            return Err(CodecError::UnsupportedVersion(version));
        }
        let count = reader.u32()?;
        if count == 0 {
            return Err(CodecError::EmptyAst);
        }
        let mut nodes = Vec::new();
        for _ in 0..count {
            nodes.push(read_node(&mut reader)?);
        }
        reader.finish()?;
        let root = nodes
            .first()
            .map(ExprNode::id)
            .ok_or(CodecError::EmptyAst)?;
        let ast = ExpressionAst::new(root, nodes).map_err(CodecError::Ast)?;
        if ast.to_canonical_bytes()? != bytes {
            return Err(CodecError::NonCanonical);
        }
        Ok(ast)
    }
}

/// node 하나를 기록합니다.
///
/// 같은 slot이 두 번 이상 있는 node(구조 검증을 통과할 수 없는 node)는 [`CodecError::NonCanonical`]로 거부합니다.
/// decoder가 거부할 bytes를 만들지 않아, 직렬화에 성공한 node는 항상 같은 node로 복원됩니다(XVI.6.4).
pub(crate) fn write_node(out: &mut Vec<u8>, node: &ExprNode) -> Result<(), CodecError> {
    // children은 생성 시 정렬되므로 인접 slot만 비교하면 중복을 찾습니다.
    if node
        .children()
        .windows(2)
        .any(|pair| pair[0].slot >= pair[1].slot)
    {
        return Err(CodecError::NonCanonical);
    }
    out.extend_from_slice(&node.id().stable_id().to_bytes());
    out.extend_from_slice(&node.op().encode());
    match node.payload() {
        NodePayload::Literal(Literal::Value(value)) => {
            out.push(LITERAL_VALUE);
            write_blob(out, &value.to_bytes())?;
        }
        NodePayload::Literal(Literal::Null(value_type)) => {
            out.push(LITERAL_NULL);
            write_type(out, *value_type);
        }
        NodePayload::Reference(target) => write_reference(out, target)?,
        NodePayload::Match(patterns) => {
            write_len(out, patterns.len())?;
            for pattern in patterns {
                write_blob(out, &pattern.to_bytes())?;
            }
        }
        NodePayload::Unary(_) | NodePayload::Binary(_) | NodePayload::Call(_) | NodePayload::If => {
        }
    }
    write_len(out, node.children().len())?;
    for child in node.children() {
        out.push(child.slot.tag());
        out.extend_from_slice(&child.slot.index().to_le_bytes());
        out.extend_from_slice(&child.target.stable_id().to_bytes());
    }
    Ok(())
}

/// node 하나를 읽습니다.
pub(crate) fn read_node(reader: &mut Reader<'_>) -> Result<ExprNode, CodecError> {
    let id = ExprNodeId::new(reader.stable_id()?);
    let op =
        ExpressionOp::decode(reader.take(ExpressionOp::ENCODED_LEN)?).map_err(CodecError::Op)?;
    let payload = match op {
        ExpressionOp::Literal => match reader.u8()? {
            LITERAL_VALUE => NodePayload::Literal(Literal::Value(read_value(reader)?)),
            LITERAL_NULL => NodePayload::Literal(Literal::Null(read_type(reader)?)),
            other => return Err(CodecError::UnknownLiteralTag(other)),
        },
        ExpressionOp::Reference => NodePayload::Reference(read_reference(reader)?),
        ExpressionOp::Unary(op) => NodePayload::Unary(op),
        ExpressionOp::Binary(op) => NodePayload::Binary(op),
        ExpressionOp::Call(function) => NodePayload::Call(function),
        ExpressionOp::If => NodePayload::If,
        ExpressionOp::Match => {
            let count = reader.u32()?;
            let mut patterns = Vec::new();
            for _ in 0..count {
                patterns.push(read_value(reader)?);
            }
            NodePayload::Match(patterns)
        }
    };
    let child_count = reader.u32()?;
    let mut children: Vec<ChildRef> = Vec::new();
    for _ in 0..child_count {
        let tag = reader.u8()?;
        let index = reader.u16()?;
        let slot =
            ChildSlot::from_parts(tag, index).ok_or(CodecError::UnknownSlot { tag, index })?;
        let target = ExprNodeId::new(reader.stable_id()?);
        if children.last().is_some_and(|last| last.slot >= slot) {
            return Err(CodecError::NonCanonical);
        }
        children.push(ChildRef::new(slot, target));
    }
    Ok(ExprNode::new(id, payload, children))
}

fn write_type(out: &mut Vec<u8>, value_type: ExpressionType) {
    out.push(value_type_tag(value_type));
    if let ExpressionType::Enum(enum_type) = value_type {
        out.extend_from_slice(&enum_type.raw().to_le_bytes());
    }
}

fn read_type(reader: &mut Reader<'_>) -> Result<ExpressionType, CodecError> {
    let tag = reader.u8()?;
    Ok(match tag {
        0x01 => ExpressionType::Boolean,
        0x02 => ExpressionType::Number,
        0x03 => ExpressionType::String,
        0x04 => ExpressionType::Enum(EnumTypeId::new(reader.u32()?)),
        0x05 => ExpressionType::Length,
        0x06 => ExpressionType::Percentage,
        0x07 => ExpressionType::Angle,
        0x08 => ExpressionType::Duration,
        0x09 => ExpressionType::Color,
        0x0A => ExpressionType::Gradient,
        0x0B => ExpressionType::Shadow,
        0x0C => ExpressionType::Typography,
        0x0D => ExpressionType::ResourceRef,
        other => return Err(CodecError::UnknownTypeTag(other)),
    })
}

fn write_reference(out: &mut Vec<u8>, target: &ReferenceTarget) -> Result<(), CodecError> {
    out.push(target.tag());
    match target {
        ReferenceTarget::Token(token) => out.extend_from_slice(&token.id().to_bytes()),
        ReferenceTarget::Property(path) => write_blob(out, &path.to_canonical_bytes())?,
        ReferenceTarget::ComponentProperty(id) => out.extend_from_slice(&id.to_bytes()),
        ReferenceTarget::Environment(key) => out.extend_from_slice(&key.raw().to_le_bytes()),
        ReferenceTarget::Context(key) => out.extend_from_slice(&key.to_bytes()),
    }
    Ok(())
}

fn read_reference(reader: &mut Reader<'_>) -> Result<ReferenceTarget, CodecError> {
    let tag = reader.u8()?;
    Ok(match tag {
        0x01 => ReferenceTarget::Token(TokenRef::new(reader.stable_id()?)),
        0x02 => ReferenceTarget::Property(decode_property_path(reader.blob()?)?),
        0x03 => ReferenceTarget::ComponentProperty(reader.stable_id()?),
        0x04 => ReferenceTarget::Environment(EnvironmentKey::new(reader.u32()?)),
        stellar_core_types::reserved::context::REFERENCE_TARGET_CONTEXT_TAG => {
            ReferenceTarget::Context(reader.stable_id()?)
        }
        other => return Err(CodecError::UnknownReferenceKind(other)),
    })
}

/// 값 blob을 읽습니다. 다시 직렬화한 bytes가 입력과 같아야 합니다(예: `-0.0` 거부).
fn read_value(reader: &mut Reader<'_>) -> Result<TypedValue, CodecError> {
    let blob = reader.blob()?;
    let value = TypedValue::from_bytes(blob).map_err(CodecError::Value)?;
    if value.to_bytes() != blob {
        return Err(CodecError::NonCanonical);
    }
    Ok(value)
}

/// `PropertyPath::to_canonical_bytes`(III.2.2)의 역. 다시 직렬화한 bytes가 입력과 같아야 합니다.
fn decode_property_path(bytes: &[u8]) -> Result<PropertyPath, CodecError> {
    let invalid = |_| CodecError::InvalidPropertyPath;
    let mut reader = Reader::new(bytes);
    let root = reader.stable_id().map_err(invalid)?;
    let key_count = reader.u32_be().map_err(invalid)?;
    let mut keys = Vec::new();
    for _ in 0..key_count {
        keys.push(PropertyKey(reader.u32_be().map_err(invalid)?));
    }
    let mut path = PropertyPath::with_keys(root, keys);
    match reader.u8().map_err(invalid)? {
        0 => {}
        1 => path = path.with_index(reader.u32_be().map_err(invalid)?),
        2 => {
            let len = reader.u32_be().map_err(invalid)?;
            let raw = reader
                .take(usize::try_from(len).map_err(|_| CodecError::InvalidPropertyPath)?)
                .map_err(invalid)?;
            let key = std::str::from_utf8(raw).map_err(|_| CodecError::InvalidPropertyPath)?;
            path = path.with_key_segment(key);
        }
        _ => return Err(CodecError::InvalidPropertyPath),
    }
    reader.finish().map_err(invalid)?;
    if path.to_canonical_bytes() != bytes {
        return Err(CodecError::InvalidPropertyPath);
    }
    Ok(path)
}

/// `u32` LE 길이를 기록합니다.
pub(crate) fn write_len(out: &mut Vec<u8>, len: usize) -> Result<(), CodecError> {
    let len = u32::try_from(len).map_err(|_| CodecError::LengthOverflow)?;
    out.extend_from_slice(&len.to_le_bytes());
    Ok(())
}

fn write_blob(out: &mut Vec<u8>, bytes: &[u8]) -> Result<(), CodecError> {
    write_len(out, bytes.len())?;
    out.extend_from_slice(bytes);
    Ok(())
}

/// 슬라이스 앞에서부터 읽는 커서. 경계를 넘으면 `Truncated`.
pub(crate) struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { bytes, pos: 0 }
    }

    pub(crate) fn take(&mut self, n: usize) -> Result<&'a [u8], CodecError> {
        let end = self.pos.checked_add(n).ok_or(CodecError::Truncated)?;
        let slice = self.bytes.get(self.pos..end).ok_or(CodecError::Truncated)?;
        self.pos = end;
        Ok(slice)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], CodecError> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    pub(crate) fn u8(&mut self) -> Result<u8, CodecError> {
        Ok(self.array::<1>()?[0])
    }

    pub(crate) fn u16(&mut self) -> Result<u16, CodecError> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    pub(crate) fn u32(&mut self) -> Result<u32, CodecError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn u32_be(&mut self) -> Result<u32, CodecError> {
        Ok(u32::from_be_bytes(self.array()?))
    }

    pub(crate) fn stable_id(&mut self) -> Result<StableId, CodecError> {
        Ok(StableId::from_bytes(self.array()?))
    }

    /// `u32` LE 길이 프리픽스 blob. 길이가 남은 입력보다 길면 할당 없이 `Truncated`.
    fn blob(&mut self) -> Result<&'a [u8], CodecError> {
        let len = self.u32()?;
        let len = usize::try_from(len).map_err(|_| CodecError::Truncated)?;
        self.take(len)
    }

    pub(crate) fn finish(&self) -> Result<(), CodecError> {
        if self.pos == self.bytes.len() {
            Ok(())
        } else {
            Err(CodecError::TrailingBytes)
        }
    }
}
