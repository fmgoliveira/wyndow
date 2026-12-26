//! Temporary: which WinEvent hooks see cursor LOCATIONCHANGE.
#![allow(unsafe_code)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

type Seen = BTreeMap<(isize, u32, i32, bool, String), u32>;

thread_local!(static SEEN: RefCell<Seen> = RefCell::new(Seen::new()));

unsafe extern "system" fn callback(
    hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    _: i32,
    thread: u32,
    _: u32,
) {
    if event != EVENT_OBJECT_LOCATIONCHANGE {
        return;
    }
    // SAFETY: plain calls.
    let owner = unsafe {
        let handle = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, thread);
        match handle {
            Ok(handle) => {
                let pid = GetProcessIdOfThread(handle);
                let _ = CloseHandle(handle);
                pid
            }
            Err(_) => 0,
        }
    };
    let who = format!("event pid {owner} thread {thread}");
    SEEN.with_borrow_mut(|seen| {
        *seen
            .entry((hook.0 as isize, owner, object, hwnd.0.is_null(), who))
            .or_default() += 1;
    });
}

unsafe extern "system" fn procedure(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: forwarding.
    unsafe { DefWindowProcW(h, m, w, l) }
}

fn pump(until: Instant) {
    let mut message = MSG::default();
    while Instant::now() < until {
        // SAFETY: a plain pump.
        unsafe {
            MsgWaitForMultipleObjectsEx(None, 10, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

/// A child with a window covering the left half of a 1024 by 768 screen.
fn window_child() {
    // SAFETY: static class data.
    unsafe {
        let instance = GetModuleHandleW(None).unwrap();
        let class = w!("probe");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap(),
            ..Default::default()
        });
        CreateWindowExW(
            WS_EX_TOPMOST,
            class,
            w!("probe"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            0,
            0,
            500,
            700,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .unwrap();
    }
    pump(Instant::now() + Duration::from_secs(60));
}

/// Moves the pointer 500 times from `x`, a few pixels at a time.
fn inject(x: i32, y: i32) {
    // SAFETY: plain calls.
    unsafe {
        SetCursorPos(x, y).unwrap();
        for step in 0..500 {
            let dx = if (step / 50) % 2 == 0 { 3 } else { -3 };
            let input = INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx,
                        dy: 0,
                        dwFlags: MOUSEEVENTF_MOVE,
                        ..Default::default()
                    },
                },
            };
            SendInput(&[input], size_of::<INPUT>() as i32);
            std::thread::sleep(Duration::from_millis(4));
        }
    }
}

fn spawn(args: &[&str]) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args(args)
        .spawn()
        .unwrap()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("window") => return window_child(),
        Some("inject") => {
            return inject(args[2].parse().unwrap(), args[3].parse().unwrap());
        }
        _ => {}
    }
    let mut window = spawn(&["window"]);
    std::thread::sleep(Duration::from_secs(2));
    // SAFETY: plain calls.
    let (thread, explorer) = unsafe {
        let found = FindWindowW(w!("probe"), None).unwrap();
        let thread = GetWindowThreadProcessId(found, None);
        let mut explorer = 0;
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut explorer));
        (thread, explorer)
    };
    println!("window pid {} thread {thread}, shell pid {explorer}, probe {}", window.id(), std::process::id());
    let scopes = [
        ("global", 0, 0),
        ("window process", window.id(), 0),
        ("window thread", 0, thread),
        ("shell process", explorer, 0),
    ];
    let hooks: Vec<(&str, isize)> = scopes
        .iter()
        .map(|&(name, pid, tid)| {
            // SAFETY: a static callback.
            let hook = unsafe {
                SetWinEventHook(
                    EVENT_OBJECT_LOCATIONCHANGE,
                    EVENT_OBJECT_LOCATIONCHANGE,
                    None,
                    Some(callback),
                    pid,
                    tid,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            };
            (name, hook.0 as isize)
        })
        .collect();
    for (place, x) in [("over the window", 200), ("over the desktop", 800)] {
        SEEN.with_borrow_mut(Seen::clear);
        let mut injector = spawn(&["inject", &x.to_string(), "300"]);
        println!("## 500 moves {place}, injector pid {}", injector.id());
        while injector.try_wait().unwrap().is_none() {
            pump(Instant::now() + Duration::from_millis(100));
        }
        pump(Instant::now() + Duration::from_millis(500));
        SEEN.with_borrow(|seen| {
            for ((hook, _, object, null, who), count) in seen {
                let name = hooks.iter().find(|(_, h)| h == hook).map_or("?", |h| h.0);
                println!("  hook {name:15} object {object} null hwnd {null} {who}: {count}");
            }
        });
    }
    let _ = window.kill();
}
