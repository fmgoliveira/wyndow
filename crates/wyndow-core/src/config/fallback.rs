//! What Wyndow starts with when the config cannot be used (T43, D53): the last
//! one that loaded, else the built-in defaults. Also the text of the toast that
//! stands until a config loads.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::{Loaded, load};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fallback {
    LastGood,
    Defaults,
}

/// What reading the config file gave.
#[derive(Debug)]
pub enum Source {
    Text(String),
    /// The default path does not exist: not an error.
    NoFile,
    /// It could not be read, or a file that was named is missing.
    Unreadable(String),
}

#[derive(Debug)]
pub struct Startup {
    pub loaded: Loaded,
    /// The text to keep as the last good copy.
    pub keep: Option<String>,
    /// What is running instead of the file, and what is wrong with the file.
    pub fallback: Option<(Fallback, Vec<String>)>,
}

/// `copy` reads the last good copy; it is only called when the file is no use.
pub fn choose(source: Source, copy: impl FnOnce() -> Option<String>) -> Startup {
    let errors = match source {
        Source::Text(text) => match load(&text) {
            Ok(loaded) => {
                return Startup {
                    loaded,
                    keep: Some(text),
                    fallback: None,
                };
            }
            Err(error) => error.errors.iter().map(ToString::to_string).collect(),
        },
        Source::NoFile => {
            return Startup {
                loaded: defaults(),
                keep: None,
                fallback: None,
            };
        }
        Source::Unreadable(error) => vec![error],
    };
    // A copy that no longer loads, after an upgrade say, counts as none.
    let (loaded, fallback) = match copy().and_then(|text| load(&text).ok()) {
        Some(loaded) => (loaded, Fallback::LastGood),
        None => (defaults(), Fallback::Defaults),
    };
    Startup {
        loaded,
        keep: None,
        fallback: Some((fallback, errors)),
    }
}

fn defaults() -> Loaded {
    load("").expect("an empty config loads")
}

/// A toast's one line: the first of the messages, and how many more.
pub fn summary(what: &str, messages: &[String]) -> String {
    match messages {
        [] => what.to_owned(),
        [only] => format!("{what}: {only}"),
        [first, rest @ ..] => format!("{what}: {first} (+{} more)", rest.len()),
    }
}

/// The toast that stands from a failed start until a config loads. It has no
/// `Fallback` when what runs is a text that could not be written (T44).
#[derive(Debug, Default)]
pub struct Notice(Option<(Option<Fallback>, String)>);

impl Notice {
    pub fn new(fallback: Option<&(Fallback, Vec<String>)>) -> Notice {
        Notice(fallback.map(|(fallback, errors)| (Some(*fallback), text(*fallback, errors))))
    }

    /// A notice with its own text. `instead` is what runs, if it is a fallback.
    pub fn saying(instead: Option<Fallback>, text: String) -> Notice {
        Notice(Some((instead, text)))
    }

    /// A reload failed. True if this notice stands and now says why.
    pub fn failed(&mut self, errors: &[String]) -> bool {
        match &mut self.0 {
            Some((Some(fallback), line)) => {
                *line = text(*fallback, errors);
                true
            }
            _ => false,
        }
    }

    /// A config loaded.
    pub fn clear(&mut self) {
        self.0 = None;
    }

    pub fn text(&self) -> Option<&str> {
        self.0.as_ref().map(|(_, line)| line.as_str())
    }

    pub fn on_defaults(&self) -> bool {
        matches!(self.0, Some((Some(Fallback::Defaults), _)))
    }
}

fn text(fallback: Fallback, errors: &[String]) -> String {
    let what = match fallback {
        Fallback::LastGood => "Config error, using the last good one",
        Fallback::Defaults => "Config error, using defaults",
    };
    summary(what, errors)
}

/// 64-bit FNV-1a.
pub fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// `<folder>\last-good-<hash>.yaml` for the config at `full_path`. One per path,
/// so that `--config` files do not mix; Windows paths ignore case.
pub fn copy_path(folder: &Path, full_path: &Path) -> PathBuf {
    let hash = fnv1a(full_path.to_string_lossy().to_lowercase().as_bytes());
    folder.join(format!("last-good-{hash:016x}.yaml"))
}

/// Writes the last good copy, if it differs, so that a reader never sees half.
pub fn keep(copy: &Path, text: &str) -> io::Result<()> {
    if fs::read(copy).is_ok_and(|old| old == text.as_bytes()) {
        return Ok(());
    }
    if let Some(folder) = copy.parent() {
        fs::create_dir_all(folder)?;
    }
    let temporary = copy.with_extension("tmp");
    fs::write(&temporary, text)?;
    fs::rename(&temporary, copy)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "workspaces: [{ name: \"file\" }]";
    const COPY: &str = "workspaces: [{ name: \"copy\" }]";
    const BAD: &str = "gaps: { inner_gap: wide }";

    fn first_workspace(startup: &Startup) -> Option<&str> {
        startup
            .loaded
            .config
            .workspaces
            .first()
            .map(|w| w.name.as_str())
    }

    #[test]
    fn a_good_file_is_used_and_the_copy_is_not_read() {
        for copy in [Some(COPY), Some(BAD), None] {
            let mut read = false;
            let startup = choose(Source::Text(GOOD.into()), || {
                read = true;
                copy.map(str::to_owned)
            });
            assert!(!read);
            assert_eq!(first_workspace(&startup), Some("file"));
            assert_eq!(startup.keep.as_deref(), Some(GOOD));
            assert!(startup.fallback.is_none());
        }
    }

    #[test]
    fn a_missing_default_file_is_not_an_error() {
        for copy in [Some(COPY), Some(BAD), None] {
            let startup = choose(Source::NoFile, || copy.map(str::to_owned));
            assert!(startup.fallback.is_none());
            assert!(startup.keep.is_none());
            assert_ne!(first_workspace(&startup), Some("copy"));
        }
    }

    #[test]
    fn a_bad_or_unreadable_file_falls_back() {
        let sources: [fn() -> Source; 2] = [
            || Source::Text(BAD.into()),
            || Source::Unreadable("x.yaml: not found".into()),
        ];
        for source in sources {
            for (copy, expected) in [
                (Some(COPY), Fallback::LastGood),
                (Some(BAD), Fallback::Defaults),
                (None, Fallback::Defaults),
            ] {
                let startup = choose(source(), || copy.map(str::to_owned));
                let (fallback, errors) = startup.fallback.as_ref().unwrap();
                assert_eq!(*fallback, expected);
                assert!(!errors.is_empty());
                assert!(startup.keep.is_none(), "the copy must not be overwritten");
                assert_eq!(
                    first_workspace(&startup) == Some("copy"),
                    expected == Fallback::LastGood
                );
            }
        }
    }

    #[test]
    fn toast_text() {
        let one = vec!["gaps: bad".to_owned()];
        let three = vec!["a: x".to_owned(), "b".to_owned(), "c".to_owned()];
        assert_eq!(
            Notice::new(Some(&(Fallback::LastGood, one))).text(),
            Some("Config error, using the last good one: gaps: bad")
        );
        assert_eq!(
            Notice::new(Some(&(Fallback::Defaults, three))).text(),
            Some("Config error, using defaults: a: x (+2 more)")
        );
    }

    #[test]
    fn a_failed_reload_replaces_the_notice_and_a_good_one_clears_it() {
        let mut notice = Notice::new(Some(&(Fallback::Defaults, vec!["old".into()])));
        assert!(notice.on_defaults());
        assert!(notice.failed(&["new".into()]));
        assert_eq!(notice.text(), Some("Config error, using defaults: new"));
        assert!(notice.on_defaults());
        notice.clear();
        assert_eq!(notice.text(), None);
        assert!(!notice.on_defaults());
        // After a good start a failed reload is not this notice's business.
        assert!(!notice.failed(&["later".into()]));
        assert_eq!(notice.text(), None);
    }

    #[test]
    fn a_plain_notice_stands_until_a_config_loads() {
        let mut notice = Notice::saying(None, "Could not create x".into());
        assert!(!notice.on_defaults());
        assert!(!notice.failed(&["new".into()]));
        assert_eq!(notice.text(), Some("Could not create x"));
        notice.clear();
        assert_eq!(notice.text(), None);
        let notice = Notice::saying(Some(Fallback::Defaults), "Could not read y".into());
        assert!(notice.on_defaults());
    }

    #[test]
    fn copy_names() {
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
        let folder = Path::new("data");
        let name = copy_path(folder, Path::new("a"));
        assert_eq!(name, folder.join("last-good-af63dc4c8601ec8c.yaml"));
        assert_eq!(copy_path(folder, Path::new("A")), name);
        assert_ne!(copy_path(folder, Path::new("b")), name);
    }

    #[test]
    fn keeps_the_copy() {
        let folder = std::env::temp_dir().join(format!("wyndow-test-keep-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let copy = folder.join("last-good-0.yaml");
        keep(&copy, "one").unwrap();
        assert_eq!(fs::read_to_string(&copy).unwrap(), "one");
        keep(&copy, "two").unwrap();
        assert_eq!(fs::read_to_string(&copy).unwrap(), "two");
        assert!(!copy.with_extension("tmp").exists());
        fs::remove_dir_all(&folder).unwrap();
    }
}
