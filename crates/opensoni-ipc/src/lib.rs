//! The running app's local API.
//!
//! The app owns the headphones' control channel. Scripts and the CLI talk to
//! it through one per-user Unix socket, `$XDG_RUNTIME_DIR/opensoni/app.sock`,
//! with versioned JSON lines: one request per line, one reply per line, each at
//! most [`MAX_MESSAGE`] bytes.
//!
//! ```text
//! → {"v":1,"type":"status"}
//! ← {"v":1,"type":"status","status":{"schema":1,"state":"connected",...}}
//! → {"v":1,"type":"command","command":{"set":"noise","noise":{"mode":"noise_cancelling"}}}
//! ← {"v":1,"type":"done","outcome":{"result":"confirmed"}}
//! → {"v":1,"type":"watch"}
//! ← {"v":1,"type":"status",...}   (again after every change, until the client hangs up)
//! ```
//!
//! A bare `show` line, as sent by earlier builds, still asks the app to show
//! its window.

pub mod status;
#[cfg(unix)]
pub mod unix;

use serde::{Deserialize, Serialize};

pub use status::Status;
use status::{NoiseCycle, Priority, Sensitivity, Timeout};

/// Version of the request and reply envelope. The status schema has its own
/// version, [`status::SCHEMA`].
pub const PROTOCOL: u32 = 1;

/// Longest line either side may send, newline included.
pub const MAX_MESSAGE: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    /// Show the app's window.
    Show,
    /// Reply once with the current [`Status`].
    Status,
    /// Reply with the current [`Status`], then again after every change.
    Watch,
    /// Change a setting on the connected headphones.
    Command {
        /// Only run when this address is connected. `None` means whichever is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<String>,
        command: Command,
    },
}

/// The same typed changes the CLI makes. Values come from the status schema,
/// so a script can read a field and write it back unchanged.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "set", rename_all = "snake_case")]
pub enum Command {
    Noise {
        noise: Noise,
    },
    /// A preset ID from `equalizer.presets`.
    EqPreset {
        id: u8,
    },
    /// Band levels, lowest band first. Needs an editable preset.
    EqBands {
        #[serde(default)]
        clear_bass: Option<i8>,
        bands: Vec<i8>,
    },
    Dsee {
        auto: bool,
    },
    ConnectionPriority {
        priority: Priority,
    },
    SpeakToChat {
        enabled: bool,
    },
    SpeakToChatOptions {
        sensitivity: Sensitivity,
        timeout: Timeout,
    },
    AutoPause {
        enabled: bool,
    },
    /// An ID from `auto_power_off.options`.
    AutoPowerOff {
        id: u8,
    },
    NoiseButton {
        cycle: NoiseCycle,
    },
    /// A slot from `general`.
    General {
        slot: u8,
        enabled: bool,
    },
    VoiceGuidance {
        enabled: bool,
    },
    /// Answers the question in `alert`.
    AnswerAlert {
        positive: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Noise {
    Off,
    NoiseCancelling,
    Ambient { level: u8, voice_focus: bool },
}

impl From<Noise> for opensoni_proto::command::NoiseMode {
    fn from(noise: Noise) -> Self {
        match noise {
            Noise::Off => Self::Off,
            Noise::NoiseCancelling => Self::NoiseCancelling,
            Noise::Ambient { level, voice_focus } => Self::Ambient { level, voice_focus },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Reply {
    Shown,
    Status { status: Box<Status> },
    Done { outcome: Outcome },
    Error { message: String },
}

/// What happened after a command.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Outcome {
    /// The headphones reported the new value.
    Confirmed,
    /// The headphones ask a question first; answer with [`Command::AnswerAlert`].
    NeedsAnswer { alert: String },
}

impl From<opensoni_core::Applied> for Outcome {
    fn from(applied: opensoni_core::Applied) -> Self {
        match applied {
            opensoni_core::Applied::Confirmed => Self::Confirmed,
            opensoni_core::Applied::NeedsAnswer(alert) => Self::NeedsAnswer {
                alert: opensoni_proto::sound::alert_text(alert.message),
            },
        }
    }
}

/// Runs a command on a device this process holds itself (the CLI without the app).
pub async fn apply<T: opensoni_transport::Transport>(
    device: &opensoni_core::Device<T>,
    command: Command,
) -> Result<Outcome, opensoni_core::CoreError> {
    use opensoni_core::{Applied, CoreError};
    let applied = match command {
        Command::Noise { noise } => device
            .set_noise_mode(noise.into())
            .await
            .map(|()| Applied::Confirmed)?,
        Command::EqPreset { id } => device.set_eq_preset(id).await?,
        Command::EqBands { clear_bass, bands } => device.set_eq_bands(clear_bass, &bands).await?,
        Command::Dsee { auto } => device.set_dsee(auto).await?,
        Command::ConnectionPriority { priority } => {
            device.set_connection_priority(priority.into()).await?
        }
        Command::SpeakToChat { enabled } => device.set_speak_to_chat(enabled).await?,
        Command::SpeakToChatOptions {
            sensitivity,
            timeout,
        } => {
            device
                .set_speak_to_chat_options(sensitivity.into(), timeout.into())
                .await?
        }
        Command::AutoPause { enabled } => device.set_auto_pause(enabled).await?,
        Command::AutoPowerOff { id } => device.set_auto_power_off(id).await?,
        Command::NoiseButton { cycle } => {
            let button = cycle.button().ok_or_else(|| {
                CoreError::InvalidValue("pick a known NC/AMB button cycle".into())
            })?;
            device.set_noise_button(button).await?
        }
        Command::General { slot, enabled } => device.set_general(slot, enabled).await?,
        Command::VoiceGuidance { enabled } => device.set_voice_guidance(enabled).await?,
        Command::AnswerAlert { positive } => device
            .respond_alert(positive)
            .await
            .map(|()| Applied::Confirmed)?,
    };
    Ok(applied.into())
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("message longer than {MAX_MESSAGE} bytes")]
    TooLong,
    #[error("API version {0} isn't supported; this build speaks version {PROTOCOL}")]
    Version(u32),
    #[error("malformed message: {0}")]
    Json(#[from] serde_json::Error),
    #[error("the app closed the connection")]
    Closed,
    #[error("unexpected reply from the app")]
    Unexpected,
    /// The app couldn't do what was asked.
    #[error("{0}")]
    App(String),
    #[error("{0}")]
    Insecure(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

#[derive(Serialize)]
struct Outgoing<'a, T> {
    v: u32,
    #[serde(flatten)]
    body: &'a T,
}

#[derive(Deserialize)]
struct Incoming<T> {
    v: u32,
    #[serde(flatten)]
    body: T,
}

/// One line, newline included.
pub fn encode<T: Serialize>(body: &T) -> Result<Vec<u8>, Error> {
    let mut line = serde_json::to_vec(&Outgoing { v: PROTOCOL, body })?;
    line.push(b'\n');
    if line.len() > MAX_MESSAGE {
        return Err(Error::TooLong);
    }
    Ok(line)
}

pub fn decode_request(line: &str) -> Result<Request, Error> {
    if line.trim() == "show" {
        return Ok(Request::Show);
    }
    decode(line)
}

pub fn decode_reply(line: &str) -> Result<Reply, Error> {
    decode(line)
}

fn decode<T: serde::de::DeserializeOwned>(line: &str) -> Result<T, Error> {
    #[derive(Deserialize)]
    struct VersionOnly {
        v: u32,
    }
    // Check the version first, so a newer client gets a clear answer.
    let version: VersionOnly = serde_json::from_str(line)?;
    if version.v != PROTOCOL {
        return Err(Error::Version(version.v));
    }
    let incoming: Incoming<T> = serde_json::from_str(line)?;
    debug_assert_eq!(incoming.v, PROTOCOL);
    Ok(incoming.body)
}

#[cfg(test)]
mod tests;
