use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicU64, Ordering},
};

use super::model::AllocationMetrics;

pub struct CountingAllocator;

static OPERATIONS: AtomicU64 = AtomicU64::new(0);
static ALLOCATED_BYTES: AtomicU64 = AtomicU64::new(0);
static LIVE_BYTES: AtomicU64 = AtomicU64::new(0);
static PEAK_LIVE_BYTES: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
pub struct AllocationSnapshot {
    operations: u64,
    allocated_bytes: u64,
    live_bytes: u64,
}

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: this forwards the unchanged layout to the system allocator.
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            record_allocation(layout.size());
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        LIVE_BYTES.fetch_sub(to_u64(layout.size()), Ordering::Relaxed);
        // SAFETY: the pointer and layout came from the corresponding system allocation.
        unsafe { System.dealloc(pointer, layout) };
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: the pointer and original layout came from the system allocator.
        let replacement = unsafe { System.realloc(pointer, layout, new_size) };
        if !replacement.is_null() {
            LIVE_BYTES.fetch_sub(to_u64(layout.size()), Ordering::Relaxed);
            record_allocation(new_size);
        }
        replacement
    }
}

pub fn begin_measurement() -> AllocationSnapshot {
    let live_bytes = LIVE_BYTES.load(Ordering::Relaxed);
    PEAK_LIVE_BYTES.store(live_bytes, Ordering::Relaxed);
    AllocationSnapshot {
        operations: OPERATIONS.load(Ordering::Relaxed),
        allocated_bytes: ALLOCATED_BYTES.load(Ordering::Relaxed),
        live_bytes,
    }
}

pub fn finish_measurement(start: AllocationSnapshot) -> AllocationMetrics {
    AllocationMetrics {
        operations: OPERATIONS
            .load(Ordering::Relaxed)
            .saturating_sub(start.operations),
        allocated_bytes: ALLOCATED_BYTES
            .load(Ordering::Relaxed)
            .saturating_sub(start.allocated_bytes),
        peak_live_bytes_increase: PEAK_LIVE_BYTES
            .load(Ordering::Relaxed)
            .saturating_sub(start.live_bytes),
    }
}

fn record_allocation(size: usize) {
    let size = to_u64(size);
    OPERATIONS.fetch_add(1, Ordering::Relaxed);
    ALLOCATED_BYTES.fetch_add(size, Ordering::Relaxed);
    let live = LIVE_BYTES.fetch_add(size, Ordering::Relaxed) + size;
    let mut peak = PEAK_LIVE_BYTES.load(Ordering::Relaxed);
    while live > peak {
        match PEAK_LIVE_BYTES.compare_exchange_weak(
            peak,
            live,
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => break,
            Err(observed) => peak = observed,
        }
    }
}

fn to_u64(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}
