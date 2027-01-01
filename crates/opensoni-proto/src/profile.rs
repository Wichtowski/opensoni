//! Typed discovery and read-only reports for the Sony MDR protocol.

mod v1;
mod v2;

use crate::command::{self, NoiseStatus};
use crate::{DataType, Frame, ProtocolVersion};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProtocolInfo {
    pub revision: u32,
    pub table1: bool,
    pub table2: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SupportFunction {
    pub id: u8,
    pub priority: Option<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub table1: Vec<SupportFunction>,
    pub table2: Vec<SupportFunction>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatteryKind {
    Headset,
    Earbuds,
    Case,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChargingStatus {
    NotCharging,
    Charging,
    Charged,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    pub percent: Option<u8>,
    pub charging: ChargingStatus,
    pub threshold: Option<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatteryReport {
    Headset(Battery),
    Earbuds { left: Battery, right: Battery },
    Case(Battery),
}

/// `Range` from ProtocolV2.hpp: inclusive bounds and the step between levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LevelRange {
    pub min: u8,
    pub max: u8,
    pub step: u8,
}

impl LevelRange {
    pub fn contains(self, level: u8) -> bool {
        (self.min..=self.max).contains(&level)
            && (self.step == 0 || (level - self.min).is_multiple_of(self.step))
    }
}

/// Ambient level ranges from `NcAsmRetCapabilityModeNcDualModeSwitchAsmSeamless`,
/// one per `AmbientSoundMode` the device lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoiseCapability {
    pub normal: Option<LevelRange>,
    pub voice: Option<LevelRange>,
}

impl NoiseCapability {
    pub fn ambient_range(self, voice_focus: bool) -> Option<LevelRange> {
        if voice_focus { self.voice } else { self.normal }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Setting {
    Codec,
    EqualizerCapabilities,
    EqualizerBands,
    EqualizerAvailable,
    Equalizer,
    Dsee,
    UpscalingEffect,
    ConnectionPriority,
    ConnectionPriorityWithLdac,
    SpeakToChat,
    SpeakToChatOptions,
    AutoPause,
    AutoPowerOffOptions,
    AutoPowerOff,
    NoiseButton,
    GeneralCapability(u8),
    General(u8),
    VoiceGuidance,
    SourceSwitch,
    PairedDevices,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    Unsettled,
    Sbc,
    Aac,
    Ldac,
    AptX,
    AptXHd,
    Lc3,
    Other(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionPriority {
    SoundQuality,
    ConnectionStability,
    LowLatency,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EqualizerCapabilities {
    pub bands: u8,
    pub steps: u8,
    pub presets: Vec<(u8, String)>,
}

/// `EqBandInformation`: what one raw EQ value controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BandInfo {
    None,
    Hz(u16),
    Khz(u16),
    /// Model-specific slot such as Clear Bass.
    Specific(u16),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingReport {
    Codec(Codec),
    EqualizerCapabilities(EqualizerCapabilities),
    EqualizerBands(Vec<BandInfo>),
    /// `EqEbbRetStatus`: whether the equaliser can be used right now.
    EqualizerAvailable(bool),
    Equalizer {
        preset: u8,
        steps: Vec<u8>,
    },
    DseeAuto(bool),
    UpscalingEffect {
        kind: u8,
        status: u8,
    },
    ConnectionPriority(ConnectionPriority),
    SpeakToChat {
        enabled: bool,
        preview: bool,
    },
    SpeakToChatOptions {
        sensitivity: u8,
        timeout: u8,
    },
    AutoPause(bool),
    AutoPowerOffOptions(Vec<u8>),
    AutoPowerOff {
        current: u8,
        last_timer: u8,
    },
    NoiseButton(u8),
    GeneralCapability {
        slot: u8,
        name: String,
    },
    General {
        slot: u8,
        enabled: bool,
    },
    VoiceGuidance {
        enabled: bool,
        language: Option<u8>,
    },
    /// `PeripheralRetParamSourceSwitchControl.value`, a raw `UInt8` with no documented enum.
    SourceSwitch(u8),
    PairedDevices {
        paired: u8,
        connected: u8,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Report {
    Protocol(ProtocolInfo),
    Model(String),
    Firmware(String),
    Support {
        table: DataType,
        functions: Vec<SupportFunction>,
    },
    Noise(NoiseStatus),
    NoiseCapability(NoiseCapability),
    Battery(BatteryReport),
    Setting(SettingReport),
    /// `SafeListeningRetExtendedParam`: how loud playback is, in dB. `None` while
    /// there is nothing to measure.
    SoundPressure(Option<u8>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Query {
    Protocol,
    Model,
    Firmware,
    Support(DataType),
    Noise,
    NoiseCapability,
    Battery(u8),
    Setting(Setting),
    /// A `SafeListeningInquiredType` from [`Capabilities::sound_pressure`].
    SoundPressure(u8),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub table: DataType,
    pub payload: Vec<u8>,
    reply: u8,
    notification: Option<u8>,
}

impl Request {
    fn new(
        table: DataType,
        payload: impl Into<Vec<u8>>,
        reply: u8,
        notification: Option<u8>,
    ) -> Self {
        Self {
            table,
            payload: payload.into(),
            reply,
            notification,
        }
    }

    pub fn matches(&self, frame: &Frame) -> bool {
        frame.data_type == self.table
            && frame.payload.first() == Some(&self.reply)
            && frame.payload.get(1) == self.payload.get(1)
    }

    /// Whether the headphones announce changes to this value.
    pub fn has_notification(&self) -> bool {
        self.notification.is_some()
    }

    pub fn matches_notification(&self, frame: &Frame) -> bool {
        frame.data_type == self.table
            && self.notification.is_some()
            && frame.payload.first().copied() == self.notification
            && frame.payload.get(1) == self.payload.get(1)
    }
}

impl Query {
    pub fn request(self, version: ProtocolVersion) -> Option<Request> {
        use DataType::{DataMdr as T1, DataMdrNo2 as T2};
        Some(match self {
            Self::Protocol => Request::new(T1, [0x00, 0x00], 0x01, None),
            Self::Model => Request::new(T1, [0x04, 0x01], 0x05, None),
            Self::Firmware => Request::new(T1, [0x04, 0x02], 0x05, None),
            Self::Support(T1) => Request::new(T1, [0x06, 0x00], 0x07, None),
            Self::Support(T2) if version == ProtocolVersion::V2 => {
                Request::new(T2, [0x06, 0x00], 0x07, None)
            }
            Self::Support(_) => return None,
            Self::Noise if version == ProtocolVersion::V1 => {
                Request::new(T1, command::v1::GET_NOISE_MODE, 0x67, Some(0x69))
            }
            Self::Noise => Request::new(T1, command::v2::GET_NOISE_MODE, 0x67, Some(0x69)),
            Self::NoiseCapability if version == ProtocolVersion::V2 => {
                Request::new(T1, command::v2::GET_NOISE_CAPABILITY, 0x61, None)
            }
            Self::NoiseCapability => return None,
            Self::Battery(id) if version == ProtocolVersion::V1 => v1::battery_request(id)?,
            Self::Battery(id) => v2::battery_request(id)?,
            Self::Setting(setting) if version == ProtocolVersion::V2 => {
                v2::setting_request(setting)?
            }
            Self::Setting(Setting::Codec) => Request::new(T1, [0x18, 0], 0x19, Some(0x1B)),
            Self::Setting(_) => return None,
            Self::SoundPressure(id @ 0..=3) if version == ProtocolVersion::V2 => {
                Request::new(T2, [0x5A, id], 0x5B, None)
            }
            Self::SoundPressure(_) => return None,
        })
    }

    pub fn decode(self, version: ProtocolVersion, frame: &Frame) -> Option<Report> {
        let request = self.request(version)?;
        if !request.matches(frame) && !request.matches_notification(frame) {
            return None;
        }
        let payload = &frame.payload;
        let body = &payload[2..];
        Some(match self {
            Self::Protocol if version == ProtocolVersion::V1 => {
                Report::Protocol(v1::protocol(body)?)
            }
            Self::Protocol => Report::Protocol(v2::protocol(body)?),
            Self::Model => Report::Model(exact_string(body)?),
            Self::Firmware => Report::Firmware(exact_string(body)?),
            Self::Support(table) => Report::Support {
                table,
                functions: if version == ProtocolVersion::V1 {
                    v1::support(body)?
                } else {
                    v2::support(body)?
                },
            },
            Self::Noise if version == ProtocolVersion::V1 => {
                Report::Noise(command::v1::noise_status(payload)?)
            }
            Self::Noise => Report::Noise(command::v2::noise_status(payload, payload[0])?),
            Self::NoiseCapability => Report::NoiseCapability(v2::noise_capability(body)?),
            Self::Battery(id) => Report::Battery(battery(version, id, body)?),
            Self::Setting(Setting::Codec) => {
                let [codec] = *body else { return None };
                Report::Setting(SettingReport::Codec(Codec::from(codec)))
            }
            Self::Setting(setting) => Report::Setting(v2::setting_report(setting, body)?),
            Self::SoundPressure(_) => {
                // `levelPerPeriod`, then why there is none: not playing, in a call or detached.
                // A WH-1000XM5 says 0 with an unknown cause instead of FF.
                let [level, _cause] = *body else { return None };
                Report::SoundPressure((!matches!(level, 0x00 | 0xFF)).then_some(level))
            }
        })
    }
}

impl From<u8> for Codec {
    fn from(value: u8) -> Self {
        match value {
            0x00 => Self::Unsettled,
            0x01 => Self::Sbc,
            0x02 => Self::Aac,
            0x10 => Self::Ldac,
            0x20 => Self::AptX,
            0x21 => Self::AptXHd,
            0x30 => Self::Lc3,
            _ => Self::Other(value),
        }
    }
}

impl Capabilities {
    pub fn has(&self, table: DataType, id: u8) -> bool {
        let functions = match table {
            DataType::DataMdr => &self.table1,
            DataType::DataMdrNo2 => &self.table2,
            _ => return false,
        };
        functions.iter().any(|entry| entry.id == id)
    }

    pub fn noise(&self, version: ProtocolVersion) -> bool {
        use DataType::DataMdr as T1;
        self.has(
            T1,
            match version {
                ProtocolVersion::V1 => 0x62,
                ProtocolVersion::V2 => 0x6B,
            },
        )
    }

    pub fn battery_inquiries(&self, version: ProtocolVersion) -> Vec<u8> {
        use DataType::DataMdr as T1;
        let mut inquiries = Vec::new();
        let variants = match version {
            ProtocolVersion::V1 => [(0x11, None), (0x15, None), (0x18, None)],
            ProtocolVersion::V2 => [(0x20, Some(0x28)), (0x21, Some(0x29)), (0x22, Some(0x2A))],
        };
        for (inquiry, (base, threshold)) in (0..).zip(variants) {
            if self.has(T1, base) {
                inquiries.push(inquiry);
            } else if threshold.is_some_and(|id| self.has(T1, id)) {
                inquiries.push(inquiry + 8);
            }
        }
        inquiries
    }

    /// Which reading of the sound pressure the headphones offer, if any.
    pub fn sound_pressure(&self, version: ProtocolVersion) -> Option<u8> {
        // `SAFE_LISTENING_HBS_1`, `TWS_1`, `HBS_2`, `TWS_2`: functions 50-53, inquiries 00-03.
        (0..=3)
            .find(|id| version == ProtocolVersion::V2 && self.has(DataType::DataMdrNo2, 0x50 + id))
    }

    pub fn settings(&self, version: ProtocolVersion) -> Vec<Setting> {
        match version {
            ProtocolVersion::V1 => self
                .has(DataType::DataMdr, 0x13)
                .then_some(Setting::Codec)
                .into_iter()
                .collect(),
            ProtocolVersion::V2 => v2::settings(self),
        }
    }
}

fn battery(version: ProtocolVersion, id: u8, body: &[u8]) -> Option<BatteryReport> {
    let entry = |level, charging, threshold: Option<u8>| Battery {
        percent: (level <= 100).then_some(level),
        charging: match (version, charging) {
            (_, 0) => ChargingStatus::NotCharging,
            (_, 1) => ChargingStatus::Charging,
            (ProtocolVersion::V2, 3) => ChargingStatus::Charged,
            _ => ChargingStatus::Unknown,
        },
        threshold: threshold.filter(|value| *value <= 100),
    };
    Some(match (id, body) {
        (0, &[level, charging]) => BatteryReport::Headset(entry(level, charging, None)),
        (1, &[left, lc, right, rc]) => BatteryReport::Earbuds {
            left: entry(left, lc, None),
            right: entry(right, rc, None),
        },
        (2, &[level, charging]) => BatteryReport::Case(entry(level, charging, None)),
        (8, &[level, charging, threshold]) => {
            BatteryReport::Headset(entry(level, charging, Some(threshold)))
        }
        (9, &[left, lc, right, rc, lt, rt]) => BatteryReport::Earbuds {
            left: entry(left, lc, Some(lt)),
            right: entry(right, rc, Some(rt)),
        },
        (10, &[level, charging, threshold]) => {
            BatteryReport::Case(entry(level, charging, Some(threshold)))
        }
        _ => return None,
    })
}

/// `MDRPrefixedString`: a length byte, then UTF-8. Returns the rest too.
pub(crate) fn string(bytes: &[u8]) -> Option<(String, &[u8])> {
    let (&length, bytes) = bytes.split_first()?;
    let (value, rest) = bytes.split_at_checked(length as usize)?;
    Some((std::str::from_utf8(value).ok()?.to_owned(), rest))
}

fn exact_string(bytes: &[u8]) -> Option<String> {
    let (value, rest) = string(bytes)?;
    rest.is_empty().then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_response_table_opcode_inquiry_and_payload_size() {
        let version = ProtocolVersion::V2;
        let query = Query::Battery(0);
        let request = query.request(version).unwrap();
        assert_eq!(request.payload, [0x22, 0]);
        // WH-1000XM5 2.5.1 read-only capture. A notification uses the same fields.
        let valid = Frame::new(DataType::DataMdr, 0, vec![0x23, 0, 42, 0]);
        let wrong_table = Frame::new(DataType::DataMdrNo2, 0, valid.payload.clone());
        let wrong_inquiry = Frame::new(DataType::DataMdr, 0, vec![0x23, 2, 42, 0]);
        let notification = Frame::new(DataType::DataMdr, 0, vec![0x25, 0, 42, 1]);
        let truncated = Frame::new(DataType::DataMdr, 0, vec![0x23, 0, 42]);
        assert!(request.matches(&valid));
        assert!(!request.matches(&wrong_table));
        assert!(!request.matches(&wrong_inquiry));
        assert!(!request.matches(&notification));
        assert!(request.matches_notification(&notification));
        assert!(query.decode(version, &truncated).is_none());
        assert_eq!(
            query.decode(version, &notification),
            Some(Report::Battery(BatteryReport::Headset(Battery {
                percent: Some(42),
                charging: ChargingStatus::Charging,
                threshold: None,
            })))
        );
    }

    #[test]
    fn v1_fixture_uses_single_byte_support_function_ids() {
        // WH-1000XM3-4.5.2 reference packet 000023, CONNECT_RET_SUPPORT_FUNCTION.
        let payload = vec![
            0x07, 0, 19, 0x11, 0xc1, 0x12, 0x13, 0x14, 0x30, 0x71, 0x62, 0x81, 0x42, 0x41, 0x51,
            0xa1, 0xe1, 0xe2, 0xd1, 0xd2, 0xf4, 0x39,
        ];
        let query = Query::Support(DataType::DataMdr);
        let Report::Support { functions, .. } = query
            .decode(
                ProtocolVersion::V1,
                &Frame::new(DataType::DataMdr, 1, payload),
            )
            .unwrap()
        else {
            panic!("expected support functions")
        };
        assert_eq!(functions.len(), 19);
        assert!(functions.iter().all(|function| function.priority.is_none()));
        assert!(
            Capabilities {
                table1: functions,
                table2: vec![]
            }
            .noise(ProtocolVersion::V1)
        );
    }

    #[test]
    fn decodes_xm5_ambient_level_ranges() {
        let query = Query::NoiseCapability;
        let request = query.request(ProtocolVersion::V2).unwrap();
        assert_eq!(request.payload, [0x60, 0x17]);
        assert!(query.request(ProtocolVersion::V1).is_none());
        // WH-1000XM5 2.5.1 read-only capture: NORMAL and VOICE, each 1..=20 step 1.
        let reply = Frame::new(
            DataType::DataMdr,
            0,
            vec![0x61, 0x17, 2, 0, 1, 20, 1, 1, 1, 20, 1],
        );
        let range = LevelRange {
            min: 1,
            max: 20,
            step: 1,
        };
        assert_eq!(
            query.decode(ProtocolVersion::V2, &reply),
            Some(Report::NoiseCapability(NoiseCapability {
                normal: Some(range),
                voice: Some(range),
            }))
        );
        assert!(!range.contains(0));
        assert!(range.contains(20));
        assert!(!range.contains(21));
        let truncated = Frame::new(DataType::DataMdr, 0, vec![0x61, 0x17, 2, 0, 1, 20, 1]);
        assert!(query.decode(ProtocolVersion::V2, &truncated).is_none());
        let inverted = Frame::new(DataType::DataMdr, 0, vec![0x61, 0x17, 1, 0, 9, 2, 1]);
        assert!(query.decode(ProtocolVersion::V2, &inverted).is_none());
    }

    #[test]
    fn reads_sound_pressure_from_the_advertised_variant() {
        let version = ProtocolVersion::V2;
        let advertises = |id| Capabilities {
            table1: vec![],
            table2: vec![SupportFunction { id, priority: None }],
        };
        // SAFE_LISTENING_HBS_1/TWS_1/HBS_2/TWS_2 are functions 50-53, inquiries 00-03.
        assert_eq!(advertises(0x50).sound_pressure(version), Some(0));
        assert_eq!(advertises(0x53).sound_pressure(version), Some(3));
        assert_eq!(advertises(0x54).sound_pressure(version), None);
        assert_eq!(
            advertises(0x50).sound_pressure(ProtocolVersion::V1),
            None,
            "v1 has no documented reading"
        );

        let query = Query::SoundPressure(3);
        let request = query.request(version).unwrap();
        assert_eq!(request.table, DataType::DataMdrNo2);
        assert_eq!(request.payload, [0x5A, 0x03]);
        assert!(query.request(ProtocolVersion::V1).is_none());
        assert!(Query::SoundPressure(4).request(version).is_none());

        // WF-1000XM5 6.1.0 reference packet 000138: nothing playing, so no level.
        let silent = Frame::new(DataType::DataMdrNo2, 0, vec![0x5B, 0x03, 0xFF, 0x00]);
        assert_eq!(
            query.decode(version, &silent),
            Some(Report::SoundPressure(None))
        );
        // WH-1000XM5 2.5.1, recorded while a player was playing: level 0 with a cause
        // the reference doesn't list. That's no reading either, rather than 0 dB.
        let hbs_1 = Query::SoundPressure(0);
        let unknown = Frame::new(DataType::DataMdrNo2, 0, vec![0x5B, 0x00, 0x00, 0x03]);
        assert_eq!(
            hbs_1.decode(version, &unknown),
            Some(Report::SoundPressure(None))
        );
        // Synthetic level in the field order of SafeListeningRetExtendedParam.
        let playing = Frame::new(DataType::DataMdrNo2, 0, vec![0x5B, 0x03, 0x48, 0xFF]);
        assert_eq!(
            query.decode(version, &playing),
            Some(Report::SoundPressure(Some(72)))
        );
        let truncated = Frame::new(DataType::DataMdrNo2, 0, vec![0x5B, 0x03, 0x48]);
        assert_eq!(query.decode(version, &truncated), None);
    }

    #[test]
    fn rejects_bad_support_count_and_string_prefix() {
        let version = ProtocolVersion::V2;
        let support = Frame::new(DataType::DataMdr, 0, vec![0x07, 0, 2, 0x20, 0xff]);
        assert!(
            Query::Support(DataType::DataMdr)
                .decode(version, &support)
                .is_none()
        );
        let name = Frame::new(DataType::DataMdr, 0, vec![0x05, 1, 4, b'X']);
        assert!(Query::Model.decode(version, &name).is_none());
    }
}
