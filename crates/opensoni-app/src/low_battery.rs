//! A desktop notification when the headphones' battery drops to a level the user picks.

use std::io;
use std::path::PathBuf;

use opensoni_core::DeviceState;
use opensoni_proto::profile::ChargingStatus;

/// Levels the About page offers, in percent.
pub const CHOICES: [u8; 3] = [10, 20, 30];

/// Warns again only after the level has climbed this far above the threshold,
/// so a reading that wobbles around it doesn't notify twice.
const REARM_MARGIN: u8 = 5;

#[derive(Debug, Default)]
pub struct Watcher {
    pub threshold: Option<u8>,
    warned: bool,
}

impl Watcher {
    pub fn new(threshold: Option<u8>) -> Self {
        Self {
            threshold,
            warned: false,
        }
    }

    /// A new connection gets a fresh warning.
    pub fn reset(&mut self) {
        self.warned = false;
    }

    /// The level to warn about, once per drop below the threshold.
    pub fn update(&mut self, percent: Option<u8>, charging: bool) -> Option<u8> {
        let (Some(threshold), Some(percent)) = (self.threshold, percent) else {
            return None;
        };
        if charging || percent > threshold.saturating_add(REARM_MARGIN) {
            self.warned = false;
            return None;
        }
        if percent <= threshold && !self.warned {
            self.warned = true;
            return Some(percent);
        }
        None
    }
}

/// The level to watch and whether it's charging: the headset, or the emptier earbud.
pub fn level(state: &DeviceState) -> (Option<u8>, bool) {
    let charging = |battery: &opensoni_proto::profile::Battery| {
        matches!(
            battery.charging,
            ChargingStatus::Charging | ChargingStatus::Charged
        )
    };
    if let Some(headset) = &state.batteries.headset {
        return (headset.percent, charging(headset));
    }
    let earbuds: Vec<_> = [&state.batteries.left, &state.batteries.right]
        .into_iter()
        .flatten()
        .collect();
    let lowest = earbuds.iter().filter_map(|battery| battery.percent).min();
    (lowest, earbuds.iter().any(|battery| charging(battery)))
}

/// Shows the notification. Blocks on D-Bus, so call it off the UI thread.
pub fn notify(name: &str, percent: u8) -> Result<(), String> {
    notify_rust::Notification::new()
        .appname("OpenSoni")
        .summary(&format!("{name} battery low"))
        .body(&format!("{percent}% left"))
        .icon("battery-low")
        .show()
        .map(drop)
        .map_err(|error| error.to_string())
}

fn preference_path() -> Option<PathBuf> {
    crate::prefs::config_file("low-battery")
}

/// The saved threshold, if the warning is on.
pub fn saved() -> Option<u8> {
    let text = std::fs::read_to_string(preference_path()?).ok()?;
    text.trim()
        .parse()
        .ok()
        .filter(|level| CHOICES.contains(level))
}

pub fn save(threshold: Option<u8>) -> io::Result<()> {
    let path = preference_path().ok_or_else(|| io::Error::other("no configuration directory"))?;
    match threshold {
        Some(level) => {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(path, format!("{level}\n"))
        }
        None => match std::fs::remove_file(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warns_once_per_drop_and_rearms_with_margin_or_charging() {
        let mut watcher = Watcher::new(Some(20));
        assert_eq!(watcher.update(Some(50), false), None);
        assert_eq!(watcher.update(Some(20), false), Some(20));
        assert_eq!(watcher.update(Some(19), false), None);
        // Back above the threshold but within the margin: still warned.
        assert_eq!(watcher.update(Some(22), false), None);
        assert_eq!(watcher.update(Some(18), false), None);
        // Charging rearms it.
        assert_eq!(watcher.update(Some(18), true), None);
        assert_eq!(watcher.update(Some(17), false), Some(17));
        // So does climbing past the margin.
        assert_eq!(watcher.update(Some(26), false), None);
        assert_eq!(watcher.update(Some(20), false), Some(20));
    }

    #[test]
    fn stays_quiet_when_off_or_unknown() {
        let mut watcher = Watcher::new(None);
        assert_eq!(watcher.update(Some(5), false), None);
        let mut watcher = Watcher::new(Some(10));
        assert_eq!(watcher.update(None, false), None);
    }

    #[test]
    fn reset_warns_again_on_the_next_connection() {
        let mut watcher = Watcher::new(Some(30));
        assert_eq!(watcher.update(Some(25), false), Some(25));
        watcher.reset();
        assert_eq!(watcher.update(Some(25), false), Some(25));
    }
}
