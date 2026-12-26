//! What apps are called. Desktops only tell their IDs.

use std::ffi::OsString;
use std::path::PathBuf;

/// The name in the app's desktop entry.
pub fn name(id: &str) -> Option<String> {
    find(&data_dirs(|name| std::env::var_os(name)), id)
}

/// Where desktop entries are kept, the user's own first.
fn data_dirs(var: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let own = var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| Some(PathBuf::from(var("HOME")?).join(".local/share")));
    let shared = var("XDG_DATA_DIRS")
        .filter(|dirs| !dirs.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    own.into_iter()
        .chain(std::env::split_paths(&shared))
        .filter(|dir| dir.is_absolute())
        .collect()
}

/// An entry's file has the app's ID for a name. Where it doesn't, as with many
/// snaps and under X11, the entry can tell what the app's windows go by.
fn find(dirs: &[PathBuf], id: &str) -> Option<String> {
    let entries = entries(dirs);
    let read = |path: &PathBuf| std::fs::read_to_string(path).ok();
    let mut named = entries.iter().filter(|path| {
        path.file_stem()
            .is_some_and(|name| name.eq_ignore_ascii_case(id))
    });
    let with_class = || {
        let entries = entries.iter().filter_map(read).filter(|entry| {
            value(entry, "StartupWMClass").is_some_and(|class| class.eq_ignore_ascii_case(id))
        });
        // An app's hidden helper can lay claim to the same windows.
        entries.min_by_key(|entry| value(entry, "NoDisplay") == Some("true"))
    };
    let entry = named.find_map(read).or_else(with_class)?;
    value(&entry, "Name").map(str::to_owned)
}

/// All desktop entries, in an order that is always the same.
fn entries(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut entries = Vec::new();
    for dir in dirs {
        let Ok(files) = std::fs::read_dir(dir.join("applications")) else {
            continue;
        };
        let mut paths: Vec<_> = files
            .flatten()
            .map(|file| file.path())
            .filter(|path| path.extension() == Some("desktop".as_ref()))
            .collect();
        paths.sort();
        entries.append(&mut paths);
    }
    entries
}

/// What an entry's main group says about `key`.
fn value<'a>(entry: &'a str, key: &str) -> Option<&'a str> {
    entry
        .lines()
        .skip_while(|line| line.trim_end() != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .filter_map(|line| line.split_once('='))
        .find(|(name, _)| name.trim_end() == key)
        .map(|(_, value)| value.trim())
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::store::tests::TempDir;

    /// Puts a desktop entry into a data directory.
    fn install(dir: &Path, file: &str, entry: &str) {
        let apps = dir.join("applications");
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::write(apps.join(file), entry).unwrap();
    }

    #[test]
    fn an_app_is_called_what_its_desktop_entry_says() {
        let dir = TempDir::new("apps-name");
        let entry = "# Name=Comment\n[Desktop Entry]\nName[pl]=Lisek\nName = Firefox\n\n\
                     [Desktop Action private]\nName=New Private Window\n";
        install(&dir.0, "org.mozilla.firefox.desktop", entry);
        let dirs = [dir.0.clone()];
        let name = find(&dirs, "org.mozilla.firefox");
        assert_eq!(name.as_deref(), Some("Firefox"));
    }

    #[test]
    fn the_users_own_entry_comes_first() {
        let dir = TempDir::new("apps-order");
        let dirs = ["user", "system"].map(|name| dir.0.join(name));
        install(&dirs[1], "vlc.desktop", "[Desktop Entry]\nName=VLC\n");
        assert_eq!(find(&dirs, "vlc").as_deref(), Some("VLC"));
        install(&dirs[0], "vlc.desktop", "[Desktop Entry]\nName=Films\n");
        assert_eq!(find(&dirs, "vlc").as_deref(), Some("Films"));
    }

    /// X11 has no app IDs, and a window class can be spelled in another way or
    /// have nothing to do with the entry's file name.
    #[test]
    fn a_window_class_leads_to_the_app_too() {
        let dir = TempDir::new("apps-class");
        let chrome = "[Desktop Entry]\nName=Google Chrome\n";
        install(&dir.0, "google-chrome.desktop", chrome);
        let editor = "[Desktop Entry]\nName=VSCodium\nStartupWMClass=VSCodium\n";
        install(&dir.0, "codium.desktop", editor);
        let helper = "[Desktop Entry]\nName=VSCodium - URL Handler\nNoDisplay=true\n\
                      StartupWMClass=VSCodium\n";
        install(&dir.0, "codium-url-handler.desktop", helper);

        let dirs = [dir.0.clone()];
        let name = find(&dirs, "Google-chrome");
        assert_eq!(name.as_deref(), Some("Google Chrome"));
        assert_eq!(find(&dirs, "vscodium").as_deref(), Some("VSCodium"));
    }

    #[test]
    fn not_every_app_has_a_name() {
        let dir = TempDir::new("apps-nameless");
        let dirs = [dir.0.join("data")];
        let entry = "[Desktop Entry]\nExec=tool\n[Desktop Action new]\nName=New Window\n";
        install(&dirs[0], "nameless.desktop", entry);
        install(&dirs[0], "blank.desktop", "[Desktop Entry]\nName=\n");
        let secret = "[Desktop Entry]\nName=Secret\n";
        install(&dir.0.join("private"), "secret.desktop", secret);

        // Any program can pick its ID, which must not lead to other files.
        let elsewhere = "../../private/applications/secret";
        for id in ["unknown", "nameless", "blank", elsewhere] {
            assert_eq!(find(&dirs, id), None, "{id}");
        }
    }

    #[test]
    fn entries_are_in_the_users_and_the_systems_data_directories() {
        let dirs = |own: Option<&str>, shared: Option<&str>| {
            data_dirs(|name| match name {
                "XDG_DATA_HOME" => own.map(OsString::from),
                "XDG_DATA_DIRS" => shared.map(OsString::from),
                "HOME" => Some("/home/me".into()),
                _ => None,
            })
        };
        let usual = ["/home/me/.local/share", "/usr/local/share", "/usr/share"];
        assert_eq!(dirs(None, None), usual.map(PathBuf::from));
        // The specification says to ignore these.
        assert_eq!(dirs(Some("relative"), Some("")), usual.map(PathBuf::from));
        assert_eq!(
            dirs(Some("/data"), Some("/flatpak::relative:/usr/share")),
            ["/data", "/flatpak", "/usr/share"].map(PathBuf::from)
        );
    }
}
