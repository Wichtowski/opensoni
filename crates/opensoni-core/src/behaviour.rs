//! Behaviour settings (v2): Speak-to-Chat, auto-pause, auto power off, the
//! NC/AMB button, general settings (touch panel, multipoint) and voice guidance.

use opensoni_proto::behaviour::{self, NoiseButton, StcSensitivity, StcTimeout};
use opensoni_proto::profile::{Query, Setting, SettingReport};
use opensoni_transport::Transport;

use crate::{Applied, CoreError, Device, DeviceState};

/// Speak-to-Chat as the UI shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpeakToChatState {
    pub enabled: bool,
    /// `None` when the headphones don't report the options, or report an unknown value.
    pub sensitivity: Option<StcSensitivity>,
    pub timeout: Option<StcTimeout>,
}

/// Auto power off: the current choice and the ones the headphones offer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoPowerOffState {
    pub current: u8,
    pub last_timer: u8,
    pub options: Vec<u8>,
}

/// One on/off general setting the headphones describe themselves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneralSetting {
    /// `D1`–`D4`.
    pub slot: u8,
    /// The headphones' own name, such as `TOUCH_PANEL_SETTING`.
    pub name: String,
    pub enabled: bool,
}

impl GeneralSetting {
    pub fn label(&self) -> String {
        behaviour::general_setting_label(&self.name)
    }
}

impl DeviceState {
    pub fn speak_to_chat(&self) -> Option<SpeakToChatState> {
        let Some(SettingReport::SpeakToChat { enabled, .. }) =
            self.settings.get(&Setting::SpeakToChat)
        else {
            return None;
        };
        let (sensitivity, timeout) = match self.settings.get(&Setting::SpeakToChatOptions) {
            Some(SettingReport::SpeakToChatOptions {
                sensitivity,
                timeout,
            }) => (
                StcSensitivity::from_byte(*sensitivity),
                StcTimeout::from_byte(*timeout),
            ),
            _ => (None, None),
        };
        Some(SpeakToChatState {
            enabled: *enabled,
            sensitivity,
            timeout,
        })
    }

    pub fn auto_pause(&self) -> Option<bool> {
        match self.settings.get(&Setting::AutoPause) {
            Some(SettingReport::AutoPause(enabled)) => Some(*enabled),
            _ => None,
        }
    }

    pub fn auto_power_off(&self) -> Option<AutoPowerOffState> {
        let Some(SettingReport::AutoPowerOff {
            current,
            last_timer,
        }) = self.settings.get(&Setting::AutoPowerOff)
        else {
            return None;
        };
        let options = match self.settings.get(&Setting::AutoPowerOffOptions) {
            Some(SettingReport::AutoPowerOffOptions(options)) => options.clone(),
            _ => Vec::new(),
        };
        Some(AutoPowerOffState {
            current: *current,
            last_timer: *last_timer,
            options,
        })
    }

    /// The NC/AMB button's cycle. `Some(None)` means a value OpenSoni doesn't know.
    pub fn noise_button(&self) -> Option<Option<NoiseButton>> {
        match self.settings.get(&Setting::NoiseButton) {
            Some(SettingReport::NoiseButton(value)) => Some(NoiseButton::from_byte(*value)),
            _ => None,
        }
    }

    /// On/off general settings with the names the headphones gave them.
    pub fn general_settings(&self) -> Vec<GeneralSetting> {
        (0xD1..=0xD4)
            .filter_map(|slot| {
                let Some(SettingReport::GeneralCapability { name, .. }) =
                    self.settings.get(&Setting::GeneralCapability(slot))
                else {
                    return None;
                };
                let Some(SettingReport::General { enabled, .. }) =
                    self.settings.get(&Setting::General(slot))
                else {
                    return None;
                };
                Some(GeneralSetting {
                    slot,
                    name: name.clone(),
                    enabled: *enabled,
                })
            })
            .collect()
    }

    /// Finds a general setting by the headphones' name, such as `MULTIPOINT_SETTING`.
    pub fn general_setting(&self, name: &str) -> Option<GeneralSetting> {
        self.general_settings()
            .into_iter()
            .find(|setting| setting.name == name)
    }

    pub fn voice_guidance(&self) -> Option<bool> {
        match self.settings.get(&Setting::VoiceGuidance) {
            Some(SettingReport::VoiceGuidance { enabled, .. }) => Some(*enabled),
            _ => None,
        }
    }

    /// Paired devices and how many are connected.
    pub fn paired_devices(&self) -> Option<(u8, u8)> {
        match self.settings.get(&Setting::PairedDevices) {
            Some(SettingReport::PairedDevices { paired, connected }) => Some((*paired, *connected)),
            _ => None,
        }
    }
}

impl<T: Transport> Device<T> {
    /// Turns Speak-to-Chat on or off.
    pub async fn set_speak_to_chat(&self, enabled: bool) -> Result<Applied, CoreError> {
        self.write_setting(
            Setting::SpeakToChat,
            behaviour::v2::set_speak_to_chat(enabled),
            |report| matches!(report, SettingReport::SpeakToChat { enabled: e, .. } if *e == enabled),
        )
        .await
    }

    /// Sets how readily Speak-to-Chat starts and how soon it ends.
    pub async fn set_speak_to_chat_options(
        &self,
        sensitivity: StcSensitivity,
        timeout: StcTimeout,
    ) -> Result<Applied, CoreError> {
        let (s, t) = (sensitivity.byte(), timeout.byte());
        self.write_setting(
            Setting::SpeakToChatOptions,
            behaviour::v2::set_speak_to_chat_options(sensitivity, timeout),
            |report| {
                *report
                    == SettingReport::SpeakToChatOptions {
                        sensitivity: s,
                        timeout: t,
                    }
            },
        )
        .await
    }

    /// Pauses playback when the headphones come off, and resumes when they go back on.
    pub async fn set_auto_pause(&self, enabled: bool) -> Result<Applied, CoreError> {
        self.write_setting(
            Setting::AutoPause,
            behaviour::v2::set_auto_pause(enabled),
            |report| *report == SettingReport::AutoPause(enabled),
        )
        .await
    }

    /// Chooses one of the auto power off options the headphones offer.
    pub async fn set_auto_power_off(&self, choice: u8) -> Result<Applied, CoreError> {
        let state = self.initialize().await?;
        let current = state
            .auto_power_off()
            .ok_or(CoreError::Unsupported(Query::Setting(
                Setting::AutoPowerOff,
            )))?;
        if !current.options.contains(&choice) {
            return Err(CoreError::InvalidValue(format!(
                "these headphones offer {}",
                current
                    .options
                    .iter()
                    .map(|option| behaviour::auto_power_off_label(*option))
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        self.write_setting(
            Setting::AutoPowerOff,
            behaviour::v2::set_auto_power_off(choice, current.last_timer),
            |report| matches!(report, SettingReport::AutoPowerOff { current, .. } if *current == choice),
        )
        .await
    }

    /// Chooses which noise modes the NC/AMB button cycles through.
    pub async fn set_noise_button(&self, button: NoiseButton) -> Result<Applied, CoreError> {
        self.write_setting(
            Setting::NoiseButton,
            behaviour::v2::set_noise_button(button),
            |report| *report == SettingReport::NoiseButton(button.byte()),
        )
        .await
    }

    /// Turns an on/off general setting (touch panel, multipoint, ...) on or off.
    pub async fn set_general(&self, slot: u8, enabled: bool) -> Result<Applied, CoreError> {
        let state = self.initialize().await?;
        if !state.general_settings().iter().any(|s| s.slot == slot) {
            return Err(CoreError::Unsupported(Query::Setting(Setting::General(
                slot,
            ))));
        }
        let payload = behaviour::v2::set_general(slot, enabled).ok_or(CoreError::Unsupported(
            Query::Setting(Setting::General(slot)),
        ))?;
        self.write_setting(Setting::General(slot), payload, |report| {
            *report == SettingReport::General { slot, enabled }
        })
        .await
    }

    /// Turns voice guidance on or off. The headphones don't notify this one, so it's read back.
    pub async fn set_voice_guidance(&self, enabled: bool) -> Result<Applied, CoreError> {
        self.write_setting(
            Setting::VoiceGuidance,
            behaviour::v2::set_voice_guidance(enabled),
            |report| matches!(report, SettingReport::VoiceGuidance { enabled: e, .. } if *e == enabled),
        )
        .await
    }
}
