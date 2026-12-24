//! Device sessions and typed state for Sony headphones.

mod behaviour;
mod events;
mod session;
mod sound;

pub use behaviour::{AutoPowerOffState, GeneralSetting, SpeakToChatState};
pub use session::{Session, SessionConfig};
pub use sound::{Applied, EqualizerState};

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use opensoni_proto::command::{self, NoiseMode, NoiseStatus};
use opensoni_proto::profile::{
    Battery, BatteryReport, Capabilities, NoiseCapability, ProtocolInfo, Query, Report, Setting,
    SettingReport,
};
use opensoni_proto::{DataType, Frame, ProtocolVersion};
use opensoni_transport::Transport;
use tokio::sync::{Mutex, broadcast, watch};

const RESPONSE_TIMEOUT: Duration = Duration::from_secs(2);
const MODE_NOTIFICATION_TIMEOUT: Duration = Duration::from_millis(800);

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("the device didn't acknowledge the command after {attempts} attempts")]
    NoAck { attempts: u32 },
    #[error("the connection to the device is closed")]
    Disconnected,
    #[error("the headphones did not report {0:?}")]
    NoResponse(Query),
    #[error("the headphones don't advertise {0:?} in a supported layout")]
    Unsupported(Query),
    #[error("the headphones did not confirm the requested noise mode")]
    ModeNotConfirmed,
    #[error("the headphones did not confirm the new {0:?} setting")]
    NotConfirmed(Setting),
    #[error("{0}")]
    InvalidValue(String),
    #[error("the headphones aren't waiting for an answer")]
    NoAlert,
    #[error("these headphones don't offer {0}")]
    NotOffered(&'static str),
    #[error(transparent)]
    Command(#[from] command::CommandError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BatteryState {
    pub headset: Option<Battery>,
    pub left: Option<Battery>,
    pub right: Option<Battery>,
    pub case: Option<Battery>,
}

/// A snapshot of settings reported by the current connection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceState {
    pub connected: bool,
    pub initialized: bool,
    pub protocol: Option<ProtocolInfo>,
    pub model: Option<String>,
    pub firmware: Option<String>,
    pub capabilities: Capabilities,
    pub noise: Option<NoiseStatus>,
    pub noise_mode: Option<NoiseMode>,
    /// Ambient level ranges the headphones report. `None` on v1 or before it is read.
    pub noise_capability: Option<NoiseCapability>,
    pub batteries: BatteryState,
    pub battery_percent: Option<u8>,
    pub settings: HashMap<Setting, SettingReport>,
    /// Whether the headphones are on your head. `None` until their log says so,
    /// which needs [`Device::watch_log`].
    pub worn: Option<bool>,
    /// Whether Speak-to-Chat is holding playback right now. `None` until the
    /// headphones mention it.
    pub speak_to_chat_active: Option<bool>,
    /// The last reading of [`Device::read_sound_pressure`], in dB.
    pub sound_pressure: Option<u8>,
    pub unavailable: Vec<Query>,
    /// The latest fixed-message alert, until it is answered.
    pub alert: Option<opensoni_proto::sound::Alert>,
}

impl DeviceState {
    fn apply(&mut self, query: Query, report: Report) {
        match report {
            Report::Protocol(info) => self.protocol = Some(info),
            Report::Model(model) => self.model = Some(model),
            Report::Firmware(version) => self.firmware = Some(version),
            Report::Support {
                table: DataType::DataMdr,
                functions,
            } => self.capabilities.table1 = functions,
            Report::Support {
                table: DataType::DataMdrNo2,
                functions,
            } => self.capabilities.table2 = functions,
            Report::Support { .. } => {}
            Report::Noise(status) => {
                self.noise = Some(status);
                self.noise_mode = Some(status.mode);
            }
            Report::NoiseCapability(capability) => self.noise_capability = Some(capability),
            Report::Battery(BatteryReport::Headset(battery)) => {
                self.batteries.headset = Some(battery);
                self.battery_percent = battery.percent;
            }
            Report::Battery(BatteryReport::Earbuds { left, right }) => {
                self.batteries.left = Some(left);
                self.batteries.right = Some(right);
            }
            Report::Battery(BatteryReport::Case(battery)) => self.batteries.case = Some(battery),
            Report::SoundPressure(level) => self.sound_pressure = level,
            Report::Setting(report) => {
                if let Query::Setting(setting) = query {
                    self.settings.insert(setting, report);
                }
            }
        }
        self.unavailable.retain(|missing| *missing != query);
    }

    fn apply_frame(&mut self, version: ProtocolVersion, frame: &Frame) {
        self.apply_alert(version, frame);
        self.apply_event(version, frame);
        let discovery = [
            Query::Protocol,
            Query::Model,
            Query::Firmware,
            Query::Support(DataType::DataMdr),
            Query::Support(DataType::DataMdrNo2),
        ];
        let has_noise = self.capabilities.noise(version);
        let noise = [Query::NoiseCapability, Query::Noise]
            .into_iter()
            .filter(move |_| has_noise);
        let batteries = self
            .capabilities
            .battery_inquiries(version)
            .into_iter()
            .map(Query::Battery);
        let settings = self
            .capabilities
            .settings(version)
            .into_iter()
            .map(Query::Setting);
        let sound_pressure = self
            .capabilities
            .sound_pressure(version)
            .map(Query::SoundPressure);
        for query in discovery
            .into_iter()
            .chain(noise)
            .chain(batteries)
            .chain(settings)
            .chain(sound_pressure)
        {
            if let Some(report) = query.decode(version, frame) {
                self.apply(query, report);
                break;
            }
        }
    }
}

#[derive(Default)]
struct ExchangeState {
    // A reply after a timeout cannot be distinguished from a new reply with
    // the same selector. Reconnect before issuing that GET again.
    timed_out: HashSet<Query>,
}

pub struct Device<T: Transport> {
    session: Session<T>,
    version: ProtocolVersion,
    exchanges: Mutex<ExchangeState>,
    state: watch::Sender<DeviceState>,
}

impl<T: Transport> Device<T> {
    pub fn new(transport: T, version: ProtocolVersion) -> Self {
        Self::with_config(transport, version, SessionConfig::default())
    }

    pub fn with_config(transport: T, version: ProtocolVersion, config: SessionConfig) -> Self {
        let state = watch::Sender::new(DeviceState {
            connected: true,
            ..Default::default()
        });
        let session = Session::with_listener(transport, config, {
            let state = state.clone();
            move |frame| {
                state.send_if_modified(|snapshot| {
                    let previous = snapshot.clone();
                    if let Some(frame) = frame {
                        if snapshot.connected {
                            snapshot.apply_frame(version, frame);
                        }
                    } else {
                        *snapshot = DeviceState::default();
                    }
                    *snapshot != previous
                });
            }
        });
        Self {
            session,
            version,
            exchanges: Mutex::default(),
            state,
        }
    }

    pub fn version(&self) -> ProtocolVersion {
        self.version
    }

    pub fn state(&self) -> watch::Receiver<DeviceState> {
        self.state.subscribe()
    }

    pub fn frames(&self) -> broadcast::Receiver<Frame> {
        self.session.frames()
    }

    /// Discover identity and capabilities and read the settings with known layouts.
    /// Optional reads can time out independently of the rest of the snapshot.
    pub async fn initialize(&self) -> Result<DeviceState, CoreError> {
        let mut exchange = self.exchanges.lock().await;
        self.initialize_with(&mut exchange).await
    }

    async fn initialize_with(
        &self,
        exchange: &mut ExchangeState,
    ) -> Result<DeviceState, CoreError> {
        {
            let current = self.state.borrow();
            if !current.connected {
                return Err(CoreError::Disconnected);
            }
            if current.initialized {
                return Ok(current.clone());
            }
        }

        let Report::Protocol(protocol) = self.read(Query::Protocol, exchange).await? else {
            return Err(CoreError::NoResponse(Query::Protocol));
        };
        for query in [Query::Model, Query::Firmware] {
            self.read_optional(query, exchange).await?;
        }
        if protocol.table1 {
            self.read(Query::Support(DataType::DataMdr), exchange)
                .await?;
        }
        if protocol.table2 {
            self.read_optional(Query::Support(DataType::DataMdrNo2), exchange)
                .await?;
        }

        let caps = self.state.borrow().capabilities.clone();
        let noise_capability = (caps.noise(self.version) && self.version == ProtocolVersion::V2)
            .then_some(Query::NoiseCapability);
        let noise = caps.noise(self.version).then_some(Query::Noise);
        let batteries = caps
            .battery_inquiries(self.version)
            .into_iter()
            .map(Query::Battery);
        let settings = caps.settings(self.version).into_iter().map(Query::Setting);
        for query in noise_capability
            .into_iter()
            .chain(noise)
            .chain(batteries)
            .chain(settings)
        {
            self.read_optional(query, exchange).await?;
        }

        self.state.send_if_modified(|state| {
            state.initialized = state.connected;
            state.initialized
        });
        let snapshot = self.state.borrow().clone();
        if !snapshot.connected {
            return Err(CoreError::Disconnected);
        }
        Ok(snapshot)
    }

    pub async fn noise_status(&self) -> Result<NoiseStatus, CoreError> {
        let mut exchange = self.exchanges.lock().await;
        let snapshot = self.initialize_with(&mut exchange).await?;
        snapshot
            .noise
            .ok_or(if snapshot.capabilities.noise(self.version) {
                CoreError::NoResponse(Query::Noise)
            } else {
                CoreError::Unsupported(Query::Noise)
            })
    }

    pub async fn battery_status(&self) -> Result<BatteryState, CoreError> {
        Ok(self.initialize().await?.batteries)
    }

    pub async fn get_setting(&self, setting: Setting) -> Result<Option<SettingReport>, CoreError> {
        Ok(self.initialize().await?.settings.remove(&setting))
    }

    /// Switches the noise mode. The ambient level the headphones store stays as it
    /// is, unless `mode` brings its own.
    pub async fn set_noise_mode(&self, mode: NoiseMode) -> Result<(), CoreError> {
        self.write_noise(mode, None).await
    }

    /// Puts back a noise state read earlier, including the ambient level stored
    /// while another mode is on. v1 headphones only take the mode.
    pub async fn restore_noise(&self, state: NoiseStatus) -> Result<(), CoreError> {
        self.write_noise(state.mode, Some(state)).await
    }

    /// Writes `mode` with the `stored` ambient settings, or the current ones.
    async fn write_noise(
        &self,
        mode: NoiseMode,
        stored: Option<NoiseStatus>,
    ) -> Result<(), CoreError> {
        let mut exchange = self.exchanges.lock().await;
        // The v1 demo and existing users can still construct an ACK-only session.
        if self.version == ProtocolVersion::V1 && self.state.borrow().protocol.is_none() {
            self.session
                .send(DataType::DataMdr, command::v1::set_noise_mode(mode)?)
                .await?;
            self.state
                .send_modify(|state| state.noise_mode = state.connected.then_some(mode));
            return Ok(());
        }
        let current = self.initialize_with(&mut exchange).await?;
        if !current.capabilities.noise(self.version) {
            return Err(CoreError::Unsupported(Query::Noise));
        }
        if let (NoiseMode::Ambient { level, voice_focus }, Some(capability)) =
            (mode, current.noise_capability)
            && capability
                .ambient_range(voice_focus)
                .is_some_and(|range| !range.contains(level))
        {
            return Err(command::CommandError::AmbientLevelOutOfRange(level).into());
        }
        let current = current.noise.ok_or(CoreError::NoResponse(Query::Noise))?;
        let stored = stored.unwrap_or(current);
        if current == (NoiseStatus { mode, ..stored }) {
            return Ok(());
        }

        let payload = match self.version {
            ProtocolVersion::V1 => command::v1::set_noise_mode(mode)?,
            ProtocolVersion::V2 => command::v2::set_noise_mode(mode, stored)?,
        };
        let request = Query::Noise
            .request(self.version)
            .ok_or(CoreError::Unsupported(Query::Noise))?;
        let mut frames = self.frames();
        if let Err(error) = self.session.send(DataType::DataMdr, payload).await {
            self.invalidate();
            return Err(error);
        }
        if session::wait_for_frame(&mut frames, MODE_NOTIFICATION_TIMEOUT, |frame| {
            if !request.matches_notification(frame) {
                return None;
            }
            match Query::Noise.decode(self.version, frame) {
                Some(Report::Noise(status)) if status.mode == mode => Some(()),
                _ => None,
            }
        })
        .await
        .is_some()
        {
            return Ok(());
        }
        match self.read(Query::Noise, &mut exchange).await? {
            Report::Noise(status) if status.mode == mode => Ok(()),
            _ => Err(CoreError::ModeNotConfirmed),
        }
    }

    async fn read_optional(
        &self,
        query: Query,
        exchange: &mut ExchangeState,
    ) -> Result<(), CoreError> {
        match self.read(query, exchange).await {
            Ok(_) | Err(CoreError::NoResponse(_)) => Ok(()),
            Err(error) => Err(error),
        }
    }

    async fn read(&self, query: Query, exchange: &mut ExchangeState) -> Result<Report, CoreError> {
        if exchange.timed_out.contains(&query) {
            return Err(CoreError::NoResponse(query));
        }
        let request = query
            .request(self.version)
            .ok_or(CoreError::Unsupported(query))?;
        match self
            .session
            .request(request, RESPONSE_TIMEOUT, |frame| {
                query.decode(self.version, frame)
            })
            .await
        {
            Ok(Some(report)) => Ok(report),
            Ok(None) if self.state.borrow().connected => {
                exchange.timed_out.insert(query);
                self.state
                    .send_modify(|state| state.unavailable.push(query));
                Err(CoreError::NoResponse(query))
            }
            Ok(None) => Err(CoreError::Disconnected),
            Err(error) => {
                self.invalidate();
                Err(error)
            }
        }
    }

    fn invalidate(&self) {
        self.state
            .send_modify(|state| *state = DeviceState::default());
    }
}

#[cfg(test)]
mod tests;
