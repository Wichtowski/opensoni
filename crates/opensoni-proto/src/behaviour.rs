//! Behaviour settings (Phase 3): Speak-to-Chat, auto-pause, auto power off,
//! the NC/AMB button, general settings (touch panel, multipoint) and voice
//! guidance.
//!
//! Layouts and values come from mos9527/SonyHeadphonesClient
//! (`libmdr/include/mdr/Generated/ProtocolV2T1.hpp`, `ProtocolV2T2.hpp`) and
//! the writes its client makes in `libmdr/src/HeadphonesV2.cpp`.

/// `OnOffSettingValue` and `GsSettingValue`: `ON = 0x00`, `OFF = 0x01`.
fn on_off(enabled: bool) -> u8 {
    if enabled { 0x00 } else { 0x01 }
}

/// `DetectSensitivity`: how readily Speak-to-Chat reacts to your voice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StcSensitivity {
    Auto,
    High,
    Low,
}

impl StcSensitivity {
    pub const ALL: [Self; 3] = [Self::Auto, Self::High, Self::Low];

    pub fn from_byte(value: u8) -> Option<Self> {
        Some(match value {
            0x00 => Self::Auto,
            0x01 => Self::High,
            0x02 => Self::Low,
            _ => return None,
        })
    }

    pub fn byte(self) -> u8 {
        match self {
            Self::Auto => 0x00,
            Self::High => 0x01,
            Self::Low => 0x02,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::High => "High",
            Self::Low => "Low",
        }
    }
}

/// `ModeOutTime`: how long Speak-to-Chat stays on after you stop talking.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StcTimeout {
    Short,
    Standard,
    Long,
    /// Stays on until you end it yourself.
    Never,
}

impl StcTimeout {
    pub const ALL: [Self; 4] = [Self::Short, Self::Standard, Self::Long, Self::Never];

    pub fn from_byte(value: u8) -> Option<Self> {
        Some(match value {
            0x00 => Self::Short,
            0x01 => Self::Standard,
            0x02 => Self::Long,
            0x03 => Self::Never,
            _ => return None,
        })
    }

    /// `FAST`, `MID`, `SLOW`, `NONE`.
    pub fn byte(self) -> u8 {
        match self {
            Self::Short => 0x00,
            Self::Standard => 0x01,
            Self::Long => 0x02,
            Self::Never => 0x03,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Short => "Short",
            Self::Standard => "Standard",
            Self::Long => "Long",
            Self::Never => "Never",
        }
    }
}

/// `Function` values the NC/AMB button can cycle through.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NoiseButton {
    CancelAmbientOff,
    CancelAmbient,
    CancelOff,
    AmbientOff,
}

impl NoiseButton {
    /// The choices the reference client offers (`to_protocol` in `Headphones.cpp`).
    pub const ALL: [Self; 4] = [
        Self::CancelAmbient,
        Self::CancelAmbientOff,
        Self::CancelOff,
        Self::AmbientOff,
    ];

    pub fn from_byte(value: u8) -> Option<Self> {
        Some(match value {
            0x01 => Self::CancelAmbientOff,
            0x02 => Self::CancelAmbient,
            0x03 => Self::CancelOff,
            0x04 => Self::AmbientOff,
            _ => return None,
        })
    }

    /// `NC_ASM_OFF`, `NC_ASM`, `NC_OFF`, `ASM_OFF`.
    pub fn byte(self) -> u8 {
        match self {
            Self::CancelAmbientOff => 0x01,
            Self::CancelAmbient => 0x02,
            Self::CancelOff => 0x03,
            Self::AmbientOff => 0x04,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::CancelAmbientOff => "Cancel / Ambient / Off",
            Self::CancelAmbient => "Cancel / Ambient",
            Self::CancelOff => "Cancel / Off",
            Self::AmbientOff => "Ambient / Off",
        }
    }
}

/// `AutoPowerOffWearingDetectionElements` (a superset of `AutoPowerOffElements`).
pub fn auto_power_off_label(value: u8) -> String {
    match value {
        0x00 => "After 5 min".into(),
        0x01 => "After 30 min".into(),
        0x02 => "After 1 hour".into(),
        0x03 => "After 3 hours".into(),
        0x04 => "After 15 min".into(),
        0x10 => "When taken off".into(),
        0x11 => "Never".into(),
        other => format!("Option {other:#04x}"),
    }
}

/// A readable name for a general setting the headphones name themselves.
pub fn general_setting_label(name: &str) -> String {
    match name {
        "TOUCH_PANEL_SETTING" => "Touch panel".into(),
        "MULTIPOINT_SETTING" => "Connect to 2 devices".into(),
        other => {
            let mut words = other.to_lowercase().replace('_', " ");
            if let Some(stripped) = words.strip_suffix(" setting") {
                words = stripped.to_owned();
            }
            let mut chars = words.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        }
    }
}

pub mod v2 {
    use super::{NoiseButton, StcSensitivity, StcTimeout, on_off};

    const NCASM_SET_PARAM: u8 = 0x68;
    const NC_AMB_TOGGLE: u8 = 0x30;
    const POWER_SET_PARAM: u8 = 0x28;
    const AUTO_POWER_OFF_WEARING_DETECTION: u8 = 0x05;
    const GENERAL_SETTING_SET_PARAM: u8 = 0xD8;
    const BOOLEAN_TYPE: u8 = 0x00;
    const SYSTEM_SET_PARAM: u8 = 0xF8;
    const SYSTEM_SET_EXT_PARAM: u8 = 0xFC;
    const PLAYBACK_CONTROL_BY_WEARING: u8 = 0x01;
    const SMART_TALKING_MODE_TYPE2: u8 = 0x0C;
    const VOICE_GUIDANCE_SET_PARAM: u8 = 0x48;
    const MTK_TRANSFER_WO_DISCONNECTION_SUPPORT_LANGUAGE_SWITCH: u8 = 0x01;

    /// `SystemSetParamSmartTalking`, T1. Preview stays off, as in the reference client.
    pub fn set_speak_to_chat(enabled: bool) -> Vec<u8> {
        vec![
            SYSTEM_SET_PARAM,
            SMART_TALKING_MODE_TYPE2,
            on_off(enabled),
            on_off(false),
        ]
    }

    /// `SystemSetExtParamSmartTalkingModeType2`, T1.
    pub fn set_speak_to_chat_options(sensitivity: StcSensitivity, timeout: StcTimeout) -> Vec<u8> {
        vec![
            SYSTEM_SET_EXT_PARAM,
            SMART_TALKING_MODE_TYPE2,
            sensitivity.byte(),
            timeout.byte(),
        ]
    }

    /// `SystemSetParamCommon` with `PLAYBACK_CONTROL_BY_WEARING`, T1.
    pub fn set_auto_pause(enabled: bool) -> Vec<u8> {
        vec![
            SYSTEM_SET_PARAM,
            PLAYBACK_CONTROL_BY_WEARING,
            on_off(enabled),
        ]
    }

    /// `PowerSetParamAutoPowerOffWithWearingDetection`, T1. `last_timer` is the
    /// last timer the headphones reported, sent back unchanged.
    pub fn set_auto_power_off(current: u8, last_timer: u8) -> Vec<u8> {
        vec![
            POWER_SET_PARAM,
            AUTO_POWER_OFF_WEARING_DETECTION,
            current,
            last_timer,
        ]
    }

    /// `NcAsmSetParamNcAmbToggle`, T1.
    pub fn set_noise_button(button: NoiseButton) -> Vec<u8> {
        vec![NCASM_SET_PARAM, NC_AMB_TOGGLE, button.byte()]
    }

    /// `GsSetParamBoolean`, T1. `slot` is `GENERAL_SETTING1`–`4` (`D1`–`D4`).
    pub fn set_general(slot: u8, enabled: bool) -> Option<Vec<u8>> {
        (0xD1..=0xD4).contains(&slot).then(|| {
            vec![
                GENERAL_SETTING_SET_PARAM,
                slot,
                BOOLEAN_TYPE,
                on_off(enabled),
            ]
        })
    }

    /// `VoiceGuidanceSetParamSettingMtk`, T2 (send as `DataType::DataMdrNo2`).
    pub fn set_voice_guidance(enabled: bool) -> Vec<u8> {
        vec![
            VOICE_GUIDANCE_SET_PARAM,
            MTK_TRANSFER_WO_DISCONNECTION_SUPPORT_LANGUAGE_SWITCH,
            on_off(enabled),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::v2::*;
    use super::*;

    // Expected bytes follow the field order of the cited structs in
    // mos9527/SonyHeadphonesClient `ProtocolV2T1.hpp` / `ProtocolV2T2.hpp`.

    #[test]
    fn encodes_speak_to_chat() {
        // SystemSetParamSmartTalking: command F8, type 0C, onOffValue, previewModeOnOffValue.
        assert_eq!(set_speak_to_chat(true), [0xF8, 0x0C, 0x00, 0x01]);
        assert_eq!(set_speak_to_chat(false), [0xF8, 0x0C, 0x01, 0x01]);
        // SystemSetExtParamSmartTalkingModeType2: command FC, type 0C, detectSensitivity, modeOffTime.
        assert_eq!(
            set_speak_to_chat_options(StcSensitivity::Auto, StcTimeout::Standard),
            [0xFC, 0x0C, 0x00, 0x01]
        );
        assert_eq!(
            set_speak_to_chat_options(StcSensitivity::Low, StcTimeout::Never),
            [0xFC, 0x0C, 0x02, 0x03]
        );
    }

    #[test]
    fn encodes_auto_pause_and_power_off() {
        // SystemSetParamCommon: command F8, type 01 (PLAYBACK_CONTROL_BY_WEARING), settingValue.
        assert_eq!(set_auto_pause(true), [0xF8, 0x01, 0x00]);
        assert_eq!(set_auto_pause(false), [0xF8, 0x01, 0x01]);
        // PowerSetParamAutoPowerOffWithWearingDetection: command 28, type 05, current, last.
        // The WH-1000XM5 fixture reports options 10/11 and `27 05 10 00`.
        assert_eq!(set_auto_power_off(0x11, 0x00), [0x28, 0x05, 0x11, 0x00]);
    }

    #[test]
    fn encodes_noise_button_general_and_guidance() {
        // NcAsmSetParamNcAmbToggle: command 68, type 30, function.
        assert_eq!(
            set_noise_button(NoiseButton::CancelAmbientOff),
            [0x68, 0x30, 0x01]
        );
        // GsSetParamBoolean: command D8, type D1, settingType 00 (BOOLEAN), value.
        assert_eq!(set_general(0xD1, false), Some(vec![0xD8, 0xD1, 0x00, 0x01]));
        assert_eq!(set_general(0xD2, true), Some(vec![0xD8, 0xD2, 0x00, 0x00]));
        assert_eq!(set_general(0xD5, true), None);
        // VoiceGuidanceSetParamSettingMtk (T2): command 48, inquiredType 01, settingValue.
        assert_eq!(set_voice_guidance(false), [0x48, 0x01, 0x01]);
    }

    #[test]
    fn round_trips_enums() {
        for value in StcSensitivity::ALL {
            assert_eq!(StcSensitivity::from_byte(value.byte()), Some(value));
        }
        for value in StcTimeout::ALL {
            assert_eq!(StcTimeout::from_byte(value.byte()), Some(value));
        }
        for value in NoiseButton::ALL {
            assert_eq!(NoiseButton::from_byte(value.byte()), Some(value));
        }
        assert_eq!(NoiseButton::from_byte(0x00), None);
    }

    #[test]
    fn labels_settings() {
        assert_eq!(auto_power_off_label(0x10), "When taken off");
        assert_eq!(auto_power_off_label(0x11), "Never");
        assert_eq!(general_setting_label("TOUCH_PANEL_SETTING"), "Touch panel");
        assert_eq!(
            general_setting_label("MULTIPOINT_SETTING"),
            "Connect to 2 devices"
        );
        assert_eq!(
            general_setting_label("HEAD_GESTURE_SETTING"),
            "Head gesture"
        );
    }
}
