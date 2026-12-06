//! The memory breakdown of `DBB_TRACE=1` (docs/qa/memory-startup.md): process private bytes and working set, the
//! biggest committed regions of the address space, what wgpu's allocator holds, and the GPU surfaces and canvases of the
//! glass windows. Printed a few seconds after the start, and again whenever the file `dbb-trace-mem` appears in the
//! temp folder (it is deleted when read). Every `note_*` call is one relaxed load when tracing is off.

use std::collections::BTreeMap;
use std::sync::Mutex;

use dbb_glass::wgpu;
use windows::Win32::System::{
    Memory::{
        GetProcessHeaps, HeapSummary, VirtualQuery, HEAP_SUMMARY, MEMORY_BASIC_INFORMATION,
        MEM_COMMIT, MEM_IMAGE, MEM_PRIVATE,
    },
    ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX},
    Threading::GetCurrentProcess,
};

use crate::trace;

/// What the glass windows hold on the GPU, noted by `glass_window::gpu` (the registry is the only way the trace thread
/// can see the UI thread's `Rc`s).
#[derive(Default)]
struct Registry {
    device: Option<wgpu::Device>,
    windows: BTreeMap<usize, WindowGpu>,
}

struct WindowGpu {
    size: [u32; 2],
    /// Bytes of the icons and text images of the window's model (CPU copy; the scene holds the same on the GPU).
    image_bytes: usize,
}

static REGISTRY: Mutex<Registry> = Mutex::new(Registry {
    device: None,
    windows: BTreeMap::new(),
});

/// The shared device exists (or was replaced).
pub fn note_device(device: &wgpu::Device) {
    if trace::enabled() {
        if let Ok(mut r) = REGISTRY.lock() {
            r.device = Some(device.clone());
        }
    }
}

/// The device is gone (released, or flagged lost): the registry must not keep it alive.
pub fn clear_device() {
    if let Ok(mut r) = REGISTRY.lock() {
        r.device = None;
    }
}

/// Window render `id` has a swap chain and canvas of `size` and `image_bytes` of images.
pub fn note_window(id: usize, size: [u32; 2], image_bytes: usize) {
    if trace::enabled() {
        if let Ok(mut r) = REGISTRY.lock() {
            r.windows.insert(id, WindowGpu { size, image_bytes });
        }
    }
}

pub fn note_window_gone(id: usize) {
    if trace::enabled() {
        if let Ok(mut r) = REGISTRY.lock() {
            r.windows.remove(&id);
        }
    }
}

fn mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

/// The process lines only (private, working set, committed regions), at a step of the startup. Does nothing without
/// `DBB_TRACE`.
pub fn snap(why: &str) {
    if trace::enabled() {
        process(why);
    }
}

/// Logs the whole breakdown as a few lines tagged `trace mem`.
pub fn report(why: &str) {
    process(why);
    gpu(why);
}

fn process(why: &str) {
    if !log_counters(why) {
        return;
    }
    let (private, image, mapped, groups) = scan_regions();
    log_heaps(why);
    log_regions(why, private, image, mapped, groups);
}

/// The process counters line. False when the call failed.
fn log_counters(why: &str) -> bool {
    let mut c = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: the pseudo handle of this process and a live, correctly sized struct (its first field is the plain
    // counters struct, which is what the call's pointer type says).
    let ok = unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut c).cast::<PROCESS_MEMORY_COUNTERS>(),
            c.cb,
        )
    }
    .is_ok();
    if !ok {
        log::warn!("trace mem {why}: GetProcessMemoryInfo failed");
        return false;
    }
    log::info!(
        "trace mem {why}: private {} working set {} (peak {}) pagefile {}",
        mb(c.PrivateUsage as u64),
        mb(c.WorkingSetSize as u64),
        mb(c.PeakWorkingSetSize as u64),
        mb(c.PagefileUsage as u64)
    );
    true
}

/// The committed regions, grouped by allocation: private ones are the process's own memory (the Rust heap, the
/// driver's, wgpu's blocks), image ones are DLLs (mostly shared), mapped ones are sections. Returns the private, image
/// and mapped totals and the per-allocation (committed, reserved) sizes.
fn scan_regions() -> (u64, u64, u64, BTreeMap<usize, (u64, u64)>) {
    let (mut private, mut image, mut mapped) = (0u64, 0u64, 0u64);
    let mut groups: BTreeMap<usize, (u64, u64)> = BTreeMap::new();
    let mut addr = 0usize;
    loop {
        let mut m = MEMORY_BASIC_INFORMATION::default();
        // SAFETY: a plain query of our own address space into a live struct.
        let n = unsafe {
            VirtualQuery(
                Some(addr as *const _),
                &mut m,
                size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        if n == 0 {
            break;
        }
        let size = m.RegionSize as u64;
        if m.State == MEM_COMMIT {
            if m.Type == MEM_PRIVATE {
                private += size;
                groups.entry(m.AllocationBase as usize).or_default().0 += size;
            } else if m.Type == MEM_IMAGE {
                image += size;
            } else {
                mapped += size;
            }
        } else if m.Type == MEM_PRIVATE && m.State.0 != 0x10000 {
            groups.entry(m.AllocationBase as usize).or_default().1 += size;
        }
        addr = m.BaseAddress as usize + m.RegionSize;
        if addr == 0 {
            break;
        }
    }
    (private, image, mapped, groups)
}

/// The process heaps (the Rust allocator is the default one): allocated by the program against committed by the heap.
fn log_heaps(why: &str) {
    let mut handles = [windows::Win32::Foundation::HANDLE::default(); 64];
    // SAFETY: a plain call filling a live array.
    let n = (unsafe { GetProcessHeaps(&mut handles) } as usize).min(handles.len());
    let mut heaps = Vec::new();
    for h in &handles[..n] {
        let mut s = HEAP_SUMMARY {
            cb: size_of::<HEAP_SUMMARY>() as u32,
            ..Default::default()
        };
        // SAFETY: a heap handle just listed, and a live struct with `cb` set.
        if unsafe { HeapSummary(*h, 0, &mut s) }.as_bool() {
            heaps.push((s.cbCommitted as u64, s.cbAllocated as u64));
        }
    }
    heaps.sort_by_key(|h| std::cmp::Reverse(h.0));
    let heap_list = heaps
        .iter()
        .take(4)
        .map(|(c, a)| format!("{} (used {})", mb(*c), mb(*a)))
        .collect::<Vec<_>>()
        .join(", ");
    log::info!(
        "trace mem {why}: {} heaps, committed/used: {heap_list}",
        heaps.len()
    );
}

/// The committed totals and the private regions of 4 MB or more.
fn log_regions(
    why: &str,
    private: u64,
    image: u64,
    mapped: u64,
    groups: BTreeMap<usize, (u64, u64)>,
) {
    let mut big: Vec<_> = groups
        .into_iter()
        .filter(|(_, (commit, _))| *commit >= 4 << 20)
        .collect();
    big.sort_by_key(|(_, (commit, _))| std::cmp::Reverse(*commit));
    let list = big
        .iter()
        .take(12)
        .map(|(base, (commit, _))| format!("{}@{base:#x}", mb(*commit)))
        .collect::<Vec<_>>()
        .join(" ");
    let small = private - big.iter().map(|(_, (commit, _))| commit).sum::<u64>();
    log::info!(
        "trace mem {why}: committed private {} image {} mapped {}; private regions >= 4 MB: {list}; the rest {}",
        mb(private),
        mb(image),
        mb(mapped),
        mb(small)
    );
}

fn gpu(why: &str) {
    let Ok(r) = REGISTRY.lock() else { return };
    let Some(device) = &r.device else { return };
    let (mut swap, mut canvas, mut images) = (0u64, 0u64, 0u64);
    let mut shapes = Vec::new();
    for w in r.windows.values() {
        let px = u64::from(w.size[0]) * u64::from(w.size[1]) * 4;
        // wgpu's DX12 swap chain holds `maximum_frame_latency + 1` buffers, at least 2.
        swap += px * 2;
        canvas += px;
        images += w.image_bytes as u64;
        shapes.push(format!("{}x{}", w.size[0], w.size[1]));
    }
    log::info!(
        "trace mem {why}: {} glass windows [{}]: swap chains {} canvases {} icon+text images {} (CPU model)",
        r.windows.len(),
        shapes.join(" "),
        mb(swap),
        mb(canvas),
        mb(images)
    );
    match device.generate_allocator_report() {
        Some(rep) => {
            let blocks = rep
                .blocks
                .iter()
                .map(|b| mb(b.size))
                .collect::<Vec<_>>()
                .join(" ");
            let mut top: Vec<_> = rep.allocations.iter().collect();
            top.sort_by_key(|a| std::cmp::Reverse(a.size));
            let top = top
                .iter()
                .take(6)
                .map(|a| format!("{} {}", a.name, mb(a.size)))
                .collect::<Vec<_>>()
                .join(", ");
            log::info!(
                "trace mem {why}: wgpu allocator: allocated {} of reserved {} in {} blocks [{blocks}]; {} allocations, biggest: {top}",
                mb(rep.total_allocated_bytes),
                mb(rep.total_reserved_bytes),
                rep.blocks.len(),
                rep.allocations.len()
            );
        }
        None => log::info!("trace mem {why}: wgpu allocator report not available"),
    }
}
