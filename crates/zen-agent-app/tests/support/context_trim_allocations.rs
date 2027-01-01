//! Peak heap growth on the calling thread, confined to this integration test.
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;
struct CountingAllocator;

thread_local! {
    static USAGE: Cell<Option<(isize, isize)>> = const { Cell::new(None) };
}

fn record(delta: isize) {
    // No allocation or panic inside the allocator, including during thread teardown.
    let _ = USAGE.try_with(|usage| {
        if let Some((live, peak)) = usage.get() {
            let live = live.saturating_add(delta);
            usage.set(Some((live, peak.max(live))));
        }
    });
}

// SAFETY: all allocations, layouts and pointers pass through to System unchanged.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            record(layout.size() as isize);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        record(-(layout.size() as isize));
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let ptr = unsafe { System.realloc(ptr, layout, size) };
        if !ptr.is_null() {
            record(size as isize - layout.size() as isize);
        }
        ptr
    }
}

pub fn peak_growth<T>(run: impl FnOnce() -> T) -> (T, u64) {
    USAGE.set(Some((0, 0)));
    let result = run();
    let (_, peak) = USAGE.take().unwrap();
    (result, peak as u64)
}

// Process high-water mark is diagnostic only. It includes the input, runtime and test harness.
#[cfg(windows)]
pub fn process_peak_bytes() -> Option<usize> {
    #[repr(C)]
    #[derive(Default)]
    struct ProcessMemoryCounters {
        size: u32,
        page_faults: u32,
        peak_working_set: usize,
        remaining_fields: [usize; 7],
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn K32GetProcessMemoryInfo(
            process: *mut std::ffi::c_void,
            counters: *mut ProcessMemoryCounters,
            size: u32,
        ) -> i32;
    }
    let mut counters = ProcessMemoryCounters {
        size: std::mem::size_of::<ProcessMemoryCounters>() as u32,
        ..Default::default()
    };
    // SAFETY: the current process pseudo-handle is valid and the buffer has the native layout.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.size) };
    (ok != 0).then_some(counters.peak_working_set)
}

#[cfg(not(windows))]
pub fn process_peak_bytes() -> Option<usize> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let peak = status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))?;
    Some(peak.split_whitespace().next()?.parse::<usize>().ok()? * 1024)
}
