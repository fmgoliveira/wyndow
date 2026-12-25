//! Reading the config again (T20, D12): the whole file is parsed and validated
//! before anything changes, so a bad file leaves everything as it was.

use std::path::Path;

use wyndow_core::config::{self, Loaded};

/// One message per problem, each naming its key path.
/// Also returns the text, to keep as the last good copy (T43).
pub fn load(path: &Path) -> Result<(Loaded, String), Vec<String>> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| vec![format!("{}: {error}", path.display())])?;
    match config::load(&text) {
        Ok(loaded) => Ok((loaded, text)),
        Err(error) => Err(error.errors.iter().map(ToString::to_string).collect()),
    }
}
