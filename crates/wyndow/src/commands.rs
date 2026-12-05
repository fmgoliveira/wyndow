//! Runs a command: the model part in `wyndow_core::command`, the rest here.

use wyndow_core::command::{Action, Command, execute};
use wyndow_core::layout::WindowId;
use wyndow_platform::window;

use crate::core::{Core, shell_exec};

pub fn run(core: &mut Core, command: &Command, subject: Option<WindowId>) -> Result<(), String> {
    let Some(action) = execute(core.model_mut(), command, subject)? else {
        return Ok(());
    };
    match action {
        Action::Close(hwnd) => core.close(hwnd),
        Action::Minimize(hwnd) => window::minimize(hwnd),
        Action::Unminimize(hwnd) => window::restore_down(hwnd),
        Action::ShellExec(line) => shell_exec(&line),
        Action::EnableBindingMode(name) => core.enable_binding_mode(&name)?,
        Action::DisableBindingMode(name) => core.disable_binding_mode(&name),
        Action::PauseChanged => core.refresh_bindings(),
        Action::ToggleOverview => core.toggle_overview(),
        Action::Exit => core.request_exit(),
        Action::ReloadConfig => core.reload_config()?,
    }
    Ok(())
}
