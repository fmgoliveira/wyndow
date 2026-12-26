//! What the platform tells Core. All small and `Copy`.

use crate::model::Hwnd;
use crate::preview::Pointer;

/// What the tray menu asks of Core.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayAction {
    ReloadConfig,
    OpenConfig,
    TogglePause,
    Exit,
}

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
    /// The mouse on the workspace overview (T48).
    Overview(Pointer),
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
    /// Picked from the tray icon's menu.
    Tray(TrayAction),
    /// Logoff or shutdown: put every window back now.
    EndSession,
}
