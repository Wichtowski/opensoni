//! Command payloads (the bytes inside a frame).
//!
//! See `docs/PROTOCOL.md` for the supported noise-control layouts.

/// Noise-cancelling / ambient-sound mode as the user sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoiseMode {
    Off,
    NoiseCancelling,
    /// The supported level range depends on the device's protocol.
    Ambient {
        level: u8,
        voice_focus: bool,
    },
}

pub const AMBIENT_LEVEL_MIN: u8 = 2;
pub const AMBIENT_LEVEL_MAX: u8 = 19;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CommandError {
    #[error("ambient level {0} is outside the supported range")]
    AmbientLevelOutOfRange(u8),
}

/// A noise-control report includes the stored ambient settings even in ANC mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoiseStatus {
    pub mode: NoiseMode,
    pub ambient_level: u8,
    pub voice_focus: bool,
}

impl NoiseStatus {
    fn new(enabled: bool, ambient: bool, level: u8, voice_focus: bool) -> Self {
        let mode = if !enabled {
            NoiseMode::Off
        } else if ambient {
            NoiseMode::Ambient { level, voice_focus }
        } else {
            NoiseMode::NoiseCancelling
        };
        Self {
            mode,
            ambient_level: level,
            voice_focus,
        }
    }
}

pub mod v1 {
    use super::{AMBIENT_LEVEL_MAX, AMBIENT_LEVEL_MIN, CommandError, NoiseMode, NoiseStatus};

    pub const GET_NOISE_MODE: [u8; 2] = [0x66, 0x02];

    pub fn noise_status(payload: &[u8]) -> Option<NoiseStatus> {
        let [
            0x67 | 0x69,
            0x02,
            enabled @ (0 | 1),
            _,
            nc @ (0..=2),
            _,
            voice @ (0 | 1),
            level,
        ] = *payload
        else {
            return None;
        };
        Some(NoiseStatus::new(enabled == 1, nc == 1, level, voice == 1))
    }

    const NCASM_SET_PARAM: u8 = 104;
    const INQUIRED_NC_AND_ASM: u8 = 2;
    const EFFECT_OFF: u8 = 0;
    const EFFECT_ADJUSTMENT_COMPLETION: u8 = 17;
    const SETTING_LEVEL_ADJUSTMENT: u8 = 1;
    const DUAL_SINGLE_OFF: u8 = 0;
    const DUAL_SINGLE_DUAL: u8 = 2;
    const ASM_ID_NORMAL: u8 = 0;
    const ASM_ID_VOICE: u8 = 1;
    const ASM_LEVEL_DISABLED: u8 = 0xFF;

    /// Payload that sets the noise mode on a v1 device. Send it as `DataType::DataMdr`.
    pub fn set_noise_mode(mode: NoiseMode) -> Result<Vec<u8>, CommandError> {
        let (effect, dual_single, asm_id, level) = match mode {
            NoiseMode::Off => (
                EFFECT_OFF,
                DUAL_SINGLE_OFF,
                ASM_ID_NORMAL,
                ASM_LEVEL_DISABLED,
            ),
            NoiseMode::NoiseCancelling => (
                EFFECT_ADJUSTMENT_COMPLETION,
                DUAL_SINGLE_DUAL,
                ASM_ID_NORMAL,
                0,
            ),
            NoiseMode::Ambient { level, voice_focus } => {
                if !(AMBIENT_LEVEL_MIN..=AMBIENT_LEVEL_MAX).contains(&level) {
                    return Err(CommandError::AmbientLevelOutOfRange(level));
                }
                let asm_id = if voice_focus {
                    ASM_ID_VOICE
                } else {
                    ASM_ID_NORMAL
                };
                (EFFECT_ADJUSTMENT_COMPLETION, DUAL_SINGLE_OFF, asm_id, level)
            }
        };

        Ok(vec![
            NCASM_SET_PARAM,
            INQUIRED_NC_AND_ASM,
            effect,
            SETTING_LEVEL_ADJUSTMENT,
            dual_single,
            SETTING_LEVEL_ADJUSTMENT,
            asm_id,
            level,
        ])
    }
}

pub mod v2 {
    use super::{CommandError, NoiseMode, NoiseStatus};

    pub const GET_PROTOCOL_INFO: [u8; 2] = [0x00, 0x00];
    pub const GET_NOISE_MODE: [u8; 2] = [0x66, 0x17];
    /// `NcAsmGetCapability` for `MODE_NC_ASM_DUAL_NC_MODE_SWITCH_AND_ASM_SEAMLESS`.
    pub const GET_NOISE_CAPABILITY: [u8; 2] = [0x60, 0x17];
    pub const AMBIENT_LEVEL_MAX: u8 = 20;

    pub fn noise_status(payload: &[u8], opcode: u8) -> Option<NoiseStatus> {
        let [
            command,
            0x17,
            0x01,
            enabled @ (0 | 1),
            ambient @ (0 | 1),
            voice @ (0 | 1),
            level @ (0..=AMBIENT_LEVEL_MAX),
        ] = *payload
        else {
            return None;
        };
        (command == opcode).then(|| NoiseStatus::new(enabled == 1, ambient == 1, level, voice == 1))
    }

    pub fn set_noise_mode(mode: NoiseMode, current: NoiseStatus) -> Result<Vec<u8>, CommandError> {
        let (ambient, level, voice_focus) = match mode {
            NoiseMode::Ambient { level, voice_focus } if level <= AMBIENT_LEVEL_MAX => {
                (true, level, voice_focus)
            }
            NoiseMode::Ambient { level, .. } => {
                return Err(CommandError::AmbientLevelOutOfRange(level));
            }
            _ => (false, current.ambient_level, current.voice_focus),
        };
        Ok(vec![
            0x68,
            0x17,
            1,
            u8::from(mode != NoiseMode::Off),
            u8::from(ambient),
            u8::from(voice_focus),
            level,
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_cancelling_bytes() {
        assert_eq!(
            v1::set_noise_mode(NoiseMode::NoiseCancelling).unwrap(),
            vec![104, 2, 17, 1, 2, 1, 0, 0]
        );
    }

    #[test]
    fn off_bytes() {
        assert_eq!(
            v1::set_noise_mode(NoiseMode::Off).unwrap(),
            vec![104, 2, 0, 1, 0, 1, 0, 0xFF]
        );
    }

    #[test]
    fn ambient_with_voice_focus() {
        let mode = NoiseMode::Ambient {
            level: 10,
            voice_focus: true,
        };
        assert_eq!(
            v1::set_noise_mode(mode).unwrap(),
            vec![104, 2, 17, 1, 0, 1, 1, 10]
        );
    }

    #[test]
    fn ambient_level_is_range_checked() {
        let mode = NoiseMode::Ambient {
            level: 25,
            voice_focus: false,
        };
        assert_eq!(
            v1::set_noise_mode(mode),
            Err(CommandError::AmbientLevelOutOfRange(25))
        );
    }
}
