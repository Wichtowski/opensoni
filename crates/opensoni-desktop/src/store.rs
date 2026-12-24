//! Small JSON files that only their owner can read.

use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

/// Reads a file, or the default when there is none. A file that can't be read moves
/// aside instead of being overwritten later, and the message says so.
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> (T, Option<String>) {
    let read = std::fs::read(path).and_then(|bytes| Ok(serde_json::from_slice(&bytes)?));
    let error = match read {
        Ok(value) => return (value, None),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return (T::default(), None),
        Err(error) => error,
    };
    let mut problem = format!("Could not read {}: {error}", path.display());
    let aside = beside(path, "broken");
    if std::fs::rename(path, &aside).is_ok() {
        problem += &format!(". It is now {}", aside.display());
    }
    (T::default(), Some(problem))
}

/// Replaces the file in one step, so a crash never leaves half of it.
pub fn save<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    let new = beside(path, "new");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&new)?;
    file.write_all(&bytes)?;
    std::fs::rename(new, path)
}

/// The same path with another extension added.
fn beside(path: &Path, extension: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".");
    name.push(extension);
    name.into()
}

#[cfg(test)]
pub(crate) mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::config::{Action, Actions, AppProfile, Config, Gesture, Settings};

    /// A directory of its own for each test, removed afterwards.
    pub(crate) struct TempDir(pub(crate) PathBuf);

    impl TempDir {
        pub(crate) fn new(name: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("opensoni-desktop-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn keeps_settings_between_runs_and_from_other_users() {
        let dir = TempDir::new("store");
        let path = dir.0.join("opensoni/automation.json");
        assert_eq!(load::<Config>(&path), (Config::default(), None));

        let mut config = Config::default();
        config.app_profiles.enabled = true;
        config.app_profiles.apps.push(AppProfile {
            app: "org.mozilla.firefox".into(),
            settings: Settings {
                noise: None,
                eq_preset: Some(0x16),
            },
            gestures: Actions::from([(Gesture::Next, Action::Normal)]),
        });
        // Leaving a setting alone must not turn back into the call profile's default.
        config.call_profile.settings.noise = None;
        save(&path, &config).unwrap();
        assert_eq!(load::<Config>(&path), (config, None));
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
    }

    #[test]
    fn a_typo_does_not_cost_the_user_their_settings() {
        let dir = TempDir::new("store-typo");
        let path = dir.0.join("automation.json");
        let typed = "{\"app_profiles\": {\"enabled\": true,}}";
        std::fs::write(&path, typed).unwrap();
        let (config, problem) = load::<Config>(&path);
        assert_eq!(config, Config::default());
        let problem = problem.unwrap();
        assert!(problem.contains("automation.json.broken"), "{problem}");
        assert!(problem.contains("line 1"), "{problem}");
        save(&path, &config).unwrap();
        let kept = std::fs::read_to_string(dir.0.join("automation.json.broken")).unwrap();
        assert_eq!(kept, typed);
    }

    /// Such as a file that belongs to another user. A directory can't be read by
    /// anyone, not even by root.
    #[test]
    fn what_cannot_be_read_is_not_overwritten_either() {
        let dir = TempDir::new("store-unreadable");
        let path = dir.0.join("listening.json");
        std::fs::create_dir(&path).unwrap();
        let (config, problem) = load::<Config>(&path);
        assert_eq!(config, Config::default());
        let problem = problem.unwrap();
        assert!(problem.contains("listening.json.broken"), "{problem}");
        assert!(dir.0.join("listening.json.broken").is_dir());
        save(&path, &config).unwrap();
    }

    #[test]
    fn a_newer_file_with_unknown_fields_still_loads() {
        let dir = TempDir::new("store-newer");
        let path = dir.0.join("automation.json");
        std::fs::write(
            &path,
            r#"{"call_profile": {"enabled": true, "colour": "red"}, "later": 1}"#,
        )
        .unwrap();
        let (config, problem) = load::<Config>(&path);
        assert_eq!(problem, None);
        assert!(config.call_profile.enabled);
        assert_eq!(
            config.call_profile.settings,
            Config::default().call_profile.settings
        );
    }

    /// Some things have no switch in the window, so people write them here.
    #[test]
    fn gestures_are_easy_to_write_by_hand() {
        let dir = TempDir::new("store-gestures");
        let path = dir.0.join("automation.json");
        let text = r#"{
            "gestures": {
                "enabled": true,
                "actions": {
                    "next_twice": "switch_noise",
                    "previous_twice": {"command": "notify-send hello"}
                }
            },
            "app_profiles": {
                "apps": [{"app": "vlc", "gestures": {"next_twice": "normal"}}]
            }
        }"#;
        std::fs::write(&path, text).unwrap();
        let (config, problem) = load::<Config>(&path);
        assert_eq!(problem, None);
        assert_eq!(config.gestures.twice_within_ms, 400);
        assert_eq!(
            config.gestures.actions,
            Actions::from([
                (Gesture::NextTwice, Action::SwitchNoise),
                (
                    Gesture::PreviousTwice,
                    Action::Command("notify-send hello".into())
                ),
            ])
        );
        assert_eq!(
            config.app_profiles.apps[0].gestures,
            Actions::from([(Gesture::NextTwice, Action::Normal)])
        );
    }
}
