//! Which of a commit's effects animate, and how (`docs/DESIGN.md#motion`).

use super::job::{AnimJob, Kind, Pose};
use super::Motion;
use crate::command::AnimationMode;
use crate::config::raw::SwitchStyle;
use crate::config::theme::EventAnim;
use crate::geom::Rect;
use crate::model::{Effect, Hwnd, Model, MonitorId, Placement, WindowState, WorkspaceId};

/// UWP windows keep their old layout while cloaked
/// (`docs/research/animation.md`), so they are never animated.
const UWP_CLASS: &str = "ApplicationFrameWindow";

/// The workspace a monitor was showing before a commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    pub monitor: MonitorId,
    pub workspace: WorkspaceId,
    /// Its position in the config, kept because the workspace may be gone by
    /// the time it is asked for.
    pub order: usize,
}

pub fn shown(model: &Model) -> Vec<Shown> {
    model
        .monitor_order
        .iter()
        .filter_map(|&monitor| {
            let workspace = model.displayed(monitor)?;
            Some(Shown {
                monitor,
                workspace,
                order: model.workspaces.get(workspace)?.order,
            })
        })
        .collect()
}

pub struct Scene<'a> {
    /// After the commit.
    pub model: &'a Model,
    /// As of the commit before.
    pub before: &'a [Shown],
    /// New windows not shown yet.
    pub opening: &'a dyn Fn(Hwnd) -> bool,
    /// The job a window is in the middle of.
    pub running: &'a dyn Fn(Hwnd) -> Option<Kind>,
    /// The window's visual rect on screen now. `None` for a window that must
    /// not be animated: maximized, minimized, hung or gone.
    pub visual: &'a dyn Fn(Hwnd) -> Option<Rect>,
}

/// The jobs for a commit's effects. Everything not named here happens at once.
pub fn plan(scene: &Scene, effects: &[Effect]) -> Vec<AnimJob> {
    let mut jobs: Vec<AnimJob> = Vec::new();
    for effect in effects {
        let hwnd = match *effect {
            Effect::Place(hwnd, _) | Effect::Uncloak(hwnd) | Effect::Cloak(hwnd) => hwnd,
            _ => continue,
        };
        if jobs.iter().any(|job| job.hwnd == hwnd) {
            continue;
        }
        if let Some(job) = job(scene, effects, hwnd) {
            jobs.push(job);
        }
    }
    jobs
}

/// Whether the window may be animated at all, and how.
fn mode(model: &Model, hwnd: Hwnd) -> Option<(AnimationMode, MonitorId)> {
    let window = &model.windows[model.window_by_hwnd(hwnd)?];
    if window.animation == AnimationMode::None
        || &*window.class == UWP_CLASS
        || !matches!(
            window.state,
            WindowState::Tiling | WindowState::Floating { .. }
        )
    {
        return None;
    }
    let monitor = model.workspaces.get(window.workspace)?.monitor;
    // Proxies are top-most: they would cover a fullscreen window.
    let covered = model.displayed(monitor).is_some_and(|workspace| {
        model.workspaces[workspace]
            .windows
            .iter()
            .any(|id| matches!(model.windows[*id].state, WindowState::Fullscreen { .. }))
    });
    (!covered).then_some((window.animation, monitor))
}

fn event<'a>(model: &'a Model, name: &str) -> Option<(&'a EventAnim, Motion)> {
    let event = model.config().theme.event(name)?;
    Some((event, Motion::of(event)?))
}

fn job(scene: &Scene, effects: &[Effect], hwnd: Hwnd) -> Option<AnimJob> {
    let model = scene.model;
    if (scene.running)(hwnd) == Some(Kind::Close) {
        return None;
    }
    let (mode, monitor) = mode(model, hwnd)?;
    let id = model.window_by_hwnd(hwnd)?;
    let workspace = model.windows[id].workspace;

    let placed = effects.iter().rev().find_map(|effect| match effect {
        Effect::Place(of, placement) if *of == hwnd => Some(*placement),
        _ => None,
    });
    let target = match placed.or_else(|| model.applied(id))? {
        Placement::Rect(rect) => rect,
        Placement::Maximized | Placement::Minimized => return None,
    };
    let hides = effects.contains(&Effect::Cloak(hwnd));
    let shows = effects.contains(&Effect::Uncloak(hwnd));

    let now_shown = model.displayed(monitor);
    let switched = scene
        .before
        .iter()
        .find(|entry| entry.monitor == monitor)
        .filter(|entry| Some(entry.workspace) != now_shown);

    let build = |kind, from: Pose, to: Pose, motion| AnimJob {
        hwnd,
        kind,
        from,
        to,
        motion,
        direct: mode == AnimationMode::Direct,
    };

    if let Some(left) = switched
        && ((hides && workspace == left.workspace) || (shows && Some(workspace) == now_shown))
    {
        // A real window cannot slide without leaving its monitor.
        if mode == AnimationMode::Direct {
            return None;
        }
        let (event, motion) = event(model, "workspace_switch")?;
        let style = event.style.unwrap_or(SwitchStyle::Slide);
        if style == SwitchStyle::None {
            return None;
        }
        let area = model.monitors[monitor].rect;
        let arriving = model.workspaces.get(now_shown?)?.order;
        // Later in the config comes in from the right, or from below.
        let sign = if arriving > left.order { 1 } else { -1 };
        let away = |rect: Rect, sign: i32| {
            let mut pose = Pose::at(rect);
            match style {
                SwitchStyle::Fade => pose.opacity = 0.0,
                _ if area.w >= area.h => pose.rect.x += sign * area.w,
                _ => pose.rect.y += sign * area.h,
            }
            pose
        };
        return if hides {
            let from = (scene.visual)(hwnd)?;
            Some(build(
                Kind::SwitchOut,
                Pose::at(from),
                away(from, -sign),
                motion,
            ))
        } else {
            Some(build(
                Kind::SwitchIn,
                away(target, sign),
                Pose::at(target),
                motion,
            ))
        };
    }

    if shows && (scene.opening)(hwnd) {
        if mode == AnimationMode::Direct {
            return None;
        }
        let (event, motion) = event(model, "window_open")?;
        let (scale, opacity) = event.from.unwrap_or((1.0, 1.0));
        let from = Pose {
            rect: target,
            opacity,
            scale,
        };
        return Some(build(Kind::Open, from, Pose::at(target), motion));
    }

    if hides || shows || model.is_pending(id) || !matches!(placed, Some(Placement::Rect(_))) {
        return None;
    }
    let from = (scene.visual)(hwnd)?;
    if from == target && (scene.running)(hwnd).is_none() {
        return None;
    }
    let name = if (from.w, from.h) == (target.w, target.h) {
        "window_move"
    } else {
        "window_resize"
    };
    let (_, motion) = event(model, name)?;
    Some(build(Kind::Move, Pose::at(from), Pose::at(target), motion))
}

/// The job for the `close` command, if the window can be animated.
pub fn close(
    model: &Model,
    hwnd: Hwnd,
    visual: &dyn Fn(Hwnd) -> Option<Rect>,
) -> Option<AnimJob> {
    let (mode, _) = mode(model, hwnd)?;
    let id = model.window_by_hwnd(hwnd)?;
    if mode == AnimationMode::Direct
        || !model.is_displayed(model.windows[id].workspace)
        || model.is_cloaked(id)
    {
        return None;
    }
    let (event, motion) = event(model, "window_close")?;
    let rect = visual(hwnd)?;
    let (scale, opacity) = event.to.unwrap_or((1.0, 1.0));
    Some(AnimJob {
        hwnd,
        kind: Kind::Close,
        from: Pose::at(rect),
        to: Pose {
            rect,
            opacity,
            scale,
        },
        motion,
        direct: false,
    })
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
