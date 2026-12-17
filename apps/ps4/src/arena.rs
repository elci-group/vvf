//! Rust heap over the console's direct memory.
//!
//! The libc heap that homebrew gets is about 384 MiB, while ~4.5 GiB of
//! direct memory sits unused. After the player has set up its screen it maps
//! one large direct-memory region (`vvf_map_arena`, in player.c) and every
//! Rust allocation is served from it by dlmalloc. Allocations made before
//! that, or that do not fit, use the libc heap; each pointer is freed to the
//! pool its address belongs to.
use dlmalloc::{Allocator, Dlmalloc};
use std::alloc::{GlobalAlloc, Layout, System};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

extern "C" {
    fn vvf_map_arena(len: *mut usize) -> *mut u8;
}

const PAGE: usize = 64 << 10;
static BASE: AtomicUsize = AtomicUsize::new(0);
static LEN: AtomicUsize = AtomicUsize::new(0);
/// Bytes of the region handed to dlmalloc so far. Only changed under `HEAP`.
static NEXT: AtomicUsize = AtomicUsize::new(0);

/// Hands dlmalloc consecutive pieces of the region and never takes them back.
struct Region;

unsafe impl Allocator for Region {
    fn alloc(&self, size: usize) -> (*mut u8, usize, u32) {
        let (base, len) = (BASE.load(Ordering::Acquire), LEN.load(Ordering::Acquire));
        let next = NEXT.load(Ordering::Relaxed);
        let size = (size + PAGE - 1) & !(PAGE - 1);
        if base == 0 || size > len - next {
            return (null_mut(), 0, 0);
        }
        NEXT.store(next + size, Ordering::Relaxed);
        ((base + next) as *mut u8, size, 0)
    }
    fn remap(&self, _: *mut u8, _: usize, _: usize, _: bool) -> *mut u8 {
        null_mut()
    }
    fn free_part(&self, _: *mut u8, _: usize, _: usize) -> bool {
        false
    }
    fn free(&self, _: *mut u8, _: usize) -> bool {
        false
    }
    fn can_release_part(&self, _: u32) -> bool {
        false
    }
    fn allocates_zeros(&self) -> bool {
        false
    }
    fn page_size(&self) -> usize {
        PAGE
    }
}

static HEAP: Mutex<Dlmalloc<Region>> = Mutex::new(Dlmalloc::new_with_allocator(Region));

fn inside(ptr: *mut u8) -> bool {
    let (base, len) = (BASE.load(Ordering::Acquire), LEN.load(Ordering::Acquire));
    let p = ptr as usize;
    base != 0 && p >= base && p - base < len
}

pub struct Pool;

unsafe impl GlobalAlloc for Pool {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if BASE.load(Ordering::Acquire) != 0 {
            if let Ok(mut heap) = HEAP.lock() {
                let p = heap.malloc(layout.size(), layout.align());
                if !p.is_null() {
                    return p;
                }
            }
        }
        System.alloc(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if inside(ptr) {
            if let Ok(mut heap) = HEAP.lock() {
                heap.free(ptr, layout.size(), layout.align());
            }
        } else {
            System.dealloc(ptr, layout)
        }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if inside(ptr) {
            if let Ok(mut heap) = HEAP.lock() {
                let p = heap.realloc(ptr, layout.size(), layout.align(), size);
                if !p.is_null() {
                    return p;
                }
            }
        } else if BASE.load(Ordering::Acquire) == 0 {
            return System.realloc(ptr, layout, size);
        }
        // Moving between pools: allocate, copy, free.
        let new = self.alloc(Layout::from_size_align_unchecked(size, layout.align()));
        if !new.is_null() {
            std::ptr::copy_nonoverlapping(ptr, new, layout.size().min(size));
            self.dealloc(ptr, layout);
        }
        new
    }
}

/// Maps the region once. Returns its size in bytes, 0 when none was mapped.
#[no_mangle]
pub extern "C" fn vvf_memory_init() -> u64 {
    if BASE.load(Ordering::Acquire) == 0 {
        let mut len = 0usize;
        let p = unsafe { vvf_map_arena(&mut len) };
        if !p.is_null() && len >= 64 << 20 {
            LEN.store(len & !(PAGE - 1), Ordering::Release);
            BASE.store(p as usize, Ordering::Release);
        }
    }
    LEN.load(Ordering::Acquire) as u64 * u64::from(BASE.load(Ordering::Acquire) != 0)
}

/// Bytes of the region dlmalloc has taken so far.
#[no_mangle]
pub extern "C" fn vvf_memory_used() -> u64 {
    NEXT.load(Ordering::Relaxed) as u64
}
