//! worker heap 상한 allocator (ADR-0143 결정 3).
//!
//! 요청 header의 메모리 상한을 [`CappedAllocator::set_limit`]으로 정하면, 그 뒤 할당 합이 상한을 넘는 순간
//! [`MEMORY_LIMIT_EXIT_CODE`]로 process를 바로 끝냅니다. 할당 실패를 null로 돌려주면 parser마다 다른 경로(abort·panic)로
//! 끝나므로, host가 원인을 구별할 수 있게 한 종료 code로 모읍니다. 종료는 할당 없이 `write`·`_exit`만 씁니다.

use std::alloc::{GlobalAlloc, Layout, System};
use std::os::raw::c_int;
use std::sync::atomic::{AtomicU64, Ordering};

use stellar_assets::isolate::MEMORY_LIMIT_EXIT_CODE;

/// stderr에 남기는 종료 표시.
const LIMIT_MARKER: &[u8] = b"stellar-parser-worker: memory limit reached\n";

/// 할당 합에 상한을 두는 allocator. 상한 0은 상한 없음입니다.
#[derive(Debug)]
pub struct CappedAllocator {
    used: AtomicU64,
    limit: AtomicU64,
}

impl CappedAllocator {
    /// 상한 없는 allocator.
    pub const fn new() -> CappedAllocator {
        CappedAllocator {
            used: AtomicU64::new(0),
            limit: AtomicU64::new(0),
        }
    }

    /// 상한(byte)을 정합니다. 0은 상한 없음입니다.
    pub fn set_limit(&self, bytes: u64) {
        self.limit.store(bytes, Ordering::SeqCst);
    }

    /// 현재 할당 합.
    pub fn used(&self) -> u64 {
        self.used.load(Ordering::SeqCst)
    }

    /// `size`를 더해도 상한 안이면 더하고 `true`입니다.
    pub fn try_reserve(&self, size: usize) -> bool {
        let size = size as u64;
        let before = self.used.fetch_add(size, Ordering::SeqCst);
        let limit = self.limit.load(Ordering::SeqCst);
        if limit != 0 && before.saturating_add(size) > limit {
            self.used.fetch_sub(size, Ordering::SeqCst);
            false
        } else {
            true
        }
    }

    /// `size`를 뺍니다.
    pub fn release(&self, size: usize) {
        self.used.fetch_sub(size as u64, Ordering::SeqCst);
    }

    fn reserve_or_exit(&self, size: usize) {
        if !self.try_reserve(size) {
            memory_limit_exit();
        }
    }
}

impl Default for CappedAllocator {
    fn default() -> CappedAllocator {
        CappedAllocator::new()
    }
}

extern "C" {
    fn write(fd: c_int, buf: *const u8, count: usize) -> isize;
    fn _exit(status: c_int) -> !;
}

/// 할당 없이 표시를 쓰고 끝냅니다. `exit`과 달리 정리 handler(할당할 수 있음)를 실행하지 않습니다.
fn memory_limit_exit() -> ! {
    // SAFETY: `write`는 유효한 정적 buffer와 그 길이만 받고, `_exit`은 돌아오지 않습니다. 둘 다 async-signal-safe이며
    // 할당하지 않습니다.
    unsafe {
        let _ = write(2, LIMIT_MARKER.as_ptr(), LIMIT_MARKER.len());
        _exit(MEMORY_LIMIT_EXIT_CODE)
    }
}

// SAFETY: 실제 할당은 모두 `System`에 맡기고, 이 type은 크기 합만 셉니다. 상한을 넘으면 할당 전에 process를 끝냅니다.
unsafe impl GlobalAlloc for CappedAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        self.reserve_or_exit(layout.size());
        // SAFETY: 호출자가 `GlobalAlloc::alloc` 계약(0이 아닌 크기의 layout)을 지킵니다.
        let ptr = unsafe { System.alloc(layout) };
        if ptr.is_null() {
            self.release(layout.size());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        self.reserve_or_exit(layout.size());
        // SAFETY: `alloc`과 같습니다.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if ptr.is_null() {
            self.release(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr`은 이 allocator(`System`)가 같은 layout으로 할당한 값입니다.
        unsafe { System.dealloc(ptr, layout) };
        self.release(layout.size());
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let old = layout.size();
        if new_size > old {
            self.reserve_or_exit(new_size - old);
        }
        // SAFETY: `ptr`·`layout`은 이 allocator가 준 값이고 `new_size`는 호출자가 검증했습니다.
        let new = unsafe { System.realloc(ptr, layout, new_size) };
        if new.is_null() {
            if new_size > old {
                self.release(new_size - old);
            }
        } else if new_size < old {
            self.release(old - new_size);
        }
        new
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reservations_respect_the_limit_and_zero_means_unlimited() {
        let alloc = CappedAllocator::new();
        assert!(alloc.try_reserve(usize::MAX / 2));
        alloc.release(usize::MAX / 2);
        alloc.set_limit(100);
        assert!(alloc.try_reserve(60));
        assert!(!alloc.try_reserve(41));
        assert_eq!(alloc.used(), 60);
        assert!(alloc.try_reserve(40));
        alloc.release(100);
        assert_eq!(alloc.used(), 0);
    }
}
