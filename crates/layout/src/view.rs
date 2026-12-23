//! layout tree view (X.1.2).
//!
//! 레이아웃 엔진은 문서 모델 crate에 의존하지 않습니다(core-types만 의존). 문서 쪽 adapter는
//! [`LayoutSource`]를 구현해 **이미 해석된** node를 읽기 전용으로 제공하고, [`build_layout_tree`]가
//! 그 tree를 레이아웃 입력([`LayoutInput`])으로 펼칩니다. view는 원천을 `&self`로만 읽으며 문서를
//! 수정하지 않습니다(trait에 변경 API가 없음).
//!
//! # 원천이 책임지는 값
//!
//! - **ComponentInstance virtual subtree**(IX.2.2): 인스턴스 node의 [`LayoutSource::children`]은
//!   expansion view의 가상 자식(정의 tree 투영, slot 투영 포함)입니다. 정의 node를 복제하지 않고 key로만
//!   가리킵니다. 가상 node의 layout id는 [`virtual_layout_id`]로 만들 수 있습니다.
//! - **View Variant 적용 결과**(IX.7.6)와 instance override·binding: [`SourceNode::Node`]의 속성은 적용이
//!   끝난 최종 값입니다. view는 값을 다시 해석하지 않고 그대로 읽습니다.
//!
//! # view가 하는 일
//!
//! - **Fragment flatten**(VI.4.1, 아키텍처 12.4): Fragment는 자체 box·좌표계가 없으므로 결과에 나타나지
//!   않습니다. Fragment의 자식은 Fragment 자리에서(visual order 유지) 가장 가까운 box 조상의 자식이
//!   됩니다. 중첩 Fragment도 같은 규칙으로 깊이 우선 펼칩니다. 숨겨진 Fragment의 자식은 숨김으로
//!   펼칩니다(Fragment의 표시 여부가 자식 전체에 적용).
//! - **visual order**: 펼친 자식 순서를 view 전용 균등 분포 [`OrderKey`]로 다시 매깁니다. 문서
//!   OrderKey를 그대로 쓰지 않습니다(Fragment 안팎 key를 섞으면 순서가 보존되지 않음).
//! - **검증**: 결과 입력은 [`LayoutInput::validate`]를 통과해야 합니다. 같은 원천 key가 두 번 나오면
//!   (공유 자식·순환) [`ViewError::RepeatedSourceNode`], 두 key가 같은 layout id를 쓰면
//!   [`ViewError::DuplicateLayoutId`]입니다. 펼치기는 반복(비재귀)이며 방문 node 수는
//!   [`MAX_VIEW_NODES`]까지입니다.
//!
//! 결과 node 순서는 box tree pre-order(부모 다음 자식, 자식은 visual order)입니다.

use std::fmt;
use std::hash::Hash;

use stellar_core_types::ids::StableId;
use stellar_core_types::order_key::OrderKey;

use crate::cache::LayoutInputHasher;
use crate::error::LayoutError;
use crate::fast_hash::{FastMap, FastSet};
use crate::input::{LayoutChild, LayoutInput, LayoutNode};
use crate::style::Display;

/// view가 방문하는 원천 node(box + Fragment) 수 상한(프로젝트 전체 node 상한과 같은 값).
pub const MAX_VIEW_NODES: usize = 1_000_000;

/// 원천 node 하나 (X.1.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceNode {
    /// 레이아웃 box를 가진 node. 속성은 View Variant·override 적용이 끝난 값입니다. `id`·`children`
    /// 필드는 view가 다시 씁니다(원천 값은 무시). 숨긴 Fragment 아래 node는 `display: none`이 됩니다.
    Node(Box<LayoutNode>),
    /// 자체 box가 없는 Fragment(VI.4.1).
    Fragment {
        /// Fragment 표시 여부. `false`면 펼친 자식이 모두 숨김입니다.
        visible: bool,
    },
}

/// 레이아웃이 읽는 원천 tree (X.1.2).
///
/// 모든 메서드는 `&self`이며 원천을 바꾸지 않아야 합니다. 같은 key에 대한 응답은 한 번의
/// [`build_layout_tree`] 동안 일정해야 합니다.
pub trait LayoutSource {
    /// 원천 node key(scene StableId, expansion 가상 id 등).
    type Key: Clone + Eq + Hash + fmt::Debug;
    /// 원천 읽기 오류.
    type Error: Clone + fmt::Debug;

    /// view root key. root는 Fragment일 수 없습니다.
    fn root(&self) -> Self::Key;

    /// node 내용.
    fn node(&self, key: &Self::Key) -> Result<SourceNode, Self::Error>;

    /// 자식 key 목록(visual order). Fragment도 자식을 가지며, ComponentInstance는 virtual subtree
    /// 자식(expansion view의 가상 root)을 돌려줍니다.
    fn children(&self, key: &Self::Key) -> Result<Vec<Self::Key>, Self::Error>;

    /// box node의 layout id. Fragment에는 호출하지 않습니다.
    fn layout_id(&self, key: &Self::Key) -> StableId;

    /// Fragment면 `Some(표시 여부)`, box node면 `None`.
    ///
    /// [`flatten_children`]이 자식 종류만 알면 되는 증분 경로에서 box node 내용([`LayoutSource::node`])을 만들지
    /// 않도록 원천이 싸게 답할 수 있습니다. 기본 구현은 [`LayoutSource::node`]를 읽습니다.
    fn fragment(&self, key: &Self::Key) -> Result<Option<bool>, Self::Error> {
        Ok(match self.node(key)? {
            SourceNode::Fragment { visible } => Some(visible),
            SourceNode::Node(_) => None,
        })
    }
}

/// box node `host`의 자식을 Fragment를 펼쳐 visual order로 모읍니다(X.1.2 증분 경로).
///
/// 결과는 (box 자식 key, Fragment 조상이 모두 보이는지)입니다. [`build_layout_tree`]와 같은 펼치기 규칙이며, 숨긴
/// Fragment 아래 box는 `false`입니다(view는 그 node를 `display: none`으로 둠). `fragments`에는 지나간 Fragment key를
/// 넣습니다. 반복·상한 검사는 하지 않으므로 호출자가 결과를 [`crate::incremental::IncrementalLayout`]처럼 tree를
/// 검증하는 곳에 넘겨야 합니다.
pub fn flatten_children<S: LayoutSource>(
    source: &S,
    host: &S::Key,
    fragments: &mut Vec<S::Key>,
) -> Result<Vec<(S::Key, bool)>, S::Error> {
    flatten_core(
        host,
        |key| source.children(key),
        |key, _| source.fragment(key),
        |key| fragments.push(key.clone()),
    )
}

/// Fragment 펼치기 규칙 하나(X.1.2). `classify`는 key가 Fragment면 `Some(표시 여부)`, box면 `None`이고, 두 번째
/// 인자는 아직 꺼내지 않은 key 수입니다(상한 검사용). 결과는 (box key, Fragment 조상이 모두 보이는지)입니다.
fn flatten_core<K: Clone, E>(
    host: &K,
    children: impl Fn(&K) -> Result<Vec<K>, E>,
    mut classify: impl FnMut(&K, usize) -> Result<Option<bool>, E>,
    mut on_fragment: impl FnMut(&K),
) -> Result<Vec<(K, bool)>, E> {
    let first = children(host)?;
    // (key, Fragment 조상 표시 여부). 뒤에서 꺼내므로 역순으로 넣습니다.
    let mut pending: Vec<(K, bool)> = first.into_iter().rev().map(|key| (key, true)).collect();
    let mut flat = Vec::new();
    while let Some((key, inherited)) = pending.pop() {
        match classify(&key, pending.len())? {
            Some(visible) => {
                on_fragment(&key);
                let grand = children(&key)?;
                let shown = inherited && visible;
                pending.extend(grand.into_iter().rev().map(|child| (child, shown)));
            }
            None => flat.push((key, inherited)),
        }
    }
    Ok(flat)
}

/// 펼친 자식 수만큼의 view 전용 순서 key(균등 분포). [`build_layout_tree`]와 증분 경로가 같은 key를 씁니다.
pub fn view_order_keys(count: usize) -> Vec<OrderKey> {
    OrderKey::evenly_spaced(count)
}

/// view 구성 오류 (X.1.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewError<K, E> {
    /// 원천 읽기 실패.
    Source(E),
    /// root가 Fragment입니다(Fragment는 box가 없어 layout root가 될 수 없음).
    FragmentRoot,
    /// 같은 원천 key가 두 번 나왔습니다(공유 자식 또는 순환).
    RepeatedSourceNode {
        /// 반복된 key.
        key: K,
    },
    /// 서로 다른 원천 key가 같은 layout id를 씁니다.
    DuplicateLayoutId {
        /// 중복 layout id.
        id: StableId,
    },
    /// 방문 node 수가 [`MAX_VIEW_NODES`]를 넘습니다.
    NodeLimitExceeded {
        /// 상한.
        limit: usize,
    },
    /// 펼친 입력이 레이아웃 검증을 통과하지 못했습니다.
    Layout(LayoutError),
}

impl<K: fmt::Debug, E: fmt::Debug> fmt::Display for ViewError<K, E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ViewError::Source(error) => write!(f, "layout 원천 읽기 실패: {error:?}"),
            ViewError::FragmentRoot => f.write_str("Fragment는 layout root가 될 수 없습니다"),
            ViewError::RepeatedSourceNode { key } => {
                write!(f, "원천 node {key:?}가 tree에 두 번 나옵니다")
            }
            ViewError::DuplicateLayoutId { id } => {
                write!(f, "서로 다른 원천 node가 layout id {id}를 함께 씁니다")
            }
            ViewError::NodeLimitExceeded { limit } => {
                write!(f, "layout view node 수가 상한 {limit}을 넘습니다")
            }
            ViewError::Layout(error) => write!(f, "layout view 검증 실패: {error}"),
        }
    }
}

impl<K: fmt::Debug, E: fmt::Debug> std::error::Error for ViewError<K, E> {}

/// 원천 `S`의 view 오류.
pub type SourceViewError<S> = ViewError<<S as LayoutSource>::Key, <S as LayoutSource>::Error>;

/// 펼친 layout tree와 원천 대응표 (X.1.2).
#[derive(Debug, Clone)]
pub struct LayoutTreeView<K> {
    input: LayoutInput,
    origin: FastMap<StableId, K>,
    ids: FastMap<K, StableId>,
    fragments: FastMap<K, StableId>,
}

impl<K: Clone + Eq + Hash> LayoutTreeView<K> {
    /// 레이아웃 입력.
    pub fn input(&self) -> &LayoutInput {
        &self.input
    }

    /// 레이아웃 입력을 꺼냅니다.
    pub fn into_input(self) -> LayoutInput {
        self.input
    }

    /// layout id의 원천 key.
    pub fn source_key(&self, id: StableId) -> Option<&K> {
        self.origin.get(&id)
    }

    /// box 원천 key의 layout id. Fragment·view 밖 key는 `None`입니다.
    pub fn layout_id(&self, key: &K) -> Option<StableId> {
        self.ids.get(key).copied()
    }

    /// Fragment의 자식을 받아 펼친 box 조상(layout id). Fragment가 아니면 `None`입니다.
    ///
    /// Fragment 자식 목록·표시 여부 변경은 이 node의 자식 변경으로 전파해야 합니다(X.7.1).
    pub fn fragment_host(&self, key: &K) -> Option<StableId> {
        self.fragments.get(key).copied()
    }

    /// box node 수.
    pub fn len(&self) -> usize {
        self.input.nodes.len()
    }

    /// box node가 없는지 여부(검증된 view는 root가 있어 항상 `false`).
    pub fn is_empty(&self) -> bool {
        self.input.nodes.is_empty()
    }
}

/// expansion 가상 node `(인스턴스 chain, 정의 node)`의 결정적 layout id (X.1.2).
///
/// 같은 정의 node라도 인스턴스 chain이 다르면 다른 id입니다. id는 domain 분리된
/// [`LayoutInputHasher`] 두 값(128비트)이며 UUID version 8·variant `10`으로 표시해 실제 문서
/// StableId(version 7)와 겹치지 않습니다. 런타임 전용이며 저장하지 않습니다.
pub fn virtual_layout_id(instances: &[StableId], source: StableId) -> StableId {
    let mut hasher = LayoutInputHasher::new();
    hasher.write_bytes(b"stellar-layout/virtual-node/v1");
    hasher.write_u64(instances.len() as u64);
    for instance in instances {
        hasher.write_stable_id(*instance);
    }
    hasher.write_stable_id(source);
    let hash = hasher.finish();
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&hash.raw().to_be_bytes());
    bytes[8..].copy_from_slice(&hash.check().to_be_bytes());
    bytes[6] = (bytes[6] & 0x0F) | 0x80;
    bytes[8] = (bytes[8] & 0x3F) | 0x80;
    StableId::from_bytes(bytes)
}

/// 펼치는 중인 box node(원천 key, 내용, layout id).
struct PendingBox<K> {
    key: K,
    node: LayoutNode,
    id: StableId,
}

/// view 구성 상태.
struct Builder<'s, S: LayoutSource> {
    source: &'s S,
    // 문서 전체 node를 한 번씩 넣는 표라 빠른 hasher를 씁니다(ADR-0168 결정 3).
    seen: FastSet<S::Key>,
    origin: FastMap<StableId, S::Key>,
    ids: FastMap<S::Key, StableId>,
    fragments: FastMap<S::Key, StableId>,
}

impl<S: LayoutSource> Builder<'_, S> {
    /// 원천 key를 처음 방문함을 기록합니다.
    fn visit(&mut self, key: &S::Key) -> Result<(), SourceViewError<S>> {
        if self.seen.len() >= MAX_VIEW_NODES {
            return Err(ViewError::NodeLimitExceeded {
                limit: MAX_VIEW_NODES,
            });
        }
        if !self.seen.insert(key.clone()) {
            return Err(ViewError::RepeatedSourceNode { key: key.clone() });
        }
        Ok(())
    }

    /// 아직 방문하지 않은 `pending`개를 더해도 상한 안인지 검사합니다(큰 자식 목록을 쌓기 전에 거부).
    fn check_pending(&self, pending: usize) -> Result<(), SourceViewError<S>> {
        if self.seen.len().saturating_add(pending) > MAX_VIEW_NODES {
            return Err(ViewError::NodeLimitExceeded {
                limit: MAX_VIEW_NODES,
            });
        }
        Ok(())
    }

    /// box node의 layout id를 등록합니다.
    fn register(&mut self, key: &S::Key) -> Result<StableId, SourceViewError<S>> {
        let id = self.source.layout_id(key);
        if self.origin.insert(id, key.clone()).is_some() {
            return Err(ViewError::DuplicateLayoutId { id });
        }
        self.ids.insert(key.clone(), id);
        Ok(id)
    }

    /// `host` box의 자식을 Fragment를 펼쳐 visual order로 모읍니다([`flatten_core`] 규칙).
    fn flatten(
        &mut self,
        host: &PendingBox<S::Key>,
    ) -> Result<Vec<PendingBox<S::Key>>, SourceViewError<S>> {
        let source = self.source;
        let first = source.children(&host.key).map_err(ViewError::Source)?;
        self.check_pending(first.len())?;
        let mut nodes: FastMap<S::Key, LayoutNode> = FastMap::default();
        let mut fragments = Vec::new();
        let builder = std::cell::RefCell::new(&mut *self);
        let flat = flatten_core(
            &host.key,
            |key| {
                let grand = source.children(key).map_err(ViewError::Source)?;
                builder.borrow().check_pending(grand.len())?;
                Ok(grand)
            },
            |key, pending| {
                let mut b = builder.borrow_mut();
                b.check_pending(pending)?;
                b.visit(key)?;
                match source.node(key).map_err(ViewError::Source)? {
                    SourceNode::Fragment { visible } => Ok(Some(visible)),
                    SourceNode::Node(node) => {
                        nodes.insert(key.clone(), *node);
                        Ok(None)
                    }
                }
            },
            |key| fragments.push(key.clone()),
        )?;
        for key in fragments {
            self.fragments.insert(key, host.id);
        }
        let mut out = Vec::with_capacity(flat.len());
        for (key, shown) in flat {
            let mut node = nodes.remove(&key).expect("box node는 classify에서 읽음");
            if !shown {
                node.style.display = Display::None;
            }
            let id = self.register(&key)?;
            out.push(PendingBox { key, node, id });
        }
        Ok(out)
    }
}

/// 원천 tree를 Fragment를 펼친 레이아웃 입력으로 만듭니다 (X.1.2).
///
/// 원천은 읽기만 합니다. 결과 입력은 검증을 통과한 상태입니다.
pub fn build_layout_tree<S: LayoutSource>(
    source: &S,
) -> Result<LayoutTreeView<S::Key>, SourceViewError<S>> {
    let mut builder = Builder {
        source,
        seen: FastSet::default(),
        origin: FastMap::default(),
        ids: FastMap::default(),
        fragments: FastMap::default(),
    };
    let root_key = source.root();
    builder.visit(&root_key)?;
    let root_node = match source.node(&root_key).map_err(ViewError::Source)? {
        SourceNode::Node(node) => *node,
        SourceNode::Fragment { .. } => return Err(ViewError::FragmentRoot),
    };
    let root_id = builder.register(&root_key)?;
    let mut work = vec![PendingBox {
        key: root_key,
        node: root_node,
        id: root_id,
    }];
    let mut nodes = Vec::new();
    while let Some(entry) = work.pop() {
        let flat = builder.flatten(&entry)?;
        let PendingBox { node, id, .. } = entry;
        let keys = view_order_keys(flat.len());
        let children = flat
            .iter()
            .zip(keys)
            .map(|(child, order_key)| LayoutChild {
                id: child.id,
                order_key,
            })
            .collect();
        nodes.push(LayoutNode {
            id,
            children,
            ..node
        });
        // 첫 자식이 먼저 나오도록 역순으로 넣어 pre-order를 만듭니다.
        work.extend(flat.into_iter().rev());
    }
    let input = LayoutInput::new(root_id, nodes);
    input.validate().map_err(ViewError::Layout)?;
    Ok(LayoutTreeView {
        input,
        origin: builder.origin,
        ids: builder.ids,
        fragments: builder.fragments,
    })
}
