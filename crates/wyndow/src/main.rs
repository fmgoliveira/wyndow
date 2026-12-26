//! `wyndow.exe`: the window manager and its CLI client.

// No console flashes on start. The CLI path attaches to the parent console.
#![windows_subsystem = "windows"]

mod animator;
mod borders;
mod cli;
mod commands;
mod core;
mod effects;
mod history;
mod inspect;
mod logger;
mod motion;
mod overlays;
mod overview;
mod previews;
mod reload;
mod trace;

use std::io::Write;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use wyndow_core::bindings::active_table;
use wyndow_core::config;
use wyndow_core::config::fallback::{self, Source, Startup};
use wyndow_core::config::path::FirstRun;
use wyndow_core::event::Event;
use wyndow_platform::hooks::{Filter, Hooks};
use wyndow_platform::input::{Fired, Input};
use wyndow_platform::preview::Previews;
use wyndow_platform::timer::Timer;
use wyndow_platform::tray::Tray;
use wyndow_platform::{fs_watch, monitor, pipe, process, restore, session, socket, wait, window};

use crate::animator::Animator;
use crate::core::{Core, Message};

/// How long the config must be left alone before it is read again (T20).
const DEBOUNCE: Duration = Duration::from_millis(100);

/// GlazeWM's port, where Nutch looks (D17).
const GLAZEWM_PORT: u16 = 6123;

const USAGE: &str = "usage: wyndow [--config <path>] [--verbose]
       wyndow command <command...>
       wyndow query <monitors|workspaces|windows|focused|binding_modes|config_path>
       wyndow subscribe <event...>
       wyndow debug window [--hwnd <n>]
       wyndow recover
       wyndow schema
       wyndow --version | -V";

const VERSION: &str = concat!("wyndow ", env!("CARGO_PKG_VERSION"), "\n");

fn asks_for_version(arguments: &[String]) -> bool {
    matches!(arguments, [only] if only == "--version" || only == "-V")
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    process::attach_parent_console();
    // Before anything else: it must answer whether or not Wyndow is running.
    if asks_for_version(&arguments) {
        return print(VERSION);
    }
    match arguments.first().map(String::as_str) {
        Some("command") => cli::command(&arguments[1..]),
        Some("query") => cli::query(&arguments[1..]),
        Some("subscribe") => cli::subscribe(&arguments[1..]),
        Some("debug") => cli::debug(&arguments[1..]),
        Some("schema") => print(&config::schema::json()),
        Some("recover") => recover(),
        _ => match Options::parse(&arguments) {
            Some(options) => run(options),
            None => fail(USAGE),
        },
    }
}

fn print(text: &str) -> ExitCode {
    match std::io::stdout().write_all(text.as_bytes()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

fn report(message: &str) -> ExitCode {
    log::error!("{message}");
    let _ = writeln!(std::io::stderr(), "{message}");
    ExitCode::FAILURE
}

/// A start that cannot go on: a message box says why when nothing reads stderr
/// (T43). CLI subcommands use `report`.
fn fail(message: &str) -> ExitCode {
    let code = report(message);
    if !process::has_stderr() {
        process::error_box(message);
    }
    code
}

#[derive(Default)]
struct Options {
    config: Option<PathBuf>,
    verbose: bool,
}

impl Options {
    fn parse(arguments: &[String]) -> Option<Options> {
        let mut options = Options::default();
        let mut rest = arguments.iter();
        while let Some(argument) = rest.next() {
            match argument.as_str() {
                "--verbose" => options.verbose = true,
                "--config" => options.config = Some(rest.next()?.into()),
                _ => return None,
            }
        }
        Some(options)
    }
}

/// Shows the windows a killed instance left hidden, without starting.
fn recover() -> ExitCode {
    let Some(_instance) = process::single_instance() else {
        return report("wyndow is running; use `wyndow command wm-exit` instead");
    };
    let Some(path) = restore::default_path() else {
        return report("LOCALAPPDATA is not set");
    };
    match restore::restore_all(&path) {
        Ok(count) => print(&format!("restored {count} window(s)\n")),
        Err(error) => report(&format!("{}: {error}", path.display())),
    }
}

struct Read {
    startup: Startup,
    path: PathBuf,
    /// Where its last good copy goes.
    copy: PathBuf,
    /// What the first run did, and the toast saying so.
    first_run: Option<(FirstRun, String)>,
}

/// Reads the config. One that cannot be used gives way to its last good copy
/// in `data`, or to the defaults (T43).
fn load_config(argument: Option<PathBuf>, data: &Path) -> Result<Read, String> {
    let home = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .ok_or("USERPROFILE is not set")?;
    let found = config::path::resolve(
        argument.as_deref(),
        std::env::var_os("WYNDOW_CONFIG"),
        &home,
    );
    let done = config::path::first_run(&found, &home).unwrap_or_else(|error| {
        log::warn!("first run: {error}");
        FirstRun::Nothing
    });
    match &done {
        FirstRun::Copied(source) => {
            log::info!("copied {} to {}", source.display(), found.path.display());
        }
        FirstRun::Created => log::info!("created {}", found.path.display()),
        FirstRun::NotCreated { error, .. } => {
            log::error!("cannot create {}: {error}", found.path.display());
        }
        FirstRun::Unreadable { source, error } => {
            log::error!("cannot read {}: {error}", source.display());
        }
        FirstRun::Nothing => {}
    }
    let source = match &done {
        FirstRun::NotCreated { text, .. } => match std::str::from_utf8(text) {
            Ok(text) => Source::Text(text.to_owned()),
            Err(error) => Source::Unreadable(error.to_string()),
        },
        FirstRun::Unreadable { .. } => Source::NoFile,
        _ => match std::fs::read_to_string(&found.path) {
            Ok(text) => Source::Text(text),
            // Nothing was written here either: all defaults.
            Err(error) if found.is_default && error.kind() == std::io::ErrorKind::NotFound => {
                log::warn!("{} does not exist; using defaults", found.path.display());
                Source::NoFile
            }
            Err(error) => Source::Unreadable(format!("{}: {error}", found.path.display())),
        },
    };
    let first_run = done.toast(&found.path, &home).map(|text| (done, text));
    let full = std::path::absolute(&found.path).unwrap_or_else(|_| found.path.clone());
    let copy = fallback::copy_path(data, &full);
    let mut startup = fallback::choose(source, || std::fs::read_to_string(&copy).ok());
    // Only a file's text is kept, not one run from memory.
    if matches!(first_run, Some((FirstRun::NotCreated { .. }, _))) {
        startup.keep = None;
    }
    if let Some((instead, errors)) = &startup.fallback {
        log::error!(
            "{}: {}; using {instead:?}",
            found.path.display(),
            errors.join("; ")
        );
    }
    for warning in &startup.loaded.warnings {
        log::warn!("config: {warning}");
    }
    Ok(Read {
        startup,
        path: found.path,
        copy,
        first_run,
    })
}

/// The Events thread: hooks, broadcast messages and IPC on one wait.
struct Events {
    thread: u32,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Events {
    #[allow(clippy::too_many_arguments)]
    fn spawn(
        messages: Sender<Message>,
        filter: Filter,
        server: Option<pipe::Setup>,
        glazewm: Option<pipe::Setup>,
        record: PathBuf,
        timer: Timer,
        config: PathBuf,
        previews: Previews,
        tray: Tray,
    ) -> Result<Events, String> {
        let (ready, started) = crossbeam_channel::bounded(1);
        let join = std::thread::Builder::new()
            .name("events".into())
            .spawn(move || {
                process::raise_thread_priority();
                let sender = messages.clone();
                let hooks = Hooks::install(
                    filter,
                    Box::new(move |event| {
                        // The process may end as soon as this returns.
                        if event == Event::EndSession
                            && let Err(error) = restore::restore_all(&record)
                        {
                            log::error!("restore at logoff: {error}");
                        }
                        if let Event::Shown(hwnd) = event {
                            trace::record(trace::Kind::Shown, hwnd.0 as u64);
                        }
                        trace::record(trace::Kind::Event, 0);
                        let _ = sender.send(Message::Event(event));
                    }),
                    window::enum_top_level(),
                );
                let hooks = match hooks {
                    Ok(hooks) => hooks,
                    Err(error) => {
                        let _ = ready.send(Err(error.to_string()));
                        return;
                    }
                };
                let mut registry = wait::Registry::default();
                let changed = messages.clone();
                let watched = fs_watch::watch(&mut registry, &config, DEBOUNCE, move || {
                    let _ = changed.send(Message::Event(Event::ConfigChanged));
                });
                if let Err(error) = watched {
                    log::warn!("{} is not watched: {error}", config.display());
                }
                let picked = messages.clone();
                let icon = tray.install(move |action| {
                    let _ = picked.send(Message::Event(Event::Tray(action)));
                });
                let clicked = messages.clone();
                let pointed = messages.clone();
                previews.register(
                    &mut registry,
                    move |hwnd| {
                        let _ = clicked.send(Message::Event(Event::PreviewClicked(hwnd)));
                    },
                    move |pointer| {
                        let _ = pointed.send(Message::Event(Event::Overview(pointer)));
                    },
                );
                let fired = messages.clone();
                timer.register(&mut registry, move || {
                    let _ = fired.send(Message::Event(Event::Timer));
                });
                if let Some(setup) = glazewm {
                    let sender = messages.clone();
                    let served = socket::serve(
                        &mut registry,
                        setup,
                        (Ipv4Addr::LOCALHOST, GLAZEWM_PORT).into(),
                        Box::new(move |incoming| {
                            let _ = sender.send(Message::Glazewm(incoming));
                        }),
                    );
                    if let Err(error) = served {
                        log::error!(
                            "no GlazeWM IPC on port {GLAZEWM_PORT} (is GlazeWM running?): {error}"
                        );
                    }
                }
                if let Some(setup) = server {
                    let served = pipe::serve(
                        &mut registry,
                        setup,
                        pipe::NAME,
                        Box::new(move |incoming| {
                            let _ = messages.send(Message::Pipe(incoming));
                        }),
                    );
                    if let Err(error) = served {
                        log::error!("no IPC pipe: {error}");
                    }
                }
                let _ = ready.send(Ok(process::current_thread_id()));
                if let Err(error) = wait::run(registry) {
                    log::error!("events thread: {error}");
                }
                drop(icon);
                drop(hooks);
            })
            .map_err(|error| error.to_string())?;
        let thread = started.recv().map_err(|error| error.to_string())??;
        Ok(Events {
            thread,
            join: Some(join),
        })
    }
}

impl Drop for Events {
    fn drop(&mut self) {
        if process::post_quit(self.thread)
            && let Some(join) = self.join.take()
        {
            let _ = join.join();
        }
    }
}

/// The way from Core to one of the IPC servers, if it is turned on.
fn channel(wanted: bool, what: &str) -> (Option<pipe::Outbox>, Option<pipe::Setup>) {
    match wanted.then(pipe::channel) {
        Some(Ok((outbox, setup))) => (Some(outbox), Some(setup)),
        Some(Err(error)) => {
            log::error!("no {what}: {error}");
            (None, None)
        }
        None => (None, None),
    }
}

fn run(options: Options) -> ExitCode {
    let Some(_instance) = process::single_instance() else {
        return fail("Wyndow is already running. Use its icon in the notification area.");
    };
    trace::record(trace::Kind::Main, 0);
    logger::init(options.verbose);
    monitor::set_dpi_aware();
    log::info!("wyndow {} starting", env!("CARGO_PKG_VERSION"));

    let Some(record) = restore::default_path() else {
        return fail("LOCALAPPDATA is not set");
    };
    // Before anything else: put back what a killed instance left hidden.
    let guard = match restore::Guard::open(&record) {
        Ok(guard) => guard,
        Err(error) => return fail(&format!("{}: {error}", record.display())),
    };
    // From here on, no way out leaves a window hidden. `panic = "abort"` runs
    // this hook before the process ends.
    let for_panic = record.clone();
    std::panic::set_hook(Box::new(move |info| {
        let restored = restore::restore_all(&for_panic);
        log::error!("{info}; restored {restored:?}");
    }));
    let for_interrupt = record.clone();
    process::on_interrupt(move || {
        let _ = restore::restore_all(&for_interrupt);
    });

    // Which window was on which workspace (T42). Mapped when first used.
    let session = session::default_path().map(session::Record::new);

    // The restore record's folder, which also holds the last good config.
    let data = record.parent().map(Path::to_path_buf).unwrap_or_default();
    let Read {
        startup,
        path: config_path,
        copy,
        first_run,
    } = match load_config(options.config, &data) {
        Ok(read) => read,
        Err(error) => return fail(&error),
    };
    let config = Arc::new(startup.loaded.config);

    let (messages, receiver): (Sender<Message>, Receiver<Message>) =
        crossbeam_channel::bounded(4096);
    let filter = Filter::new();
    let (outbox, server) = channel(config.ipc.pipe, "IPC pipe");
    let (glazewm_outbox, glazewm) = channel(config.ipc.glazewm_compat, "GlazeWM IPC");
    let timer = match Timer::new() {
        Ok(timer) => timer,
        Err(error) => return fail(&format!("cannot create a timer: {error}")),
    };
    let previews = match Previews::new() {
        Ok(previews) => previews,
        Err(error) => return fail(&format!("cannot create an event: {error}")),
    };
    let tray = Tray::default();
    // Hooks go in before the windows are listed, so none is missed.
    let events = match Events::spawn(
        messages.clone(),
        filter.clone(),
        server,
        glazewm,
        record,
        timer.clone(),
        config_path.clone(),
        previews.clone(),
        tray.clone(),
    ) {
        Ok(events) => events,
        Err(error) => return fail(&format!("cannot install the window hooks: {error}")),
    };

    let finished = messages.clone();
    let animator = Animator::new(
        Arc::new(move |done| finished.try_send(Message::AnimDone(done)).is_ok()),
        filter.clone(),
    );
    let mut core = Core::new(
        config.clone(),
        config_path,
        guard,
        session,
        filter,
        outbox,
        timer,
        previews,
        tray,
    );
    core.attach_animator(animator);
    core.started(copy, startup.fallback.as_ref());
    if let Some((done, text)) = first_run {
        core.first_run(&done, text);
    }
    if let Some(outbox) = glazewm_outbox {
        core.attach_glazewm(outbox);
    }
    let bound = messages.clone();
    let input = Input::spawn(
        active_table(&config, &[], false),
        Box::new(move |fired| {
            // The hook must not block: a full queue drops the key press.
            let _ = match fired {
                Fired::Commands(commands) => {
                    trace::record(trace::Kind::Hotkey, 0);
                    bound.try_send(Message::Bound(commands.clone()))
                }
                Fired::Held(commands) => bound.try_send(Message::Held(commands.clone())),
                Fired::Released => bound.try_send(Message::Released),
                Fired::Escape => bound.try_send(Message::Escape),
                Fired::Swipe(swipe) => bound.try_send(Message::Swipe(swipe)),
            };
        }),
    );
    match input {
        Ok(input) => core.attach_input(input),
        Err(error) => {
            // Nobody will read the queue: let the Events thread end before
            // a message box waits for the user.
            drop(receiver);
            drop(events);
            return fail(&format!("cannot install the keyboard hook: {error}"));
        }
    }
    // This is the Core thread; the startup commands' processes do not inherit it.
    process::raise_thread_priority();
    core.adopt_existing();
    trace::record(trace::Kind::LaidOut, 0);
    // After the first layout, so that it costs the start nothing.
    if let Some(text) = &startup.keep {
        core.keep_config(text);
    }
    core.run(&receiver);
    drop(events);
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments(words: &[&str]) -> Vec<String> {
        words.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn only_a_lone_version_flag_asks_for_the_version() {
        assert!(asks_for_version(&arguments(&["--version"])));
        assert!(asks_for_version(&arguments(&["-V"])));
        for other in [
            &[][..],
            &["-v"],
            &["--verbose"],
            &["--version", "--verbose"],
            &["command", "--version"],
        ] {
            assert!(!asks_for_version(&arguments(other)), "{other:?}");
        }
    }
}
