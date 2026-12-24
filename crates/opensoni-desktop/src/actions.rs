//! Does what gestures ask for.

use std::cell::Cell;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

use opensoni_ipc::status::Mode;
use tokio::sync::mpsc;
use zbus::Connection;

use crate::config::Action;
use crate::gestures::Response;
use crate::headphones::{Headphones, connected};
use crate::media::Remote;
use crate::microphone;
use crate::profiles::{Change, NoiseState, noise_state};

/// What an action needs, for one connection of the headphones.
pub struct Hands<'a> {
    pub headphones: &'a Headphones,
    pub address: &'a str,
    pub session: Connection,
    pub remote: &'a Remote,
    /// The last notification about the microphone.
    pub notification: Cell<u32>,
    /// Hears about commands that fail, which can take a while.
    pub failures: mpsc::UnboundedSender<String>,
}

impl Hands<'_> {
    pub async fn respond(&self, response: Response) -> Result<(), String> {
        let action = match response {
            Response::PassOn(key) => return self.remote.press(key).await,
            Response::Do(action) => action,
        };
        match action {
            Action::Normal => Ok(()),
            Action::SwitchNoise => {
                self.noise(|mode| match mode {
                    Mode::NoiseCancelling => Mode::Ambient,
                    Mode::Off | Mode::Ambient => Mode::NoiseCancelling,
                })
                .await
            }
            Action::NoiseCancelling => self.noise(|_| Mode::NoiseCancelling).await,
            Action::Ambient => self.noise(|_| Mode::Ambient).await,
            Action::NoiseOff => self.noise(|_| Mode::Off).await,
            Action::MuteMicrophone => {
                let muted = microphone::toggle().await?;
                let last = self.notification.get();
                self.notification
                    .set(microphone::tell(&self.session, muted, last).await?);
                Ok(())
            }
            Action::Command(command) => self.run(&command),
        }
    }

    /// Changes the mode and keeps the ambient level.
    async fn noise(&self, next: impl Fn(Mode) -> Mode) -> Result<(), String> {
        let current = connected(&self.headphones.status.borrow())
            .and_then(noise_state)
            .ok_or("These headphones don't report a noise mode")?;
        let change = Change::Noise(NoiseState {
            mode: next(current.mode),
            ..current
        });
        let (_, problem) = self.headphones.change(self.address, change).await;
        problem.map_or(Ok(()), Err)
    }

    /// Starts a command without waiting for it. It may outlive OpenSoni.
    fn run(&self, command: &str) -> Result<(), String> {
        let failures = self.failures.clone();
        let failed = |error| format!("The command didn't start: {error}");
        let mut child = Command::new("sh")
            .args(["-c", command])
            .stdin(Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(failed)?;
        std::thread::Builder::new()
            .name("opensoni-command".into())
            .spawn(move || {
                let problem = match child.wait() {
                    Ok(status) if status.success() => return,
                    Ok(status) => status.to_string(),
                    Err(error) => error.to_string(),
                };
                let _ = failures.send(format!("The command failed: {problem}"));
            })
            .map(drop)
            .map_err(failed)
    }
}
