//! The Animator thread (T23): moves proxies on the compositor's clock. It
//! exists from the first job until `perf.device_idle_release` after the last.
//!
//! It never cloaks or places a window for good: Core does, and so stays the
//! only owner of the restore record. Each request is answered once it is done,
//! which takes microseconds.

use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded};
use wyndow_core::anim::{AnimJob, Motion, Pose, Timeline};
use wyndow_core::geom::Rect;
use wyndow_core::model::Hwnd;
use wyndow_platform::composition::{self, Waker};
use wyndow_platform::hooks::Filter;
use wyndow_platform::overlay::{Overlay, Swatch};
use wyndow_platform::thumbnail::Thumbnail;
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
    /// A thick border's colour and width, and its four sides in each overlay.
    border: Option<((u8, u8, u8), i32)>,
    sides: Vec<(usize, [Thumbnail; 4])>,
    /// Not started yet.
    held: bool,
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
    tracks: Vec<Track>,
    fades: Vec<Fade>,
    dims: Vec<Dim>,
    /// A window of one colour for each border colour, to make thumbnails of.
    swatches: Vec<((u8, u8, u8), Swatch)>,
}

impl Stage {
    /// True if an overlay was just created.
    fn cover(&mut self, areas: &[Rect]) -> bool {
        let matches = self.overlays.len() == areas.len()
            && self
                .overlays
                .iter()
                .zip(areas)
                .all(|(overlay, area)| overlay.area() == *area);
        if matches {
            for overlay in &self.overlays {
                overlay.raise();
            }
            return false;
        }
        // The monitors changed: proxies on the old overlays go with them.
        for track in &mut self.tracks {
            track.proxies.clear();
            track.sides.clear();
        }
        self.overlays.clear();
        for area in areas {
            match Overlay::new(*area) {
                Ok(overlay) => self.overlays.push(overlay),
                Err(error) => log::warn!("no overlay: {error}"),
            }
        }
        true
    }

    fn begin(&mut self, job: AnimJob, generation: u64, rest: f64, now: f64) {
        let index = match self.tracks.iter().position(|track| track.hwnd == job.hwnd) {
            Some(index) => {
                let track = &mut self.tracks[index];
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
                    sides: Vec::new(),
                    held: true,
                    next: None,
                    reported: false,
                    moved_at: 0.0,
                });
                self.tracks.len() - 1
            }
        };
        let track = &mut self.tracks[index];
        if track.direct {
            track.proxies.clear();
            track.sides.clear();
            return;
        }
        if track.border != job.border {
            track.border = job.border;
            track.sides.clear();
        }
        let from = Pose::from_values(track.timeline.value()).visible();
        let to = job.to.visible();
        // Proxies made before the job was clipped to one monitor.
        if let Some(clip) = job.clip {
            let overlays = &self.overlays;
            track.proxies.retain(|(at, _)| overlays[*at].area() == clip);
        }
        for (at, overlay) in self.overlays.iter().enumerate() {
            let area = overlay.area();
            if job.clip.is_some_and(|clip| clip != area) {
                continue;
            }
            let crosses = intersection(from, area).is_some() || intersection(to, area).is_some();
            if crosses
                && !track.proxies.iter().any(|(of, _)| *of == at)
                && let Some(proxy) = Thumbnail::register(overlay, job.hwnd)
            {
                track.proxies.push((at, proxy));
            }
        }
        // The border's sides go over the proxies.
        if let Some((color, _)) = track.border {
            if !self.swatches.iter().any(|(of, _)| *of == color)
                && let Some(swatch) = Swatch::new(color)
            {
                self.swatches.push((color, swatch));
            }
            if let Some((_, swatch)) = self.swatches.iter().find(|(of, _)| *of == color) {
                for (at, _) in &track.proxies {
                    if track.sides.iter().any(|(of, _)| of == at) {
                        continue;
                    }
                    let overlay = &self.overlays[*at];
                    let side = || Thumbnail::register(overlay, swatch.window());
                    if let (Some(a), Some(b), Some(c), Some(d)) = (side(), side(), side(), side()) {
                        track.sides.push((*at, [a, b, c, d]));
                    }
                }
            }
        }
        draw(&self.overlays, track);
    }

    fn running(&self) -> bool {
        !self.fades.is_empty() || !self.dims.is_empty() || self.tracks.iter().any(Track::running)
    }

    fn step(&mut self, now: f64, period: f64, report: &Report, filter: &Filter) {
        for track in &mut self.tracks {
            if !track.running() {
                continue;
            }
            let value = track.timeline.sample(now, period);
            let done = track.timeline.done() && track.next.is_none();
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
        Rect::new(
            frame.visual.x - frame.window.x,
            frame.visual.y - frame.window.y,
            frame.visual.w,
            frame.visual.h,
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
    let Some((_, width)) = track.border else {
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
    for (at, sides) in &track.sides {
        let area = overlays[*at].area();
        for (side, edge) in sides.iter().zip(edges) {
            match intersection(edge, area) {
                Some(part) => {
                    let destination = Rect::new(part.x - area.x, part.y - area.y, part.w, part.h);
                    side.show(
                        destination,
                        Rect::new(0, 0, Swatch::SIZE, Swatch::SIZE),
                        alpha,
                    );
                }
                None => side.hide(),
            }
        }
    }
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
                    let created = stage.cover(&areas);
                    for (job, generation) in jobs {
                        stage.begin(job, generation, f64::from(settings.rest_px), now);
                    }
                    // A new overlay must be on screen before anything hides.
                    if created {
                        composition::flush();
                    }
                }
                Request::Go => {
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
    fn border_colors_round_trip() {
        assert_eq!(color(values((0x8d, 0xbc, 0xff))), (0x8d, 0xbc, 0xff));
    }
}
