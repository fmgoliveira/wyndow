//! Which of a commit's effects animate, and how (`docs/DESIGN.md#motion`).

use super::Motion;
use super::job::{AnimJob, Depth, Kind, Pose};
use crate::command::AnimationMode;
use crate::config::raw::{Edge, SwitchAxis, SwitchStyle};
use crate::config::theme::EventAnim;
use crate::geom::Rect;
use crate::layout::WindowId;
use crate::layout::strip::{self, Visibility};
use crate::model::{Effect, Hwnd, Model, MonitorId, Placement, WindowState, WorkspaceId};

/// UWP windows keep their old layout while cloaked
/// (`docs/research/animation.md`), so they are never animated.
const UWP_CLASS: &str = "ApplicationFrameWindow";

/// The workspace a monitor was showing before a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub monitor: MonitorId,
    pub workspace: WorkspaceId,
    /// Its position in the config, kept because the workspace may be gone by
    /// the time it is asked for.
    pub order: usize,
    /// A scrolling workspace's viewport as it was.
    pub strip: Option<Viewed>,
    /// The scratchpad that was shown over this monitor.
    pub scratchpad: Option<WorkspaceId>,
}

fn scratchpad_on(model: &Model, monitor: MonitorId) -> Option<WorkspaceId> {
    model
        .shown_scratchpad()
        .filter(|pad| model.workspaces[*pad].monitor == monitor)
}

/// Where a strip's windows were, in or out of view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Viewed {
    pub offset: i32,
    pub rects: Vec<(Hwnd, Rect)>,
}

fn viewed(model: &Model, workspace: WorkspaceId) -> Option<Viewed> {
    let offset = model.workspaces.get(workspace)?.tiling.strip()?.offset();
    let rects = model
        .tiled_rects(workspace)
        .into_iter()
        .map(|(id, rect)| (model.windows[id].hwnd, rect))
        .collect();
    Some(Viewed { offset, rects })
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
                strip: viewed(model, workspace),
                scratchpad: scratchpad_on(model, monitor),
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
    /// The window that draws the desktop.
    pub desktop: Hwnd,
}

/// The jobs for a commit's effects. Everything not named here happens at once.
pub fn plan(scene: &Scene, effects: &[Effect]) -> Vec<AnimJob> {
    let mut jobs: Vec<AnimJob> = Vec::new();
    for entry in scene.before {
        scrolled(scene, entry, &mut jobs);
    }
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
    for entry in scene.before {
        // First, so that its proxy is under any other of its layer.
        if let Some(job) = empty_side(scene, entry) {
            jobs.insert(0, job);
        }
    }
    for entry in scene.before {
        stay(scene, entry, &mut jobs);
    }
    jobs
}

/// Proxies are top-most, so those of a switch would cover a sticky window, which
/// stays on its monitor: one that stands still keeps it in sight.
fn stay(scene: &Scene, entry: &Shown, jobs: &mut Vec<AnimJob>) {
    let model = scene.model;
    let Some(now) = model.displayed(entry.monitor) else {
        return;
    };
    if now == entry.workspace {
        return;
    }
    let work = model.monitors[entry.monitor].work_area;
    let Some(motion) = jobs
        .iter()
        .find(|job| job.clip == Some(work) && matches!(job.kind, Kind::SwitchIn | Kind::SwitchOut))
        .map(|job| job.motion)
    else {
        return;
    };
    for &id in &model.workspaces[now].windows {
        let hwnd = model.windows[id].hwnd;
        if !model.is_sticky(id)
            || model.is_pending(id)
            || (scene.opening)(hwnd)
            || (scene.running)(hwnd) == Some(Kind::Close)
        {
            continue;
        }
        let Some(at) = (scene.visual)(hwnd) else {
            continue;
        };
        jobs.push(AnimJob {
            hwnd,
            kind: Kind::Stay,
            from: Pose::at(at),
            to: Pose::at(at),
            motion,
            direct: false,
            clip: None,
            border: None,
            depth: None,
            desktop: None,
        });
    }
}

/// A workspace with nothing to show has no proxy, so a switch from or to it
/// would be half still: the desktop moves in its place. With both sides empty,
/// the one in front does.
fn empty_side(scene: &Scene, entry: &Shown) -> Option<AnimJob> {
    let model = scene.model;
    let now = model.displayed(entry.monitor)?;
    if now == entry.workspace {
        return None;
    }
    let (event, motion) = event(model, "workspace_switch")?;
    let style = event.style.unwrap_or(SwitchStyle::Depth);
    if style == SwitchStyle::None {
        return None;
    }
    let windows = |id: WorkspaceId| model.own_windows(id).map(|id| &model.windows[id].state);
    // Proxies are top-most: they would cover a fullscreen window.
    if windows(now)
        .chain(windows(entry.workspace))
        .any(|state| matches!(state, WindowState::Fullscreen { .. }))
    {
        return None;
    }
    let empty = |id| windows(id).all(|state| matches!(state, WindowState::Minimized { .. }));
    let arriving = model.workspaces.get(now)?.order;
    let sign = if arriving > entry.order { 1 } else { -1 };
    let hides = match (empty(entry.workspace), empty(now)) {
        (true, false) => true,
        (false, true) => false,
        (true, true) => sign < 0,
        (false, false) => return None,
    };
    let monitor = &model.monitors[entry.monitor];
    let work = monitor.work_area;
    let (from, to, depth) = switched_poses(event, style, monitor.rect, work, work, sign, hides);
    Some(AnimJob {
        hwnd: scene.desktop,
        // Only its proxy moves: no kind's handling of the window applies.
        kind: if hides {
            Kind::SwitchOut
        } else {
            Kind::SwitchIn
        },
        from,
        to,
        motion,
        direct: false,
        clip: Some(work),
        border: None,
        depth,
        desktop: Some(work),
    })
}

/// Where the proxy of what is `shown` goes from and to in a switch; `hides` for
/// the side being left, and `sign` 1 towards a later workspace.
fn switched_poses(
    event: &EventAnim,
    style: SwitchStyle,
    area: Rect,
    work: Rect,
    shown: Rect,
    sign: i32,
    hides: bool,
) -> (Pose, Pose, Option<Depth>) {
    let axis = event.axis.unwrap_or_default();
    // Later in the config comes in from below, or from the right.
    let away = |sign: i32| {
        let mut pose = Pose::at(shown);
        match style {
            SwitchStyle::Fade => pose.opacity = 0.0,
            _ if axis == SwitchAxis::Horizontal => pose.rect.x += sign * area.w,
            _ => pose.rect.y += sign * area.h,
        }
        pose
    };
    // The workspace earlier in the config is the one behind: it sinks as a
    // later one covers it, and rises as that one leaves.
    let depth = (style == SwitchStyle::Depth).then_some(Depth {
        behind: hides == (sign > 0),
        shade: event.shade,
    });
    let other = match depth {
        Some(Depth { behind: true, .. }) => {
            let (scale, opacity) = event.to.unwrap_or((1.0, 1.0));
            Pose {
                opacity,
                ..Pose::at(shrunk(shown, work, scale))
            }
        }
        _ => away(if hides { -sign } else { sign }),
    };
    if hides {
        (Pose::at(shown), other, depth)
    } else {
        (other, Pose::at(shown), depth)
    }
}

/// The jobs of a strip that stayed on screen while its columns moved (T31).
/// Positions are the strip's own: a column slides out of view and into it,
/// clipped to its monitor, though its window never leaves it.
fn scrolled(scene: &Scene, entry: &Shown, jobs: &mut Vec<AnimJob>) {
    let model = scene.model;
    if model.displayed(entry.monitor) != Some(entry.workspace) {
        return;
    }
    let (Some(old), Some(new)) = (&entry.strip, viewed(model, entry.workspace)) else {
        return;
    };
    let area = model.monitors[entry.monitor].work_area;
    for &(hwnd, to) in &new.rects {
        let Some(&(_, from)) = old.rects.iter().find(|(of, _)| *of == hwnd) else {
            continue;
        };
        let was = strip::visibility(from, area);
        let now = strip::visibility(to, area);
        if from == to || (was == Visibility::Hidden && now == Visibility::Hidden) {
            continue;
        }
        if (scene.running)(hwnd) == Some(Kind::Close) || (scene.opening)(hwnd) {
            continue;
        }
        let Some((AnimationMode::Proxy, _)) = mode(model, hwnd) else {
            continue;
        };
        if model
            .window_by_hwnd(hwnd)
            .is_none_or(|id| model.is_pending(id))
        {
            continue;
        }
        let name = if (from.w, from.h) != (to.w, to.h) {
            "window_resize"
        } else if old.offset != new.offset {
            "scroll"
        } else {
            "window_move"
        };
        let Some((_, motion)) = event(model, name) else {
            continue;
        };
        let kind = match (was, now) {
            (_, Visibility::Partial | Visibility::Hidden) => Kind::SwitchOut,
            (Visibility::Full, Visibility::Full) => Kind::Move,
            _ => Kind::SwitchIn,
        };
        jobs.push(AnimJob {
            hwnd,
            kind,
            from: Pose::at(from),
            to: Pose::at(to),
            motion,
            direct: false,
            clip: Some(area),
            border: None,
            depth: None,
            desktop: None,
        });
    }
}

/// The jobs of a strip the fingers drag (T52): from where each window is to
/// where it would be `width` further along. A window wholly in view is left as
/// in a switch, any other arrives.
pub fn strip(model: &Model, windows: &[(WindowId, Rect, bool)], width: i32) -> Vec<AnimJob> {
    // The fingers set the pace: the motion only fills the field.
    let motion = Motion::Spring {
        stiffness: 1000.0,
        damping: 1.0,
    };
    windows
        .iter()
        .filter_map(|&(id, rect, seen)| {
            let window = model.windows.get(id)?;
            let (how, monitor) = mode(model, window.hwnd)?;
            (how == AnimationMode::Proxy && !model.is_pending(id)).then(|| AnimJob {
                hwnd: window.hwnd,
                kind: if seen {
                    Kind::SwitchOut
                } else {
                    Kind::SwitchIn
                },
                from: Pose::at(rect),
                to: Pose::at(Rect::new(rect.x - width, rect.y, rect.w, rect.h)),
                motion,
                direct: false,
                clip: Some(model.monitors[monitor].work_area),
                border: None,
                depth: None,
                desktop: None,
            })
        })
        .collect()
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

    let build = |kind, from: Pose, to: Pose, motion, clip| AnimJob {
        hwnd,
        kind,
        from,
        to,
        motion,
        direct: mode == AnimationMode::Direct,
        clip,
        border: None,
        depth: None,
        desktop: None,
    };

    // A scratchpad slides in from its edge and out the same way.
    if model.is_scratchpad(workspace) {
        let was = scene
            .before
            .iter()
            .any(|entry| entry.scratchpad == Some(workspace));
        let showing = shows && model.shown_scratchpad() == Some(workspace);
        let hiding = hides && was;
        if showing || hiding {
            if mode == AnimationMode::Direct {
                return None;
            }
            let name = if showing {
                "scratchpad_in"
            } else {
                "scratchpad_out"
            };
            let (_, motion) = event(model, name)?;
            let work = model.monitors[monitor].work_area;
            let pad = model.scratchpad_config(workspace)?;
            let away = |rect: Rect| outside(rect, pad.edge, model.area(workspace), work);
            return if showing {
                Some(build(
                    Kind::SwitchIn,
                    away(target),
                    Pose::at(target),
                    motion,
                    Some(work),
                ))
            } else {
                let from = (scene.visual)(hwnd)?;
                Some(build(
                    Kind::SwitchOut,
                    Pose::at(from),
                    away(from),
                    motion,
                    Some(work),
                ))
            };
        }
    }

    if let Some(left) = switched
        && ((hides && workspace == left.workspace) || (shows && Some(workspace) == now_shown))
    {
        // A real window cannot slide without leaving its monitor.
        if mode == AnimationMode::Direct {
            return None;
        }
        let (event, motion) = event(model, "workspace_switch")?;
        let style = event.style.unwrap_or(SwitchStyle::Depth);
        if style == SwitchStyle::None {
            return None;
        }
        let area = model.monitors[monitor].rect;
        let work = model.monitors[monitor].work_area;
        let arriving = model.workspaces.get(now_shown?)?.order;
        let sign = if arriving > left.order { 1 } else { -1 };
        let (kind, shown) = if hides {
            (Kind::SwitchOut, (scene.visual)(hwnd)?)
        } else {
            (Kind::SwitchIn, target)
        };
        let (from, to, depth) = switched_poses(event, style, area, work, shown, sign, hides);
        // Sliding away must not show on the next monitor.
        let mut job = build(kind, from, to, motion, Some(work));
        job.depth = depth;
        return Some(job);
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
        return Some(build(Kind::Open, from, Pose::at(target), motion, None));
    }

    // A column out of view is placed anew without being shown, and a job would
    // show it at its end.
    if hides
        || shows
        || model.is_cloaked(id)
        || model.is_pending(id)
        || !matches!(placed, Some(Placement::Rect(_)))
    {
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
    Some(build(
        Kind::Move,
        Pose::at(from),
        Pose::at(target),
        motion,
        None,
    ))
}

/// `rect` as part of `work` scaled about its centre: the windows of a workspace
/// shrink together, not each on its own.
fn shrunk(rect: Rect, work: Rect, scale: f32) -> Rect {
    let about = |value: i32, centre: i32| {
        (f64::from(centre) + f64::from(value - centre) * f64::from(scale)).round() as i32
    };
    let (cx, cy) = (work.x + work.w / 2, work.y + work.h / 2);
    let (x, y) = (about(rect.x, cx), about(rect.y, cy));
    Rect::new(
        x,
        y,
        about(rect.right(), cx) - x,
        about(rect.bottom(), cy) - y,
    )
}

/// Where a window of a scratchpad covering `pad` is when it is put away: past
/// the edge it slides over, as far as the whole scratchpad needs to leave.
fn outside(rect: Rect, edge: Edge, pad: Rect, work: Rect) -> Pose {
    let mut pose = Pose::at(rect);
    match edge {
        Edge::Top => pose.rect.y -= pad.bottom() - work.y,
        Edge::Bottom => pose.rect.y += work.bottom() - pad.y,
        Edge::Left => pose.rect.x -= pad.right() - work.x,
        Edge::Right => pose.rect.x += work.right() - pad.x,
        Edge::Center => {
            pose.scale = 0.92;
            pose.opacity = 0.0;
        }
    }
    pose
}

/// The jobs of a swipe past the first or the last workspace (T52): what
/// `monitor` shows moves a whole screen, `sign` 1 downwards or to the right.
/// The swipe lets it go only a little of the way.
pub fn edge(
    model: &Model,
    monitor: MonitorId,
    sign: i32,
    visual: &dyn Fn(Hwnd) -> Option<Rect>,
) -> Vec<AnimJob> {
    let (Some(workspace), Some((event, motion))) =
        (model.displayed(monitor), event(model, "workspace_switch"))
    else {
        return Vec::new();
    };
    let area = model.monitors[monitor].rect;
    let work = model.monitors[monitor].work_area;
    let axis = event.axis.unwrap_or_default();
    model
        .own_windows(workspace)
        .filter_map(|id| {
            let hwnd = model.windows[id].hwnd;
            let (AnimationMode::Proxy, _) = mode(model, hwnd)? else {
                return None;
            };
            let from = Pose::at(visual(hwnd)?);
            let mut to = from;
            if axis == SwitchAxis::Horizontal {
                to.rect.x += sign * area.w;
            } else {
                to.rect.y += sign * area.h;
            }
            Some(AnimJob {
                hwnd,
                kind: Kind::SwitchOut,
                from,
                to,
                motion,
                direct: false,
                clip: Some(work),
                border: None,
                depth: None,
                desktop: None,
            })
        })
        .collect()
}

/// The job for the `close` command, if the window can be animated.
pub fn close(model: &Model, hwnd: Hwnd, visual: &dyn Fn(Hwnd) -> Option<Rect>) -> Option<AnimJob> {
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
        clip: None,
        border: None,
        depth: None,
        desktop: None,
    })
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
