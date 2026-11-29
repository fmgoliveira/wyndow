//! The measurement: one keyboard hook thread and two WinEvent hook threads,
//! each in a `GetMessageW` loop. The two WinEvent threads receive the same
//! events. One forwards everything to a consumer thread (standing in for Core),
//! the other first drops `EVENT_OBJECT_LOCATIONCHANGE` that is not about a
//! top-level window. Both are measured in one run, against the same input.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::{GetCurrentThreadId, OpenThread, THREAD_QUERY_INFORMATION};
use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::{sys, win};

/// The events of `ARCHITECTURE.md#windows-apis-per-feature`, as hook ranges.
const RANGES: [(u32, u32); 6] = [
    (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
    (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
    (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
    (EVENT_OBJECT_DESTROY, EVENT_OBJECT_SHOW),
    (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_NAMECHANGE),
    (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
];

static KEY_CALLBACKS: AtomicU64 = AtomicU64::new(0);

/// (event, idObject, window) → count, for naming what wakes an idle machine.
type Sources = HashMap<(u32, i32, isize), u64>;

struct EventState {
    filter: bool,
    callbacks: u64,
    forwarded: u64,
    to_core: Sender<u32>,
    sources: Sources,
}

thread_local! {
    static STATE: RefCell<Option<EventState>> = const { RefCell::new(None) };
}

unsafe extern "system" fn on_key(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // Only counts. Which key was pressed is never read.
    if code >= 0 {
        KEY_CALLBACKS.fetch_add(1, Relaxed);
    }
    // SAFETY: forwards the arguments unchanged.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    STATE.with_borrow_mut(|state| {
        let Some(state) = state else { return };
        state.callbacks += 1;
        *state
            .sources
            .entry((event, id_object, hwnd.0 as isize))
            .or_default() += 1;
        if state.filter && event == EVENT_OBJECT_LOCATIONCHANGE {
            let top_level = id_object == OBJID_WINDOW.0
                && id_child == 0
                && !hwnd.is_invalid()
                // SAFETY: a stale handle only makes the call return null.
                && unsafe { GetAncestor(hwnd, GA_ROOT) } == hwnd;
            if !top_level {
                return;
            }
        }
        state.forwarded += 1;
        let _ = state.to_core.send(event);
    });
}

fn pump() {
    let mut message = MSG::default();
    // SAFETY: standard blocking message loop; ends on WM_QUIT.
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            DispatchMessageW(&message);
        }
    }
}

struct Handle {
    tid: u32,
    join: thread::JoinHandle<(u64, u64, Sources)>,
}

fn keyboard_thread() -> Handle {
    let (ready, tid) = channel();
    let join = thread::spawn(move || {
        // SAFETY: the hook procedure is a static function and is removed below.
        let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0) }
            .expect("keyboard hook");
        // SAFETY: no arguments to get wrong.
        let _ = ready.send(unsafe { GetCurrentThreadId() });
        pump();
        // SAFETY: `hook` came from SetWindowsHookExW.
        let _ = unsafe { UnhookWindowsHookEx(hook) };
        let n = KEY_CALLBACKS.load(Relaxed);
        (n, n, Sources::new())
    });
    Handle {
        tid: tid.recv().expect("keyboard thread"),
        join,
    }
}

fn event_thread(filter: bool, to_core: Sender<u32>) -> Handle {
    let (ready, tid) = channel();
    let join = thread::spawn(move || {
        STATE.set(Some(EventState {
            filter,
            callbacks: 0,
            forwarded: 0,
            to_core,
            sources: Sources::new(),
        }));
        let hooks: Vec<HWINEVENTHOOK> = RANGES
            .iter()
            .map(|&(min, max)| {
                // SAFETY: out-of-context hook with a static callback.
                let hook = unsafe {
                    SetWinEventHook(
                        min,
                        max,
                        None,
                        Some(on_event),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    )
                };
                assert!(!hook.is_invalid(), "SetWinEventHook {min:#x}");
                hook
            })
            .collect();
        // SAFETY: no arguments to get wrong.
        let _ = ready.send(unsafe { GetCurrentThreadId() });
        pump();
        for hook in hooks {
            // SAFETY: `hook` came from SetWinEventHook on this thread.
            let _ = unsafe { UnhookWinEvent(hook) };
        }
        let state = STATE.take().expect("event state");
        (state.callbacks, state.forwarded, state.sources)
    });
    Handle {
        tid: tid.recv().expect("event thread"),
        join,
    }
}

fn consumer(events: Receiver<u32>) -> (u32, thread::JoinHandle<()>) {
    let (ready, tid) = channel();
    let join = thread::spawn(move || {
        // SAFETY: no arguments to get wrong.
        let _ = ready.send(unsafe { GetCurrentThreadId() });
        while let Ok(event) = events.recv() {
            std::hint::black_box(event);
        }
    });
    (tid.recv().expect("consumer thread"), join)
}

fn cycles_of(tid: u32) -> u64 {
    let mut cycles = 0;
    // SAFETY: the handle is closed by `Owned` when it goes out of scope.
    unsafe {
        if let Ok(handle) = OpenThread(THREAD_QUERY_INFORMATION, false, tid) {
            let handle = windows::core::Owned::new(handle);
            let _ = QueryThreadCycleTime(*handle, &mut cycles);
        }
    }
    cycles
}

fn snapshot(tids: &[u32]) -> Vec<(u32, u64)> {
    let me = sys::current();
    tids.iter()
        .map(|&tid| {
            let switches = me
                .threads
                .iter()
                .find(|t| t.tid == tid)
                .map_or(0, |t| t.context_switches);
            (switches, cycles_of(tid))
        })
        .collect()
}

fn describe(sources: &Sources, total_seconds: f64) -> String {
    let processes = sys::processes();
    let mut grouped: HashMap<String, u64> = HashMap::new();
    for (&(event, object, hwnd), &count) in sources {
        let hwnd = HWND(hwnd as *mut _);
        let pid = win::pid(hwnd);
        let process = processes
            .iter()
            .find(|p| p.pid == pid)
            .map_or("(gone)", |p| p.name.as_str());
        let key = format!(
            "event {event:#06x} idObject {object} {process} {}",
            win::class(hwnd)
        );
        *grouped.entry(key).or_default() += count;
    }
    let mut grouped: Vec<_> = grouped.into_iter().collect();
    grouped.sort_by_key(|row| std::cmp::Reverse(row.1));
    grouped
        .into_iter()
        .take(15)
        .map(|(key, n)| format!("  {:>8.3}/s  {key}\n", n as f64 / total_seconds))
        .collect()
}

/// Runs one scenario. Waits `delay` first so the user can get ready.
pub fn run(label: &str, minutes: f64, delay: u64) -> String {
    eprintln!("{label}: starting in {delay} s, then measuring for {minutes} min");
    thread::sleep(Duration::from_secs(delay));

    let keyboard = keyboard_thread();
    let (all_tx, all_rx) = channel();
    let (filtered_tx, filtered_rx) = channel();
    let (all_core, all_core_join) = consumer(all_rx);
    let (filtered_core, filtered_core_join) = consumer(filtered_rx);
    let all = event_thread(false, all_tx);
    let filtered = event_thread(true, filtered_tx);
    // Let installation noise settle before the first snapshot.
    thread::sleep(Duration::from_secs(1));

    let tids = [keyboard.tid, all.tid, filtered.tid, all_core, filtered_core];
    let keys_before = KEY_CALLBACKS.load(Relaxed);
    let before = snapshot(&tids);
    let start = sys::qpc();
    thread::sleep(Duration::from_secs_f64(minutes * 60.0));
    let seconds = (sys::qpc() - start) as f64 / sys::qpc_frequency() as f64;
    let after = snapshot(&tids);
    let keys = KEY_CALLBACKS.load(Relaxed) - keys_before;

    for tid in [keyboard.tid, all.tid, filtered.tid] {
        // SAFETY: each of these threads has a message queue by now.
        let _ = unsafe { PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
    let _ = keyboard.join.join();
    let (all_callbacks, all_forwarded, sources) = all.join.join().expect("event thread");
    let (_, filtered_forwarded, _) = filtered.join.join().expect("event thread");
    // The senders died with the event threads, so the consumers end.
    let _ = all_core_join.join();
    let _ = filtered_core_join.join();

    let cycles_per_ms = sys::cycles_per_ms();
    let names = [
        "keyboard hook thread",
        "WinEvent thread, no filter",
        "WinEvent thread, filter",
        "core stand-in, no filter",
        "core stand-in, filter",
    ];
    let callbacks = [
        keys,
        all_callbacks,
        all_callbacks,
        all_forwarded,
        filtered_forwarded,
    ];
    let mut report = format!(
        "## {label} ({seconds:.0} s)\n\n\
         | thread | wakeups/s | CPU ms | callbacks or messages/s |\n|---|---|---|---|\n"
    );
    for i in 0..tids.len() {
        report += &format!(
            "| {} | {:.3} | {:.1} | {:.3} |\n",
            names[i],
            f64::from(after[i].0.wrapping_sub(before[i].0)) / seconds,
            (after[i].1 - before[i].1) as f64 / cycles_per_ms,
            callbacks[i] as f64 / seconds,
        );
    }
    report += &format!(
        "\nProcess {}, thread ids in table order: {tids:?}\n",
        std::process::id()
    );
    report += "\nTop WinEvent sources (unfiltered; includes the 1 s settle time):\n\n```\n";
    report += &describe(&sources, seconds);
    report += "```\n";
    report
}
