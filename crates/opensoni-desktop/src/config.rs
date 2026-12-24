//! The user's choices, saved as `~/.config/opensoni/automation.json`.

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
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppProfiles {
    pub enabled: bool,
    pub apps: Vec<AppProfile>,
}

/// Applies while the app's window has the focus.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppProfile {
    /// The desktop's ID for the app, such as `org.mozilla.firefox`.
    pub app: String,
    #[serde(default)]
    pub settings: Settings,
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
