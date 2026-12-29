//! subtree input hash와 계산 간 배치 cache (X.7.2, ADR-0076).
//!
//! # 배치는 요청의 순수 함수
//!
//! node 하나의 배치(크기·baseline·자식 배치)는 자신의 **subtree 입력**과 요청(부모가 정한 크기, 백분율 기준,
//! 가용 공간, 콘텐츠만 측정하는지 여부)만의 함수입니다. 부모·형제 문맥은 요청으로만 들어옵니다. 그래서 (node,
//! subtree input hash, 요청, 측정기 revision)이 같으면 결과가 같고, [`MeasureCache`]가 계산 사이에 재사용합니다.
//! intrinsic 측정(min-content·max-content 요청)과 최종 배치가 같은 cache를 씁니다.
//!
//! # subtree input hash
//!
//! [`subtree_hashes`]는 post-order(자식 먼저, 반복)로 node 자신의 hash(transform을 뺀 node 레이아웃 입력
//! canonical bytes의 hash) + 자식 수 + visual order 자식 subtree hash를 합성합니다. transform은 레이아웃 결과에
//! 영향을 주지 않으므로(X.2.4) 빠집니다. node 자신의 hash를 따로 두므로 증분 레이아웃(X.7.3)은 바뀐 node와 조상만
//! 다시 합성합니다. hash는 [`LayoutInputHasher`](primary·check 두 값) 기반 런타임 key이며 저장하지 않습니다. 두 값은
//! 입력을 8바이트 단어 단위로 섞어 만듭니다([`LayoutInputHasher::write_word`], ADR-0168 결정 3).

use std::collections::HashMap;
use std::sync::Arc;

use stellar_core_types::ids::StableId;

use crate::cache::{LayoutCacheStats, LayoutInputHash, LayoutInputHasher};
use crate::codec::Writer;
use crate::engine::{NodeLayout, Request};
use crate::fast_hash::FastMap;
use crate::input::{encode_layout_part, LayoutInput, LayoutNode, TreeIndex};

/// node 자신의 레이아웃 입력 hash(자식 subtree·transform과 무관). 입력 bytes를 8바이트 단어로 섞습니다(ADR-0168
/// 결정 3). 문서를 처음 열거나 layout을 처음부터 계산할 때 모든 node에서 부르므로 바이트 단위로 섞던 비용이 전체 배치
/// 계산보다 컸습니다.
pub(crate) fn node_hasher() -> impl FnMut(&LayoutNode) -> LayoutInputHash {
    // Reuse one serialization buffer per batch, with no capacity retained
    // in the document after a large subtree is hashed.
    let mut writer = Writer::new();
    move |node| {
        writer.clear();
        encode_layout_part(&mut writer, node);
        let mut hasher = LayoutInputHasher::new();
        hasher.write_bytes_by_word(writer.as_slice());
        hasher.finish()
    }
}

/// node 자신의 hash와 visual order 자식 subtree hash를 합성한 subtree hash(단어 단위, ADR-0168 결정 3).
pub(crate) fn combine_subtree(
    own: LayoutInputHash,
    children: impl ExactSizeIterator<Item = LayoutInputHash>,
) -> LayoutInputHash {
    let mut hasher = LayoutInputHasher::new();
    hasher.write_hash_words(own);
    hasher.write_word(children.len() as u64);
    for child in children {
        hasher.write_hash_words(child);
    }
    hasher.finish()
}

/// 모든 node의 subtree input hash(입력 `nodes` 순서).
pub(crate) fn subtree_hashes(input: &LayoutInput, tree: &TreeIndex) -> Vec<LayoutInputHash> {
    let own: Vec<LayoutInputHash> = input.nodes.iter().map(node_hasher()).collect();
    subtree_hashes_from(&own, tree)
}

/// node 자신의 hash(`own`, 입력 순서)로 모든 subtree hash를 계산합니다.
pub(crate) fn subtree_hashes_from(
    own: &[LayoutInputHash],
    tree: &TreeIndex,
) -> Vec<LayoutInputHash> {
    let count = own.len();
    let mut order = Vec::with_capacity(count);
    let mut stack = vec![tree.root];
    while let Some(index) = stack.pop() {
        order.push(index);
        stack.extend(tree.children[index].iter().copied());
    }
    let mut hashes = vec![LayoutInputHash::from_parts(0, 0); count];
    for &index in order.iter().rev() {
        let children = &tree.children[index];
        hashes[index] = combine_subtree(own[index], children.iter().map(|&child| hashes[child]));
    }
    hashes
}

/// node 하나의 배치 결과(같은 subtree hash·측정기 revision).
#[derive(Debug, Clone)]
struct NodeEntries {
    subtree: LayoutInputHash,
    measurer: u64,
    layouts: FastMap<Request, Arc<NodeLayout>>,
}

/// 계산 간 배치 cache (X.7.2).
///
/// [`crate::engine::compute_layout_cached`]에 같은 cache를 넘기면 이전 계산의 배치 결과를 key가 같을 때 재사용합니다.
/// node마다 한 subtree hash·측정기 revision의 결과만 보관하며, 다른 hash로 저장하면 그 node의 이전 결과를 버립니다.
/// 계산이 성공하면 현재 입력에 없는 node·subtree hash가 바뀐 node·다른 측정기 revision의 entry를 지웁니다. 순회
/// API가 없어 내부 map 순서는 결과에 영향을 주지 않습니다.
#[derive(Debug, Clone, Default)]
pub struct MeasureCache {
    nodes: FastMap<StableId, NodeEntries>,
    len: usize,
    stats: LayoutCacheStats,
}

impl MeasureCache {
    /// 빈 cache.
    pub fn new() -> MeasureCache {
        MeasureCache::default()
    }

    /// entry(node·요청 쌍) 수.
    pub fn len(&self) -> usize {
        self.len
    }

    /// 비어 있는지 여부.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// 모든 entry를 지웁니다(집계는 유지).
    pub fn clear(&mut self) {
        self.nodes.clear();
        self.len = 0;
    }

    /// 지금까지의 hit/miss 집계.
    pub const fn stats(&self) -> LayoutCacheStats {
        self.stats
    }

    /// 배치 결과를 찾고 hit/miss를 집계합니다.
    pub(crate) fn get(
        &mut self,
        node: StableId,
        subtree: LayoutInputHash,
        measurer: u64,
        request: &Request,
    ) -> Option<Arc<NodeLayout>> {
        let found = self
            .nodes
            .get(&node)
            .filter(|entry| entry.subtree == subtree && entry.measurer == measurer)
            .and_then(|entry| entry.layouts.get(request).cloned());
        match found {
            Some(_) => self.stats.hits = self.stats.hits.saturating_add(1),
            None => self.stats.misses = self.stats.misses.saturating_add(1),
        }
        found
    }

    /// 배치 결과를 저장합니다. 같은 node의 다른 subtree hash·revision 결과는 버립니다.
    pub(crate) fn insert(
        &mut self,
        node: StableId,
        subtree: LayoutInputHash,
        measurer: u64,
        request: Request,
        layout: Arc<NodeLayout>,
    ) {
        let entry = self.nodes.entry(node).or_insert_with(|| NodeEntries {
            subtree,
            measurer,
            layouts: FastMap::default(),
        });
        if entry.subtree != subtree || entry.measurer != measurer {
            self.len -= entry.layouts.len();
            entry.layouts.clear();
            entry.subtree = subtree;
            entry.measurer = measurer;
        }
        if entry.layouts.insert(request, layout).is_none() {
            self.len += 1;
        }
    }

    /// node의 모든 entry를 지웁니다(증분 레이아웃에서 삭제된 node, X.7.3).
    pub(crate) fn remove_node(&mut self, node: StableId) {
        if let Some(entry) = self.nodes.remove(&node) {
            self.len -= entry.layouts.len();
        }
    }

    /// 현재 입력(node → subtree hash)과 측정기 revision에 맞지 않는 entry를 지웁니다.
    pub(crate) fn retain_current(
        &mut self,
        current: &HashMap<StableId, LayoutInputHash>,
        measurer: u64,
    ) {
        let mut removed = 0;
        self.nodes.retain(|node, entry| {
            let keep = entry.measurer == measurer && current.get(node) == Some(&entry.subtree);
            if !keep {
                removed += entry.layouts.len();
            }
            keep
        });
        self.len -= removed;
    }
}
