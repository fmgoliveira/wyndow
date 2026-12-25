//! Where the config lives (D13), and the one-time first run: GlazeWM's file is
//! copied, else the example is written (D54).

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Eq)]
pub struct ConfigPath {
    pub path: PathBuf,
    /// True when neither `--config` nor `WYNDOW_CONFIG` named it.
    pub is_default: bool,
}

/// `--config`, then `WYNDOW_CONFIG`, then `<home>\.config\wyndow\config.yaml`.
pub fn resolve(argument: Option<&Path>, env: Option<OsString>, home: &Path) -> ConfigPath {
    let named = argument
        .map(Path::to_path_buf)
        .or_else(|| env.filter(|value| !value.is_empty()).map(PathBuf::from));
    match named {
        Some(path) => ConfigPath {
            path,
            is_default: false,
        },
        None => ConfigPath {
            path: home.join(".config").join("wyndow").join("config.yaml"),
            is_default: true,
        },
    }
}

/// `docs/examples/config.yaml`, which the installer also ships.
pub const EXAMPLE: &str = include_str!("../../../../docs/examples/config.yaml");

/// What the first run did.
#[derive(Debug)]
pub enum FirstRun {
    /// GlazeWM's config was copied from here.
    Copied(PathBuf),
    /// The example was written.
    Created,
    /// The config could not be written: run `text`, which is GlazeWM's file or
    /// the example, from memory.
    NotCreated { text: Vec<u8>, error: io::Error },
    /// GlazeWM has a config that cannot be read. Nothing was written.
    Unreadable { source: PathBuf, error: io::Error },
    /// There is a config already, or another one was named.
    Nothing,
}

impl FirstRun {
    /// What to tell the user in a toast.
    pub fn toast(&self, config: &Path, home: &Path) -> Option<String> {
        let path = tilde(config, home);
        match self {
            FirstRun::Copied(_) => Some(format!("Copied your GlazeWM config to {path}.")),
            FirstRun::Created => Some(format!(
                "Created {path}. Hold Win for the overview; the tray icon opens the config."
            )),
            FirstRun::NotCreated { error, .. } => Some(format!("Could not create {path}: {error}")),
            FirstRun::Unreadable { source, error } => {
                Some(format!("Could not read {}: {error}", tilde(source, home)))
            }
            FirstRun::Nothing => None,
        }
    }
}

/// `path` with the user's folder shown as `~`.
fn tilde(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => Path::new("~").join(rest).display().to_string(),
        Err(_) => path.display().to_string(),
    }
}

/// With no file at the default path, copies GlazeWM's config there, or writes
/// the example if there is none. Only reads GlazeWM's file.
pub fn first_run(config: &ConfigPath, home: &Path) -> io::Result<FirstRun> {
    if !config.is_default || config.path.try_exists()? {
        return Ok(FirstRun::Nothing);
    }
    let source = home.join(".glzr").join("glazewm").join("config.yaml");
    // An error here or in the read is not "no GlazeWM config": writing the
    // example would pass over the file the user has.
    let glazewm = match source.try_exists() {
        Ok(false) => None,
        Ok(true) => Some(fs::read(&source)),
        Err(error) => Some(Err(error)),
    };
    let (text, done) = match glazewm {
        Some(Ok(text)) => (text, FirstRun::Copied(source)),
        Some(Err(error)) => return Ok(FirstRun::Unreadable { source, error }),
        None => (EXAMPLE.as_bytes().to_vec(), FirstRun::Created),
    };
    Ok(match write_new(&config.path, &text) {
        Ok(true) => done,
        Ok(false) => FirstRun::Nothing,
        Err(error) => FirstRun::NotCreated { text, error },
    })
}

/// False if there was a file already: it is never overwritten.
fn write_new(path: &Path, contents: &[u8]) -> io::Result<bool> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    // `create_new`: never overwrite a file that appeared in the meantime.
    let mut file = match fs::File::create_new(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
        Err(error) => return Err(error),
    };
    if let Err(error) = io::Write::write_all(&mut file, contents) {
        // Half a config of our own must not pass for the user's next time.
        drop(file);
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_home(name: &str) -> PathBuf {
        let home = std::env::temp_dir().join(format!("wyndow-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();
        home
    }

    #[test]
    fn precedence() {
        let home = Path::new("home");
        let argument = Path::new("a.yaml");
        assert_eq!(
            resolve(Some(argument), Some("b.yaml".into()), home).path,
            argument
        );
        assert_eq!(
            resolve(None, Some("b.yaml".into()), home).path,
            Path::new("b.yaml")
        );
        let default = resolve(None, Some(OsString::new()), home);
        assert!(default.is_default);
        assert!(default.path.ends_with(".config/wyndow/config.yaml"));
    }

    #[test]
    fn copies_glazewm_once_and_never_writes_it() {
        let home = temp_home("copy");
        let source = home.join(".glzr/glazewm/config.yaml");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "general: {}\n").unwrap();
        let before = fs::metadata(&source).unwrap().modified().unwrap();

        let config = resolve(None, None, &home);
        assert!(matches!(
            first_run(&config, &home).unwrap(),
            FirstRun::Copied(from) if from == source
        ));
        assert_eq!(fs::read_to_string(&config.path).unwrap(), "general: {}\n");

        fs::write(&config.path, "mine\n").unwrap();
        assert!(matches!(
            first_run(&config, &home).unwrap(),
            FirstRun::Nothing
        ));
        assert_eq!(fs::read_to_string(&config.path).unwrap(), "mine\n");
        assert_eq!(fs::read_to_string(&source).unwrap(), "general: {}\n");
        assert_eq!(fs::metadata(&source).unwrap().modified().unwrap(), before);
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn creates_the_example_once() {
        let home = temp_home("create");
        let config = resolve(None, None, &home);
        assert!(matches!(
            first_run(&config, &home).unwrap(),
            FirstRun::Created
        ));
        assert_eq!(fs::read_to_string(&config.path).unwrap(), EXAMPLE);
        assert!(!home.join(".glzr").exists());
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn never_touches_an_existing_file() {
        let home = temp_home("existing");
        let config = resolve(None, None, &home);
        fs::create_dir_all(config.path.parent().unwrap()).unwrap();
        for contents in ["", "mine\n"] {
            fs::write(&config.path, contents).unwrap();
            assert!(matches!(
                first_run(&config, &home).unwrap(),
                FirstRun::Nothing
            ));
            assert!(!write_new(&config.path, b"other").unwrap());
            assert_eq!(fs::read_to_string(&config.path).unwrap(), contents);
        }
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_named_config_is_never_created() {
        let home = temp_home("named");
        let file = home.join("x.yaml");
        for named in [
            resolve(Some(&file), None, &home),
            resolve(None, Some(file.clone().into()), &home),
        ] {
            assert!(matches!(
                first_run(&named, &home).unwrap(),
                FirstRun::Nothing
            ));
            assert!(!file.exists());
        }
        assert!(!resolve(None, None, &home).path.exists());
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn an_unreadable_glazewm_config_is_not_replaced_by_the_example() {
        let home = temp_home("unreadable");
        // A folder where the file should be: it exists and cannot be read.
        let source = home.join(".glzr/glazewm/config.yaml");
        fs::create_dir_all(&source).unwrap();
        let config = resolve(None, None, &home);
        assert!(matches!(
            first_run(&config, &home).unwrap(),
            FirstRun::Unreadable { source: from, .. } if from == source
        ));
        assert!(!config.path.exists());
        fs::remove_dir_all(&home).unwrap();
    }

    // Elsewhere, looking for a file under a file is already an error.
    #[cfg(windows)]
    #[test]
    fn keeps_the_text_when_it_cannot_be_written() {
        let home = temp_home("blocked");
        // A file where the folder should be.
        fs::write(home.join(".config"), "").unwrap();
        let config = resolve(None, None, &home);
        assert!(matches!(
            first_run(&config, &home).unwrap(),
            FirstRun::NotCreated { text, .. } if text == EXAMPLE.as_bytes()
        ));
        let source = home.join(".glzr/glazewm/config.yaml");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "general: {}\n").unwrap();
        let before = fs::metadata(&source).unwrap().modified().unwrap();
        assert!(matches!(
            first_run(&config, &home).unwrap(),
            FirstRun::NotCreated { text, .. } if text == b"general: {}\n"
        ));
        assert_eq!(fs::read_to_string(&source).unwrap(), "general: {}\n");
        assert_eq!(fs::metadata(&source).unwrap().modified().unwrap(), before);
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn toasts_show_the_home_folder_as_a_tilde() {
        let home = Path::new("home");
        let config = resolve(None, None, home).path;
        let shown = Path::new("~")
            .join(".config")
            .join("wyndow")
            .join("config.yaml");
        let shown = shown.display();
        assert_eq!(
            FirstRun::Created.toast(&config, home).unwrap(),
            format!("Created {shown}. Hold Win for the overview; the tray icon opens the config.")
        );
        assert_eq!(
            FirstRun::Copied("g".into()).toast(&config, home).unwrap(),
            format!("Copied your GlazeWM config to {shown}.")
        );
        assert_eq!(
            FirstRun::NotCreated {
                text: Vec::new(),
                error: io::Error::other("no")
            }
            .toast(&config, home)
            .unwrap(),
            format!("Could not create {shown}: no")
        );
        let source = home.join("g.yaml");
        assert_eq!(
            FirstRun::Unreadable {
                source,
                error: io::Error::other("no")
            }
            .toast(&config, home)
            .unwrap(),
            format!(
                "Could not read {}: no",
                Path::new("~").join("g.yaml").display()
            )
        );
        assert_eq!(FirstRun::Nothing.toast(&config, home), None);
        assert_eq!(tilde(Path::new("elsewhere"), home), "elsewhere");
    }

    #[test]
    fn the_example_can_leave_and_pause() {
        let loaded = crate::config::load(EXAMPLE).unwrap();
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
        for wanted in ["wm-exit", "wm-toggle-pause"] {
            let wanted: crate::command::Command = wanted.parse().unwrap();
            assert!(
                loaded
                    .config
                    .keybindings
                    .iter()
                    .any(|binding| !binding.bindings.is_empty()
                        && binding.commands.contains(&wanted)),
                "{wanted:?}"
            );
        }
    }
}
