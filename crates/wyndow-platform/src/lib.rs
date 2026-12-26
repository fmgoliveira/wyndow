//! Every Win32, DWM and COM call of Wyndow, behind safe wrappers.

#![cfg(windows)]

pub mod autostart;
pub mod border;
pub mod cloak;
pub mod composition;
pub mod cursor;
pub mod dwm;
pub mod fs_watch;
pub mod hooks;
pub mod input;
pub mod monitor;
pub mod overlay;
pub mod overview;
pub mod overview_pointer;
pub mod pipe;
pub mod place;
pub mod preview;
pub mod process;
pub mod restore;
pub mod session;
pub mod shell;
pub mod sign;
pub mod socket;
pub mod taskbar;
pub mod thumbnail;
pub mod timer;
pub mod touchpad;
pub mod trace;
pub mod tray;
pub mod wait;
pub mod window;
