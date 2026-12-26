//! T52: reading touchpad frames allocates nothing, moving the pointer or
//! swiping. Here, not in `wyndow-core`, because the counting allocator is unsafe.

#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;

use wyndow_core::gesture::{Assembler, Contact, Recogniser, Setup, Tuning};

struct Counting;

thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: forwards to the system allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.set(ALLOCATIONS.get() + 1);
        // SAFETY: the caller's contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[test]
fn frames_allocate_nothing() {
    let tuning = Tuning {
        width: 1200,
        height: 800,
        lock: 0.03,
        step: 0.25,
        speed_window: 0.08,
    };
    let mut assembler = Assembler::default();
    let mut recogniser = Recogniser::new(Setup {
        workspace: Some(3),
        scroll: Some(3),
        overview: Some(4),
    });
    let before = ALLOCATIONS.get();
    let mut scan = 0;
    let mut swipes = 0;
    for fingers in [1usize, 2, 3, 4] {
        for step in 0..100 {
            // The last one lifts.
            let down = if step == 99 { 0 } else { fingers };
            let contacts = (0..down).map(|id| Contact {
                id: id as u32,
                x: 400 + id as i32 * 100,
                y: 700 - step * 5,
                tip: true,
                confidence: true,
            });
            scan = (scan + 80) & 0xFFFF;
            if let Some(frame) = assembler.push(down, scan, contacts) {
                swipes += usize::from(black_box(recogniser.push(&frame, &tuning)).is_some());
            }
        }
    }
    assert!(swipes > 100, "{swipes}");
    assert_eq!(ALLOCATIONS.get(), before);
}
