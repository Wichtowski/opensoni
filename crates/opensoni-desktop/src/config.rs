//! The user's choices, saved as `~/.config/opensoni/automation.json`.

use std::collections::{BTreeMap, BTreeSet};

use opensoni_ipc::Noise;
use serde::{Deserialize, Serialize};

/// Everything here is off until the user turns it on.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub app_profiles: AppProfiles,
    pub call_profile: CallProfile,
    /// Pauses media players when the headphones come off, and resumes them.
    pub pause_when_taken_off: bool,
    pub gestures: Gestures,
    /// Notes how long and how loud the user listens.
    pub listening_log: bool,
}

impl Config {
    /// The gestures that do something else while this app is in front. Its profile
    /// has the last word, also during a call.
    pub fn gestures_in(&self, foreground: Option<&str>) -> Actions {
        if !self.gestures.enabled {
            return Actions::new();
        }
        let mut actions = self.gestures.actions.clone();
        if let Some(profile) = foreground.and_then(|app| self.app_profiles.of(app)) {
            actions.extend(profile.gestures.clone());
        }
        actions.retain(|_, action| match action {
            Action::Normal => false,
            Action::Command(command) => !command.trim().is_empty(),
            _ => true,
        });
        actions
    }

    /// The gestures that do something else, be it in a single app.
    pub fn changed_gestures(&self) -> BTreeSet<Gesture> {
        let apps = self.app_profiles.apps.iter();
        let in_front = apps.map(|profile| Some(&*profile.app)).chain([None]);
        in_front
            .flat_map(|app| self.gestures_in(app).into_keys())
            .collect()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppProfiles {
    pub enabled: bool,
    pub apps: Vec<AppProfile>,
}

impl AppProfiles {
    /// The profile of this app, unless app profiles are off.
    pub fn of(&self, app: &str) -> Option<&AppProfile> {
        self.apps
            .iter()
            .filter(|_| self.enabled)
            // Desktops don't agree on upper and lower case.
            .find(|profile| profile.app.eq_ignore_ascii_case(app))
    }
}

/// Applies while the app's window has the focus.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppProfile {
    /// The desktop's ID for the app, such as `org.mozilla.firefox`.
    pub app: String,
    #[serde(default)]
    pub settings: Settings,
    /// Gestures that do something else than usual in this app.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub gestures: Actions,
}

/// Applies while an app records from a microphone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CallProfile {
    pub enabled: bool,
    pub settings: Settings,
}

/// The `Speech` preset, which every v2 headset seen so far offers.
const SPEECH_PRESET: u8 = 0x17;

impl Default for CallProfile {
    fn default() -> Self {
        Self {
            enabled: false,
            settings: Settings {
                noise: Some(Noise::NoiseCancelling),
                eq_preset: Some(SPEECH_PRESET),
            },
        }
    }
}

/// What a profile changes. `None` leaves that setting alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub noise: Option<Noise>,
    pub eq_preset: Option<u8>,
}

/// What headphone gestures do besides controlling media.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Gestures {
    pub enabled: bool,
    /// How soon the second press of a double one has to follow.
    pub twice_within_ms: u16,
    pub actions: Actions,
}

impl Default for Gestures {
    fn default() -> Self {
        Self {
            enabled: false,
            twice_within_ms: 400,
            actions: Actions::new(),
        }
    }
}

/// Gestures that don't do what they normally do.
pub type Actions = BTreeMap<Gesture, Action>;

/// The media keys headphones send, which model by model stand for different taps
/// and swipes. Volume isn't among them: headphones change that by themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Gesture {
    PlayPause,
    PlayPauseTwice,
    Next,
    NextTwice,
    Previous,
    PreviousTwice,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// What the gesture does anyway, for an app that needs it back.
    Normal,
    /// Noise cancelling and ambient sound in turn.
    SwitchNoise,
    NoiseCancelling,
    Ambient,
    NoiseOff,
    MuteMicrophone,
    /// Runs in a shell.
    Command(String),
}
