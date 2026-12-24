//! How automation reaches the headphones: it reads the same status as the socket
//! API and sends requests to whoever owns the device.

use opensoni_core::{Applied, CoreError, Device};
use opensoni_ipc::status::{Connection, DeviceStatus, Mode};
use opensoni_ipc::{Outcome, Status};
use opensoni_proto::command::{NoiseMode, NoiseStatus};
use opensoni_proto::events::Log;
use opensoni_transport::Transport;
use tokio::sync::{mpsc, oneshot, watch};

use crate::config::Config;
use crate::profiles::{Change, NoiseState, Written};

/// What automation asks of the headphones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Change(Change),
    /// Says no to a question the headphones raised about our own change.
    Decline,
    /// Has them report being taken off, for as long as they stay connected.
    WatchLog,
    /// Has them say how loud playback is, which ends up in their status.
    ReadSoundPressure,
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

    /// Writes a change that nobody is there to answer questions about. When it doesn't
    /// work, also says why.
    pub async fn change(&self, address: &str, change: Change) -> (Written, Option<String>) {
        match self.ask(address, Ask::Change(change)).await {
            Ok(Outcome::Confirmed) => (Written::Confirmed, None),
            // Don't agree to anything on the user's behalf.
            Ok(Outcome::NeedsAnswer { alert }) => {
                let problem = match self.ask(address, Ask::Decline).await {
                    Ok(_) => format!("the headphones asked first. {alert}"),
                    Err(error) => error,
                };
                (Written::Refused, Some(problem))
            }
            Err(error) => (Written::Failed, Some(error)),
        }
    }

    /// Runs `work` for every connection, with the headphones' address. Drops it
    /// when they are gone or `wanted` says no. Never returns.
    pub async fn while_connected(
        &self,
        mut config: watch::Receiver<Config>,
        wanted: impl Fn(&Config) -> bool,
        work: impl AsyncFn(&str),
    ) {
        let mut status = self.status.clone();
        let target = |status: &Status, config: &Config| {
            connected(status)
                .filter(|_| wanted(config))
                .map(|device| device.address.clone())
        };
        let mut current = target(&status.borrow_and_update(), &config.borrow_and_update());
        loop {
            let run = async {
                if let Some(address) = &current {
                    work(address).await;
                }
                std::future::pending().await
            };
            let change = async {
                loop {
                    tokio::select! {
                        Ok(()) = status.changed() => {}
                        Ok(()) = config.changed() => {}
                        // The app is gone, and quitting is up to someone else.
                        else => std::future::pending().await,
                    }
                    let next = target(&status.borrow_and_update(), &config.borrow_and_update());
                    if next != current {
                        return next;
                    }
                }
            };
            current = tokio::select! {
                next = change => next,
                next = run => next,
            };
        }
    }
}

/// Clears a feature's problem when these headphones are gone, since it says nothing
/// about the next ones.
pub struct Forget<F: Fn(Option<String>)>(pub F);

impl<F: Fn(Option<String>)> Drop for Forget<F> {
    fn drop(&mut self) {
        self.0(None);
    }
}

/// The headphones, once their settings are read.
pub fn connected(status: &Status) -> Option<&DeviceStatus> {
    status
        .device
        .as_ref()
        .filter(|_| status.state == Connection::Connected)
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
        Ask::WatchLog => device
            .watch_log(Log::Operation, true)
            .await
            .map(|()| Applied::Confirmed),
        Ask::ReadSoundPressure => device
            .read_sound_pressure()
            .await
            .map(|_| Applied::Confirmed),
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

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use opensoni_proto::DataType;
    use opensoni_transport::fake::XM5_FIXTURE;

    use super::*;
    use crate::testing::{ADDRESS, Owner, Running, wait};

    #[tokio::test(start_paused = true)]
    async fn work_lasts_as_long_as_the_connection_and_the_wish() {
        let owner = Owner::new();
        let (config, updates) = watch::channel(Config::default());
        let log = RefCell::new(Vec::new());
        let work = async |address: &str| {
            log.borrow_mut().push(format!("started for {address}"));
            let _running = Running(&log);
            std::future::pending().await
        };
        let started = [format!("started for {ADDRESS}")];
        let script = async {
            let fake = owner.connect(XM5_FIXTURE).await;
            wait(1.0).await;
            assert!(log.borrow().is_empty(), "{log:?}");
            config.send_modify(|config| config.app_profiles.enabled = true);
            wait(1.0).await;
            assert_eq!(log.take(), started);

            // Neither other news nor other settings interrupt it.
            fake.notify(DataType::DataMdr, [0x25, 0, 12, 0]);
            config.send_modify(|config| config.call_profile.enabled = true);
            wait(1.0).await;
            assert!(log.borrow().is_empty(), "{log:?}");

            fake.disconnect();
            wait(1.0).await;
            assert_eq!(log.take(), ["stopped"]);
            let _fake = owner.connect(XM5_FIXTURE).await;
            wait(1.0).await;
            assert_eq!(log.take(), started);
            config.send_modify(|config| config.app_profiles.enabled = false);
            wait(1.0).await;
            assert_eq!(log.take(), ["stopped"]);
        };
        let wanted = |config: &Config| config.app_profiles.enabled;
        tokio::select! {
            () = owner.headphones.while_connected(updates, wanted, work) => panic!("it ended"),
            () = script => {}
        }
    }

    /// Work that is done early isn't done twice, and quitting doesn't end the wait:
    /// whatever ends first would end the other features too.
    #[tokio::test(start_paused = true)]
    async fn finished_work_waits_for_the_next_connection() {
        let owner = Owner::new();
        let (config, updates) = watch::channel(Config::default());
        let runs = RefCell::new(0);
        let work = async |_: &str| *runs.borrow_mut() += 1;
        let script = async {
            let fake = owner.connect(XM5_FIXTURE).await;
            wait(5.0).await;
            assert_eq!(*runs.borrow(), 1);
            fake.disconnect();
            wait(1.0).await;
            let _fake = owner.connect(XM5_FIXTURE).await;
            wait(1.0).await;
            assert_eq!(*runs.borrow(), 2);
            drop(config);
            wait(5.0).await;
        };
        tokio::select! {
            () = owner.headphones.while_connected(updates, |_| true, work) => panic!("it ended"),
            () = script => {}
        }
    }
}
