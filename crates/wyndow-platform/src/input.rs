//! The Input thread: a low-level keyboard hook that matches chords, and a Raw
//! Input listener that notices when Windows has silently removed the hook.
//!
//! The hook only reads this thread's own state: Core replaces the binding table
//! by sending it here and posting a thread message.

#![allow(unsafe_code)]

use std::cell::RefCell;
use std::io;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WAIT_FAILED, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentThreadId, INFINITE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_ESCAPE, VK_LCONTROL,
    VK_LMENU, VK_LSHIFT, VK_LWIN, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN,
};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT,
    RIDEV_INPUTSINK, RIM_TYPEHID, RIM_TYPEKEYBOARD, RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, HHOOK, HWND_MESSAGE,
    KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx,
    PM_NOREMOVE, PM_REMOVE, PeekMessageW, PostThreadMessageW, QS_ALLINPUT, QS_RAWINPUT,
    QUEUE_STATUS_FLAGS, RegisterClassW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL,
    WH_MOUSE_LL, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_INPUT, WM_KEYDOWN, WM_MOUSEHWHEEL,
    WM_MOUSEWHEEL, WM_QUIT, WM_SYSKEYDOWN, WM_USER, WNDCLASSW,
};
use windows::core::w;
use wyndow_core::bindings::{Hold, Table, overview_takes_escape};
use wyndow_core::config::Commands;
#[cfg(any(debug_assertions, feature = "bench"))]
use wyndow_core::gesture::Frame;
use wyndow_core::gesture::Swipe;
use wyndow_core::keys::{self, Held};

/// Marks input Wyndow injects itself, which the hook ignores.
pub(crate) const OWN_INPUT: usize = 0x5759_4E44;

/// An unassigned key. Pressing it while the Windows key is down stops the key's
/// release from opening Start; see "menu mask key":
/// <https://www.autohotkey.com/docs/v2/lib/A_MenuMaskKey.htm>
const MASK_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

/// How long raw input is left to queue while fewer than three fingers are on the
/// touchpad, so that the thread does not wake for each report of a moving
/// pointer (D62). Everything else, hook calls included, still ends the wait.
const REST: Duration = Duration::from_millis(30);

use crate::touchpad::{self, Finger, Touchpad};

const REFRESH: u32 = WM_APP;
/// Install the keyboard hook again, ahead of every other.
const FRONT: u32 = WM_APP + 1;

enum Message {
    Table(Table),
    /// Whether `Esc` is the overview's.
    Escape(bool),
    /// For testing the watchdog.
    Unhook,
    /// Read swipes, or stop: at the start nothing is read.
    Gestures(Option<(touchpad::Settings, Finger)>),
    /// A made-up touchpad frame, for tests.
    #[cfg(any(debug_assertions, feature = "bench"))]
    Frame(Frame),
}

/// The key presses the hook has seen and Raw Input has not yet reported.
///
/// Raw Input for a press arrives after every hook has returned, so it can be
/// well over 100 ms late when a hook behind ours is slow. Counting each press
/// keeps that from looking like a removed hook: installing it again would put
/// it ahead of hooks that came later, such as a launcher's.
struct Seen([u8; 256]);

impl Seen {
    /// Raw Input does not tell left from right Shift, Ctrl and Alt.
    fn index(key: u8) -> usize {
        usize::from(match key {
            0xA0 | 0xA1 => 0x10,
            0xA2 | 0xA3 => 0x11,
            0xA4 | 0xA5 => 0x12,
            key => key,
        })
    }

    /// The hook passed this press on.
    fn hooked(&mut self, key: u8) {
        // Bounded: a hook behind ours may swallow it, and then Raw Input never
        // comes.
        let count = &mut self.0[Self::index(key)];
        *count = (*count + 1).min(2);
    }

    /// Raw Input reports a press. False if the hook did not see it.
    fn raw(&mut self, key: u8) -> bool {
        let count = &mut self.0[Self::index(key)];
        let seen = *count > 0;
        *count = count.saturating_sub(1);
        seen
    }
}

/// What the Input thread saw.
pub enum Fired<'a> {
    /// A binding's commands.
    Commands(&'a Commands),
    /// The commands of a hold that is due.
    Held(&'a Commands),
    /// The modifiers of the hold that ran were let go.
    Released,
    /// `Esc` was pressed while the overview has it.
    Escape,
    /// A touchpad swipe did something Core must hear of.
    Swipe(Swipe),
}

/// Whether the watchdog judges the hook by this key. Not by the modifiers:
/// held down they repeat for as long as the preview or the wheel is in use,
/// faster than the two presses counted, and a hook installed again in error
/// goes ahead of a launcher's, which then opens on the Windows key's release.
fn watched(key: u8) -> bool {
    modifier(key).is_none() && !matches!(key, 0x10..=0x12)
}

/// Called from inside the hooks: it must not block or allocate.
pub type Sink = Box<dyn Fn(Fired<'_>) + Send>;

/// One step of a wheel, as `WHEEL_DELTA`.
const NOTCH: i32 = 120;

struct State {
    /// The Raw Input window.
    window: Option<HWND>,
    /// Only while gestures are on.
    touchpad: Option<Box<Touchpad>>,
    table: Table,
    sink: Sink,
    hook: HHOOK,
    seen: Seen,
    reinstalled: Instant,
    /// One bit per virtual key whose press we swallowed.
    swallowed: [u64; 4],
    /// Installed only while the modifiers of a wheel binding are held.
    mouse: Option<HHOOK>,
    /// Wheel travel short of a step, vertical and horizontal.
    travel: [i32; 2],
    hold: Hold,
    /// The overview is shown: `Esc` closes it (T48).
    escape: bool,
    /// The last `Esc` went to the overview: so do its repeats.
    escaped: bool,
    /// The Windows key now down did something of ours: a launcher must not
    /// take its release for a tap.
    win_used: bool,
}

impl State {
    /// A binding, the wheel or the preview used the held Windows key. A hook
    /// installed after ours (a launcher's) sees keys first, and has seen no
    /// other key if only the wheel or the hold was used, so ours goes back in
    /// front to keep the release from it.
    fn use_win(&mut self) {
        if !std::mem::replace(&mut self.win_used, true) {
            // SAFETY: a thread message to this thread, with no pointers.
            let _ =
                unsafe { PostThreadMessageW(GetCurrentThreadId(), FRONT, WPARAM(0), LPARAM(0)) };
        }
    }

    /// Follows the modifiers: the wheel watch and holds. The asynchronous key
    /// state does not yet include the key being handled. Returns whether the
    /// mouse is to be watched, if that may have changed.
    fn track(&mut self, key: u8, down: bool) -> Option<bool> {
        let Some(bit) = modifier(key) else {
            if down {
                self.hold.interrupted();
            }
            return None;
        };
        let mut now = held();
        // Down already: this is auto-repeat, which changes nothing.
        let repeat = down && now.contains(bit);
        now.set(bit, down);
        if !down {
            if self.hold.released(now) {
                (self.sink)(Fired::Released);
            }
        } else if !repeat {
            let delay = self.table.hold(now).map(|(delay, _)| delay);
            self.hold.pressed(now, delay, Instant::now());
        }
        Some(self.table.wants_wheel(now))
    }

    /// Runs the hold if it is due. True if the Windows key is among it.
    fn run_hold(&mut self) -> bool {
        let Some(held) = self.hold.fire(Instant::now()) else {
            return false;
        };
        let Some((_, commands)) = self.table.hold(held) else {
            return false;
        };
        (self.sink)(Fired::Held(commands));
        let win = held.intersects(Held::LWIN | Held::RWIN);
        if win {
            self.use_win();
        }
        win
    }
}

fn modifier(key: u8) -> Option<Held> {
    Some(match key {
        0xA0 => Held::LSHIFT,
        0xA1 => Held::RSHIFT,
        0xA2 => Held::LCTRL,
        0xA3 => Held::RCTRL,
        0xA4 => Held::LALT,
        0xA5 => Held::RALT,
        0x5B => Held::LWIN,
        0x5C => Held::RWIN,
        _ => return None,
    })
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn held() -> Held {
    let keys = [
        (VK_LSHIFT, Held::LSHIFT),
        (VK_RSHIFT, Held::RSHIFT),
        (VK_LCONTROL, Held::LCTRL),
        (VK_RCONTROL, Held::RCTRL),
        (VK_LMENU, Held::LALT),
        (VK_RMENU, Held::RALT),
        (VK_LWIN, Held::LWIN),
        (VK_RWIN, Held::RWIN),
    ];
    let mut held = Held::empty();
    for (key, bit) in keys {
        // SAFETY: no pointers.
        if unsafe { GetAsyncKeyState(i32::from(key.0)) } < 0 {
            held |= bit;
        }
    }
    held
}

fn key_input(key: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: OWN_INPUT,
            },
        },
    }
}

fn windows_key(key: u8) -> bool {
    matches!(key, 0x5B | 0x5C)
}

/// Releases the Windows key in place of the press-release being swallowed,
/// behind a mask key so that Start stays shut. Hooks that ignore injected
/// input see no release at all. False if Windows took none of it.
fn release_windows_key(key: u8) -> bool {
    let inputs = [
        key_input(MASK_KEY, KEYBD_EVENT_FLAGS(0)),
        key_input(MASK_KEY, KEYEVENTF_KEYUP),
        key_input(
            VIRTUAL_KEY(key.into()),
            KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY,
        ),
    ];
    // SAFETY: the array and the element size match.
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    sent as usize == inputs.len()
}

fn mask_windows_key() {
    let inputs = [
        key_input(MASK_KEY, KEYBD_EVENT_FLAGS(0)),
        key_input(MASK_KEY, KEYEVENTF_KEYUP),
    ];
    // SAFETY: the array and the element size match.
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
}

/// Installs or removes the mouse hook. Like [`mask_windows_key`], never called
/// with the state borrowed: Windows may deliver the next key during the call,
/// which would then go unseen.
fn watch_mouse(wanted: bool) {
    let had = STATE.with_borrow(|state| state.as_ref().and_then(|s| s.mouse));
    let hook = match (had, wanted) {
        (None, true) => match install_mouse_hook() {
            Ok(hook) => Some(hook),
            Err(error) => {
                log::error!("cannot install the mouse hook: {error}");
                return;
            }
        },
        (Some(hook), false) => {
            // SAFETY: our own hook.
            let _ = unsafe { UnhookWindowsHookEx(hook) };
            None
        }
        _ => return,
    };
    STATE.with_borrow_mut(|state| {
        if let Some(state) = state.as_mut() {
            state.mouse = hook;
            state.travel = [0; 2];
        }
    });
}

/// Returns whether to swallow the key.
fn on_key(key: u8, down: bool) -> bool {
    let (word, bit) = (usize::from(key >> 6), 1u64 << (key & 63));
    // Before the key is looked at: the release of a used Windows key.
    let release = !down
        && windows_key(key)
        && STATE.with(|state| {
            state.try_borrow_mut().is_ok_and(|mut state| {
                state
                    .as_mut()
                    .is_some_and(|state| std::mem::take(&mut state.win_used))
            })
        });
    let (swallow, mask, mouse) = STATE.with(|state| {
        let pass = (false, false, None);
        let Ok(mut state) = state.try_borrow_mut() else {
            return pass;
        };
        let Some(state) = state.as_mut() else {
            return pass;
        };
        let mouse = state.track(key, down);
        if down && windows_key(key) && !held().intersects(Held::LWIN | Held::RWIN) {
            // A release that never reached us.
            state.win_used = false;
        }
        if !down {
            let ours = state.swallowed[word] & bit != 0;
            state.swallowed[word] &= !bit;
            return (ours, false, mouse);
        }
        let found = state.table.find(key, held());
        if u16::from(key) == VK_ESCAPE.0 {
            let now = held();
            let repeat = state.escaped && state.swallowed[word] & bit != 0;
            let take = repeat
                || (state.escape
                    && overview_takes_escape(
                        now,
                        state.hold.running(),
                        found.as_ref().map(|(chord, _)| chord),
                    ));
            state.escaped = take;
            if take {
                state.swallowed[word] |= bit;
                if !repeat {
                    (state.sink)(Fired::Escape);
                }
                let uses_win = now.intersects(Held::LWIN | Held::RWIN);
                if uses_win {
                    state.use_win();
                }
                return (true, uses_win, mouse);
            }
        }
        let Some((chord, commands)) = found else {
            state.swallowed[word] &= !bit;
            state.seen.hooked(key);
            return (false, false, mouse);
        };
        (state.sink)(Fired::Commands(commands));
        state.swallowed[word] |= bit;
        let uses_win = chord.uses_win();
        if uses_win {
            state.use_win();
        }
        (true, uses_win, mouse)
    });
    if let Some(wanted) = mouse {
        watch_mouse(wanted);
    }
    if mask {
        mask_windows_key();
    }
    // Never swallowed unless the release in its place went in: the key would
    // stay down.
    swallow || (release && release_windows_key(key))
}

unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: for `WH_KEYBOARD_LL` the lparam points at this struct.
        let input = unsafe { *(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let down = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        if input.dwExtraInfo != OWN_INPUT
            && let Ok(key) = u8::try_from(input.vkCode)
            && on_key(key, down)
        {
            return LRESULT(1);
        }
    }
    // SAFETY: forwarding the arguments we were given.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// A wheel movement. Returns whether to swallow it.
fn on_wheel(horizontal: bool, delta: i32) -> bool {
    let (swallow, mask, unwatch) = STATE.with(|state| {
        let pass = (false, false, false);
        let Ok(mut state) = state.try_borrow_mut() else {
            return pass;
        };
        let Some(state) = state.as_mut() else {
            return pass;
        };
        let key = match (horizontal, delta > 0) {
            (false, true) => keys::WHEEL_UP,
            (false, false) => keys::WHEEL_DOWN,
            (true, true) => keys::WHEEL_RIGHT,
            (true, false) => keys::WHEEL_LEFT,
        };
        let held = held();
        let Some((chord, commands)) = state.table.find(key, held) else {
            // A key-up that never reached us left the watch on.
            return (false, false, !state.table.wants_wheel(held));
        };
        state.hold.interrupted();
        // Touchpads send fractions of a step; turning back starts over.
        let travel = &mut state.travel[usize::from(horizontal)];
        if travel.signum() != delta.signum() {
            *travel = 0;
        }
        *travel += delta;
        let steps = (*travel / NOTCH).unsigned_abs();
        *travel %= NOTCH;
        for _ in 0..steps {
            (state.sink)(Fired::Commands(commands));
        }
        let uses_win = chord.uses_win();
        if uses_win {
            state.use_win();
        }
        (true, uses_win, false)
    });
    if unwatch {
        watch_mouse(false);
    }
    if mask {
        mask_windows_key();
    }
    swallow
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let message = wparam.0 as u32;
    if code >= 0 && (message == WM_MOUSEWHEEL || message == WM_MOUSEHWHEEL) {
        // SAFETY: for `WH_MOUSE_LL` the lparam points at this struct.
        let input = unsafe { *(lparam.0 as *const MSLLHOOKSTRUCT) };
        // The high word, signed.
        let delta = i32::from((input.mouseData >> 16) as u16 as i16);
        if input.dwExtraInfo != OWN_INPUT && on_wheel(message == WM_MOUSEHWHEEL, delta) {
            return LRESULT(1);
        }
    }
    // SAFETY: forwarding the arguments we were given.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn install_mouse_hook() -> windows::core::Result<HHOOK> {
    // SAFETY: a static callback in this module.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), Some(instance.into()), 0)
    }
}

fn install_hook() -> windows::core::Result<HHOOK> {
    // SAFETY: a static callback in this module.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        SetWindowsHookExW(
            WH_KEYBOARD_LL,
            Some(keyboard_hook),
            Some(instance.into()),
            0,
        )
    }
}

/// Installs the keyboard hook anew, which puts it ahead of the others. The old
/// one is removed after: no key is missed in between.
fn go_to_front() {
    match install_hook() {
        Ok(hook) => STATE.with_borrow_mut(|state| {
            if let Some(state) = state.as_mut() {
                // SAFETY: our own hook.
                let _ = unsafe { UnhookWindowsHookEx(state.hook) };
                state.hook = hook;
            }
        }),
        Err(error) => log::error!("cannot install the keyboard hook: {error}"),
    }
}

/// A Raw Input key press: did the hook see it?
fn check_hook(key: u8) {
    if !watched(key) {
        return;
    }
    STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else {
            return;
        };
        let Some(state) = state.as_mut() else { return };
        let now = Instant::now();
        // The hook runs before this message is read.
        if state.seen.raw(key) || now - state.reinstalled < Duration::from_secs(1) {
            return;
        }
        // SAFETY: the old hook is ours; removing one that is gone only fails.
        let _ = unsafe { UnhookWindowsHookEx(state.hook) };
        match install_hook() {
            Ok(hook) => {
                log::warn!("the keyboard hook had been removed; installed it again");
                state.hook = hook;
                state.swallowed = [0; 4];
                state.seen = Seen([0; 256]);
            }
            Err(error) => log::error!("cannot install the keyboard hook: {error}"),
        }
        state.reinstalled = now;
    });
}

/// With gestures on, reads the `WM_INPUT` into their buffer, which is large
/// enough for touchpad reports. False, nothing done, when they are off.
fn read_touchpad(input: HRAWINPUT) -> bool {
    let key = STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else {
            return Err(());
        };
        let Some(state) = state.as_mut() else {
            return Err(());
        };
        let Some(pad) = state.touchpad.as_mut() else {
            return Err(());
        };
        let mut size = (pad.buffer.len() * 8) as u32;
        // SAFETY: the buffer holds `size` bytes, aligned for RAWINPUT.
        let read = unsafe {
            GetRawInputData(
                input,
                RID_INPUT,
                Some(pad.buffer.as_mut_ptr().cast()),
                &mut size,
                size_of::<RAWINPUTHEADER>() as u32,
            )
        };
        if read == u32::MAX {
            return Ok(None);
        }
        let raw = pad.buffer.as_ptr().cast::<RAWINPUT>();
        // SAFETY: Windows wrote a RAWINPUT there.
        let kind = unsafe { (*raw).header.dwType };
        if kind == RIM_TYPEHID.0 {
            let sink = &state.sink;
            // SAFETY: the buffer holds the HID input just read.
            unsafe { pad.read(|swipe| sink(Fired::Swipe(swipe))) };
            return Ok(None);
        }
        // SAFETY: the type says the union holds keyboard data.
        Ok((kind == RIM_TYPEKEYBOARD.0).then(|| unsafe { (*raw).data.keyboard }))
    });
    match key {
        Ok(Some(keyboard)) => {
            raw_key(keyboard.Flags, keyboard.VKey);
            true
        }
        Ok(None) => true,
        Err(()) => false,
    }
}

/// A key as Raw Input reports it.
fn raw_key(flags: u16, vkey: u16) {
    // Bit 0 of the flags marks a release. Our own mask key does not count, nor
    // does 255, which is no key.
    if flags & 1 == 0
        && vkey != MASK_KEY.0
        && let Ok(key) = u8::try_from(vkey)
        && key != 0xFF
    {
        check_hook(key);
    }
}

unsafe extern "system" fn window_procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_INPUT && read_touchpad(HRAWINPUT(lparam.0 as *mut _)) {
        // SAFETY: forwarding the arguments; WM_INPUT must reach DefWindowProc.
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    }
    if message == WM_INPUT {
        let mut data = RAWINPUT::default();
        let mut size = size_of::<RAWINPUT>() as u32;
        // SAFETY: the buffer is a RAWINPUT and its size is passed.
        let read = unsafe {
            GetRawInputData(
                HRAWINPUT(lparam.0 as *mut _),
                RID_INPUT,
                Some((&raw mut data).cast()),
                &mut size,
                size_of::<RAWINPUTHEADER>() as u32,
            )
        };
        if read != u32::MAX && data.header.dwType == RIM_TYPEKEYBOARD.0 {
            // SAFETY: the type says the union holds keyboard data.
            let keyboard = unsafe { data.data.keyboard };
            raw_key(keyboard.Flags, keyboard.VKey);
        }
    }
    // SAFETY: forwarding the arguments; WM_INPUT must reach DefWindowProc.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn listen_raw_input() -> windows::core::Result<HWND> {
    let class = w!("wyndow.input");
    // SAFETY: static class data; the message-only window lives with the thread.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_procedure),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        });
        let window = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            w!(""),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance.into()),
            None,
        )?;
        // Generic desktop page, keyboard usage.
        RegisterRawInputDevices(
            &[RAWINPUTDEVICE {
                usUsagePage: 1,
                usUsage: 6,
                dwFlags: RIDEV_INPUTSINK,
                hwndTarget: window,
            }],
            size_of::<RAWINPUTDEVICE>() as u32,
        )?;
        Ok(window)
    }
}

fn run(messages: Receiver<Message>, ready: Sender<Result<u32, String>>, sink: Sink, table: Table) {
    let mut message = MSG::default();
    // SAFETY: creates this thread's message queue so posts cannot be lost.
    let _ = unsafe { PeekMessageW(&mut message, None, WM_USER, WM_USER, PM_NOREMOVE) };
    crate::process::raise_thread_priority();

    let hook = match install_hook() {
        Ok(hook) => hook,
        Err(error) => {
            let _ = ready.send(Err(error.to_string()));
            return;
        }
    };
    let now = Instant::now();
    STATE.with(|state| {
        *state.borrow_mut() = Some(State {
            window: None,
            touchpad: None,
            table,
            sink,
            hook,
            seen: Seen([0; 256]),
            reinstalled: now,
            swallowed: [0; 4],
            mouse: None,
            travel: [0; 2],
            hold: Hold::default(),
            escape: false,
            escaped: false,
            win_used: false,
        });
    });
    match listen_raw_input() {
        Ok(window) => STATE.with_borrow_mut(|state| {
            if let Some(state) = state.as_mut() {
                state.window = Some(window);
            }
        }),
        Err(error) => log::warn!("no keyboard hook watchdog: {error}"),
    }
    // SAFETY: no arguments.
    let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));

    // Set while raw input is left to queue.
    let mut rest_until: Option<Instant> = None;
    'outer: loop {
        // Asleep until a message, or until a held modifier or a silent swipe
        // is due.
        let due = STATE.with_borrow(|state| {
            let state = state.as_ref()?;
            [
                state.hold.deadline(),
                state.touchpad.as_ref().and_then(|t| t.deadline()),
            ]
            .into_iter()
            .flatten()
            .min()
        });
        let wake = if rest_until.is_some() {
            QUEUE_STATUS_FLAGS(QS_ALLINPUT.0 & !QS_RAWINPUT.0)
        } else {
            QS_ALLINPUT
        };
        let timeout = due.into_iter().chain(rest_until).min();
        let timeout = timeout.map_or(INFINITE, |due| {
            let left = due.saturating_duration_since(Instant::now());
            // Rounded up, so that the wait does not end just short of it.
            u32::try_from(left.as_millis() + 1).unwrap_or(INFINITE)
        });
        // SAFETY: no handles; messages and hook calls end the wait.
        let woke = unsafe { MsgWaitForMultipleObjectsEx(None, timeout, wake, MWMO_INPUTAVAILABLE) };
        if woke == WAIT_FAILED {
            log::error!("input thread: {}", io::Error::last_os_error());
            break;
        }
        // SAFETY: standard message pump over a local MSG.
        while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            if message.message == WM_QUIT {
                break 'outer;
            }
            if message.hwnd.0.is_null() && message.message == FRONT {
                go_to_front();
                continue;
            }
            if message.hwnd.0.is_null() && message.message == REFRESH {
                for update in messages.try_iter() {
                    STATE.with(|state| {
                        if let Some(state) = state.borrow_mut().as_mut() {
                            match update {
                                Message::Table(table) => state.table = table,
                                Message::Escape(taken) => state.escape = taken,
                                Message::Gestures(wanted) => {
                                    state.touchpad = None;
                                    if let (Some((settings, finger)), Some(window)) =
                                        (wanted, state.window)
                                    {
                                        state.touchpad =
                                            Some(Box::new(Touchpad::new(window, settings, finger)));
                                    }
                                }
                                #[cfg(any(debug_assertions, feature = "bench"))]
                                Message::Frame(frame) => {
                                    let sink = &state.sink;
                                    if let Some(pad) = state.touchpad.as_mut() {
                                        let tuning = pad.test_tuning();
                                        pad.frame(&frame, &tuning, &mut |swipe| {
                                            sink(Fired::Swipe(swipe));
                                        });
                                    }
                                }
                                Message::Unhook => {
                                    // SAFETY: our own hook.
                                    let _ = unsafe { UnhookWindowsHookEx(state.hook) };
                                    log::warn!("keyboard hook removed on request");
                                }
                            }
                        }
                    });
                }
                continue;
            }
            // SAFETY: dispatching the message just received.
            unsafe { DispatchMessageW(&message) };
        }
        let rest = STATE.with_borrow_mut(|state| state.as_mut()?.touchpad.as_mut()?.take_rest());
        let now = Instant::now();
        rest_until = match (rest, rest_until) {
            // A hook call or a message ended the wait early: it goes on.
            (Some(true), Some(until)) if until > now => Some(until),
            (Some(true), _) => Some(now + REST),
            (None, Some(until)) if until > now => Some(until),
            _ => None,
        };
        STATE.with_borrow_mut(|state| {
            let Some(state) = state.as_mut() else { return };
            let lost = state
                .touchpad
                .as_mut()
                .and_then(|t| t.expire(Instant::now()));
            if let Some(swipe) = lost {
                (state.sink)(Fired::Swipe(swipe));
            }
        });
        let on_win = STATE.with_borrow_mut(|state| state.as_mut().is_some_and(State::run_hold));
        if on_win {
            // Or the Windows key's release would open Start.
            mask_windows_key();
        }
    }

    STATE.with(|state| {
        if let Some(state) = state.borrow_mut().take() {
            if let Some(mouse) = state.mouse {
                // SAFETY: our own hook.
                let _ = unsafe { UnhookWindowsHookEx(mouse) };
            }
            // SAFETY: our own hook.
            let _ = unsafe { UnhookWindowsHookEx(state.hook) };
        }
    });
}

/// The Input thread. Dropping it removes the hook and joins the thread.
pub struct Input {
    thread: u32,
    messages: Sender<Message>,
    join: Option<JoinHandle<()>>,
}

impl Input {
    pub fn spawn(table: Table, sink: Sink) -> io::Result<Input> {
        let (messages, receiver) = crossbeam_channel::unbounded();
        let (ready, started) = crossbeam_channel::bounded(1);
        let join = std::thread::Builder::new()
            .name("input".into())
            .spawn(move || run(receiver, ready, sink, table))?;
        let thread = started
            .recv()
            .map_err(io::Error::other)?
            .map_err(io::Error::other)?;
        Ok(Input {
            thread,
            messages,
            join: Some(join),
        })
    }

    fn send(&self, message: Message) {
        if self.messages.send(message).is_ok() {
            // SAFETY: a thread message with no pointers.
            if let Err(error) =
                unsafe { PostThreadMessageW(self.thread, REFRESH, WPARAM(0), LPARAM(0)) }
            {
                log::error!("cannot reach the input thread: {error}");
            }
        }
    }

    pub fn set_table(&self, table: Table) {
        self.send(Message::Table(table));
    }

    /// Whether `Esc` closes the overview rather than reaching the app (T48).
    pub fn take_escape(&self, taken: bool) {
        self.send(Message::Escape(taken));
    }

    /// Reads touchpad swipes with these settings, or stops reading them.
    pub fn set_gestures(&self, wanted: Option<(touchpad::Settings, Finger)>) {
        self.send(Message::Gestures(wanted));
    }

    /// Takes a made-up frame as if the touchpad had sent it.
    #[cfg(any(debug_assertions, feature = "bench"))]
    pub fn inject_frame(&self, frame: Frame) {
        self.send(Message::Frame(frame));
    }

    pub fn remove_hook_for_testing(&self) {
        self.send(Message::Unhook);
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        // SAFETY: a thread message with no pointers.
        let posted = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if posted.is_ok()
            && let Some(join) = self.join.take()
        {
            let _ = join.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Seen, watched};

    #[test]
    fn late_raw_input_is_not_a_removed_hook() {
        let mut seen = Seen([0; 256]);
        // Win, then Right, both reported only afterwards, however late.
        seen.hooked(0x5B);
        seen.hooked(0x27);
        assert!(seen.raw(0x5B));
        assert!(seen.raw(0x27));
        // Auto-repeat outrunning Raw Input.
        seen.hooked(0x41);
        seen.hooked(0x41);
        assert!(seen.raw(0x41) && seen.raw(0x41));
        // The hook sees which side; Raw Input does not.
        seen.hooked(0xA1);
        assert!(seen.raw(0x10));
    }

    #[test]
    fn held_modifiers_never_count_as_a_removed_hook() {
        // Both sides of Shift, Ctrl, Alt and Win, and Raw Input's unsided ones.
        for key in [
            0x5B, 0x5C, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0x10, 0x11, 0x12,
        ] {
            assert!(!watched(key), "{key:#x}");
        }
        assert!(watched(0x41) && watched(0x25));
    }

    #[test]
    fn a_press_the_hook_missed_is_noticed() {
        let mut seen = Seen([0; 256]);
        assert!(!seen.raw(0x41));
        // Presses that never reached Raw Input are forgotten after two.
        for _ in 0..10 {
            seen.hooked(0x41);
        }
        assert!(seen.raw(0x41) && seen.raw(0x41));
        assert!(!seen.raw(0x41));
    }
}
