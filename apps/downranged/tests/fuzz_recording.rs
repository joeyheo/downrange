//! Mutation fuzzing of the recording reader. Separate from `fuzz_smoke.rs` because of a known
//! limitation in the MCAP library (mcap 0.26, through binrw 0.15):
//!
//! A string or byte field inside a record is read by first reserving as many bytes as its 32-bit
//! length prefix says. A damaged or hostile recording can therefore make `downranged verify`,
//! `replay` or `export` ask the operating system for up to 4 GB in one allocation. On Linux and
//! macOS the request is granted lazily, the read then fails, and the file is reported as damaged.
//! Where the system refuses the request (Windows with a small page file, a container with a memory
//! limit), the process aborts. The live daemon never reads recordings, so `downranged run` is not
//! affected.
//!
//! This test therefore checks for panics and bounds the allocation at 4 GB instead of 256 MB.
//! It is skipped on Windows for the reason above. Tracked in docs/10-fuzzing.md, finding F1.
#![cfg(not(windows))]

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use downrange_gen::{DemoRocket, Framer, Impair};
use downranged::fuzzing;

struct Watch;
static LARGEST: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Watch {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        LARGEST.fetch_max(l.size(), Relaxed);
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        LARGEST.fetch_max(new, Relaxed);
        System.realloc(p, l, new)
    }
}

#[global_allocator]
static A: Watch = Watch;

#[test]
fn recordings() {
    let path = common::tmp("fuzz-seed.mcap");
    let d = downranged::Daemon::start_live(common::opts(Some(path.clone()), false)).unwrap();
    let mut rocket = DemoRocket::new(5, None);
    let mut framer = Framer::new(Impair::default(), 1);
    common::pump(&d, &mut rocket, &mut framer, 300, None);
    common::wait_for(&d, "frames recorded", |h| h.rec_frames >= 300);
    d.stop();
    let good = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    let cut = good[..good.len() * 2 / 3].to_vec();
    // Recordings are tens of kilobytes and each run decodes them, so use fewer iterations.
    common::fuzzkit::run("recording", &[good, cut], false, common::fuzzkit::iters() / 10, fuzzing::recording);
    let largest = LARGEST.load(Relaxed);
    println!(
        "largest single allocation requested while reading damaged recordings: {} MB",
        largest >> 20
    );
    assert!(
        largest as u64 <= u32::MAX as u64 + (1 << 20),
        "an allocation of {largest} bytes was requested"
    );
}
