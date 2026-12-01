//! Where our own allocations come from: mimalloc, or the process heap as
//! before with `VICTORY_ALLOC=system`.
//!
//! On the process heap, long play sessions accumulate 2-3 GB of fragmented
//! heap segments on 16-32 GB machines. mimalloc keeps working set compact and
//! reduces pagefile pressure. The choice is made at the first allocation and
//! holds for the process.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

/// The allocator all of ours go through.
pub(crate) struct Heap;

/// 0: not asked yet; 1: the process heap; 2: mimalloc.
static WHICH: AtomicU8 = AtomicU8::new(0);

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetEnvironmentVariableW(name: *const u16, buffer: *mut u16, size: u32) -> u32;
}

/// Asked without allocating: this is the allocator.
#[cold]
fn ask() -> u8 {
    #[cfg(windows)]
    let system = {
        const NAME: [u16; 14] = {
            let text = b"VICTORY_ALLOC\0";
            let mut wide = [0u16; 14];
            let mut i = 0;
            while i < text.len() {
                wide[i] = text[i] as u16;
                i += 1;
            }
            wide
        };
        let mut value = [0u16; 16];
        // SAFETY: a terminated name and a buffer of the length passed.
        let n = unsafe { GetEnvironmentVariableW(NAME.as_ptr(), value.as_mut_ptr(), value.len() as u32) } as usize;
        n == 6 && value[..6].iter().zip(b"system").all(|(&have, &want)| have == u16::from(want))
    };
    #[cfg(not(windows))]
    let system = false;
    let which = if system { 1 } else { 2 };
    WHICH.store(which, Relaxed);
    which
}

#[inline]
fn mimalloc() -> bool {
    match WHICH.load(Relaxed) {
        0 => ask() == 2,
        which => which == 2,
    }
}

// SAFETY: every call goes to one of two allocators, the same one for the
// whole of the process's life, under the caller's contract.
unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if mimalloc() {
            unsafe { mimalloc::MiMalloc.alloc(layout) }
        } else {
            unsafe { System.alloc(layout) }
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if mimalloc() {
            unsafe { mimalloc::MiMalloc.dealloc(ptr, layout) }
        } else {
            unsafe { System.dealloc(ptr, layout) }
        }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if mimalloc() {
            unsafe { mimalloc::MiMalloc.alloc_zeroed(layout) }
        } else {
            unsafe { System.alloc_zeroed(layout) }
        }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if mimalloc() {
            unsafe { mimalloc::MiMalloc.realloc(ptr, layout, new_size) }
        } else {
            unsafe { System.realloc(ptr, layout, new_size) }
        }
    }
}
