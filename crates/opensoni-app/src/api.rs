//! The socket API: one app per user session, and the CLI and scripts talk to it.
//!
//! Only one process can register the headphones' Bluetooth profile, so the
//! running app owns the device. A second launch asks it to show its window and
//! exits; the CLI sends its commands here instead of connecting itself. The
//! protocol lives in [`opensoni_ipc`].

use std::os::unix::net::UnixStream;

use opensoni_ipc::Status;
use opensoni_ipc::unix::{self, Claim, CommandRequest, Handles};
use tokio::sync::{mpsc, watch};

use crate::bluetooth::{Command, Request};

pub enum Instance {
    /// This is the only app. Serve the socket with [`serve`].
    First(std::os::unix::net::UnixListener),
    /// Another app is running and was asked to show itself.
    Other,
}

/// Becomes the session's app, or hands over to the one already running.
///
/// Returns `None` when there is nowhere safe to put the socket, in which case
/// the app just runs without one.
pub fn claim() -> Option<Instance> {
    let path = unix::socket_path()?;
    match unix::claim(&path) {
        Ok(Claim::First(listener)) => Some(Instance::First(listener)),
        Ok(Claim::Other) => Some(Instance::Other),
        Err(error) => {
            eprintln!("OpenSoni: socket API unavailable: {error}");
            None
        }
    }
}

/// Whether another app is running, without asking it to show its window.
pub fn running() -> bool {
    unix::socket_path().is_some_and(|path| UnixStream::connect(path).is_ok())
}

/// Serves the socket. Returns the requests to show the window.
pub fn serve(
    listener: std::os::unix::net::UnixListener,
    status: watch::Receiver<Status>,
    device: mpsc::Sender<Request>,
) -> mpsc::UnboundedReceiver<()> {
    let (shows, shown) = mpsc::unbounded_channel();
    let (commands, requests) = mpsc::channel(4);
    let handles = Handles {
        shows,
        status,
        commands,
    };
    let started = std::thread::Builder::new()
        .name("opensoni-api-commands".into())
        .spawn(move || forward(requests, &device))
        .and_then(|_| unix::spawn(listener, handles));
    if let Err(error) = started {
        eprintln!("OpenSoni: socket API unavailable: {error}");
    }
    shown
}

/// Hands socket commands to the device thread, which replies to the client.
fn forward(mut requests: mpsc::Receiver<CommandRequest>, device: &mpsc::Sender<Request>) {
    while let Some(request) = requests.blocking_recv() {
        let command = match Command::from_ipc(request.command) {
            Ok(command) => command,
            Err(message) => {
                let _ = request.reply.send(Err(message));
                continue;
            }
        };
        let request = Request {
            address: request.device,
            command,
            reply: Some(request.reply),
        };
        if device.blocking_send(request).is_err() {
            return;
        }
    }
}
