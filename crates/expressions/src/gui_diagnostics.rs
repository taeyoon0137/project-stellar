//! AST 검증 오류의 GUI block·socket 매핑 (VIII.3.4).
//!
//! 구조 검증 오류([`AstError`], VIII.2.1~VIII.2.3)와 type 오류([`TypeError`], VIII.2.4)를 GUI가 표시할 위치인
//! [`BlockId`]와 [`SocketId`](VIII.3.1)로 바꿉니다.
//!
//! | 오류 | block | socket |
//! |---|---|---|
//! | 중복 ID·root 없음·도달 불가 | 그 node | 없음 |
//! | dangling child·중복/불필요/누락 slot | 부모 node | 그 slot |
//! | cycle `[a, b, …, a]` | `a` | `a`에서 `b`로 가는 slot |
//! | type 오류 | 위반 node | 위반 피연산자 slot(pattern 위반은 그 arm slot), 없으면 없음 |

use std::fmt;

use crate::ast::{AstError, ExprNode, ExprNodeId, ExpressionAst};
use crate::graph_view::{BlockId, SocketId};
use crate::typecheck::{type_check, ReferenceTypes, TypeCheckReport, TypeError};

/// 진단 출처.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DiagnosticSource {
    /// AST 구조 검증.
    Structure,
    /// type 검사.
    Type,
}

/// GUI 위치가 붙은 진단 하나 (VIII.3.4).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct GuiDiagnostic {
    /// 표시할 block.
    pub block: BlockId,
    /// 표시할 입력 socket(있으면).
    pub socket: Option<SocketId>,
    /// 진단 출처.
    pub source: DiagnosticSource,
    /// 사용자 표시용 메시지.
    pub message: String,
}

impl fmt::Display for GuiDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.socket {
            Some(socket) => write!(f, "{socket}: {}", self.message),
            None => write!(f, "{}: {}", self.block, self.message),
        }
    }
}

/// 구조 검증 오류를 GUI 위치로 바꿉니다. `nodes`는 검증에 넘긴 node 목록입니다(cycle slot 계산용).
pub fn map_ast_error(error: &AstError, nodes: &[ExprNode]) -> GuiDiagnostic {
    let at = |node: ExprNodeId, socket: Option<SocketId>| GuiDiagnostic {
        block: BlockId::new(node),
        socket,
        source: DiagnosticSource::Structure,
        message: error.to_string(),
    };
    let socket = |node: ExprNodeId, slot| Some(SocketId::new(BlockId::new(node), slot));
    match error {
        AstError::DuplicateNodeId(id)
        | AstError::MissingRoot(id)
        | AstError::UnreachableNode(id) => at(*id, None),
        AstError::DanglingChild { parent, slot, .. } => at(*parent, socket(*parent, *slot)),
        AstError::DuplicateSlot { node, slot }
        | AstError::UnexpectedSlot { node, slot }
        | AstError::MissingSlot { node, slot } => at(*node, socket(*node, *slot)),
        AstError::Cycle { path } => {
            let start = path.first().copied();
            let next = path.get(1).copied();
            match (start, next) {
                (Some(start), Some(next)) => {
                    let slot = nodes
                        .iter()
                        .find(|node| node.id() == start)
                        .and_then(|node| node.children().iter().find(|c| c.target == next))
                        .map(|child| child.slot);
                    at(start, slot.and_then(|slot| socket(start, slot)))
                }
                (Some(start), None) => at(start, None),
                // 빈 경로는 만들어지지 않지만, 위치 없이 첫 node로 보고할 대상이 없으므로 nil block을 씁니다.
                (None, _) => at(
                    ExprNodeId::new(stellar_core_types::ids::StableId::NIL),
                    None,
                ),
            }
        }
    }
}

/// type 오류 하나를 GUI 위치로 바꿉니다.
pub fn map_type_error(error: &TypeError) -> GuiDiagnostic {
    let block = BlockId::new(error.node);
    GuiDiagnostic {
        block,
        socket: error.slot.map(|slot| SocketId::new(block, slot)),
        source: DiagnosticSource::Type,
        message: error.kind.to_string(),
    }
}

/// type 검사 결과의 모든 오류를 GUI 위치로 바꿉니다(오류 순서 유지).
pub fn map_type_errors(report: &TypeCheckReport) -> Vec<GuiDiagnostic> {
    report.errors().iter().map(map_type_error).collect()
}

/// GUI 편집 중인 node 목록을 검증하고 진단을 돌려줍니다. 구조 오류가 있으면 그 하나, 없으면 type 오류 전부입니다.
pub fn diagnose(
    root: ExprNodeId,
    nodes: Vec<ExprNode>,
    references: &dyn ReferenceTypes,
) -> Vec<GuiDiagnostic> {
    match ExpressionAst::new(root, nodes.clone()) {
        Err(error) => vec![map_ast_error(&error, &nodes)],
        Ok(ast) => map_type_errors(&type_check(&ast, references)),
    }
}
