//! What several tests need: the emulated headphones, held the way the app's
//! device thread holds real ones.

use std::cell::RefCell;
use std::time::Duration;

use opensoni_core::Device;
use opensoni_ipc::status::Connection;
use opensoni_ipc::{Outcome, Status};
use opensoni_proto::ProtocolVersion;
use opensoni_transport::DeviceInfo;
use opensoni_transport::fake::{self, EmulatorHandle};
use tokio::io::DuplexStream;
use tokio::sync::{mpsc, watch};

use crate::headphones::{self, Headphones, Request};

pub const ADDRESS: &str = "AA:BB:CC:DD:EE:FF";

/// Owns the headphones: connects them, publishes their status and runs requests.
pub struct Owner {
    pub headphones: Headphones,
    links: mpsc::UnboundedSender<DuplexStream>,
}

impl Owner {
    pub fn new() -> Self {
        let (status, updates) = watch::channel(Status::searching("Looking"));
        let (requests, inbox) = mpsc::channel(4);
        let (links, connections) = mpsc::unbounded_channel();
        tokio::spawn(own(connections, status, inbox));
        Self {
            headphones: Headphones {
                status: updates,
                requests,
            },
            links,
        }
    }

    /// Connects headphones that answer as captured, once the last ones are gone.
    pub async fn connect(&self, fixture: &str) -> EmulatorHandle {
        let mut status = self.headphones.status.clone();
        let mut until = async |state| drop(status.wait_for(|s| s.state == state).await.unwrap());
        until(Connection::Searching).await;
        let (host, fake) = fake::spawn_emulator(fixture).unwrap();
        self.links.send(host).unwrap();
        until(Connection::Connected).await;
        fake
    }
}

async fn own(
    mut links: mpsc::UnboundedReceiver<DuplexStream>,
    status: watch::Sender<Status>,
    mut requests: mpsc::Receiver<Request>,
) {
    loop {
        tokio::select! {
            Some(link) = links.recv() => {
                serve(&Device::new(link, ProtocolVersion::V2), &status, &mut requests).await;
                status.send_replace(Status::searching("Disconnected"));
            }
            Some(request) = requests.recv() => {
                let _ = request.reply.send(Err("Headphones disconnected".into()));
            }
            else => return,
        }
    }
}

async fn serve(
    device: &Device<DuplexStream>,
    status: &watch::Sender<Status>,
    requests: &mut mpsc::Receiver<Request>,
) {
    let info = DeviceInfo {
        address: ADDRESS.into(),
        name: "WH-1000XM5".into(),
        version: ProtocolVersion::V2,
        connected: true,
    };
    device.initialize().await.unwrap();
    let mut states = device.state();
    loop {
        let state = states.borrow_and_update().clone();
        if !state.connected {
            return;
        }
        status.send_replace(Status::connected(&info, &state));
        tokio::select! {
            Some(request) = requests.recv() => {
                assert_eq!(request.address, ADDRESS);
                let result = headphones::run(device, request.ask).await;
                // The app also publishes what changed before it replies.
                status.send_replace(Status::connected(&info, &states.borrow_and_update()));
                let _ = request
                    .reply
                    .send(result.map(Outcome::from).map_err(|error| error.to_string()));
            }
            Ok(()) = states.changed() => {}
            else => return,
        }
    }
}

/// Gives the tasks time to act. With the clock paused, this is instant.
pub async fn wait(seconds: f32) {
    tokio::time::sleep(Duration::from_secs_f32(seconds)).await;
}

/// Notes when it ends, however that happens.
pub struct Running<'a>(pub &'a RefCell<Vec<String>>);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.borrow_mut().push("stopped".into());
    }
}
