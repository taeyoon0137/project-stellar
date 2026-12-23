//! Expression AST cycle detector (VIII.2.3).
//!
//! AST는 한 node를 여러 부모가 공유하는 DAG 참조를 허용하지만, 어떤 node도 자기 자신에게 (직접 또는
//! 다른 node를 거쳐) 되돌아가서는 안 됩니다. cycle은 무한 평가·재귀와 같으므로 표현식 모델에서
//! 금지합니다(아키텍처 §14.1 "임의 반복문과 재귀" 금지).
//!
//! 검출은 root에서 시작하는 반복(비재귀) 3색 DFS입니다. child는 slot 순서로 방문하므로 같은 AST는 항상
//! 같은 cycle 경로를 보고합니다. 경로는 `[a, …, a]`처럼 시작 node로 닫힙니다.

use std::collections::BTreeMap;

use crate::ast::{ExprNodeId, ExpressionAst};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    /// DFS stack 위에 있음.
    Open,
    /// 모든 자손 방문 완료.
    Done,
}

/// root에서 도달 가능한 첫 cycle 경로를 찾습니다. 없으면 `None`.
///
/// 경로는 cycle의 시작 node로 시작하고 끝납니다. 자기 자신을 child로 가진 node는 `[a, a]`입니다.
pub fn find_cycle(ast: &ExpressionAst) -> Option<Vec<ExprNodeId>> {
    let mut marks: BTreeMap<ExprNodeId, Mark> = BTreeMap::new();
    // (node, 다음에 볼 child 위치)
    let mut stack: Vec<(ExprNodeId, usize)> = vec![(ast.root(), 0)];
    marks.insert(ast.root(), Mark::Open);
    while let Some(&(id, next)) = stack.last() {
        let child = ast
            .node(id)
            .and_then(|node| node.children().get(next))
            .map(|child| child.target);
        let Some(child) = child else {
            marks.insert(id, Mark::Done);
            stack.pop();
            continue;
        };
        if let Some(top) = stack.last_mut() {
            top.1 += 1;
        }
        match marks.get(&child) {
            Some(Mark::Done) => {}
            Some(Mark::Open) => {
                let start = stack
                    .iter()
                    .position(|(open, _)| *open == child)
                    .unwrap_or(0);
                let mut path: Vec<ExprNodeId> =
                    stack[start..].iter().map(|(open, _)| *open).collect();
                path.push(child);
                return Some(path);
            }
            None => {
                marks.insert(child, Mark::Open);
                stack.push((child, 0));
            }
        }
    }
    None
}
