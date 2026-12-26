//! What each command does to the model. What the model cannot do itself comes
//! back as an [`Action`] for Core.

use super::Command;
use crate::layout::WindowId;
use crate::model::{Hwnd, Model, Restored, StateKind, WindowState};

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Close(Hwnd),
    /// The model follows when the system reports it.
    Minimize(Hwnd),
    Unminimize(Hwnd),
    ShellExec(String),
    EnableBindingMode(String),
    DisableBindingMode(String),
    /// Binding tables depend on the pause state.
    PauseChanged,
    ToggleOverview,
    Exit,
    ReloadConfig,
}

/// Floating, centred on the work area when asked.
fn float(model: &mut Model, window: WindowId, centered: Option<bool>) {
    let Restored::Floating {
        centered: by_default,
        on_top,
    } = model.default_state(StateKind::Floating)
    else {
        return;
    };
    let centered = centered.unwrap_or(by_default);
    if centered {
        let workspace = model.windows[window].workspace;
        let size = model.windows[window].floating_rect;
        let area = model.area(workspace);
        model.set_floating_rect(window, area.centered(size.w, size.h));
    }
    model.set_state(window, WindowState::Floating { centered, on_top });
}

/// A tiling command ends stickiness, one still waiting for a float too.
fn unstick_if_tiled(model: &mut Model, window: WindowId) {
    if model.windows[window].state == WindowState::Tiling {
        model.set_sticky(window, false);
    }
}

/// Makes a window sticky, floating it first if it is tiled.
fn stick(model: &mut Model, window: WindowId) -> Result<(), String> {
    if model.is_scratchpad(model.windows[window].workspace) {
        return Err("a scratchpad window cannot be sticky".into());
    }
    if model.windows[window].state == WindowState::Tiling {
        float(model, window, None);
    }
    model.set_sticky(window, true);
    Ok(())
}

/// Runs one command on `subject`, or on the focused window. An error stops the
/// rest of a command list.
pub fn execute(
    model: &mut Model,
    command: &Command,
    subject: Option<WindowId>,
) -> Result<Option<Action>, String> {
    let window = subject
        .or_else(|| model.focused_window())
        .filter(|id| model.windows.contains_key(*id));
    let needed = || window.ok_or_else(|| "no window is focused".to_owned());

    match command {
        Command::FocusDirection(direction) => model.focus_direction(*direction),
        Command::FocusWorkspace(target) => model.focus_workspace(target),
        Command::MoveDirection(direction) => {
            model.move_direction(needed()?, *direction);
        }
        Command::MoveToWorkspace(target) => model.move_to_workspace(needed()?, target),
        Command::MoveWorkspace(direction) => model.move_workspace(*direction),
        Command::Resize { width, height } => model.resize(needed()?, *width, *height),
        Command::ToggleFloating { centered } => {
            let window = needed()?;
            let target = model.default_state(StateKind::Floating);
            match model.toggled(window, target) {
                WindowState::Floating { .. } => float(model, window, *centered),
                state => {
                    model.set_state(window, state);
                    unstick_if_tiled(model, window);
                }
            }
        }
        Command::SetFloating { centered } => float(model, needed()?, *centered),
        Command::ToggleTiling => {
            let window = needed()?;
            let state = model.toggled(window, Restored::Tiling);
            model.set_state(window, state);
            unstick_if_tiled(model, window);
        }
        Command::SetTiling => {
            let window = needed()?;
            model.set_state(window, WindowState::Tiling);
            unstick_if_tiled(model, window);
        }
        Command::ToggleSticky => {
            let window = needed()?;
            let entry = &model.windows[window];
            if entry.sticky && entry.state != WindowState::Tiling {
                model.set_sticky(window, false);
            } else {
                stick(model, window)?;
            }
        }
        Command::SetSticky { on: true } => stick(model, needed()?)?,
        Command::SetSticky { on: false } => {
            model.set_sticky(needed()?, false);
        }
        Command::ToggleFullscreen => {
            let window = needed()?;
            let target = model.default_state(StateKind::Fullscreen);
            let state = model.toggled(window, target);
            model.set_state(window, state);
        }
        Command::ToggleMinimized => {
            let window = &model.windows[needed()?];
            let action = if window.state.kind() == StateKind::Minimized {
                Action::Unminimize(window.hwnd)
            } else {
                Action::Minimize(window.hwnd)
            };
            return Ok(Some(action));
        }
        Command::Close => return Ok(Some(Action::Close(model.windows[needed()?].hwnd))),
        Command::Ignore => model.ignore(needed()?),
        Command::CycleFocus => model.cycle_focus(),
        Command::TogglePause => {
            model.toggle_pause();
            return Ok(Some(Action::PauseChanged));
        }
        Command::Redraw => model.redraw(),
        Command::ToggleOverview => return Ok(Some(Action::ToggleOverview)),
        Command::Exit => return Ok(Some(Action::Exit)),
        Command::ReloadConfig => return Ok(Some(Action::ReloadConfig)),
        Command::ShellExec(line) => return Ok(Some(Action::ShellExec(line.clone()))),
        Command::EnableBindingMode(name) => {
            return Ok(Some(Action::EnableBindingMode(name.clone())));
        }
        Command::DisableBindingMode(name) => {
            return Ok(Some(Action::DisableBindingMode(name.clone())));
        }
        // A strip has no splits to preselect or turn.
        Command::Presel(_) | Command::ToggleTilingDirection if model.is_scrolling() => {}
        Command::Presel(side) => {
            if !model.presel_command(*side) {
                return Err("no tiled window is focused".into());
            }
        }
        Command::PreselCancel => model.cancel_presel(),
        Command::Rotate => model.rotate(needed()?),
        Command::ToggleTilingDirection => {
            if !model.toggle_tiling_direction() {
                return Err("no tiled window is focused".into());
            }
        }
        Command::Equalize => model.equalize(),
        Command::ToggleLayout(layout) => model.toggle_layout(*layout),
        Command::Scroll(target) => {
            if !model.scroll(*target) {
                return Err("the focused workspace does not scroll".into());
            }
        }

        Command::ToggleScratchpad(name) => {
            if !model.toggle_scratchpad(name) {
                return Err(format!("no scratchpad is called `{name}`"));
            }
        }
        Command::MoveToScratchpad(name) => {
            if !model.move_to_scratchpad(needed()?, name) {
                return Err(format!("no scratchpad is called `{name}`"));
            }
        }
        Command::Settle(args) => {
            let window = subject
                .filter(|id| model.windows.contains_key(*id))
                .ok_or("`settle` works in window rules only")?;
            model.windows[window].settle = Some(*args);
        }
        Command::SetAnimation(mode) => {
            let window = subject
                .filter(|id| model.windows.contains_key(*id))
                .ok_or("`set-animation` works in window rules only")?;
            model.windows[window].animation = *mode;
        }
    }
    Ok(None)
}

#[cfg(test)]
#[path = "exec_tests.rs"]
mod tests;
