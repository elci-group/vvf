//! Counting-allocator harness around the `vvf` command-line code.
//!
//! The CLI source is compiled unchanged as a module; the process arguments are
//! the `vvf` arguments. On exit it prints `heap_peak_bytes`, `heap_final_bytes`
//! and `allocations` to stderr. With `TD003_HEAP_ASSERT=1`, a successful
//! command whose peak heap exceeds its budget (declared, or the 1 GiB default;
//! a dynamic budget's ceiling moves, so it is not checked) plus `TD003_HEAP_TOLERANCE` bytes
//! (default 1 MiB) exits 3: the I2 invariant (live heap <= ledger + tolerance)
//! as a check. Budgets below 512 MiB need `VVF_ALLOW_ANY_MEMORY_BUDGET=1`.
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

#[path = "../../../apps/vvf-cli/src/main.rs"]
#[allow(dead_code)]
mod cli;

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);

fn grow(bytes: usize) {
    let live = LIVE.fetch_add(bytes, Relaxed) + bytes;
    PEAK.fetch_max(live, Relaxed);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = System.alloc(layout);
        if !pointer.is_null() {
            grow(layout.size());
            ALLOCATIONS.fetch_add(1, Relaxed);
        }
        pointer
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let pointer = System.alloc_zeroed(layout);
        if !pointer.is_null() {
            grow(layout.size());
            ALLOCATIONS.fetch_add(1, Relaxed);
        }
        pointer
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        System.dealloc(pointer, layout);
        LIVE.fetch_sub(layout.size(), Relaxed);
    }
    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let moved = System.realloc(pointer, layout, size);
        if !moved.is_null() {
            if size > layout.size() {
                grow(size - layout.size());
            } else {
                LIVE.fetch_sub(layout.size() - size, Relaxed);
            }
            ALLOCATIONS.fetch_add(1, Relaxed);
        }
        moved
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// One encode stage: its name, the live heap and ledger reservations when it
/// started, and its peak heap.
struct Stage {
    name: &'static str,
    live_start: usize,
    ledger_start: usize,
    peak: usize,
}

static STAGES: std::sync::Mutex<Vec<Stage>> = std::sync::Mutex::new(Vec::new());

/// Closes the running stage at its peak and opens `name`.
fn boundary(name: &'static str, ledger: usize) {
    let live = LIVE.load(Relaxed);
    let mut stages = STAGES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(stage) = stages.last_mut() {
        stage.peak = PEAK.load(Relaxed);
    }
    PEAK.store(live, Relaxed);
    stages.push(Stage {
        name,
        live_start: live,
        ledger_start: ledger,
        peak: live,
    });
}

/// The budget the command declares, parsed as the CLI parses it.
fn declared_budget() -> Option<usize> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match cli::memory_budget_setting(&args).ok()? {
        cli::MemoryBudgetSetting::Fixed(bytes) => Some(bytes),
        cli::MemoryBudgetSetting::Dynamic => None,
    }
}

fn main() -> std::process::ExitCode {
    let _ = cli::STAGE_OBSERVER.set(boundary);
    let outcome = cli::run();
    let mut peak = PEAK.load(Relaxed);
    {
        let mut stages = STAGES.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(stage) = stages.last_mut() {
            stage.peak = peak;
        }
        for stage in stages.iter() {
            peak = peak.max(stage.peak);
            eprintln!(
                "stage={} live_start_bytes={} ledger_start_bytes={} peak_bytes={}",
                stage.name, stage.live_start, stage.ledger_start, stage.peak
            );
        }
    }
    eprintln!(
        "heap_peak_bytes={} heap_final_bytes={} allocations={}",
        peak,
        LIVE.load(Relaxed),
        ALLOCATIONS.load(Relaxed)
    );
    if let Err(error) = &outcome {
        eprintln!("vvf: {error}");
        return std::process::ExitCode::from(1);
    }
    if std::env::var("TD003_HEAP_ASSERT").as_deref() == Ok("1") {
        let tolerance = std::env::var("TD003_HEAP_TOLERANCE")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(1 << 20);
        if let Some(budget) = declared_budget() {
            if peak > budget.saturating_add(tolerance) {
                eprintln!(
                    "I2 violated: heap_peak_bytes={peak} > budget {budget} + tolerance {tolerance}"
                );
                return std::process::ExitCode::from(3);
            }
            eprintln!(
                "I2 holds: heap_peak_bytes={peak} <= budget {budget} + tolerance {tolerance}"
            );
        }
    }
    std::process::ExitCode::SUCCESS
}
