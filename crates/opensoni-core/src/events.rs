//! What the headphones report on their own (v2): being taken off, Speak-to-Chat
//! starting, and how loud playback is.

use opensoni_proto::events::{self, Log, LogEntry};
use opensoni_proto::profile::{Query, Report};
use opensoni_proto::{DataType, Frame, ProtocolVersion};
use opensoni_transport::Transport;

use crate::{CoreError, Device, DeviceState};

/// Function IDs from `FunctionType` in mos9527's `ProtocolV2.hpp`.
const ACTION_LOG_NOTIFIER: u8 = 0xC1;
const TIME_SERIES_OPERATIONLOG_NOTIFIER: u8 = 0xC2;
const SMART_TALKING_MODE_TYPE2: u8 = 0xFC;

impl DeviceState {
    /// Whether the headphones can send this log.
    pub fn keeps(&self, log: Log) -> bool {
        let function = match log {
            Log::Action => ACTION_LOG_NOTIFIER,
            Log::Operation => TIME_SERIES_OPERATIONLOG_NOTIFIER,
        };
        self.capabilities.has(DataType::DataMdr, function)
    }

    /// Whether the headphones keep a log that tells when they come off.
    pub fn reports_wear(&self) -> bool {
        self.keeps(Log::Operation)
    }

    pub(crate) fn apply_event(&mut self, version: ProtocolVersion, frame: &Frame) {
        if version != ProtocolVersion::V2 {
            return;
        }
        if self.reports_wear()
            && let Some(worn) = LogEntry::from_frame(frame).and_then(|entry| entry.worn())
        {
            self.worn = Some(worn);
        }
        if self
            .capabilities
            .has(DataType::DataMdr, SMART_TALKING_MODE_TYPE2)
            && let Some(active) = events::speak_to_chat_active(frame)
        {
            self.speak_to_chat_active = Some(active);
        }
    }
}

impl<T: Transport> Device<T> {
    /// Asks the headphones to send one of their logs. The operation log says what
    /// happens to them, such as being taken off. They only ACK this, so there is
    /// nothing to read back.
    pub async fn watch_log(&self, log: Log, enabled: bool) -> Result<(), CoreError> {
        let mut exchange = self.exchanges.lock().await;
        let state = self.initialize_with(&mut exchange).await?;
        if self.version() != ProtocolVersion::V2 || !state.keeps(log) {
            return Err(CoreError::NotOffered(match log {
                Log::Action => "an action log",
                Log::Operation => "an operation log",
            }));
        }
        let payload = events::v2::watch_log(log, enabled);
        if let Err(error) = self.session.send(DataType::DataMdr, payload).await {
            self.invalidate();
            return Err(error);
        }
        Ok(())
    }

    /// Reads how loud playback is, in dB. `None` while nothing plays.
    pub async fn read_sound_pressure(&self) -> Result<Option<u8>, CoreError> {
        let mut exchange = self.exchanges.lock().await;
        let state = self.initialize_with(&mut exchange).await?;
        let inquiry = state
            .capabilities
            .sound_pressure(self.version())
            .ok_or(CoreError::NotOffered("a sound pressure reading"))?;
        let query = Query::SoundPressure(inquiry);
        match self.read(query, &mut exchange).await? {
            Report::SoundPressure(level) => Ok(level),
            _ => Err(CoreError::NoResponse(query)),
        }
    }
}
