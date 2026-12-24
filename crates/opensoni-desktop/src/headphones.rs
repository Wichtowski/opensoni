//! How automation reaches the headphones: it reads the same status as the socket
//! API and sends requests to whoever owns the device.

use opensoni_core::{Applied, CoreError, Device};
use opensoni_ipc::status::Mode;
use opensoni_ipc::{Outcome, Status};
use opensoni_proto::command::{NoiseMode, NoiseStatus};
use opensoni_transport::Transport;
use tokio::sync::{mpsc, oneshot, watch};

use crate::profiles::{Change, NoiseState};

/// What automation asks of the headphones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Change(Change),
    /// Says no to a question the headphones raised about our own change.
    Decline,
}

pub struct Request {
    /// Only run on this device.
    pub address: String,
    pub ask: Ask,
    pub reply: oneshot::Sender<Result<Outcome, String>>,
}

#[derive(Clone)]
pub struct Headphones {
    pub status: watch::Receiver<Status>,
    pub requests: mpsc::Sender<Request>,
}

impl Headphones {
    /// Runs one request on the headphones with this address.
    pub async fn ask(&self, address: &str, ask: Ask) -> Result<Outcome, String> {
        let gone = |_| "Bluetooth control is unavailable".to_owned();
        let (reply, answer) = oneshot::channel();
        let request = Request {
            address: address.to_owned(),
            ask,
            reply,
        };
        self.requests.send(request).await.map_err(|_| gone(()))?;
        answer.await.map_err(|_| gone(()))?
    }
}

/// Runs a request on a device this process holds.
pub async fn run<T: Transport>(device: &Device<T>, ask: Ask) -> Result<Applied, CoreError> {
    match ask {
        Ask::Change(Change::Noise(noise)) => device
            .restore_noise(noise.into())
            .await
            .map(|()| Applied::Confirmed),
        Ask::Change(Change::EqPreset(preset)) => device.set_eq_preset(preset).await,
        Ask::Decline => device
            .respond_alert(false)
            .await
            .map(|()| Applied::Confirmed),
    }
}

impl From<NoiseState> for NoiseStatus {
    fn from(state: NoiseState) -> Self {
        let NoiseState {
            mode,
            ambient_level,
            voice_focus,
        } = state;
        Self {
            mode: match mode {
                Mode::Off => NoiseMode::Off,
                Mode::NoiseCancelling => NoiseMode::NoiseCancelling,
                Mode::Ambient => NoiseMode::Ambient {
                    level: ambient_level,
                    voice_focus,
                },
            },
            ambient_level,
            voice_focus,
        }
    }
}
