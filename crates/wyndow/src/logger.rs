//! `%LOCALAPPDATA%\wyndow\wyndow.log`, rotated at 1 MB (D22). Window titles are
//! only ever logged at `debug`.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use log::{LevelFilter, Log, Metadata, Record};

const LIMIT: u64 = 1024 * 1024;

struct Sink {
    file: File,
    written: u64,
}

struct Logger {
    path: PathBuf,
    sink: Mutex<Option<Sink>>,
}

impl Logger {
    fn open(&self) -> Option<Sink> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .ok()?;
        let written = file.metadata().map_or(0, |data| data.len());
        Some(Sink { file, written })
    }
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= log::max_level()
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = format!(
            "{} {:5} {}: {}\n",
            wyndow_platform::process::timestamp(),
            record.level(),
            record.target(),
            record.args()
        );
        let mut sink = self.sink.lock().unwrap_or_else(PoisonError::into_inner);
        if sink.as_ref().is_some_and(|sink| sink.written >= LIMIT) {
            *sink = None;
            let _ = fs::rename(&self.path, self.path.with_extension("log.1"));
        }
        if sink.is_none() {
            *sink = self.open();
        }
        if let Some(sink) = sink.as_mut()
            && sink.file.write_all(line.as_bytes()).is_ok()
        {
            sink.written += line.len() as u64;
        }
    }

    // Every line is written through to the file.
    fn flush(&self) {}
}

pub fn init(verbose: bool) {
    let Some(folder) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else {
        return;
    };
    let folder = folder.join("wyndow");
    if fs::create_dir_all(&folder).is_err() {
        return;
    }
    let logger = Box::new(Logger {
        path: folder.join("wyndow.log"),
        sink: Mutex::new(None),
    });
    if log::set_boxed_logger(logger).is_ok() {
        log::set_max_level(if verbose {
            LevelFilter::Debug
        } else {
            LevelFilter::Info
        });
    }
}
