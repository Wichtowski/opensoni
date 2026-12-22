//! Equaliser layout and the v2 sound-setting write payloads.
//!
//! Layouts follow mos9527/SonyHeadphonesClient: `EqEbbSetParamEq`, `EqParam`,
//! `AudioSetParamUpscaling`, `AudioSetParamConnection` and
//! `AlertSetParamFixedMessage` in `ProtocolV2T1.hpp`, and the raw-step
//! handling in `DetailsV2.hpp` (`EqStepOffset`, `EqHasClearBass`).

use crate::profile::{BandInfo, ConnectionPriority, EqualizerCapabilities};

/// How raw EQ steps map to Clear Bass and band levels for one device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EqualizerLayout {
    /// Raw value that means 0 dB.
    pub offset: u8,
    /// Highest level either side of zero.
    pub max_level: i8,
    /// Whether the first raw value is Clear Bass.
    pub clear_bass: bool,
}

impl EqualizerLayout {
    /// `raw_len` is the number of steps in the device's EQ parameter.
    ///
    /// The capability's step count is the number of positions, so 21 steps is
    /// -10..=10. Without a matching capability, Sony's fixed layouts apply:
    /// Clear Bass + 5 bands at -10..=10, or 10 bands at -6..=6. Band info lists
    /// only real bands, so one value more than its Hz entries means Clear Bass.
    pub fn new(
        capabilities: Option<&EqualizerCapabilities>,
        bands: Option<&[BandInfo]>,
        raw_len: usize,
    ) -> Self {
        let offset = match capabilities {
            Some(caps)
                if usize::from(caps.bands) == raw_len && caps.steps >= 3 && caps.steps % 2 == 1 =>
            {
                (caps.steps - 1) / 2
            }
            _ if raw_len == 6 => 10,
            _ => 6,
        };
        let frequencies = bands.map_or(0, |bands| {
            bands
                .iter()
                .filter(|band| matches!(band, BandInfo::Hz(_)))
                .count()
        });
        let clear_bass = if frequencies != 0 {
            raw_len == frequencies + 1
        } else {
            raw_len == 6
        };
        Self {
            offset,
            max_level: offset as i8,
            clear_bass,
        }
    }

    /// Splits raw steps into Clear Bass and band levels.
    pub fn decode(self, raw: &[u8]) -> (Option<i8>, Vec<i8>) {
        let level = |step: u8| step as i16 - i16::from(self.offset);
        let to_level = |step: &u8| level(*step).clamp(i8::MIN.into(), i8::MAX.into()) as i8;
        match (self.clear_bass, raw.split_first()) {
            (true, Some((first, rest))) => {
                (Some(to_level(first)), rest.iter().map(to_level).collect())
            }
            _ => (None, raw.iter().map(to_level).collect()),
        }
    }

    /// Joins Clear Bass and band levels into raw steps. `None` if a level is
    /// out of range or Clear Bass doesn't match the layout.
    pub fn encode(self, clear_bass: Option<i8>, bands: &[i8]) -> Option<Vec<u8>> {
        if clear_bass.is_some() != self.clear_bass {
            return None;
        }
        clear_bass
            .iter()
            .chain(bands)
            .map(|level| {
                (level.unsigned_abs() <= self.offset)
                    .then(|| (i16::from(*level) + i16::from(self.offset)) as u8)
            })
            .collect()
    }
}

/// Whether a preset's bands are user-editable (`CUSTOM` and `USER_SETTING1..5`).
pub fn preset_is_custom(preset: u8) -> bool {
    (0xA0..=0xA5).contains(&preset)
}

/// Display name for an `EqPresetId`, used when the device sends an empty name.
pub fn preset_name(preset: u8) -> String {
    let name = match preset {
        0x00 => "Off",
        0x01 => "Rock",
        0x02 => "Pop",
        0x03 => "Jazz",
        0x04 => "Dance",
        0x05 => "EDM",
        0x06 => "R&B/Hip-Hop",
        0x07 => "Acoustic",
        0x10 => "Bright",
        0x11 => "Excited",
        0x12 => "Mellow",
        0x13 => "Relaxed",
        0x14 => "Vocal",
        0x15 => "Treble Boost",
        0x16 => "Bass Boost",
        0x17 => "Speech",
        0x20 => "Gaming",
        0x21 => "FPS 1",
        0x22 => "FPS 2",
        0x23 => "FPS 3",
        0x30 => "Heavy",
        0x31 => "Clear",
        0x32 => "Hard",
        0x33 => "Soft",
        0xA0 => "Custom",
        0xA1..=0xA5 => return format!("User Setting {}", preset - 0xA0),
        0xB0..=0xBB => return format!("Artist Collab {}", preset - 0xAF),
        _ => return format!("Preset {preset:02X}"),
    };
    name.into()
}

/// An `AlertNotifyParamFixedMessage` the headphones sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Alert {
    /// `AlertMessageType`; see [`alert_text`].
    pub message: u8,
    /// `AlertActionType`: 0 confirmation only, 1 positive/negative, 2 positive with reply.
    pub action: u8,
}

impl Alert {
    /// Decodes `99 00 message action` (T1).
    pub fn decode(payload: &[u8]) -> Option<Self> {
        let [0x99, 0x00, message, action] = *payload else {
            return None;
        };
        Some(Self { message, action })
    }

    /// Whether the headphones wait for a yes/no answer.
    pub fn needs_answer(self) -> bool {
        self.action == 0x01
    }
}

/// Text for the `AlertMessageType` values a sound-setting change can raise, paraphrasing
/// the enum names in `ProtocolV2T1.hpp`. Others fall back to the code.
pub fn alert_text(message: u8) -> String {
    let text = match message {
        0x00 => "Changing the connection mode will disconnect the headphones briefly.",
        0x01 => "Changing the button assignment will disconnect the headphones briefly.",
        0x06 => {
            "Changing multipoint will disconnect the headphones briefly, and LDAC will be turned off."
        }
        0x07 => "Changing multipoint will disconnect the headphones briefly.",
        0x0A => "Turning off the touch panel disables touch controls.",
        0x0B => {
            "Turning off the touch panel disables touch controls. The headphones will reconnect."
        }
        0x0C => "Turning on the touch panel enables touch controls.",
        0x0D => "Turning on the touch panel enables touch controls. The headphones will reconnect.",
        0x08 => "Using the equaliser and upscaling increases battery consumption.",
        0x1C => "Caution: sound quality priority connection mode.",
        0x2A => "LDAC can't be used in this sound quality mode.",
        0x70 => "Caution: connecting 2 devices with LDAC.",
        0x71 => "Caution: switching to sound quality priority with two devices connected.",
        0x72 => "Caution: 2 devices connected in the background with LDAC.",
        0x76 | 0x77 => "Changing the audio priority will disconnect the headphones briefly.",
        _ => return format!("The headphones sent alert {message:#04x}."),
    };
    text.into()
}

pub mod v2 {
    use super::ConnectionPriority;

    const EQEBB_SET_PARAM: u8 = 0x58;
    const PRESET_EQ: u8 = 0x00;
    const AUDIO_SET_PARAM: u8 = 0xE8;
    const UPSCALING: u8 = 0x01;
    const ALERT_SET_PARAM: u8 = 0x98;
    const FIXED_MESSAGE: u8 = 0x00;

    /// Selects a preset. The reference client sends it with an empty step list.
    pub fn set_eq_preset(preset: u8) -> Vec<u8> {
        vec![EQEBB_SET_PARAM, PRESET_EQ, preset, 0]
    }

    /// Writes raw steps (Clear Bass first, when the layout has it) for `preset`.
    pub fn set_eq_steps(preset: u8, steps: &[u8]) -> Option<Vec<u8>> {
        let count = u8::try_from(steps.len()).ok()?;
        Some([&[EQEBB_SET_PARAM, PRESET_EQ, preset, count][..], steps].concat())
    }

    /// `UpscalingTypeAutoOff`: 0 off, 1 auto.
    pub fn set_dsee(auto: bool) -> Vec<u8> {
        vec![AUDIO_SET_PARAM, UPSCALING, u8::from(auto)]
    }

    /// `inquiry` is the device's connection-mode inquired type (0x00 or 0x02).
    pub fn set_connection_priority(inquiry: u8, priority: ConnectionPriority) -> Vec<u8> {
        let value = match priority {
            ConnectionPriority::SoundQuality => 0,
            ConnectionPriority::ConnectionStability => 1,
            ConnectionPriority::LowLatency => 2,
        };
        vec![AUDIO_SET_PARAM, inquiry, value]
    }

    /// Answers a fixed-message alert: `AlertAction` 1 positive, 0 negative.
    pub fn answer_alert(message: u8, positive: bool) -> Vec<u8> {
        vec![ALERT_SET_PARAM, FIXED_MESSAGE, message, u8::from(positive)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xm5_capabilities() -> EqualizerCapabilities {
        EqualizerCapabilities {
            bands: 6,
            steps: 21,
            presets: vec![],
        }
    }

    // WH-1000XM5 2.5.1 read-only capture, EqEbbRetExtendedInfoEq: one specific entry, then 5 Hz bands.
    fn xm5_bands() -> Vec<BandInfo> {
        vec![
            BandInfo::Specific(1),
            BandInfo::Hz(400),
            BandInfo::Hz(1000),
            BandInfo::Hz(2500),
            BandInfo::Hz(6300),
            BandInfo::Hz(16000),
        ]
    }

    #[test]
    fn decodes_and_reencodes_the_xm5_capture() {
        let layout = EqualizerLayout::new(Some(&xm5_capabilities()), Some(&xm5_bands()), 6);
        assert_eq!(
            layout,
            EqualizerLayout {
                offset: 10,
                max_level: 10,
                clear_bass: true
            }
        );
        // EqEbbRetParamEq from the same capture: preset A2, steps 19 10 10 12 14 16.
        let raw = [19, 10, 10, 12, 14, 16];
        let (clear_bass, bands) = layout.decode(&raw);
        assert_eq!(clear_bass, Some(9));
        assert_eq!(bands, [0, 0, 2, 4, 6]);
        assert_eq!(layout.encode(clear_bass, &bands).unwrap(), raw);
        assert!(layout.encode(Some(11), &bands).is_none());
        assert!(layout.encode(None, &bands).is_none());
    }

    #[test]
    fn falls_back_to_sonys_fixed_layouts() {
        let six = EqualizerLayout::new(None, None, 6);
        assert_eq!((six.offset, six.clear_bass), (10, true));
        // WH-1000XM6 per the reference: 10 Hz bands, 13 steps, no Clear Bass slot.
        let caps = EqualizerCapabilities {
            bands: 10,
            steps: 13,
            presets: vec![],
        };
        let hz: Vec<_> = (0..10).map(|i| BandInfo::Hz(100 * i)).collect();
        let ten = EqualizerLayout::new(Some(&caps), Some(&hz), 10);
        assert_eq!((ten.offset, ten.clear_bass), (6, false));
        assert_eq!(ten.decode(&[0, 6, 12]), (None, vec![-6, 0, 6]));
    }

    #[test]
    fn builds_documented_write_payloads() {
        assert_eq!(v2::set_eq_preset(0x16), [0x58, 0x00, 0x16, 0x00]);
        assert_eq!(
            v2::set_eq_steps(0xA2, &[19, 10, 10, 12, 14, 16]).unwrap(),
            [0x58, 0x00, 0xA2, 6, 19, 10, 10, 12, 14, 16]
        );
        assert_eq!(v2::set_dsee(true), [0xE8, 0x01, 0x01]);
        assert_eq!(v2::set_dsee(false), [0xE8, 0x01, 0x00]);
        assert_eq!(
            v2::set_connection_priority(0x00, ConnectionPriority::ConnectionStability),
            [0xE8, 0x00, 0x01]
        );
        assert_eq!(v2::answer_alert(0x1C, true), [0x98, 0x00, 0x1C, 0x01]);
    }

    #[test]
    fn decodes_alerts_and_names_presets() {
        // WH-1000XM3 4.5.2 reference packet ALERT_NTFY_PARAM: 99 01 01 is not a fixed message.
        assert_eq!(Alert::decode(&[0x99, 0x01, 0x01]), None);
        let alert = Alert::decode(&[0x99, 0x00, 0x1C, 0x01]).unwrap();
        assert!(alert.needs_answer());
        assert_eq!(preset_name(0x16), "Bass Boost");
        assert_eq!(preset_name(0xA2), "User Setting 2");
        assert!(preset_is_custom(0xA0) && !preset_is_custom(0x10));
    }
}
