//! The Core thread: owns the model and turns events and commands into effects.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use wyndow_core::bindings::active_table;
use wyndow_core::command::Command;
use wyndow_core::config::fallback::{self, Fallback, Notice, summary};
use wyndow_core::config::path::FirstRun;
use wyndow_core::config::raw::Toasts;
use wyndow_core::config::{Commands, Config};

use wyndow_core::event::{Event, TrayAction};
use wyndow_core::geom::Rect;
use wyndow_core::gesture::Swipe;
use wyndow_core::ipc::glazewm;
use wyndow_core::layout::WindowId;
use wyndow_core::model::{
    Board, Effect, Enforce, Hwnd, Model, ModelEvent, MonitorId, MonitorInfo, Neighbourhood,
    NewWindow, Placement, WindowState,
};
use wyndow_core::preview::Pointer;
use wyndow_core::rules::manageable::{Verdict, manageable};
use wyndow_core::rules::{WindowFacts, matching_commands};
use wyndow_core::session::{self, Session};
use wyndow_platform::border::Border;
use wyndow_platform::hooks::Filter;
use wyndow_platform::input::Input;
use wyndow_platform::overview::Overview;
use wyndow_platform::pipe::{ClientId, Incoming, Outbox};
use wyndow_platform::place::Batch;
use wyndow_platform::preview::{self, Backdrop, Preview, Previews};

use wyndow_platform::restore::Guard;
use wyndow_platform::session::Record;
use wyndow_platform::sign::Sign;
use wyndow_platform::timer::Timer;
use wyndow_platform::touchpad::{self, Finger};
use wyndow_platform::tray::Tray;
use wyndow_platform::{cloak, cursor, monitor, shell, window};

use crate::animator::{Animator, Done};
use crate::commands;
use crate::effects::Effects;
use crate::history::{History, What};
use crate::motion::{Ended, Motions};
use crate::overlays::Toast;
#[path = "swipe.rs"]
mod swipe;

use crate::{borders, inspect, overlays, overview, previews, reload, trace};

/// Focus the system moves right after a window goes is its own idea, not the
/// user's. GlazeWM uses the same 100 ms:
/// <https://github.com/glzr-io/glazewm/blob/5709ad0a3c7c386bbc3e38166a865ffc12937515/packages/wm/src/events/handle_window_focused.rs>
const FOCUS_OVERRIDE: Duration = Duration::from_millis(100);

/// Reports of a maximized state this soon after we placed a window are the
/// state it is still leaving.
const SETTLING: Duration = Duration::from_millis(500);

pub enum Message {
    Event(Event),
    /// A binding was pressed.
    Bound(Commands),
    Pipe(Incoming),
    /// From the GlazeWM WebSocket (T22).
    Glazewm(Incoming),
    /// An animation ran to its end.
    AnimDone(Done),
    /// A hold binding is due.
    Held(Commands),
    /// The modifiers of the hold that ran were let go.
    Released,
    /// `Esc`, while the overview has it.
    Escape,
    /// A touchpad swipe.
    Swipe(Swipe),
}

#[derive(Default)]
struct Client {
    subscriptions: u32,
}

pub struct Core {
    model: Model,
    /// Read at start and on display changes only (T50).
    monitor_names: monitor::Identities,
    config_path: PathBuf,
    guard: Guard,
    /// Which window is on which workspace, for the next start (T42).
    session: Option<Record>,
    /// Set once the windows of an earlier run are adopted: not before.
    recording: bool,
    /// The last snapshot, its buffers reused.
    saved: Session,
    /// The process id and start time of each recorded window.
    identities: HashMap<Hwnd, Option<(u32, u64)>>,
    effects: Effects,
    motion: Motions,
    /// The next changes happen at once, without animation.
    instant: bool,
    batch: Batch,
    filter: Filter,
    input: Option<Input>,
    /// How far the fingers of a swipe have come.
    finger: Finger,
    /// What the Input thread was last told to read.
    gestures_sent: Option<touchpad::Settings>,
    /// A swipe not yet let go of.
    swiping: Option<swipe::Swiping>,
    /// The scan time of the last made-up frame.
    #[cfg(any(debug_assertions, feature = "bench"))]
    debug_scan: u32,
    outbox: Option<Outbox>,
    clients: HashMap<ClientId, Client>,
    glazewm: Option<Outbox>,
    /// The event bits each WebSocket client subscribed to.
    glazewm_clients: HashMap<ClientId, u32>,
    binding_modes: Vec<String>,
    process_names: HashMap<u32, Arc<str>>,
    elevated_logged: HashSet<u32>,
    placed_at: HashMap<Hwnd, Instant>,
    /// What the last batch asked for, to see who refused (T17).
    placed: Vec<(Hwnd, Rect, Rect)>,
    /// Back from sleep or the lock screen: apply everything again when the
    /// display configuration is reported.
    resumed: bool,
    /// The edge previews of the scrolling strips, and what they were last told.
    previews: Previews,
    /// The tray icon, and whether it shows the pause.
    tray: Tray,
    tray_paused: bool,
    shown_previews: Vec<Preview>,
    /// The work area under a scratchpad's backdrop, the backdrop's window, and
    /// the fade after which it goes.
    dimmed: Option<Rect>,
    /// The overlays on screen, and a toast with the time it goes.
    signs: Vec<Sign>,
    toast: Option<(Toast, u64)>,
    /// Why Wyndow is not running the config file, and the toast saying so,
    /// which stays under any timed one (T43).
    notice: Notice,
    lasting: Option<Toast>,
    /// Where the last good config is kept.
    last_good: Option<PathBuf>,
    /// The monitor whose workspaces are previewed, and what is shown of them.
    overview: Option<MonitorId>,
    /// A hold opened it, so its release closes it.
    overview_held: bool,
    shown_overview: Option<Overview>,
    /// What is where in it.
    overview_board: Option<Board>,
    /// The window being dragged over it (T48).
    overview_drag: Option<WindowId>,
    /// Whether the previews were told of a drag.
    drag_shown: bool,
    /// The hold was let go during a drag: the drop closes the overview.
    close_after_drop: bool,
    /// Set as something in the overview closes it: it zooms into what this
    /// monitor shows by then.
    closing_into: Option<MonitorId>,
    /// Whether the input thread was told that `Esc` is the overview's.
    escape_taken: bool,
    /// The thick borders on screen, and the window focused when last stacked.
    borders: Vec<Border>,
    bordered_focus: Option<WindowId>,
    backdrop: Option<Hwnd>,
    dimming_out: Option<u64>,
    /// What happened to each window as it settled.
    history: History,
    /// Armed for the next window to settle.
    timer: Timer,
    armed: Option<u64>,
    /// What the model counts its milliseconds from.
    epoch: Instant,
    /// Windows managed before: shown again, they are not new.
    seen: HashSet<Hwnd>,
    removed_at: Option<Instant>,
    /// The window being moved or resized with the mouse.
    dragging: Option<Hwnd>,
    /// Its rect when taken hold of, whether it is being resized rather than
    /// moved, and where it would go if let go now (T36).
    drag_from: Rect,
    resizing: bool,
    insert_preview: Option<Rect>,
    exit: bool,
}

impl Core {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        config: Arc<Config>,
        config_path: PathBuf,
        guard: Guard,
        session: Option<Record>,
        filter: Filter,
        outbox: Option<Outbox>,
        timer: Timer,
        previews: Previews,
        tray: Tray,
    ) -> Core {
        filter.set_follow_cursor(config.general.focus_follows_cursor);
        let mut guard = guard;
        guard.hide_from_taskbar = !config.general.show_all_in_taskbar;
        let mut identities = monitor::Identities::default();
        let model = Model::new(config, named_monitors(&mut identities));
        Core {
            model,
            monitor_names: identities,
            config_path,
            guard,
            session,
            recording: false,
            saved: Session::default(),
            identities: HashMap::with_capacity(512),
            effects: Effects::default(),
            motion: Motions::new(),
            instant: false,
            batch: Batch::new(),
            filter,
            input: None,
            finger: Finger::default(),
            gestures_sent: None,
            swiping: None,
            #[cfg(any(debug_assertions, feature = "bench"))]
            debug_scan: 0,
            outbox,
            clients: HashMap::new(),
            glazewm: None,
            glazewm_clients: HashMap::new(),
            binding_modes: Vec::new(),
            process_names: HashMap::new(),
            elevated_logged: HashSet::new(),
            placed_at: HashMap::new(),
            placed: Vec::with_capacity(64),
            resumed: false,
            timer,
            previews,
            tray,
            tray_paused: false,
            shown_previews: Vec::new(),
            dimmed: None,
            signs: Vec::new(),
            overview: None,
            overview_held: false,
            shown_overview: None,
            overview_board: None,
            overview_drag: None,
            drag_shown: false,
            close_after_drop: false,
            closing_into: None,
            escape_taken: false,
            toast: None,
            notice: Notice::default(),
            lasting: None,
            last_good: None,
            borders: Vec::new(),
            bordered_focus: None,
            backdrop: None,
            dimming_out: None,
            history: History::default(),
            armed: None,
            epoch: Instant::now(),
            seen: HashSet::new(),
            removed_at: None,
            dragging: None,
            drag_from: Rect::default(),
            resizing: false,
            insert_preview: None,
            exit: false,
        }
    }

    pub fn attach_animator(&mut self, animator: Animator) {
        self.motion.attach(animator);
    }

    pub fn attach_input(&mut self, input: Input) {
        self.input = Some(input);
    }

    pub fn attach_glazewm(&mut self, outbox: Outbox) {
        self.glazewm = Some(outbox);
    }

    /// How the config loaded at the start, and where to keep the good ones.
    pub fn started(&mut self, copy: PathBuf, fallback: Option<&(Fallback, Vec<String>)>) {
        self.last_good = Some(copy);
        self.notice = Notice::new(fallback);
        self.sync_lasting();
    }

    /// What the first run did, in a toast that `overlays.toasts` cannot hide
    /// (D54). One about a config that could not be written or read stays.
    pub fn first_run(&mut self, done: &FirstRun, text: String) {
        let instead = match done {
            // A config error says more than a failed write (T43).
            FirstRun::NotCreated { .. } if self.notice.text().is_some() => return,
            FirstRun::NotCreated { .. } => None,
            FirstRun::Unreadable { .. } => Some(Fallback::Defaults),
            _ => return self.time_toast(text, false),
        };
        self.notice = Notice::saying(instead, text);
        self.sync_lasting();
    }

    /// Running on the built-in defaults because the config is no use.
    pub fn on_defaults(&self) -> bool {
        self.notice.on_defaults()
    }

    pub fn keep_config(&self, text: &str) {
        if let Some(copy) = &self.last_good
            && let Err(error) = fallback::keep(copy, text)
        {
            log::warn!("{}: {error}", copy.display());
        }
    }

    fn sync_lasting(&mut self) {
        self.lasting = self.notice.text().map(|text| Toast {
            text: text.to_owned(),
            error: true,
        });
    }

    /// Manages every window already open and lays out once: those of an earlier
    /// run back on their workspaces, then the rest, bottom of the z-order first.
    pub fn adopt_existing(&mut self) {
        let foreground = window::foreground();
        self.read_cursor();
        let open = window::enum_top_level();
        let saved = self.read_session();
        let restored_focus = saved
            .as_ref()
            .is_some_and(|saved| self.model.restore_workspaces(saved));
        if let Some(saved) = &saved {
            self.restore_windows(saved);
        }
        for hwnd in open.iter().rev() {
            self.try_manage(*hwnd, Neighbourhood::Startup);
        }
        if saved.is_some() {
            self.model.order_focus(&open);
            self.model.finish_restore();
        }
        if let Some(id) = self.model.window_by_hwnd(foreground)
            // The recorded focus wins over a window of another workspace.
            && (!restored_focus
                || self.model.windows[id].workspace == self.model.focused_workspace())
        {
            self.model.focused(id);
        }
        if restored_focus && self.model.focused_window().is_some() {
            self.model.request_focus();
        }
        self.instant = true;
        self.apply();
        self.recording = true;
        self.record_session();
        log::info!("managing {} window(s)", self.model.windows.len());
    }

    /// What an earlier run recorded, unless it is turned off.
    fn read_session(&mut self) -> Option<Session> {
        if !self.model.config().general.restore_workspaces {
            return None;
        }
        let saved = self.session.as_mut()?.read();
        (!saved.is_empty()).then_some(saved)
    }

    /// Manages the recorded windows that are still the same ones.
    fn restore_windows(&mut self, saved: &Session) {
        let identities = &mut self.identities;
        let found = session::adoptions(&self.model, saved, |hwnd| {
            if !window::exists(hwnd) {
                return None;
            }
            *identities.entry(hwnd).or_insert_with(|| identity(hwnd))
        });
        for adoption in found {
            self.try_manage(
                adoption.hwnd,
                Neighbourhood::Restored {
                    workspace: adoption.workspace,
                    floating: adoption.floating,
                },
            );
            if adoption.sticky
                && let Some(id) = self.model.window_by_hwnd(adoption.hwnd)
            {
                self.model.set_sticky(id, true);
            }
        }
    }

    /// Writes what has changed of the record.
    fn record_session(&mut self) {
        if !self.recording || self.on_defaults() {
            return;
        }
        let Some(record) = &mut self.session else {
            return;
        };
        if !self.model.config().general.restore_workspaces {
            record.clear();
            return;
        }
        session::snapshot(&self.model, &mut self.saved);
        for entry in &mut self.saved.windows {
            let known = match self.identities.get(&entry.hwnd) {
                Some(known) => *known,
                // Asked for after its first placement, not to delay that.
                None => {
                    let pending = self
                        .model
                        .window_by_hwnd(entry.hwnd)
                        .is_some_and(|id| self.model.is_pending(id));
                    if pending {
                        None
                    } else {
                        let found = identity(entry.hwnd);
                        self.identities.insert(entry.hwnd, found);
                        found
                    }
                }
            };
            (entry.pid, entry.started) = known.unwrap_or_default();
        }
        record.write(&self.saved);
    }

    pub fn run(mut self, messages: &Receiver<Message>) {
        let startup = self.model.config().general.startup_commands.clone();
        self.run_commands(&startup, None);
        self.sync_gestures();
        self.apply();
        // For the first run's toast, shown before any message.
        self.arm_timer();
        while !self.exit {
            let Ok(message) = messages.recv() else { break };
            if let Message::Event(
                Event::Shown(hwnd) | Event::Uncloaked(hwnd) | Event::Foreground(hwnd),
            ) = &message
            {
                trace::record(trace::Kind::Received, hwnd.0 as u64);
            }
            match message {
                Message::Event(Event::EndSession) => break,
                Message::Event(event) => self.event(event),
                Message::Bound(commands) => {
                    self.read_cursor();
                    self.run_commands(&commands, None);
                }
                Message::Pipe(incoming) => self.pipe(incoming),
                Message::Glazewm(incoming) => self.glazewm(incoming),
                Message::AnimDone(done) => self.animation_done(done),
                Message::Held(commands) => {
                    self.read_cursor();
                    let closed = self.overview.is_none();
                    self.run_commands(&commands, None);
                    // An overview the hold opened lasts as long as it.
                    self.overview_held = closed && self.overview.is_some();
                }
                Message::Released => {
                    if std::mem::take(&mut self.overview_held) {
                        if self.overview_drag.is_some() {
                            self.close_after_drop = true;
                        } else {
                            self.overview = None;
                        }
                    }
                }
                Message::Swipe(swipe) => self.swiped(swipe),
                Message::Escape => {
                    // It ends a drag, and only without one closes.
                    if self.overview_drag.take().is_none() {
                        self.close_overview();
                    }
                }
            }
            self.apply();
            self.arm_timer();
        }
        self.shut_down();
    }

    fn now(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn arm_timer(&mut self) {
        let next = [
            self.model.next_settle_deadline(),
            self.motion.next_deadline(),
            self.toast.as_ref().map(|(_, at)| *at),
        ]
        .into_iter()
        .flatten()
        .min();
        if next != self.armed {
            self.armed = next;
            let now = self.now();
            self.timer
                .set(next.map(|at| Duration::from_millis(at.saturating_sub(now))));
        }
    }

    /// Places the new windows whose size has settled.
    fn settle(&mut self) {
        self.armed = None;
        for id in self.model.settle_due(self.now()) {
            let hwnd = self.model.windows[id].hwnd;
            // Some close or hide again before ever settling.
            if !window::exists(hwnd) || (!window::is_visible(hwnd) && !cloak::used_fallback(hwnd)) {
                self.remove(id);
            } else {
                self.motion.open(hwnd);
                self.note(hwnd, What::Settled);
                self.model.release(id, self.now());
            }
        }
    }

    fn shut_down(&mut self) {
        self.abort_swipe();
        let commands = self.model.config().general.shutdown_commands.clone();
        for command in commands.iter() {
            if let Command::ShellExec(line) = command {
                shell_exec(line);
            }
        }
        self.motion.shut_down();
        self.previews.set(Vec::new());
        self.previews.signs(Vec::new());
        self.previews.overview(None);
        self.previews.borders(Vec::new(), false);
        self.drop_backdrop();
        // Show everything again. Windows stay where they are.
        let hidden: Vec<Hwnd> = self.model.cloaked_windows().collect();
        for hwnd in hidden {
            self.guard.uncloak(hwnd);
        }
        let all: Vec<Hwnd> = self.model.windows.values().map(|w| w.hwnd).collect();
        for hwnd in all {
            self.guard.unmanage(hwnd);
        }
        self.input = None;
        log::info!("exiting");
    }

    fn read_cursor(&mut self) {
        if let Some(point) = cursor::position() {
            self.model.cursor = point;
        }
    }

    fn process_name(&mut self, pid: u32) -> Arc<str> {
        if let Some(name) = self.process_names.get(&pid) {
            return name.clone();
        }
        let name: Arc<str> = window::process_name(pid).unwrap_or_default().into();
        // Process ids are reused; do not let the cache grow without end.
        if self.process_names.len() >= 256 {
            self.process_names.clear();
        }
        self.process_names.insert(pid, name.clone());
        name
    }

    fn try_manage(&mut self, hwnd: Hwnd, at: Neighbourhood) {
        self.manage_if_wanted(hwnd, at);
        trace::record(trace::Kind::Managed, hwnd.0 as u64);
    }

    fn manage_if_wanted(&mut self, hwnd: Hwnd, at: Neighbourhood) {
        if self.model.paused || self.model.window_by_hwnd(hwnd).is_some() {
            return;
        }
        let pid = window::process_id(hwnd);
        if pid == std::process::id() {
            return;
        }
        match manageable(window::facts(hwnd)) {
            Verdict::Leave => return,
            Verdict::Elevated => {
                if self.elevated_logged.insert(pid) {
                    log::info!(
                        "leaving an elevated window of `{}` alone",
                        self.process_name(pid)
                    );
                }
                return;
            }
            Verdict::Manage => {}
        }
        let Some(frame) = window::frame_bounds(hwnd) else {
            return;
        };
        let styles = window::styles(hwnd);
        let new = NewWindow {
            hwnd,
            process: self.process_name(pid).to_string(),
            class: window::class_name(hwnd),
            title: window::title(hwnd),
            rect: frame.visual,
            resizable: styles.resizable(),
            maximizable: styles.maximize_box(),
            minimized: window::is_minimized(hwnd),
            maximized: window::is_maximized(hwnd),
        };
        let config = self.model.config().clone();
        let facts = WindowFacts {
            process: &new.process,
            class: &new.class,
            title: &new.title,
        };
        let mut rules = matching_commands(&config.window_rules, facts);
        // Watched either way, so its end is reported.
        self.filter.watch(hwnd);
        let new_to_us = self.seen.insert(hwnd);
        if rules.first().is_some_and(|(_, c)| **c == Command::Ignore) {
            log::debug!("ignoring {:#x} ({})", hwnd.0, new.process);
            self.model.manage_ignored(new);
            return;
        }
        self.read_cursor();
        log::debug!(
            "managing {:#x} process={} class={} title={}",
            hwnd.0,
            new.process,
            new.class,
            new.title
        );
        let rect = frame.window;
        let preselected = self.model.presel().is_some();
        let Some(id) = self.model.manage(new, at) else {
            return;
        };
        if preselected {
            let used = self.model.presel().is_none();
            log::debug!("presel open when {:#x} arrived; used: {used}", hwnd.0);
        }
        if !self.guard.manage(hwnd, rect) {
            log::warn!("the restore record is full");
        }
        // Back where the user left it: of its rules, only those that do not
        // move it run, and none runs again later.
        if matches!(at, Neighbourhood::Restored { .. }) {
            rules.retain(|(rule, command)| {
                let runs = matches!(
                    command,
                    Command::Ignore | Command::Settle(_) | Command::SetAnimation(_)
                );
                if !runs && let Some(window) = self.model.windows.get_mut(id) {
                    window.done_rules.push(*rule as u16);
                }
                runs
            });
        }
        for (rule, command) in rules {
            self.run_rule(id, rule, command);
        }
        let now = self.now();
        self.history
            .record(hwnd, now, What::Managed, (rect.w, rect.h));
        if at == Neighbourhood::Cursor && new_to_us {
            self.model.begin_settle(id, now);
            if self.model.is_pending(id) {
                self.history
                    .record(hwnd, now, What::Settling, (rect.w, rect.h));
            }
        }
    }

    /// Notes what happened to a window, at the size it has now.
    fn note(&mut self, hwnd: Hwnd, what: What) {
        let size = window::window_rect(hwnd).map_or((0, 0), |rect| (rect.w, rect.h));
        let now = self.now();
        self.history.record(hwnd, now, what, size);
    }

    fn run_rule(&mut self, window: WindowId, rule: usize, command: &Command) {
        if !self.model.windows.contains_key(window) {
            return;
        }
        let rule = rule as u16;
        if !self.model.windows[window].done_rules.contains(&rule) {
            self.model.windows[window].done_rules.push(rule);
        }
        if *command == Command::Ignore {
            let hwnd = self.model.windows[window].hwnd;
            self.motion.forget(hwnd);
            self.guard.unmanage(hwnd);
            self.effects.forget(hwnd);
            self.model.ignore(window);
            return;
        }
        self.run_beside_swipe(command, Some(window));
    }

    /// GlazeWM runs each rule once per window, on managing it and when its title
    /// changes.
    fn title_changed(&mut self, id: WindowId) {
        let hwnd = self.model.windows[id].hwnd;
        let title = window::title(hwnd);
        if *self.model.windows[id].title == *title {
            return;
        }
        self.model.title_changed(id, title);
        if self.model.windows[id].state == WindowState::Ignored {
            return;
        }
        let config = self.model.config().clone();
        let entry = &self.model.windows[id];
        let facts = WindowFacts {
            process: &entry.process,
            class: &entry.class,
            title: &entry.title,
        };
        let done = entry.done_rules.clone();
        for (rule, command) in matching_commands(&config.window_rules, facts) {
            if !done.contains(&(rule as u16)) {
                self.run_rule(id, rule, command);
            }
        }
    }

    fn remove(&mut self, id: WindowId) {
        let hwnd = self.model.windows[id].hwnd;
        self.motion.forget(hwnd);
        // Show it before forgetting it, should it still exist.
        self.guard.unmanage(hwnd);
        self.effects.forget(hwnd);
        self.filter.unwatch(hwnd);
        self.placed_at.remove(&hwnd);
        self.identities.remove(&hwnd);
        self.history.forget(hwnd);
        self.model.unmanage(id);
        self.removed_at = Some(Instant::now());
        if self.dragging == Some(hwnd) {
            self.dragging = None;
            self.insert_preview = None;
        }
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Timer => {
                self.settle();
                let now = self.now();
                self.motion.expire(now, &mut self.guard);
                if self.toast.as_ref().is_some_and(|(_, at)| *at <= now) {
                    self.toast = None;
                }
                // The timer fired: whatever is next must be armed again.
                self.armed = None;
            }
            Event::ConfigChanged => {
                if let Err(message) = self.reload_config() {
                    log::error!("{message}");
                }
            }
            Event::Destroyed(hwnd) => {
                self.seen.remove(&hwnd);
                if let Some(id) = self.model.window_by_hwnd(hwnd) {
                    self.remove(id);
                }
            }
            Event::DisplayChanged => {
                self.abort_swipe();
                self.instant = true;
                self.monitor_names = monitor::Identities::read();
                let found = named_monitors(&mut self.monitor_names);
                let changed = self.model.update_monitors(&found);
                if std::mem::take(&mut self.resumed) && !changed {
                    self.model.redraw();
                }
            }
            // The work area: the taskbar hid, moved or changed size.
            Event::SettingChanged => {
                self.motion.read_system_setting();
                self.instant = true;
                let found = named_monitors(&mut self.monitor_names);
                self.model.update_monitors(&found);
            }
            Event::Resumed | Event::SessionUnlocked => self.resumed = true,
            // The modifier's release goes to the lock screen.
            Event::Suspended | Event::SessionLocked => self.overview = None,
            // Handled by the caller.
            Event::EndSession => {}
            Event::Tray(action) => self.tray_action(action),
            Event::Overview(pointer) => self.overview_pointer(pointer),
            _ if self.model.paused => {}
            Event::Shown(hwnd) | Event::Uncloaked(hwnd) => {
                self.asking(hwnd);
                self.try_manage(hwnd, Neighbourhood::Cursor);
            }
            Event::Foreground(hwnd) => {
                self.asking(hwnd);
                self.foreground(hwnd);
            }
            Event::Hidden(hwnd) => {
                if let Some(id) = self.model.window_by_hwnd(hwnd)
                    && (!self.model.is_cloaked(id)
                        || (self.model.is_pending(id) && !cloak::used_fallback(hwnd)))
                    && !window::is_visible(hwnd)
                {
                    self.remove(id);
                }
            }
            // Cloaked by someone else: another virtual desktop, or the app.
            Event::Cloaked(hwnd) => {
                if let Some(id) = self.model.window_by_hwnd(hwnd)
                    && !self.model.is_cloaked(id)
                    && !self.motion.is_running(hwnd)
                    && !self.motion.is_closing(hwnd)
                    && window::is_cloaked(hwnd)
                {
                    self.remove(id);
                }
            }
            Event::MinimizeStart(hwnd) => {
                if let Some(id) = self.model.window_by_hwnd(hwnd)
                    && window::is_minimized(hwnd)
                {
                    self.model.minimized(id);
                    self.removed_at = Some(Instant::now());
                }
            }
            Event::MinimizeEnd(hwnd) => {
                if let Some(id) = self.model.window_by_hwnd(hwnd)
                    && !window::is_minimized(hwnd)
                {
                    self.read_cursor();
                    self.model.unminimized(id);
                }
            }
            Event::MoveSizeStart(hwnd) => {
                self.dragging = Some(hwnd);
                self.drag_from = window::window_rect(hwnd).unwrap_or_default();
                self.resizing = false;
                if let Some(id) = self.model.window_by_hwnd(hwnd) {
                    self.model.stop_enforcing(id);
                }
            }
            Event::MoveSizeEnd(hwnd) => self.drag_ended(hwnd),
            // Focusing it scrolls its column into view.
            Event::PreviewClicked(hwnd) => {
                if let Some(id) = self.model.window_by_hwnd(hwnd) {
                    self.model.focus_window(id);
                    // The cursor is already there.
                    self.model.cancel_cursor_jump();
                }
            }
            Event::LocationChanged(hwnd) => self.location_changed(hwnd),
            Event::TitleChanged(hwnd) => {
                if let Some(id) = self.model.window_by_hwnd(hwnd) {
                    self.title_changed(id);
                }
            }
            Event::CursorEntered(hwnd) => {
                if self.model.config().general.focus_follows_cursor
                    && let Some(id) = self.model.window_by_hwnd(hwnd)
                    && self.model.windows[id].state != WindowState::Ignored
                    && self.model.focused_window() != Some(id)
                {
                    self.model.focus_window(id);
                    // The cursor is already there.
                    self.model.cancel_cursor_jump();
                }
            }
        }
    }

    /// Whether the window held with the mouse has changed size, as a move does
    /// not (but one onto a monitor of another DPI).
    fn was_resized(&self, now: Rect) -> bool {
        (now.w, now.h) != (self.drag_from.w, self.drag_from.h)
            && monitor::dpi_at(now) == monitor::dpi_at(self.drag_from)
    }

    /// A window is moving under the mouse: show where it would go (T36). The
    /// reports of its own moving are the only ones read; no mouse hook.
    fn dragged(&mut self, hwnd: Hwnd) {
        let Some(id) = self.model.window_by_hwnd(hwnd) else {
            return;
        };
        let Some(now) = window::window_rect(hwnd) else {
            return;
        };
        self.resizing |= self.was_resized(now);
        self.insert_preview = if self.resizing {
            None
        } else {
            self.read_cursor();
            self.model
                .drop_plan(id, self.model.cursor)
                .map(|plan| plan.preview())
        };
    }

    fn drag_ended(&mut self, hwnd: Hwnd) {
        let held = self.dragging.take() == Some(hwnd);
        self.insert_preview = None;
        let Some(id) = self.model.window_by_hwnd(hwnd) else {
            return;
        };
        let Some(frame) = window::frame_bounds(hwnd) else {
            return;
        };
        if window::is_maximized(hwnd) {
            return;
        }
        let resized =
            self.resizing || window::window_rect(hwnd).is_some_and(|now| self.was_resized(now));
        let tiled = self.model.windows[id].state == WindowState::Tiling;
        if held && tiled && !resized {
            // A tiled window let go goes where it was dropped, or back.
            self.read_cursor();
            self.model.dropped(id, self.model.cursor);
            self.model.cancel_cursor_jump();
        } else {
            self.model.moved_by_user(id, frame.visual);
        }
    }

    fn tray_action(&mut self, action: TrayAction) {
        let command = match action {
            TrayAction::ReloadConfig => Command::ReloadConfig,
            TrayAction::TogglePause => Command::TogglePause,
            TrayAction::Exit => Command::Exit,
            TrayAction::OpenConfig => return open_file(&self.config_path),
        };
        if let Err(message) = commands::run(self, &command, None) {
            log::warn!("{message}");
        }
    }

    fn foreground(&mut self, hwnd: Hwnd) {
        // An event for focus that has since moved on is stale.
        if window::foreground() != hwnd {
            return;
        }
        self.model.foreground_moved(hwnd);
        let known = self.model.window_by_hwnd(hwnd);
        if self
            .removed_at
            .is_some_and(|at| at.elapsed() < FOCUS_OVERRIDE)
            && known != self.model.focused_window()
        {
            self.model.request_focus();
            return;
        }
        match known {
            Some(id) => self.model.focused(id),
            None => self.try_manage(hwnd, Neighbourhood::Cursor),
        }
    }

    fn location_changed(&mut self, hwnd: Hwnd) {
        if self.dragging == Some(hwnd) {
            self.dragged(hwnd);
            return;
        }
        if window::is_minimized(hwnd) {
            return;
        }
        let Some(id) = self.model.window_by_hwnd(hwnd) else {
            return;
        };
        let now = self.now();
        if self.model.settle_stirred(id, now) {
            self.note(hwnd, What::Resized);
            return;
        }
        // Its reports are our own moves.
        if self.motion.is_gliding(hwnd) {
            return;
        }
        if self.enforce(id, hwnd, now) || self.motion.is_running(hwnd) {
            return;
        }
        if self
            .placed_at
            .get(&hwnd)
            .is_some_and(|at| at.elapsed() < SETTLING)
        {
            return;
        }
        let maximized = window::is_maximized(hwnd);
        self.model.maximized_changed(id, maximized);
        // A floating window its app moved: remember where it is.
        if !maximized
            && !self.model.is_cloaked(id)
            && matches!(self.model.windows[id].state, WindowState::Floating { .. })
            && let Some(frame) = window::frame_bounds(hwnd)
        {
            // Windows moves windows off a monitor that goes, maybe before
            // saying so: that must not move them to another workspace.
            let workspace = self.model.windows[id].workspace;
            let own = self.model.workspaces[workspace].monitor;
            if self.model.monitor_for_rect(frame.visual) == Some(own)
                || self.model.has_monitors(&monitor::monitors())
            {
                self.model.moved_by_user(id, frame.visual);
            }
        }
    }

    /// Puts a freshly placed window back when it moves itself. True if the
    /// report is dealt with.
    fn enforce(&mut self, id: WindowId, hwnd: Hwnd, now: u64) -> bool {
        if !self.model.is_enforced(id, now) || window::is_maximized(hwnd) {
            return false;
        }
        let Some(Placement::Rect(target)) = self.model.applied(id) else {
            return false;
        };
        let Some(frame) = window::frame_bounds(hwnd) else {
            return false;
        };
        if frame.visual == target {
            return true;
        }
        match self.model.strayed(id, now) {
            Some(Enforce::PutBack) => {
                self.note(hwnd, What::PutBack);
                self.instant = !self.motion.is_running(hwnd);
                self.model.reapply(id);
            }
            Some(Enforce::Accept) => {
                self.note(hwnd, What::Accepted);
                log::debug!("{:#x} will not stay in its tile", hwnd.0);
                self.model.placed_larger(
                    hwnd,
                    (target.w, target.h),
                    (frame.visual.w, frame.visual.h),
                );
            }
            None => return false,
        }
        true
    }

    /// A window that was asked to close shows a dialog of its own instead.
    fn asking(&mut self, hwnd: Hwnd) {
        if let Some(owner) = window::owner(hwnd) {
            self.motion.reopen(owner, &mut self.guard);
        }
    }

    /// The `close` command: animated where it can be, then asked.
    pub fn close(&mut self, hwnd: Hwnd) {
        if !self.motion.close(&self.model, hwnd, &mut self.guard) {
            window::close(hwnd);
        }
    }

    /// Brings the layer behind a shown scratchpad up to date. True if it was
    /// just made, over whatever was on screen.
    fn sync_backdrop(&mut self, animate: bool) -> bool {
        let wanted = self.model.shown_scratchpad().map(|pad| {
            let monitor = self.model.workspaces[pad].monitor;
            self.model.monitors[monitor].work_area
        });
        if wanted == self.dimmed {
            return false;
        }
        self.dimmed = wanted;
        let config = self.model.config().clone();
        let color = config.theme.color.backdrop;
        match wanted {
            Some(area) => {
                let window = self.previews.backdrop(Some(Backdrop {
                    area,
                    color: (color.r, color.g, color.b),
                    alpha: if animate { 0 } else { color.a },
                }));
                self.dimming_out = None;
                let faded = animate
                    && window.is_some_and(|window| {
                        self.motion
                            .dim(&config, window, 0, color.a, "scratchpad_in")
                            .is_some()
                    });
                self.backdrop = window;
                if let Some(window) = window.filter(|_| !faded) {
                    preview::set_opacity(window, color.a);
                }
                true
            }
            None => {
                self.dimming_out = self.backdrop.filter(|_| animate).and_then(|window| {
                    self.motion
                        .dim(&config, window, color.a, 0, "scratchpad_out")
                });
                if self.dimming_out.is_none() {
                    self.drop_backdrop();
                }
                false
            }
        }
    }

    fn drop_backdrop(&mut self) {
        self.previews.backdrop(None);
        self.backdrop = None;
        self.dimming_out = None;
    }

    /// Puts the shown scratchpad's windows back above its backdrop, the most
    /// recently focused on top.
    fn raise_scratchpad(&mut self) {
        let Some(pad) = self.model.shown_scratchpad() else {
            return;
        };
        for id in self.model.workspaces[pad].windows.iter().rev() {
            let hwnd = self.model.windows[*id].hwnd;
            self.guard.set_topmost(hwnd, true);
        }
    }

    /// Brings the edge previews of the scrolling strips up to date (D8). A
    /// monitor with something still moving has none; `ending` has stopped.
    fn sync_previews(&mut self, ending: Option<Hwnd>) {
        let wanted = if self.model.config().overlays.scroll_previews {
            let motion = &self.motion;
            previews::wanted(&self.model, |hwnd| {
                Some(hwnd) != ending && motion.is_running(hwnd)
            })
        } else {
            Vec::new()
        };
        if wanted != self.shown_previews {
            self.previews.set(wanted.clone());
            self.shown_previews = wanted;
        }
    }

    fn animation_done(&mut self, done: Done) {
        // The backdrop's own fade, not a window's job.
        if Some(done.hwnd) == self.backdrop {
            if self.dimming_out == Some(done.generation) {
                self.drop_backdrop();
            }
            return;
        }
        // A column that has just left shows its preview before its proxy goes.
        if self.motion.ends_hidden(done) {
            self.sync_previews(Some(done.hwnd));
        }
        let now = self.now();
        match self.motion.done(done, now, &mut self.guard) {
            Ended::Nothing => {}
            Ended::Close => window::close(done.hwnd),
            Ended::Place => {
                if let Some(id) = self.model.window_by_hwnd(done.hwnd) {
                    self.model.reapply(id);
                    self.instant = true;
                }
            }
        }
    }

    fn run_commands(&mut self, commands: &Commands, subject: Option<WindowId>) {
        for command in commands.iter() {
            if !self.run_command(command, subject) {
                break;
            }
        }
    }

    /// False if the command failed, which ends its list.
    fn run_command(&mut self, command: &Command, subject: Option<WindowId>) -> bool {
        self.abort_swipe();
        self.run_beside_swipe(command, subject)
    }

    /// For a window rule's command, which leaves a swipe on another monitor
    /// alone: the commit drops one it does touch.
    fn run_beside_swipe(&mut self, command: &Command, subject: Option<WindowId>) -> bool {
        match crate::commands::run(self, command, subject) {
            Ok(()) => true,
            Err(message) => {
                log::warn!("{command:?}: {message}");
                false
            }
        }
    }

    pub fn model_mut(&mut self) -> &mut Model {
        &mut self.model
    }

    /// Over the monitor under the cursor.
    pub fn toggle_overview(&mut self) {
        self.overview = match self.overview {
            Some(_) => None,
            None => self.model.monitor_at(self.model.cursor),
        };
        self.overview_held = false;
        self.close_after_drop = false;
    }

    /// Closes it because of something done in it.
    fn close_overview(&mut self) {
        self.closing_into = self.overview.take();
        self.overview_held = false;
        self.close_after_drop = false;
        // What it chose is in place as it zooms into it.
        self.instant = true;
    }

    /// The mouse on the overview (T48).
    fn overview_pointer(&mut self, pointer: Pointer) {
        if !self.model.config().overlays.workspace_preview.interactive || self.overview.is_none() {
            return;
        }
        let Some(board) = &self.overview_board else {
            return;
        };
        match pointer {
            Pointer::Click(point) => {
                if self.overview_drag.is_none() {
                    self.model.overview_click(board, point);
                    self.close_overview();
                }
            }
            Pointer::DragStart(point) => {
                if let Some(id) = self.model.overview_drag(board, point)
                    && let Some(drag) = overview::drag(&self.model, board, id)
                {
                    self.overview_drag = Some(id);
                    self.drag_shown = true;
                    self.previews.overview_drag(Some(drag));
                }
            }
            Pointer::Drop(point) => {
                if let Some(id) = self.overview_drag.take() {
                    self.model.overview_drop(board, id, point);
                }
            }
            Pointer::Cancel => self.overview_drag = None,
        }
    }

    pub fn request_exit(&mut self) {
        self.exit = true;
    }

    pub fn enable_binding_mode(&mut self, name: &str) -> Result<(), String> {
        if !self
            .model
            .config()
            .binding_modes
            .iter()
            .any(|mode| mode.name == name)
        {
            return Err(format!("there is no binding mode `{name}`"));
        }
        self.binding_modes.retain(|mode| mode != name);
        self.binding_modes.push(name.to_owned());
        self.bindings_changed();
        Ok(())
    }

    pub fn disable_binding_mode(&mut self, name: &str) {
        let before = self.binding_modes.len();
        self.binding_modes.retain(|mode| mode != name);
        if self.binding_modes.len() != before {
            self.bindings_changed();
        }
    }

    /// Sends the Input thread the table now in force.
    pub fn refresh_bindings(&mut self) {
        let table = active_table(self.model.config(), &self.binding_modes, self.model.paused);
        if let Some(input) = &self.input {
            input.set_table(table);
        }
    }

    fn bindings_changed(&mut self) {
        self.refresh_bindings();
        self.publish(
            wyndow_core::ipc::proto::EventName::BindingModeChanged,
            serde_json::json!({ "newBindingModes": self.binding_mode_list() }),
        );
    }

    fn binding_mode_list(&self) -> serde_json::Value {
        let config = self.model.config();
        self.binding_modes
            .iter()
            .filter_map(|name| config.binding_modes.iter().find(|m| m.name == *name))
            .map(|mode| serde_json::json!({ "name": mode.name, "displayName": mode.display_name }))
            .collect()
    }

    /// Parses and validates the whole file before swapping it in.
    pub fn reload_config(&mut self) -> Result<(), String> {
        let (loaded, text) = match reload::load(&self.config_path) {
            Ok(loaded) => loaded,
            Err(errors) => {
                self.publish(
                    wyndow_core::ipc::proto::EventName::ConfigReloaded,
                    serde_json::json!({ "ok": false, "errors": errors }),
                );
                if self.notice.failed(&errors) {
                    self.toast = None;
                    self.sync_lasting();
                } else {
                    self.show_toast(summary("Config not reloaded", &errors), true);
                }
                return Err(format!(
                    "the config was not reloaded: {}",
                    errors.join("; ")
                ));
            }
        };
        for warning in &loaded.warnings {
            log::warn!("config: {warning}");
        }
        self.abort_swipe();
        let config = Arc::new(loaded.config);
        self.filter
            .set_follow_cursor(config.general.focus_follows_cursor);
        self.guard.hide_from_taskbar = !config.general.show_all_in_taskbar;
        self.model.set_config(config.clone());
        self.binding_modes
            .retain(|name| config.binding_modes.iter().any(|m| m.name == *name));
        self.refresh_bindings();
        self.publish(
            wyndow_core::ipc::proto::EventName::ConfigReloaded,
            serde_json::json!({ "ok": true, "warnings": loaded.warnings }),
        );
        log::info!("config reloaded");
        self.notice.clear();
        self.sync_lasting();
        // A toast about the error must not outlive it, whatever follows.
        self.toast = None;
        self.keep_config(&text);
        if loaded.warnings.is_empty() {
            self.show_toast("Config reloaded".into(), false);
        } else {
            self.show_toast(summary("Config reloaded", &loaded.warnings), true);
        }
        // Last, so that its warning is the toast that stays.
        self.sync_gestures();
        self.run_commands(&config.general.config_reload_commands, None);
        Ok(())
    }

    fn publish(&mut self, name: wyndow_core::ipc::proto::EventName, data: serde_json::Value) {
        let Some(outbox) = &self.outbox else { return };
        let mut line = None;
        for (id, client) in &self.clients {
            if client.subscriptions & name.bit() != 0 {
                let line =
                    line.get_or_insert_with(|| wyndow_core::ipc::proto::event(name, data.clone()));
                outbox.send(*id, line.clone());
            }
        }
    }

    fn pipe(&mut self, incoming: Incoming) {
        let (client, line) = match incoming {
            Incoming::Line(client, line) => (client, line),
            Incoming::Closed(client) => {
                self.clients.remove(&client);
                return;
            }
        };
        let reply = self.request(client, &line);
        if let Some(outbox) = &self.outbox {
            outbox.send(client, reply);
        }
    }

    fn request(&mut self, client: ClientId, line: &str) -> Vec<u8> {
        use wyndow_core::ipc::proto::{self, Query, Request};
        let request = match proto::parse_request(line) {
            Ok(request) => request,
            Err(message) => return proto::error(&message),
        };
        match request {
            Request::DebugWindow(handle) => {
                let hwnd = handle
                    .map(Hwnd)
                    .or_else(|| cursor::position().and_then(cursor::window_at));
                let now = self.now();
                match hwnd.and_then(|hwnd| inspect::report(&self.model, &self.history, hwnd, now)) {
                    Some(report) => proto::data(report),
                    None => proto::error("there is no such window"),
                }
            }
            Request::Command(text) => {
                #[cfg(any(debug_assertions, feature = "bench"))]
                if let Some(done) = self.debug_swipe(&text) {
                    return done
                        .then(proto::ok)
                        .unwrap_or_else(|| proto::error("expected fingers, dx, dy and frames"));
                }
                #[cfg(debug_assertions)]
                if let Some(reply) = self.debug_command(&text) {
                    return reply;
                }
                match self.client_command(&text) {
                    Ok(()) => proto::ok(),
                    Err(message) => proto::error(&message),
                }
            }
            Request::Query(query) => proto::data(match query {
                Query::Monitors => proto::monitors(&self.model),
                Query::Workspaces => proto::workspaces(&self.model),
                Query::Windows => proto::windows(&self.model),
                Query::Focused => proto::focused(&self.model),
                Query::BindingModes => {
                    serde_json::json!({ "bindingModes": self.binding_mode_list() })
                }
                Query::ConfigPath => {
                    serde_json::json!({ "configPath": self.config_path.display().to_string() })
                }
                // Parsed into a request of its own.
                Query::DebugWindow => serde_json::Value::Null,
            }),
            Request::Subscribe(events) => {
                let entry = self.clients.entry(client).or_default();
                entry.subscriptions |= events.iter().fold(0, |all, e| all | e.bit());
                proto::ok()
            }
        }
    }

    fn glazewm(&mut self, incoming: Incoming) {
        let (client, message) = match incoming {
            Incoming::Line(client, message) => (client, message),
            Incoming::Closed(client) => {
                self.glazewm_clients.remove(&client);
                return;
            }
        };
        let parsed = glazewm::parse(&message);
        // A command goes first: the other replies borrow the model.
        let ran = match parsed {
            Ok(glazewm::Request::Command(text)) => Some(self.client_command(text)),
            _ => None,
        };
        let result = match parsed {
            Ok(glazewm::Request::Subscribe(events)) => {
                *self.glazewm_clients.entry(client).or_default() |= events;
                Ok(glazewm::Data::Empty {})
            }
            Ok(glazewm::Request::Monitors) => Ok(glazewm::monitors(&self.model)),
            Ok(glazewm::Request::Command(_)) => ran.unwrap_or(Ok(())).map(|()| glazewm::Data::None),
            Err(ref error) => Err(error.clone()),
        };
        let reply = match result {
            Ok(data) => glazewm::response(&message, Ok(data)),
            Err(error) => glazewm::response(&message, Err(&error)),
        };
        if let Some(outbox) = &self.glazewm {
            outbox.send(client, reply.into_bytes());
        }
    }

    /// A command an IPC client sent, acting on the focused window.
    fn client_command(&mut self, text: &str) -> Result<(), String> {
        let command: Command = text.parse().map_err(|error| format!("{error}"))?;
        self.read_cursor();
        let result = crate::commands::run(self, &command, None);
        // The screen is up to date by the time the reply is read.
        self.apply();
        result
    }

    #[cfg(debug_assertions)]
    fn debug_command(&mut self, text: &str) -> Option<Vec<u8>> {
        match text {
            "debug-panic" => panic!("panic requested over IPC"),
            "debug-unhook" => {
                if let Some(input) = &self.input {
                    input.remove_hook_for_testing();
                }
                Some(wyndow_core::ipc::proto::ok())
            }
            _ => None,
        }
    }

    /// Puts the model's changes on screen and tells subscribers.
    pub fn apply(&mut self) {
        // A window that refuses its tile changes the layout. Bounded, so that
        // one growing with every placement cannot keep us here.
        // Under the preview nothing animates: proxies would be drawn over it.
        let animate = !std::mem::take(&mut self.instant) && self.overview.is_none();
        for _ in 0..4 {
            if !self.apply_once(animate) {
                break;
            }
        }
        let reframed = self
            .effects
            .sync(&self.model, &mut self.guard, &mut self.motion);
        if !reframed.is_empty() {
            // Its invisible borders changed with its title bar.
            for id in reframed {
                self.model.reapply(id);
            }
            self.apply_once(false);
        }
        self.sync_signs();
        self.sync_borders();
        self.sync_overview();
        if self.model.paused != self.tray_paused {
            self.tray_paused = self.model.paused;
            self.tray.set_paused(self.tray_paused);
        }
        self.record_session();
    }

    /// Brings the thick borders up to date (T35). Nothing at all with the
    /// native border.
    fn sync_borders(&mut self) {
        let focused = self.model.focused_window();
        let wanted = if self.model.config().theme.border_width.is_some() {
            let motion = &self.motion;
            borders::wanted(&self.model, |hwnd| motion.is_running(hwnd))
        } else {
            Vec::new()
        };
        // Focus raises windows: their borders must follow them up.
        let restack = focused != self.bordered_focus && !wanted.is_empty();
        self.bordered_focus = focused;
        if wanted != self.borders || restack {
            self.previews.borders(wanted.clone(), restack);
            self.borders = wanted;
        }
    }

    /// Brings the workspace preview up to date.
    fn sync_overview(&mut self) {
        let interactive = self.model.config().overlays.workspace_preview.interactive;
        if let Some(id) = self.overview_drag
            && (self.overview.is_none() || !interactive || !self.model.windows.contains_key(id))
        {
            self.overview_drag = None;
        }
        // Left as it is while a window is dragged over it.
        if self.overview_drag.is_none() {
            if std::mem::take(&mut self.close_after_drop) {
                self.close_overview();
            }
            self.show_overview();
            if std::mem::take(&mut self.drag_shown) {
                self.previews.overview_drag(None);
            }
        }
        let escape = interactive && self.shown_overview.is_some();
        if escape != self.escape_taken
            && let Some(input) = &self.input
        {
            input.take_escape(escape);
            self.escape_taken = escape;
        }
    }

    fn show_overview(&mut self) {
        let into = self.closing_into.take();
        let (wanted, board) = self
            .overview
            .filter(|_| !self.model.paused)
            .and_then(|monitor| overview::wanted(&self.model, monitor))
            .unzip();
        if wanted != self.shown_overview {
            match (&wanted, into) {
                (None, Some(monitor)) => {
                    let last = overview::wanted(&self.model, monitor).map(|(last, _)| last);
                    self.previews.close_overview(last);
                }
                _ => self.previews.overview(wanted.clone()),
            }
            self.shown_overview = wanted;
        }
        self.overview_board = board;
    }

    /// Brings the presel indicator, resize guide, pill and toast up to date.
    fn sync_signs(&mut self) {
        let timed = self.toast.as_ref().map(|(toast, _)| toast);
        let toast = timed.or(self.lasting.as_ref());
        let wanted = overlays::wanted(&self.model, &self.binding_modes, toast, self.insert_preview);
        if wanted != self.signs {
            self.previews.signs(wanted.clone());
            self.signs = wanted;
        }
    }

    /// Shows a message in the corner for a while, if `overlays.toasts` has it.
    fn show_toast(&mut self, text: String, error: bool) {
        let overlays = &self.model.config().overlays;
        let wanted = match overlays.toasts {
            Toasts::All => true,
            Toasts::Errors => error,
            Toasts::None => false,
        };
        if wanted {
            self.time_toast(text, error);
        }
    }

    /// Shows a message for the toast's time, whatever `overlays.toasts` says.
    fn time_toast(&mut self, text: String, error: bool) {
        let timeout = self.model.config().theme.toast_timeout;
        let until = self.now() + u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX);
        self.toast = Some((Toast { text, error }, until));
    }

    /// True if a window turned out larger than asked.
    fn apply_once(&mut self, animate: bool) -> bool {
        let preselected = self.model.presel().is_some();
        let effects = self.model.commit();
        if self.disturbs_swipe(&effects) {
            self.abort_swipe();
        }
        if preselected && self.model.presel().is_none() {
            log::debug!("presel dropped: the focus moved to another window");
        }
        let mut changes = Vec::new();
        self.placed.clear();
        // Made before the scratchpad's windows are raised over it.
        let covered = self.sync_backdrop(animate && !self.model.paused);
        let jobs = self.motion.start(
            &self.model,
            &effects,
            animate && !self.model.paused,
            &mut self.guard,
        );
        let job = |hwnd: Hwnd| jobs.iter().find(|job| job.hwnd == hwnd);
        // Asked for after the proxies are moving: the shell can take 15 ms.
        let mut focus = None;
        // Windows whose job these effects overtake, shown once placed.
        let mut overtaken = Vec::new();
        let filter = &self.filter;
        for effect in effects {
            if !matches!(effect, Effect::Place(..)) {
                flush(&mut self.batch, filter, &mut self.placed);
            }
            match effect {
                // The Animator moves these itself.
                Effect::Place(hwnd, Placement::Rect(_))
                    if job(hwnd).is_some_and(|job| job.direct) => {}
                Effect::Place(hwnd, Placement::Rect(rect)) => {
                    // Nor one on its way out of view: it keeps sliding.
                    let leaving = matches!(
                        self.motion.running_kind(hwnd),
                        Some(wyndow_core::anim::Kind::Close | wyndow_core::anim::Kind::SwitchOut)
                    );
                    if job(hwnd).is_none() && !leaving {
                        overtaken.push(hwnd);
                    }
                    if let Some(queued) = self.batch.push(hwnd, rect) {
                        trace::record(trace::Kind::Place, hwnd.0 as u64);
                        filter.expect(hwnd, queued.outer);
                        self.placed_at.insert(hwnd, Instant::now());
                        self.placed.push((hwnd, queued.outer, rect));
                    }
                }
                Effect::Place(hwnd, Placement::Maximized) => {
                    if self.motion.finish(hwnd, &mut self.guard) {
                        window::close(hwnd);
                    }
                    window::maximize(hwnd);
                }
                Effect::Place(hwnd, Placement::Minimized) => {
                    if self.motion.finish(hwnd, &mut self.guard) {
                        window::close(hwnd);
                    }
                    window::minimize(hwnd);
                }
                // Shown at the end of its job.
                Effect::Uncloak(hwnd) if job(hwnd).is_some() || self.motion.is_closing(hwnd) => {}
                Effect::Uncloak(hwnd) => {
                    if self.motion.finish(hwnd, &mut self.guard) {
                        window::close(hwnd);
                    }
                    self.guard.uncloak(hwnd);
                }
                // Hidden already, as its job began.
                Effect::Cloak(hwnd) if job(hwnd).is_some() => {}
                Effect::Cloak(hwnd) => {
                    if self.motion.drop_job(hwnd) {
                        window::close(hwnd);
                    }
                    self.guard.cloak(hwnd);
                }
                Effect::SetOnTop(hwnd, on_top) => self.guard.set_topmost(hwnd, on_top),
                Effect::Focus(target) => {
                    focus = Some(target.unwrap_or_else(window::desktop));
                }
                Effect::CursorTo(point) => cursor::set_position(point),
                Effect::TooSmallTile(hwnd) => log::warn!(
                    "{:#x} cannot be as small as its tile; it floats now",
                    hwnd.0
                ),
                Effect::Event(change) => changes.push(change),
            }
        }
        flush(&mut self.batch, filter, &mut self.placed);
        if covered {
            self.raise_scratchpad();
        }
        for hwnd in overtaken {
            if self.motion.finish(hwnd, &mut self.guard) {
                window::close(hwnd);
            }
        }
        self.sync_previews(None);
        if !jobs.is_empty() {
            self.motion.go();
            trace::record(trace::Kind::Go, 0);
        }
        // Asking again costs 15 ms or more on a window just opened, which
        // usually has the focus already.
        if let Some(target) = focus.filter(|target| window::foreground() != *target) {
            shell::focus(target);
        }
        let refused = self.check_sizes();
        self.publish_glazewm(&changes);
        if !self.clients.is_empty() {
            for change in changes {
                if let Some((name, data)) =
                    wyndow_core::ipc::proto::model_event(&self.model, &change)
                {
                    self.publish(name, data);
                }
            }
        }
        refused
    }

    fn publish_glazewm(&self, changes: &[ModelEvent]) {
        let Some(outbox) = &self.glazewm else { return };
        if self.glazewm_clients.is_empty() {
            return;
        }
        for name in glazewm::events(changes) {
            let message = glazewm::event(name).into_bytes();
            for (id, events) in &self.glazewm_clients {
                if events & name.bit() != 0 {
                    outbox.send(*id, message.clone());
                }
            }
        }
    }

    /// Records the windows of the last batch that stayed larger than asked.
    fn check_sizes(&mut self) -> bool {
        let mut refused = false;
        for &(hwnd, outer, target) in &self.placed {
            // A hung window moves when it wakes.
            if window::is_hung(hwnd) {
                continue;
            }
            let Some(now) = window::window_rect(hwnd) else {
                continue;
            };
            if now.w > outer.w || now.h > outer.h {
                let actual = (target.w + now.w - outer.w, target.h + now.h - outer.h);
                log::debug!(
                    "{:#x} stays {actual:?} when asked for {:?}",
                    hwnd.0,
                    (target.w, target.h)
                );
                if self.model.placed_larger(hwnd, (target.w, target.h), actual) {
                    refused = true;
                    let now = u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX);
                    self.history.record(hwnd, now, What::TooLarge, actual);
                }
            }
        }
        refused
    }
}

/// The monitors, named from `names`, which is read again only when it is not of
/// these monitors.
fn named_monitors(names: &mut monitor::Identities) -> Vec<MonitorInfo> {
    let mut found = monitor::monitors();
    if !names.apply(&mut found) {
        *names = monitor::Identities::read();
        names.apply(&mut found);
    }
    found
}

/// Applies the batch, noting the moves it had to correct.
fn flush(batch: &mut Batch, filter: &Filter, placed: &mut [(Hwnd, Rect, Rect)]) {
    batch.apply(|corrected| {
        filter.expect(corrected.hwnd, corrected.outer);
        if let Some(entry) = placed.iter_mut().find(|entry| entry.0 == corrected.hwnd) {
            entry.1 = corrected.outer;
        }
    });
}

/// In whatever edits it, else Notepad: `.yaml` often has no program.
fn open_file(path: &std::path::Path) {
    let file = path.display().to_string();
    let folder = path.parent().unwrap_or(path);
    if shell::execute(&file, "", folder).is_err()
        && let Err(error) = shell::execute("notepad.exe", &format!("\"{file}\""), folder)
    {
        log::warn!("cannot open {file}: {error}");
    }
}

fn identity(hwnd: Hwnd) -> Option<(u32, u64)> {
    let pid = window::process_id(hwnd);
    Some((pid, window::process_start_time(pid)?))
}

pub fn shell_exec(line: &str) {
    let line = shell::expand_environment(line);
    let Some((program, arguments)) =
        wyndow_core::command::split_program(&line, |path| std::path::Path::new(path).is_file())
    else {
        log::warn!("shell-exec: cannot find the program in `{line}`");
        return;
    };
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let directory = home.unwrap_or_else(|| PathBuf::from("."));
    if let Err(error) = shell::execute(&program, &arguments, &directory) {
        log::warn!("shell-exec `{program}`: {error}");
    }
}
