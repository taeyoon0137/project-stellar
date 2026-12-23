//! Expression AST 공통 node 구조 (VIII.2.1~VIII.2.3).
//!
//! 표현식의 원본은 타입이 지정된 AST입니다(아키텍처 §14.1). 모든 node는
//!
//! - 영속 식별자 [`ExprNodeId`](`StableId`) — Semantic Diff·Merge 단위,
//! - node 종류 [`NodeKind`](닫힌 7개, VIII.1.5),
//! - typed child 참조 [`ChildRef`] — 어느 slot([`ChildSlot`])에 어느 node가 연결되는지
//!
//! 를 가집니다. child는 node를 직접 소유하지 않고 ID로 가리키므로, 한 node를 여러 부모가 공유하는
//! **DAG**를 표현할 수 있습니다. [`ExpressionAst::new`]는 ID 유일성, root 존재, child 참조 해석,
//! kind별 slot 구성, root에서의 도달 가능성, cycle 금지([`crate::cycle`], VIII.2.3)를 검증합니다. 모든
//! 검증은 재귀 없이 명시적 stack으로 수행합니다.
//!
//! kind별 payload(VIII.2.2)와 slot 구성:
//!
//! | kind | payload | slot |
//! |---|---|---|
//! | Literal | [`Literal`] (값 또는 `Optional<T>`의 null) | 없음 |
//! | Reference | [`ReferenceTarget`] (token·property·component property·환경 입력) | 없음 |
//! | Unary | [`UnaryOp`] | `Operand` |
//! | Binary | [`BinaryOp`] | `Lhs`, `Rhs` |
//! | Call | [`FunctionId`] | `Argument(0)`, …, `Argument(arity-1)` (signature 인자 수와 정확히 같음) |
//! | If | 없음 | `Condition`, `Then`, `Else` |
//! | Match | arm별 pattern 값 `n`개(n ≥ 1) | `Scrutinee`, `Arm(0)`, …, `Arm(n-1)`, `Default` |

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use stellar_core_types::ids::StableId;
use stellar_core_types::property::PropertyPath;
use stellar_core_types::reference::TokenRef;
use stellar_core_types::typed_value::TypedValue;

use crate::functions::FunctionId;
use crate::ops::{BinaryOp, ExpressionOp, NodeKind, UnaryOp};
use crate::types::ExpressionType;

/// 표현식 AST node 식별자. node의 [`StableId`]를 감싼 typed ID입니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ExprNodeId(StableId);

impl ExprNodeId {
    /// `StableId`로부터 만듭니다.
    pub const fn new(id: StableId) -> ExprNodeId {
        ExprNodeId(id)
    }

    /// 내부 `StableId`.
    pub const fn stable_id(&self) -> StableId {
        self.0
    }
}

impl fmt::Display for ExprNodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// child가 연결되는 위치. 선언 순서(같은 종류는 index 순)가 canonical slot 순서입니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChildSlot {
    /// 단항 연산의 피연산자.
    Operand,
    /// 이항 연산의 왼쪽.
    Lhs,
    /// 이항 연산의 오른쪽.
    Rhs,
    /// 함수 호출의 `index`번째 인자.
    Argument(u16),
    /// `if` 조건.
    Condition,
    /// `if` 참 branch.
    Then,
    /// `if` 거짓 branch.
    Else,
    /// `match` 검사 대상.
    Scrutinee,
    /// `match`의 `index`번째 arm 값.
    Arm(u16),
    /// `match` 기본 branch.
    Default,
}

impl ChildSlot {
    /// 안정 numeric tag(직렬화 포맷 계약).
    pub const fn tag(&self) -> u8 {
        match self {
            ChildSlot::Operand => 0x01,
            ChildSlot::Lhs => 0x02,
            ChildSlot::Rhs => 0x03,
            ChildSlot::Argument(_) => 0x04,
            ChildSlot::Condition => 0x05,
            ChildSlot::Then => 0x06,
            ChildSlot::Else => 0x07,
            ChildSlot::Scrutinee => 0x08,
            ChildSlot::Arm(_) => 0x09,
            ChildSlot::Default => 0x0A,
        }
    }

    /// 순번 slot(`Argument`, `Arm`)의 index. 그 외는 0.
    pub const fn index(&self) -> u16 {
        match self {
            ChildSlot::Argument(index) | ChildSlot::Arm(index) => *index,
            _ => 0,
        }
    }

    /// tag와 index로 복원합니다. 미등록 tag나 순번 없는 slot의 0이 아닌 index는 `None`.
    pub const fn from_parts(tag: u8, index: u16) -> Option<ChildSlot> {
        let slot = match tag {
            0x01 => ChildSlot::Operand,
            0x02 => ChildSlot::Lhs,
            0x03 => ChildSlot::Rhs,
            0x04 => return Some(ChildSlot::Argument(index)),
            0x05 => ChildSlot::Condition,
            0x06 => ChildSlot::Then,
            0x07 => ChildSlot::Else,
            0x08 => ChildSlot::Scrutinee,
            0x09 => return Some(ChildSlot::Arm(index)),
            0x0A => ChildSlot::Default,
            _ => return None,
        };
        if index == 0 {
            Some(slot)
        } else {
            None
        }
    }
}

impl fmt::Display for ChildSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChildSlot::Operand => f.write_str("operand"),
            ChildSlot::Lhs => f.write_str("lhs"),
            ChildSlot::Rhs => f.write_str("rhs"),
            ChildSlot::Argument(index) => write!(f, "argument[{index}]"),
            ChildSlot::Condition => f.write_str("condition"),
            ChildSlot::Then => f.write_str("then"),
            ChildSlot::Else => f.write_str("else"),
            ChildSlot::Scrutinee => f.write_str("scrutinee"),
            ChildSlot::Arm(index) => write!(f, "arm[{index}]"),
            ChildSlot::Default => f.write_str("default"),
        }
    }
}

/// typed child 참조: `slot`에 `target` node가 연결됩니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChildRef {
    /// 연결 위치.
    pub slot: ChildSlot,
    /// 연결된 child node.
    pub target: ExprNodeId,
}

impl ChildRef {
    /// child 참조를 만듭니다.
    pub const fn new(slot: ChildSlot, target: ExprNodeId) -> ChildRef {
        ChildRef { slot, target }
    }
}

/// 리터럴 값 (VIII.2.2).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Literal {
    /// 값(타입은 값의 [`ExpressionType::of`]).
    Value(TypedValue),
    /// `Optional<T>`의 값 없음. `T`를 함께 기록합니다.
    Null(ExpressionType),
}

/// 환경 입력 key의 numeric ID. key registry는 [`crate::environment`](VIII.7.1)가 정의합니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EnvironmentKey(u32);

impl EnvironmentKey {
    /// numeric key ID로 만듭니다.
    pub const fn new(raw: u32) -> EnvironmentKey {
        EnvironmentKey(raw)
    }

    /// numeric key ID.
    pub const fn raw(&self) -> u32 {
        self.0
    }
}

/// 참조 대상 (VIII.2.2). 이름이 아니라 StableId·PropertyPath·numeric key로 가리킵니다.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReferenceTarget {
    /// 디자인 토큰.
    Token(TokenRef),
    /// 다른 속성 값.
    Property(PropertyPath),
    /// Component Property(StableId).
    ComponentProperty(StableId),
    /// 환경 입력(플랫폼·상태 등).
    Environment(EnvironmentKey),
    /// Component Context key(`ContextKey` StableId, XXX.7.3·ADR-0099). 값은 소비 지점에서 가장 가까운 조상
    /// provision 또는 key default로 해석합니다(ADR-0025 결정 3.5).
    Context(StableId),
}

impl ReferenceTarget {
    /// 안정 numeric tag(직렬화 포맷 계약).
    pub const fn tag(&self) -> u8 {
        match self {
            ReferenceTarget::Token(_) => 0x01,
            ReferenceTarget::Property(_) => 0x02,
            ReferenceTarget::ComponentProperty(_) => 0x03,
            ReferenceTarget::Environment(_) => 0x04,
            // IX.12.1 예약 번호(`stellar_core_types::reserved::context::REFERENCE_TARGET_CONTEXT_TAG`).
            ReferenceTarget::Context(_) => {
                stellar_core_types::reserved::context::REFERENCE_TARGET_CONTEXT_TAG
            }
        }
    }
}

impl fmt::Display for ReferenceTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReferenceTarget::Token(token) => write!(f, "token {}", token.id()),
            ReferenceTarget::Property(path) => write!(f, "property {}", path.root()),
            ReferenceTarget::ComponentProperty(id) => write!(f, "component property {id}"),
            ReferenceTarget::Environment(key) => write!(f, "environment {}", key.raw()),
            ReferenceTarget::Context(key) => write!(f, "context {key}"),
        }
    }
}

/// node 종류별 payload (VIII.2.2). child는 payload가 아니라 [`ChildRef`]로 연결합니다.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum NodePayload {
    /// 리터럴.
    Literal(Literal),
    /// 참조.
    Reference(ReferenceTarget),
    /// 단항 연산(`Operand` slot).
    Unary(UnaryOp),
    /// 이항 연산(`Lhs`, `Rhs` slot).
    Binary(BinaryOp),
    /// 함수 호출(`Argument(0..arity)` slot).
    Call(FunctionId),
    /// `if`(`Condition`, `Then`, `Else` slot).
    If,
    /// `match`. arm별 pattern 값(`Arm(i)` slot과 index로 대응), `Scrutinee`·`Default` slot.
    Match(Vec<TypedValue>),
}

impl NodePayload {
    /// node 종류.
    pub const fn kind(&self) -> NodeKind {
        self.op().kind()
    }

    /// node 연산.
    pub const fn op(&self) -> ExpressionOp {
        match self {
            NodePayload::Literal(_) => ExpressionOp::Literal,
            NodePayload::Reference(_) => ExpressionOp::Reference,
            NodePayload::Unary(op) => ExpressionOp::Unary(*op),
            NodePayload::Binary(op) => ExpressionOp::Binary(*op),
            NodePayload::Call(function) => ExpressionOp::Call(*function),
            NodePayload::If => ExpressionOp::If,
            NodePayload::Match(_) => ExpressionOp::Match,
        }
    }
}

/// AST node 하나 (VIII.2.1, VIII.2.2).
///
/// child 목록은 생성 시 slot 순서로 정렬해 보관하므로, 연결 순서가 달라도 같은 node가 됩니다.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ExprNode {
    id: ExprNodeId,
    payload: NodePayload,
    children: Vec<ChildRef>,
}

impl ExprNode {
    /// node를 만듭니다. `children`은 slot 순서로 정렬됩니다. 구성 검증은 [`ExpressionAst::new`]가 합니다.
    pub fn new(id: ExprNodeId, payload: NodePayload, mut children: Vec<ChildRef>) -> ExprNode {
        children.sort();
        ExprNode {
            id,
            payload,
            children,
        }
    }

    /// 값 리터럴 node.
    pub fn literal(id: ExprNodeId, value: TypedValue) -> ExprNode {
        ExprNode::new(id, NodePayload::Literal(Literal::Value(value)), Vec::new())
    }

    /// `Optional<value_type>`의 값 없음(null) 리터럴 node.
    pub fn null(id: ExprNodeId, value_type: ExpressionType) -> ExprNode {
        ExprNode::new(
            id,
            NodePayload::Literal(Literal::Null(value_type)),
            Vec::new(),
        )
    }

    /// 참조 node.
    pub fn reference(id: ExprNodeId, target: ReferenceTarget) -> ExprNode {
        ExprNode::new(id, NodePayload::Reference(target), Vec::new())
    }

    /// 단항 연산 node.
    pub fn unary(id: ExprNodeId, op: UnaryOp, operand: ExprNodeId) -> ExprNode {
        ExprNode::new(
            id,
            NodePayload::Unary(op),
            vec![ChildRef::new(ChildSlot::Operand, operand)],
        )
    }

    /// 이항 연산 node.
    pub fn binary(id: ExprNodeId, op: BinaryOp, lhs: ExprNodeId, rhs: ExprNodeId) -> ExprNode {
        ExprNode::new(
            id,
            NodePayload::Binary(op),
            vec![
                ChildRef::new(ChildSlot::Lhs, lhs),
                ChildRef::new(ChildSlot::Rhs, rhs),
            ],
        )
    }

    /// 함수 호출 node. `args`는 인자 순서입니다.
    pub fn call(id: ExprNodeId, function: FunctionId, args: &[ExprNodeId]) -> ExprNode {
        let children = args
            .iter()
            .enumerate()
            .map(|(index, &arg)| {
                ChildRef::new(
                    ChildSlot::Argument(u16::try_from(index).unwrap_or(u16::MAX)),
                    arg,
                )
            })
            .collect();
        ExprNode::new(id, NodePayload::Call(function), children)
    }

    /// `if` node.
    pub fn if_else(
        id: ExprNodeId,
        condition: ExprNodeId,
        then_branch: ExprNodeId,
        else_branch: ExprNodeId,
    ) -> ExprNode {
        ExprNode::new(
            id,
            NodePayload::If,
            vec![
                ChildRef::new(ChildSlot::Condition, condition),
                ChildRef::new(ChildSlot::Then, then_branch),
                ChildRef::new(ChildSlot::Else, else_branch),
            ],
        )
    }

    /// `match` node. `arms`는 (pattern 값, arm 값 node) 목록입니다.
    pub fn match_on(
        id: ExprNodeId,
        scrutinee: ExprNodeId,
        arms: Vec<(TypedValue, ExprNodeId)>,
        default: ExprNodeId,
    ) -> ExprNode {
        let mut patterns = Vec::with_capacity(arms.len());
        let mut children = vec![
            ChildRef::new(ChildSlot::Scrutinee, scrutinee),
            ChildRef::new(ChildSlot::Default, default),
        ];
        for (index, (pattern, value)) in arms.into_iter().enumerate() {
            patterns.push(pattern);
            children.push(ChildRef::new(
                ChildSlot::Arm(u16::try_from(index).unwrap_or(u16::MAX)),
                value,
            ));
        }
        ExprNode::new(id, NodePayload::Match(patterns), children)
    }

    /// node 식별자.
    pub const fn id(&self) -> ExprNodeId {
        self.id
    }

    /// node 종류.
    pub const fn kind(&self) -> NodeKind {
        self.payload.kind()
    }

    /// kind별 payload.
    pub const fn payload(&self) -> &NodePayload {
        &self.payload
    }

    /// node 연산(kind + operator·함수 ID).
    pub const fn op(&self) -> ExpressionOp {
        self.payload.op()
    }

    /// child 참조(slot 순서).
    pub fn children(&self) -> &[ChildRef] {
        &self.children
    }

    /// slot에 연결된 child.
    ///
    /// child 목록은 (slot, 대상) 순으로 정렬되어 있으므로 이진 탐색으로 찾습니다. 같은 slot이 여럿이면(검증 전
    /// node) 정렬상 첫 child입니다. arm이 많은 `match`에서 arm마다 선형 탐색하면 arm 수의 제곱이 됩니다(XVI.6.4).
    pub fn child(&self, slot: ChildSlot) -> Option<ExprNodeId> {
        let at = self.children.partition_point(|child| child.slot < slot);
        self.children
            .get(at)
            .filter(|child| child.slot == slot)
            .map(|child| child.target)
    }
}

/// AST 구조 검증 오류 (VIII.2.1).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AstError {
    /// 같은 ID의 node가 두 번 이상 있습니다.
    DuplicateNodeId(ExprNodeId),
    /// root ID의 node가 없습니다.
    MissingRoot(ExprNodeId),
    /// child 참조가 존재하지 않는 node를 가리킵니다.
    DanglingChild {
        /// 부모 node.
        parent: ExprNodeId,
        /// 연결 위치.
        slot: ChildSlot,
        /// 존재하지 않는 대상.
        target: ExprNodeId,
    },
    /// 한 node에 같은 slot이 두 번 이상 있습니다.
    DuplicateSlot {
        /// node.
        node: ExprNodeId,
        /// 중복 slot.
        slot: ChildSlot,
    },
    /// node 종류에 허용되지 않는 slot입니다(순번 slot의 건너뛴 index 포함).
    UnexpectedSlot {
        /// node.
        node: ExprNodeId,
        /// 허용되지 않는 slot.
        slot: ChildSlot,
    },
    /// node 종류에 필요한 slot이 비어 있습니다.
    MissingSlot {
        /// node.
        node: ExprNodeId,
        /// 비어 있는 slot.
        slot: ChildSlot,
    },
    /// root에서 도달할 수 없는 node가 있습니다.
    UnreachableNode(ExprNodeId),
    /// child 참조가 cycle을 이룹니다(VIII.2.3). 경로는 시작 node로 닫힙니다(`[a, …, a]`).
    Cycle {
        /// cycle 경로.
        path: Vec<ExprNodeId>,
    },
}

impl fmt::Display for AstError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AstError::DuplicateNodeId(id) => write!(f, "node ID가 중복됩니다: {id}"),
            AstError::MissingRoot(id) => write!(f, "root node가 없습니다: {id}"),
            AstError::DanglingChild {
                parent,
                slot,
                target,
            } => write!(f, "{parent}의 {slot}이 없는 node {target}를 가리킵니다"),
            AstError::DuplicateSlot { node, slot } => {
                write!(f, "{node}에 {slot} slot이 중복됩니다")
            }
            AstError::UnexpectedSlot { node, slot } => {
                write!(f, "{node}의 종류에 {slot} slot은 허용되지 않습니다")
            }
            AstError::MissingSlot { node, slot } => {
                write!(f, "{node}의 {slot} slot이 비어 있습니다")
            }
            AstError::UnreachableNode(id) => write!(f, "root에서 도달할 수 없는 node: {id}"),
            AstError::Cycle { path } => {
                f.write_str("child 참조 cycle: ")?;
                for (index, id) in path.iter().enumerate() {
                    if index > 0 {
                        f.write_str(" → ")?;
                    }
                    write!(f, "{id}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for AstError {}

/// 검증된 표현식 AST (VIII.2.1).
///
/// node는 삽입 순서로 보관하고 ID 색인을 함께 둡니다. 동등성(`PartialEq`)은 삽입 순서와 무관하게
/// root와 node 집합으로 판단합니다.
#[derive(Debug, Clone)]
pub struct ExpressionAst {
    root: ExprNodeId,
    nodes: Vec<ExprNode>,
    index: BTreeMap<ExprNodeId, usize>,
}

impl ExpressionAst {
    /// node 목록과 root로 AST를 만들고 구조를 검증합니다.
    ///
    /// 검사 순서: ID 유일성 → root 존재 → node별 slot 구성 → child 참조 해석 → 도달 가능성 →
    /// cycle 금지(VIII.2.3).
    pub fn new(root: ExprNodeId, nodes: Vec<ExprNode>) -> Result<ExpressionAst, AstError> {
        let mut index = BTreeMap::new();
        for (position, node) in nodes.iter().enumerate() {
            if index.insert(node.id, position).is_some() {
                return Err(AstError::DuplicateNodeId(node.id));
            }
        }
        if !index.contains_key(&root) {
            return Err(AstError::MissingRoot(root));
        }
        for node in &nodes {
            validate_slots(node)?;
            for child in &node.children {
                if !index.contains_key(&child.target) {
                    return Err(AstError::DanglingChild {
                        parent: node.id,
                        slot: child.slot,
                        target: child.target,
                    });
                }
            }
        }
        let ast = ExpressionAst { root, nodes, index };
        let reachable = ast.reachable_from_root();
        if let Some(node) = ast.nodes.iter().find(|node| !reachable.contains(&node.id)) {
            return Err(AstError::UnreachableNode(node.id));
        }
        if let Some(path) = crate::cycle::find_cycle(&ast) {
            return Err(AstError::Cycle { path });
        }
        Ok(ast)
    }

    /// root node ID.
    pub const fn root(&self) -> ExprNodeId {
        self.root
    }

    /// ID로 node를 찾습니다.
    pub fn node(&self, id: ExprNodeId) -> Option<&ExprNode> {
        self.index
            .get(&id)
            .and_then(|&position| self.nodes.get(position))
    }

    /// 모든 node(삽입 순서).
    pub fn nodes(&self) -> &[ExprNode] {
        &self.nodes
    }

    /// node 수.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// node가 없으면 `true`. 검증된 AST는 root가 있으므로 항상 `false`입니다.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// node별 부모 수(공유 DAG node는 2 이상). root는 0입니다.
    pub fn parent_counts(&self) -> BTreeMap<ExprNodeId, usize> {
        let mut counts: BTreeMap<ExprNodeId, usize> =
            self.nodes.iter().map(|node| (node.id, 0)).collect();
        for node in &self.nodes {
            for child in &node.children {
                if let Some(count) = counts.get_mut(&child.target) {
                    *count += 1;
                }
            }
        }
        counts
    }

    /// AST가 참조하는 대상 전체(중복 제거, 정렬). 의존성 분석(토큰·binding graph)에 씁니다.
    pub fn referenced_targets(&self) -> BTreeSet<&ReferenceTarget> {
        self.nodes
            .iter()
            .filter_map(|node| match &node.payload {
                NodePayload::Reference(target) => Some(target),
                _ => None,
            })
            .collect()
    }

    /// root에서 도달 가능한 node 집합(명시적 stack, 공유·순환 참조에서도 종료).
    fn reachable_from_root(&self) -> BTreeSet<ExprNodeId> {
        let mut seen = BTreeSet::new();
        let mut stack = vec![self.root];
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            if let Some(node) = self.node(id) {
                stack.extend(node.children.iter().map(|child| child.target));
            }
        }
        seen
    }
}

impl PartialEq for ExpressionAst {
    fn eq(&self, other: &ExpressionAst) -> bool {
        self.root == other.root
            && self.nodes.len() == other.nodes.len()
            && self
                .nodes
                .iter()
                .all(|node| other.node(node.id) == Some(node))
    }
}

impl Eq for ExpressionAst {}

/// kind별 slot 구성을 검사합니다. child는 slot 순서로 정렬되어 있습니다.
fn validate_slots(node: &ExprNode) -> Result<(), AstError> {
    let id = node.id;
    for pair in node.children.windows(2) {
        if pair[0].slot == pair[1].slot {
            return Err(AstError::DuplicateSlot {
                node: id,
                slot: pair[0].slot,
            });
        }
    }
    let fixed: &[ChildSlot] = match &node.payload {
        NodePayload::Literal(_) | NodePayload::Reference(_) => &[],
        NodePayload::Unary(_) => &[ChildSlot::Operand],
        NodePayload::Binary(_) => &[ChildSlot::Lhs, ChildSlot::Rhs],
        NodePayload::If => &[ChildSlot::Condition, ChildSlot::Then, ChildSlot::Else],
        NodePayload::Call(function) => {
            return validate_sequence(node, SequenceSlot::Argument, function.signature().arity())
        }
        NodePayload::Match(patterns) => {
            require(node, ChildSlot::Scrutinee)?;
            require(node, ChildSlot::Default)?;
            // arm은 1개 이상이어야 합니다(pattern이 없으면 Arm(0)이 비어 있는 것으로 보고).
            return validate_sequence(node, SequenceSlot::Arm, patterns.len().max(1));
        }
    };
    for child in &node.children {
        if !fixed.contains(&child.slot) {
            return Err(AstError::UnexpectedSlot {
                node: id,
                slot: child.slot,
            });
        }
    }
    for slot in fixed {
        require(node, *slot)?;
    }
    Ok(())
}

/// 순번 slot 종류.
#[derive(Clone, Copy)]
enum SequenceSlot {
    Argument,
    Arm,
}

impl SequenceSlot {
    fn slot(self, index: u16) -> ChildSlot {
        match self {
            SequenceSlot::Argument => ChildSlot::Argument(index),
            SequenceSlot::Arm => ChildSlot::Arm(index),
        }
    }

    fn index_of(self, slot: ChildSlot) -> Option<u16> {
        match (self, slot) {
            (SequenceSlot::Argument, ChildSlot::Argument(index))
            | (SequenceSlot::Arm, ChildSlot::Arm(index)) => Some(index),
            _ => None,
        }
    }
}

/// 순번 slot이 `0..exact`를 빈틈없이 정확히 채우고, 그 외 slot은 Match의 고정 slot뿐인지 검사합니다.
fn validate_sequence(node: &ExprNode, kind: SequenceSlot, exact: usize) -> Result<(), AstError> {
    let mut count = 0usize;
    for child in &node.children {
        match kind.index_of(child.slot) {
            Some(index) if usize::from(index) == count && count < exact => {
                count += 1;
            }
            Some(_) => {
                return Err(AstError::UnexpectedSlot {
                    node: node.id,
                    slot: child.slot,
                })
            }
            None => {
                let allowed_fixed = matches!(kind, SequenceSlot::Arm)
                    && matches!(child.slot, ChildSlot::Scrutinee | ChildSlot::Default);
                if !allowed_fixed {
                    return Err(AstError::UnexpectedSlot {
                        node: node.id,
                        slot: child.slot,
                    });
                }
            }
        }
    }
    if count < exact {
        return Err(AstError::MissingSlot {
            node: node.id,
            slot: kind.slot(u16::try_from(count).unwrap_or(u16::MAX)),
        });
    }
    Ok(())
}

fn require(node: &ExprNode, slot: ChildSlot) -> Result<(), AstError> {
    if node.child(slot).is_some() {
        Ok(())
    } else {
        Err(AstError::MissingSlot {
            node: node.id,
            slot,
        })
    }
}
