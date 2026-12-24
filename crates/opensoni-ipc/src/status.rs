//! The status schema shared by `opensoni status --json` and the socket API.
//!
//! [`SCHEMA`] goes up whenever a field changes meaning or disappears. New
//! optional fields keep the number, so scripts should ignore fields they don't
//! know.

use opensoni_core::DeviceState;
use opensoni_proto::ProtocolVersion;
use opensoni_proto::behaviour::{
    NoiseButton, StcSensitivity, StcTimeout, auto_power_off_label, general_setting_label,
};
use opensoni_proto::command::NoiseMode;
use opensoni_proto::profile::{BandInfo, ChargingStatus, Codec, ConnectionPriority, LevelRange};
use opensoni_proto::sound::{alert_text, preset_name};
use opensoni_transport::DeviceInfo;
use serde::{Deserialize, Serialize};

/// Version of [`Status`].
pub const SCHEMA: u32 = 1;

/// Everything a script or status bar needs, with or without headphones.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub schema: u32,
    pub state: Connection,
    /// Why there are no headphones, or what went wrong.
    pub message: Option<String>,
    pub device: Option<DeviceStatus>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Connection {
    /// No connected headphones yet.
    Searching,
    /// Headphones found; reading their settings.
    Connecting,
    Connected,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceStatus {
    pub address: String,
    pub name: String,
    pub model: Option<String>,
    pub firmware: Option<String>,
    pub protocol: Protocol,
    /// The headset battery (or the lowest earbud) in percent, for status bars.
    pub battery: Option<u8>,
    pub batteries: Batteries,
    pub noise: Option<Noise>,
    pub equalizer: Option<Equalizer>,
    pub dsee: Option<bool>,
    pub codec: Option<String>,
    pub connection_priority: Option<Priority>,
    pub speak_to_chat: Option<SpeakToChat>,
    pub auto_pause: Option<bool>,
    pub auto_power_off: Option<AutoPowerOff>,
    pub noise_button: Option<NoiseCycle>,
    pub general: Vec<General>,
    pub voice_guidance: Option<bool>,
    pub paired_devices: Option<PairedDevices>,
    /// Whether the headphones are on your head. `None` until they report a change,
    /// which they only do after "Pause when taken off" or the listening log asked.
    pub worn: Option<bool>,
    /// Loudness of playback in dB at the last reading, which the listening log takes
    /// about once a minute. `None` when nothing played then.
    pub sound_pressure: Option<u8>,
    /// A question the headphones wait on, such as after a priority change.
    pub alert: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Protocol {
    pub version: Version,
    /// MDR revision as 8 hex digits, once read.
    pub revision: Option<String>,
    /// Supported function IDs per table, as hex (`"0x22"`, or `"0x22/0x01"` with a priority).
    pub table1: Vec<String>,
    pub table2: Vec<String>,
    /// Settings the headphones advertise but didn't answer for.
    pub no_reply: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Version {
    V1,
    V2,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Batteries {
    pub headset: Option<Battery>,
    pub left: Option<Battery>,
    pub right: Option<Battery>,
    pub case: Option<Battery>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Battery {
    pub percent: Option<u8>,
    pub charging: Charging,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Charging {
    NotCharging,
    Charging,
    Charged,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Noise {
    pub mode: Mode,
    /// The stored ambient level, also when another mode is active.
    pub ambient_level: u8,
    pub voice_focus: bool,
    pub ambient_range: Option<Range>,
    pub ambient_range_voice: Option<Range>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Off,
    NoiseCancelling,
    Ambient,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Range {
    pub min: u8,
    pub max: u8,
    pub step: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Equalizer {
    /// `false` while the headphones disable the equaliser.
    pub available: bool,
    pub preset: Preset,
    pub presets: Vec<Preset>,
    /// Highest level either side of zero.
    pub max_level: i8,
    pub clear_bass: Option<i8>,
    pub bands: Vec<Band>,
    /// Whether the bands can be edited with the selected preset.
    pub editable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preset {
    pub id: u8,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Band {
    /// `"400 Hz"`, `"2.5 kHz"`, or `"Band 3"` when the headphones don't say.
    pub label: String,
    pub level: i8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    SoundQuality,
    ConnectionStability,
    LowLatency,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeakToChat {
    pub enabled: bool,
    pub sensitivity: Option<Sensitivity>,
    pub timeout: Option<Timeout>,
    /// The headphones heard you talk and are holding playback. `None` until they
    /// mention it.
    pub active: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sensitivity {
    Auto,
    High,
    Low,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Timeout {
    Short,
    Standard,
    Long,
    Never,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoPowerOff {
    pub current: Choice,
    pub options: Vec<Choice>,
}

/// A value the headphones define, with its byte and a readable label.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub id: u8,
    pub label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoiseCycle {
    NcAmb,
    NcAmbOff,
    NcOff,
    AmbOff,
    /// A cycle OpenSoni doesn't know.
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct General {
    /// `1`–`4` for `D1`–`D4`.
    pub slot: u8,
    /// The headphones' own name, such as `TOUCH_PANEL_SETTING`.
    pub name: String,
    pub label: String,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairedDevices {
    pub paired: u8,
    pub connected: u8,
}

impl Status {
    pub fn searching(message: impl Into<String>) -> Self {
        Self {
            schema: SCHEMA,
            state: Connection::Searching,
            message: Some(message.into()),
            device: None,
        }
    }

    pub fn connecting(info: &DeviceInfo) -> Self {
        Self {
            schema: SCHEMA,
            state: Connection::Connecting,
            message: None,
            device: Some(DeviceStatus::new(info, &DeviceState::default())),
        }
    }

    pub fn connected(info: &DeviceInfo, state: &DeviceState) -> Self {
        Self {
            schema: SCHEMA,
            state: Connection::Connected,
            message: None,
            device: Some(DeviceStatus::new(info, state)),
        }
    }
}

impl DeviceStatus {
    pub fn new(info: &DeviceInfo, state: &DeviceState) -> Self {
        let batteries = Batteries {
            headset: state.batteries.headset.map(Battery::from),
            left: state.batteries.left.map(Battery::from),
            right: state.batteries.right.map(Battery::from),
            case: state.batteries.case.map(Battery::from),
        };
        let earbuds = [batteries.left, batteries.right]
            .iter()
            .flatten()
            .filter_map(|battery| battery.percent)
            .min();
        Self {
            address: info.address.clone(),
            name: info.name.clone(),
            model: state.model.clone(),
            firmware: state.firmware.clone(),
            protocol: Protocol {
                version: match info.version {
                    ProtocolVersion::V1 => Version::V1,
                    ProtocolVersion::V2 => Version::V2,
                },
                revision: state
                    .protocol
                    .map(|protocol| format!("{:08X}", protocol.revision)),
                table1: functions(&state.capabilities.table1),
                table2: functions(&state.capabilities.table2),
                no_reply: state
                    .unavailable
                    .iter()
                    .map(|query| format!("{query:?}"))
                    .collect(),
            },
            battery: state.battery_percent.or(earbuds),
            batteries,
            noise: state.noise.map(|noise| Noise {
                mode: match noise.mode {
                    NoiseMode::Off => Mode::Off,
                    NoiseMode::NoiseCancelling => Mode::NoiseCancelling,
                    NoiseMode::Ambient { .. } => Mode::Ambient,
                },
                ambient_level: noise.ambient_level,
                voice_focus: noise.voice_focus,
                ambient_range: state
                    .noise_capability
                    .and_then(|capability| capability.normal)
                    .map(Range::from),
                ambient_range_voice: state
                    .noise_capability
                    .and_then(|capability| capability.voice)
                    .map(Range::from),
            }),
            equalizer: state.equalizer().map(|eq| Equalizer {
                available: eq.available,
                editable: eq.editable(),
                preset: Preset {
                    id: eq.preset,
                    name: eq
                        .presets
                        .iter()
                        .find(|(id, _)| *id == eq.preset)
                        .map_or_else(|| preset_name(eq.preset), |(_, name)| name.clone()),
                },
                presets: eq
                    .presets
                    .iter()
                    .map(|(id, name)| Preset {
                        id: *id,
                        name: name.clone(),
                    })
                    .collect(),
                max_level: eq.layout.max_level,
                clear_bass: eq.clear_bass,
                bands: eq
                    .bands
                    .iter()
                    .enumerate()
                    .map(|(index, (info, level))| Band {
                        label: band_label(*info, index),
                        level: *level,
                    })
                    .collect(),
            }),
            dsee: state.dsee(),
            codec: state.codec().map(codec_label),
            connection_priority: state.connection_priority().map(|priority| match priority {
                ConnectionPriority::SoundQuality => Priority::SoundQuality,
                ConnectionPriority::ConnectionStability => Priority::ConnectionStability,
                ConnectionPriority::LowLatency => Priority::LowLatency,
            }),
            speak_to_chat: state.speak_to_chat().map(|stc| SpeakToChat {
                enabled: stc.enabled,
                sensitivity: stc.sensitivity.map(Sensitivity::from),
                timeout: stc.timeout.map(Timeout::from),
                active: state.speak_to_chat_active,
            }),
            auto_pause: state.auto_pause(),
            auto_power_off: state.auto_power_off().map(|auto_off| AutoPowerOff {
                current: Choice::auto_power_off(auto_off.current),
                options: auto_off
                    .options
                    .iter()
                    .map(|option| Choice::auto_power_off(*option))
                    .collect(),
            }),
            noise_button: state
                .noise_button()
                .map(|button| button.map_or(NoiseCycle::Unknown, NoiseCycle::from)),
            general: state
                .general_settings()
                .into_iter()
                .map(|setting| General {
                    slot: setting.slot,
                    label: general_setting_label(&setting.name),
                    name: setting.name,
                    enabled: setting.enabled,
                })
                .collect(),
            voice_guidance: state.voice_guidance(),
            paired_devices: state
                .paired_devices()
                .map(|(paired, connected)| PairedDevices { paired, connected }),
            worn: state.worn,
            sound_pressure: state.sound_pressure,
            alert: state.alert.map(|alert| alert_text(alert.message)),
        }
    }
}

impl Choice {
    fn auto_power_off(id: u8) -> Self {
        Self {
            id,
            label: auto_power_off_label(id),
        }
    }
}

impl From<opensoni_proto::profile::Battery> for Battery {
    fn from(battery: opensoni_proto::profile::Battery) -> Self {
        Self {
            percent: battery.percent,
            charging: match battery.charging {
                ChargingStatus::NotCharging => Charging::NotCharging,
                ChargingStatus::Charging => Charging::Charging,
                ChargingStatus::Charged => Charging::Charged,
                ChargingStatus::Unknown => Charging::Unknown,
            },
        }
    }
}

impl From<LevelRange> for Range {
    fn from(range: LevelRange) -> Self {
        Self {
            min: range.min,
            max: range.max,
            step: range.step,
        }
    }
}

impl From<StcSensitivity> for Sensitivity {
    fn from(value: StcSensitivity) -> Self {
        match value {
            StcSensitivity::Auto => Self::Auto,
            StcSensitivity::High => Self::High,
            StcSensitivity::Low => Self::Low,
        }
    }
}

impl From<Sensitivity> for StcSensitivity {
    fn from(value: Sensitivity) -> Self {
        match value {
            Sensitivity::Auto => Self::Auto,
            Sensitivity::High => Self::High,
            Sensitivity::Low => Self::Low,
        }
    }
}

impl From<StcTimeout> for Timeout {
    fn from(value: StcTimeout) -> Self {
        match value {
            StcTimeout::Short => Self::Short,
            StcTimeout::Standard => Self::Standard,
            StcTimeout::Long => Self::Long,
            StcTimeout::Never => Self::Never,
        }
    }
}

impl From<Timeout> for StcTimeout {
    fn from(value: Timeout) -> Self {
        match value {
            Timeout::Short => Self::Short,
            Timeout::Standard => Self::Standard,
            Timeout::Long => Self::Long,
            Timeout::Never => Self::Never,
        }
    }
}

impl From<NoiseButton> for NoiseCycle {
    fn from(value: NoiseButton) -> Self {
        match value {
            NoiseButton::CancelAmbient => Self::NcAmb,
            NoiseButton::CancelAmbientOff => Self::NcAmbOff,
            NoiseButton::CancelOff => Self::NcOff,
            NoiseButton::AmbientOff => Self::AmbOff,
        }
    }
}

impl NoiseCycle {
    /// The headphones' value, or `None` for [`NoiseCycle::Unknown`].
    pub fn button(self) -> Option<NoiseButton> {
        Some(match self {
            Self::NcAmb => NoiseButton::CancelAmbient,
            Self::NcAmbOff => NoiseButton::CancelAmbientOff,
            Self::NcOff => NoiseButton::CancelOff,
            Self::AmbOff => NoiseButton::AmbientOff,
            Self::Unknown => return None,
        })
    }
}

impl From<Priority> for ConnectionPriority {
    fn from(value: Priority) -> Self {
        match value {
            Priority::SoundQuality => Self::SoundQuality,
            Priority::ConnectionStability => Self::ConnectionStability,
            Priority::LowLatency => Self::LowLatency,
        }
    }
}

fn functions(functions: &[opensoni_proto::profile::SupportFunction]) -> Vec<String> {
    functions
        .iter()
        .map(|function| match function.priority {
            Some(priority) => format!("{:#04x}/{priority:#04x}", function.id),
            None => format!("{:#04x}", function.id),
        })
        .collect()
}

/// `"400 Hz"`, `"2.5 kHz"`, or `"Band 3"` when the headphones don't say.
pub fn band_label(info: Option<BandInfo>, index: usize) -> String {
    match info {
        Some(BandInfo::Hz(hz)) if hz >= 1000 && hz % 100 == 0 => {
            format!("{} kHz", f32::from(hz) / 1000.0)
        }
        Some(BandInfo::Hz(hz)) => format!("{hz} Hz"),
        Some(BandInfo::Khz(khz)) => format!("{khz} kHz"),
        _ => format!("Band {}", index + 1),
    }
}

pub fn codec_label(codec: Codec) -> String {
    match codec {
        Codec::Unsettled => "Not negotiated yet".into(),
        Codec::Sbc => "SBC".into(),
        Codec::Aac => "AAC".into(),
        Codec::Ldac => "LDAC".into(),
        Codec::AptX => "aptX".into(),
        Codec::AptXHd => "aptX HD".into(),
        Codec::Lc3 => "LC3".into(),
        Codec::Other(value) => format!("Codec {value:#04x}"),
    }
}
