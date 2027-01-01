//! Starting OpenSoni at login, through the desktop's autostart directory.
//!
//! The entry in that directory is the setting: there's no copy of it that could
//! disagree when the user changes it in their desktop's own settings.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// How the autostart entry starts the app: without a window if it's in the tray.
const BACKGROUND: &str = "--background";

/// Whether the desktop started the app at login, rather than the user.
pub fn in_background() -> bool {
    std::env::args_os().skip(1).any(|arg| arg == BACKGROUND)
}

fn entry_path() -> Option<PathBuf> {
    let dir = crate::prefs::config_home()?.join("autostart");
    Some(dir.join(format!("{}.desktop", crate::APP_ID)))
}

pub fn enabled() -> bool {
    entry_path().is_some_and(|path| enabled_at(&path))
}

pub fn set(enabled: bool) -> io::Result<()> {
    let path = entry_path().ok_or_else(|| io::Error::other("no configuration directory"))?;
    if enabled {
        enable_at(&path, &exec()?)
    } else {
        disable_at(&path)
    }
}

/// Desktops turn an entry off by removing it or by marking it as hidden.
fn enabled_at(path: &Path) -> bool {
    fs::read_to_string(path).is_ok_and(|entry| {
        !entry
            .lines()
            .filter_map(|line| line.split_once('='))
            .any(|(key, value)| key.trim() == "Hidden" && value.trim() == "true")
    })
}

fn enable_at(path: &Path, exec: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(
        path,
        format!(
            "[Desktop Entry]\nType=Application\nName=OpenSoni\nIcon=audio-headphones\nExec={exec} {BACKGROUND}\n"
        ),
    )
}

fn disable_at(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// This program, quoted for the `Exec` line of a desktop entry.
pub fn exec() -> io::Result<String> {
    let exe = std::env::current_exe()?;
    exe.to_str().and_then(quote).ok_or_else(|| {
        io::Error::other("OpenSoni's executable path cannot be used in a desktop entry")
    })
}

fn quote(exe: &str) -> Option<String> {
    // What Linux adds once an update or a new build has replaced the running file.
    let exe = exe.strip_suffix(" (deleted)").unwrap_or(exe);
    if exe.chars().any(char::is_control) {
        return None;
    }
    // Exec arguments are unescaped once as desktop-entry strings, then parsed as command arguments.
    let exe = exe
        .replace('\\', r"\\\\")
        .replace('"', r#"\\""#)
        .replace('`', r"\\`")
        .replace('$', r"\\$")
        .replace('%', "%%");
    Some(format!("\"{exe}\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An entry in a directory of its own, removed afterwards.
    struct Entry(PathBuf);

    impl Entry {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("opensoni-app-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            Self(dir)
        }

        /// The directory doesn't exist at first, as in a new account.
        fn path(&self) -> PathBuf {
            self.0.join("autostart/io.github.opensoni.desktop")
        }
    }

    impl Drop for Entry {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn turns_on_and_off_again() {
        let entry = Entry::new("autostart");
        let path = entry.path();
        assert!(!enabled_at(&path));
        disable_at(&path).unwrap();

        enable_at(&path, "\"/opt/opensoni-app\"").unwrap();
        assert!(enabled_at(&path));
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("[Desktop Entry]\nType=Application\n"));
        assert!(text.contains("\nExec=\"/opt/opensoni-app\" --background\n"));

        disable_at(&path).unwrap();
        assert!(!path.exists());
        assert!(!enabled_at(&path));
    }

    #[test]
    fn an_entry_the_desktop_turned_off_is_off_until_turned_on_here() {
        let entry = Entry::new("autostart-hidden");
        let path = entry.path();
        enable_at(&path, "\"/opt/opensoni-app\"").unwrap();
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, format!("{text}Hidden=true\n")).unwrap();
        assert!(!enabled_at(&path));
        fs::write(&path, format!("{text}Hidden=false\n")).unwrap();
        assert!(enabled_at(&path));

        fs::write(&path, format!("{text}Hidden=true\n")).unwrap();
        enable_at(&path, "\"/opt/opensoni-app\"").unwrap();
        assert!(enabled_at(&path));
    }

    #[test]
    fn quotes_paths_for_the_exec_line() {
        assert_eq!(quote("/opt/a b/app").unwrap(), r#""/opt/a b/app""#);
        assert_eq!(
            quote(r#"/a"b`c$d%e\f"#).unwrap(),
            r#""/a\\"b\\`c\\$d%%e\\\\f""#
        );
        assert_eq!(quote("/opt/app (deleted)").unwrap(), r#""/opt/app""#);
        assert_eq!(quote("/opt/new\nline"), None);
    }
}
