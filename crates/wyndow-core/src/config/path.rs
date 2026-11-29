//! Where the config lives (D13), and the one-time copy of GlazeWM's file.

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

/// Copies GlazeWM's config to the default path if there is no Wyndow config yet.
/// Only reads GlazeWM's file. Returns the source when it copied.
pub fn first_run_copy(config: &ConfigPath, home: &Path) -> io::Result<Option<PathBuf>> {
    if !config.is_default || config.path.try_exists()? {
        return Ok(None);
    }
    let source = home.join(".glzr").join("glazewm").join("config.yaml");
    if !source.try_exists()? {
        return Ok(None);
    }
    if let Some(folder) = config.path.parent() {
        fs::create_dir_all(folder)?;
    }
    let contents = fs::read(&source)?;
    // `create_new`: never overwrite a file that appeared in the meantime.
    let mut file = match fs::File::create_new(&config.path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Ok(None),
        Err(error) => return Err(error),
    };
    io::Write::write_all(&mut file, &contents)?;
    Ok(Some(source))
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
        assert_eq!(
            first_run_copy(&config, &home).unwrap(),
            Some(source.clone())
        );
        assert_eq!(fs::read_to_string(&config.path).unwrap(), "general: {}\n");

        fs::write(&config.path, "mine\n").unwrap();
        assert_eq!(first_run_copy(&config, &home).unwrap(), None);
        assert_eq!(fs::read_to_string(&config.path).unwrap(), "mine\n");
        assert_eq!(fs::read_to_string(&source).unwrap(), "general: {}\n");
        assert_eq!(fs::metadata(&source).unwrap().modified().unwrap(), before);
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn does_nothing_for_a_named_config_or_without_glazewm() {
        let home = temp_home("none");
        let default = resolve(None, None, &home);
        assert_eq!(first_run_copy(&default, &home).unwrap(), None);
        assert!(!default.path.exists());
        let named = resolve(Some(&home.join("x.yaml")), None, &home);
        assert_eq!(first_run_copy(&named, &home).unwrap(), None);
        fs::remove_dir_all(&home).unwrap();
    }
}
