//! What Core does around an animation: it hides and places the real windows at
//! its start and shows them at its end.

use std::collections::{HashMap, HashSet};

use wyndow_core::anim::plan::{self, Scene, Shown};
use wyndow_core::anim::{AnimJob, Kind, Motion};
use wyndow_core::config::Config;
use wyndow_core::geom::Rect;
use wyndow_core::model::{Effect, Hwnd, Model, WindowState};
use wyndow_platform::restore::Guard;
use wyndow_platform::{composition, window};

use crate::animator::{Animator, Done, Driver, Rgb, Settings};
use crate::borders;

/// A window `close` was asked of that is still there after this long has
/// declined, or is asking something: show it again.
const CLOSE_GRACE_MS: u64 = 500;

#[derive(Clone, Copy)]
struct Running {
    generation: u64,
    kind: Kind,
    direct: bool,
}

impl Running {
    /// The real window is hidden by the job and must be shown after it.
    fn hides(self) -> bool {
        !self.direct && !matches!(self.kind, Kind::SwitchOut | Kind::Stay)
    }
}

/// What the end of a job leaves for Core to do.
pub enum Ended {
    Nothing,
    /// Ask the window to close.
    Close,
    /// A direct move: place the window for good.
    Place,
}

/// The jobs a swipe is moving (T52), and what is to become of them.
#[derive(Default)]
struct Driven {
    jobs: Vec<AnimJob>,
    /// Let go towards the end, with this speed: the next commit uses the jobs
    /// instead of planning, and its `go` starts the spring.
    release: Option<f64>,
    /// A strip's windows: which are in view once it lands is not known before.
    strip: bool,
}

pub struct Motions {
    animator: Option<Animator>,
    driven: Option<Driven>,
    running: HashMap<Hwnd, Running>,
    /// Windows asked to close while hidden, and when to give up on them.
    closing: HashMap<Hwnd, u64>,
    /// Settled newcomers not shown yet.
    opening: HashSet<Hwnd>,
    /// What each monitor showed after the last commit.
    before: Vec<Shown>,
    /// Windows' "Animation effects".
    system_enabled: bool,
    generation: u64,
    /// The desktop's proxy on its way, and its generation.
    desktop: Option<(Hwnd, u64)>,
}

fn settings(config: &Config) -> Settings {
    Settings {
        release: config.perf.device_idle_release,
        keep_warm: config.perf.keep_device_warm,
        rest_px: config.theme.spring_rest_px,
    }
}

/// The rect a proxy starts from; `None` for windows not to be animated.
pub(crate) fn visual(hwnd: Hwnd) -> Option<Rect> {
    if window::is_maximized(hwnd) || window::is_minimized(hwnd) || window::is_hung(hwnd) {
        return None;
    }
    window::frame_bounds(hwnd).map(|frame| frame.visual)
}

fn areas(model: &Model) -> Vec<Rect> {
    model
        .monitor_order
        .iter()
        .map(|id| model.monitors[*id].work_area)
        .collect()
}

impl Motions {
    pub fn new() -> Motions {
        Motions {
            animator: None,
            driven: None,
            running: HashMap::new(),
            closing: HashMap::new(),
            opening: HashSet::new(),
            before: Vec::new(),
            system_enabled: composition::system_animations_enabled(),
            generation: 0,
            desktop: None,
        }
    }

    pub fn attach(&mut self, animator: Animator) {
        self.animator = Some(animator);
    }

    /// On `WM_SETTINGCHANGE`.
    pub fn read_system_setting(&mut self) {
        self.system_enabled = composition::system_animations_enabled();
    }

    pub fn enabled(&self, config: &Config) -> bool {
        config.animations_enabled.unwrap_or(self.system_enabled)
    }

    /// The window is a settled newcomer, about to be shown.
    pub fn open(&mut self, hwnd: Hwnd) {
        self.opening.insert(hwnd);
    }

    /// Hidden or moved by a job: its own reports are not the user's.
    pub fn is_running(&self, hwnd: Hwnd) -> bool {
        self.running.contains_key(&hwnd)
    }

    pub fn is_gliding(&self, hwnd: Hwnd) -> bool {
        self.running.get(&hwnd).is_some_and(|job| job.direct)
    }

    pub fn is_closing(&self, hwnd: Hwnd) -> bool {
        self.closing.contains_key(&hwnd)
            || self
                .running
                .get(&hwnd)
                .is_some_and(|job| job.kind == Kind::Close)
    }

    /// Starts the jobs of a commit: shows the proxies, then hides the windows
    /// they stand for. The effects are applied next, then [`Motions::go`].
    /// Returns the jobs that started.
    pub fn start(
        &mut self,
        model: &Model,
        effects: &[Effect],
        animate: bool,
        guard: &mut Guard,
    ) -> Vec<AnimJob> {
        let before = std::mem::replace(&mut self.before, plan::shown(model));
        if self
            .driven
            .as_ref()
            .is_some_and(|driven| driven.release.is_some())
        {
            return self.commit_driven(model, effects, guard);
        }
        let jobs = if animate && self.enabled(model.config()) {
            let running = &self.running;
            let closing = &self.closing;
            let opening = &self.opening;
            plan::plan(
                &Scene {
                    model,
                    before: &before,
                    opening: &|hwnd| opening.contains(&hwnd),
                    running: &|hwnd| {
                        if closing.contains_key(&hwnd) {
                            return Some(Kind::Close);
                        }
                        running.get(&hwnd).map(|job| job.kind)
                    },
                    visual: &visual,
                    desktop: window::desktop(),
                },
                effects,
            )
        } else {
            Vec::new()
        };
        // A newcomer shown by these effects has had its chance.
        for effect in effects {
            if let Effect::Uncloak(hwnd) = effect {
                self.opening.remove(hwnd);
            }
        }
        self.launch(model, jobs, guard)
    }

    fn launch(&mut self, model: &Model, mut jobs: Vec<AnimJob>, guard: &mut Guard) -> Vec<AnimJob> {
        if jobs.is_empty() {
            return jobs;
        }
        if self.animator.is_none() {
            return Vec::new();
        }
        self.order(model, &mut jobs);
        // A window that is to stand still ends what it was doing, so that its
        // proxy is made anew, on top.
        for job in jobs.iter().filter(|job| job.kind == Kind::Stay) {
            // Never one that is closing: none is planned for it.
            let _ = self.finish(job.hwnd, guard);
        }
        let Some(animator) = &mut self.animator else {
            return Vec::new();
        };
        let numbered: Vec<(AnimJob, u64)> = jobs
            .iter()
            .map(|job| {
                self.generation += 1;
                let mut job = *job;
                job.border = borders::of(model, job.hwnd);
                (job, self.generation)
            })
            .collect();
        // A desktop proxy still on its way is not carried on from where it is.
        if let Some((hwnd, _)) = self.desktop.take() {
            animator.cancel(hwnd);
        }
        if !animator.begin(numbered.clone(), areas(model), settings(model.config())) {
            return Vec::new();
        }
        jobs.clear();
        for (job, generation) in numbered {
            // The desktop is never hidden or placed: only its proxy is kept
            // track of.
            if job.desktop.is_some() {
                self.desktop = Some((job.hwnd, generation));
                jobs.push(job);
                continue;
            }
            let was = self.running.get(&job.hwnd).copied();
            let hidden = was.is_some_and(|was| !was.direct);
            let started = match job.kind {
                // Hidden for good, as without animations.
                Kind::SwitchOut => {
                    guard.cloak(job.hwnd);
                    true
                }
                // Hidden already, with its workspace.
                Kind::SwitchIn => true,
                // Never hidden.
                Kind::Stay => true,
                _ if job.direct || hidden => true,
                _ => guard.cloak_for_animation(job.hwnd),
            };
            if !started {
                animator.cancel(job.hwnd);
                self.running.remove(&job.hwnd);
                continue;
            }
            self.running.insert(
                job.hwnd,
                Running {
                    generation,
                    kind: job.kind,
                    direct: job.direct,
                },
            );
            jobs.push(job);
        }
        jobs
    }

    /// The real windows are where they belong: let the proxies move.
    pub fn go(&mut self) {
        if let Some(animator) = &mut self.animator {
            animator.go();
        }
    }

    /// What the monitors showed after the last commit.
    pub fn shown(&self) -> &[Shown] {
        &self.before
    }

    pub fn running_kind(&self, hwnd: Hwnd) -> Option<Kind> {
        if self.closing.contains_key(&hwnd) {
            return Some(Kind::Close);
        }
        self.running.get(&hwnd).map(|job| job.kind)
    }

    /// Ends every animation among `windows` at once, as a swipe begins over
    /// their monitor: quick repeated swipes are normal use.
    pub fn finish_all(&mut self, windows: &[Hwnd], guard: &mut Guard) -> Vec<Hwnd> {
        if let Some((hwnd, _)) = self.desktop.take()
            && let Some(animator) = &mut self.animator
        {
            animator.cancel(hwnd);
        }
        // Those that were on their way to closing are still to be asked.
        windows
            .iter()
            .copied()
            .filter(|hwnd| self.finish(*hwnd, guard))
            .collect()
    }

    /// Puts proxies over the windows of a swipe's jobs, to go where the fingers
    /// do. The windows being left are hidden; nothing is placed. False if
    /// nothing is driven.
    pub fn drive(
        &mut self,
        model: &Model,
        mut jobs: Vec<AnimJob>,
        by: Driver,
        strip: bool,
        guard: &mut Guard,
    ) -> bool {
        jobs.retain(|job| {
            !job.direct && matches!(job.kind, Kind::SwitchIn | Kind::SwitchOut | Kind::Stay)
        });
        self.order(model, &mut jobs);
        let Some(animator) = &mut self.animator else {
            return false;
        };
        let numbered: Vec<(AnimJob, u64)> = jobs
            .iter()
            .map(|job| {
                self.generation += 1;
                let mut job = *job;
                job.border = borders::of(model, job.hwnd);
                (job, self.generation)
            })
            .collect();
        if numbered.is_empty()
            || !animator.drive(numbered.clone(), areas(model), settings(model.config()), by)
        {
            return false;
        }
        let mut driven = Driven {
            strip,
            ..Driven::default()
        };
        for (job, generation) in numbered {
            if job.desktop.is_some() {
                self.desktop = Some((job.hwnd, generation));
            } else {
                // Reversibly hidden, so that a swipe let go can show it again,
                // and recorded, so that a crash does.
                if job.kind == Kind::SwitchOut && !guard.cloak_for_animation(job.hwnd) {
                    animator.cancel(job.hwnd);
                    continue;
                }
                self.running.insert(
                    job.hwnd,
                    Running {
                        generation,
                        kind: job.kind,
                        direct: false,
                    },
                );
            }
            driven.jobs.push(job);
        }
        let any = !driven.jobs.is_empty();
        self.driven = any.then_some(driven);
        any
    }

    /// The swipe goes through: the next commit switches the workspaces and then
    /// lets the proxies go on to their ends. False if nothing was driven.
    pub fn release_forward(&mut self, speed: f64) -> bool {
        match &mut self.driven {
            Some(driven) => {
                driven.release = Some(speed);
                true
            }
            None => false,
        }
    }

    fn commit_driven(
        &mut self,
        model: &Model,
        effects: &[Effect],
        guard: &mut Guard,
    ) -> Vec<AnimJob> {
        let Some(driven) = &mut self.driven else {
            return Vec::new();
        };
        for effect in effects {
            if let Effect::Uncloak(hwnd) = effect {
                self.opening.remove(hwnd);
            }
        }
        for job in driven.jobs.iter_mut().filter(|job| job.desktop.is_none()) {
            if driven.strip {
                let hidden = model
                    .window_by_hwnd(job.hwnd)
                    .is_none_or(|id| model.is_cloaked(id));
                job.kind = if hidden {
                    Kind::SwitchOut
                } else {
                    Kind::SwitchIn
                };
                if let Some(running) = self.running.get_mut(&job.hwnd) {
                    running.kind = job.kind;
                }
            }
            // Left for good now, as a switch leaves them: off the taskbar too.
            if job.kind == Kind::SwitchOut {
                guard.cloak(job.hwnd);
            }
        }
        driven.jobs.clone()
    }

    /// Starts the spring of a swipe that goes through. Call after its commit.
    /// With `gesture_settle` off the jobs end at once, at their ends. `to` is
    /// how far of the jobs' way they land.
    pub fn settle_forward(&mut self, config: &Config, to: f64, guard: &mut Guard) {
        let Some(speed) = self.driven.as_ref().and_then(|driven| driven.release) else {
            return;
        };
        let Some(driven) = self.driven.take() else {
            return;
        };
        match config.theme.event("gesture_settle").and_then(Motion::of) {
            Some(motion) => {
                if let Some(animator) = &mut self.animator {
                    animator.settle(to, speed, motion);
                }
            }
            None => self.end_driven(&driven, guard),
        }
    }

    /// The swipe springs back: what was to leave comes back and is shown, what
    /// was to arrive stays hidden.
    pub fn spring_back(&mut self, config: &Config, speed: f64, guard: &mut Guard) {
        let Some(motion) = config.theme.event("gesture_settle").and_then(Motion::of) else {
            return self.abort_drive(guard);
        };
        let Some(driven) = self.driven.take() else {
            return;
        };
        self.turn_back(&driven);
        if let Some(animator) = &mut self.animator {
            animator.settle(0.0, speed, motion);
        }
    }

    /// Drops a swipe at once, showing what it had hidden.
    pub fn abort_drive(&mut self, guard: &mut Guard) {
        let Some(driven) = self.driven.take() else {
            return;
        };
        self.turn_back(&driven);
        self.end_driven(&driven, guard);
    }

    /// Ends the driven jobs at once, as their kinds now say.
    fn end_driven(&mut self, driven: &Driven, guard: &mut Guard) {
        let windows: Vec<Hwnd> = driven.jobs.iter().map(|job| job.hwnd).collect();
        // Driven windows are never on their way to closing.
        let _ = self.finish_all(&windows, guard);
        if let Some(animator) = &mut self.animator {
            animator.end_drive();
        }
    }

    /// Swaps what the ends of the driven jobs mean.
    fn turn_back(&mut self, driven: &Driven) {
        for job in &driven.jobs {
            if job.desktop.is_some() {
                continue;
            }
            if let Some(running) = self.running.get_mut(&job.hwnd) {
                running.kind = match running.kind {
                    Kind::SwitchOut => Kind::SwitchIn,
                    Kind::SwitchIn => Kind::SwitchOut,
                    other => other,
                };
            }
        }
    }

    /// Later proxies draw on top: floating windows stay above tiled ones, and a
    /// sticky one that stands still above all that move.
    fn order(&self, model: &Model, jobs: &mut [AnimJob]) {
        jobs.sort_by_key(|job| {
            let floating = model
                .window_by_hwnd(job.hwnd)
                .is_some_and(|id| matches!(model.windows[id].state, WindowState::Floating { .. }));
            (job.kind == Kind::Stay, floating)
        });
    }

    /// The `close` command. False if the window should just be asked now.
    pub fn close(&mut self, model: &Model, hwnd: Hwnd, guard: &mut Guard) -> bool {
        if self.is_closing(hwnd) {
            return false;
        }
        if !self.enabled(model.config()) {
            return false;
        }
        let Some(job) = plan::close(model, hwnd, &visual) else {
            return false;
        };
        let started = !self.launch(model, vec![job], guard).is_empty();
        if started {
            self.go();
        }
        started
    }

    /// Drops a window's job without showing it: it is about to be hidden.
    /// True if it was on its way to closing and is still to be asked.
    #[must_use]
    pub fn drop_job(&mut self, hwnd: Hwnd) -> bool {
        self.closing.remove(&hwnd);
        let Some(job) = self.running.remove(&hwnd) else {
            return false;
        };
        if let Some(animator) = &mut self.animator {
            animator.cancel(hwnd);
        }
        job.kind == Kind::Close
    }

    /// Ends a window's job at once, showing the window. True as for
    /// [`Motions::drop_job`].
    #[must_use]
    pub fn finish(&mut self, hwnd: Hwnd, guard: &mut Guard) -> bool {
        let Some(job) = self.running.remove(&hwnd) else {
            return false;
        };
        if job.hides() {
            guard.uncloak(hwnd);
        }
        if let Some(animator) = &mut self.animator {
            animator.cancel(hwnd);
        }
        job.kind == Kind::Close
    }

    /// The window is going: nothing of it is kept.
    pub fn forget(&mut self, hwnd: Hwnd) {
        self.opening.remove(&hwnd);
        // Gone: there is nothing left to ask.
        let _ = self.drop_job(hwnd);
        if let Some(animator) = &mut self.animator {
            animator.cancel_fade(hwnd);
        }
    }

    /// Whether the job `done` reports leaves its window hidden.
    pub fn ends_hidden(&self, done: Done) -> bool {
        self.running
            .get(&done.hwnd)
            .is_some_and(|job| job.generation == done.generation && job.kind == Kind::SwitchOut)
    }

    /// A job ran to its end.
    pub fn done(&mut self, done: Done, now: u64, guard: &mut Guard) -> Ended {
        if self.desktop == Some((done.hwnd, done.generation)) {
            self.desktop = None;
            if let Some(animator) = &mut self.animator {
                animator.release(done.hwnd, done.generation);
            }
            return Ended::Nothing;
        }
        let Some(job) = self.running.get(&done.hwnd).copied() else {
            return Ended::Nothing;
        };
        // An older job, since retargeted.
        if job.generation != done.generation {
            return Ended::Nothing;
        }
        self.running.remove(&done.hwnd);
        // Show the window before its proxy goes, so nothing blinks.
        if job.hides() && job.kind.ends_shown() {
            guard.uncloak(done.hwnd);
        }
        if let Some(animator) = &mut self.animator {
            animator.release(done.hwnd, done.generation);
        }
        if job.direct {
            Ended::Place
        } else if job.kind == Kind::Close {
            self.closing.insert(done.hwnd, now + CLOSE_GRACE_MS);
            Ended::Close
        } else {
            Ended::Nothing
        }
    }

    /// Shows a window that was asked to close and has not.
    pub fn reopen(&mut self, hwnd: Hwnd, guard: &mut Guard) {
        if self.closing.remove(&hwnd).is_some() {
            guard.uncloak(hwnd);
        }
    }

    pub fn next_deadline(&self) -> Option<u64> {
        self.closing.values().copied().min()
    }

    /// Shows the windows whose time to close is up.
    pub fn expire(&mut self, now: u64, guard: &mut Guard) {
        let due: Vec<Hwnd> = self
            .closing
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(hwnd, _)| *hwnd)
            .collect();
        for hwnd in due {
            self.reopen(hwnd, guard);
        }
    }

    /// Fades a border from one colour to another. False if it must be set at
    /// once instead.
    pub fn fade(&mut self, config: &Config, hwnd: Hwnd, from: Rgb, to: Rgb) -> bool {
        if !self.enabled(config) {
            return false;
        }
        let motion = config.theme.event("focus_border").and_then(Motion::of);
        let (Some(motion), Some(animator)) = (motion, &mut self.animator) else {
            return false;
        };
        animator.fade(hwnd, from, to, motion, settings(config))
    }

    /// Fades the backdrop behind a scratchpad along `scratchpad_in` or
    /// `scratchpad_out`. The generation its end is reported with, or `None` if
    /// it must be set at once instead.
    pub fn dim(
        &mut self,
        config: &Config,
        window: Hwnd,
        from: u8,
        to: u8,
        event: &str,
    ) -> Option<u64> {
        if !self.enabled(config) {
            return None;
        }
        let motion = config.theme.event(event).and_then(Motion::of)?;
        let animator = self.animator.as_mut()?;
        self.generation += 1;
        animator
            .dim(
                window,
                (from, to),
                motion,
                self.generation,
                settings(config),
            )
            .then_some(self.generation)
    }

    pub fn cancel_fade(&mut self, hwnd: Hwnd) {
        if let Some(animator) = &mut self.animator {
            animator.cancel_fade(hwnd);
        }
    }

    /// Before exiting: the proxies go; the guard shows the windows.
    pub fn shut_down(&mut self) {
        if let Some(animator) = &mut self.animator {
            animator.quit();
        }
        self.driven = None;
        self.running.clear();
        self.closing.clear();
    }
}
