//! What the platform tells Core. All small and `Copy`.

use crate::model::Hwnd;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Shown(Hwnd),
    /// Hidden by its app, e.g. closed to the tray.
    Hidden(Hwnd),
    Destroyed(Hwnd),
    Cloaked(Hwnd),
    Uncloaked(Hwnd),
    Foreground(Hwnd),
    MinimizeStart(Hwnd),
    MinimizeEnd(Hwnd),
    MoveSizeStart(Hwnd),
    MoveSizeEnd(Hwnd),
    LocationChanged(Hwnd),
    TitleChanged(Hwnd),
    /// The cursor moved onto another window (`focus_follows_cursor`).
    CursorEntered(Hwnd),
    /// The edge preview of this window was clicked (D8).
    PreviewClicked(Hwnd),
    DisplayChanged,
    SettingChanged,
    Suspended,
    Resumed,
    SessionLocked,
    SessionUnlocked,
    /// The config file was written.
    ConfigChanged,
    /// The timer Core armed has fired.
    Timer,
    /// Logoff or shutdown: put every window back now.
    EndSession,
}
