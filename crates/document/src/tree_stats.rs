//! node count·depth incremental metadata 훅 (VI.2.6).
//!
//! [`TreeStats`]는 insert/move/delete 훅으로 node 수와 depth 정보를 유지합니다:
//!
//! - node count: O(1) 증감.
//! - depth: node별 depth map + depth 히스토그램. 최대 depth 조회는 히스토그램
//!   끝을 읽어 O(log d)이고, reparent 시에는 이동한 subtree만 재계산합니다
//!   (incremental).
//!
//! **실제 성능 최적화는 후속 작업입니다** — 이 모듈은 정확한 값을 유지하는 훅
//! 구조를 고정하는 것이 목적이고, 훅 계약(어느 연산 후 무엇을 호출하는가)은
//! 유지한 채 내부 자료구조를 교체할 수 있습니다.

use std::collections::{BTreeMap, HashMap};

use stellar_core_types::ids::RuntimeEntityId;

use crate::node_columns::NodeColumns;

/// tree 통계 incremental metadata.
#[derive(Debug, Default)]
pub struct TreeStats {
    node_count: usize,
    depth_of: HashMap<RuntimeEntityId, u32>,
    /// depth → 그 depth의 node 수.
    histogram: BTreeMap<u32, usize>,
}

impl TreeStats {
    /// 빈 통계.
    pub fn new() -> TreeStats {
        TreeStats::default()
    }

    /// 현재 node 수(O(1)).
    pub fn node_count(&self) -> usize {
        self.node_count
    }

    /// 최대 depth(root=0). 비어 있으면 `None`.
    pub fn max_depth(&self) -> Option<u32> {
        self.histogram.keys().next_back().copied()
    }

    /// node의 depth.
    pub fn depth_of(&self, id: RuntimeEntityId) -> Option<u32> {
        self.depth_of.get(&id).copied()
    }

    fn set_depth(&mut self, id: RuntimeEntityId, depth: u32) {
        if let Some(old) = self.depth_of.insert(id, depth) {
            self.decrement_histogram(old);
        }
        *self.histogram.entry(depth).or_default() += 1;
    }

    fn decrement_histogram(&mut self, depth: u32) {
        if let Some(count) = self.histogram.get_mut(&depth) {
            *count -= 1;
            if *count == 0 {
                self.histogram.remove(&depth);
            }
        }
    }

    /// insert 직후 훅. 부모의 depth + 1(root는 0)로 기록합니다.
    pub fn on_insert(&mut self, columns: &NodeColumns, id: RuntimeEntityId) {
        let depth = columns
            .get(id)
            .and_then(|f| f.parent)
            .and_then(|p| self.depth_of.get(&p).copied())
            .map_or(0, |d| d + 1);
        self.node_count += 1;
        self.set_depth(id, depth);
    }

    /// remove 직전 훅(leaf 전제 — 자식 있는 subtree 삭제는 자식부터 훅 호출).
    pub fn on_remove(&mut self, id: RuntimeEntityId) {
        if let Some(depth) = self.depth_of.remove(&id) {
            self.node_count -= 1;
            self.decrement_histogram(depth);
        }
    }

    /// reparent 직후 훅. 이동한 subtree의 depth만 재계산합니다(incremental).
    pub fn on_reparent(&mut self, columns: &NodeColumns, id: RuntimeEntityId) {
        let Some(fields) = columns.get(id) else {
            return;
        };
        let new_depth = fields
            .parent
            .and_then(|p| self.depth_of.get(&p).copied())
            .map_or(0, |d| d + 1);
        // subtree BFS: 자신 + 자손의 depth 갱신.
        let mut queue = vec![(id, new_depth)];
        while let Some((node, depth)) = queue.pop() {
            self.set_depth(node, depth);
            for child in crate::tree_ops::children_in_order(columns, node) {
                queue.push((child, depth + 1));
            }
        }
    }
}

/// 전체 재계산(검증용 기준값). 훅 유지 결과와 일치해야 합니다.
pub fn compute_stats(columns: &NodeColumns) -> TreeStats {
    let mut stats = TreeStats::new();
    // depth는 parent chain으로 직접 계산.
    fn depth_by_chain(columns: &NodeColumns, id: RuntimeEntityId) -> u32 {
        let mut depth = 0;
        let mut current = columns.get(id).and_then(|f| f.parent);
        while let Some(parent) = current {
            depth += 1;
            current = columns.get(parent).and_then(|f| f.parent);
        }
        depth
    }
    for id in columns.iter_live() {
        let depth = depth_by_chain(columns, id);
        stats.node_count += 1;
        stats.set_depth(id, depth);
    }
    stats
}
