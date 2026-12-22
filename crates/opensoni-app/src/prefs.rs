//! Small settings files in `$XDG_CONFIG_HOME/opensoni` (or `~/.config/opensoni`).

use std::path::PathBuf;

pub fn config_file(name: &str) -> Option<PathBuf> {
    let config_dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(config_dir.join("opensoni").join(name))
}
