//! Touchpad swipes (T52). Core alone holds the undecided state: the model
//! changes only when the fingers let go and the swipe goes through.

use std::time::Instant;

use wyndow_core::anim::AnimJob;
use wyndow_core::anim::plan::{self, Scene};
use wyndow_core::gesture::{Gesture, Swipe, finishes};
use wyndow_core::model::{Effect, Hwnd, MonitorId, WorkspaceId};
use wyndow_platform::touchpad::{self, windows_swipes_on};
use wyndow_platform::window;

use super::Core;
use crate::animator::Driver;
use crate::motion::visual;
use crate::overview;
use crate::trace;

pub(super) struct Swiping {
    monitor: MonitorId,
    drag: Drag,
}

enum Drag {
    /// Up and down, to another workspace.
    Workspace {
        /// Which sign of the finger's progress leads towards `target`.
        sign: f32,
        /// The config index of the workspace; `None` past an end.
        target: Option<usize>,
    },
    /// Left and right, along a strip.
    Scroll {
        workspace: WorkspaceId,
        /// The viewport's offset as the swipe began.
        start: i32,
        /// The offsets it takes freely.
        range: (i32, i32),
        /// A step of the fingers, in pixels: the width of the work area.
        width: i32,
        /// The offset's direction for a positive progress.
        towards: f32,
    },
    /// Four fingers: up opens the overview, down closes it.
    Overview {
        /// It was open: the swipe closes it.
        closing: bool,
        /// The overview follows the fingers.
        drawn: bool,
    },
}

impl Core {
    /// Tells the Input thread what to read, and warns if Windows would act on
    /// the same swipes. At the start and when the config loads.
    pub(super) fn sync_gestures(&mut self) {
        let config = self.model.config().clone();
        let tokens = &config.theme.gesture;
        let setup = config.gestures;
        let wanted = setup.any().then_some(touchpad::Settings {
            setup,
            lock: tokens.lock,
            step: tokens.step,
            speed_window: tokens.speed_window,
            lost: tokens.lost,
        });
        if wanted != self.gestures_sent {
            self.abort_swipe();
        }
        if wanted != self.gestures_sent
            && let Some(input) = &self.input
        {
            input.set_gestures(wanted.map(|settings| (settings, self.finger.clone())));
            self.gestures_sent = wanted;
        }
        let used = [setup.workspace, setup.scroll, setup.overview];
        let taken: Vec<&str> = [(3, "three"), (4, "four")]
            .into_iter()
            .filter(|(fingers, _)| used.contains(&Some(*fingers)) && windows_swipes_on(*fingers))
            .map(|(_, word)| word)
            .collect();
        if !taken.is_empty() {
            let text = format!(
                "Windows also acts on your swipes. In Settings, Bluetooth & devices, Touchpad, set \
                 the {}-finger swipes to Nothing.",
                taken.join("- and ")
            );
            log::warn!("{text}");
            self.show_toast(text, true);
        }
    }

    pub(super) fn swiped(&mut self, swipe: Swipe) {
        match swipe {
            Swipe::Begin { gesture, progress } => self.swipe_began(gesture, progress.signum()),
            Swipe::Move {
                progress,
                turned: true,
            } => {
                if let Some(Swiping {
                    monitor,
                    drag: Drag::Workspace { .. },
                }) = self.swiping
                {
                    self.swiping = None;
                    self.motion.abort_drive(&mut self.guard);
                    self.prepare_workspace(monitor, progress.signum(), Instant::now());
                }
            }
            Swipe::Move { .. } => {}
            Swipe::End { progress, speed } => self.swipe_ended(progress, speed),
            Swipe::Lost => match self.swiping.take().map(|swiping| swiping.drag) {
                Some(Drag::Overview {
                    closing,
                    drawn: true,
                }) => self.previews.let_go(closing, 0.0, false),
                Some(_) => {
                    self.motion
                        .spring_back(self.model.config(), 0.0, &mut self.guard);
                }
                None => {}
            },
        }
    }

    fn swipe_began(&mut self, gesture: Gesture, sign: f32) {
        trace::record(trace::Kind::SwipeBegin, 0);
        let began = Instant::now();
        if self.model.paused {
            return;
        }
        // Over the overview only its own swipe down does anything.
        let closing = self.overview;
        if closing.is_some() && (gesture != Gesture::Overview || sign < 0.0) {
            return;
        }
        if gesture == Gesture::Overview && closing.is_none() && sign > 0.0 {
            return;
        }
        self.abort_swipe();
        self.read_cursor();
        let Some(monitor) = closing.or_else(|| self.model.monitor_at(self.model.cursor)) else {
            return;
        };
        // Whatever still moves there, the last swipe's spring included.
        let windows: Vec<Hwnd> = self
            .model
            .windows
            .values()
            .filter(|w| {
                self.model
                    .workspaces
                    .get(w.workspace)
                    .is_some_and(|ws| ws.monitor == monitor)
            })
            .map(|w| w.hwnd)
            .collect();
        for hwnd in self.motion.finish_all(&windows, &mut self.guard) {
            window::close(hwnd);
        }
        match gesture {
            Gesture::Workspace => self.prepare_workspace(monitor, sign, began),
            Gesture::Scroll => self.prepare_scroll(monitor, began),
            Gesture::Overview => self.prepare_overview(monitor, closing.is_some()),
        }
    }

    fn prepare_overview(&mut self, monitor: MonitorId, closing: bool) {
        let config = self.model.config().clone();
        let wanted = match closing {
            true => self.shown_overview.clone(),
            false => overview::wanted(&self.model, monitor).map(|(wanted, _)| wanted),
        };
        let Some(wanted) = wanted else {
            return;
        };
        let drawn = self.motion.enabled(&config);
        self.swiping = Some(Swiping {
            monitor,
            drag: Drag::Overview { closing, drawn },
        });
        if drawn {
            let catch_up = config.theme.gesture.catch_up;
            self.previews
                .hand_overview(wanted, self.finger.clone(), catch_up);
        }
    }

    /// The fingers let go of the overview.
    fn overview_let_go(
        &mut self,
        monitor: MonitorId,
        closing: bool,
        drawn: bool,
        open: bool,
        speed: f64,
    ) {
        if drawn {
            // What Core knows of it follows what the thread that draws it does.
            self.previews.let_go(open, speed, false);
        }
        if open == closing {
            return;
        }
        self.overview = open.then_some(monitor);
        self.overview_held = false;
        self.close_after_drop = false;
        self.overview_drag = None;
        if drawn {
            let (wanted, board) = self
                .overview
                .and_then(|monitor| overview::wanted(&self.model, monitor))
                .unzip();
            self.shown_overview = wanted;
            self.overview_board = board;
        }
    }

    fn prepare_workspace(&mut self, monitor: MonitorId, sign: f32, began: Instant) {
        let config = self.model.config().clone();
        // Fingers up bring what comes next: the content goes with them.
        let forward = (sign < 0.0) == config.natural_swipes;
        let target = self.model.swipe_neighbour(monitor, forward);
        self.swiping = Some(Swiping {
            monitor,
            drag: Drag::Workspace { sign, target },
        });
        if !self.motion.enabled(&config) {
            return;
        }
        let jobs = match target {
            Some(index) => self.switch_jobs(monitor, index),
            None => plan::edge(&self.model, monitor, if forward { -1 } else { 1 }, &visual),
        };
        let (hi, give) = match target {
            Some(_) => (1.0, 0.0),
            None => (0.0, f64::from(config.theme.gesture.give)),
        };
        let by = Driver {
            finger: self.finger.clone(),
            scale: f64::from(sign),
            lo: 0.0,
            hi,
            give,
            catch_up: config.theme.gesture.catch_up,
            began,
        };
        self.drive(jobs, by, false);
    }

    /// Nothing on a workspace that does not scroll.
    fn prepare_scroll(&mut self, monitor: MonitorId, began: Instant) {
        let config = self.model.config().clone();
        let Some(found) = self.model.swipe_strip(monitor) else {
            return;
        };
        let width = self.model.monitors[monitor].work_area.w.max(1);
        // The content goes with the fingers: the viewport goes the other way.
        let towards: f32 = if config.natural_swipes { -1.0 } else { 1.0 };
        self.swiping = Some(Swiping {
            monitor,
            drag: Drag::Scroll {
                workspace: found.workspace,
                start: found.offset,
                range: found.range,
                width,
                towards,
            },
        });
        if !self.motion.enabled(&config) {
            return;
        }
        let way = |offset: i32| f64::from(offset - found.offset) / f64::from(width);
        let by = Driver {
            finger: self.finger.clone(),
            scale: f64::from(towards),
            lo: way(found.range.0),
            hi: way(found.range.1),
            give: f64::from(config.theme.gesture.give),
            catch_up: config.theme.gesture.catch_up,
            began,
        };
        let jobs = plan::strip(&self.model, &found.windows, width);
        self.drive(jobs, by, true);
    }

    fn drive(&mut self, jobs: Vec<AnimJob>, by: Driver, strip: bool) {
        let began = by.began;
        if !self
            .motion
            .drive(&self.model, jobs, by, strip, &mut self.guard)
        {
            return;
        }
        // Neither a preview nor a border belongs to a window that is on its way.
        self.sync_previews(None);
        self.sync_borders();
        log::debug!(
            "swipe prepared {:.1} ms after it began",
            began.elapsed().as_secs_f64() * 1000.0
        );
    }

    /// The jobs a switch to the workspace at `index` would have, planned on a
    /// copy of the model.
    fn switch_jobs(&self, monitor: MonitorId, index: usize) -> Vec<AnimJob> {
        let cloning = Instant::now();
        let mut after = self.model.clone();
        trace::record(
            trace::Kind::SwipeCloned,
            cloning.elapsed().as_micros() as u64,
        );
        after.swipe_to(monitor, index);
        let effects = after.commit();
        let motion = &self.motion;
        plan::plan(
            &Scene {
                model: &after,
                before: motion.shown(),
                opening: &|_| false,
                running: &|hwnd| motion.running_kind(hwnd),
                visual: &visual,
                desktop: window::desktop(),
            },
            &effects,
        )
    }

    fn swipe_ended(&mut self, progress: f32, speed: f32) {
        let Some(swiping) = self.swiping.take() else {
            return;
        };
        let config = self.model.config().clone();
        let tokens = &config.theme.gesture;
        match swiping.drag {
            Drag::Overview { closing, drawn } => {
                // Up, a negative progress, opens.
                let way = if closing { 1.0 } else { -1.0 };
                let through = finishes(progress, speed, tokens.commit, tokens.flick)
                    && progress.signum() == way;
                let open = through != closing;
                self.overview_let_go(swiping.monitor, closing, drawn, open, f64::from(-speed));
            }
            Drag::Workspace { sign, target } => {
                let along = f64::from(speed * sign);
                let through = finishes(progress, speed, tokens.commit, tokens.flick)
                    && progress.signum() == sign;
                match target {
                    Some(index) if through => {
                        let drawn = self.motion.release_forward(along);
                        self.model.swipe_to(swiping.monitor, index);
                        // Nothing followed the fingers: the change is instant.
                        self.instant |= !drawn;
                        self.apply();
                        self.motion.settle_forward(&config, 1.0, &mut self.guard);
                    }
                    _ => self.motion.spring_back(&config, along, &mut self.guard),
                }
            }
            Drag::Scroll {
                workspace,
                start,
                range,
                width,
                towards,
            } => {
                let along = speed * towards;
                let released = ((progress * towards * width as f32).round() as i32 + start)
                    .clamp(range.0, range.1);
                let flicked = (speed.abs() >= tokens.flick).then_some(along.signum() as i32);
                let landing = self
                    .model
                    .swipe_landing(workspace, start, released, flicked);
                let Some(landing) = landing else {
                    return self
                        .motion
                        .spring_back(&config, f64::from(along), &mut self.guard);
                };
                let drawn = self.motion.release_forward(f64::from(along));
                self.model.swipe_scroll_to(landing);
                self.instant |= !drawn;
                self.apply();
                // Where the commit left it: `center_focused` has the last word.
                let landed = self
                    .model
                    .swipe_strip(swiping.monitor)
                    .map_or(landing.offset, |found| found.offset);
                let to = f64::from(landed - start) / f64::from(width);
                self.motion.settle_forward(&config, to, &mut self.guard);
            }
        }
    }

    /// Drops a swipe under way, as if it had not happened.
    pub(super) fn abort_swipe(&mut self) {
        match self.swiping.take().map(|swiping| swiping.drag) {
            Some(Drag::Overview {
                closing,
                drawn: true,
            }) => self.previews.let_go(closing, 0.0, true),
            Some(_) => self.motion.abort_drive(&mut self.guard),
            None => {}
        }
    }

    /// Whether a commit changes what the swiping monitor shows.
    pub(super) fn disturbs_swipe(&self, effects: &[Effect]) -> bool {
        let Some(swiping) = &self.swiping else {
            return false;
        };
        effects.iter().any(|effect| {
            let hwnd = match *effect {
                Effect::Place(hwnd, _)
                | Effect::Cloak(hwnd)
                | Effect::Uncloak(hwnd)
                | Effect::SetOnTop(hwnd, _) => hwnd,
                _ => return false,
            };
            self.model
                .window_by_hwnd(hwnd)
                .and_then(|id| self.model.workspaces.get(self.model.windows[id].workspace))
                .is_some_and(|ws| ws.monitor == swiping.monitor)
        })
    }

    /// `debug-swipe <fingers> <dx> <dy> <frames>` puts made-up frames in, and
    /// `debug-lift` lifts the fingers. A last word `lift` lifts them in the same
    /// command. Debug and `bench` builds only.
    #[cfg(any(debug_assertions, feature = "bench"))]
    pub(super) fn debug_swipe(&mut self, text: &str) -> Option<bool> {
        use wyndow_core::gesture::{Contact, Frame};
        let input = self.input.as_ref()?;
        let mut words = text.split(' ');
        match words.next()? {
            "debug-lift" => {
                self.debug_scan += 80;
                input.inject_frame(Frame::new(self.debug_scan & 0xFFFF));
                Some(true)
            }
            "debug-swipe" => {
                let words: Vec<&str> = words.collect();
                let lift = words.last() == Some(&"lift");
                let numbers: Vec<i32> = words.iter().filter_map(|w| w.parse().ok()).collect();
                let &[fingers, dx, dy, frames] = numbers.as_slice() else {
                    return Some(false);
                };
                for step in 0..=frames {
                    self.debug_scan += 80;
                    let mut frame = Frame::new(self.debug_scan & 0xFFFF);
                    for finger in 0..fingers {
                        frame.push(Contact {
                            id: finger as u32,
                            x: 400 + finger * 100 + dx * step,
                            y: 400 + dy * step,
                            tip: true,
                            confidence: true,
                        });
                    }
                    input.inject_frame(frame);
                }
                if lift {
                    self.debug_scan += 80;
                    input.inject_frame(Frame::new(self.debug_scan & 0xFFFF));
                }
                Some(true)
            }
            _ => None,
        }
    }
}
