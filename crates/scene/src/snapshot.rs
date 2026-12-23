//! 불변 Scene Snapshot (XI.1.1).
//!
//! [`SceneSnapshot`]은 한 시점의 scene 전체입니다. document thread가 만들고 render thread가
//! 읽기만 합니다(아키텍처 §9.3). 최상위 node 목록([`SceneSnapshot::roots`])은 paint 순서이며,
//! 같은 subtree를 이전 snapshot과 `Arc`로 공유할 수 있습니다.
//!
//! 최상위 node 사이에서도 z-order 불변식(pre-order 엄격 증가, [`crate::node`] 문서)을
//! 검사합니다. 각 node는 생성 시 직접 자식을 검사했으므로 snapshot 전체가 불변식을 만족합니다.
//!
//! **semantic hash (XI.1.3)**: [`SceneSnapshot::semantic_hash`]는 revision 두 개를 뺀 canonical
//! 본문 bytes([`crate::codec`])의 FNV-1a 128 hash입니다. 같은 내용은 `Arc` 공유 구조·생성
//! 순서·scene revision과 무관하게 같은 hash가 됩니다. 변경 감지용이며 보안 hash가 아닙니다.

use std::collections::{BTreeSet, HashSet};
use std::fmt;
use std::sync::Arc;

use stellar_core_types::revision::{DocumentRevision, SceneRevision};

use crate::codec::{write_body, ByteSink};
use crate::node::{check_z_follows, SceneEditError, SceneNode, SceneResourceRef, SceneTreeError};
use crate::persistent::PersistentVec;

/// snapshot 내용의 semantic hash(FNV-1a 128).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SceneSemanticHash(
    /// hash 값.
    pub u128,
);

impl fmt::Display for SceneSemanticHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:032x}", self.0)
    }
}

/// FNV-1a 128 hasher(canonical bytes sink).
pub(crate) struct Fnv1a128(u128);

impl Fnv1a128 {
    const OFFSET_BASIS: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013B;

    pub(crate) const fn new() -> Fnv1a128 {
        Fnv1a128(Fnv1a128::OFFSET_BASIS)
    }

    pub(crate) const fn finish(&self) -> u128 {
        self.0
    }
}

impl ByteSink for Fnv1a128 {
    fn put(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u128::from(*byte);
            self.0 = self.0.wrapping_mul(Fnv1a128::PRIME);
        }
    }
}

/// 두 snapshot 사이 구조 공유 통계(XI.1.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SharingStats {
    /// 새 snapshot의 전체 node 수.
    pub total_nodes: u64,
    /// 이전 snapshot과 같은 allocation(`Arc`)을 공유하는 node 수.
    pub shared_nodes: u64,
    /// 새로 할당된 node 수.
    pub new_nodes: u64,
}

/// 불변 scene snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneSnapshot {
    document_revision: DocumentRevision,
    scene_revision: SceneRevision,
    roots: PersistentVec<Arc<SceneNode>>,
    node_count: u64,
}

impl SceneSnapshot {
    /// revision과 최상위 node(paint 순서)로 snapshot을 만듭니다.
    ///
    /// 최상위 subtree 사이에서 z-order가 엄격히 증가하지 않으면 거부합니다.
    pub fn new(
        document_revision: DocumentRevision,
        scene_revision: SceneRevision,
        roots: Vec<Arc<SceneNode>>,
    ) -> Result<SceneSnapshot, SceneTreeError> {
        let mut node_count = 0u64;
        for (index, root) in roots.iter().enumerate() {
            if index > 0 {
                check_z_follows(roots[index - 1].last_z(), root.z())?;
            }
            node_count = node_count.saturating_add(root.subtree_len());
        }
        Ok(SceneSnapshot {
            document_revision,
            scene_revision,
            roots: PersistentVec::from_vec(roots),
            node_count,
        })
    }

    /// `path`(최상위 index, 자식 index, …) 위치의 node를 `node`로 바꾼 새 snapshot(XI.1.4).
    ///
    /// root에서 대상까지의 조상 node만 새로 할당하고(path copying), 나머지 node·자식 목록
    /// chunk·clip·paint는 이 snapshot과 공유합니다. 이 snapshot은 바뀌지 않습니다. 새 subtree의
    /// z-order가 앞뒤 node 사이에 맞지 않으면 거부하며, 검사는 경로 주변만 봅니다.
    pub fn replace_node(
        &self,
        document_revision: DocumentRevision,
        scene_revision: SceneRevision,
        path: &[usize],
        node: Arc<SceneNode>,
    ) -> Result<SceneSnapshot, SceneEditError> {
        let (&root_index, rest) = path.split_first().ok_or(SceneEditError::EmptyPath)?;
        let old_root = self
            .roots
            .get(root_index)
            .ok_or(SceneEditError::PathOutOfRange {
                level: 0,
                index: root_index,
            })?;
        let new_root = replace_below(old_root, rest, node)?;
        if let Some(previous) = root_index.checked_sub(1).and_then(|i| self.roots.get(i)) {
            check_z_follows(previous.last_z(), new_root.z())?;
        }
        if let Some(next) = self.roots.get(root_index + 1) {
            check_z_follows(new_root.last_z(), next.z())?;
        }
        let node_count = self
            .node_count
            .saturating_sub(old_root.subtree_len())
            .saturating_add(new_root.subtree_len());
        let roots = self
            .roots
            .set(root_index, new_root)
            .ok_or(SceneEditError::PathOutOfRange {
                level: 0,
                index: root_index,
            })?;
        Ok(SceneSnapshot {
            document_revision,
            scene_revision,
            roots,
            node_count,
        })
    }

    /// `previous`와의 구조 공유 통계. 공유 subtree는 내려가지 않고 크기만 셉니다.
    pub fn sharing_with(&self, previous: &SceneSnapshot) -> SharingStats {
        let seen: HashSet<*const SceneNode> = previous
            .iter_preorder()
            .map(|node| node as *const SceneNode)
            .collect();
        let mut shared_nodes = 0u64;
        let mut new_nodes = 0u64;
        let mut stack: Vec<&Arc<SceneNode>> = self.roots.iter().collect();
        while let Some(node) = stack.pop() {
            if seen.contains(&Arc::as_ptr(node)) {
                shared_nodes = shared_nodes.saturating_add(node.subtree_len());
            } else {
                new_nodes += 1;
                stack.extend(node.children());
            }
        }
        SharingStats {
            total_nodes: self.node_count,
            shared_nodes,
            new_nodes,
        }
    }

    /// 최상위 node 목록(구조 공유 vector).
    pub const fn root_list(&self) -> &PersistentVec<Arc<SceneNode>> {
        &self.roots
    }

    /// 이 snapshot을 만든 document revision.
    pub const fn document_revision(&self) -> DocumentRevision {
        self.document_revision
    }

    /// scene revision(snapshot 세대 번호).
    pub const fn scene_revision(&self) -> SceneRevision {
        self.scene_revision
    }

    /// 최상위 node 수.
    pub fn root_count(&self) -> usize {
        self.roots.len()
    }

    /// `index`번째 최상위 node.
    pub fn root(&self, index: usize) -> Option<&Arc<SceneNode>> {
        self.roots.get(index)
    }

    /// 최상위 node들(paint 순서).
    pub fn roots(&self) -> crate::persistent::Iter<'_, Arc<SceneNode>> {
        self.roots.iter()
    }

    /// 전체 node 수.
    pub const fn node_count(&self) -> u64 {
        self.node_count
    }

    /// 모든 node를 pre-order(paint 순서: 부모 → 자식 순)로 순회합니다.
    ///
    /// 재귀 없이 명시적 stack을 써서 깊은 tree에서도 호출 stack을 소모하지 않습니다.
    pub fn iter_preorder(&self) -> PreOrder<'_> {
        let mut stack: Vec<&SceneNode> = self.roots.iter().map(|root| &**root).collect();
        stack.reverse();
        PreOrder { stack }
    }

    /// snapshot이 참조하는 외부 resource 집합(정렬, 중복 제거).
    pub fn resource_refs(&self) -> BTreeSet<SceneResourceRef> {
        self.iter_preorder()
            .filter_map(|node| node.content().resource())
            .collect()
    }

    /// revision을 뺀 내용의 semantic hash. 같은 내용이면 같은 값입니다.
    pub fn semantic_hash(&self) -> SceneSemanticHash {
        let mut hasher = Fnv1a128::new();
        write_body(self, &mut hasher);
        SceneSemanticHash(hasher.finish())
    }
}

/// [`SceneSnapshot::iter_preorder`] 반복자.
#[derive(Debug)]
pub struct PreOrder<'a> {
    stack: Vec<&'a SceneNode>,
}

impl<'a> Iterator for PreOrder<'a> {
    type Item = &'a SceneNode;

    fn next(&mut self) -> Option<&'a SceneNode> {
        let node = self.stack.pop()?;
        // 자식을 역순으로 쌓아 paint 순서대로 꺼냅니다.
        let start = self.stack.len();
        self.stack.extend(node.children().map(|child| &**child));
        self.stack[start..].reverse();
        Some(node)
    }
}

/// `root` 아래 `path` 위치를 `replacement`로 바꾼 새 node(경로 복사).
///
/// `path[k]`는 `k + 1`단계 index입니다. 경로를 먼저 끝까지 확인한 뒤 아래에서 위로 조상을
/// 다시 만들며, 재귀하지 않아 경로가 수십만 단이어도 호출 stack을 소모하지 않습니다.
fn replace_below(
    root: &Arc<SceneNode>,
    path: &[usize],
    replacement: Arc<SceneNode>,
) -> Result<Arc<SceneNode>, SceneEditError> {
    let mut ancestors: Vec<&Arc<SceneNode>> = Vec::with_capacity(path.len());
    let mut node = root;
    for (offset, &index) in path.iter().enumerate() {
        ancestors.push(node);
        node = node.child(index).ok_or(SceneEditError::PathOutOfRange {
            level: offset + 1,
            index,
        })?;
    }
    let mut current = replacement;
    for (offset, (ancestor, &index)) in ancestors.iter().zip(path).enumerate().rev() {
        let level = offset + 1;
        current = ancestor
            .with_child_replaced(index, current)
            .map(Arc::new)
            .map_err(|error| match error {
                SceneEditError::PathOutOfRange { index, .. } => {
                    SceneEditError::PathOutOfRange { level, index }
                }
                other => other,
            })?;
    }
    Ok(current)
}
