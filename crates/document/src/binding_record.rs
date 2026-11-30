//! 문서 node 속성 Binding의 영속 record (ADR-0162).
//!
//! Binding(아키텍처 §14.2 통합 Value Binding)은 속성 하나(target)의 값을 식(source)으로 정합니다. 계산·type 검사·orphan
//! 판정은 `stellar-bindings`(`ValueBinding`, `BindingStore`)가 하고, 이 모듈은 문서가 저장·다시 열기·의미 diff·merge에
//! 쓰는 영속 형태만 둡니다(document는 bindings crate에 의존하지 않습니다).
//!
//! - **위치**: binding은 target 경로의 root인 scene node에 붙습니다. target root가 살아 있는 node여야 저장되고,
//!   가이드·layout record와 같이 node를 지워도 모델에 남았다가 같은 id가 되돌아오면 다시 보입니다.
//! - **canonical bytes**: ADR-0026의 `ValueBinding` 버전 1 배치와 같은 bytes입니다(`stellar_bindings::binding::
//!   ValueBinding::to_bytes`와 byte 단위로 같음, 통합 시험이 대조). chunk 확장 절과 semantic snapshot 값이 씁니다.
//!
//! ```text
//! binding   := version:u16 LE (= 1) ++ id[16] ++ blob(target) ++ type_spec ++ owner ++ blob(source)
//! type_spec := nullable:u8 (0|1) ++ value_tag:u8 [++ enum_type:u32 LE]
//! owner     := kind:u8 (0x01 node, 0x02 component) ++ id[16]
//! blob      := len:u32 LE ++ bytes
//! ```
//!
//! - **validator**([`check_records`]): id는 NIL이 아니고 문서의 다른 영속 id와 겹치지 않으며, target root는 문서 node,
//!   node owner는 target root 자신이고(일반 node는 Property Drilling 경계가 아니므로 다른 node가 소유하지 않음, ADR-0162
//!   결정 1 개정), 같은 target 속성에는 binding이 하나입니다. 그래서 owner를 지우면 target도 지운 것이라 binding이 함께
//!   가려집니다. source의 type 검사와 참조 대상 존재(orphan)는 보지 않습니다(bindings 계층 몫, ADR-0026 결정 1).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use stellar_core_types::ids::StableId;
use stellar_core_types::property::{PropertyKey, PropertyPath};
use stellar_expressions::ast::ExpressionAst;
use stellar_expressions::codec::value_type_tag;
use stellar_expressions::types::{EnumTypeId, ExpressionType, TypeSpec};

/// binding canonical bytes 형식 버전(ADR-0026 `BINDING_FORMAT_VERSION`).
pub const BINDING_FORMAT_VERSION: u16 = 1;

/// binding 소유자(Property Drilling 경계 기준, ADR-0026).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BindingOwner {
    /// 일반 node가 소유합니다.
    Node(StableId),
    /// ComponentDefinition이 소유합니다.
    Component(StableId),
}

impl BindingOwner {
    const fn tag(self) -> u8 {
        match self {
            BindingOwner::Node(_) => 0x01,
            BindingOwner::Component(_) => 0x02,
        }
    }

    /// 소유자 StableId.
    pub const fn id(self) -> StableId {
        match self {
            BindingOwner::Node(id) | BindingOwner::Component(id) => id,
        }
    }
}

/// node 속성 Binding 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingRecord {
    /// binding StableId.
    pub id: StableId,
    /// 값을 받는 속성. root가 binding이 붙는 scene node입니다.
    pub target: PropertyPath,
    /// target 속성의 선언 타입(source 결과가 이 타입에 대입 가능해야 함, bindings 계층이 검사).
    pub value_type: TypeSpec,
    /// 소유자.
    pub owner: BindingOwner,
    /// 값을 계산하는 식.
    pub source: ExpressionAst,
}

/// binding bytes 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindingRecordError {
    /// 입력이 끊겼거나 길이가 남은 입력보다 깁니다.
    Truncated,
    /// 잉여 bytes.
    TrailingBytes,
    /// 지원하지 않는 형식 버전.
    UnsupportedVersion(u16),
    /// 모르는 nullable flag·값 타입 tag·owner 종류.
    UnknownTag(u8),
    /// target 경로 bytes가 canonical이 아닙니다.
    InvalidTarget,
    /// source AST bytes 오류.
    Source(String),
    /// 다시 인코딩한 bytes가 입력과 다릅니다.
    NonCanonical,
}

impl fmt::Display for BindingRecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BindingRecordError::Truncated => f.write_str("binding bytes가 끊겼습니다"),
            BindingRecordError::TrailingBytes => f.write_str("binding bytes 뒤에 잉여 bytes"),
            BindingRecordError::UnsupportedVersion(v) => {
                write!(f, "지원하지 않는 binding 형식 버전 {v}")
            }
            BindingRecordError::UnknownTag(tag) => write!(f, "모르는 binding tag 0x{tag:02X}"),
            BindingRecordError::InvalidTarget => {
                f.write_str("binding target 경로가 canonical이 아닙니다")
            }
            BindingRecordError::Source(e) => write!(f, "binding source: {e}"),
            BindingRecordError::NonCanonical => f.write_str("binding bytes가 canonical이 아닙니다"),
        }
    }
}

impl std::error::Error for BindingRecordError {}

fn put_blob(buf: &mut Vec<u8>, bytes: &[u8]) {
    buf.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    buf.extend_from_slice(bytes);
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], BindingRecordError> {
        let end = self
            .at
            .checked_add(n)
            .filter(|end| *end <= self.bytes.len())
            .ok_or(BindingRecordError::Truncated)?;
        let slice = &self.bytes[self.at..end];
        self.at = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, BindingRecordError> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, BindingRecordError> {
        let raw = self.take(4)?;
        Ok(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
    }

    fn id(&mut self) -> Result<StableId, BindingRecordError> {
        let raw: [u8; 16] = self
            .take(16)?
            .try_into()
            .map_err(|_| BindingRecordError::Truncated)?;
        Ok(StableId::from_bytes(raw))
    }

    fn blob(&mut self) -> Result<&'a [u8], BindingRecordError> {
        let len = self.u32()? as usize;
        self.take(len)
    }
}

/// `PropertyPath::to_canonical_bytes`의 역(같은 bytes로 다시 써지는 경로만).
pub fn path_from_canonical_bytes(bytes: &[u8]) -> Option<PropertyPath> {
    let root: [u8; 16] = bytes.get(..16)?.try_into().ok()?;
    let mut at = 16;
    let u32_at = |at: &mut usize| -> Option<u32> {
        let raw: [u8; 4] = bytes.get(*at..at.checked_add(4)?)?.try_into().ok()?;
        *at += 4;
        Some(u32::from_be_bytes(raw))
    };
    let count = u32_at(&mut at)? as usize;
    if count > bytes.len() / 4 {
        return None;
    }
    let mut keys = Vec::with_capacity(count);
    for _ in 0..count {
        keys.push(PropertyKey(u32_at(&mut at)?));
    }
    let mut path = PropertyPath::with_keys(StableId::from_bytes(root), keys);
    match *bytes.get(at)? {
        0 => at += 1,
        1 => {
            at += 1;
            path = path.with_index(u32_at(&mut at)?);
        }
        2 => {
            at += 1;
            let len = u32_at(&mut at)? as usize;
            let text = std::str::from_utf8(bytes.get(at..at.checked_add(len)?)?).ok()?;
            path = path.with_key_segment(text);
            at += len;
        }
        _ => return None,
    }
    (at == bytes.len() && path.to_canonical_bytes() == bytes).then_some(path)
}

impl BindingRecord {
    /// binding이 붙는 scene node(target root).
    pub fn node(&self) -> StableId {
        self.target.root()
    }

    /// canonical bytes(ADR-0026 `ValueBinding` 버전 1).
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&BINDING_FORMAT_VERSION.to_le_bytes());
        out.extend_from_slice(&self.id.to_bytes());
        put_blob(&mut out, &self.target.to_canonical_bytes());
        out.push(u8::from(self.value_type.is_optional()));
        out.push(value_type_tag(self.value_type.value_type()));
        if let ExpressionType::Enum(id) = self.value_type.value_type() {
            out.extend_from_slice(&id.raw().to_le_bytes());
        }
        out.push(self.owner.tag());
        out.extend_from_slice(&self.owner.id().to_bytes());
        // 검증된 AST의 canonical bytes는 실패하지 않습니다(길이 상한은 문서 상한 안).
        put_blob(
            &mut out,
            &self.source.to_canonical_bytes().unwrap_or_default(),
        );
        out
    }

    /// [`BindingRecord::encode`]의 역. 다시 인코딩한 bytes가 입력과 같아야 합니다.
    pub fn decode(bytes: &[u8]) -> Result<BindingRecord, BindingRecordError> {
        let mut reader = Reader { bytes, at: 0 };
        let version = u16::from_le_bytes(
            reader
                .take(2)?
                .try_into()
                .map_err(|_| BindingRecordError::Truncated)?,
        );
        if version != BINDING_FORMAT_VERSION {
            return Err(BindingRecordError::UnsupportedVersion(version));
        }
        let id = reader.id()?;
        let target =
            path_from_canonical_bytes(reader.blob()?).ok_or(BindingRecordError::InvalidTarget)?;
        let nullable = reader.u8()?;
        let tag = reader.u8()?;
        let value_type = match tag {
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
            other => return Err(BindingRecordError::UnknownTag(other)),
        };
        let value_type = match nullable {
            0 => TypeSpec::required(value_type),
            1 => TypeSpec::optional(value_type),
            other => return Err(BindingRecordError::UnknownTag(other)),
        };
        let owner = match reader.u8()? {
            0x01 => BindingOwner::Node(reader.id()?),
            0x02 => BindingOwner::Component(reader.id()?),
            other => return Err(BindingRecordError::UnknownTag(other)),
        };
        let source = ExpressionAst::from_canonical_bytes(reader.blob()?)
            .map_err(|e| BindingRecordError::Source(e.to_string()))?;
        if reader.at != bytes.len() {
            return Err(BindingRecordError::TrailingBytes);
        }
        let record = BindingRecord {
            id,
            target,
            value_type,
            owner,
            source,
        };
        if record.encode() != bytes {
            return Err(BindingRecordError::NonCanonical);
        }
        Ok(record)
    }
}

/// binding record 제약 위반.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindingViolation {
    /// id가 NIL이거나 문서의 다른 영속 id·다른 binding id와 겹칩니다.
    DuplicateId {
        /// binding.
        id: StableId,
    },
    /// target root node가 문서에 없습니다.
    TargetMissing {
        /// binding.
        id: StableId,
        /// target root.
        node: StableId,
    },
    /// target 속성 경로에 key가 없습니다(node 자체에는 binding을 두지 않음).
    EmptyTarget {
        /// binding.
        id: StableId,
    },
    /// node 소유자가 target root node가 아닙니다.
    ForeignOwner {
        /// binding.
        id: StableId,
        /// 소유 node.
        owner: StableId,
    },
    /// 같은 target 속성에 binding이 둘 이상입니다.
    DuplicateTarget {
        /// 뒤 binding.
        id: StableId,
        /// 먼저 있던 binding.
        existing: StableId,
    },
}

impl BindingViolation {
    /// 위반 binding.
    pub fn binding(&self) -> StableId {
        match self {
            BindingViolation::DuplicateId { id }
            | BindingViolation::TargetMissing { id, .. }
            | BindingViolation::EmptyTarget { id }
            | BindingViolation::ForeignOwner { id, .. }
            | BindingViolation::DuplicateTarget { id, .. } => *id,
        }
    }
}

impl fmt::Display for BindingViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BindingViolation::DuplicateId { id } => {
                write!(f, "binding id {id}가 비었거나 다른 영속 id와 겹칩니다")
            }
            BindingViolation::TargetMissing { id, node } => {
                write!(f, "binding {id}의 target node {node}가 없습니다")
            }
            BindingViolation::EmptyTarget { id } => {
                write!(f, "binding {id}의 target 속성 경로에 key가 없습니다")
            }
            BindingViolation::ForeignOwner { id, owner } => {
                write!(
                    f,
                    "binding {id}의 소유 node {owner}가 target node가 아닙니다"
                )
            }
            BindingViolation::DuplicateTarget { id, existing } => write!(
                f,
                "binding {id}의 target 속성에 binding {existing}이 이미 있습니다"
            ),
        }
    }
}

/// binding record 목록을 검사합니다. `is_node`는 문서 node, `taken`은 binding이 아닌 문서 영속 id입니다.
pub fn check_records(
    bindings: &[BindingRecord],
    is_node: impl Fn(StableId) -> bool,
    taken: impl Fn(StableId) -> bool,
) -> Vec<BindingViolation> {
    let mut violations = Vec::new();
    let mut ids = BTreeSet::new();
    let mut targets: BTreeMap<&PropertyPath, StableId> = BTreeMap::new();
    for binding in bindings {
        let id = binding.id;
        if id == StableId::NIL || taken(id) || !ids.insert(id) {
            violations.push(BindingViolation::DuplicateId { id });
        }
        if !is_node(binding.node()) {
            violations.push(BindingViolation::TargetMissing {
                id,
                node: binding.node(),
            });
        }
        if binding.target.keys().is_empty() {
            violations.push(BindingViolation::EmptyTarget { id });
        }
        if let BindingOwner::Node(owner) = binding.owner {
            if owner != binding.node() {
                violations.push(BindingViolation::ForeignOwner { id, owner });
            }
        }
        if let Some(existing) = targets.insert(&binding.target, id) {
            violations.push(BindingViolation::DuplicateTarget { id, existing });
        }
    }
    violations
}

#[cfg(test)]
mod tests {
    use super::*;
    use stellar_core_types::reference::TokenRef;
    use stellar_expressions::ast::{ExprNode, ExprNodeId, ReferenceTarget};

    fn sid(n: u64) -> StableId {
        StableId::new_v7(n, 0x0b, n)
    }

    pub(crate) fn sample(id: u64, node: u64) -> BindingRecord {
        let root = ExprNodeId::new(sid(id + 1000));
        BindingRecord {
            id: sid(id),
            target: PropertyPath::with_keys(sid(node), vec![PropertyKey(0x0104)]),
            value_type: TypeSpec::optional(ExpressionType::Enum(EnumTypeId::new(0x0d01))),
            owner: BindingOwner::Node(sid(node)),
            source: ExpressionAst::new(
                root,
                vec![ExprNode::reference(
                    root,
                    ReferenceTarget::Token(TokenRef::new(sid(77))),
                )],
            )
            .unwrap(),
        }
    }

    /// canonical bytes는 ADR-0026 배치이고 왕복합니다. 끊김·잉여·모르는 tag·비정규 bytes는 거부합니다.
    #[test]
    fn binding_bytes_follow_adr_0026_and_round_trip() {
        let record = sample(1, 2);
        let bytes = record.encode();
        assert_eq!(&bytes[..2], &[1, 0], "version 1 LE");
        assert_eq!(&bytes[2..18], &sid(1).to_bytes());
        assert_eq!(BindingRecord::decode(&bytes).unwrap(), record);
        for end in 0..bytes.len() {
            assert!(BindingRecord::decode(&bytes[..end]).is_err(), "잘림 {end}");
        }
        let mut longer = bytes.clone();
        longer.push(0);
        assert!(BindingRecord::decode(&longer).is_err());
        let mut component = record.clone();
        component.owner = BindingOwner::Component(sid(9));
        assert_eq!(
            BindingRecord::decode(&component.encode()).unwrap(),
            component
        );
    }

    #[test]
    fn validator_rejects_missing_targets_duplicates_and_shared_targets() {
        let nodes = [sid(2), sid(3)];
        let is_node = |id| nodes.contains(&id);
        let ok = [sample(1, 2), sample(4, 3)];
        assert!(check_records(&ok, is_node, |_| false).is_empty());
        let mut missing = sample(5, 99);
        missing.owner = BindingOwner::Component(sid(8));
        let shared = BindingRecord {
            id: sid(6),
            ..sample(1, 2)
        };
        let violations = check_records(
            &[sample(1, 2), missing, shared, sample(1, 3)],
            is_node,
            |id| id == sid(2),
        );
        assert!(violations.contains(&BindingViolation::TargetMissing {
            id: sid(5),
            node: sid(99)
        }));
        assert!(violations.contains(&BindingViolation::DuplicateTarget {
            id: sid(6),
            existing: sid(1)
        }));
        assert!(violations.contains(&BindingViolation::DuplicateId { id: sid(1) }));
        // node owner는 target root 자신입니다(다른 node가 소유하면 그 node를 지웠을 때 binding만 남음).
        let mut foreign = sample(7, 2);
        foreign.owner = BindingOwner::Node(sid(3));
        assert_eq!(
            check_records(&[foreign], is_node, |_| false),
            vec![BindingViolation::ForeignOwner {
                id: sid(7),
                owner: sid(3)
            }]
        );
    }

    /// 검증 기준(ADR-0162 결정 1 개정): node owner가 target이 아닌 binding은 모델에 넣지 않습니다. 그래서 target이 아닌
    /// node를 지워도 binding만 남아 문서 검증이 실패하는 상태가 생기지 않습니다.
    #[test]
    fn model_keeps_the_node_owner_on_the_target() {
        use crate::context::fixtures::SceneBuilder;
        let mut model = SceneBuilder::new(sid(1), sid(2), sid(3), sid(10))
            .frame(sid(11), sid(10))
            .frame(sid(12), sid(10))
            .build();
        let mut foreign = sample(20, 11);
        foreign.owner = BindingOwner::Node(sid(12));
        assert!(model.set_binding(foreign).is_err());
        model.set_binding(sample(20, 11)).unwrap();
        model.remove_leaf(sid(12)).unwrap();
        crate::validate::validate_document(&model.to_records().unwrap()).unwrap();
        // owner(= target)를 지우면 binding도 함께 가려집니다.
        model.remove_leaf(sid(11)).unwrap();
        let records = model.to_records().unwrap();
        assert!(records.bindings.is_empty());
        crate::validate::validate_document(&records).unwrap();
    }
}
