//! 구조 공유 persistent vector (XI.1.4).
//!
//! [`PersistentVec`]은 32갈래 trie(bit-partitioned vector trie)입니다. 원소는 크기 32 이하의
//! leaf chunk에, chunk는 크기 32 이하의 branch에 `Arc`로 담깁니다. [`PersistentVec::set`]은
//! root에서 해당 leaf까지의 경로(높이 h면 chunk h개, 각 32칸 이하)만 새로 할당하고 나머지
//! chunk는 이전 vector와 공유합니다(path copying). 이전 vector는 바뀌지 않습니다.
//!
//! scene node의 자식 목록과 snapshot의 최상위 node 목록이 이 타입을 써서, 자식이 수만 개인
//! frame에서도 자식 하나를 바꿀 때 O(log₃₂ n) chunk만 새로 만듭니다.
//!
//! chunk는 크기가 정해진 `Arc<Vec<_>>`로 담아 [`Arc::into_inner`]로 유일 소유 chunk를 넘겨받을
//! 수 있게 합니다. [`PersistentVec::release_unique`]는 이 성질로 경로 복사한 이전 version을
//! 해제할 때 그 version만 가진 chunk만 풀고 공유 chunk는 참조만 줄입니다.

use std::fmt;
use std::sync::{Arc, OnceLock};

const BITS: u32 = 5;
pub(crate) const WIDTH: usize = 1 << BITS;
const MASK: usize = WIDTH - 1;

enum Chunk<T> {
    Ready(Data<T>),
    Deferred(Arc<Deferred<T>>),
}

enum Data<T> {
    Leaf(Arc<Vec<T>>),
    Branch(Arc<Vec<Chunk<T>>>),
}

type Project<T> = Arc<dyn Fn(&T) -> T + Send + Sync>;

struct Deferred<T> {
    source: Chunk<T>,
    project: Project<T>,
    result: OnceLock<Data<T>>,
}

impl<T> Clone for Chunk<T> {
    fn clone(&self) -> Chunk<T> {
        match self {
            Chunk::Ready(Data::Leaf(leaf)) => Chunk::Ready(Data::Leaf(Arc::clone(leaf))),
            Chunk::Ready(Data::Branch(branch)) => Chunk::Ready(Data::Branch(Arc::clone(branch))),
            Chunk::Deferred(deferred) => Chunk::Deferred(Arc::clone(deferred)),
        }
    }
}

impl<T> Chunk<T> {
    fn project(&self, project: &Project<T>) -> Self {
        Chunk::Deferred(Arc::new(Deferred {
            source: self.clone(),
            project: Arc::clone(project),
            result: OnceLock::new(),
        }))
    }

    fn read(&self) -> &Data<T> {
        match self {
            Chunk::Ready(data) => data,
            Chunk::Deferred(deferred) => deferred.result.get_or_init(|| {
                let project = &deferred.project;
                match deferred.source.read() {
                    Data::Leaf(items) => {
                        Data::Leaf(Arc::new(items.iter().map(&**project).collect()))
                    }
                    Data::Branch(parts) => Data::Branch(Arc::new(
                        parts.iter().map(|part| part.project(project)).collect(),
                    )),
                }
            }),
        }
    }
}

/// 구조 공유 불변 vector.
pub struct PersistentVec<T> {
    len: usize,
    /// root에서 leaf까지 내려갈 때 첫 branch가 쓰는 bit shift(root가 leaf면 0).
    shift: u32,
    root: Option<Chunk<T>>,
}

impl<T> Clone for PersistentVec<T> {
    /// root 참조만 복제합니다(O(1)).
    fn clone(&self) -> PersistentVec<T> {
        PersistentVec {
            len: self.len,
            shift: self.shift,
            root: self.root.clone(),
        }
    }
}

impl<T> Default for PersistentVec<T> {
    fn default() -> PersistentVec<T> {
        PersistentVec::new()
    }
}

impl<T> PersistentVec<T> {
    /// 빈 vector.
    pub const fn new() -> PersistentVec<T> {
        PersistentVec {
            len: 0,
            shift: 0,
            root: None,
        }
    }

    /// Map an immutable list a chunk at a time. A point query need not place
    /// every sibling just to reach one child of a moved container.
    pub(crate) fn projected(&self, project: impl Fn(&T) -> T + Send + Sync + 'static) -> Self {
        let project: Project<T> = Arc::new(project);
        Self {
            len: self.len,
            shift: self.shift,
            root: self.root.as_ref().map(|chunk| chunk.project(&project)),
        }
    }

    /// 원소 수.
    pub const fn len(&self) -> usize {
        self.len
    }

    /// 비어 있으면 참입니다.
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// `index`번째 원소.
    pub fn get(&self, index: usize) -> Option<&T> {
        if index >= self.len {
            return None;
        }
        let mut chunk = self.root.as_ref()?;
        let mut shift = self.shift;
        loop {
            match chunk.read() {
                Data::Branch(branch) => {
                    chunk = branch.get((index >> shift) & MASK)?;
                    shift = shift.checked_sub(BITS)?;
                }
                Data::Leaf(leaf) => return leaf.get(index & MASK),
            }
        }
    }

    /// 마지막 원소.
    pub fn last(&self) -> Option<&T> {
        self.len.checked_sub(1).and_then(|index| self.get(index))
    }

    /// 앞에서부터 순회합니다.
    pub fn iter(&self) -> Iter<'_, T> {
        let mut iter = Iter {
            stack: Vec::new(),
            leaf: &[],
            pos: 0,
        };
        match self.root.as_ref().map(Chunk::read) {
            None => {}
            Some(Data::Leaf(leaf)) => iter.leaf = leaf.as_slice(),
            Some(Data::Branch(branch)) => iter.stack.push((branch.as_slice(), 0)),
        }
        iter
    }

    /// 두 vector가 공유하는 leaf chunk 수(같은 위치의 같은 `Arc`). 구조 공유 진단용입니다.
    pub fn shared_leaf_chunks(&self, other: &PersistentVec<T>) -> usize {
        fn walk<T>(a: &Chunk<T>, b: &Chunk<T>) -> usize {
            match (a.read(), b.read()) {
                (Data::Leaf(x), Data::Leaf(y)) => usize::from(Arc::ptr_eq(x, y)),
                (Data::Branch(x), Data::Branch(y)) => {
                    if Arc::ptr_eq(x, y) {
                        x.iter().map(leaf_count).sum()
                    } else {
                        x.iter().zip(y.iter()).map(|(a, b)| walk(a, b)).sum()
                    }
                }
                _ => 0,
            }
        }
        fn leaf_count<T>(chunk: &Chunk<T>) -> usize {
            match chunk.read() {
                Data::Leaf(_) => 1,
                Data::Branch(branch) => branch.iter().map(leaf_count).sum(),
            }
        }
        match (&self.root, &other.root) {
            (Some(a), Some(b)) if self.shift == other.shift => walk(a, b),
            _ => 0,
        }
    }

    /// `old`와 같은 위치의 chunk를 공유하지 않는 원소만 앞에서부터 넘깁니다. 경로 복사로 만든 다음 version과 이전
    /// version을 비교하면 바뀐 경로의 leaf 원소만 봅니다. 길이나 높이가 다르면 모든 원소를 넘깁니다.
    pub fn for_each_unshared<'s>(&'s self, old: &PersistentVec<T>, mut f: impl FnMut(&'s T)) {
        fn all<'c, T>(chunk: &'c Chunk<T>, f: &mut impl FnMut(&'c T)) {
            match chunk.read() {
                Data::Leaf(leaf) => leaf.iter().for_each(f),
                Data::Branch(branch) => branch.iter().for_each(|c| all(c, f)),
            }
        }
        fn walk<'c, T>(new: &'c Chunk<T>, old: &Chunk<T>, f: &mut impl FnMut(&'c T)) {
            if matches!((new, old), (Chunk::Deferred(a), Chunk::Deferred(b)) if Arc::ptr_eq(a, b)) {
                return;
            }
            match (new.read(), old.read()) {
                (Data::Leaf(a), Data::Leaf(b)) if Arc::ptr_eq(a, b) => {}
                (Data::Branch(a), Data::Branch(b)) if Arc::ptr_eq(a, b) => {}
                (Data::Branch(a), Data::Branch(b)) if a.len() == b.len() => {
                    for (x, y) in a.iter().zip(b.iter()) {
                        walk(x, y, f);
                    }
                }
                _ => all(new, f),
            }
        }
        match (&self.root, &old.root) {
            (Some(new), Some(previous)) if self.len == old.len && self.shift == old.shift => {
                walk(new, previous, &mut f)
            }
            (Some(new), _) => all(new, &mut f),
            (None, _) => {}
        }
    }

    /// vector를 해제하면서, 이 vector가 마지막 참조인 chunk의 원소만 `out`으로 옮깁니다.
    ///
    /// 다른 vector와 공유하는 chunk는 참조만 하나 줄이고 내려가지 않습니다. 그래서 경로 복사로
    /// 만든 이전 version을 해제하는 비용은 전체 길이가 아니라 그 version만 가진 chunk 수에
    /// 비례합니다(XI.1.4 비용 모델). chunk는 [`Arc::into_inner`]로 넘겨받으므로 같은 chunk를
    /// 여러 thread가 동시에 해제해도 정확히 하나만 원소를 받고, 원소는 복제하지 않고 옮깁니다.
    /// trie는 명시적 stack으로 순회합니다.
    ///
    /// 반환값은 참조를 놓은 chunk 수(내려간 chunk와 공유라서 멈춘 chunk 모두)입니다. 해제 비용
    /// 진단에 씁니다.
    pub fn release_unique(self, out: &mut Vec<T>) -> usize {
        let mut released = 0usize;
        // Most lists fit in one leaf. Reuse branch storage for pending
        // chunks instead of allocating a stack for each small list.
        let mut first = self.root;
        let mut stack = Vec::new();
        while let Some(chunk) = first.take().or_else(|| stack.pop()) {
            released += 1;
            let data = match chunk {
                Chunk::Ready(data) => data,
                Chunk::Deferred(deferred) => {
                    let Some(deferred) = Arc::into_inner(deferred) else {
                        continue;
                    };
                    // The source belongs to the old list. Only detach items
                    // materialized in this projection, never compute them in Drop.
                    let Some(data) = deferred.result.into_inner() else {
                        continue;
                    };
                    data
                }
            };
            match data {
                Data::Leaf(leaf) => {
                    if let Some(items) = Arc::into_inner(leaf) {
                        out.extend(items);
                    }
                }
                Data::Branch(branch) => {
                    if let Some(chunks) = Arc::into_inner(branch) {
                        if stack.is_empty() {
                            stack = chunks;
                        } else {
                            stack.extend(chunks);
                        }
                    }
                }
            }
        }
        released
    }
}

impl<T: Clone> PersistentVec<T> {
    /// `Vec`에서 만듭니다(chunk를 왼쪽부터 가득 채움).
    pub fn from_vec(items: Vec<T>) -> PersistentVec<T> {
        let len = items.len();
        if len == 0 {
            return PersistentVec::new();
        }
        if len <= WIDTH {
            return PersistentVec {
                len,
                shift: 0,
                root: Some(Chunk::Ready(Data::Leaf(Arc::new(items)))),
            };
        }
        let mut level: Vec<Chunk<T>> = items
            .chunks(WIDTH)
            .map(|chunk| Chunk::Ready(Data::Leaf(Arc::new(chunk.to_vec()))))
            .collect();
        let mut shift = 0;
        while level.len() > 1 {
            level = level
                .chunks(WIDTH)
                .map(|chunk| Chunk::Ready(Data::Branch(Arc::new(chunk.to_vec()))))
                .collect();
            shift += BITS;
        }
        PersistentVec {
            len,
            shift,
            root: level.pop(),
        }
    }

    /// `index`번째 원소를 바꾼 새 vector. 경로 밖의 chunk는 공유합니다.
    ///
    /// 범위 밖이면 `None`.
    pub fn set(&self, index: usize, value: T) -> Option<PersistentVec<T>> {
        if index >= self.len {
            return None;
        }
        fn replace<T: Clone>(
            chunk: &Chunk<T>,
            shift: u32,
            index: usize,
            value: T,
        ) -> Option<Chunk<T>> {
            match chunk.read() {
                Data::Leaf(leaf) => {
                    let mut items: Vec<T> = leaf.to_vec();
                    *items.get_mut(index & MASK)? = value;
                    Some(Chunk::Ready(Data::Leaf(Arc::new(items))))
                }
                Data::Branch(branch) => {
                    let slot = (index >> shift) & MASK;
                    let child = replace(branch.get(slot)?, shift.checked_sub(BITS)?, index, value)?;
                    let mut chunks: Vec<Chunk<T>> = branch.to_vec();
                    *chunks.get_mut(slot)? = child;
                    Some(Chunk::Ready(Data::Branch(Arc::new(chunks))))
                }
            }
        }
        let root = replace(self.root.as_ref()?, self.shift, index, value)?;
        Some(PersistentVec {
            len: self.len,
            shift: self.shift,
            root: Some(root),
        })
    }

    /// 모든 원소를 `Vec`으로 복사합니다.
    pub fn to_vec(&self) -> Vec<T> {
        self.iter().cloned().collect()
    }
}

impl<T: Clone> FromIterator<T> for PersistentVec<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> PersistentVec<T> {
        PersistentVec::from_vec(iter.into_iter().collect())
    }
}

impl<T: PartialEq> PartialEq for PersistentVec<T> {
    /// 원소 값으로 비교합니다(공유 구조와 무관).
    fn eq(&self, other: &PersistentVec<T>) -> bool {
        self.len == other.len && self.iter().zip(other.iter()).all(|(a, b)| a == b)
    }
}

impl<T: Eq> Eq for PersistentVec<T> {}

impl<T: fmt::Debug> fmt::Debug for PersistentVec<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

/// [`PersistentVec::iter`] 반복자.
pub struct Iter<'a, T> {
    stack: Vec<(&'a [Chunk<T>], usize)>,
    leaf: &'a [T],
    pos: usize,
}

impl<'a, T> Iterator for Iter<'a, T> {
    type Item = &'a T;

    fn next(&mut self) -> Option<&'a T> {
        loop {
            if let Some(item) = self.leaf.get(self.pos) {
                self.pos += 1;
                return Some(item);
            }
            // 현재 leaf를 다 읽었으면 다음 leaf로 내려갑니다.
            let (branch, next) = self.stack.last_mut()?;
            match branch.get(*next) {
                None => {
                    self.stack.pop();
                }
                Some(chunk) => {
                    *next += 1;
                    match chunk.read() {
                        Data::Leaf(leaf) => {
                            self.leaf = leaf.as_slice();
                            self.pos = 0;
                        }
                        Data::Branch(child) => self.stack.push((child.as_slice(), 0)),
                    }
                }
            }
        }
    }
}

impl<T> fmt::Debug for Iter<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Iter").field("pos", &self.pos).finish()
    }
}
