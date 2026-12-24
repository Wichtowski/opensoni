//! Where the app keeps its small files.

use std::path::PathBuf;

/// The user's settings: `$XDG_CONFIG_HOME/opensoni`, or `~/.config/opensoni`.
pub fn config_file(name: &str) -> Option<PathBuf> {
    file("XDG_CONFIG_HOME", ".config", name)
}

/// What the app has to remember between runs: `$XDG_STATE_HOME/opensoni`, or
/// `~/.local/state/opensoni`.
#[cfg(target_os = "linux")]
pub fn state_file(name: &str) -> Option<PathBuf> {
    file("XDG_STATE_HOME", ".local/state", name)
}

/// What the user may want to keep: `$XDG_DATA_HOME/opensoni`, or
/// `~/.local/share/opensoni`.
#[cfg(target_os = "linux")]
pub fn data_file(name: &str) -> Option<PathBuf> {
    file("XDG_DATA_HOME", ".local/share", name)
}

fn file(variable: &str, home_dir: &str, name: &str) -> Option<PathBuf> {
    let dir = std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(home_dir)))?;
    Some(dir.join("opensoni").join(name))
}
