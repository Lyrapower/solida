//! Heap budget for the worker process: a counting wrapper around the system allocator.
//!
//! The worker sets [`set_limit`] at start-up. An allocation that would take the live heap above
//! the limit is refused (null). The standard library then reports
//! "memory allocation of N bytes failed" on stderr and aborts the process. The supervisor sees
//! the worker die with that message and answers the call as "memory budget exceeded". The
//! supervisor process itself runs with no limit (0).
//!
//! Only heap memory is counted; thread stacks and the binary itself are not. The engine
//! (forma + manifold-rust) is pure Rust, so its working memory is all heap.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

pub struct Budget;

static USED: AtomicUsize = AtomicUsize::new(0);
static LIMIT: AtomicUsize = AtomicUsize::new(0);

/// Set the heap limit in bytes (0 = unlimited).
pub fn set_limit(bytes: usize) {
    LIMIT.store(bytes, Ordering::Relaxed);
}

fn reserve(n: usize) -> bool {
    let prev = USED.fetch_add(n, Ordering::Relaxed);
    let lim = LIMIT.load(Ordering::Relaxed);
    if lim != 0 && prev.saturating_add(n) > lim {
        USED.fetch_sub(n, Ordering::Relaxed);
        return false;
    }
    true
}

fn release(n: usize) {
    USED.fetch_sub(n, Ordering::Relaxed);
}

// SAFETY: every method forwards to `System` with the caller's layout unchanged; the counter is
// only bookkeeping and never changes which memory is returned or freed.
unsafe impl GlobalAlloc for Budget {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if !reserve(layout.size()) {
            return std::ptr::null_mut();
        }
        // SAFETY: same contract as GlobalAlloc::alloc, which our caller upholds.
        let p = unsafe { System.alloc(layout) };
        if p.is_null() {
            release(layout.size());
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if !reserve(layout.size()) {
            return std::ptr::null_mut();
        }
        // SAFETY: same contract as GlobalAlloc::alloc_zeroed, which our caller upholds.
        let p = unsafe { System.alloc_zeroed(layout) };
        if p.is_null() {
            release(layout.size());
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` was returned by this allocator (hence by System) with this layout.
        unsafe { System.dealloc(ptr, layout) };
        release(layout.size());
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let old = layout.size();
        if new_size > old && !reserve(new_size - old) {
            return std::ptr::null_mut();
        }
        // SAFETY: `ptr` was returned by this allocator with `layout`; our caller upholds the
        // remaining GlobalAlloc::realloc requirements.
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if p.is_null() {
            if new_size > old {
                release(new_size - old);
            }
        } else if new_size < old {
            release(old - new_size);
        }
        p
    }
}
