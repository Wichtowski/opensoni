//! Behaviour subcommands: Speak-to-Chat, auto-pause, auto power off, the NC/AMB
//! button, touch panel, multipoint and voice guidance.

use anyhow::{Context, Result};
use clap::ValueEnum;
use opensoni_ipc::Command as Set;
use opensoni_ipc::status::{NoiseCycle, Sensitivity as StcSensitivity, Timeout as StcTimeout};

use crate::link::Link;
use crate::print::{self, on_off};

#[derive(Clone, Copy, ValueEnum)]
pub enum Sensitivity {
    Auto,
    High,
    Low,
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

#[derive(Clone, Copy, ValueEnum)]
pub enum Timeout {
    Short,
    Standard,
    Long,
    /// Stay on until you end it yourself.
    Never,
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

/// `AutoPowerOffWearingDetectionElements`. Only the ones the headphones list are accepted.
#[derive(Clone, Copy, ValueEnum)]
pub enum AutoOff {
    /// Turn off when taken off.
    Removed,
    /// Never turn off automatically.
    Never,
    #[value(name = "5m")]
    Min5,
    #[value(name = "15m")]
    Min15,
    #[value(name = "30m")]
    Min30,
    #[value(name = "1h")]
    Hour1,
    #[value(name = "3h")]
    Hour3,
}

impl AutoOff {
    fn byte(self) -> u8 {
        match self {
            Self::Min5 => 0x00,
            Self::Min30 => 0x01,
            Self::Hour1 => 0x02,
            Self::Hour3 => 0x03,
            Self::Min15 => 0x04,
            Self::Removed => 0x10,
            Self::Never => 0x11,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Cycle {
    /// Noise cancelling ↔ ambient.
    NcAmb,
    /// Noise cancelling → ambient → off.
    NcAmbOff,
    /// Noise cancelling ↔ off.
    NcOff,
    /// Ambient ↔ off.
    AmbOff,
}

impl From<Cycle> for NoiseCycle {
    fn from(value: Cycle) -> Self {
        match value {
            Cycle::NcAmb => Self::NcAmb,
            Cycle::NcAmbOff => Self::NcAmbOff,
            Cycle::NcOff => Self::NcOff,
            Cycle::AmbOff => Self::AmbOff,
        }
    }
}

/// What a behaviour subcommand asks for. `None` values mean "show".
pub enum Action {
    SpeakToChat {
        enabled: Option<bool>,
        sensitivity: Option<Sensitivity>,
        timeout: Option<Timeout>,
    },
    AutoPause(Option<bool>),
    AutoOff(Option<AutoOff>),
    NoiseButton(Option<Cycle>),
    /// A general setting by the headphones' own name, such as `TOUCH_PANEL_SETTING`.
    General(&'static str, Option<bool>),
    VoiceGuidance(Option<bool>),
}

pub async fn run(address: Option<String>, action: Action) -> Result<()> {
    let mut link = Link::open(address).await?;
    let state = link.device().await?;
    let command = match action {
        Action::SpeakToChat {
            enabled,
            sensitivity,
            timeout,
        } => {
            let current = state
                .speak_to_chat
                .context("these headphones don't report Speak-to-Chat")?;
            if enabled.is_none() && sensitivity.is_none() && timeout.is_none() {
                println!("Speak-to-Chat {}", on_off(current.enabled));
                if let Some(sensitivity) = current.sensitivity {
                    println!("  sensitivity: {}", print::sensitivity_label(sensitivity));
                }
                if let Some(timeout) = current.timeout {
                    println!("  ends after: {}", print::timeout_label(timeout));
                }
                return Ok(());
            }
            if let Some(enabled) = enabled {
                let outcome = link.run(Set::SpeakToChat { enabled }).await?;
                if sensitivity.is_none() && timeout.is_none()
                    || outcome != opensoni_ipc::Outcome::Confirmed
                {
                    return link.finish(outcome).await;
                }
            }
            let sensitivity = sensitivity.map(Into::into).or(current.sensitivity);
            let timeout = timeout.map(Into::into).or(current.timeout);
            let (Some(sensitivity), Some(timeout)) = (sensitivity, timeout) else {
                anyhow::bail!("these headphones don't report Speak-to-Chat options");
            };
            Set::SpeakToChatOptions {
                sensitivity,
                timeout,
            }
        }
        Action::AutoPause(None) => {
            let enabled = state
                .auto_pause
                .context("these headphones don't report auto-pause")?;
            println!("Pause when taken off: {}", on_off(enabled));
            return Ok(());
        }
        Action::AutoPause(Some(enabled)) => Set::AutoPause { enabled },
        Action::AutoOff(None) => {
            let auto_off = state
                .auto_power_off
                .context("these headphones don't report auto power off")?;
            println!("Auto power off: {}", auto_off.current.label);
            let options: Vec<_> = auto_off
                .options
                .iter()
                .map(|option| option.label.as_str())
                .collect();
            println!("  choices: {}", options.join(", "));
            return Ok(());
        }
        Action::AutoOff(Some(choice)) => Set::AutoPowerOff { id: choice.byte() },
        Action::NoiseButton(None) => {
            let cycle = state
                .noise_button
                .context("these headphones don't report the NC/AMB button")?;
            println!("NC/AMB button: {}", print::cycle_label(cycle));
            return Ok(());
        }
        Action::NoiseButton(Some(cycle)) => Set::NoiseButton {
            cycle: cycle.into(),
        },
        Action::General(name, enabled) => {
            let setting = state
                .general
                .iter()
                .find(|setting| setting.name == name)
                .with_context(|| format!("these headphones don't offer {name}"))?;
            match enabled {
                None => {
                    println!("{}: {}", setting.label, on_off(setting.enabled));
                    return Ok(());
                }
                Some(enabled) => Set::General {
                    slot: setting.slot,
                    enabled,
                },
            }
        }
        Action::VoiceGuidance(None) => {
            let enabled = state
                .voice_guidance
                .context("these headphones don't report voice guidance")?;
            println!("Voice guidance: {}", on_off(enabled));
            return Ok(());
        }
        Action::VoiceGuidance(Some(enabled)) => Set::VoiceGuidance { enabled },
    };
    let outcome = link.run(command).await?;
    link.finish(outcome).await
}
