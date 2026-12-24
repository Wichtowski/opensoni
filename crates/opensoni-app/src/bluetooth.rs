#[cfg(target_os = "linux")]
use opensoni_core::Applied;
use opensoni_core::DeviceState;
use opensoni_ipc::{Outcome, Status};
use opensoni_proto::behaviour::{NoiseButton, StcSensitivity, StcTimeout};
use opensoni_proto::command::NoiseMode;
use opensoni_proto::profile::ConnectionPriority;
use opensoni_transport::DeviceInfo;
use tokio::sync::{mpsc, oneshot, watch};

pub struct Request {
    /// Only run on this device. `None` means whichever is connected.
    pub address: Option<String>,
    pub command: Command,
    /// Where a socket client waits for the result. The panel's own changes have
    /// none and finish with [`Event::CommandFinished`] instead.
    pub reply: Option<oneshot::Sender<Result<Outcome, String>>>,
}

/// Changes the UI can ask the device thread to make.
#[derive(Clone, Debug)]
pub enum Command {
    Noise(NoiseMode),
    EqPreset(u8),
    EqBands(Option<i8>, Vec<i8>),
    Dsee(bool),
    Priority(ConnectionPriority),
    AnswerAlert(bool),
    SpeakToChat(bool),
    SpeakToChatOptions(StcSensitivity, StcTimeout),
    AutoPause(bool),
    AutoPowerOff(u8),
    NoiseButton(NoiseButton),
    /// A general setting slot (`D1`–`D4`) on or off.
    General(u8, bool),
    VoiceGuidance(bool),
    /// From automation, which also puts whole settings back.
    #[cfg(target_os = "linux")]
    Automation(opensoni_desktop::headphones::Ask),
}

impl Command {
    /// A command from the socket API, in the panel's terms.
    pub fn from_ipc(command: opensoni_ipc::Command) -> Result<Self, String> {
        use opensoni_ipc::Command as Ipc;
        Ok(match command {
            Ipc::Noise { noise } => Self::Noise(noise.into()),
            Ipc::EqPreset { id } => Self::EqPreset(id),
            Ipc::EqBands { clear_bass, bands } => Self::EqBands(clear_bass, bands),
            Ipc::Dsee { auto } => Self::Dsee(auto),
            Ipc::ConnectionPriority { priority } => Self::Priority(priority.into()),
            Ipc::SpeakToChat { enabled } => Self::SpeakToChat(enabled),
            Ipc::SpeakToChatOptions {
                sensitivity,
                timeout,
            } => Self::SpeakToChatOptions(sensitivity.into(), timeout.into()),
            Ipc::AutoPause { enabled } => Self::AutoPause(enabled),
            Ipc::AutoPowerOff { id } => Self::AutoPowerOff(id),
            Ipc::NoiseButton { cycle } => {
                Self::NoiseButton(cycle.button().ok_or("pick a known NC/AMB button cycle")?)
            }
            Ipc::General { slot, enabled } => Self::General(slot, enabled),
            Ipc::VoiceGuidance { enabled } => Self::VoiceGuidance(enabled),
            Ipc::AnswerAlert { positive } => Self::AnswerAlert(positive),
        })
    }
}

pub enum Event {
    Waiting(String),
    Connecting(DeviceInfo),
    Connected(DeviceInfo, Box<DeviceState>),
    CommandFinished(Result<(), String>),
}

/// The device thread's side of the app: changes go in, events come out.
pub struct Link {
    pub commands: mpsc::Sender<Request>,
    pub events: mpsc::UnboundedReceiver<Event>,
}

/// Sends events to the panel and keeps the socket API's status in step.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
struct Outbox {
    events: mpsc::UnboundedSender<Event>,
    status: watch::Sender<Status>,
}

impl Outbox {
    /// Quitting closes the panel before automation has put the headphones back,
    /// so a panel that is gone doesn't end the device thread.
    fn send(&self, event: Event) {
        let status = match &event {
            Event::Waiting(message) => Some(Status::searching(message.clone())),
            Event::Connecting(info) => Some(Status::connecting(info)),
            Event::Connected(info, state) => Some(Status::connected(info, state)),
            Event::CommandFinished(_) => None,
        };
        if let Some(latest) = status {
            // Whoever watches only wants to hear about changes.
            self.status.send_if_modified(|status| {
                let changed = *status != latest;
                *status = latest;
                changed
            });
        }
        let _ = self.events.send(event);
    }

    /// Reports a command's result to whoever asked for it.
    #[cfg(target_os = "linux")]
    fn finish(
        &self,
        result: Result<Applied, String>,
        reply: Option<oneshot::Sender<Result<Outcome, String>>>,
    ) {
        match reply {
            Some(reply) => {
                let _ = reply.send(result.map(Outcome::from));
            }
            None => self.send(Event::CommandFinished(result.map(drop))),
        }
    }
}

/// Starts the device thread. The status receiver feeds the socket API.
pub fn start() -> (Link, watch::Receiver<Status>) {
    // Room for a socket command next to the panel's one change at a time.
    let (commands, requests) = mpsc::channel(4);
    let (events, updates) = mpsc::unbounded_channel();
    let (status, status_updates) = watch::channel(Status::searching("Looking for Sony headphones"));
    let outbox = Outbox { events, status };
    #[cfg(target_os = "linux")]
    {
        let (events, status) = (outbox.events.clone(), outbox.status.clone());
        let worker = std::thread::Builder::new()
            .name("opensoni-bluetooth".into())
            .spawn(move || {
                match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) if demo() => runtime.block_on(run_demo(requests, &outbox)),
                    Ok(runtime) => runtime.block_on(run(requests, &outbox)),
                    Err(error) => {
                        outbox.send(Event::Waiting(format!("Bluetooth unavailable: {error}")));
                    }
                }
            });
        if let Err(error) = worker {
            Outbox { events, status }
                .send(Event::Waiting(format!("Bluetooth unavailable: {error}")));
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        drop(requests);
        outbox.send(Event::Waiting("Bluetooth control requires Linux".into()));
    }
    (
        Link {
            commands,
            events: updates,
        },
        status_updates,
    )
}

#[cfg(target_os = "linux")]
const REFRESH: std::time::Duration = std::time::Duration::from_secs(2);

#[cfg(target_os = "linux")]
async fn run(mut commands: mpsc::Receiver<Request>, events: &Outbox) {
    while !commands.is_closed() {
        let mut message = "Connect your Sony headphones in Bluetooth settings".to_owned();
        match opensoni_transport::list_devices().await {
            Ok(devices) => {
                for info in devices.into_iter().filter(|info| info.connected) {
                    events.send(Event::Connecting(info.clone()));
                    match control(&info, &mut commands, events).await {
                        Ok(()) => return,
                        Err(error) => message = format!("{}: {error}", info.name),
                    }
                }
            }
            Err(error) => message = error.to_string(),
        }
        events.send(Event::Waiting(message));
        tokio::select! {
            request = commands.recv() => {
                let Some(request) = request else { return };
                events.finish(Err("Headphones disconnected".into()), request.reply);
            }
            _ = tokio::time::sleep(REFRESH) => {}
        }
    }
}

/// `OPENSONI_DEMO=1` runs against the fake WH-1000XM5 from the test
/// fixtures instead of Bluetooth: for trying the UI without headphones.
#[cfg(target_os = "linux")]
fn demo() -> bool {
    std::env::var_os("OPENSONI_DEMO").is_some_and(|value| value == "1")
}

#[cfg(target_os = "linux")]
async fn run_demo(mut commands: mpsc::Receiver<Request>, events: &Outbox) {
    use opensoni_transport::fake;
    let info = DeviceInfo {
        address: "AA:BB:CC:DD:EE:FF".into(),
        name: "WH-1000XM5 (demo)".into(),
        version: opensoni_proto::ProtocolVersion::V2,
        connected: true,
    };
    events.send(Event::Connecting(info.clone()));
    // The emulator stops when its handle is dropped, so keep it until the end.
    let result = match fake::spawn_emulator(fake::XM5_FIXTURE) {
        Ok((link, _emulator)) => {
            let device = opensoni_core::Device::new(link, info.version);
            drive(&device, &info, &mut commands, events).await
        }
        Err(error) => Err(error.to_string()),
    };
    if let Err(error) = result {
        events.send(Event::Waiting(format!("Demo device stopped: {error}")));
    }
}

#[cfg(target_os = "linux")]
async fn control(
    info: &DeviceInfo,
    commands: &mut mpsc::Receiver<Request>,
    events: &Outbox,
) -> Result<(), String> {
    let link = opensoni_transport::linux::connect(&info.address, info.version)
        .await
        .map_err(|error| error.to_string())?;
    let device = opensoni_core::Device::new(link, info.version);
    drive(&device, info, commands, events).await
}

/// Reads the device, then reports its state and runs commands until it goes away.
#[cfg(target_os = "linux")]
async fn drive<T: opensoni_transport::Transport>(
    device: &opensoni_core::Device<T>,
    info: &DeviceInfo,
    commands: &mut mpsc::Receiver<Request>,
    events: &Outbox,
) -> Result<(), String> {
    let mut states = device.state();
    device
        .initialize()
        .await
        .map_err(|error| error.to_string())?;
    let mut last_status = None;
    let mut finished = None;
    loop {
        let status = states.borrow_and_update().clone();
        if !status.connected {
            return Err("Headphones disconnected".into());
        }
        if last_status.as_ref() != Some(&status) {
            events.send(Event::Connected(info.clone(), Box::new(status.clone())));
            last_status = Some(status);
        }
        // Reported after the new state, so whoever asked sees the change.
        if let Some((result, reply)) = finished.take() {
            events.finish(result, reply);
        }
        tokio::select! {
            request = commands.recv() => {
                let Some(request) = request else { return Ok(()) };
                let wanted = request
                    .address
                    .as_ref()
                    .is_none_or(|address| address.eq_ignore_ascii_case(&info.address));
                let result = if wanted {
                    run_command(device, request.command).await.map_err(|error| error.to_string())
                } else {
                    Err("The connected headphones changed".into())
                };
                finished = Some((result, request.reply));
            }
            changed = states.changed() => {
                if changed.is_err() { return Err("Headphones disconnected".into()); }
            }
        }
    }
}

/// Runs one command. An alert from the headphones lands in `DeviceState::alert`, where the panel shows it.
#[cfg(target_os = "linux")]
async fn run_command<T: opensoni_transport::Transport>(
    device: &opensoni_core::Device<T>,
    command: Command,
) -> Result<Applied, opensoni_core::CoreError> {
    match command {
        Command::Noise(mode) => device
            .set_noise_mode(mode)
            .await
            .map(|()| Applied::Confirmed),
        Command::EqPreset(preset) => device.set_eq_preset(preset).await,
        Command::EqBands(clear_bass, bands) => device.set_eq_bands(clear_bass, &bands).await,
        Command::Dsee(auto) => device.set_dsee(auto).await,
        Command::Priority(priority) => device.set_connection_priority(priority).await,
        Command::AnswerAlert(positive) => device
            .respond_alert(positive)
            .await
            .map(|()| Applied::Confirmed),
        Command::SpeakToChat(enabled) => device.set_speak_to_chat(enabled).await,
        Command::SpeakToChatOptions(sensitivity, timeout) => {
            device.set_speak_to_chat_options(sensitivity, timeout).await
        }
        Command::AutoPause(enabled) => device.set_auto_pause(enabled).await,
        Command::AutoPowerOff(choice) => device.set_auto_power_off(choice).await,
        Command::NoiseButton(button) => device.set_noise_button(button).await,
        Command::General(slot, enabled) => device.set_general(slot, enabled).await,
        Command::VoiceGuidance(enabled) => device.set_voice_guidance(enabled).await,
        Command::Automation(ask) => opensoni_desktop::headphones::run(device, ask).await,
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use opensoni_desktop::headphones::Ask;
    use opensoni_desktop::profiles::Change;

    use super::*;

    /// Quitting closes the window first, and only then puts the headphones back.
    #[test]
    fn automation_still_reaches_the_headphones_after_the_panel_is_gone() {
        const SPEECH: u8 = 0x17;
        let (commands, requests) = mpsc::channel(4);
        let (events, panel) = mpsc::unbounded_channel();
        let (status, current) = watch::channel(Status::searching(""));
        drop(panel);
        let ask = async move {
            let (reply, answer) = oneshot::channel();
            let request = Request {
                address: Some("AA:BB:CC:DD:EE:FF".into()),
                command: Command::Automation(Ask::Change(Change::EqPreset(SPEECH))),
                reply: Some(reply),
            };
            let _ = commands.send(request).await;
            answer.await
        };
        let answer = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let outbox = Outbox { events, status };
                tokio::join!(run_demo(requests, &outbox), ask).1
            });
        assert_eq!(answer, Ok(Ok(Outcome::Confirmed)));
        let device = current.borrow().device.clone().unwrap();
        assert_eq!(device.equalizer.unwrap().preset.id, SPEECH);
    }

    /// The search says the same every two seconds, but scripts that watch the status
    /// were promised a line per change.
    #[test]
    fn the_same_status_again_is_no_news() {
        let (events, _panel) = mpsc::unbounded_channel();
        let (status, mut current) = watch::channel(Status::searching(""));
        let outbox = Outbox { events, status };
        let mut changes = |message: &str| {
            outbox.send(Event::Waiting(message.into()));
            let changed = current.has_changed().unwrap();
            current.mark_unchanged();
            changed
        };
        assert!(changes("Connect your headphones"));
        assert!(!changes("Connect your headphones"));
        assert!(changes("Bluetooth is off"));
    }
}
