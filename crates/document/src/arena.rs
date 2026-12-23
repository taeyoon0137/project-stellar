//! Generational arena (III.6.1).
//!
//! [`Arena`]는 [`RuntimeEntityId`]를 불투명 핸들로 사용하는 generational 저장소입니다. 값은
//! 연속된 `Vec`에 slot 인덱스로 저장하며, 개별 노드를 `Box`로 따로 할당하지 않습니다(공개
//! API에 box allocation을 노출하지 않음).
//!
//! 핸들 수명은 core-types의 [`RuntimeEntityAllocator`]가 관리합니다. slot이 재사용되면
//! generation이 올라가므로, 삭제된(stale) 핸들로 접근하면 [`Arena::get`]·[`Arena::contains`]가
//! 실패합니다.

use stellar_core_types::ids::{RuntimeEntityAllocator, RuntimeEntityId};

/// `RuntimeEntityId` 핸들로 값을 저장하는 generational arena.
#[derive(Debug, Default)]
pub struct Arena<T> {
    alloc: RuntimeEntityAllocator,
    storage: Vec<Option<T>>,
    len: usize,
}

impl<T> Arena<T> {
    /// 빈 arena를 만듭니다.
    pub fn new() -> Arena<T> {
        Arena {
            alloc: RuntimeEntityAllocator::new(),
            storage: Vec::new(),
            len: 0,
        }
    }

    /// 값을 삽입하고 핸들을 반환합니다. 재사용 가능한 slot이 있으면 그 slot을 씁니다.
    pub fn insert(&mut self, value: T) -> RuntimeEntityId {
        let id = self.alloc.allocate();
        let slot = self.alloc.live_slot(id).expect("갓 할당한 핸들은 live");
        if slot == self.storage.len() {
            self.storage.push(Some(value));
        } else {
            // 재사용 slot.
            self.storage[slot] = Some(value);
        }
        self.len += 1;
        id
    }

    /// 핸들이 가리키는 값을 참조합니다. stale 핸들이면 `None`.
    pub fn get(&self, id: RuntimeEntityId) -> Option<&T> {
        let slot = self.alloc.live_slot(id)?;
        self.storage[slot].as_ref()
    }

    /// 핸들이 가리키는 값을 가변 참조합니다. stale 핸들이면 `None`.
    pub fn get_mut(&mut self, id: RuntimeEntityId) -> Option<&mut T> {
        let slot = self.alloc.live_slot(id)?;
        self.storage[slot].as_mut()
    }

    /// 핸들이 살아 있는지 여부.
    pub fn contains(&self, id: RuntimeEntityId) -> bool {
        self.alloc.live_slot(id).is_some()
    }

    /// 값을 제거하고 반환합니다. slot을 재사용 풀에 넣고 generation을 올려 옛 핸들을 무효화합니다.
    /// stale 핸들이면 `None`.
    pub fn remove(&mut self, id: RuntimeEntityId) -> Option<T> {
        let slot = self.alloc.live_slot(id)?;
        let value = self.storage[slot].take();
        self.alloc.deallocate(id);
        if value.is_some() {
            self.len -= 1;
        }
        value
    }

    /// 살아 있는 값의 개수.
    pub fn len(&self) -> usize {
        self.len
    }

    /// 비어 있는지 여부.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}
