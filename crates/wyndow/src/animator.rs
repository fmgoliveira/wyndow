//! The Animator thread (T23): moves proxies on the compositor's clock. It
//! exists from the first job until `perf.device_idle_release` after the last.
//!
//! It never cloaks or places a window for good: Core does, and so stays the
//! only owner of the restore record. Each request is answered once it is done,
//! which takes microseconds.

use crate::trace;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded};
use wyndow_core::anim::{AnimJob, Kind, Motion, Pose, Timeline};
use wyndow_core::geom::Rect;
use wyndow_core::model::Hwnd;
use wyndow_platform::composition::{self, Waker};
use wyndow_platform::hooks::Filter;
use wyndow_platform::overlay::{Bars, Overlay, Shade};
use wyndow_platform::thumbnail::Thumbnail;
use wyndow_platform::touchpad::Finger;
use wyndow_platform::{dwm, place, preview, window};

/// `set-animation direct` moves a real window at most this often.
const DIRECT_FRAME: f64 = 1.0 / 60.0;

/// A thread that does not answer for this long is given up on.
const ANSWER: Duration = Duration::from_millis(500);

/// `perf.*` and `spring.rest_px`.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub release: Duration,
    pub keep_warm: bool,
    pub rest_px: f32,
}

pub type Rgb = (u8, u8, u8);

#[derive(Clone)]
enum Request {
    /// Shows the proxies where the windows are, without moving them yet.
    Begin {
        jobs: Vec<(AnimJob, u64)>,
        /// The work area of every monitor.
        areas: Vec<Rect>,
        settings: Settings,
    },
    /// The real windows are hidden and placed: move.
    Go,
    /// As `Begin`, but the proxies go where the fingers are until `Settle`
    /// (T52).
    Drive {
        jobs: Vec<(AnimJob, u64)>,
        areas: Vec<Rect>,
        settings: Settings,
        by: Driver,
    },
    /// The fingers let go: a spring to the end (1) or back to the start (0),
    /// from where the proxies are and with the fingers' speed, in steps a
    /// second.
    Settle {
        to: f64,
        speed: f64,
        motion: Motion,
    },
    /// Drops what was being driven along with its proxies' shade.
    EndDrive,
    /// Drops a window's proxy and fade.
    Cancel(Hwnd),
    /// Drops the proxy of a finished job, the real window being back.
    Release(Hwnd, u64),
    Fade {
        hwnd: Hwnd,
        from: Rgb,
        to: Rgb,
        motion: Motion,
        settings: Settings,
    },
    CancelFade(Hwnd),
    /// Fades the opacity of a window of ours, and reports when it is there.
    Dim {
        window: Hwnd,
        from: u8,
        to: u8,
        motion: Motion,
        generation: u64,
        settings: Settings,
    },
    Quit,
}

/// How far a swipe has come, read at every frame.
#[derive(Clone)]
pub struct Driver {
    pub finger: Finger,
    /// The share of the jobs' way that one step of the fingers is; negative if
    /// they lead towards the jobs' ends the other way.
    pub scale: f64,
    /// The stretch of the way the content follows freely.
    pub lo: f64,
    pub hi: f64,
    /// The most it goes beyond either end of that stretch.
    pub give: f64,
    /// Time constant with which late content reaches the fingers.
    pub catch_up: Duration,
    /// When the swipe began, for the log.
    pub began: Instant,
}

impl Driver {
    /// How much of the way the fingers ask for.
    fn wanted(&self) -> f64 {
        let at = f64::from(self.finger.get()) * self.scale;
        let past = |over: f64| self.give * (1.0 - (-over).exp());
        if at > self.hi {
            self.hi + past(at - self.hi)
        } else if at < self.lo {
            self.lo - past(self.lo - at)
        } else {
            at
        }
    }
}

/// The content on its way to the fingers.
struct Driving {
    by: Driver,
    /// How much of the way it has come.
    shown: f64,
    caught: bool,
    drawn: bool,
}

impl Driving {
    fn step(&mut self, period: f64) -> f64 {
        let wanted = self.by.wanted();
        let tau = self.by.catch_up.as_secs_f64();
        if !self.caught && tau > 0.0 {
            self.shown += (wanted - self.shown) * (1.0 - (-period / tau).exp());
            self.caught = (wanted - self.shown).abs() < 0.005;
        } else {
            self.caught = true;
        }
        if self.caught {
            self.shown = wanted;
        }
        if !std::mem::replace(&mut self.drawn, true) {
            trace::record(trace::Kind::SwipeDrawn, 0);
            log::debug!(
                "first driven frame {:.1} ms after the swipe began",
                self.by.began.elapsed().as_secs_f64() * 1000.0
            );
        }
        self.shown
    }
}

fn between<const N: usize>(from: [f64; N], to: [f64; N], part: f64) -> [f64; N] {
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * part)
}

/// A job ran to its end; its proxy stays until released.
#[derive(Clone, Copy, Debug)]
pub struct Done {
    pub hwnd: Hwnd,
    pub generation: u64,
}

/// False when Core's queue is full; asked again next frame.
pub type Report = Arc<dyn Fn(Done) -> bool + Send + Sync>;

struct Link {
    requests: Sender<Request>,
    answers: Receiver<()>,
    waker: Arc<Waker>,
    thread: JoinHandle<()>,
}

/// Core's end.
pub struct Animator {
    report: Report,
    filter: Filter,
    link: Option<Link>,
}

impl Animator {
    pub fn new(report: Report, filter: Filter) -> Animator {
        Animator {
            report,
            filter,
            link: None,
        }
    }

    fn spawn(&self) -> Option<Link> {
        let waker = match Waker::new() {
            Ok(waker) => Arc::new(waker),
            Err(error) => {
                log::error!("no animator: {error}");
                return None;
            }
        };
        let (requests, inbox) = bounded(64);
        let (answer, answers) = bounded(64);
        let (report, filter, theirs) = (self.report.clone(), self.filter.clone(), waker.clone());
        let thread = std::thread::Builder::new()
            .name("animator".into())
            .spawn(move || run(&inbox, &answer, &theirs, &report, &filter));
        match thread {
            Ok(thread) => Some(Link {
                requests,
                answers,
                waker,
                thread,
            }),
            Err(error) => {
                log::error!("no animator thread: {error}");
                None
            }
        }
    }

    /// Sends a request and waits until it is carried out. `start` spawns the
    /// thread if it is not running; otherwise there is nothing to tell.
    fn call(&mut self, request: Request, start: bool) -> bool {
        // Twice: the thread may be leaving as we ask.
        for _ in 0..2 {
            if self
                .link
                .as_ref()
                .is_none_or(|link| link.thread.is_finished())
            {
                self.link = None;
                if !start {
                    return true;
                }
                self.link = self.spawn();
            }
            let Some(link) = &self.link else { return false };
            if link.requests.send(request.clone()).is_ok() {
                link.waker.wake();
                match link.answers.recv_timeout(ANSWER) {
                    Ok(()) => return true,
                    Err(RecvTimeoutError::Timeout) => {
                        log::error!("the animator does not answer");
                        return false;
                    }
                    // It left with the request unread.
                    Err(RecvTimeoutError::Disconnected) => {}
                }
            }
            self.link = None;
        }
        false
    }

    /// False if no proxy could be shown: then nothing must be hidden.
    pub fn begin(
        &mut self,
        jobs: Vec<(AnimJob, u64)>,
        areas: Vec<Rect>,
        settings: Settings,
    ) -> bool {
        self.call(
            Request::Begin {
                jobs,
                areas,
                settings,
            },
            true,
        )
    }

    pub fn go(&mut self) {
        self.call(Request::Go, false);
    }

    pub fn cancel(&mut self, hwnd: Hwnd) {
        self.call(Request::Cancel(hwnd), false);
    }

    /// As [`Animator::begin`], for jobs the fingers move.
    pub fn drive(
        &mut self,
        jobs: Vec<(AnimJob, u64)>,
        areas: Vec<Rect>,
        settings: Settings,
        by: Driver,
    ) -> bool {
        self.call(
            Request::Drive {
                jobs,
                areas,
                settings,
                by,
            },
            true,
        )
    }

    pub fn settle(&mut self, to: f64, speed: f64, motion: Motion) {
        self.call(Request::Settle { to, speed, motion }, false);
    }

    pub fn end_drive(&mut self) {
        self.call(Request::EndDrive, false);
    }

    pub fn release(&mut self, hwnd: Hwnd, generation: u64) {
        self.call(Request::Release(hwnd, generation), false);
    }

    /// Fades a window's border. False if it could not: set it at once.
    pub fn fade(
        &mut self,
        hwnd: Hwnd,
        from: Rgb,
        to: Rgb,
        motion: Motion,
        settings: Settings,
    ) -> bool {
        self.call(
            Request::Fade {
                hwnd,
                from,
                to,
                motion,
                settings,
            },
            true,
        )
    }

    /// Stops a fade, before the border is set some other way.
    pub fn cancel_fade(&mut self, hwnd: Hwnd) {
        self.call(Request::CancelFade(hwnd), false);
    }

    /// False if it could not be faded: set it at once.
    pub fn dim(
        &mut self,
        window: Hwnd,
        (from, to): (u8, u8),
        motion: Motion,
        generation: u64,
        settings: Settings,
    ) -> bool {
        self.call(
            Request::Dim {
                window,
                from,
                to,
                motion,
                generation,
                settings,
            },
            true,
        )
    }

    pub fn quit(&mut self) {
        self.call(Request::Quit, false);
        if let Some(link) = self.link.take() {
            let _ = link.thread.join();
        }
    }
}

struct Track {
    hwnd: Hwnd,
    generation: u64,
    direct: bool,
    timeline: Timeline<6>,
    /// One per overlay the window crosses, by overlay index.
    proxies: Vec<(usize, Thumbnail)>,
    /// A thick border's colour and width, and its sides while moving.
    border: Option<((u8, u8, u8), i32)>,
    bars: Option<Bars>,
    /// The desktop's proxy stands for this part of the screen.
    desktop: Option<Rect>,
    /// Its proxies are under the shade.
    behind: bool,
    /// Does not move, and is done when the last moving one is.
    still: bool,
    /// Not started yet.
    held: bool,
    /// Its ends, while the fingers move it.
    driven: Option<([f64; 6], [f64; 6])>,
    /// A new target, taken up at the next `Go`.
    next: Option<([f64; 6], Motion)>,
    reported: bool,
    moved_at: f64,
}

impl Track {
    fn running(&self) -> bool {
        !self.held && !self.reported
    }
}

struct Fade {
    hwnd: Hwnd,
    timeline: Timeline<3>,
}

/// The darkening between the two workspaces of a `depth` switch.
struct Shading {
    /// One per monitor switching.
    windows: Vec<Shade>,
    /// How far the switch is, 0 to [`WHOLE`].
    timeline: Timeline<1>,
    strength: f32,
    held: bool,
}

/// The switch's progress in units a spring's rest threshold suits.
const WHOLE: f64 = 1000.0;

/// Dark for most of the way, and gone at both ends.
fn shading(progress: f64, strength: f32) -> u8 {
    let from_middle = (2.0 * progress.clamp(0.0, 1.0) - 1.0).powi(4);
    ((1.0 - from_middle) * f64::from(strength) * 255.0).round() as u8
}

struct Dim {
    window: Hwnd,
    /// The opacity, as the first value.
    timeline: Timeline<1>,
    generation: u64,
}

fn color([r, g, b]: [f64; 3]) -> Rgb {
    let channel = |value: f64| value.round().clamp(0.0, 255.0) as u8;
    (channel(r), channel(g), channel(b))
}

fn values((r, g, b): Rgb) -> [f64; 3] {
    [f64::from(r), f64::from(g), f64::from(b)]
}

fn intersection(a: Rect, b: Rect) -> Option<Rect> {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    let (w, h) = (a.right().min(b.right()) - x, a.bottom().min(b.bottom()) - y);
    (w > 0 && h > 0).then_some(Rect::new(x, y, w, h))
}

/// The part of `source` that belongs to `part` of `whole`.
fn crop(source: Rect, whole: Rect, part: Rect) -> Rect {
    let scale = |value: i32, from: i32, to: i32| {
        (i64::from(value) * i64::from(to) / i64::from(from.max(1))) as i32
    };
    Rect::new(
        source.x + scale(part.x - whole.x, whole.w, source.w),
        source.y + scale(part.y - whole.y, whole.h, source.h),
        scale(part.w, whole.w, source.w),
        scale(part.h, whole.h, source.h),
    )
}

#[derive(Default)]
struct Stage {
    overlays: Vec<Overlay>,
    /// Under `overlays`, for what a `depth` switch puts behind.
    back: Vec<Overlay>,
    shading: Option<Shading>,
    tracks: Vec<Track>,
    driving: Option<Driving>,
    fades: Vec<Fade>,
    dims: Vec<Dim>,
}

impl Stage {
    /// True if an overlay was just created.
    fn cover(&mut self, areas: &[Rect], depth: bool) -> bool {
        let matches = self.overlays.len() == areas.len()
            && self
                .overlays
                .iter()
                .zip(areas)
                .all(|(overlay, area)| overlay.area() == *area);
        let layered = !depth || self.back.len() == areas.len();
        if matches && layered {
            // Bottom first: the back layer, the shade, the front.
            for overlay in &self.back {
                overlay.raise();
            }
            for shade in self.shading.iter().flat_map(|shading| &shading.windows) {
                shade.raise();
            }
            for overlay in &self.overlays {
                overlay.raise();
            }
            return false;
        }
        // The monitors changed: proxies on the old overlays go with them.
        for track in &mut self.tracks {
            track.proxies.clear();
            track.bars = None;
        }
        // The new front overlays go over the back ones and the shade.
        let depth = depth || !self.back.is_empty();
        self.shading = None;
        self.overlays.clear();
        self.back.clear();
        let make = |area: &Rect| {
            Overlay::new(*area)
                .inspect_err(|error| log::warn!("no overlay: {error}"))
                .ok()
        };
        if depth {
            self.back.extend(areas.iter().filter_map(make));
        }
        self.overlays.extend(areas.iter().filter_map(make));
        true
    }

    /// Puts a shade over each monitor that has a `depth` switch among `jobs`,
    /// between the back overlay and the front one.
    fn shade(&mut self, jobs: &[(AnimJob, u64)], rest: f64, now: f64) {
        let mut windows = Vec::new();
        let mut found = None;
        for overlay in &self.overlays {
            let area = overlay.area();
            let of = jobs.iter().find_map(|(job, _)| {
                let depth = job.depth.filter(|_| job.clip == Some(area))?;
                Some((depth, job.motion))
            });
            let Some((depth, motion)) = of else { continue };
            if depth.shade > 0.0 {
                windows.extend(Shade::new(area));
                found = Some((depth.shade, motion));
            }
        }
        let Some((strength, motion)) = found else {
            return;
        };
        for window in &windows {
            window.raise();
        }
        for overlay in &self.overlays {
            overlay.raise();
        }
        self.shading = Some(Shading {
            windows,
            timeline: Timeline::new(motion, [0.0], [WHOLE], rest, now),
            strength,
            held: true,
        });
    }

    /// `anywhere` puts proxies over windows that are on no monitor at either end,
    /// which the fingers may still bring into view.
    fn begin(&mut self, job: AnimJob, generation: u64, rest: f64, now: f64, anywhere: bool) {
        let behind =
            job.depth.is_some_and(|depth| depth.behind) && self.back.len() == self.overlays.len();
        let index = match self.tracks.iter().position(|track| track.hwnd == job.hwnd) {
            Some(index) => {
                let track = &mut self.tracks[index];
                track.driven = None;
                track.generation = generation;
                track.next = Some((job.to.values(), job.motion));
                track.direct = job.direct;
                index
            }
            None => {
                self.tracks.push(Track {
                    hwnd: job.hwnd,
                    generation,
                    direct: job.direct,
                    timeline: Timeline::new(
                        job.motion,
                        job.from.values(),
                        job.to.values(),
                        rest,
                        now,
                    ),
                    proxies: Vec::new(),
                    border: job.border,
                    bars: None,
                    desktop: job.desktop,
                    behind,
                    still: job.kind == Kind::Stay,
                    held: true,
                    driven: None,
                    next: None,
                    reported: false,
                    moved_at: 0.0,
                });
                self.tracks.len() - 1
            }
        };
        let track = &mut self.tracks[index];
        // The other layer: its proxies are made anew.
        if track.behind != behind {
            track.behind = behind;
            track.proxies.clear();
        }
        // A thick border would be drawn over the front workspace.
        let border = job.border.filter(|_| !behind);
        if track.direct {
            track.proxies.clear();
            track.bars = None;
            return;
        }
        if track.border != border {
            track.border = border;
            track.bars = None;
        }
        let from = Pose::from_values(track.timeline.value()).visible();
        let to = job.to.visible();
        // Proxies made before the job was clipped to one monitor.
        if let Some(clip) = job.clip {
            let overlays = if behind { &self.back } else { &self.overlays };
            track.proxies.retain(|(at, _)| overlays[*at].area() == clip);
        }
        let layer = if behind { &self.back } else { &self.overlays };
        for (at, overlay) in layer.iter().enumerate() {
            let area = overlay.area();
            if job.clip.is_some_and(|clip| clip != area) {
                continue;
            }
            let crosses = intersection(from, area).is_some()
                || intersection(to, area).is_some()
                || (anywhere && job.clip.is_some());
            if crosses
                && !track.proxies.iter().any(|(of, _)| *of == at)
                && let Some(proxy) = Thumbnail::register(overlay, job.hwnd)
            {
                track.proxies.push((at, proxy));
            }
        }
        // The border's sides go over the proxies, and over the overlay just
        // raised.
        if let Some((color, _)) = track.border {
            match &track.bars {
                Some(bars) => bars.raise(),
                None => track.bars = Bars::new(color),
            }
        }
        draw(&self.overlays, track);
    }

    /// Hands the jobs just begun over to the fingers.
    fn drive(&mut self, jobs: &[(AnimJob, u64)], by: Driver) {
        for (job, _) in jobs {
            let Some(track) = self.tracks.iter_mut().find(|t| t.hwnd == job.hwnd) else {
                continue;
            };
            let (from, to) = (job.from.values(), job.to.values());
            // Where it stands: a window that was on its way starts anew.
            track.next = None;
            track.held = false;
            track.reported = false;
            track.driven = Some((from, to));
            track.timeline.set(from);
        }
        if let Some(shading) = &mut self.shading {
            shading.held = false;
        }
        self.driving = Some(Driving {
            by,
            shown: 0.0,
            caught: false,
            drawn: false,
        });
    }

    /// Lets go: what was driven now runs on springs.
    fn settle(&mut self, to: f64, speed: f64, motion: Motion, now: f64) {
        let Some(driving) = self.driving.take() else {
            return;
        };
        let at = driving.shown;
        for track in &mut self.tracks {
            let Some((from, end)) = track.driven.take() else {
                continue;
            };
            let velocity = std::array::from_fn(|i| (end[i] - from[i]) * speed);
            track.timeline.set(between(from, end, at));
            track
                .timeline
                .release(motion, between(from, end, to), velocity, now);
        }
        if let Some(shading) = &mut self.shading {
            shading.timeline.set([at * WHOLE]);
            shading
                .timeline
                .release(motion, [to * WHOLE], [speed * WHOLE], now);
        }
    }

    fn end_drive(&mut self) {
        if self.driving.take().is_some() {
            self.tracks.retain(|track| track.driven.is_none());
        }
        self.shading = None;
    }

    fn running(&self) -> bool {
        !self.fades.is_empty()
            || !self.dims.is_empty()
            || self.shading.as_ref().is_some_and(|shading| !shading.held)
            || self.tracks.iter().any(Track::running)
    }

    fn step(&mut self, now: f64, period: f64, report: &Report, filter: &Filter) {
        let moving = self
            .tracks
            .iter()
            .any(|track| !track.still && !track.reported);
        let driven = self.driving.as_mut().map(|driving| driving.step(period));
        for track in &mut self.tracks {
            if !track.running() {
                continue;
            }
            if let (Some(part), Some((from, to))) = (driven, track.driven) {
                track.timeline.set(between(from, to, part));
                draw(&self.overlays, track);
                continue;
            }
            let value = track.timeline.sample(now, period);
            let done = if track.still {
                !moving
            } else {
                track.timeline.done() && track.next.is_none()
            };
            if track.direct {
                // The last place is Core's, with the rest of its checks.
                if !done && now - track.moved_at >= DIRECT_FRAME {
                    track.moved_at = now;
                    let hwnd = track.hwnd;
                    place::glide(hwnd, Pose::from_values(value).rect, |outer| {
                        filter.expect(hwnd, outer);
                    });
                }
            } else {
                draw(&self.overlays, track);
            }
            if done {
                track.reported = report(Done {
                    hwnd: track.hwnd,
                    generation: track.generation,
                });
            }
        }
        if let Some(dark) = self.shading.as_mut().filter(|shading| !shading.held) {
            let [value] = match driven {
                Some(part) => [part * WHOLE],
                None => dark.timeline.sample(now, period),
            };
            let alpha = shading(value / WHOLE, dark.strength);
            for window in &dark.windows {
                window.show(alpha);
            }
            if driven.is_none() && dark.timeline.done() {
                self.shading = None;
            }
        }
        self.dims.retain_mut(|dim| {
            let [value] = dim.timeline.sample(now, period);
            preview::set_opacity(dim.window, value.round().clamp(0.0, 255.0) as u8);
            // Kept until Core hears: a full queue asks again next frame.
            !(dim.timeline.done()
                && report(Done {
                    hwnd: dim.window,
                    generation: dim.generation,
                }))
        });
        self.fades.retain_mut(|fade| {
            let value = fade.timeline.sample(now, period);
            dwm::border(fade.hwnd, Some(color(value)));
            !fade.timeline.done()
        });
    }
}

fn draw(overlays: &[Overlay], track: &Track) {
    if track.proxies.is_empty() {
        return;
    }
    let pose = Pose::from_values(track.timeline.value());
    let visible = pose.visible();
    // Read each time: the real window is resized under the proxy.
    let source = window::frame_bounds(track.hwnd).map(|frame| {
        let shown = track.desktop.unwrap_or(frame.visual);
        Rect::new(
            shown.x - frame.window.x,
            shown.y - frame.window.y,
            shown.w,
            shown.h,
        )
    });
    let alpha = (pose.opacity * 255.0).round() as u8;
    for (at, proxy) in &track.proxies {
        let area = overlays[*at].area();
        match (source, intersection(visible, area)) {
            (Some(source), Some(part)) => {
                let destination = Rect::new(part.x - area.x, part.y - area.y, part.w, part.h);
                proxy.show(destination, crop(source, visible, part), alpha);
            }
            _ => proxy.hide(),
        }
    }
    let (Some((_, width)), Some(bars)) = (track.border, &track.bars) else {
        return;
    };
    // Square while moving; the rounded border returns at rest.
    let edges = [
        Rect::new(visible.x, visible.y, visible.w, width),
        Rect::new(visible.x, visible.bottom() - width, visible.w, width),
        Rect::new(visible.x, visible.y + width, width, visible.h - 2 * width),
        Rect::new(
            visible.right() - width,
            visible.y + width,
            width,
            visible.h - 2 * width,
        ),
    ];
    // Kept on the monitors that have a proxy.
    bars.show(
        edges.map(|edge| {
            track
                .proxies
                .iter()
                .find_map(|(at, _)| intersection(edge, overlays[*at].area()))
        }),
        alpha,
    );
}

fn run(
    requests: &Receiver<Request>,
    answers: &Sender<()>,
    waker: &Waker,
    report: &Report,
    filter: &Filter,
) {
    composition::raise_thread_priority();
    let epoch = Instant::now();
    let mut stage = Stage::default();
    let mut settings = Settings {
        release: Duration::ZERO,
        keep_warm: false,
        rest_px: 0.5,
    };
    let mut period = composition::frame_period();
    let mut idle_since = Instant::now();
    loop {
        while let Ok(request) = requests.try_recv() {
            let now = epoch.elapsed().as_secs_f64();
            match request {
                Request::Begin {
                    jobs,
                    areas,
                    settings: new,
                } => {
                    settings = new;
                    if !stage.running() {
                        period = composition::frame_period();
                    }
                    let depth = jobs.iter().any(|(job, _)| job.depth.is_some());
                    let created = stage.cover(&areas, depth);
                    if depth {
                        stage.shade(&jobs, f64::from(settings.rest_px), now);
                    }
                    for (job, generation) in jobs {
                        stage.begin(job, generation, f64::from(settings.rest_px), now, false);
                    }
                    // A new overlay must be on screen before anything hides.
                    if created {
                        composition::flush();
                    }
                }
                Request::Drive {
                    jobs,
                    areas,
                    settings: new,
                    by,
                } => {
                    settings = new;
                    if !stage.running() {
                        period = composition::frame_period();
                    }
                    stage.end_drive();
                    let depth = jobs.iter().any(|(job, _)| job.depth.is_some());
                    let created = stage.cover(&areas, depth);
                    if depth {
                        stage.shade(&jobs, f64::from(settings.rest_px), now);
                    }
                    for &(job, generation) in &jobs {
                        stage.begin(job, generation, f64::from(settings.rest_px), now, true);
                    }
                    stage.drive(&jobs, by);
                    if created {
                        composition::flush();
                    }
                }
                Request::Settle { to, speed, motion } => stage.settle(to, speed, motion, now),
                Request::EndDrive => stage.end_drive(),
                Request::Go => {
                    if let Some(shading) = &mut stage.shading
                        && std::mem::take(&mut shading.held)
                    {
                        shading.timeline.restart(now);
                    }
                    for track in &mut stage.tracks {
                        if std::mem::take(&mut track.held) {
                            track.timeline.restart(now);
                        }
                        if let Some((to, motion)) = track.next.take() {
                            track.timeline.retarget(motion, to, now, period);
                            track.reported = false;
                        }
                    }
                }
                Request::Cancel(hwnd) => {
                    stage.tracks.retain(|track| track.hwnd != hwnd);
                    stage.fades.retain(|fade| fade.hwnd != hwnd);
                }
                Request::Release(hwnd, generation) => {
                    stage
                        .tracks
                        .retain(|track| track.hwnd != hwnd || track.generation != generation);
                }
                Request::Fade {
                    hwnd,
                    from,
                    to,
                    motion,
                    settings: new,
                } => {
                    settings = new;
                    match stage.fades.iter_mut().find(|fade| fade.hwnd == hwnd) {
                        Some(fade) => fade.timeline.retarget(motion, values(to), now, period),
                        None => stage.fades.push(Fade {
                            hwnd,
                            timeline: Timeline::new(
                                motion,
                                values(from),
                                values(to),
                                f64::from(settings.rest_px),
                                now,
                            ),
                        }),
                    }
                }
                Request::CancelFade(hwnd) => stage.fades.retain(|fade| fade.hwnd != hwnd),
                Request::Dim {
                    window,
                    from,
                    to,
                    motion,
                    generation,
                    settings: new,
                } => {
                    settings = new;
                    if !stage.running() {
                        period = composition::frame_period();
                    }
                    // From where it is, if it is already fading.
                    let from = stage
                        .dims
                        .iter()
                        .position(|dim| dim.window == window)
                        .map_or(f64::from(from), |at| {
                            stage.dims.swap_remove(at).timeline.value()[0]
                        });
                    stage.dims.push(Dim {
                        window,
                        timeline: Timeline::new(
                            motion,
                            [from],
                            [f64::from(to)],
                            f64::from(settings.rest_px),
                            now,
                        ),
                        generation,
                    });
                }
                Request::Quit => {
                    drop(stage);
                    let _ = answers.try_send(());
                    return;
                }
            }
            idle_since = Instant::now();
            let _ = answers.try_send(());
        }
        composition::pump_messages();
        stage.step(epoch.elapsed().as_secs_f64(), period, report, filter);
        if stage.running() {
            idle_since = Instant::now();
            composition::wait_frame(waker);
            continue;
        }
        // A proxy waiting to be started or released keeps the thread.
        let limit = (!settings.keep_warm && stage.tracks.is_empty())
            .then(|| settings.release.saturating_sub(idle_since.elapsed()));
        if !composition::wait(waker, limit) && requests.is_empty() {
            log::debug!("animator released");
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clipped_proxy_shows_the_matching_part_of_the_window() {
        let source = Rect::new(8, 0, 800, 600);
        // Half of a proxy drawn at half size has left the monitor.
        let whole = Rect::new(1720, 0, 400, 300);
        let area = Rect::new(0, 0, 1920, 1080);
        let part = intersection(whole, area).unwrap();
        assert_eq!(part, Rect::new(1720, 0, 200, 300));
        assert_eq!(crop(source, whole, part), Rect::new(8, 0, 400, 600));
        assert_eq!(intersection(Rect::new(1920, 0, 10, 10), area), None);
    }

    #[test]
    fn the_shade_is_gone_at_both_ends() {
        assert_eq!(shading(0.0, 0.6), 0);
        assert_eq!(shading(0.5, 0.6), 153);
        assert_eq!(shading(1.0, 0.6), 0);
    }

    #[test]
    fn border_colors_round_trip() {
        assert_eq!(color(values((0x8d, 0xbc, 0xff))), (0x8d, 0xbc, 0xff));
    }
}
