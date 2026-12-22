//! Sound settings: equaliser, DSEE, codec and connection priority (v2).

use opensoni_proto::profile::{
    BandInfo, Codec, ConnectionPriority, Query, Report, Setting, SettingReport,
};
use opensoni_proto::sound::{self, Alert, EqualizerLayout};
use opensoni_proto::{DataType, ProtocolVersion};
use opensoni_transport::Transport;

use crate::{CoreError, Device, DeviceState, MODE_NOTIFICATION_TIMEOUT, session};

/// How long to watch for an alert before reading back a setting that has no notification.
const WRITE_SETTLE_TIME: std::time::Duration = std::time::Duration::from_millis(200);

/// Function IDs from `FunctionType` in mos9527's `ProtocolV2.hpp`.
const FIXED_MESSAGE: u8 = 0x90;

/// What happened after a write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    /// The headphones reported the new value.
    Confirmed,
    /// The headphones raised an alert and wait for [`Device::respond_alert`].
    NeedsAnswer(Alert),
}

/// The equaliser as the UI shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EqualizerState {
    /// `false` while the headphones disable the equaliser.
    pub available: bool,
    pub preset: u8,
    /// Preset IDs with display names, in the device's order.
    pub presets: Vec<(u8, String)>,
    pub layout: EqualizerLayout,
    pub clear_bass: Option<i8>,
    /// Level per band, with what the band controls when the device says so.
    pub bands: Vec<(Option<BandInfo>, i8)>,
}

impl EqualizerState {
    /// Whether the band levels can be edited for the selected preset.
    pub fn editable(&self) -> bool {
        self.available && sound::preset_is_custom(self.preset)
    }
}

impl DeviceState {
    pub fn equalizer(&self) -> Option<EqualizerState> {
        let Some(SettingReport::Equalizer { preset, steps }) =
            self.settings.get(&Setting::Equalizer)
        else {
            return None;
        };
        let capabilities = match self.settings.get(&Setting::EqualizerCapabilities) {
            Some(SettingReport::EqualizerCapabilities(caps)) => Some(caps),
            _ => None,
        };
        let band_info = match self.settings.get(&Setting::EqualizerBands) {
            Some(SettingReport::EqualizerBands(bands)) => Some(bands.as_slice()),
            _ => None,
        };
        let layout = EqualizerLayout::new(capabilities, band_info, steps.len());
        let (clear_bass, levels) = layout.decode(steps);
        // Band info lists the Clear Bass slot first when the layout has one.
        let labels: Vec<BandInfo> = band_info
            .unwrap_or_default()
            .iter()
            .copied()
            .filter(|band| !matches!(band, BandInfo::Specific(_)))
            .collect();
        let bands = levels
            .into_iter()
            .enumerate()
            .map(|(index, level)| (labels.get(index).copied(), level))
            .collect();
        let presets = capabilities
            .map(|caps| {
                caps.presets
                    .iter()
                    .map(|(id, name)| {
                        let name = if name.is_empty() {
                            sound::preset_name(*id)
                        } else {
                            name.clone()
                        };
                        (*id, name)
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(EqualizerState {
            available: !matches!(
                self.settings.get(&Setting::EqualizerAvailable),
                Some(SettingReport::EqualizerAvailable(false))
            ),
            preset: *preset,
            presets,
            layout,
            clear_bass,
            bands,
        })
    }

    pub fn dsee(&self) -> Option<bool> {
        match self.settings.get(&Setting::Dsee) {
            Some(SettingReport::DseeAuto(auto)) => Some(*auto),
            _ => None,
        }
    }

    pub fn codec(&self) -> Option<Codec> {
        match self.settings.get(&Setting::Codec) {
            Some(SettingReport::Codec(codec)) => Some(*codec),
            _ => None,
        }
    }

    pub fn connection_priority(&self) -> Option<ConnectionPriority> {
        [
            Setting::ConnectionPriorityWithLdac,
            Setting::ConnectionPriority,
        ]
        .iter()
        .find_map(|setting| match self.settings.get(setting) {
            Some(SettingReport::ConnectionPriority(priority)) => Some(*priority),
            _ => None,
        })
    }

    pub(crate) fn apply_alert(&mut self, version: ProtocolVersion, frame: &opensoni_proto::Frame) {
        if version == ProtocolVersion::V2
            && frame.data_type == DataType::DataMdr
            && self.capabilities.has(DataType::DataMdr, FIXED_MESSAGE)
            && let Some(alert) = Alert::decode(&frame.payload)
        {
            self.alert = Some(alert);
        }
    }
}

impl<T: Transport> Device<T> {
    /// Selects an equaliser preset the headphones list.
    pub async fn set_eq_preset(&self, preset: u8) -> Result<Applied, CoreError> {
        let state = self.initialize().await?;
        let equalizer = state
            .equalizer()
            .ok_or(CoreError::Unsupported(Query::Setting(Setting::Equalizer)))?;
        if !equalizer.presets.iter().any(|(id, _)| *id == preset) {
            return Err(CoreError::InvalidValue(format!(
                "preset {preset:#04x} isn't offered by these headphones"
            )));
        }
        self.write_setting(
            Setting::Equalizer,
            sound::v2::set_eq_preset(preset),
            |report| matches!(report, SettingReport::Equalizer { preset: p, .. } if *p == preset),
        )
        .await
    }

    /// Writes Clear Bass (when the layout has it) and every band level for the current custom preset.
    pub async fn set_eq_bands(
        &self,
        clear_bass: Option<i8>,
        bands: &[i8],
    ) -> Result<Applied, CoreError> {
        let state = self.initialize().await?;
        let equalizer = state
            .equalizer()
            .ok_or(CoreError::Unsupported(Query::Setting(Setting::Equalizer)))?;
        if !equalizer.editable() {
            return Err(CoreError::InvalidValue(format!(
                "{} can't be edited; select a custom preset first",
                sound::preset_name(equalizer.preset)
            )));
        }
        if bands.len() != equalizer.bands.len() {
            return Err(CoreError::InvalidValue(format!(
                "these headphones have {} bands",
                equalizer.bands.len()
            )));
        }
        let steps = equalizer.layout.encode(clear_bass, bands).ok_or_else(|| {
            CoreError::InvalidValue(format!(
                "levels must be within ±{}{}",
                equalizer.layout.max_level,
                if equalizer.layout.clear_bass {
                    ", with Clear Bass"
                } else {
                    ", without Clear Bass"
                }
            ))
        })?;
        let payload = sound::v2::set_eq_steps(equalizer.preset, &steps)
            .ok_or_else(|| CoreError::InvalidValue("too many bands".into()))?;
        self.write_setting(
            Setting::Equalizer,
            payload,
            |report| matches!(report, SettingReport::Equalizer { steps: s, .. } if *s == steps),
        )
        .await
    }

    /// Turns DSEE upscaling to auto or off.
    pub async fn set_dsee(&self, auto: bool) -> Result<Applied, CoreError> {
        self.write_setting(Setting::Dsee, sound::v2::set_dsee(auto), |report| {
            *report == SettingReport::DseeAuto(auto)
        })
        .await
    }

    /// Chooses sound quality or connection stability.
    pub async fn set_connection_priority(
        &self,
        priority: ConnectionPriority,
    ) -> Result<Applied, CoreError> {
        if priority == ConnectionPriority::LowLatency {
            // TODO(protocol): PriorMode lists a low-latency beta value, but no support function
            // or client code shows which models accept it.
            return Err(CoreError::InvalidValue(
                "low-latency priority isn't supported".into(),
            ));
        }
        let state = self.initialize().await?;
        let settings = state.capabilities.settings(self.version());
        let (setting, inquiry) = if settings.contains(&Setting::ConnectionPriorityWithLdac) {
            (Setting::ConnectionPriorityWithLdac, 0x02)
        } else {
            (Setting::ConnectionPriority, 0x00)
        };
        self.write_setting(
            setting,
            sound::v2::set_connection_priority(inquiry, priority),
            |report| *report == SettingReport::ConnectionPriority(priority),
        )
        .await
    }

    /// Answers the alert the headphones are waiting on.
    pub async fn respond_alert(&self, positive: bool) -> Result<(), CoreError> {
        let _exchange = self.exchanges.lock().await;
        let alert = self.state.borrow().alert.ok_or(CoreError::NoAlert)?;
        self.session
            .send(
                DataType::DataMdr,
                sound::v2::answer_alert(alert.message, positive),
            )
            .await?;
        self.state.send_if_modified(|state| {
            let answered = state.alert == Some(alert);
            if answered {
                state.alert = None;
            }
            answered
        });
        Ok(())
    }

    /// Sends a SET for `setting`, then waits for its notification or reads it back.
    pub(crate) async fn write_setting(
        &self,
        setting: Setting,
        payload: Vec<u8>,
        confirmed: impl Fn(&SettingReport) -> bool,
    ) -> Result<Applied, CoreError> {
        let mut exchange = self.exchanges.lock().await;
        let state = self.initialize_with(&mut exchange).await?;
        let query = Query::Setting(setting);
        if self.version() != ProtocolVersion::V2
            || !state
                .capabilities
                .settings(self.version())
                .contains(&setting)
        {
            return Err(CoreError::Unsupported(query));
        }
        let request = query
            .request(self.version())
            .ok_or(CoreError::Unsupported(query))?;
        let mut frames = self.frames();
        if let Err(error) = self.session.send(request.table, payload).await {
            self.invalidate();
            return Err(error);
        }
        let version = self.version();
        let alerts = state.capabilities.has(DataType::DataMdr, FIXED_MESSAGE);
        // Without a notification to wait for, an alert still lands in the state
        // through the reducer; go straight to the readback.
        let wait = if request.has_notification() {
            MODE_NOTIFICATION_TIMEOUT
        } else {
            WRITE_SETTLE_TIME
        };
        let outcome = session::wait_for_frame(&mut frames, wait, |frame| {
            if let Some(alert) = Alert::decode(&frame.payload)
                && alerts
                && frame.data_type == DataType::DataMdr
                && alert.needs_answer()
            {
                return Some(Applied::NeedsAnswer(alert));
            }
            if !request.matches_notification(frame) {
                return None;
            }
            match query.decode(version, frame) {
                Some(Report::Setting(report)) if confirmed(&report) => Some(Applied::Confirmed),
                _ => None,
            }
        })
        .await;
        if let Some(outcome) = outcome {
            return Ok(outcome);
        }
        match self.read(query, &mut exchange).await? {
            Report::Setting(report) if confirmed(&report) => Ok(Applied::Confirmed),
            _ => Err(CoreError::NotConfirmed(setting)),
        }
    }
}
