use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};

mod behaviour;
mod link;
mod print;

use link::Link;
use opensoni_core::Device;
use opensoni_ipc::{Command as Set, Noise, Status, status::Priority as PriorityValue};
use opensoni_proto::command::NoiseMode;
use opensoni_transport::fake::{self, FakeOptions};

#[derive(Parser)]
#[command(
    name = "opensoni",
    version,
    about = "Control Sony headphones from your desktop"
)]
struct Cli {
    /// Log protocol traffic (repeat for more detail).
    #[arg(short, long, action = clap::ArgAction::Count, global = true)]
    verbose: u8,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List paired Sony headphones.
    List,
    /// Read headset identity, capabilities, and current settings.
    Info {
        /// Bluetooth address. Defaults to the first connected device.
        #[arg(long)]
        device: Option<String>,
        /// Print updates when the headset reports changes.
        #[arg(long)]
        watch: bool,
    },
    /// Battery, noise mode, EQ, codec and more in one line, or as JSON for scripts.
    ///
    /// Goes through the OpenSoni app when it runs. `--watch` prints again after
    /// every change; with the app running it just listens to the app's updates.
    Status {
        /// Print the versioned JSON status (one object per line).
        #[arg(long)]
        json: bool,
        /// Keep printing as the status changes.
        #[arg(long)]
        watch: bool,
        /// Bluetooth address. Defaults to the first connected device.
        #[arg(long)]
        device: Option<String>,
    },
    /// Read charge level and charging status.
    Battery {
        /// Bluetooth address. Defaults to the first connected device.
        #[arg(long)]
        device: Option<String>,
    },
    /// Read or set noise cancelling or ambient sound.
    Noise {
        mode: Option<Mode>,
        /// Ambient sound level. `opensoni info` shows the range your headphones accept.
        #[arg(long, default_value_t = 10)]
        level: u8,
        /// Focus on voices in ambient mode.
        #[arg(long)]
        voice: bool,
        /// Bluetooth address. Defaults to the first connected device.
        #[arg(long)]
        device: Option<String>,
    },
    /// Read or change the equaliser.
    Eq {
        /// Preset to select: a name shown by `opensoni eq` (e.g. "bass boost") or its hex ID.
        #[arg(long, conflicts_with_all = ["bands", "clear_bass"])]
        preset: Option<String>,
        /// Band levels, lowest band first, e.g. `0,0,2,4,6`. Needs a custom preset.
        #[arg(long, value_delimiter = ',', allow_hyphen_values = true)]
        bands: Option<Vec<i8>>,
        /// Clear Bass level, on headphones that have it.
        #[arg(long, allow_hyphen_values = true)]
        clear_bass: Option<i8>,
        /// Bluetooth address. Defaults to the first connected device.
        #[arg(long)]
        device: Option<String>,
    },
    /// Read or set DSEE upscaling.
    Dsee {
        state: Option<Toggle>,
        /// Bluetooth address. Defaults to the first connected device.
        #[arg(long)]
        device: Option<String>,
    },
    /// Read or set sound quality vs connection priority.
    Priority {
        priority: Option<Priority>,
        /// Bluetooth address. Defaults to the first connected device.
        #[arg(long)]
        device: Option<String>,
    },
    /// Show the Bluetooth codec, or switch it (sbc, sbc-xq, aac, ldac, ...).
    ///
    /// Switching changes this computer's PipeWire card profile; the headphones
    /// have no codec command of their own.
    Codec {
        codec: Option<String>,
        /// Bluetooth address. Defaults to the first connected device.
        #[arg(long)]
        device: Option<String>,
    },
    /// Read or set Speak-to-Chat, its sensitivity and when it ends.
    Stc {
        state: Option<Toggle>,
        #[arg(long)]
        sensitivity: Option<behaviour::Sensitivity>,
        /// How soon Speak-to-Chat ends after you stop talking.
        #[arg(long)]
        timeout: Option<behaviour::Timeout>,
        /// Bluetooth address. Defaults to the first connected device.
        #[arg(long)]
        device: Option<String>,
    },
    /// Read or set pausing playback when the headphones are taken off.
    AutoPause {
        state: Option<Toggle>,
        /// Bluetooth address. Defaults to the first connected device.
        #[arg(long)]
        device: Option<String>,
    },
    /// Read or set when the headphones turn themselves off.
    AutoOff {
        choice: Option<behaviour::AutoOff>,
        /// Bluetooth address. Defaults to the first connected device.
        #[arg(long)]
        device: Option<String>,
    },
    /// Read or set which noise modes the NC/AMB button cycles through.
    NcButton {
        cycle: Option<behaviour::Cycle>,
        /// Bluetooth address. Defaults to the first connected device.
        #[arg(long)]
        device: Option<String>,
    },
    /// Read or set the touch panel.
    Touch {
        state: Option<Toggle>,
        /// Bluetooth address. Defaults to the first connected device.
        #[arg(long)]
        device: Option<String>,
    },
    /// Read or set connecting to two devices at once.
    Multipoint {
        state: Option<Toggle>,
        /// Bluetooth address. Defaults to the first connected device.
        #[arg(long)]
        device: Option<String>,
    },
    /// Read or set spoken voice guidance.
    VoiceGuidance {
        state: Option<Toggle>,
        /// Bluetooth address. Defaults to the first connected device.
        #[arg(long)]
        device: Option<String>,
    },
    /// Print every frame the headphones send, as hex, until interrupted (for protocol research).
    Frames {
        /// Bluetooth address. Defaults to the first connected device.
        #[arg(long)]
        device: Option<String>,
    },
    /// Run against a fake device and print the bytes that would be sent.
    Demo,
}

impl Toggle {
    fn on(self) -> bool {
        matches!(self, Self::On)
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum Toggle {
    On,
    Off,
}

#[derive(Clone, Copy, ValueEnum)]
enum Priority {
    /// Prefer sound quality.
    Quality,
    /// Prefer a stable connection.
    Connection,
}

#[derive(Clone, Copy, ValueEnum)]
enum Mode {
    Off,
    Nc,
    Ambient,
}

impl Mode {
    fn to_noise(self, level: u8, voice: bool) -> Noise {
        match self {
            Self::Off => Noise::Off,
            Self::Nc => Noise::NoiseCancelling,
            Self::Ambient => Noise::Ambient {
                level,
                voice_focus: voice,
            },
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let filter = match cli.verbose {
        0 => "warn",
        1 => "info",
        2 => "debug",
        _ => "trace",
    };
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(filter)),
        )
        .with_writer(std::io::stderr)
        .init();

    match cli.command {
        Command::List => list().await,
        Command::Status {
            json,
            watch,
            device,
        } => status(device, json, watch).await,
        Command::Info { device, watch } => info(device, watch).await,
        Command::Battery { device } => {
            let device = Link::open(device).await?.device().await?;
            print::batteries(&device.batteries);
            Ok(())
        }
        Command::Noise {
            mode,
            level,
            voice,
            device,
        } => match mode {
            Some(mode) => set_noise(mode.to_noise(level, voice), device).await,
            None => {
                let device = Link::open(device).await?.device().await?;
                print::noise(
                    device
                        .noise
                        .context("these headphones don't report a noise mode")?,
                );
                Ok(())
            }
        },
        Command::Eq {
            preset,
            bands,
            clear_bass,
            device,
        } => {
            let action = match (preset, bands) {
                (Some(preset), _) => Sound::EqPreset(preset),
                (None, Some(bands)) => Sound::EqBands(clear_bass, bands),
                (None, None) if clear_bass.is_some() => {
                    bail!("pass --bands together with --clear-bass")
                }
                (None, None) => Sound::ShowEq,
            };
            sound(device, action).await
        }
        Command::Dsee { state, device } => {
            sound(
                device,
                state.map_or(Sound::ShowDsee, |state| {
                    Sound::Dsee(matches!(state, Toggle::On))
                }),
            )
            .await
        }
        Command::Priority { priority, device } => {
            sound(
                device,
                priority.map_or(Sound::ShowPriority, Sound::Priority),
            )
            .await
        }
        Command::Codec {
            codec: Some(codec),
            device,
        } => set_codec(device, &codec).await,
        Command::Codec {
            codec: None,
            device,
        } => show_codec(device).await,
        Command::Stc {
            state,
            sensitivity,
            timeout,
            device,
        } => {
            let action = behaviour::Action::SpeakToChat {
                enabled: state.map(Toggle::on),
                sensitivity,
                timeout,
            };
            behaviour::run(device, action).await
        }
        Command::AutoPause { state, device } => {
            behaviour::run(device, behaviour::Action::AutoPause(state.map(Toggle::on))).await
        }
        Command::AutoOff { choice, device } => {
            behaviour::run(device, behaviour::Action::AutoOff(choice)).await
        }
        Command::NcButton { cycle, device } => {
            behaviour::run(device, behaviour::Action::NoiseButton(cycle)).await
        }
        Command::Touch { state, device } => {
            let action = behaviour::Action::General("TOUCH_PANEL_SETTING", state.map(Toggle::on));
            behaviour::run(device, action).await
        }
        Command::Multipoint { state, device } => {
            let action = behaviour::Action::General("MULTIPOINT_SETTING", state.map(Toggle::on));
            behaviour::run(device, action).await
        }
        Command::VoiceGuidance { state, device } => {
            let action = behaviour::Action::VoiceGuidance(state.map(Toggle::on));
            behaviour::run(device, action).await
        }
        Command::Frames { device } => frames(device).await,
        Command::Demo => demo().await,
    }
}

enum Sound {
    ShowEq,
    EqPreset(String),
    EqBands(Option<i8>, Vec<i8>),
    ShowDsee,
    Dsee(bool),
    ShowPriority,
    Priority(Priority),
}

async fn sound(address: Option<String>, action: Sound) -> Result<()> {
    let mut link = Link::open(address).await?;
    let state = link.device().await?;
    let command = match action {
        Sound::ShowEq => {
            let eq = state
                .equalizer
                .context("these headphones don't report an equaliser")?;
            print::equalizer(&eq);
            return Ok(());
        }
        Sound::ShowDsee => {
            let dsee = state.dsee.context("these headphones don't report DSEE")?;
            println!("DSEE {}", if dsee { "auto" } else { "off" });
            return Ok(());
        }
        Sound::ShowPriority => {
            let priority = state
                .connection_priority
                .context("these headphones don't report a connection priority")?;
            println!("{}", print::priority_label(priority));
            return Ok(());
        }
        Sound::EqPreset(name) => {
            let eq = state
                .equalizer
                .context("these headphones don't report an equaliser")?;
            Set::EqPreset {
                id: find_preset(&eq, &name)?,
            }
        }
        Sound::EqBands(clear_bass, bands) => {
            let eq = state
                .equalizer
                .context("these headphones don't report an equaliser")?;
            // Keep the current Clear Bass when only bands are given.
            Set::EqBands {
                clear_bass: clear_bass.or(eq.clear_bass),
                bands,
            }
        }
        Sound::Dsee(auto) => Set::Dsee { auto },
        Sound::Priority(priority) => Set::ConnectionPriority {
            priority: match priority {
                Priority::Quality => PriorityValue::SoundQuality,
                Priority::Connection => PriorityValue::ConnectionStability,
            },
        },
    };
    let outcome = link.run(command).await?;
    link.finish(outcome).await
}

/// A preset by its name (any case) or hex ID.
fn find_preset(eq: &opensoni_ipc::status::Equalizer, name: &str) -> Result<u8> {
    let wanted = name.trim().to_lowercase();
    eq.presets
        .iter()
        .find(|preset| {
            preset.name.to_lowercase() == wanted
                || u8::from_str_radix(wanted.trim_start_matches("0x"), 16) == Ok(preset.id)
        })
        .map(|preset| preset.id)
        .with_context(|| format!("no preset called {name:?}; run `opensoni eq` for the list"))
}

/// `opensoni status`: works with and without headphones, so it never fails for lack of them.
async fn status(address: Option<String>, json: bool, watch: bool) -> Result<()> {
    let show = |status: &Status| -> Result<()> {
        if json {
            println!("{}", serde_json::to_string(status)?);
        } else {
            println!("{}", print::summary(status));
        }
        Ok(())
    };
    let mut link = match Link::open(address).await {
        Ok(link) => link,
        Err(error) => return show(&Status::searching(error.to_string())),
    };
    if !watch {
        let status = link
            .status()
            .await
            .unwrap_or_else(|error| Status::searching(error.to_string()));
        return show(&status);
    }
    let mut updates = link.watch().await?;
    while let Some(status) = updates.next().await? {
        show(&status)?;
    }
    Ok(())
}

async fn info(address: Option<String>, watch: bool) -> Result<()> {
    let mut link = Link::open(address.clone()).await?;
    let device = link.device().await?;
    print::info(&device);
    if !watch {
        return Ok(());
    }
    let mut last = Some(device);
    let mut updates = link.watch().await?;
    while let Some(status) = updates.next().await? {
        let device = link::connected(status, address.as_deref())?;
        // Watching starts with the current status, so skip what was just printed.
        if last.as_ref() != Some(&device) {
            println!();
            print::info(&device);
        }
        last = Some(device);
    }
    bail!("the OpenSoni app went away")
}

async fn set_noise(noise: Noise, address: Option<String>) -> Result<()> {
    let mut link = Link::open(address).await?;
    let device = link.device().await?;
    link.run(Set::Noise { noise }).await?;
    println!("{}: {:?}", device.name, NoiseMode::from(noise));
    Ok(())
}

/// Prints every frame the headphones send after the handshake.
#[cfg(all(target_os = "linux", feature = "bluez"))]
async fn frames(address: Option<String>) -> Result<()> {
    let link = Link::open(address).await?;
    let Link::Direct(direct) = link else {
        bail!("the OpenSoni app holds the headphones; quit it to capture raw frames")
    };
    let mut frames = direct.device.frames();
    direct.device.initialize().await?;
    eprintln!("Listening to {}; press Ctrl+C to stop.", direct.info.name);
    loop {
        match frames.recv().await {
            Ok(frame) => {
                let table = match frame.data_type {
                    opensoni_proto::DataType::DataMdr => "T1".to_owned(),
                    opensoni_proto::DataType::DataMdrNo2 => "T2".to_owned(),
                    other => format!("{other:?}"),
                };
                let bytes: Vec<String> = frame.payload.iter().map(|b| format!("{b:02x}")).collect();
                println!("{table} {}", bytes.join(" "));
            }
            Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                eprintln!("(skipped {skipped} frames)");
            }
            Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                bail!("headphones disconnected")
            }
        }
    }
}

#[cfg(not(all(target_os = "linux", feature = "bluez")))]
async fn frames(_address: Option<String>) -> Result<()> {
    bail!("talking to real headphones only works on Linux for now")
}

async fn list() -> Result<()> {
    let devices = opensoni_transport::list_devices().await?;
    if devices.is_empty() {
        println!("No paired Sony headphones found. Pair them in your Bluetooth settings first.");
        return Ok(());
    }
    for d in devices {
        let status = if d.connected { "connected" } else { "paired" };
        println!(
            "{}  {:<24} protocol {:?}  {status}",
            d.address, d.name, d.version
        );
    }
    Ok(())
}

#[cfg(all(target_os = "linux", feature = "bluez"))]
async fn find_device(address: Option<String>) -> Result<opensoni_transport::DeviceInfo> {
    let devices = opensoni_transport::list_devices().await?;
    let info = match &address {
        Some(addr) => devices
            .iter()
            .find(|d| d.address.eq_ignore_ascii_case(addr))
            .with_context(|| format!("{addr} isn't a paired Sony device"))?,
        None => devices
            .iter()
            .find(|d| d.connected)
            .context("no connected Sony headphones; pass --device")?,
    };
    Ok(info.clone())
}

/// Prints the codec the headphones report and the ones this computer can switch to.
#[cfg(all(target_os = "linux", feature = "bluez"))]
async fn show_codec(address: Option<String>) -> Result<()> {
    let info = find_device(address.clone()).await?;
    let reported = match Link::open(Some(info.address.clone())).await {
        Ok(mut link) => link.device().await.map(|device| device.codec),
        Err(error) => Err(error),
    };
    match reported {
        Ok(Some(codec)) => println!("Headphones report: {codec}"),
        Ok(None) => println!("Headphones report: (not supported)"),
        Err(error) => println!("Headphones report: unavailable ({error})"),
    }
    let address = info.address.clone();
    let choices = tokio::task::spawn_blocking(move || opensoni_audio::codec_choices(&address))
        .await
        .context("codec lookup stopped")??;
    println!(
        "PipeWire card {} (profile {}):",
        choices.card, choices.active
    );
    for profile in &choices.profiles {
        let marker = if profile.profile == choices.active {
            "*"
        } else {
            " "
        };
        println!("  {marker} {:<8} {}", profile.codec, profile.profile);
    }
    if choices.active_profile().is_none() {
        println!("  (not in an A2DP playback profile right now)");
    }
    Ok(())
}

/// Switches this computer's Bluetooth profile to the one for `codec`.
#[cfg(all(target_os = "linux", feature = "bluez"))]
async fn set_codec(address: Option<String>, codec: &str) -> Result<()> {
    let info = find_device(address).await?;
    let (codec, wanted) = (codec.to_owned(), codec.to_owned());
    let choices =
        tokio::task::spawn_blocking(move || opensoni_audio::set_codec(&info.address, &codec))
            .await
            .context("codec switch stopped")??;
    match choices
        .active_profile()
        .filter(|active| choices.find(&wanted) == Some(*active))
    {
        Some(active) => println!("Switched to {} ({})", active.codec, active.profile),
        None => bail!(
            "asked for {wanted}, but the audio server is still on profile {}",
            choices.active
        ),
    }
    Ok(())
}

#[cfg(not(all(target_os = "linux", feature = "bluez")))]
async fn show_codec(_address: Option<String>) -> Result<()> {
    bail!("talking to real headphones only works on Linux for now")
}

#[cfg(not(all(target_os = "linux", feature = "bluez")))]
async fn set_codec(_address: Option<String>, _codec: &str) -> Result<()> {
    bail!("switching codecs only works on Linux for now")
}

async fn demo() -> Result<()> {
    let (host, fake) = fake::spawn(FakeOptions::default());
    let device = Device::new(host, opensoni_proto::ProtocolVersion::V1);

    for mode in [
        NoiseMode::NoiseCancelling,
        NoiseMode::Ambient {
            level: 12,
            voice_focus: true,
        },
        NoiseMode::Off,
    ] {
        device.set_noise_mode(mode).await?;
    }

    for frame in fake.received() {
        let hex: Vec<String> = frame.encode().iter().map(|b| format!("{b:02X}")).collect();
        println!("{:?} seq={}  {}", frame.data_type, frame.seq, hex.join(" "));
    }
    if fake.received().len() != 3 {
        bail!("fake device didn't receive every command");
    }
    println!(
        "\nAll commands acknowledged. Final state: {:?}",
        *device.state().borrow()
    );
    Ok(())
}
