use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::Mutex;

use ksni::blocking::TrayMethods;
use opensoni_proto::command::NoiseMode;
use tokio::sync::{mpsc, watch};

pub enum Action {
    Open,
    Quit,
    Noise(NoiseChoice),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoiseChoice {
    Cancel,
    Ambient,
    Off,
}

impl NoiseChoice {
    pub fn cycle(current: NoiseMode) -> Self {
        match current {
            NoiseMode::NoiseCancelling => Self::Ambient,
            NoiseMode::Off | NoiseMode::Ambient { .. } => Self::Cancel,
        }
    }
}

impl From<NoiseMode> for NoiseChoice {
    fn from(mode: NoiseMode) -> Self {
        match mode {
            NoiseMode::NoiseCancelling => Self::Cancel,
            NoiseMode::Ambient { .. } => Self::Ambient,
            NoiseMode::Off => Self::Off,
        }
    }
}

/// What the tray icon and tooltip show about the connected headphones.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub model: Option<String>,
    /// Charge in percent and whether it is charging. Earbuds report the lower side.
    pub battery: Option<(u8, bool)>,
    pub mode: Option<NoiseChoice>,
}

impl Status {
    pub fn from_state(state: Option<&opensoni_core::DeviceState>) -> Self {
        let Some(state) = state else {
            return Self::default();
        };
        let reading = |cell: Option<opensoni_proto::profile::Battery>| {
            let cell = cell?;
            Some((
                cell.percent?,
                cell.charging == opensoni_proto::profile::ChargingStatus::Charging,
            ))
        };
        let batteries = &state.batteries;
        let battery = reading(batteries.headset).or_else(|| {
            let (left, right) = (reading(batteries.left), reading(batteries.right));
            match (left, right) {
                (Some(l), Some(r)) => Some((l.0.min(r.0), l.1 || r.1)),
                (one, other) => one.or(other),
            }
        });
        Self {
            model: state.model.clone(),
            battery,
            mode: state.noise_mode.map(NoiseChoice::from),
        }
    }

    fn description(&self) -> String {
        let battery = self.battery.map(|(percent, charging)| {
            format!(
                "Battery {percent}%{}",
                if charging { ", charging" } else { "" }
            )
        });
        let mode = self.mode.map(|mode| match mode {
            NoiseChoice::Cancel => "Noise cancelling",
            NoiseChoice::Ambient => "Ambient sound",
            NoiseChoice::Off => "Noise control off",
        });
        let parts: Vec<String> = battery.into_iter().chain(mode.map(Into::into)).collect();
        if parts.is_empty() {
            "No headphones connected".into()
        } else {
            parts.join(" · ")
        }
    }
}

struct TrayIcon {
    actions: mpsc::UnboundedSender<Action>,
    mode: watch::Receiver<Option<NoiseChoice>>,
    status: Status,
}

impl ksni::Tray for TrayIcon {
    const MENU_ON_ACTIVATE: bool = true;

    fn id(&self) -> String {
        crate::APP_ID.into()
    }

    fn title(&self) -> String {
        "OpenSoni".into()
    }

    fn icon_name(&self) -> String {
        // Hosts prefer a named icon over pixmaps, so clear it once a battery is known.
        if self.status.battery.is_some() {
            String::new()
        } else {
            "audio-headphones".into()
        }
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let Some((percent, _)) = self.status.battery else {
            return Vec::new();
        };
        crate::tray_icon::SIZES
            .into_iter()
            .map(|size| ksni::Icon {
                width: size as i32,
                height: size as i32,
                data: crate::tray_icon::render(percent, size),
            })
            .collect()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self
                .status
                .model
                .clone()
                .unwrap_or_else(|| "OpenSoni".into()),
            description: self.status.description(),
            ..Default::default()
        }
    }

    fn watcher_offline(&self, _: ksni::OfflineReason) -> bool {
        false
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{CheckmarkItem, MenuItem, StandardItem};
        let current = *self.mode.borrow();
        let mut menu: Vec<_> = [
            ("Cancel", NoiseChoice::Cancel),
            ("Ambient", NoiseChoice::Ambient),
            ("Off", NoiseChoice::Off),
        ]
        .into_iter()
        .map(|(label, mode)| {
            CheckmarkItem {
                label: label.into(),
                enabled: current.is_some(),
                checked: current == Some(mode),
                activate: Box::new(move |tray: &mut Self| {
                    let _ = tray.actions.send(Action::Noise(mode));
                }),
                ..Default::default()
            }
            .into()
        })
        .collect();
        menu.extend([
            MenuItem::Separator,
            StandardItem {
                label: "Open OpenSoni".into(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.actions.send(Action::Open);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Quit".into(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.actions.send(Action::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]);
        menu
    }

    // Let ksni rebuild the menu from the latest headset report when it opens.
    fn menu_about_to_show(&mut self) {}
}

pub struct Registration {
    handle: ksni::blocking::Handle<TrayIcon>,
    mode: watch::Sender<Option<NoiseChoice>>,
    shown: Mutex<Status>,
}

impl Registration {
    pub fn start() -> Result<(Self, mpsc::UnboundedReceiver<Action>), String> {
        let (actions, inbox) = mpsc::unbounded_channel();
        let (mode, receiver) = watch::channel(None);
        let handle = TrayIcon {
            actions,
            mode: receiver,
            status: Status::default(),
        }
        .spawn()
        .map_err(|error| error.to_string())?;
        Ok((
            Self {
                handle,
                mode,
                shown: Mutex::default(),
            },
            inbox,
        ))
    }

    pub fn is_active(&self) -> bool {
        !self.handle.is_closed()
    }

    /// Updates the menu, icon and tooltip. The icon is only redrawn when something it shows changed.
    pub fn update(&self, status: Status) {
        self.mode.send_replace(status.mode);
        let Ok(mut shown) = self.shown.lock() else {
            return;
        };
        if *shown != status {
            *shown = status.clone();
            self.handle.update(|tray| tray.status = status);
        }
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        let _ = self.handle.shutdown();
    }
}

fn preference_path() -> Option<PathBuf> {
    crate::prefs::config_file("stay-in-tray")
}

pub fn preferred() -> bool {
    preference_path().is_some_and(|path| path.is_file())
}

pub fn save_preference(enabled: bool) -> io::Result<()> {
    let path = preference_path().ok_or_else(|| io::Error::other("no configuration directory"))?;
    if enabled {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, [])
    } else {
        match fs::remove_file(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycle_alternates_cancel_and_ambient_and_starts_at_cancel_from_off() {
        assert_eq!(
            NoiseChoice::cycle(NoiseMode::NoiseCancelling),
            NoiseChoice::Ambient
        );
        let ambient = NoiseMode::Ambient {
            level: 15,
            voice_focus: true,
        };
        assert_eq!(NoiseChoice::cycle(ambient), NoiseChoice::Cancel);
        assert_eq!(NoiseChoice::cycle(NoiseMode::Off), NoiseChoice::Cancel);
    }

    #[test]
    fn status_shows_headset_battery_or_the_lower_earbud() {
        use opensoni_core::DeviceState;
        use opensoni_proto::profile::{Battery, ChargingStatus};
        let cell = |percent, charging| Battery {
            percent: Some(percent),
            charging,
            threshold: None,
        };
        assert_eq!(Status::from_state(None), Status::default());
        assert_eq!(Status::default().description(), "No headphones connected");

        let mut state = DeviceState {
            model: Some("WH-1000XM5".into()),
            noise_mode: Some(NoiseMode::NoiseCancelling),
            ..Default::default()
        };
        state.batteries.headset = Some(cell(41, ChargingStatus::NotCharging));
        let status = Status::from_state(Some(&state));
        assert_eq!(status.battery, Some((41, false)));
        assert_eq!(status.description(), "Battery 41% · Noise cancelling");

        let mut earbuds = DeviceState::default();
        earbuds.batteries.left = Some(cell(80, ChargingStatus::NotCharging));
        earbuds.batteries.right = Some(cell(35, ChargingStatus::Charging));
        earbuds.batteries.case = Some(cell(5, ChargingStatus::NotCharging));
        let status = Status::from_state(Some(&earbuds));
        assert_eq!(status.battery, Some((35, true)));
        assert_eq!(status.description(), "Battery 35%, charging");
    }
}
